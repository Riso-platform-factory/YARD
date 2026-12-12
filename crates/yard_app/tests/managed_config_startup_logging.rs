//! Logging and privacy checks for managed-config startup wiring (#36 part B):
//! - `managed-config-load{source}` runs before settings registration, `http-configure`,
//!   and `theme-apply`;
//! - a policy-locked proxy never appears in `http-configure` at startup or on live reload
//!   reconfiguration (`proxy = "managed"`);
//! - unmanaged proxies retain existing `http-configure` diagnostics;
//! - missing vs unreadable startup policy sources log at `DEBUG` vs `WARN` (in both logs)
//!   with counts and fixed outcomes only;
//! - `AutomaticUpdates = false` by policy opens no `update-check` group.
//!
//! Every test in this binary shares one diagnostic logger (`Once`) and one lock (`TEST_LOCK`)
//! and uses a scoped tracing subscriber (`tracing::subscriber::with_default`), never a
//! process-wide subscriber, so the binary can be run 20 times without flakiness.

#![cfg(feature = "dev")]

use gpui::{App, Menu, TestAppContext};
use serde_json::{Value, json};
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

struct FakePolicySource {
    name: &'static str,
    read: PolicyRead,
}

impl FakePolicySource {
    fn loaded(
        name: &'static str,
        entries: impl IntoIterator<Item = (&'static str, Value)>,
    ) -> Self {
        Self {
            name,
            read: PolicyRead::Loaded(
                entries
                    .into_iter()
                    .map(|(k, v)| (k.to_owned(), v))
                    .collect(),
            ),
        }
    }

    fn missing(name: &'static str) -> Self {
        Self {
            name,
            read: PolicyRead::Missing,
        }
    }

    fn unreadable(name: &'static str, reason: &'static str) -> Self {
        Self {
            name,
            read: PolicyRead::Unreadable(reason),
        }
    }
}

impl PolicySource for FakePolicySource {
    fn name(&self) -> &'static str {
        self.name
    }

    fn read(&self) -> PolicyRead {
        self.read.clone()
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[gpui::test]
fn startup_loads_policies_before_settings_and_redacts_managed_proxy_at_init_and_reconfigure(
    cx: &mut TestAppContext,
) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_logger();

    const PLANTED_HOST: &str = "corp-startup-proxy-6d4e.internal";
    const PLANTED_PORT: &str = "8443";
    const PLANTED_PROXY: &str = "http://corp-startup-proxy-6d4e.internal:8443";

    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
    fs::write(paths.settings_file(), r#"{"theme":{"mode":"light"}}"#).unwrap();

    let source = FakePolicySource::loaded(
        "macos",
        [
            ("ThemeMode", json!("dark")),
            ("ProxyUrl", json!(PLANTED_PROXY)),
            ("AutomaticUpdates", json!(false)),
        ],
    );

    let startup_snap = capture_scoped(|| {
        cx.update(|cx| {
            set_policy_source(cx, Box::new(source));
            yard_app::init_with_backends(
                cx,
                test_app_config(""),
                &paths,
                &[],
                empty_menus,
                &RefCell::new(OpenUrls::default()),
                memory_backends(),
            );
        });
    });

    assert_no_errors(&startup_snap, "managed startup");
    assert_no_secrets(
        &startup_snap,
        &[PLANTED_HOST, PLANTED_PORT],
        "managed startup",
    );

    let load_pos = startup_snap
        .groups
        .iter()
        .position(|g| g.name == "managed-config-load")
        .expect("managed-config-load must open at startup");
    let load_group = &startup_snap.groups[load_pos];
    assert_eq!(load_group.level, tracing::Level::INFO);
    assert!(startup_snap.entered_groups.contains(&load_group.id));
    assert_eq!(
        load_group.fields.get("source").map(|v| text(v)),
        Some("macos")
    );

    // Policies must load before the first section registration and before consumers configure.
    let first_register_pos = startup_snap
        .groups
        .iter()
        .position(|g| g.name == "settings-register")
        .expect("settings-register must open at startup");
    assert!(
        load_pos < first_register_pos,
        "managed-config-load ({load_pos}) must precede first settings-register ({first_register_pos})"
    );

    let http_configure_pos = startup_snap
        .groups
        .iter()
        .position(|g| g.name == "http-configure")
        .expect("http-configure must open at startup");
    assert!(load_pos < http_configure_pos);
    let http_configure = &startup_snap.groups[http_configure_pos];
    assert_eq!(http_configure.level, tracing::Level::INFO);
    assert!(startup_snap.entered_groups.contains(&http_configure.id));
    assert_eq!(
        http_configure.fields.get("proxy").map(|v| text(v)),
        Some("managed"),
        "managed proxy must log proxy=\"managed\" in http-configure at startup: {http_configure:?}"
    );

    let theme_apply_pos = startup_snap
        .groups
        .iter()
        .position(|g| g.name == "theme-apply")
        .expect("theme-apply must open at startup");
    assert!(load_pos < theme_apply_pos);
    let theme_apply = &startup_snap.groups[theme_apply_pos];
    assert_eq!(
        theme_apply.fields.get("mode").map(|v| text(v)),
        Some("managed"),
        "managed theme.mode must log mode=\"managed\" in theme-apply at startup: {theme_apply:?}"
    );
    assert_eq!(
        theme_apply.fields.get("theme").map(|v| text(v)),
        Some("managed"),
        "managed theme.mode must log theme=\"managed\" in theme-apply at startup: {theme_apply:?}"
    );

    // Trigger live settings reload to exercise `reconfigure_with_managed_proxy` in the
    // startup `observe::<NetworkSettings>` callback.
    fs::write(
        paths.settings_file(),
        r#"{"network":{"proxy":"http://user-edit-9a1b.internal:3128"}}"#,
    )
    .unwrap();
    let reload_snap = capture_scoped(|| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    });

    assert_no_errors(&reload_snap, "managed proxy reload reconfigure");
    assert_no_secrets(
        &reload_snap,
        &[PLANTED_HOST, PLANTED_PORT],
        "managed proxy reload reconfigure",
    );
    let reload_configure = reload_snap
        .groups
        .iter()
        .find(|g| g.name == "http-configure")
        .expect("reload of network section must reconfigure the startup HTTP client");
    assert_eq!(reload_configure.level, tracing::Level::INFO);
    assert!(reload_snap.entered_groups.contains(&reload_configure.id));
    assert_eq!(
        reload_configure.fields.get("proxy").map(|v| text(v)),
        Some("managed"),
        "reconfigure of a managed proxy must still log proxy=\"managed\": {reload_configure:?}"
    );
}

#[gpui::test]
fn startup_unmanaged_proxy_retains_http_configure_diagnostics(cx: &mut TestAppContext) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_logger();

    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
    fs::write(
        paths.settings_file(),
        r#"{"network":{"proxy":"http://user-control-proxy.internal:3128"}}"#,
    )
    .unwrap();

    let startup_snap = capture_scoped(|| {
        cx.update(|cx| {
            set_policy_source(cx, Box::new(FakePolicySource::missing("linux")));
            yard_app::init_with_backends(
                cx,
                test_app_config(""),
                &paths,
                &[],
                empty_menus,
                &RefCell::new(OpenUrls::default()),
                memory_backends(),
            );
        });
    });

    assert_no_errors(&startup_snap, "unmanaged startup");
    let http_configure = startup_snap
        .groups
        .iter()
        .find(|g| g.name == "http-configure")
        .expect("http-configure must open at startup");
    assert_eq!(
        http_configure.fields.get("proxy").map(|v| text(v)),
        Some("http://user-control-proxy.internal:3128")
    );

    // Reloading an unmanaged proxy retains proxy diagnostics on reconfigure too.
    fs::write(
        paths.settings_file(),
        r#"{"network":{"proxy":"http://user-updated-proxy.internal:3129"}}"#,
    )
    .unwrap();
    let reload_snap = capture_scoped(|| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    });
    let reload_configure = reload_snap
        .groups
        .iter()
        .find(|g| g.name == "http-configure")
        .expect("http-configure must open on reload");
    assert_eq!(
        reload_configure.fields.get("proxy").map(|v| text(v)),
        Some("http://user-updated-proxy.internal:3129")
    );
}

#[gpui::test]
fn startup_unreadable_policy_warns_in_both_logs_without_leaking_reason(cx: &mut TestAppContext) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_logger();

    let temp = TempDir::new();
    let paths = Paths::under(temp.path());

    let snap = capture_scoped(|| {
        cx.update(|cx| {
            set_policy_source(
                cx,
                Box::new(FakePolicySource::unreadable(
                    "windows",
                    "secret-internal-path-/etc/yard/policies.json",
                )),
            );
            yard_app::init_with_backends(
                cx,
                test_app_config(""),
                &paths,
                &[],
                empty_menus,
                &RefCell::new(OpenUrls::default()),
                memory_backends(),
            );
        });
    });

    assert_no_errors(&snap, "unreadable startup policy");
    assert_no_secrets(
        &snap,
        &["secret-internal-path", "/etc/yard/policies.json"],
        "unreadable startup policy",
    );

    let load_group = snap
        .groups
        .iter()
        .find(|g| g.name == "managed-config-load")
        .expect("managed-config-load must open");
    assert_eq!(
        load_group.fields.get("source").map(|v| text(v)),
        Some("windows")
    );
    let expected = "managed-config-load outcome=unreadable accepted=0";
    let warnings: Vec<_> = snap
        .events
        .iter()
        .filter(|e| e.group == Some(load_group.id) && e.level == tracing::Level::WARN)
        .collect();
    assert_eq!(
        warnings.len(),
        1,
        "exactly one lifecycle WARN: {warnings:?}"
    );
    assert_eq!(warnings[0].message.as_deref(), Some(expected));
    let diagnostics: Vec<_> = snap
        .diagnostics
        .iter()
        .filter(|d| d.level == log::Level::Warn)
        .collect();
    assert_eq!(
        diagnostics.len(),
        1,
        "exactly one diagnostic WARN: {diagnostics:?}"
    );
    assert_eq!(diagnostics[0].message, expected);
}

#[gpui::test]
fn startup_default_test_context_uses_none_source_at_debug_without_warn(cx: &mut TestAppContext) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_logger();

    let temp = TempDir::new();
    let paths = Paths::under(temp.path());

    let snap = capture_scoped(|| {
        cx.update(|cx| {
            yard_app::init_with_backends(
                cx,
                test_app_config(""),
                &paths,
                &[],
                empty_menus,
                &RefCell::new(OpenUrls::default()),
                memory_backends(),
            );
        });
    });

    assert_no_errors(&snap, "default test startup");
    let load_group = snap
        .groups
        .iter()
        .find(|g| g.name == "managed-config-load")
        .expect("managed-config-load must open at startup");
    assert_eq!(
        load_group.fields.get("source").map(|v| text(v)),
        Some("none")
    );
    assert!(
        snap.events.iter().any(|e| {
            e.group == Some(load_group.id)
                && e.level == tracing::Level::DEBUG
                && e.fields.get("outcome").map(|v| text(v)) == Some("missing")
                && e.fields.get("accepted").map(|v| text(v)) == Some("0")
        }),
        "default test startup must log DEBUG outcome=missing: {:?}",
        snap.events
    );
    assert!(
        !snap
            .events
            .iter()
            .any(|e| e.group == Some(load_group.id) && e.level == tracing::Level::WARN),
        "missing policy must not warn in trace: {:?}",
        snap.events
    );
    assert!(
        !snap
            .diagnostics
            .iter()
            .any(|d| d.level == log::Level::Warn && d.message.contains("managed-config-load")),
        "missing policy must not warn in diagnostics: {:?}",
        snap.diagnostics
    );
}

#[gpui::test]
fn startup_automatic_updates_off_by_policy_opens_no_update_check_group(cx: &mut TestAppContext) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_logger();

    let temp = TempDir::new();
    let paths = Paths::under(temp.path());

    let snap = capture_scoped(|| {
        cx.update(|cx| {
            set_policy_source(
                cx,
                Box::new(FakePolicySource::loaded(
                    "macos",
                    [("AutomaticUpdates", json!(false))],
                )),
            );
            yard_app::init_with_backends(
                cx,
                test_app_config("http://127.0.0.1:9/latest.json"),
                &paths,
                &[],
                empty_menus,
                &RefCell::new(OpenUrls::default()),
                memory_backends(),
            );
        });
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(5));
        cx.run_until_parked();
    });

    assert_no_errors(&snap, "updates off by policy");
    assert!(
        !snap.groups.iter().any(|g| g.name == "update-check"),
        "AutomaticUpdates=false by policy must never open an update-check group: {:?}",
        snap.groups
    );
}
