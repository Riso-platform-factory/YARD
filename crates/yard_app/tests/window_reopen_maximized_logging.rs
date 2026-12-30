//! Logging test for YARD #229: reopening a saved maximized window runs inside
//! the `window-open` lifecycle group and logs no `ERROR`.

#[path = "../../yard_shell/tests/support/window_state_platform.rs"]
mod platform;
#[allow(dead_code)]
#[path = "support/window_sizes.rs"]
mod support;

use platform::{PlatformConfig, run_with_window_platform};
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use support::{Fixture, application, save_window};
use tracing::{Event, Level, Metadata, Subscriber, field, span, subscriber::Interest};
use yard_shell::{
    DockTaskbarBackend, GlobalShortcutBackend, set_dock_taskbar_backend,
    set_global_shortcuts_backend,
};
use yard_ui::{SpellcheckBackend, set_spellcheck_backend};

static DIAGNOSTIC_ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static LOCK: Mutex<()> = Mutex::new(());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&ErrorLogger).is_ok() {
        log::set_max_level(log::LevelFilter::Error);
    }
}

struct ErrorLogger;

impl log::Log for ErrorLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() == log::Level::Error && metadata.target().starts_with("yard")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            DIAGNOSTIC_ERRORS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(format!("{}: {}", record.target(), record.args()));
        }
    }

    fn flush(&self) {}
}

#[derive(Default)]
struct MessageVisitor(String);

impl field::Visit for MessageVisitor {
    fn record_debug(&mut self, field: &field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write;
        let _ = write!(self.0, " {}={value:?}", field.name());
    }
}

#[derive(Clone, Debug)]
struct DebugEvent {
    message: String,
    open_groups: Vec<&'static str>,
}

#[derive(Default)]
struct TraceRecords {
    next_id: u64,
    span_names: HashMap<u64, &'static str>,
    entered: Vec<u64>,
    group_names: Vec<&'static str>,
    debug_events: Vec<DebugEvent>,
    error_lines: Vec<String>,
}

/// Minimal async-safe subscriber that handles interleaved `.instrument(...)`
/// span enter/exit calls across concurrent UI-thread tasks.
#[derive(Clone, Default)]
struct Trace(Arc<Mutex<TraceRecords>>);

impl Subscriber for Trace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &span::Attributes<'_>) -> span::Id {
        let mut records = self.0.lock().unwrap_or_else(|e| e.into_inner());
        records.next_id += 1;
        let id = records.next_id;
        let name = attributes.metadata().name();
        records.span_names.insert(id, name);
        records.group_names.push(name);
        span::Id::from_u64(id)
    }

    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}

    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        if !event.metadata().target().starts_with("yard") {
            return;
        }
        let level = *event.metadata().level();
        if level == Level::ERROR {
            let mut visitor = MessageVisitor::default();
            event.record(&mut visitor);
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .error_lines
                .push(format!("{}:{}", event.metadata().target(), visitor.0));
        } else if level == Level::DEBUG {
            let mut visitor = MessageVisitor::default();
            event.record(&mut visitor);
            let mut records = self.0.lock().unwrap_or_else(|e| e.into_inner());
            let open_groups = records
                .entered
                .iter()
                .filter_map(|id| records.span_names.get(id).copied())
                .collect();
            records.debug_events.push(DebugEvent {
                message: visitor.0,
                open_groups,
            });
        }
    }

    fn enter(&self, id: &span::Id) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entered
            .push(id.into_u64());
    }

    fn exit(&self, id: &span::Id) {
        let mut records = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = records
            .entered
            .iter()
            .rposition(|&open| open == id.into_u64())
        {
            records.entered.remove(pos);
        }
    }
}

#[test]
fn reopen_maximized_runs_in_window_open_group_without_errors() {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    DIAGNOSTIC_ERRORS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();

    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        run_with_window_platform(
            PlatformConfig {
                honor_maximized_on_open: false,
                ..Default::default()
            },
            |cx, control| {
                set_dock_taskbar_backend(cx, DockTaskbarBackend::memory());
                set_global_shortcuts_backend(cx, GlobalShortcutBackend::memory());
                set_spellcheck_backend(cx, SpellcheckBackend::memory());
                let fixture = Fixture::new();
                fixture.init(cx, application());
                save_window(
                    &fixture.paths.window_file(),
                    &control.display_uuid(),
                    json!({
                        "state": "maximized",
                        "x": 87.,
                        "y": 64.,
                        "width": 846.,
                        "height": 553.,
                    }),
                );
                let paths = fixture.paths.clone();
                yard_app::open_initial_windows_with_completion(
                    cx,
                    application(),
                    &paths,
                    move |cx| {
                        let _keep_fixture = fixture;
                        yard_shell::prepare_to_quit(cx, |cx| cx.quit());
                    },
                );
            },
        );
    });

    let records = trace.0.lock().unwrap_or_else(|e| e.into_inner());
    let window_open_groups = records
        .group_names
        .iter()
        .filter(|name| **name == "window-open")
        .count();
    assert!(
        window_open_groups >= 1,
        "expected at least one window-open lifecycle group, got: {:?}",
        records.group_names
    );
    assert!(
        records.error_lines.is_empty(),
        "unexpected lifecycle ERROR lines: {:?}",
        records.error_lines
    );

    let diagnostic_errors = DIAGNOSTIC_ERRORS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    assert!(
        diagnostic_errors.is_empty(),
        "unexpected diagnostic ERROR logs: {diagnostic_errors:?}"
    );
}

#[test]
fn reopen_maximized_windows_style_logs_zoom_request_debug_in_open_group() {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    DIAGNOSTIC_ERRORS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();

    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        run_with_window_platform(
            PlatformConfig {
                maximized_hidden_windowed_when_shown: true,
                ..Default::default()
            },
            |cx, control| {
                set_dock_taskbar_backend(cx, DockTaskbarBackend::memory());
                set_global_shortcuts_backend(cx, GlobalShortcutBackend::memory());
                set_spellcheck_backend(cx, SpellcheckBackend::memory());
                let fixture = Fixture::new();
                fixture.init(cx, application());
                save_window(
                    &fixture.paths.window_file(),
                    &control.display_uuid(),
                    json!({
                        "state": "maximized",
                        "x": 87.,
                        "y": 64.,
                        "width": 846.,
                        "height": 553.,
                    }),
                );
                let paths = fixture.paths.clone();
                let control_done = control.clone();
                yard_app::open_initial_windows_with_completion(
                    cx,
                    application(),
                    &paths,
                    move |cx| {
                        let handle = cx.windows()[0];
                        cx.spawn(async move |cx| {
                            control_done.show_window(handle);
                            control_done.activate_window(handle);
                            cx.update(|cx| {
                                let _keep_fixture = fixture;
                                yard_shell::prepare_to_quit(cx, |cx| cx.quit());
                            });
                        })
                        .detach();
                    },
                );
            },
        );
    });

    let records = trace.0.lock().unwrap_or_else(|e| e.into_inner());
    let zoom_debug_events: Vec<_> = records
        .debug_events
        .iter()
        .filter(|event| {
            event
                .message
                .contains("requesting maximization after window activation")
        })
        .collect();
    assert_eq!(
        zoom_debug_events.len(),
        1,
        "expected one DEBUG 'requesting maximization after window activation' event, got: {:?}",
        records.debug_events
    );
    assert!(
        !zoom_debug_events[0].open_groups.is_empty(),
        "expected DEBUG zoom request inside an open lifecycle group, got: {:?}",
        zoom_debug_events[0]
    );
    assert!(
        records.error_lines.is_empty(),
        "unexpected lifecycle ERROR lines: {:?}",
        records.error_lines
    );

    let diagnostic_errors = DIAGNOSTIC_ERRORS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    assert!(
        diagnostic_errors.is_empty(),
        "unexpected diagnostic ERROR logs: {diagnostic_errors:?}"
    );
}
