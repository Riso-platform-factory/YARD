//! Acceptance tests for `app-lifecycle` (#30), part A:
//! last-window policy, extension keep-alive, close guard interaction,
//! reopening (with and without a kept window, restoring layout/node state and
//! main-window persistence), `NewWindow` when windowless, `state.json`
//! persistence while windowless, and single-instance reopening.

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Global, IntoElement, Menu, MenuItem, Styled,
    TestAppContext, VisualTestContext, WindowBounds, point, px, size,
};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Backends, Init, OpenUrls};
use yard_paths::Paths;
use yard_product::Product;
use yard_shell::{
    AutostartBackend, CloseDecision, CloseIntent, Extension, LastWindowPolicy, NewWindow,
    NodeState, Quit, SecretStore, Tray, TrayBackend, TrayIcon,
};

// Minimal valid 1x1 RGBA PNG for memory tray tests (avoids needing the `image`
// crate outside Linux/FreeBSD).
const ONE_PIXEL_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 96, 96, 96, 248, 15, 0, 1,
    4, 1, 0, 95, 229, 195, 75, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

// Every test in this binary runs under one shared lock, one process-wide `log`
// logger, and a scoped `tracing` subscriber so no thread reaches callsites
// without a subscriber and any `ERROR` from YARD or GPUI is captured.
static LOCK: Mutex<()> = Mutex::new(());
static DIAGNOSTIC_ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

fn is_test_platform_stale_deactivation_noise(target: &str, message: &str) -> bool {
    // GPUI's `TestPlatform::set_active_window` retains a removed `TestWindow`
    // and later fires `simulate_active_status_change(false)` on it when a new
    // window activates. That test-platform artifact is unrelated to action dispatch.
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

fn diagnostic_errors() -> Vec<String> {
    DIAGNOSTIC_ERRORS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-app-lifecycle-{}-{}-{nanos:x}",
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

#[derive(Clone, Debug)]
struct SpanRecord {
    name: String,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    target: String,
    level: tracing::Level,
    span_stack: Vec<u64>,
    message: String,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum TimelineEntry {
    SpanEnter(String),
    DebugEvent(String),
}

#[derive(Default)]
struct Captured {
    next_id: u64,
    spans: BTreeMap<u64, SpanRecord>,
    entered: Vec<u64>,
    events: Vec<EventRecord>,
    timeline: Vec<TimelineEntry>,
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
        let is_yard = target.starts_with("yard_app") || target.starts_with("yard_shell");
        if !is_yard && level != tracing::Level::ERROR {
            return;
        }
        let mut fields = FieldMap::default();
        event.record(&mut fields);
        let message = fields.0.remove("message").unwrap_or_default();
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let span_stack = captured.entered.clone();
        if is_yard && level == tracing::Level::DEBUG {
            captured
                .timeline
                .push(TimelineEntry::DebugEvent(message.clone()));
        }
        captured.events.push(EventRecord {
            target: target.to_owned(),
            level,
            span_stack,
            message,
            fields: fields.0,
        });
    }

    fn enter(&self, id: &tracing::span::Id) {
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let raw = id.into_u64();
        captured.entered.push(raw);
        if let Some(name) = captured.spans.get(&raw).map(|span| span.name.clone()) {
            captured.timeline.push(TimelineEntry::SpanEnter(name));
        }
    }

    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .entered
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

    fn timeline_mark(&self) -> usize {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .timeline
            .len()
    }

    fn timeline_since(&self, mark: usize) -> Vec<TimelineEntry> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).timeline[mark..].to_vec()
    }

    fn span_count_since(&self, span_mark: u64, name: &str) -> usize {
        let captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        captured
            .spans
            .range((span_mark + 1)..)
            .filter(|(_, span)| span.name == name)
            .count()
    }

    fn events_in_span_since(&self, event_mark: usize, span_name: &str) -> Vec<EventRecord> {
        let captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        captured.events[event_mark..]
            .iter()
            .filter(|event| {
                event.span_stack.iter().any(|id| {
                    captured
                        .spans
                        .get(id)
                        .is_some_and(|span| span.name == span_name)
                })
            })
            .cloned()
            .collect()
    }

    fn debug_messages_in_span_since(&self, event_mark: usize, span_name: &str) -> Vec<String> {
        let captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        captured.events[event_mark..]
            .iter()
            .filter(|event| {
                event.level == tracing::Level::DEBUG
                    && event.span_stack.iter().any(|id| {
                        captured
                            .spans
                            .get(id)
                            .is_some_and(|span| span.name == span_name)
                    })
            })
            .map(|event| event.message.clone())
            .collect()
    }

    fn tracing_errors_since(&self, event_mark: usize) -> Vec<String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).events[event_mark..]
            .iter()
            .filter(|event| event.level == tracing::Level::ERROR)
            .map(|event| format!("[{}] {}", event.target, event.message))
            .collect()
    }

    fn tracing_errors(&self) -> Vec<String> {
        self.tracing_errors_since(0)
    }
}

fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::default(), || {});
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
            .entered
            .is_empty(),
        "every entered tracing span must be exited"
    );
    let trace_errors = check.tracing_errors();
    assert!(
        trace_errors.is_empty(),
        "lifecycle operations must log no tracing ERRORs: {trace_errors:#?}",
    );
    let diag_errors = diagnostic_errors();
    assert!(
        diag_errors.is_empty(),
        "lifecycle operations must log no diagnostic ERRORs: {diag_errors:#?}",
    );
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

fn memory_backends(tray_backend: TrayBackend) -> Backends {
    Backends {
        secret_store: Some(SecretStore::memory()),
        tray_backend: Some(tray_backend),
        autostart_backend: Some(AutostartBackend::memory()),
    }
}

fn no_menus(_: &Product, _: &App) -> Vec<Menu> {
    Vec::new()
}

struct StatefulCard {
    count: u64,
}

impl gpui::Render for StatefulCard {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

impl NodeState for StatefulCard {
    fn save_state(&self, _: &App) -> Value {
        json!({ "count": self.count })
    }

    fn restore_state(&mut self, state: Value, _: &mut gpui::Window, _: &mut gpui::Context<Self>) {
        if let Some(count) = state.get("count").and_then(Value::as_u64) {
            self.count = count;
        }
    }
}

#[derive(Default)]
struct Harness {
    tour: Option<Extension>,
    alpha: Option<Extension>,
    beta: Option<Extension>,
    cards: BTreeMap<String, gpui::WeakEntity<StatefulCard>>,
    close_after_file: bool,
    opened_urls: Vec<String>,
    opened_files: Vec<Vec<PathBuf>>,
    url_observations: Vec<(usize, bool, String)>,
    file_observations: Vec<(usize, bool, Vec<PathBuf>)>,
}

impl Global for Harness {}

fn live_active_window(cx: &App) -> bool {
    let windows = cx.windows();
    cx.active_window()
        .is_some_and(|active| windows.contains(&active))
}

fn tour_extension(cx: &mut App, ext: &Extension) {
    ext.register(cx, "tour.card", &[], |node, _, _, cx| {
        let card = cx.new(|_| StatefulCard { count: 0 });
        cx.default_global::<Harness>()
            .cards
            .insert(node.to_string(), card.downgrade());
        card.into()
    });
    ext.register_state::<StatefulCard>(cx, "tour.card");
    ext.place_root(cx, "root", "yard.row");
    for node in ["a", "b", "c"] {
        ext.place(cx, node, "tour.card", "root", "children");
    }
    ext.named_layout(cx, "tour.alt", |layout| {
        layout.set_hidden("c", true);
    });
    ext.on_open_url(cx, |url, cx| {
        let windows = cx.windows().len();
        let active = live_active_window(cx);
        let harness = cx.default_global::<Harness>();
        harness.opened_urls.push(url.to_owned());
        harness
            .url_observations
            .push((windows, active, url.to_owned()));
    });
    ext.on_open_files(cx, &["labnote"], |paths, cx| {
        let windows = cx.windows().len();
        let active = live_active_window(cx);
        let harness = cx.default_global::<Harness>();
        harness.opened_files.push(paths.to_vec());
        harness
            .file_observations
            .push((windows, active, paths.to_vec()));
        if harness.close_after_file {
            let host = cx.windows()[0];
            cx.defer(move |cx| {
                host.update(cx, |_, window, _| window.remove_window())
                    .unwrap();
            });
        }
    });
    cx.default_global::<Harness>().tour = Some(ext.clone());
}

fn alpha_extension(cx: &mut App, ext: &Extension) {
    cx.default_global::<Harness>().alpha = Some(ext.clone());
}

fn beta_extension(cx: &mut App, ext: &Extension) {
    cx.default_global::<Harness>().beta = Some(ext.clone());
}

fn init_only(
    app: &mut TestAppContext,
    paths: &Paths,
    extensions: &[(&'static str, Init)],
    tray_backend: TrayBackend,
) {
    let cfg = test_app();
    let pending = RefCell::new(OpenUrls::default());
    app.update(|cx| {
        cx.set_app_identity(cfg.product.identifier, cfg.product.name);
        yard_app::init_with_backends(
            cx,
            cfg,
            paths,
            extensions,
            no_menus,
            &pending,
            memory_backends(tray_backend),
        );
    });
    app.run_until_parked();
}

fn boot_with(
    app: &mut TestAppContext,
    paths: &Paths,
    extensions: &[(&'static str, Init)],
    tray_backend: TrayBackend,
) -> AnyWindowHandle {
    let cfg = test_app();
    init_only(app, paths, extensions, tray_backend);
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

fn boot(app: &mut TestAppContext, paths: &Paths) -> AnyWindowHandle {
    boot_with(
        app,
        paths,
        &[
            ("tour", tour_extension),
            ("alpha", alpha_extension),
            ("beta", beta_extension),
        ],
        TrayBackend::memory(),
    )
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

fn settle(app: &TestAppContext, duration: Duration) {
    app.run_until_parked();
    app.executor().advance_clock(duration);
    app.run_until_parked();
}

fn request_close(window: AnyWindowHandle, app: &TestAppContext) {
    let mut visual = VisualTestContext::from_window(window, app);
    assert!(
        !visual.simulate_close(),
        "the shell handles closing itself rather than letting the platform close directly"
    );
    visual.run_until_parked();
}

fn write_bytes(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn corrupt_backup_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".corrupt.bak");
    name.into()
}

fn test_file_arg_and_path(name: &str) -> (String, PathBuf) {
    if cfg!(windows) {
        (
            format!("file:///C:/tmp/{name}"),
            Path::new(r"C:\tmp").join(name),
        )
    } else {
        (format!("file:///tmp/{name}"), Path::new("/tmp").join(name))
    }
}

fn assert_no_errors_since(trace: &Trace, event_mark: usize, diag_mark: usize, context: &str) {
    let trace_errors = trace.tracing_errors_since(event_mark);
    assert!(
        trace_errors.is_empty(),
        "{context}: expected no tracing ERRORs, got: {trace_errors:#?}",
    );
    let diag_errors = diagnostic_errors();
    let new_diag = &diag_errors[diag_mark..];
    assert!(
        new_diag.is_empty(),
        "{context}: expected no diagnostic ERRORs, got: {new_diag:#?}",
    );
}

fn tour(app: &TestAppContext) -> Extension {
    app.read(|cx| cx.global::<Harness>().tour.clone().unwrap())
}

fn alpha(app: &TestAppContext) -> Extension {
    app.read(|cx| cx.global::<Harness>().alpha.clone().unwrap())
}

fn beta(app: &TestAppContext) -> Extension {
    app.read(|cx| cx.global::<Harness>().beta.clone().unwrap())
}

fn is_node_hidden(app: &TestAppContext, node: &str) -> bool {
    app.read(|cx| {
        yard_shell::inspect(cx)
            .into_iter()
            .find(|info| info.id.as_ref() == node)
            .unwrap_or_else(|| panic!("node {node:?} not in layout"))
            .hidden
    })
}

fn set_card_count(app: &mut TestAppContext, node: &str, count: u64) {
    app.update(|cx| {
        let card = cx.global::<Harness>().cards[node]
            .upgrade()
            .unwrap_or_else(|| panic!("card {node:?} is alive"));
        card.update(cx, |card, _| card.count = count);
        yard_shell::state_changed(cx);
    });
}

fn card_count(app: &TestAppContext, node: &str) -> u64 {
    app.read(|cx| {
        cx.global::<Harness>().cards[node]
            .upgrade()
            .unwrap_or_else(|| panic!("card {node:?} is alive"))
            .read(cx)
            .count
    })
}

fn read_json(path: &Path) -> Value {
    let text = fs::read_to_string(path).unwrap_or_else(|err| panic!("read {path:?}: {err}"));
    serde_json::from_str(&text).unwrap_or_else(|err| panic!("parse {path:?}: {err}\n{text}"))
}

fn assert_last_window_decision(trace: &Trace, mark: (u64, usize), expected: &str) {
    let (span_mark, event_mark) = mark;
    assert_eq!(
        trace.span_count_since(span_mark, "last-window-closed"),
        1,
        "closing the last window must open `last-window-closed` once",
    );
    let outcomes = trace.debug_messages_in_span_since(event_mark, "last-window-closed");
    assert!(
        outcomes.iter().any(|msg| msg == expected),
        "expected `{expected}` inside `last-window-closed`, got: {outcomes:#?}",
    );
    let opposite = if expected == "quitting" {
        "staying alive"
    } else {
        "quitting"
    };
    assert!(
        !outcomes.iter().any(|msg| msg == opposite),
        "unexpected `{opposite}` inside `last-window-closed`: {outcomes:#?}",
    );
}

// ---------------------------------------------------------------------------
// 1. The decision when the last window closes
// ---------------------------------------------------------------------------

#[gpui::test]
fn platform_default_policy_is_initial_and_decides_by_system(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let mut app = cx.new_app();
        let first = boot(&mut app, &paths);

        assert_eq!(
            app.read(yard_shell::last_window_policy),
            LastWindowPolicy::PlatformDefault,
            "the default last-window policy must be PlatformDefault",
        );

        // Open a second window; closing the first must not trigger last-window-closed.
        let pending = app.update(|cx| yard_app::open_window(cx, test_app(), None, None));
        app.run_until_parked();
        let second = futures::FutureExt::now_or_never(pending).expect("window open completed");
        draw(second, &mut app);
        assert_eq!(app.read(|cx| cx.windows().len()), 2);

        let mark = trace.mark();
        request_close(first, &app);
        assert_eq!(app.read(|cx| cx.windows()), vec![second]);
        assert_eq!(
            trace.span_count_since(mark.0, "last-window-closed"),
            0,
            "closing a non-last window must not open `last-window-closed`",
        );

        // Closing the remaining window runs the PlatformDefault decision for this OS.
        let mark = trace.mark();
        request_close(second, &app);
        assert!(app.read(|cx| cx.windows().is_empty()));

        #[cfg(target_os = "macos")]
        assert_last_window_decision(trace, mark, "staying alive");
        #[cfg(not(target_os = "macos"))]
        assert_last_window_decision(trace, mark, "quitting");
    });
}

#[gpui::test]
fn explicit_quit_and_keep_alive_policies_override_platform_default(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        // Explicit `Quit` quits on every system (including macOS).
        {
            fn policy_in_init(cx: &mut App, _: &Extension) {
                yard_shell::set_last_window_policy(cx, LastWindowPolicy::Quit);
            }

            let temp = TempDir::new();
            let paths = Paths::under(temp.path());
            let mut app = cx.new_app();
            let window = boot_with(
                &mut app,
                &paths,
                &[("tour", tour_extension), ("policy", policy_in_init)],
                TrayBackend::memory(),
            );
            assert_eq!(
                app.read(yard_shell::last_window_policy),
                LastWindowPolicy::Quit,
                "policy set during extension init must persist",
            );

            let mark = trace.mark();
            request_close(window, &app);
            assert!(app.read(|cx| cx.windows().is_empty()));
            assert_last_window_decision(trace, mark, "quitting");
        }

        // Explicit `KeepAlive` stays alive on every system (including Linux and Windows).
        {
            let temp = TempDir::new();
            let paths = Paths::under(temp.path());
            let mut app = cx.new_app();
            let window = boot(&mut app, &paths);
            app.update(|cx| yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive));
            assert_eq!(
                app.read(yard_shell::last_window_policy),
                LastWindowPolicy::KeepAlive,
            );

            let mark = trace.mark();
            request_close(window, &app);
            assert!(app.read(|cx| cx.windows().is_empty()));
            assert_last_window_decision(trace, mark, "staying alive");
        }
    });
}

#[gpui::test]
fn keep_alive_from_one_extension_overrides_policy_until_cleared(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        // Under `Quit`, one extension holding keep-alive keeps the app alive until cleared.
        {
            let temp = TempDir::new();
            let paths = Paths::under(temp.path());
            let mut app = cx.new_app();
            let window = boot(&mut app, &paths);
            let ext = alpha(&app);

            app.update(|cx| {
                yard_shell::set_last_window_policy(cx, LastWindowPolicy::Quit);
                ext.set_keep_alive(true, cx);
            });

            let mark = trace.mark();
            request_close(window, &app);
            assert!(app.read(|cx| cx.windows().is_empty()));
            assert_last_window_decision(trace, mark, "staying alive");

            // Reopen, clear keep-alive, and close again: now the Quit policy takes effect.
            app.update(yard_shell::reopen);
            app.run_until_parked();
            let reopened = app.read(|cx| {
                assert_eq!(cx.windows().len(), 1);
                cx.windows()[0]
            });
            draw(reopened, &mut app);

            app.update(|cx| ext.set_keep_alive(false, cx));
            let mark = trace.mark();
            request_close(reopened, &app);
            assert!(app.read(|cx| cx.windows().is_empty()));
            assert_last_window_decision(trace, mark, "quitting");
        }

        // Under `PlatformDefault`, keep-alive also keeps the app alive on every OS.
        {
            let temp = TempDir::new();
            let paths = Paths::under(temp.path());
            let mut app = cx.new_app();
            let window = boot(&mut app, &paths);
            let ext = alpha(&app);

            app.update(|cx| ext.set_keep_alive(true, cx));
            let mark = trace.mark();
            request_close(window, &app);
            assert!(app.read(|cx| cx.windows().is_empty()));
            assert_last_window_decision(trace, mark, "staying alive");
        }
    });
}

#[gpui::test]
fn two_extensions_stay_alive_when_only_one_clears(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let mut app = cx.new_app();
        let window = boot(&mut app, &paths);
        let first = alpha(&app);
        let second = beta(&app);

        app.update(|cx| {
            yard_shell::set_last_window_policy(cx, LastWindowPolicy::Quit);
            first.set_keep_alive(true, cx);
            second.set_keep_alive(true, cx);
            // Only the first extension clears; the second still keeps the app alive.
            first.set_keep_alive(false, cx);
        });

        let mark = trace.mark();
        request_close(window, &app);
        assert!(app.read(|cx| cx.windows().is_empty()));
        assert_last_window_decision(trace, mark, "staying alive");

        // Reopen, clear the second extension too, and close again: now the app quits.
        app.update(yard_shell::reopen);
        app.run_until_parked();
        let reopened = app.read(|cx| {
            assert_eq!(cx.windows().len(), 1);
            cx.windows()[0]
        });
        draw(reopened, &mut app);

        app.update(|cx| second.set_keep_alive(false, cx));
        let mark = trace.mark();
        request_close(reopened, &app);
        assert!(app.read(|cx| cx.windows().is_empty()));
        assert_last_window_decision(trace, mark, "quitting");
    });
}

#[gpui::test]
fn close_guard_refusing_prevents_close_and_allowing_runs_last_window_decision(
    cx: &mut TestAppContext,
) {
    captured(cx, |cx, trace| {
        // Under `Quit`: refuse keeps the window open without running the decision;
        // allow closes it and runs the decision once without re-running the guard.
        {
            let temp = TempDir::new();
            let paths = Paths::under(temp.path());
            let mut app = cx.new_app();
            let window = boot(&mut app, &paths);
            let ext = alpha(&app);

            let allow = Rc::new(Cell::new(false));
            let intents = Rc::new(RefCell::new(Vec::new()));
            let allow_cb = allow.clone();
            let intents_cb = intents.clone();
            app.update(|cx| {
                yard_shell::set_last_window_policy(cx, LastWindowPolicy::Quit);
                ext.on_close_request(cx, move |intent, _, _| {
                    intents_cb.borrow_mut().push(intent);
                    if allow_cb.get() {
                        CloseDecision::Allow
                    } else {
                        CloseDecision::Cancel
                    }
                });
            });

            let mark = trace.mark();
            request_close(window, &app);
            assert_eq!(
                app.read(|cx| cx.windows()),
                vec![window],
                "a refusing close guard must keep the last window open",
            );
            assert_eq!(*intents.borrow(), [CloseIntent::CloseWindow]);
            assert_eq!(
                trace.span_count_since(mark.0, "last-window-closed"),
                0,
                "a refused close must not enter `last-window-closed`",
            );

            allow.set(true);
            let mark = trace.mark();
            request_close(window, &app);
            assert!(app.read(|cx| cx.windows().is_empty()));
            assert_eq!(
                *intents.borrow(),
                [CloseIntent::CloseWindow, CloseIntent::CloseWindow],
                "quitting from last-window-closed must not re-run the close guard",
            );
            assert_last_window_decision(trace, mark, "quitting");
        }

        // Under `KeepAlive`: an allowing close guard closes the window and stays alive.
        {
            let temp = TempDir::new();
            let paths = Paths::under(temp.path());
            let mut app = cx.new_app();
            let window = boot(&mut app, &paths);
            let ext = alpha(&app);

            let guard_calls = Rc::new(Cell::new(0usize));
            let guard_calls_cb = guard_calls.clone();
            app.update(|cx| {
                yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive);
                ext.on_close_request(cx, move |intent, _, _| {
                    assert_eq!(intent, CloseIntent::CloseWindow);
                    guard_calls_cb.set(guard_calls_cb.get() + 1);
                    CloseDecision::Allow
                });
            });

            let mark = trace.mark();
            request_close(window, &app);
            assert!(app.read(|cx| cx.windows().is_empty()));
            assert_eq!(guard_calls.get(), 1);
            assert_last_window_decision(trace, mark, "staying alive");
        }
    });
}

// ---------------------------------------------------------------------------
// 2. Reopening
// ---------------------------------------------------------------------------

#[gpui::test]
fn reopen_after_last_window_closed_restores_layout_and_node_state(cx: &mut TestAppContext) {
    captured(cx, |cx, _| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let mut app = cx.new_app();
        let window = boot(&mut app, &paths);
        let host = tour(&app);

        app.update(|cx| yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive));

        // Switch to the named layout (which hides `c`), hide `a` in its user
        // layer, and set card `b`'s state before closing the last window.
        window
            .update(&mut app, |_, window, cx| {
                host.show_layout(window, cx, "tour.alt");
            })
            .unwrap();
        app.run_until_parked();
        app.update(|cx| host.set_hidden(cx, "a", true));
        draw(window, &mut app);
        set_card_count(&mut app, "b", 77);

        assert!(is_node_hidden(&app, "a"));
        assert!(!is_node_hidden(&app, "b"));
        assert!(is_node_hidden(&app, "c"));
        assert_eq!(card_count(&app, "b"), 77);

        request_close(window, &app);
        assert!(app.read(|cx| cx.windows().is_empty()));

        app.update(yard_shell::reopen);
        app.run_until_parked();
        let reopened = app.read(|cx| {
            let windows = cx.windows();
            assert_eq!(windows.len(), 1, "reopen must open exactly one window");
            windows[0]
        });
        assert_ne!(reopened, window);
        draw(reopened, &mut app);

        let shown_layout = reopened
            .update(&mut app, |_, window, cx| {
                yard_shell::shown_layout(cx, window).to_string()
            })
            .unwrap();
        assert_eq!(
            shown_layout, "tour.alt",
            "reopened window must restore the last window's named layout",
        );
        assert!(
            is_node_hidden(&app, "a"),
            "reopened window must restore the last window's user layer",
        );
        assert!(
            is_node_hidden(&app, "c"),
            "reopened window must keep the named layout's hidden node `c`",
        );
        assert!(!is_node_hidden(&app, "b"));
        assert_eq!(
            card_count(&app, "b"),
            77,
            "reopened window must restore the last window's node state",
        );
    });
}

#[gpui::test]
fn reopen_with_no_kept_window_opens_a_fresh_window(cx: &mut TestAppContext) {
    captured(cx, |cx, _| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let mut app = cx.new_app();

        // Initialize the application without opening an initial window so there
        // is no open window and no kept session window.
        init_only(
            &mut app,
            &paths,
            &[("tour", tour_extension)],
            TrayBackend::memory(),
        );
        assert!(app.read(|cx| cx.windows().is_empty()));

        app.update(yard_shell::reopen);
        app.run_until_parked();
        let opened = app.read(|cx| {
            let windows = cx.windows();
            assert_eq!(
                windows.len(),
                1,
                "reopen with no kept window must open one fresh window",
            );
            windows[0]
        });
        draw(opened, &mut app);

        let shown_layout = opened
            .update(&mut app, |_, window, cx| {
                yard_shell::shown_layout(cx, window).to_string()
            })
            .unwrap();
        assert_eq!(shown_layout, "yard.default");
        assert!(!is_node_hidden(&app, "a"));
        assert!(!is_node_hidden(&app, "b"));
        assert!(!is_node_hidden(&app, "c"));
        assert_eq!(card_count(&app, "a"), 0);
    });
}

#[gpui::test]
fn reopen_with_a_window_open_does_nothing(cx: &mut TestAppContext) {
    captured(cx, |cx, _| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let mut app = cx.new_app();
        let initial = boot(&mut app, &paths);

        app.update(yard_shell::reopen);
        app.run_until_parked();

        assert_eq!(
            app.read(|cx| cx.windows()),
            vec![initial],
            "reopen while a window is open must not open another window",
        );
    });
}

#[gpui::test]
fn reopened_window_is_main_and_saves_layout_and_window_json(cx: &mut TestAppContext) {
    captured(cx, |cx, _| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let mut app = cx.new_app();
        let initial = boot(&mut app, &paths);
        let host = tour(&app);

        app.update(|cx| yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive));

        // Save initial layout and bounds on the first window, then close it.
        app.update(|cx| host.set_hidden(cx, "a", true));
        app.simulate_window_resize(initial, size(px(900.), px(550.)));
        settle(&app, Duration::from_millis(500));

        request_close(initial, &app);
        assert!(app.read(|cx| cx.windows().is_empty()));

        // Reopen and verify the reopened window acts as the main window.
        app.update(yard_shell::reopen);
        app.run_until_parked();
        let reopened = app.read(|cx| {
            let windows = cx.windows();
            assert_eq!(windows.len(), 1);
            windows[0]
        });
        draw(reopened, &mut app);
        assert!(
            reopened
                .update(&mut app, |_, window, _| window.is_window_active())
                .unwrap(),
            "reopened window must be active so bounds saves run",
        );

        app.update(|cx| host.set_hidden(cx, "b", true));
        app.simulate_window_resize(reopened, size(px(1080.), px(720.)));
        settle(&app, Duration::from_millis(500));

        let layout = read_json(&paths.layout_file());
        assert_eq!(layout["version"], json!(1));
        assert!(
            layout["operations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|op| op["op"] == "hide" && op["node"] == "b"),
            "reopened main window must save layout changes to layout.json: {layout}",
        );

        let window = read_json(&paths.window_file());
        assert_eq!(window["version"], json!(1));
        assert_eq!(
            window["bounds"]["width"],
            json!(1080.0),
            "reopened main window must save bounds width to window.json: {window}",
        );
        assert_eq!(
            window["bounds"]["height"],
            json!(720.0),
            "reopened main window must save bounds height to window.json: {window}",
        );
    });
}

#[gpui::test]
fn reopen_restores_closed_window_bounds(cx: &mut TestAppContext) {
    captured(cx, |cx, _| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let mut app = cx.new_app();
        let initial = boot(&mut app, &paths);
        app.update(|cx| yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive));

        // Open a window at a distinct origin and size, close the initial window so
        // this window becomes the last window, then resize it before closing.
        let custom_bounds = WindowBounds::Windowed(Bounds::new(
            point(px(120.), px(80.)),
            size(px(912.), px(640.)),
        ));
        let pending =
            app.update(|cx| yard_app::open_window(cx, test_app(), None, Some(custom_bounds)));
        app.run_until_parked();
        let custom = futures::FutureExt::now_or_never(pending).expect("window open completed");
        draw(custom, &mut app);
        request_close(initial, &app);
        assert_eq!(app.read(|cx| cx.windows()), vec![custom]);

        app.simulate_window_resize(custom, size(px(940.), px(620.)));
        app.run_until_parked();
        let closed_bounds = custom
            .update(&mut app, |_, window, _| window.inner_window_bounds())
            .unwrap();
        assert_eq!(
            closed_bounds,
            WindowBounds::Windowed(Bounds::new(
                point(px(120.), px(80.)),
                size(px(940.), px(620.)),
            )),
            "window bounds before close must match the custom origin and resized dimensions",
        );

        request_close(custom, &app);
        assert!(app.read(|cx| cx.windows().is_empty()));

        app.update(yard_shell::reopen);
        app.run_until_parked();
        let reopened = app.read(|cx| {
            let windows = cx.windows();
            assert_eq!(windows.len(), 1);
            windows[0]
        });
        draw(reopened, &mut app);

        let reopened_bounds = reopened
            .update(&mut app, |_, window, _| window.inner_window_bounds())
            .unwrap();
        assert_eq!(
            reopened_bounds, closed_bounds,
            "the reopened window's bounds must equal the closed window's bounds",
        );
    });
}

#[gpui::test]
fn back_to_back_reopen_while_windowless_opens_one_window(cx: &mut TestAppContext) {
    captured(cx, |cx, _| {
        // Case 1: with a kept window after closing the last window.
        {
            let temp = TempDir::new();
            let paths = Paths::under(temp.path());
            let mut app = cx.new_app();
            let window = boot(&mut app, &paths);
            app.update(|cx| yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive));

            request_close(window, &app);
            assert!(app.read(|cx| cx.windows().is_empty()));

            app.update(|cx| {
                yard_shell::reopen(cx);
                yard_shell::reopen(cx);
            });
            app.run_until_parked();

            assert_eq!(
                app.read(|cx| cx.windows().len()),
                1,
                "two back-to-back reopen calls while windowless (with kept window) must open exactly one window",
            );
        }

        // Case 2: with no kept window (fresh windowless app).
        {
            let temp = TempDir::new();
            let paths = Paths::under(temp.path());
            let mut app = cx.new_app();
            init_only(
                &mut app,
                &paths,
                &[("tour", tour_extension)],
                TrayBackend::memory(),
            );
            assert!(app.read(|cx| cx.windows().is_empty()));

            app.update(|cx| {
                yard_shell::reopen(cx);
                yard_shell::reopen(cx);
            });
            app.run_until_parked();

            assert_eq!(
                app.read(|cx| cx.windows().len()),
                1,
                "two back-to-back reopen calls while windowless (no kept window) must open exactly one window",
            );
        }
    });
}

// ---------------------------------------------------------------------------
// 3. Actions while windowless (including with GPUI's stale active handle)
// ---------------------------------------------------------------------------

#[gpui::test]
fn new_window_with_no_window_open_opens_one(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let mut app = cx.new_app();
        let initial = boot(&mut app, &paths);

        app.update(|cx| yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive));
        assert!(
            initial
                .update(&mut app, |_, window, _| window.is_window_active())
                .unwrap(),
            "window must be active before closing so GPUI retains its stale active handle",
        );

        // Close without deactivating the window, then dispatch `yard::NewWindow` directly.
        request_close(initial, &app);
        assert!(app.read(|cx| cx.windows().is_empty()));

        let (_, event_mark) = trace.mark();
        let diag_mark = diagnostic_errors().len();
        app.update(|cx| yard_shell::dispatch_action(cx, &NewWindow));
        app.run_until_parked();

        assert_no_errors_since(
            trace,
            event_mark,
            diag_mark,
            "direct NewWindow with stale active handle",
        );
        let opened = app.read(|cx| {
            let windows = cx.windows();
            assert_eq!(
                windows.len(),
                1,
                "dispatching NewWindow with no live window must reach the application and open one window",
            );
            windows[0]
        });
        draw(opened, &mut app);
    });
}

#[gpui::test]
fn tray_new_window_with_no_window_open_opens_one(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let tray_backend = TrayBackend::memory();
        let mut app = cx.new_app();
        let initial = boot_with(
            &mut app,
            &paths,
            &[("tour", tour_extension), ("alpha", alpha_extension)],
            tray_backend.clone(),
        );
        let ext = alpha(&app);

        app.update(|cx| {
            yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive);
            ext.set_tray(
                Tray::new(TrayIcon::png(ONE_PIXEL_PNG))
                    .menu(vec![MenuItem::action("New Window", NewWindow)]),
                cx,
            )
            .expect("memory tray installs");
        });
        assert!(
            initial
                .update(&mut app, |_, window, _| window.is_window_active())
                .unwrap(),
            "window must be active before closing so GPUI retains its stale active handle",
        );

        // Close without deactivating the window, then trigger tray menu "New Window".
        request_close(initial, &app);
        assert!(app.read(|cx| cx.windows().is_empty()));

        let (_, event_mark) = trace.mark();
        let diag_mark = diagnostic_errors().len();
        tray_backend.simulate_menu(&[0]);
        app.run_until_parked();

        assert_no_errors_since(
            trace,
            event_mark,
            diag_mark,
            "tray NewWindow with stale active handle",
        );
        let opened = app.read(|cx| {
            let windows = cx.windows();
            assert_eq!(
                windows.len(),
                1,
                "tray menu NewWindow with no live window must reach the application and open one window",
            );
            windows[0]
        });
        draw(opened, &mut app);
    });
}

fn dispatch_quit_until_quitting(app: &mut TestAppContext, trace: &Trace, context: &str) {
    const MAX_QUIT_ATTEMPTS: usize = 3;
    let mut last_detail = String::new();
    for attempt in 1..=MAX_QUIT_ATTEMPTS {
        let (_, event_mark) = trace.mark();
        let diag_mark = diagnostic_errors().len();
        app.update(|cx| yard_shell::dispatch_action(cx, &Quit));
        app.run_until_parked();

        assert_no_errors_since(trace, event_mark, diag_mark, context);

        let events = trace.events_in_span_since(event_mark, "app-quit");
        let debug_messages: Vec<&str> = events
            .iter()
            .filter(|event| event.level == tracing::Level::DEBUG)
            .map(|event| event.message.as_str())
            .collect();
        let drain_results: Vec<String> = events
            .iter()
            .filter(|event| {
                event.level == tracing::Level::DEBUG && event.message == "save drain finished"
            })
            .map(|event| {
                event
                    .fields
                    .get("result")
                    .cloned()
                    .unwrap_or_else(|| "<missing>".to_owned())
            })
            .collect();
        if debug_messages.contains(&"quitting") {
            return;
        }
        let cancelled = events
            .iter()
            .any(|event| event.level == tracing::Level::INFO && event.message == "cancelled");
        last_detail = format!(
            "attempt {attempt}/{MAX_QUIT_ATTEMPTS}: debug={debug_messages:#?}, drain_results={drain_results:?}, cancelled={cancelled}"
        );
        if cancelled && drain_results.last().map(String::as_str) == Some("timeout") {
            continue;
        }
        panic!(
            "yard::Quit with no live window must reach the application and quit ({last_detail})"
        );
    }
    panic!(
        "yard::Quit with no live window was cancelled by drain timeout after {MAX_QUIT_ATTEMPTS} attempts ({last_detail})"
    );
}

#[gpui::test]
fn quit_with_no_window_open_reaches_application_without_error(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let mut app = cx.new_app();
        let initial = boot(&mut app, &paths);

        app.update(|cx| yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive));
        assert!(
            initial
                .update(&mut app, |_, window, _| window.is_window_active())
                .unwrap(),
            "window must be active before closing so GPUI retains its stale active handle",
        );

        // Close without deactivating the window, then dispatch `yard::Quit`.
        request_close(initial, &app);
        assert!(app.read(|cx| cx.windows().is_empty()));

        dispatch_quit_until_quitting(&mut app, trace, "direct Quit with stale active handle");
    });
}

#[gpui::test]
fn new_window_with_a_window_open_opens_a_second_window(cx: &mut TestAppContext) {
    captured(cx, |cx, _| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let mut app = cx.new_app();
        let _initial = boot(&mut app, &paths);

        app.update(|cx| yard_shell::dispatch_action(cx, &NewWindow));
        app.run_until_parked();
        assert_eq!(
            app.read(|cx| cx.windows().len()),
            2,
            "NewWindow with a window open must open a second window",
        );
    });
}

// ---------------------------------------------------------------------------
// 4. Data while windowless (`layout.json`, `state.json`, `session.json`)
// ---------------------------------------------------------------------------

#[gpui::test]
fn layout_state_and_session_changes_before_last_window_close_are_on_disk_while_windowless(
    cx: &mut TestAppContext,
) {
    captured(cx, |cx, _| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let layout_file = paths.layout_file();
        let state_file = paths.state_file();
        let session_file = paths.session_file();
        let mut app = cx.new_app();
        let window = boot(&mut app, &paths);
        let host = tour(&app);

        app.update(|cx| yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive));
        assert!(!layout_file.exists());
        assert!(!state_file.exists());

        // Make a layout change and a state change right before closing the last
        // window, before the debounced save timers expire.
        app.update(|cx| host.set_hidden(cx, "a", true));
        set_card_count(&mut app, "a", 123);
        request_close(window, &app);
        assert!(app.read(|cx| cx.windows().is_empty()));

        // Let the debounce timers fire while the application stays alive and windowless.
        settle(&app, Duration::from_secs(1));
        assert!(app.read(|cx| cx.windows().is_empty()));

        assert!(
            layout_file.exists(),
            "layout.json must be on disk while staying alive windowless",
        );
        let saved_layout = read_json(&layout_file);
        assert_eq!(saved_layout["version"], json!(1));
        assert!(
            saved_layout["operations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|op| op["op"] == "hide" && op["node"] == "a"),
            "layout.json while windowless must hold the pre-close hide op: {saved_layout}",
        );

        assert!(
            state_file.exists(),
            "pending state.json change must be written to disk while staying alive windowless",
        );
        let saved_state = read_json(&state_file);
        assert_eq!(saved_state["version"], json!(1));
        assert_eq!(
            saved_state["windows"][0]["a"]["state"]["count"],
            json!(123),
            "state.json written while windowless must hold the pre-close change: {saved_state}",
        );

        assert!(
            session_file.exists(),
            "session.json must be on disk while staying alive windowless",
        );
        let saved_session = read_json(&session_file);
        assert_eq!(saved_session["version"], json!(1));
        let session_windows = saved_session["windows"].as_array().unwrap();
        assert_eq!(
            session_windows.len(),
            1,
            "session.json while windowless must keep the last closed window: {saved_session}",
        );
        assert!(
            session_windows[0]["layers"]["yard.default"]
                .as_array()
                .unwrap()
                .iter()
                .any(|op| op["op"] == "hide" && op["node"] == "a"),
            "session.json while windowless must hold the pre-close layout change: {saved_session}",
        );

        // Saving while windowless must not discard the kept layout or state needed for a later reopen.
        app.update(yard_shell::reopen);
        app.run_until_parked();
        let reopened = app.read(|cx| {
            let windows = cx.windows();
            assert_eq!(windows.len(), 1);
            windows[0]
        });
        draw(reopened, &mut app);
        assert!(
            is_node_hidden(&app, "a"),
            "reopening after a windowless save must still restore the layout",
        );
        assert_eq!(
            card_count(&app, "a"),
            123,
            "reopening after a windowless state.json save must still restore node state",
        );
    });
}

#[gpui::test]
fn quitting_while_windowless_flushes_layout_state_and_session(cx: &mut TestAppContext) {
    captured(cx, |cx, _| {
        // Case 1: quit immediately while windowless before debounce timers expire.
        {
            let temp = TempDir::new();
            let paths = Paths::under(temp.path());
            let layout_file = paths.layout_file();
            let state_file = paths.state_file();
            let session_file = paths.session_file();
            let mut app = cx.new_app();
            let window = boot(&mut app, &paths);
            let host = tour(&app);

            app.update(|cx| yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive));

            app.update(|cx| host.set_hidden(cx, "b", true));
            set_card_count(&mut app, "a", 234);
            request_close(window, &app);
            assert!(app.read(|cx| cx.windows().is_empty()));

            // Without advancing the clock, debounced state and session saves have not fired yet.
            assert!(
                !state_file.exists(),
                "state.json must not yet be written before its debounce or quit flush",
            );
            assert!(
                !session_file.exists(),
                "session.json must not yet be written before its debounce or quit flush",
            );

            // Quitting while windowless must flush them to disk immediately.
            app.quit();
            app.run_until_parked();

            let saved_layout = read_json(&layout_file);
            assert_eq!(saved_layout["version"], json!(1));
            assert!(
                saved_layout["operations"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|op| op["op"] == "hide" && op["node"] == "b"),
                "layout.json after windowless quit must hold the layout change: {saved_layout}",
            );

            let saved_state = read_json(&state_file);
            assert_eq!(saved_state["version"], json!(1));
            assert_eq!(
                saved_state["windows"][0]["a"]["state"]["count"],
                json!(234),
                "quitting while windowless must flush pending state.json: {saved_state}",
            );

            let saved_session = read_json(&session_file);
            assert_eq!(saved_session["version"], json!(1));
            let session_windows = saved_session["windows"].as_array().unwrap();
            assert_eq!(
                session_windows.len(),
                1,
                "quitting while windowless must flush the kept window to session.json: {saved_session}",
            );
            assert!(
                session_windows[0]["layers"]["yard.default"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|op| op["op"] == "hide" && op["node"] == "b"),
                "flushed session.json must hold the pre-close layout change: {saved_session}",
            );
        }

        // Case 2: quit while windowless after debounced saves already ran must preserve them.
        {
            let temp = TempDir::new();
            let paths = Paths::under(temp.path());
            let layout_file = paths.layout_file();
            let state_file = paths.state_file();
            let session_file = paths.session_file();
            let mut app = cx.new_app();
            let window = boot(&mut app, &paths);
            let host = tour(&app);

            app.update(|cx| yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive));

            app.update(|cx| host.set_hidden(cx, "c", true));
            set_card_count(&mut app, "a", 345);
            request_close(window, &app);
            assert!(app.read(|cx| cx.windows().is_empty()));

            settle(&app, Duration::from_secs(1));
            app.quit();
            app.run_until_parked();

            let saved_layout = read_json(&layout_file);
            assert!(
                saved_layout["operations"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|op| op["op"] == "hide" && op["node"] == "c"),
                "layout.json must retain the layout change after windowless quit: {saved_layout}",
            );

            let saved_state = read_json(&state_file);
            assert_eq!(
                saved_state["windows"][0]["a"]["state"]["count"],
                json!(345),
                "quitting after a windowless state save must not overwrite state.json with empty windows: {saved_state}",
            );

            let saved_session = read_json(&session_file);
            let session_windows = saved_session["windows"].as_array().unwrap();
            assert_eq!(
                session_windows.len(),
                1,
                "quitting after a windowless session save must keep the last window: {saved_session}",
            );
            assert!(
                session_windows[0]["layers"]["yard.default"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|op| op["op"] == "hide" && op["node"] == "c"),
                "session.json after windowless quit must keep the layout change: {saved_session}",
            );
        }
    });
}

#[gpui::test]
fn version_99_state_json_stays_byte_for_byte_while_windowless_and_on_quit(cx: &mut TestAppContext) {
    captured(cx, |cx, _| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let state_file = paths.state_file();
        let original = br#"{ "version": 99, "windows": [], "future": "keep-state-bytes" }
"#;
        write_bytes(&state_file, original);

        let mut app = cx.new_app();
        let window = boot(&mut app, &paths);
        let host = tour(&app);
        app.update(|cx| yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive));

        assert_eq!(fs::read(&state_file).unwrap(), original);
        assert!(!corrupt_backup_path(&state_file).exists());

        // Mutate layout and state, close the last window, and let windowless saves run.
        app.update(|cx| host.set_hidden(cx, "a", true));
        set_card_count(&mut app, "a", 123);
        request_close(window, &app);
        assert!(app.read(|cx| cx.windows().is_empty()));

        settle(&app, Duration::from_secs(1));
        assert_eq!(
            fs::read(&state_file).unwrap(),
            original,
            "state.json with version 99 must stay byte for byte after windowless debounced save",
        );
        assert!(!corrupt_backup_path(&state_file).exists());

        // Reopen, mutate state again, close again, and quit while windowless.
        app.update(yard_shell::reopen);
        app.run_until_parked();
        let reopened = app.read(|cx| {
            let windows = cx.windows();
            assert_eq!(windows.len(), 1);
            windows[0]
        });
        draw(reopened, &mut app);

        set_card_count(&mut app, "a", 456);
        request_close(reopened, &app);
        assert!(app.read(|cx| cx.windows().is_empty()));

        app.quit();
        app.run_until_parked();
        assert_eq!(
            fs::read(&state_file).unwrap(),
            original,
            "state.json with version 99 must stay byte for byte after windowless quit flush",
        );
        assert!(!corrupt_backup_path(&state_file).exists());
    });
}

// ---------------------------------------------------------------------------
// 5. Single instance (Linux/Windows path)
// ---------------------------------------------------------------------------

#[gpui::test]
fn single_instance_request_with_no_window_open_reopens_window(cx: &mut TestAppContext) {
    captured(cx, |cx, _| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let mut app = cx.new_app();
        let window = boot(&mut app, &paths);
        let host = tour(&app);

        let (requests, received) = futures::channel::mpsc::unbounded();
        app.update(|cx| {
            yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive);
            yard_shell::handle_instance_requests(cx, received, "northstar");
        });

        // Mutate layout and node state, then close the last window.
        app.update(|cx| host.set_hidden(cx, "a", true));
        draw(window, &mut app);
        set_card_count(&mut app, "b", 55);
        request_close(window, &app);
        assert!(app.read(|cx| cx.windows().is_empty()));

        // A second launch with no arguments sends an empty request and reopens the window.
        requests
            .unbounded_send(yard_shell::encode_request(&[]).unwrap())
            .unwrap();
        app.run_until_parked();

        let reopened = app.read(|cx| {
            let windows = cx.windows();
            assert_eq!(
                windows.len(),
                1,
                "single-instance request while windowless must reopen one window",
            );
            windows[0]
        });
        draw(reopened, &mut app);
        assert!(
            is_node_hidden(&app, "a"),
            "single-instance reopen must restore the kept window's layout",
        );
        assert_eq!(
            card_count(&app, "b"),
            55,
            "single-instance reopen must restore the kept window's node state",
        );

        // Another request while a window is open activates it without opening a duplicate.
        requests
            .unbounded_send(yard_shell::encode_request(&[]).unwrap())
            .unwrap();
        app.run_until_parked();
        assert_eq!(
            app.read(|cx| cx.windows()),
            vec![reopened],
            "single-instance request with a window open must not open a second window",
        );
    });
}

#[gpui::test]
fn single_instance_relaunch_while_windowless_reopens_before_delivering_payload(
    cx: &mut TestAppContext,
) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let mut app = cx.new_app();
        let window = boot(&mut app, &paths);
        let host = tour(&app);

        let (requests, received) = futures::channel::mpsc::unbounded();
        app.update(|cx| {
            yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive);
            yard_shell::handle_instance_requests(cx, received, "northstar");
        });

        app.update(|cx| host.set_hidden(cx, "a", true));
        draw(window, &mut app);
        set_card_count(&mut app, "b", 55);
        request_close(window, &app);
        assert!(app.read(|cx| cx.windows().is_empty()));

        let (file_arg, expected_path) = test_file_arg_and_path("relaunch.labnote");
        let url_arg = "northstar://tour/relaunch".to_owned();
        let timeline_mark = trace.timeline_mark();

        requests
            .unbounded_send(yard_shell::encode_request(&[file_arg, url_arg.clone()]).unwrap())
            .unwrap();
        app.run_until_parked();

        let reopened = app.read(|cx| {
            let windows = cx.windows();
            assert_eq!(
                windows.len(),
                1,
                "windowless single-instance relaunch with payload must reopen one window",
            );
            windows[0]
        });
        draw(reopened, &mut app);

        let (opened_files, opened_urls, file_obs, url_obs) = app.read(|cx| {
            let h = cx.global::<Harness>();
            (
                h.opened_files.clone(),
                h.opened_urls.clone(),
                h.file_observations.clone(),
                h.url_observations.clone(),
            )
        });
        assert_eq!(
            opened_files,
            vec![vec![expected_path.clone()]],
            "the file batch must be delivered exactly once",
        );
        assert_eq!(
            opened_urls,
            vec![url_arg.clone()],
            "the URL must be delivered exactly once",
        );
        assert_eq!(file_obs.len(), 1, "file handler must run exactly once",);
        assert_eq!(
            file_obs[0].0, 1,
            "file handler must see an open window when it runs",
        );
        assert_eq!(url_obs.len(), 1, "URL handler must run exactly once",);
        assert_eq!(
            url_obs[0].0, 1,
            "URL handler must see an open window when it runs (window reopened first)",
        );

        let timeline = trace.timeline_since(timeline_mark);
        let reopen_pos = timeline
            .iter()
            .position(|entry| *entry == TimelineEntry::SpanEnter("app-reopen".into()))
            .unwrap_or_else(|| panic!("expected `app-reopen` in timeline: {timeline:#?}"));
        let urls_pos = timeline
            .iter()
            .position(|entry| *entry == TimelineEntry::SpanEnter("urls-open".into()))
            .unwrap_or_else(|| panic!("expected `urls-open` in timeline: {timeline:#?}"));
        let files_pos = timeline
            .iter()
            .position(|entry| *entry == TimelineEntry::SpanEnter("files-open".into()))
            .unwrap_or_else(|| panic!("expected `files-open` in timeline: {timeline:#?}"));
        assert!(
            reopen_pos < urls_pos && reopen_pos < files_pos,
            "windowless relaunch must reopen the window before delivering URLs and files: {timeline:#?}",
        );

        assert!(
            is_node_hidden(&app, "a"),
            "reopened window must restore the kept layout",
        );
        assert_eq!(
            card_count(&app, "b"),
            55,
            "reopened window must restore the kept node state",
        );
    });
}

#[gpui::test]
fn single_instance_request_with_window_open_delivers_before_activating(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let mut app = cx.new_app();
        let window = boot(&mut app, &paths);

        let (requests, received) = futures::channel::mpsc::unbounded();
        app.update(|cx| {
            yard_shell::handle_instance_requests(cx, received, "northstar");
        });

        // Deactivate the open window so we can verify delivery happens before activation.
        VisualTestContext::from_window(window, &app).deactivate_window();
        assert!(
            !window
                .update(&mut app, |_, window, _| window.is_window_active())
                .unwrap(),
            "window must be inactive before sending the request",
        );

        let (file_arg, expected_path) = test_file_arg_and_path("warm.labnote");
        let url_arg = "northstar://tour/warm".to_owned();
        let (span_mark, _) = trace.mark();
        let timeline_mark = trace.timeline_mark();

        requests
            .unbounded_send(yard_shell::encode_request(&[file_arg, url_arg.clone()]).unwrap())
            .unwrap();
        app.run_until_parked();

        assert_eq!(
            app.read(|cx| cx.windows()),
            vec![window],
            "request with a window already open must not open another window",
        );
        assert_eq!(
            trace.span_count_since(span_mark, "app-reopen"),
            0,
            "request with a window already open must not call reopen",
        );

        let (opened_files, opened_urls, file_obs, url_obs) = app.read(|cx| {
            let h = cx.global::<Harness>();
            (
                h.opened_files.clone(),
                h.opened_urls.clone(),
                h.file_observations.clone(),
                h.url_observations.clone(),
            )
        });
        assert_eq!(opened_files, vec![vec![expected_path]]);
        assert_eq!(opened_urls, vec![url_arg]);
        assert!(
            !url_obs[0].1,
            "with a window already open, URL delivery must run before window activation",
        );
        assert!(
            !file_obs[0].1,
            "with a window already open, file delivery must run before window activation",
        );
        assert!(
            window
                .update(&mut app, |_, window, _| window.is_window_active())
                .unwrap(),
            "the open window must be activated after payload delivery",
        );

        let timeline = trace.timeline_since(timeline_mark);
        let urls_pos = timeline
            .iter()
            .position(|entry| *entry == TimelineEntry::SpanEnter("urls-open".into()))
            .unwrap_or_else(|| panic!("expected `urls-open` in timeline: {timeline:#?}"));
        let files_pos = timeline
            .iter()
            .position(|entry| *entry == TimelineEntry::SpanEnter("files-open".into()))
            .unwrap_or_else(|| panic!("expected `files-open` in timeline: {timeline:#?}"));
        let activate_pos = timeline
            .iter()
            .position(|entry| *entry == TimelineEntry::DebugEvent("activation requested".into()))
            .unwrap_or_else(|| {
                panic!("expected `activation requested` in timeline: {timeline:#?}")
            });
        assert!(
            urls_pos < activate_pos && files_pos < activate_pos,
            "with a window open, delivery must happen before activation: {timeline:#?}",
        );
    });
}

#[gpui::test]
fn single_instance_relaunch_with_one_refusal_waits_for_retry_and_preserves_order(
    cx: &mut TestAppContext,
) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let mut app = cx.new_app();
        let window = boot(&mut app, &paths);

        let (requests, received) = futures::channel::mpsc::unbounded();
        app.update(|cx| {
            yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive);
            yard_shell::handle_instance_requests(cx, received, "northstar");
        });

        request_close(window, &app);
        assert!(app.read(|cx| cx.windows().is_empty()));

        let (first_file_arg, first_path) = test_file_arg_and_path("first.labnote");
        let (second_file_arg, second_path) = test_file_arg_and_path("second.labnote");
        let first_url = "northstar://tour/first".to_owned();
        let second_url = "northstar://tour/second".to_owned();
        let (span_mark, event_mark) = trace.mark();

        app.update(yard_app::refuse_window_creation);
        requests
            .unbounded_send(
                yard_shell::encode_request(&[first_file_arg, first_url.clone()]).unwrap(),
            )
            .unwrap();
        requests
            .unbounded_send(
                yard_shell::encode_request(&[second_file_arg, second_url.clone()]).unwrap(),
            )
            .unwrap();
        app.run_until_parked();

        assert_eq!(
            app.read(|cx| cx.windows().len()),
            1,
            "relaunch with one refusal must fall back to opening one window",
        );

        let (opened_files, opened_urls, file_obs, url_obs) = app.read(|cx| {
            let h = cx.global::<Harness>();
            (
                h.opened_files.clone(),
                h.opened_urls.clone(),
                h.file_observations.clone(),
                h.url_observations.clone(),
            )
        });
        assert_eq!(
            opened_files,
            vec![vec![first_path], vec![second_path]],
            "queued relaunch file requests must deliver in FIFO order after retry succeeds",
        );
        assert_eq!(
            opened_urls,
            vec![first_url, second_url],
            "queued relaunch URL requests must deliver in FIFO order after retry succeeds",
        );
        assert!(
            file_obs.iter().all(|(count, _, _)| *count == 1)
                && url_obs.iter().all(|(count, _, _)| *count == 1),
            "every relaunch delivery must see an open window: files={file_obs:?} urls={url_obs:?}",
        );

        assert_eq!(
            trace.span_count_since(span_mark, "instance-request"),
            2,
            "each request gets its own instance-request span",
        );
        let captured = trace.0.lock().unwrap();
        let instance_events: Vec<_> = captured.events[event_mark..]
            .iter()
            .filter(|event| {
                event.level == tracing::Level::WARN
                    && event.message == "could not reopen a window for the instance request"
            })
            .collect();
        assert!(
            instance_events.is_empty(),
            "one refusal followed by retry success must not warn as failed: {instance_events:#?}",
        );
        let delivery_spans: Vec<_> = captured.spans.range((span_mark + 1)..).collect();
        assert!(
            delivery_spans
                .iter()
                .filter(|(_, span)| span.name == "files-open")
                .count()
                == 2,
            "both file requests must enter files-open spans",
        );
    });
}

#[gpui::test]
fn queued_launches_reopen_after_deferred_host_close(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        for count in [2, 3] {
            let temp = TempDir::new();
            let mut app = cx.new_app();
            let window = boot(&mut app, &Paths::under(temp.path()));
            let (requests, received) = futures::channel::mpsc::unbounded();
            app.update(|cx| {
                yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive);
                cx.global_mut::<Harness>().close_after_file = true;
                yard_shell::handle_instance_requests(cx, received, "northstar");
            });
            request_close(window, &app);
            let (mark, _) = trace.mark();
            let mut expected = Vec::new();
            for i in 0..count {
                let (arg, path) = test_file_arg_and_path(&format!("launch-{i}.labnote"));
                expected.push(vec![path]);
                requests
                    .unbounded_send(yard_shell::encode_request(&[arg]).unwrap())
                    .unwrap();
            }
            app.run_until_parked();
            app.read(|cx| {
                let harness = cx.global::<Harness>();
                assert_eq!(harness.opened_files, expected);
                assert!(harness.file_observations.iter().all(|(n, _, _)| *n == 1));
                assert!(cx.windows().is_empty());
            });
            assert_eq!(trace.span_count_since(mark, "window-open"), count);
        }
    });
}

#[gpui::test]
fn queued_launches_reopen_after_unrelated_extension_refusal(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let mut app = cx.new_app();
        let window = boot(&mut app, &Paths::under(temp.path()));
        let (requests, received) = futures::channel::mpsc::unbounded();
        app.update(|cx| {
            yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive);
            yard_shell::handle_instance_requests(cx, received, "northstar");
        });
        request_close(window, &app);
        let (mark, _) = trace.mark();
        let ext = tour(&app);
        let mut expected = Vec::new();
        let pending = app.update(|cx| {
            yard_app::refuse_window_creation(cx);
            let task = ext.open_window(cx, Default::default()).unwrap();
            for name in ["first.labnote", "second.labnote"] {
                let (arg, path) = test_file_arg_and_path(name);
                expected.push(vec![path]);
                requests
                    .unbounded_send(yard_shell::encode_request(&[arg]).unwrap())
                    .unwrap();
            }
            task
        });
        app.run_until_parked();
        assert!(matches!(
            futures::FutureExt::now_or_never(pending),
            Some(Err(yard_shell::WindowOpenError::Platform))
        ));
        app.read(|cx| {
            assert_eq!(cx.global::<Harness>().opened_files, expected);
            assert_eq!(cx.windows().len(), 1);
        });
        assert_eq!(trace.span_count_since(mark, "window-open"), 2);
    });
}

#[gpui::test]
fn empty_launch_activates_the_host_after_a_pending_open(cx: &mut TestAppContext) {
    check_pending_activation(cx, false);
}

#[gpui::test]
fn empty_launch_queued_behind_reopen_activates_live_window(cx: &mut TestAppContext) {
    check_pending_activation(cx, true);
}

fn check_pending_activation(cx: &mut TestAppContext, file_first: bool) {
    captured(cx, |cx, _| {
        let temp = TempDir::new();
        let mut app = cx.new_app();
        let window = boot(&mut app, &Paths::under(temp.path()));
        let (requests, received) = futures::channel::mpsc::unbounded();
        app.update(|cx| {
            yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive);
            yard_shell::handle_instance_requests(cx, received, "northstar");
        });
        request_close(window, &app);
        let held = app.update(yard_shell::begin_window_open);
        let (arg, path) = test_file_arg_and_path("activation.labnote");
        let args = if file_first { vec![arg] } else { Vec::new() };
        requests
            .unbounded_send(yard_shell::encode_request(&args).unwrap())
            .unwrap();
        app.run_until_parked();
        let task = app.update(|cx| yard_app::open_window(cx, test_app(), None, None));
        app.run_until_parked();
        let host = futures::FutureExt::now_or_never(task).unwrap();
        VisualTestContext::from_window(host, &app).deactivate_window();
        if file_first {
            requests
                .unbounded_send(yard_shell::encode_request(&[]).unwrap())
                .unwrap();
        }
        app.run_until_parked();
        assert!(!app.read(live_active_window));
        app.update(|cx| held.settle(cx));
        app.run_until_parked();
        app.read(|cx| {
            let harness = cx.global::<Harness>();
            if file_first {
                assert_eq!(harness.opened_files, [vec![path]]);
                assert!(!harness.file_observations[0].1);
            } else {
                assert!(harness.opened_files.is_empty());
            }
            assert!(live_active_window(cx));
        });
    });
}

#[gpui::test]
fn single_instance_relaunch_with_total_refusal_warns_inside_instance_request(
    cx: &mut TestAppContext,
) {
    tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::default(), || {});
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    DIAGNOSTIC_ERRORS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let mut app = cx.new_app();
        let window = boot(&mut app, &paths);

        let (requests, received) = futures::channel::mpsc::unbounded();
        app.update(|cx| {
            yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive);
            yard_shell::handle_instance_requests(cx, received, "northstar");
        });

        request_close(window, &app);
        assert!(app.read(|cx| cx.windows().is_empty()));

        let (file_arg, _) = test_file_arg_and_path("refused.labnote");
        let (_, event_mark) = trace.mark();

        // Kept-session reopen attempts saved placement, unplaced session restore,
        // and then the fresh-window fallback; refuse all three.
        app.update(|cx| yard_app::refuse_window_creations(cx, 3));
        let request = yard_shell::encode_request(&[file_arg]).unwrap();
        for _ in 0..3 {
            requests.unbounded_send(request.clone()).unwrap();
        }
        app.run_until_parked();

        assert!(
            app.read(|cx| cx.windows().is_empty()),
            "total refusal must leave no window open",
        );
        assert!(
            app.read(|cx| cx.global::<Harness>().opened_files.is_empty()),
            "total refusal must not deliver files without a window",
        );

        let captured = trace.0.lock().unwrap();
        let warnings: Vec<_> = captured.events[event_mark..]
            .iter()
            .filter(|event| {
                event.level == tracing::Level::WARN
                    && event.message == "could not reopen a window for the instance request"
                    && event.span_stack.iter().any(|id| {
                        captured
                            .spans
                            .get(id)
                            .is_some_and(|span| span.name == "instance-request")
                    })
            })
            .collect();
        assert_eq!(
            warnings.len(),
            3,
            "total refusal must warn inside instance-request: {:#?}",
            &captured.events[event_mark..]
        );
        let groups: std::collections::BTreeSet<_> = warnings
            .iter()
            .map(|event| event.span_stack.last().unwrap())
            .collect();
        assert_eq!(
            groups.len(),
            3,
            "each dropped request must warn in its own span"
        );
    });
    assert!(
        trace
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entered
            .is_empty(),
        "every entered tracing span must be exited"
    );
    assert!(
        trace.tracing_errors().is_empty(),
        "unexpected tracing ERRORs: {:#?}",
        trace.tracing_errors()
    );
    assert_eq!(
        diagnostic_errors(),
        vec!["[yard_app::startup] a new window could not be opened (platform)"],
        "expected exactly the single platform-refusal diagnostic ERROR"
    );
}
