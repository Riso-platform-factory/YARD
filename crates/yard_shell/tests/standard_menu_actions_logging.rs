//! Logging and dispatch acceptance tests for `app-lifecycle` (#30), part B:
//! `yard_shell::{Minimize, Zoom}` and macOS `yard_shell::{HideApp, HideOthers, ShowAll}`.
//!
//! GPUI's `TestWindow::{minimize, zoom}` and `TestPlatform::{hide, hide_other_apps,
//! unhide_other_apps}` are `unimplemented!()`. Just like `yard_shell::set_menus`
//! guards its AppKit call with `if !cx.is_test()`, the handlers for these actions
//! enter their lifecycle trace group, log their `DEBUG` event, and guard the native
//! GPUI call with `if !cx.is_test()` so headless tests can verify dispatch and tracing.
//!
//! Expected trace groups:
//! - `window-minimize{window}` (`INFO`, with a `DEBUG` event inside)
//! - `window-zoom{window}` (`INFO`, with a `DEBUG` event inside)
//! - macOS: `app-hide`, `app-hide-others`, `app-show-all` (`INFO`, each with a
//!   `DEBUG` event inside)
//! - `keys-bind` (`INFO`, logging `DEBUG` `bound` lines for the new shortcuts)
//!
//! Alone in this binary: installs one process-wide `log` logger once and serializes
//! every test behind one lock under `tracing::subscriber::with_default` so no parallel
//! test can race on tracing's callsite interest cache.

#[cfg(target_os = "macos")]
use gpui::VisualTestContext;
use gpui::{AnyWindowHandle, TestAppContext, WindowHandle, WindowOptions, px, size};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, Once},
};
#[cfg(target_os = "macos")]
use yard_shell::{HideApp, HideOthers, ShowAll};
use yard_shell::{Minimize, Shell, Zoom, bind_default_keys, handle_quit, new_shell};

static LOCK: Mutex<()> = Mutex::new(());
static DIAGNOSTIC_INIT: Once = Once::new();
static DIAGNOSTIC_RECORDS: Mutex<Vec<(log::Level, String)>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            DIAGNOSTIC_RECORDS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((record.level(), record.args().to_string()));
        }
    }

    fn flush(&self) {}
}

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    level: tracing::Level,
    name: String,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    level: tracing::Level,
    span_stack: Vec<u64>,
    message: String,
    fields: BTreeMap<String, String>,
}

#[derive(Default)]
struct Captured {
    next_id: u64,
    spans: BTreeMap<u64, SpanRecord>,
    entered_ids: BTreeSet<u64>,
    entered_stack: Vec<u64>,
    events: Vec<EventRecord>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

#[derive(Default)]
struct FieldMap(BTreeMap<String, String>);

impl tracing::field::Visit for FieldMap {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(
            field.name().to_owned(),
            format!("{value:?}").trim_matches('"').to_owned(),
        );
    }
}

impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = FieldMap::default();
        attributes.record(&mut fields);
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        captured.next_id += 1;
        let id = captured.next_id;
        captured.spans.insert(
            id,
            SpanRecord {
                id,
                level: *attributes.metadata().level(),
                name: attributes.metadata().name().to_owned(),
                fields: fields.0,
            },
        );
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, span: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = FieldMap::default();
        values.record(&mut fields);
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(record) = captured.spans.get_mut(&span.into_u64()) {
            record.fields.extend(fields.0);
        }
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let target = event.metadata().target();
        let level = *event.metadata().level();
        if !target.starts_with("yard") && level != tracing::Level::ERROR {
            return;
        }
        let mut fields = FieldMap::default();
        event.record(&mut fields);
        let message = fields.0.remove("message").unwrap_or_default();
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let span_stack = captured.entered_stack.clone();
        captured.events.push(EventRecord {
            level,
            span_stack,
            message,
            fields: fields.0,
        });
    }

    fn enter(&self, id: &tracing::span::Id) {
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let raw = id.into_u64();
        captured.entered_ids.insert(raw);
        captured.entered_stack.push(raw);
    }

    fn exit(&self, id: &tracing::span::Id) {
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(captured.entered_stack.pop(), Some(id.into_u64()));
    }
}

impl Trace {
    fn spans_named(&self, name: &str) -> Vec<SpanRecord> {
        let captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        captured
            .spans
            .values()
            .filter(|span| span.name == name && captured.entered_ids.contains(&span.id))
            .cloned()
            .collect()
    }

    fn events_in(&self, span_id: u64) -> Vec<EventRecord> {
        let captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        captured
            .events
            .iter()
            .filter(|event| event.span_stack.last() == Some(&span_id))
            .cloned()
            .collect()
    }

    fn assert_clean(&self) {
        let captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            captured.entered_stack.is_empty(),
            "every entered span must exit cleanly"
        );
        let bad_events: Vec<&EventRecord> = captured
            .events
            .iter()
            .filter(|event| matches!(event.level, tracing::Level::ERROR | tracing::Level::WARN))
            .collect();
        assert!(
            bad_events.is_empty(),
            "unexpected ERROR/WARN trace events: {bad_events:#?}"
        );
        let bad_diagnostics: Vec<(log::Level, String)> = DIAGNOSTIC_RECORDS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(level, _)| matches!(level, log::Level::Error | log::Level::Warn))
            .cloned()
            .collect();
        assert!(
            bad_diagnostics.is_empty(),
            "unexpected ERROR/WARN diagnostic records: {bad_diagnostics:#?}"
        );
    }
}

fn with_capture(f: impl FnOnce(&Trace)) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    DIAGNOSTIC_INIT.call_once(|| {
        tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::default(), || {});
    });
    DIAGNOSTIC_RECORDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        f(&trace);
    });
    trace.assert_clean();
}

fn open_window(app: &mut TestAppContext) -> WindowHandle<Shell> {
    app.update(|cx| {
        yard_ui::init(cx);
        yard_shell::init(cx);
        bind_default_keys(cx);
        handle_quit(cx);
    });
    let window = {
        let __yard_open = app.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        app.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        app.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    app.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.activate_window();
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    app.run_until_parked();
    window
}

#[gpui::test]
fn minimize_and_zoom_dispatch_and_open_their_trace_groups(cx: &mut TestAppContext) {
    with_capture(|trace| {
        let mut app = cx.new_app();
        let window = open_window(&mut app);
        let window_id = window.window_id().as_u64().to_string();

        // Dispatch Minimize directly (and via `cmd-m` on macOS).
        window
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(Minimize), cx);
            })
            .unwrap();
        app.run_until_parked();

        #[cfg(target_os = "macos")]
        {
            let mut visual = VisualTestContext::from_window(window.into(), &app);
            visual.simulate_keystrokes("cmd-m");
            visual.run_until_parked();
        }

        // Dispatch Zoom directly.
        window
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(Zoom), cx);
            })
            .unwrap();
        app.run_until_parked();

        let minimize_spans = trace.spans_named("window-minimize");
        #[cfg(target_os = "macos")]
        let expected_minimize_count = 2;
        #[cfg(not(target_os = "macos"))]
        let expected_minimize_count = 1;
        assert_eq!(
            minimize_spans.len(),
            expected_minimize_count,
            "expected {expected_minimize_count} `window-minimize` span(s), got {minimize_spans:#?}"
        );
        for span in &minimize_spans {
            assert_eq!(span.level, tracing::Level::INFO);
            assert_eq!(
                span.fields.get("window").map(String::as_str),
                Some(window_id.as_str()),
                "`window-minimize` must record the window id: {span:#?}"
            );
            let events = trace.events_in(span.id);
            assert!(
                events
                    .iter()
                    .any(|event| event.level == tracing::Level::DEBUG),
                "`window-minimize` must log a DEBUG event inside the group: {events:#?}"
            );
        }

        let zoom_spans = trace.spans_named("window-zoom");
        assert_eq!(
            zoom_spans.len(),
            1,
            "expected one `window-zoom` span, got {zoom_spans:#?}"
        );
        assert_eq!(zoom_spans[0].level, tracing::Level::INFO);
        assert_eq!(
            zoom_spans[0].fields.get("window").map(String::as_str),
            Some(window_id.as_str()),
            "`window-zoom` must record the window id: {:#?}",
            zoom_spans[0]
        );
        let zoom_events = trace.events_in(zoom_spans[0].id);
        assert!(
            zoom_events
                .iter()
                .any(|event| event.level == tracing::Level::DEBUG),
            "`window-zoom` must log a DEBUG event inside the group: {zoom_events:#?}"
        );
    });
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn hide_actions_dispatch_with_and_without_windows_and_open_trace_groups(cx: &mut TestAppContext) {
    with_capture(|trace| {
        let mut app = cx.new_app();
        let window = open_window(&mut app);

        // 1. With a window open: `cmd-h`, `alt-cmd-h`, and direct `ShowAll` dispatch.
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        visual.simulate_keystrokes("cmd-h");
        visual.simulate_keystrokes("alt-cmd-h");
        visual.run_until_parked();
        window
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(ShowAll), cx);
            })
            .unwrap();
        app.run_until_parked();

        // 2. With no window open: menu-bar dispatch through `yard_shell::dispatch_action`
        //    still reaches the app-level handlers.
        window
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        app.run_until_parked();
        assert!(app.read(|cx| cx.windows().is_empty()));

        app.update(|cx| {
            yard_shell::dispatch_action(cx, &HideApp);
            yard_shell::dispatch_action(cx, &HideOthers);
            yard_shell::dispatch_action(cx, &ShowAll);
        });
        app.run_until_parked();

        for span_name in ["app-hide", "app-hide-others", "app-show-all"] {
            let spans = trace.spans_named(span_name);
            assert_eq!(
                spans.len(),
                2,
                "expected 2 `{span_name}` spans (with window and windowless), got {spans:#?}"
            );
            for span in &spans {
                assert_eq!(span.level, tracing::Level::INFO);
                let events = trace.events_in(span.id);
                assert!(
                    events
                        .iter()
                        .any(|event| event.level == tracing::Level::DEBUG),
                    "`{span_name}` must log a DEBUG event inside the group: {events:#?}"
                );
            }
        }
    });
}

#[gpui::test]
fn bind_default_keys_logs_the_standard_menu_bindings(cx: &mut TestAppContext) {
    with_capture(|trace| {
        let app = cx.new_app();
        app.update(|cx| {
            let _init = tracing::info_span!("app-init").entered();
            bind_default_keys(cx);
        });

        let keys_spans = trace.spans_named("keys-bind");
        assert_eq!(keys_spans.len(), 1, "expected one `keys-bind` span");
        assert_eq!(keys_spans[0].level, tracing::Level::INFO);
        let events = trace.events_in(keys_spans[0].id);

        #[cfg(target_os = "macos")]
        let expected: &[(&str, &str)] = &[
            ("cmd-shift-w", "yard::CloseWindow"),
            ("cmd-m", "yard::Minimize"),
            ("cmd-h", "yard::HideApp"),
            ("alt-cmd-h", "yard::HideOthers"),
        ];
        #[cfg(not(target_os = "macos"))]
        let expected: &[(&str, &str)] = &[("ctrl-shift-w", "yard::CloseWindow")];

        for &(keys, action) in expected {
            assert_eq!(
                events
                    .iter()
                    .filter(|event| {
                        event.level == tracing::Level::DEBUG
                            && event.message == "bound"
                            && event.fields.get("keys").map(String::as_str) == Some(keys)
                            && event.fields.get("action").map(String::as_str) == Some(action)
                    })
                    .count(),
                1,
                "`keys-bind` must log `bound` for `{keys}` -> `{action}` once: {events:#?}"
            );
        }
    });
}
