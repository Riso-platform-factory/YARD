//! Logging acceptance tests for `app-lifecycle` (#30), part A:
//! verifies the lifecycle groups, fields, levels, and outcome lines for
//! `last-window-closed{policy, keep_alive}`, `app-reopen{windows}`,
//! `keep-alive-set{extension, keep_alive}`, and `last-window-policy-set{policy}`.
//!
//! Alone in this binary: installs a process-wide `log` logger once and
//! serializes every test behind one lock under `tracing::subscriber::with_default`
//! so no parallel test can race on tracing's callsite interest cache.

use gpui::{AnyWindowHandle, App, Global, Menu, TestAppContext, VisualTestContext};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, Once,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Backends, Init, OpenUrls};
use yard_paths::Paths;
use yard_product::Product;
use yard_shell::{AutostartBackend, Extension, LastWindowPolicy, SecretStore, TrayBackend};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-app-lifecycle-logging-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

static LOCK: Mutex<()> = Mutex::new(());
static DIAGNOSTIC_INIT: Once = Once::new();
static DIAGNOSTIC_ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Diagnostics;

fn is_test_platform_stale_deactivation_noise(target: &str, message: &str) -> bool {
    target == "gpui::window"
        && message.starts_with("handling active status change for window ")
        && message.ends_with(": window not found")
}

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() == log::Level::Error
    }

    fn log(&self, record: &log::Record<'_>) {
        if record.level() == log::Level::Error {
            let message = record.args().to_string();
            if is_test_platform_stale_deactivation_noise(record.target(), &message) {
                return;
            }
            DIAGNOSTIC_ERRORS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(format!("[{}] {message}", record.target()));
        }
    }

    fn flush(&self) {}
}

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    target: String,
    level: tracing::Level,
    name: String,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    level: tracing::Level,
    span_stack: Vec<u64>,
    message: String,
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
                target: attributes.metadata().target().to_owned(),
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
        });
    }

    fn enter(&self, id: &tracing::span::Id) {
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let raw = id.into_u64();
        captured.entered_ids.insert(raw);
        captured.entered_stack.push(raw);
    }

    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .entered_stack
                .pop(),
            Some(id.into_u64())
        );
    }
}

impl Trace {
    fn mark(&self) -> (u64, usize) {
        let captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        (captured.next_id, captured.events.len())
    }

    fn spans_since(&self, span_mark: u64, name: &str) -> Vec<SpanRecord> {
        let captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        captured
            .spans
            .range((span_mark + 1)..)
            .filter(|(_, span)| {
                span.name == name
                    && (span.target.starts_with("yard_app")
                        || span.target.starts_with("yard_shell"))
            })
            .map(|(_, span)| span.clone())
            .collect()
    }

    fn was_entered(&self, span_id: u64) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entered_ids
            .contains(&span_id)
    }

    fn events_in_span_since(&self, event_mark: usize, span_id: u64) -> Vec<EventRecord> {
        let captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        captured.events[event_mark..]
            .iter()
            .filter(|event| event.span_stack.contains(&span_id))
            .cloned()
            .collect()
    }

    fn tracing_errors(&self) -> Vec<EventRecord> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .events
            .iter()
            .filter(|event| event.level == tracing::Level::ERROR)
            .cloned()
            .collect()
    }
}

fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    DIAGNOSTIC_INIT.call_once(|| {
        // Keep tracing's `log` bridge out of the diagnostic logger before any
        // scoped subscriber is installed.
        tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::default(), || {});
        log::set_logger(&Diagnostics).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
    });
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    DIAGNOSTIC_ERRORS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();

    let trace = Trace::default();
    let run = trace.clone();
    let check = trace.clone();
    tracing::subscriber::with_default(run, move || test(cx, &trace));

    assert!(
        check
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entered_stack
            .is_empty(),
        "every entered tracing span must be exited",
    );
    let trace_errors = check.tracing_errors();
    assert!(
        trace_errors.is_empty(),
        "lifecycle operations must log no tracing ERRORs: {trace_errors:#?}",
    );
    let diagnostic_errors = DIAGNOSTIC_ERRORS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    assert!(
        diagnostic_errors.is_empty(),
        "lifecycle operations must log no diagnostic ERRORs: {diagnostic_errors:#?}",
    );
}

fn policy_matches(value: &str, expected: LastWindowPolicy) -> bool {
    let normalized = value
        .trim_matches('"')
        .to_ascii_lowercase()
        .replace(['_', '-'], "");
    match expected {
        LastWindowPolicy::PlatformDefault => normalized == "platformdefault",
        LastWindowPolicy::Quit => normalized == "quit",
        LastWindowPolicy::KeepAlive => normalized == "keepalive",
    }
}

fn test_app() -> Application {
    Application {
        product: Product {
            name: "North Star",
            version: "0.1.0",
            identifier: "test.yard.northstar",
        },
        url_scheme: "northstar",
        update_url: "",
        packaging: "",
        window_icon: None,
        bars: yard_app::Bars::default(),
        window: Default::default(),
    }
}

fn memory_backends() -> Backends {
    Backends {
        secret_store: Some(SecretStore::memory()),
        tray_backend: Some(TrayBackend::memory()),
        autostart_backend: Some(AutostartBackend::memory()),
    }
}

fn no_menus(_: &Product, _: &App) -> Vec<Menu> {
    Vec::new()
}

#[derive(Default)]
struct Harness {
    alpha: Option<Extension>,
}

impl Global for Harness {}

fn alpha_extension(cx: &mut App, ext: &Extension) {
    cx.default_global::<Harness>().alpha = Some(ext.clone());
}

fn init_only(app: &mut TestAppContext, paths: &Paths) {
    let cfg = test_app();
    let pending = RefCell::new(OpenUrls::default());
    let extensions: &[(&'static str, Init)] = &[("alpha", alpha_extension)];
    app.update(|cx| {
        cx.set_app_identity(cfg.product.identifier, cfg.product.name);
        yard_app::init_with_backends(
            cx,
            cfg,
            paths,
            extensions,
            no_menus,
            &pending,
            memory_backends(),
        );
    });
    app.run_until_parked();
}

fn boot(app: &mut TestAppContext, paths: &Paths) -> AnyWindowHandle {
    let cfg = test_app();
    init_only(app, paths);
    app.update(|cx| {
        yard_app::open_initial_windows(cx, cfg, paths);
    });
    app.run_until_parked();
    let window = app.read(|cx| {
        *cx.windows()
            .first()
            .expect("startup opened at least one window")
    });
    draw(window, app);
    window
}

fn draw(window: AnyWindowHandle, app: &mut TestAppContext) {
    window
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    app.run_until_parked();
}

fn request_close(window: AnyWindowHandle, app: &TestAppContext) {
    let mut visual = VisualTestContext::from_window(window, app);
    assert!(!visual.simulate_close());
    visual.run_until_parked();
}

fn alpha(app: &TestAppContext) -> Extension {
    app.read(|cx| cx.global::<Harness>().alpha.clone().unwrap())
}

fn assert_single_span<'a>(spans: &'a [SpanRecord], name: &str) -> &'a SpanRecord {
    assert_eq!(
        spans.len(),
        1,
        "expected exactly one `{name}` span, got: {spans:#?}",
    );
    let span = &spans[0];
    assert_eq!(
        span.level,
        tracing::Level::INFO,
        "`{name}` must be an INFO span: {span:#?}",
    );
    span
}

// ---------------------------------------------------------------------------
// 1. `last-window-policy-set{policy}` and `keep-alive-set{extension, keep_alive}`
// ---------------------------------------------------------------------------

#[gpui::test]
fn last_window_policy_set_and_keep_alive_set_log_their_groups_and_fields(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let mut app = cx.new_app();
        let _window = boot(&mut app, &paths);
        let ext = alpha(&app);

        for policy in [
            LastWindowPolicy::Quit,
            LastWindowPolicy::KeepAlive,
            LastWindowPolicy::PlatformDefault,
        ] {
            let (span_mark, event_mark) = trace.mark();
            app.update(|cx| yard_shell::set_last_window_policy(cx, policy));

            let spans = trace.spans_since(span_mark, "last-window-policy-set");
            let span = assert_single_span(&spans, "last-window-policy-set");
            assert!(
                trace.was_entered(span.id),
                "`last-window-policy-set` must be entered",
            );
            let recorded_policy = span
                .fields
                .get("policy")
                .unwrap_or_else(|| panic!("missing `policy` field in {span:#?}"));
            assert!(
                policy_matches(recorded_policy, policy),
                "expected policy {policy:?}, got {recorded_policy:?} in {span:#?}",
            );
            let events = trace.events_in_span_since(event_mark, span.id);
            assert!(
                events
                    .iter()
                    .any(|event| event.level == tracing::Level::DEBUG),
                "changing policy to {policy:?} must log a DEBUG line inside `last-window-policy-set`: {events:#?}",
            );
        }

        for keep_alive in [true, false] {
            let (span_mark, event_mark) = trace.mark();
            app.update(|cx| ext.set_keep_alive(keep_alive, cx));

            let spans = trace.spans_since(span_mark, "keep-alive-set");
            let span = assert_single_span(&spans, "keep-alive-set");
            assert!(
                trace.was_entered(span.id),
                "`keep-alive-set` must be entered",
            );
            assert_eq!(
                span.fields.get("extension").map(String::as_str),
                Some("alpha"),
                "missing or wrong `extension` field in {span:#?}",
            );
            assert_eq!(
                span.fields.get("keep_alive").map(String::as_str),
                Some(if keep_alive { "true" } else { "false" }),
                "missing or wrong `keep_alive` field in {span:#?}",
            );
            let events = trace.events_in_span_since(event_mark, span.id);
            assert!(
                events
                    .iter()
                    .any(|event| event.level == tracing::Level::DEBUG),
                "changing keep_alive to {keep_alive} must log a DEBUG line inside `keep-alive-set`: {events:#?}",
            );
        }
    });
}

// ---------------------------------------------------------------------------
// 2. `last-window-closed{policy, keep_alive}`
// ---------------------------------------------------------------------------

#[gpui::test]
fn last_window_closed_logs_policy_keep_alive_and_decision(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let cases = [
            (LastWindowPolicy::Quit, false, "quitting"),
            (LastWindowPolicy::KeepAlive, false, "staying alive"),
            (LastWindowPolicy::Quit, true, "staying alive"),
            (
                LastWindowPolicy::PlatformDefault,
                false,
                if cfg!(target_os = "macos") {
                    "staying alive"
                } else {
                    "quitting"
                },
            ),
        ];

        for (policy, keep_alive, expected_message) in cases {
            let temp = TempDir::new();
            let paths = Paths::under(temp.path());
            let mut app = cx.new_app();
            let window = boot(&mut app, &paths);
            let ext = alpha(&app);

            app.update(|cx| {
                if policy != LastWindowPolicy::PlatformDefault {
                    yard_shell::set_last_window_policy(cx, policy);
                }
                if keep_alive {
                    ext.set_keep_alive(true, cx);
                }
            });

            let (span_mark, event_mark) = trace.mark();
            request_close(window, &app);
            assert!(app.read(|cx| cx.windows().is_empty()));

            let spans = trace.spans_since(span_mark, "last-window-closed");
            let span = assert_single_span(&spans, "last-window-closed");
            assert!(
                trace.was_entered(span.id),
                "`last-window-closed` must be entered",
            );
            let recorded_policy = span
                .fields
                .get("policy")
                .unwrap_or_else(|| panic!("missing `policy` field in {span:#?}"));
            assert!(
                policy_matches(recorded_policy, policy),
                "expected policy {policy:?}, got {recorded_policy:?} in {span:#?}",
            );
            assert_eq!(
                span.fields.get("keep_alive").map(String::as_str),
                Some(if keep_alive { "true" } else { "false" }),
                "expected keep_alive={keep_alive} in {span:#?}",
            );

            let events = trace.events_in_span_since(event_mark, span.id);
            assert!(
                events.iter().any(|event| {
                    event.level == tracing::Level::DEBUG && event.message == expected_message
                }),
                "expected DEBUG `{expected_message}` inside `last-window-closed` for ({policy:?}, keep_alive={keep_alive}): {events:#?}",
            );
        }
    });
}

// ---------------------------------------------------------------------------
// 3. `app-reopen{windows}` and all three outcomes
// ---------------------------------------------------------------------------

#[gpui::test]
fn app_reopen_logs_windows_count_and_all_three_outcomes(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let mut app = cx.new_app();

        // Outcome 1: no window open and no kept window -> `opening default window`.
        init_only(&mut app, &paths);
        app.update(|cx| yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive));
        assert!(app.read(|cx| cx.windows().is_empty()));

        let (span_mark, event_mark) = trace.mark();
        app.update(yard_shell::reopen);
        app.run_until_parked();

        let spans = trace.spans_since(span_mark, "app-reopen");
        let span = assert_single_span(&spans, "app-reopen");
        assert!(trace.was_entered(span.id), "`app-reopen` must be entered");
        assert_eq!(
            span.fields.get("windows").map(String::as_str),
            Some("0"),
            "expected windows=0 in {span:#?}",
        );
        let events = trace.events_in_span_since(event_mark, span.id);
        assert!(
            events.iter().any(|event| {
                event.level == tracing::Level::DEBUG && event.message == "opening default window"
            }),
            "expected DEBUG `opening default window` inside `app-reopen`: {events:#?}",
        );

        let opened = app.read(|cx| {
            let windows = cx.windows();
            assert_eq!(windows.len(), 1);
            windows[0]
        });
        draw(opened, &mut app);

        // Outcome 2: a window is already open -> `window already open`.
        let (span_mark, event_mark) = trace.mark();
        app.update(yard_shell::reopen);
        app.run_until_parked();

        let spans = trace.spans_since(span_mark, "app-reopen");
        let span = assert_single_span(&spans, "app-reopen");
        assert!(trace.was_entered(span.id), "`app-reopen` must be entered");
        assert_eq!(
            span.fields.get("windows").map(String::as_str),
            Some("1"),
            "expected windows=1 in {span:#?}",
        );
        let events = trace.events_in_span_since(event_mark, span.id);
        assert!(
            events.iter().any(|event| {
                event.level == tracing::Level::DEBUG && event.message == "window already open"
            }),
            "expected DEBUG `window already open` inside `app-reopen`: {events:#?}",
        );

        // Outcome 3: close the last window under KeepAlive in a booted app
        // (with session tracking active), then reopen -> `restoring last window`.
        let temp_restore = TempDir::new();
        let paths_restore = Paths::under(temp_restore.path());
        let mut restore_app = cx.new_app();
        let initial = boot(&mut restore_app, &paths_restore);
        restore_app.update(|cx| {
            yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive);
        });
        request_close(initial, &restore_app);
        assert!(restore_app.read(|cx| cx.windows().is_empty()));

        let (span_mark, event_mark) = trace.mark();
        restore_app.update(yard_shell::reopen);
        restore_app.run_until_parked();

        let spans = trace.spans_since(span_mark, "app-reopen");
        let span = assert_single_span(&spans, "app-reopen");
        assert!(trace.was_entered(span.id), "`app-reopen` must be entered");
        assert_eq!(
            span.fields.get("windows").map(String::as_str),
            Some("0"),
            "expected windows=0 in {span:#?}",
        );
        let events = trace.events_in_span_since(event_mark, span.id);
        assert!(
            events.iter().any(|event| {
                event.level == tracing::Level::DEBUG && event.message == "restoring last window"
            }),
            "expected DEBUG `restoring last window` inside `app-reopen`: {events:#?}",
        );
        assert_eq!(restore_app.read(|cx| cx.windows().len()), 1);
    });
}
