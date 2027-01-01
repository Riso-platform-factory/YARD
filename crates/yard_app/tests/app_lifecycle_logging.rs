//! Logging acceptance tests for `app-lifecycle`:
//! verifies the lifecycle groups, fields, levels, and outcome lines for
//! `last-window-closed{policy, keep_alive}`, `app-reopen{windows}`,
//! `keep-alive-set{extension, keep_alive}`, and `last-window-policy-set{policy}`.

use gpui::{AnyWindowHandle, App, Global, Menu, TestAppContext, VisualTestContext};
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Backends, Init, OpenUrls};
use yard_log_capture::{Trace, TraceGroup, TraceLine, group_and_descendants};
use yard_paths::Paths;
use yard_product::Product;
use yard_shell::{AutostartBackend, Extension, LastWindowPolicy, SecretStore, TrayBackend};

yard_log_capture::install_before_main!();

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

fn is_test_platform_stale_deactivation_noise(target: &str, message: &str) -> bool {
    target == "gpui::window"
        && message.starts_with("handling active status change for window ")
        && message.ends_with(": window not found")
}

fn mark(trace: &Trace) -> (usize, usize) {
    (trace.groups().len(), trace.lines().len())
}

fn spans_since(trace: &Trace, span_mark: usize, name: &str) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .skip(span_mark)
        .filter(|span| {
            span.name == name
                && (span.target.starts_with("yard_app") || span.target.starts_with("yard_shell"))
        })
        .collect()
}

fn events_in_span_since(trace: &Trace, event_mark: usize, span_id: u64) -> Vec<TraceLine> {
    let groups = trace.groups();
    let subtree = group_and_descendants(&groups, span_id);
    trace
        .lines()
        .into_iter()
        .skip(event_mark)
        .filter(|event| {
            (event.target.starts_with("yard") || event.level == tracing::Level::ERROR)
                && event.group.is_some_and(|id| subtree.contains(&id))
        })
        .collect()
}

fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    yard_log_capture::capture_logs(|trace| {
        test(cx, trace);
        let trace_errors: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|event| event.level == tracing::Level::ERROR)
            .collect();
        assert!(
            trace_errors.is_empty(),
            "lifecycle operations must log no tracing ERRORs: {trace_errors:#?}",
        );
        let diagnostic_errors: Vec<String> = trace
            .records()
            .into_iter()
            .filter(|record| {
                record.level == log::Level::Error
                    && !is_test_platform_stale_deactivation_noise(&record.target, &record.message)
            })
            .map(|record| format!("[{}] {}", record.target, record.message))
            .collect();
        assert!(
            diagnostic_errors.is_empty(),
            "lifecycle operations must log no diagnostic ERRORs: {diagnostic_errors:#?}",
        );
    });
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

fn assert_single_span<'a>(spans: &'a [TraceGroup], name: &str) -> &'a TraceGroup {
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
    assert!(span.entered, "`{name}` must be entered: {span:#?}");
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
            let (span_mark, event_mark) = mark(trace);
            app.update(|cx| yard_shell::set_last_window_policy(cx, policy));

            let spans = spans_since(trace, span_mark, "last-window-policy-set");
            let span = assert_single_span(&spans, "last-window-policy-set");
            let recorded_policy = span
                .fields
                .get("policy")
                .unwrap_or_else(|| panic!("missing `policy` field in {span:#?}"));
            assert!(
                policy_matches(recorded_policy, policy),
                "expected policy {policy:?}, got {recorded_policy:?} in {span:#?}",
            );
            let events = events_in_span_since(trace, event_mark, span.id);
            assert!(
                events
                    .iter()
                    .any(|event| event.level == tracing::Level::DEBUG),
                "changing policy to {policy:?} must log a DEBUG line inside `last-window-policy-set`: {events:#?}",
            );
        }

        for keep_alive in [true, false] {
            let (span_mark, event_mark) = mark(trace);
            app.update(|cx| ext.set_keep_alive(keep_alive, cx));

            let spans = spans_since(trace, span_mark, "keep-alive-set");
            let span = assert_single_span(&spans, "keep-alive-set");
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
            let events = events_in_span_since(trace, event_mark, span.id);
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

            let (span_mark, event_mark) = mark(trace);
            request_close(window, &app);
            assert!(app.read(|cx| cx.windows().is_empty()));

            let spans = spans_since(trace, span_mark, "last-window-closed");
            let span = assert_single_span(&spans, "last-window-closed");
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

            let events = events_in_span_since(trace, event_mark, span.id);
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

        let (span_mark, event_mark) = mark(trace);
        app.update(yard_shell::reopen);
        app.run_until_parked();

        let spans = spans_since(trace, span_mark, "app-reopen");
        let span = assert_single_span(&spans, "app-reopen");
        assert_eq!(
            span.fields.get("windows").map(String::as_str),
            Some("0"),
            "expected windows=0 in {span:#?}",
        );
        let events = events_in_span_since(trace, event_mark, span.id);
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
        let (span_mark, event_mark) = mark(trace);
        app.update(yard_shell::reopen);
        app.run_until_parked();

        let spans = spans_since(trace, span_mark, "app-reopen");
        let span = assert_single_span(&spans, "app-reopen");
        assert_eq!(
            span.fields.get("windows").map(String::as_str),
            Some("1"),
            "expected windows=1 in {span:#?}",
        );
        let events = events_in_span_since(trace, event_mark, span.id);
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

        let (span_mark, event_mark) = mark(trace);
        restore_app.update(yard_shell::reopen);
        restore_app.run_until_parked();

        let spans = spans_since(trace, span_mark, "app-reopen");
        let span = assert_single_span(&spans, "app-reopen");
        assert_eq!(
            span.fields.get("windows").map(String::as_str),
            Some("0"),
            "expected windows=0 in {span:#?}",
        );
        let events = events_in_span_since(trace, event_mark, span.id);
        assert!(
            events.iter().any(|event| {
                event.level == tracing::Level::DEBUG && event.message == "restoring last window"
            }),
            "expected DEBUG `restoring last window` inside `app-reopen`: {events:#?}",
        );
        assert_eq!(restore_app.read(|cx| cx.windows().len()), 1);
    });
}
