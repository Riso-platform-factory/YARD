//! Logging test for YARD #229: reopening a saved maximized window runs inside
//! the `window-open` lifecycle group and logs no `ERROR`.

#[path = "../../yard_shell/tests/support/window_state_platform.rs"]
mod platform;
#[allow(dead_code)]
#[path = "support/window_sizes.rs"]
mod support;

use platform::{PlatformConfig, run_with_window_platform};
use serde_json::json;
use std::sync::{Arc, Mutex};
use support::{Fixture, application, save_window};
use tracing::{Event, Level, Metadata, Subscriber, field, span, subscriber::Interest};
use yard_shell::{
    DockTaskbarBackend, GlobalShortcutBackend, set_dock_taskbar_backend,
    set_global_shortcuts_backend,
};
use yard_ui::{SpellcheckBackend, set_spellcheck_backend};

static DIAGNOSTIC_ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());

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

#[derive(Default)]
struct TraceRecords {
    next_id: u64,
    group_names: Vec<&'static str>,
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
        records.group_names.push(attributes.metadata().name());
        span::Id::from_u64(records.next_id)
    }

    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}

    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        if *event.metadata().level() != Level::ERROR
            || !event.metadata().target().starts_with("yard")
        {
            return;
        }
        let mut visitor = MessageVisitor::default();
        event.record(&mut visitor);
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .error_lines
            .push(format!("{}:{}", event.metadata().target(), visitor.0));
    }

    fn enter(&self, _: &span::Id) {}

    fn exit(&self, _: &span::Id) {}
}

#[test]
fn reopen_maximized_runs_in_window_open_group_without_errors() {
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
