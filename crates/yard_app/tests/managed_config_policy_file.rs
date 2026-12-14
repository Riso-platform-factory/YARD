//! Part C: the product-derived dev policy file replaces the system source at startup.
//! Test contexts install a fake system source; no test reads a real policy location.
//! Dev-only tests cover counts, independent refusals, missing and unreadable sources.
//! The shared cross-feature test proves production ignores the variable.
//! Capture helpers follow managed_config_startup_logging.rs, with a shared binary lock.

// Also built without dev to prove the variable is ignored.
#![allow(dead_code, unused_imports)]

use gpui::{App, Menu, TestAppContext};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{
        LazyLock, Mutex, Once,
        atomic::{AtomicU64, Ordering},
    },
    thread::{self, ThreadId},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Backends, OpenUrls};
use yard_paths::Paths;
use yard_product::Product;
#[cfg(feature = "dev")]
use yard_settings::{PolicyRead, PolicySource, set_policy_source};
use yard_shell::{AutostartBackend, SecretStore, TrayBackend};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-app-managed-log-{}-{}-{nanos:x}",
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

fn test_app_config(update_url: &'static str) -> Application {
    Application {
        product: Product {
            name: "Managed Startup Log",
            version: "0.1.0",
            identifier: "test.yard.managed-startup-log",
        },
        url_scheme: "managed-log",
        update_url,
        packaging: "",
        window_icon: None,
        bars: yard_app::Bars::default(),
        window: Default::default(),
    }
}

fn empty_menus(_: &Product, _: &App) -> Vec<Menu> {
    Vec::new()
}

fn memory_backends() -> Backends {
    Backends {
        secret_store: Some(SecretStore::memory()),
        tray_backend: Some(TrayBackend::memory()),
        autostart_backend: Some(AutostartBackend::memory()),
    }
}

// ---------------------------------------------------------------------------
// Scoped tracing + shared diagnostic log capture
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Group {
    id: u64,
    level: tracing::Level,
    name: &'static str,
    fields: BTreeMap<&'static str, String>,
}

#[derive(Clone, Debug)]
struct Event {
    group: Option<u64>,
    level: tracing::Level,
    message: Option<String>,
    fields: BTreeMap<&'static str, String>,
}

#[derive(Clone, Debug)]
struct Diagnostic {
    level: log::Level,
    message: String,
}

struct Captured {
    next_id: u64,
    spans: BTreeMap<u64, &'static str>,
    entered: HashMap<ThreadId, Vec<u64>>,
    entered_groups: BTreeSet<u64>,
    groups: Vec<Group>,
    events: Vec<Event>,
    diagnostics: Vec<Diagnostic>,
}

impl Captured {
    fn new() -> Self {
        Self {
            next_id: 1,
            spans: BTreeMap::new(),
            entered: HashMap::new(),
            entered_groups: BTreeSet::new(),
            groups: Vec::new(),
            events: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn clear(&mut self) {
        self.entered_groups.clear();
        self.groups.clear();
        self.events.clear();
        self.diagnostics.clear();
    }

    fn current_watched_group(&self) -> Option<u64> {
        self.entered
            .get(&thread::current().id())?
            .iter()
            .rev()
            .copied()
            .find(|id| watched(self.spans[id]))
    }
}

fn watched(target: &str) -> bool {
    target.starts_with("yard_")
}

static CAPTURED: LazyLock<Mutex<Captured>> = LazyLock::new(|| Mutex::new(Captured::new()));
static INIT_LOGGER: Once = Once::new();
static TEST_LOCK: Mutex<()> = Mutex::new(());

fn ensure_logger() {
    INIT_LOGGER.call_once(|| {
        log::set_logger(&Diagnostics).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
    });
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        watched(metadata.target())
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let message = record.args().to_string();
        let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        // Match yard_log::Logger::write: diagnostic WARNs also appear in
        // the lifecycle group entered while the record is emitted.
        if record.level() == log::Level::Warn
            && let Some(group) = captured.current_watched_group()
        {
            captured.events.push(Event {
                group: Some(group),
                level: tracing::Level::WARN,
                message: Some(message.clone()),
                fields: BTreeMap::new(),
            });
        }
        captured.diagnostics.push(Diagnostic {
            level: record.level(),
            message,
        });
    }

    fn flush(&self) {}
}

#[derive(Default)]
struct Fields {
    message: Option<String>,
    values: BTreeMap<&'static str, String>,
}

impl Fields {
    fn insert(&mut self, field: &tracing::field::Field, value: String) {
        if field.name() == "message" {
            self.message = Some(value);
        } else {
            self.values.insert(field.name(), value);
        }
    }
}

impl tracing::field::Visit for Fields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.insert(field, value.to_owned());
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.insert(field, value.to_string());
    }

    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.insert(field, value.to_string());
    }

    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.insert(field, value.to_string());
    }

    fn record_error(
        &mut self,
        field: &tracing::field::Field,
        value: &(dyn std::error::Error + 'static),
    ) {
        self.insert(field, value.to_string());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.insert(field, format!("{value:?}"));
    }
}

struct Trace;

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
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let metadata = attributes.metadata();
        let target = metadata.target();
        let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        let id = captured.next_id;
        captured.next_id += 1;
        if watched(target) {
            captured.groups.push(Group {
                id,
                level: *metadata.level(),
                name: metadata.name(),
                fields: fields.values,
            });
        }
        captured.spans.insert(id, target);
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, id: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        let id = id.into_u64();
        if let Some(group) = captured.groups.iter_mut().find(|group| group.id == id) {
            group.fields.extend(fields.values);
        }
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let metadata = event.metadata();
        if !watched(metadata.target()) {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        let group = captured.current_watched_group();
        captured.events.push(Event {
            group,
            level: *metadata.level(),
            message: fields.message,
            fields: fields.values,
        });
    }

    fn enter(&self, id: &tracing::span::Id) {
        let id = id.into_u64();
        let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        if watched(captured.spans[&id]) {
            captured.entered_groups.insert(id);
        }
        captured
            .entered
            .entry(thread::current().id())
            .or_default()
            .push(id);
    }

    fn exit(&self, id: &tracing::span::Id) {
        let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(
            captured
                .entered
                .entry(thread::current().id())
                .or_default()
                .pop(),
            Some(id.into_u64())
        );
    }
}

struct Snapshot {
    entered_groups: BTreeSet<u64>,
    groups: Vec<Group>,
    events: Vec<Event>,
    diagnostics: Vec<Diagnostic>,
}

fn capture_scoped(f: impl FnOnce()) -> Snapshot {
    CAPTURED.lock().unwrap_or_else(|e| e.into_inner()).clear();
    tracing::subscriber::with_default(Trace, || {
        tracing::callsite::rebuild_interest_cache();
        f();
    });
    let captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        captured.entered.values().all(Vec::is_empty),
        "every entered span must exit cleanly: {:?}",
        captured.entered
    );
    Snapshot {
        entered_groups: captured.entered_groups.clone(),
        groups: captured.groups.clone(),
        events: captured.events.clone(),
        diagnostics: captured.diagnostics.clone(),
    }
}

fn text(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(value)
}

fn assert_no_errors(snap: &Snapshot, context: &str) {
    let diag_errors: Vec<_> = snap
        .diagnostics
        .iter()
        .filter(|d| d.level == log::Level::Error)
        .collect();
    let trace_errors: Vec<_> = snap
        .events
        .iter()
        .filter(|e| e.level == tracing::Level::ERROR)
        .collect();
    assert!(
        diag_errors.is_empty() && trace_errors.is_empty(),
        "unexpected ERROR during {context}: diagnostics={diag_errors:?}, traces={trace_errors:?}"
    );
}

fn assert_no_secrets(snap: &Snapshot, sentinels: &[&str], context: &str) {
    let mut leaks = Vec::new();
    for sentinel in sentinels {
        for group in &snap.groups {
            if group.name.contains(sentinel) {
                leaks.push(format!("span name leaked {sentinel:?}: {group:?}"));
            }
            for (name, value) in &group.fields {
                if name.contains(sentinel) || value.contains(sentinel) {
                    leaks.push(format!("span field leaked {sentinel:?}: {group:?}"));
                }
            }
        }
        for event in &snap.events {
            if event
                .message
                .as_deref()
                .is_some_and(|message| message.contains(sentinel))
            {
                leaks.push(format!("event message leaked {sentinel:?}: {event:?}"));
            }
            for (name, value) in &event.fields {
                if name.contains(sentinel) || value.contains(sentinel) {
                    leaks.push(format!("event field leaked {sentinel:?}: {event:?}"));
                }
            }
        }
        for diagnostic in &snap.diagnostics {
            if diagnostic.message.contains(sentinel) {
                leaks.push(format!("diagnostic leaked {sentinel:?}: {diagnostic:?}"));
            }
        }
    }
    assert!(
        leaks.is_empty(),
        "forbidden data leaked during {context}:\n{}",
        leaks.join("\n")
    );
}

// Startup must prefer the product-derived dev variable over even an injected system source.
// Production builds compile this same test binary without policy APIs and ignore the variable.
struct Environment(String, Option<std::ffi::OsString>);
impl Environment {
    fn set(key: String, path: &Path) -> Self {
        let previous = std::env::var_os(&key);
        // SAFETY: every test in this binary holds TEST_LOCK, before startup spawns work.
        unsafe {
            std::env::set_var(&key, path);
        }
        Self(key, previous)
    }
}
impl Drop for Environment {
    fn drop(&mut self) {
        // SAFETY: TEST_LOCK is still held; app has quit before this guard drops.
        unsafe {
            match &self.1 {
                Some(value) => std::env::set_var(&self.0, value),
                None => std::env::remove_var(&self.0),
            }
        }
    }
}

#[cfg(feature = "dev")]
struct MustNotReadSystem;
#[cfg(feature = "dev")]
impl PolicySource for MustNotReadSystem {
    fn name(&self) -> &'static str {
        "fake-system"
    }
    fn read(&self) -> PolicyRead {
        panic!("dev policy file must replace the system source")
    }
}

fn boot(cx: &mut TestAppContext, paths: &Paths, product_name: &'static str) {
    cx.update(|cx| {
        #[cfg(feature = "dev")]
        set_policy_source(cx, Box::new(MustNotReadSystem));
        let mut application = test_app_config("");
        application.product.name = product_name;
        yard_app::init_with_backends(
            cx,
            application,
            paths,
            &[],
            empty_menus,
            &RefCell::new(OpenUrls::default()),
            memory_backends(),
        );
    });
}

#[gpui::test]
fn product_named_policy_file_is_a_dev_only_startup_source(cx: &mut TestAppContext) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_logger();
    // A renamed product must not consult YARD_POLICY_FILE or the original name.
    for name in ["Policy Lab 2", "Another-App"] {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let policy = temp.path().join("PRIVATE_POLICY_PATH.json");
        fs::write(&policy, r#"{"policies":{"ThemeMode":"dark","ProxyUrl":"http://file-canary-proxy.internal:8467","AutomaticUpdates":false}}"#).unwrap();
        let product = Product {
            name,
            version: "0",
            identifier: "test.policy.lab",
        };
        let _env = Environment::set(
            format!("{}_POLICY_FILE", product.environment_prefix()),
            &policy,
        );
        let mut app = cx.new_app();
        let snap = capture_scoped(|| boot(&mut app, &paths, name));
        assert_no_errors(&snap, "file startup");
        assert_no_secrets(
            &snap,
            &[
                "PRIVATE_POLICY_PATH",
                "file-canary-proxy",
                "file-canary-proxy.internal:8467",
            ],
            "file startup",
        );
        app.read(|cx| {
            #[cfg(feature = "dev")]
            {
                assert!(yard_settings::is_managed(cx, "theme", "mode"));
                assert!(yard_settings::is_managed(cx, "network", "proxy"));
                assert!(!yard_settings::get::<yard_update::UpdateSettings>(cx).automatic);
                assert_eq!(
                    yard_settings::get::<yard_shell::yard_http::NetworkSettings>(cx)
                        .proxy
                        .as_deref(),
                    Some("http://file-canary-proxy.internal:8467")
                );
                assert!(yard_ui::palette(cx).background.l < 0.5);
            }
            #[cfg(not(feature = "dev"))]
            {
                assert!(!yard_settings::is_managed(cx, "theme", "mode"));
                assert!(!yard_settings::is_managed(cx, "network", "proxy"));
                assert!(!yard_settings::is_managed(cx, "updates", "automatic"));
                assert!(yard_settings::get::<yard_update::UpdateSettings>(cx).automatic);
                assert!(
                    yard_settings::get::<yard_shell::yard_http::NetworkSettings>(cx)
                        .proxy
                        .is_none()
                );
                let theme = yard_settings::described_sections(cx)
                    .into_iter()
                    .find(|section| section.key == "theme")
                    .expect("theme section");
                assert_eq!(theme.value["mode"], theme.defaults["mode"]);
            }
        });
        #[cfg(feature = "dev")]
        assert!(snap.groups.iter().any(|g| g.name == "managed-config-load"
            && g.fields.get("source").map(|v| text(v)) == Some("file")));
        #[cfg(not(feature = "dev"))]
        {
            // GPUI test contexts use the absent NoPolicySource instead of native policy locations.
            let groups: Vec<_> = snap
                .groups
                .iter()
                .filter(|g| g.name == "managed-config-load")
                .collect();
            assert_eq!(groups.len(), 1, "one system-source load: {groups:?}");
            assert_eq!(
                groups[0].fields.get("source").map(|v| text(v)),
                Some("none")
            );
            assert!(
                !groups
                    .iter()
                    .any(|g| g.fields.get("source").map(|v| text(v)) == Some("file"))
            );
        }
        app.quit();
        app.run_until_parked();
    }
}

#[cfg(feature = "dev")]
#[gpui::test]
fn file_refuses_entries_alone_and_reports_missing_and_unreadable(cx: &mut TestAppContext) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_logger();
    for (case, body, outcome, level) in [
        (
            "partial",
            Some(
                r#"{"policies":{"ThemeMode":"INVALID_VALUE_CANARY","UNKNOWN_NAME_CANARY":true,"AutomaticUpdates":false,"ProxyUrl":"http://valid-file-proxy.internal:8459"}}"#,
            ),
            "entries-refused",
            tracing::Level::WARN,
        ),
        ("missing", None, "missing", tracing::Level::DEBUG),
        (
            "unreadable",
            Some("{broken"),
            "unreadable",
            tracing::Level::WARN,
        ),
        ("directory", None, "unreadable", tracing::Level::WARN),
    ] {
        let temp = TempDir::new();
        let policy = temp.path().join("PRIVATE_POLICY_PATH");
        if let Some(body) = body {
            fs::write(&policy, body).unwrap();
        }
        if case == "directory" {
            fs::create_dir(&policy).unwrap();
        }
        let name = "Dev File Cases";
        let _env = Environment::set("DEV_FILE_CASES_POLICY_FILE".into(), &policy);
        let mut app = cx.new_app();
        let snap = capture_scoped(|| boot(&mut app, &Paths::under(temp.path()), name));
        assert_no_errors(&snap, case);
        assert_no_secrets(
            &snap,
            &[
                "PRIVATE_POLICY_PATH",
                "INVALID_VALUE_CANARY",
                "UNKNOWN_NAME_CANARY",
                "valid-file-proxy",
                "valid-file-proxy.internal:8459",
            ],
            case,
        );
        let group = snap
            .groups
            .iter()
            .find(|g| g.name == "managed-config-load")
            .expect("load group");
        assert_eq!(group.fields.get("source").map(|v| text(v)), Some("file"));
        if level == tracing::Level::WARN {
            let expected = if case == "partial" {
                "managed-config-load outcome=entries-refused accepted=2 refused=2"
            } else {
                "managed-config-load outcome=unreadable accepted=0"
            };
            let warnings: Vec<_> = snap
                .events
                .iter()
                .filter(|e| e.group == Some(group.id) && e.level == level)
                .collect();
            assert_eq!(
                warnings.len(),
                1,
                "{case}: exactly one lifecycle WARN: {warnings:?}"
            );
            assert_eq!(warnings[0].message.as_deref(), Some(expected));
            let diagnostics: Vec<_> = snap
                .diagnostics
                .iter()
                .filter(|d| d.level == log::Level::Warn)
                .collect();
            assert_eq!(diagnostics.len(), 1, "{case}: exactly one diagnostic WARN");
            assert_eq!(diagnostics[0].message, expected);
        } else {
            assert!(
                snap.events.iter().any(|e| e.group == Some(group.id)
                    && e.level == level
                    && e.fields.get("outcome").map(|v| text(v)) == Some(outcome)
                    && e.fields.get("accepted").map(|v| text(v)) == Some("0")),
                "{case}: {:?}",
                snap.events
            );
            assert!(!snap.diagnostics.iter().any(|d| d.level == log::Level::Warn));
        }
        app.read(|cx| {
            assert!(!yard_settings::is_managed(cx, "theme", "mode"));
            assert_eq!(
                yard_settings::is_managed(cx, "network", "proxy"),
                case == "partial"
            );
            assert_eq!(
                yard_settings::is_managed(cx, "updates", "automatic"),
                case == "partial"
            );
            if case == "partial" {
                assert!(!yard_settings::get::<yard_update::UpdateSettings>(cx).automatic);
            }
        });
        app.quit();
        app.run_until_parked();
    }
}
