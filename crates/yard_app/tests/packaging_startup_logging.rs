//! Logging and privacy acceptance tests for `windows-msix` part C (YARD #38).
//!
//! Seams required in `yard_app` (same seams as `packaging_startup.rs`, plus
//! startup logging):
//! - `Application::packaging: &'static str`, `yard_app::Packaging`, and
//!   `yard_app::set_package_identity_probe`.
//! - Inside `app-init` (which stays an `INFO` span with no fields), startup emits
//!   a `DEBUG` or `INFO` event with target starting with `"yard_app"` carrying
//!   ONLY the structured fields `packaged` (`true` | `false`) and `updates`
//!   (`"off"` | `"feed"`) (plus `message`), and NO path, package full name, or
//!   URL:
//!   - `packaged=true, updates="off"` whenever `packaging.is_packaged()` is true
//!     (marker only, identity only, or both), even with `update_url` configured.
//!   - `packaged=false, updates="feed"` when unpackaged, `update_url` is non-empty,
//!     and `UpdateSettings::automatic` is `true`.
//!   - `packaged=false, updates="off"` when unpackaged and either `update_url` is
//!     empty or `UpdateSettings::automatic` is `false`.
//! - When packaged: no `update-check` span opens; `"app identity set"` is not
//!   logged; when `backends.autostart_backend` is `None`, `"set the system
//!   autostart backend"` is not logged (whereas unpackaged logs it); no `ERROR`
//!   in either tracing or diagnostic logs; planted URL/token never appears.
//!
//! Every test in this binary shares one diagnostic logger (`Once`) and one lock
//! (`TEST_LOCK`) and uses a scoped tracing subscriber
//! (`tracing::subscriber::with_default`), never a process-wide tracing subscriber,
//! so the binary can be run 20 times without flakiness (AGENTS.md).

use futures::FutureExt;
use gpui::{App, Global, Menu, TestAppContext};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread::{self, ThreadId},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Backends, Init, OpenUrls, set_package_identity_probe};
use yard_paths::Paths;
use yard_product::Product;
use yard_shell::{AutostartError, AutostartStatus, Extension, SecretStore, TrayBackend};

const FIRST_UPDATE_CHECK: Duration = Duration::from_secs(5);
const NEXT_UPDATE_CHECK: Duration = Duration::from_secs(24 * 60 * 60);
const PLANTED_FEED_HOST: &str = "planted-feed-8841.example.invalid";
const PLANTED_FEED_TOKEN: &str = "secret-feed-token-8841";
const PLANTED_FEED_URL: &str =
    "https://planted-feed-8841.example.invalid/secret-feed-token-8841/latest.json";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-app-pkg-log-{}-{}-{nanos:x}",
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

fn test_app(packaging: &'static str, update_url: &'static str) -> Application {
    Application {
        product: Product {
            name: "North Star",
            version: "1.0.0",
            identifier: "test.yard.msixlog",
        },
        url_scheme: "northstar",
        update_url,
        packaging,
        window_icon: None,
        bars: yard_app::Bars::default(),
        window: Default::default(),
    }
}

fn empty_menus(_: &Product, _: &App) -> Vec<Menu> {
    Vec::new()
}

#[derive(Clone)]
struct CapturedExtension(Extension);

impl Global for CapturedExtension {}

fn capture_extension(cx: &mut App, extension: &Extension) {
    cx.set_global(CapturedExtension(extension.clone()));
}

static TEST_LOCK: Mutex<()> = Mutex::new(());
static DIAGNOSTICS: LazyLock<Mutex<Vec<(log::Level, String, String)>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&DiagnosticLogger).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct DiagnosticLogger;

impl log::Log for DiagnosticLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            DIAGNOSTICS
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .push((
                    record.level(),
                    record.target().to_owned(),
                    record.args().to_string(),
                ));
        }
    }

    fn flush(&self) {}
}

fn reset_diagnostics() {
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clear();
}

fn take_diagnostics() -> Vec<(log::Level, String, String)> {
    std::mem::take(
        &mut *DIAGNOSTICS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()),
    )
}

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    parent: Option<u64>,
    target: String,
    level: tracing::Level,
    name: String,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    group: Option<u64>,
    target: String,
    level: tracing::Level,
    message: String,
    fields: BTreeMap<String, String>,
}

#[derive(Default)]
struct TraceState {
    next_id: u64,
    spans: Vec<SpanRecord>,
    events: Vec<EventRecord>,
    entered_by_thread: HashMap<ThreadId, Vec<u64>>,
}

#[derive(Clone, Default)]
struct Trace(std::sync::Arc<Mutex<TraceState>>);

#[derive(Default)]
struct FieldCollector(BTreeMap<String, String>);

impl tracing::field::Visit for FieldCollector {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let debug = format!("{value:?}");
        let value = debug
            .strip_prefix('"')
            .and_then(|inner| inner.strip_suffix('"'))
            .unwrap_or(debug.as_str());
        self.0.insert(field.name().to_owned(), value.to_owned());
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
        let mut fields = FieldCollector::default();
        attributes.record(&mut fields);
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state.next_id += 1;
        let id = state.next_id;
        let parent = state
            .entered_by_thread
            .get(&thread::current().id())
            .and_then(|stack| stack.last().copied());
        state.spans.push(SpanRecord {
            id,
            parent,
            target: attributes.metadata().target().to_owned(),
            level: *attributes.metadata().level(),
            name: attributes.metadata().name().to_owned(),
            fields: fields.0,
        });
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, id: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = FieldCollector::default();
        values.record(&mut fields);
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(span) = state.spans.iter_mut().find(|span| span.id == id.into_u64()) {
            span.fields.extend(fields.0);
        }
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = FieldCollector::default();
        event.record(&mut fields);
        let message = fields.0.remove("message").unwrap_or_default();
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let group = state
            .entered_by_thread
            .get(&thread::current().id())
            .and_then(|stack| stack.last().copied());
        state.events.push(EventRecord {
            group,
            target: event.metadata().target().to_owned(),
            level: *event.metadata().level(),
            message,
            fields: fields.0,
        });
    }

    fn enter(&self, id: &tracing::span::Id) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state
            .entered_by_thread
            .entry(thread::current().id())
            .or_default()
            .push(id.into_u64());
    }

    fn exit(&self, id: &tracing::span::Id) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let popped = state
            .entered_by_thread
            .entry(thread::current().id())
            .or_default()
            .pop();
        assert_eq!(popped, Some(id.into_u64()), "spans must exit in LIFO order");
    }
}

fn find_app_init(spans: &[SpanRecord]) -> &SpanRecord {
    let matches: Vec<&SpanRecord> = spans
        .iter()
        .filter(|span| span.name == "app-init" && span.target.starts_with("yard_app"))
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "expected exactly one yard_app `app-init` span: {spans:#?}"
    );
    let span = matches[0];
    assert_eq!(span.level, tracing::Level::INFO);
    assert!(span.parent.is_none(), "`app-init` must be top-level");
    assert!(
        span.fields.is_empty(),
        "`app-init` span must stay fieldless: {:?}",
        span.fields
    );
    span
}

fn assert_packaging_event(
    label: &str,
    app_init_id: u64,
    events: &[EventRecord],
    expected_packaged: bool,
    expected_updates: &str,
    temp_root: &Path,
) {
    let matches: Vec<&EventRecord> = events
        .iter()
        .filter(|event| {
            event.group == Some(app_init_id)
                && event.target.starts_with("yard_app")
                && event.fields.contains_key("packaged")
                && event.fields.contains_key("updates")
        })
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "{label}: expected exactly one startup packaging/updates event inside `app-init`, got {matches:#?}\nall app-init events: {:#?}",
        events
            .iter()
            .filter(|e| e.group == Some(app_init_id))
            .collect::<Vec<_>>()
    );
    let event = matches[0];
    assert!(
        matches!(event.level, tracing::Level::DEBUG | tracing::Level::INFO),
        "{label}: packaging/updates event must be DEBUG or INFO, got {:?}",
        event.level
    );
    let keys: Vec<&str> = event.fields.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        ["packaged", "updates"],
        "{label}: startup packaging event must carry ONLY `packaged` and `updates` fields: {event:#?}"
    );
    assert_eq!(
        event.fields.get("packaged").map(String::as_str),
        Some(if expected_packaged { "true" } else { "false" }),
        "{label}: {event:#?}"
    );
    assert_eq!(
        event.fields.get("updates").map(String::as_str),
        Some(expected_updates),
        "{label}: {event:#?}"
    );

    let temp_str = temp_root.display().to_string();
    for text in
        std::iter::once(event.message.as_str()).chain(event.fields.values().map(String::as_str))
    {
        for forbidden in [
            temp_str.as_str(),
            PLANTED_FEED_URL,
            PLANTED_FEED_HOST,
            PLANTED_FEED_TOKEN,
            "http://",
            "https://",
            "/",
            "\\",
        ] {
            assert!(
                !text.contains(forbidden),
                "{label}: packaging event leaked {forbidden:?} in {event:#?}"
            );
        }
    }
}

fn assert_no_errors_or_planted_url(
    label: &str,
    spans: &[SpanRecord],
    events: &[EventRecord],
    diagnostics: &[(log::Level, String, String)],
) {
    let trace_errors: Vec<&EventRecord> = events
        .iter()
        .filter(|event| event.level == tracing::Level::ERROR)
        .collect();
    assert!(
        trace_errors.is_empty(),
        "{label}: unexpected tracing ERRORs: {trace_errors:#?}"
    );
    let diag_errors: Vec<_> = diagnostics
        .iter()
        .filter(|(level, _, _)| matches!(level, log::Level::Error | log::Level::Warn))
        .collect();
    assert!(
        diag_errors.is_empty(),
        "{label}: unexpected diagnostic WARN/ERRORs: {diag_errors:#?}"
    );

    for span in spans {
        for value in span.fields.values() {
            for forbidden in [PLANTED_FEED_URL, PLANTED_FEED_HOST, PLANTED_FEED_TOKEN] {
                assert!(
                    !value.contains(forbidden),
                    "{label}: span {} leaked {forbidden:?}: {span:#?}",
                    span.name
                );
            }
        }
    }
    for event in events {
        for text in
            std::iter::once(event.message.as_str()).chain(event.fields.values().map(String::as_str))
        {
            for forbidden in [PLANTED_FEED_URL, PLANTED_FEED_HOST, PLANTED_FEED_TOKEN] {
                assert!(
                    !text.contains(forbidden),
                    "{label}: event leaked {forbidden:?}: {event:#?}"
                );
            }
        }
    }
    for (_, _, message) in diagnostics {
        for forbidden in [PLANTED_FEED_URL, PLANTED_FEED_HOST, PLANTED_FEED_TOKEN] {
            assert!(
                !message.contains(forbidden),
                "{label}: diagnostic log leaked {forbidden:?}: {message:?}"
            );
        }
    }
}

#[gpui::test]
fn packaged_startup_logs_packaged_true_updates_off_and_redacts_url(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let extensions: &[(&'static str, Init)] = &[("probe", capture_extension)];

    for (label, marker, identity) in [
        ("marker-only", "msix", false),
        ("identity-only", "", true),
        ("marker-and-identity", "msix", true),
    ] {
        reset_diagnostics();
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
        fs::write(paths.settings_file(), r#"{"updates":{"automatic":true}}"#).unwrap();

        let trace = Trace::default();
        let app_cx = cx.new_app();
        tracing::subscriber::with_default(trace.clone(), || {
            app_cx.update(|cx| {
                set_package_identity_probe(cx, move || identity);
                yard_app::init_with_backends(
                    cx,
                    test_app(marker, PLANTED_FEED_URL),
                    &paths,
                    extensions,
                    empty_menus,
                    &RefCell::new(OpenUrls::default()),
                    Backends {
                        secret_store: Some(SecretStore::memory()),
                        tray_backend: Some(TrayBackend::memory()),
                        autostart_backend: None,
                    },
                );
            });
            app_cx.run_until_parked();
            app_cx.executor().advance_clock(FIRST_UPDATE_CHECK);
            app_cx.run_until_parked();
            app_cx.executor().advance_clock(NEXT_UPDATE_CHECK);
            app_cx.run_until_parked();

            // Exercise packaged autostart refusal under tracing + diagnostics too:
            // must log no WARN or ERROR.
            let read_task =
                app_cx.read(|cx| cx.global::<CapturedExtension>().0.launch_at_login(cx));
            app_cx.run_until_parked();
            assert_eq!(
                read_task.now_or_never(),
                Some(Ok(AutostartStatus::NotSupported))
            );
            let set_task = app_cx.read(|cx| {
                cx.global::<CapturedExtension>()
                    .0
                    .set_launch_at_login(true, cx)
            });
            app_cx.run_until_parked();
            assert_eq!(
                set_task.now_or_never(),
                Some(Err(AutostartError::NotSupported))
            );
        });
        app_cx.quit();
        app_cx.run_until_parked();

        let diagnostics = take_diagnostics();
        let state = trace.0.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            state.entered_by_thread.values().all(Vec::is_empty),
            "{label}: every span must exit cleanly"
        );
        let app_init = find_app_init(&state.spans);
        assert_packaging_event(label, app_init.id, &state.events, true, "off", temp.path());
        assert_no_errors_or_planted_url(label, &state.spans, &state.events, &diagnostics);

        assert!(
            !state.spans.iter().any(|span| span.name == "update-check"),
            "{label}: packaged startup must never open `update-check`: {:#?}",
            state.spans
        );
        assert!(
            !state
                .events
                .iter()
                .any(|e| e.target.starts_with("yard_app") && e.message == "app identity set"),
            "{label}: packaged startup must not log `app identity set`: {:#?}",
            state.events
        );
        assert!(
            !state.events.iter().any(|e| {
                e.target.starts_with("yard_app") && e.message == "set the system autostart backend"
            }),
            "{label}: packaged startup must not install or log the system autostart backend: {:#?}",
            state.events
        );
    }
}

#[gpui::test]
fn unpackaged_startup_logs_packaged_false_and_feed_or_off(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    // 1. Unpackaged with update_url configured and automatic=true -> packaged=false, updates=feed.
    {
        reset_diagnostics();
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
        fs::write(paths.settings_file(), r#"{"updates":{"automatic":true}}"#).unwrap();

        let trace = Trace::default();
        let app_cx = cx.new_app();
        tracing::subscriber::with_default(trace.clone(), || {
            app_cx.update(|cx| {
                set_package_identity_probe(cx, || false);
                yard_app::init_with_backends(
                    cx,
                    test_app("", PLANTED_FEED_URL),
                    &paths,
                    &[],
                    empty_menus,
                    &RefCell::new(OpenUrls::default()),
                    Backends {
                        secret_store: Some(SecretStore::memory()),
                        tray_backend: Some(TrayBackend::memory()),
                        autostart_backend: None,
                    },
                );
            });
            app_cx.run_until_parked();
        });
        app_cx.quit();
        app_cx.run_until_parked();

        let diagnostics = take_diagnostics();
        let state = trace.0.lock().unwrap_or_else(|e| e.into_inner());
        assert!(state.entered_by_thread.values().all(Vec::is_empty));
        let app_init = find_app_init(&state.spans);
        assert_packaging_event(
            "unpackaged-feed",
            app_init.id,
            &state.events,
            false,
            "feed",
            temp.path(),
        );
        assert_no_errors_or_planted_url(
            "unpackaged-feed",
            &state.spans,
            &state.events,
            &diagnostics,
        );
        assert!(
            state.events.iter().any(|e| {
                e.group == Some(app_init.id)
                    && e.target.starts_with("yard_app")
                    && e.message == "set the system autostart backend"
            }),
            "unpackaged startup with autostart_backend=None must install the system autostart backend"
        );
        #[cfg(not(target_os = "macos"))]
        assert!(
            state.spans.iter().any(|span| span.name == "update-check"),
            "unpackaged startup with feed URL on non-macOS must reach yard_update::start (`update-check`): {:#?}",
            state.spans
        );
    }

    // 2. Unpackaged with empty update_url -> packaged=false, updates=off.
    {
        reset_diagnostics();
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let trace = Trace::default();
        let app_cx = cx.new_app();
        tracing::subscriber::with_default(trace.clone(), || {
            app_cx.update(|cx| {
                set_package_identity_probe(cx, || false);
                yard_app::init_with_backends(
                    cx,
                    test_app("", ""),
                    &paths,
                    &[],
                    empty_menus,
                    &RefCell::new(OpenUrls::default()),
                    Backends {
                        secret_store: Some(SecretStore::memory()),
                        tray_backend: Some(TrayBackend::memory()),
                        autostart_backend: Some(yard_shell::AutostartBackend::memory()),
                    },
                );
            });
            app_cx.run_until_parked();
        });
        app_cx.quit();
        app_cx.run_until_parked();

        let diagnostics = take_diagnostics();
        let state = trace.0.lock().unwrap_or_else(|e| e.into_inner());
        let app_init = find_app_init(&state.spans);
        assert_packaging_event(
            "unpackaged-no-url",
            app_init.id,
            &state.events,
            false,
            "off",
            temp.path(),
        );
        assert_no_errors_or_planted_url(
            "unpackaged-no-url",
            &state.spans,
            &state.events,
            &diagnostics,
        );
        assert!(!state.spans.iter().any(|span| span.name == "update-check"));
    }

    // 3. Unpackaged with update_url set but updates.automatic=false -> packaged=false, updates=off.
    {
        reset_diagnostics();
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
        fs::write(paths.settings_file(), r#"{"updates":{"automatic":false}}"#).unwrap();

        let trace = Trace::default();
        let app_cx = cx.new_app();
        tracing::subscriber::with_default(trace.clone(), || {
            app_cx.update(|cx| {
                set_package_identity_probe(cx, || false);
                yard_app::init_with_backends(
                    cx,
                    test_app("", PLANTED_FEED_URL),
                    &paths,
                    &[],
                    empty_menus,
                    &RefCell::new(OpenUrls::default()),
                    Backends {
                        secret_store: Some(SecretStore::memory()),
                        tray_backend: Some(TrayBackend::memory()),
                        autostart_backend: Some(yard_shell::AutostartBackend::memory()),
                    },
                );
            });
            app_cx.run_until_parked();
            app_cx.executor().advance_clock(FIRST_UPDATE_CHECK);
            app_cx.run_until_parked();
        });
        app_cx.quit();
        app_cx.run_until_parked();

        let diagnostics = take_diagnostics();
        let state = trace.0.lock().unwrap_or_else(|e| e.into_inner());
        let app_init = find_app_init(&state.spans);
        assert_packaging_event(
            "unpackaged-automatic-false",
            app_init.id,
            &state.events,
            false,
            "off",
            temp.path(),
        );
        assert_no_errors_or_planted_url(
            "unpackaged-automatic-false",
            &state.spans,
            &state.events,
            &diagnostics,
        );
        assert!(!state.spans.iter().any(|span| span.name == "update-check"));
    }
}
