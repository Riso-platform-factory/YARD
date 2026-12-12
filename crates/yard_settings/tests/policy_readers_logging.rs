//! Logging and privacy checks for the native managed-config readers (#36 part B):
//! `managed-config-load{source}` with `macos`, `windows`, `linux`, and `none`,
//! missing vs unreadable vs refused-entry severity in both logs, and strict redaction
//! of values, unknown names, paths, user/machine names, and proxy hosts.
//!
//! Every test in this binary shares one diagnostic logger (`Once`) and one lock (`TEST_LOCK`)
//! and uses a scoped tracing subscriber (`tracing::subscriber::with_default`), never a
//! process-wide subscriber, so the binary can be run 20 times without flakiness.

#![cfg(feature = "dev")]

use gpui::TestAppContext;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex, Once,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use yard_product::Product;
use yard_settings::{
    CfPreferenceValue, CfPreferencesBackend, MacosPolicySource, NoPolicySource, PolicySource,
    RegistryError, RegistryHive, RegistryValue, RegistryView, Settings, WindowsPolicySource,
    WindowsRegistryBackend, WindowsRegistryKey, get, init, is_managed, load, load_policies,
    register,
};

#[cfg(unix)]
use yard_settings::{LinuxPolicySource, LinuxPolicyTarget, MAX_POLICY_FILE_BYTES};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-policy-readers-log-{tag}-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        let path = fs::canonicalize(&path).unwrap_or(path);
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum TestThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
struct TestTheme {
    mode: TestThemeMode,
}

impl Settings for TestTheme {
    const KEY: &'static str = "theme";
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
struct TestNetwork {
    proxy: Option<String>,
}

impl Settings for TestNetwork {
    const KEY: &'static str = "network";
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
struct TestUpdates {
    automatic: bool,
}

impl Default for TestUpdates {
    fn default() -> Self {
        Self { automatic: true }
    }
}

impl Settings for TestUpdates {
    const KEY: &'static str = "updates";
}

fn sample_yard_product() -> Product {
    Product {
        name: "yard",
        version: "0.1.0",
        identifier: "vn.risotech.yard",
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
    entered: Vec<u64>,
    entered_groups: BTreeSet<u64>,
    groups: Vec<Group>,
    events: Vec<Event>,
    diagnostics: Vec<Diagnostic>,
}

impl Captured {
    const fn new() -> Self {
        Self {
            next_id: 1,
            spans: BTreeMap::new(),
            entered: Vec::new(),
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
            .iter()
            .rev()
            .copied()
            .find(|id| watched(self.spans[id]))
    }
}

fn watched(target: &str) -> bool {
    target.starts_with("yard_settings")
}

static CAPTURED: Mutex<Captured> = Mutex::new(Captured::new());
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
        captured.entered.push(id);
    }

    fn exit(&self, id: &tracing::span::Id) {
        let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(captured.entered.pop(), Some(id.into_u64()));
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
        captured.entered.is_empty(),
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

fn assert_no_warnings_or_errors(snap: &Snapshot, context: &str) {
    assert_no_errors(snap, context);
    let diag_warns: Vec<_> = snap
        .diagnostics
        .iter()
        .filter(|d| d.level == log::Level::Warn)
        .collect();
    let trace_warns: Vec<_> = snap
        .events
        .iter()
        .filter(|e| e.level == tracing::Level::WARN)
        .collect();
    assert!(
        diag_warns.is_empty() && trace_warns.is_empty(),
        "unexpected WARN during {context}: diagnostics={diag_warns:?}, traces={trace_warns:?}"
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

fn find_load_group<'a>(snap: &'a Snapshot, expected_source: &str, context: &str) -> &'a Group {
    let group = snap
        .groups
        .iter()
        .find(|g| g.name == "managed-config-load")
        .unwrap_or_else(|| {
            panic!(
                "missing managed-config-load span during {context}: {:?}",
                snap.groups
            )
        });
    assert_eq!(group.level, tracing::Level::INFO, "{context}");
    assert!(
        snap.entered_groups.contains(&group.id),
        "managed-config-load must be entered during {context}"
    );
    assert_eq!(
        group.fields.get("source").map(|v| text(v)),
        Some(expected_source),
        "managed-config-load source mismatch during {context}: {group:?}"
    );
    group
}

fn assert_missing_logged(snap: &Snapshot, expected_source: &str, context: &str) {
    let group = find_load_group(snap, expected_source, context);
    assert_no_warnings_or_errors(snap, context);
    assert!(
        snap.events.iter().any(|e| {
            e.group == Some(group.id)
                && e.level == tracing::Level::DEBUG
                && e.fields.get("outcome").map(|v| text(v)) == Some("missing")
                && e.fields.get("accepted").map(|v| text(v)) == Some("0")
        }),
        "missing source must log DEBUG outcome=missing accepted=0 during {context}: {:?}",
        snap.events
    );
}

fn assert_unreadable_warned_in_both_logs(snap: &Snapshot, expected_source: &str, context: &str) {
    let group = find_load_group(snap, expected_source, context);
    assert_no_errors(snap, context);
    assert_policy_warning_text(
        snap,
        group.id,
        "managed-config-load outcome=unreadable accepted=0",
        context,
    );
}

fn assert_clean_loaded(
    snap: &Snapshot,
    expected_source: &str,
    expected_accepted: &str,
    context: &str,
) {
    let group = find_load_group(snap, expected_source, context);
    assert_no_warnings_or_errors(snap, context);
    assert!(
        snap.events.iter().any(|e| {
            e.group == Some(group.id)
                && e.level == tracing::Level::DEBUG
                && e.fields.get("outcome").map(|v| text(v)) == Some("loaded")
                && e.fields.get("accepted").map(|v| text(v)) == Some(expected_accepted)
                && e.fields.get("refused").map(|v| text(v)) == Some("0")
        }),
        "clean loaded source must log DEBUG outcome=loaded accepted={expected_accepted} refused=0 during {context}: {:?}",
        snap.events
    );
}

fn assert_entries_refused_warned_in_both_logs(
    snap: &Snapshot,
    expected_source: &str,
    context: &str,
) {
    let group = find_load_group(snap, expected_source, context);
    assert_no_errors(snap, context);
    let loaded = snap
        .events
        .iter()
        .find(|e| {
            e.group == Some(group.id)
                && e.level == tracing::Level::DEBUG
                && e.fields.get("outcome").map(|v| text(v)) == Some("loaded")
        })
        .expect("loaded counts");
    let accepted = text(loaded.fields.get("accepted").expect("accepted count"));
    let refused = text(loaded.fields.get("refused").expect("refused count"));
    assert_ne!(refused, "0", "{context}: at least one refusal");
    assert_policy_warning_text(
        snap,
        group.id,
        &format!(
            "managed-config-load outcome=entries-refused accepted={accepted} refused={refused}"
        ),
        context,
    );
}

fn assert_policy_warning_text(snap: &Snapshot, group_id: u64, expected: &str, context: &str) {
    let warnings: Vec<_> = snap
        .events
        .iter()
        .filter(|e| e.group == Some(group_id) && e.level == tracing::Level::WARN)
        .collect();
    assert_eq!(
        warnings.len(),
        1,
        "{context}: exactly one lifecycle WARN: {warnings:?}"
    );
    assert_eq!(
        warnings[0].message.as_deref(),
        Some(expected),
        "{context}: outcome and counts in text"
    );
    let diagnostics: Vec<_> = snap
        .diagnostics
        .iter()
        .filter(|d| d.level == log::Level::Warn)
        .collect();
    assert_eq!(
        diagnostics.len(),
        1,
        "{context}: exactly one diagnostic WARN"
    );
    assert_eq!(diagnostics[0].message, expected, "{context}");
}

fn run_load_captured(
    cx: &mut TestAppContext,
    user_json: &str,
    source: &dyn PolicySource,
) -> (Snapshot, TestTheme, TestNetwork, TestUpdates, [bool; 3]) {
    let temp = TempDir::new("user");
    let path = temp.path().join("settings.json");
    fs::write(&path, user_json).unwrap();
    let app = cx.new_app();
    app.update(|cx| {
        init(cx);
        load(cx, path);
    });
    let snap = capture_scoped(|| {
        app.update(|cx| load_policies(cx, source));
    });
    app.update(|cx| {
        register::<TestTheme>(cx);
        register::<TestNetwork>(cx);
        register::<TestUpdates>(cx);
    });
    let state = app.read(|cx| {
        (
            get::<TestTheme>(cx).clone(),
            get::<TestNetwork>(cx).clone(),
            *get::<TestUpdates>(cx),
            [
                is_managed(cx, "theme", "mode"),
                is_managed(cx, "network", "proxy"),
                is_managed(cx, "updates", "automatic"),
            ],
        )
    });
    (snap, state.0, state.1, state.2, state.3)
}

// ---------------------------------------------------------------------------
// Fakes
// ---------------------------------------------------------------------------

#[derive(Default)]
struct FakeCfPrefs(BTreeMap<String, (bool, Option<CfPreferenceValue>)>);

impl CfPreferencesBackend for FakeCfPrefs {
    fn is_forced(&self, key: &str, _application_id: &str) -> bool {
        self.0.get(key).is_some_and(|(forced, _)| *forced)
    }

    fn copy_value(&self, key: &str, _application_id: &str) -> Option<CfPreferenceValue> {
        self.0.get(key).and_then(|(_, value)| value.clone())
    }
}

struct FakeRegKey(BTreeMap<String, Result<RegistryValue, RegistryError>>);

impl WindowsRegistryKey for FakeRegKey {
    fn read_value(
        &self,
        name: &str,
        _max_bytes: usize,
    ) -> Result<Option<RegistryValue>, RegistryError> {
        match self.0.get(name) {
            Some(Ok(v)) => Ok(Some(v.clone())),
            Some(Err(e)) => Err(*e),
            None => Ok(None),
        }
    }
}

struct FakeReg(Result<BTreeMap<String, Result<RegistryValue, RegistryError>>, RegistryError>);

impl WindowsRegistryBackend for FakeReg {
    fn open_key(
        &self,
        _hive: RegistryHive,
        _subkey: &str,
        _view: RegistryView,
    ) -> Result<Box<dyn WindowsRegistryKey>, RegistryError> {
        match &self.0 {
            Ok(values) => Ok(Box::new(FakeRegKey(values.clone()))),
            Err(error) => Err(*error),
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[gpui::test]
fn none_source_logs_missing_at_debug_without_warn(cx: &mut TestAppContext) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_logger();

    let (snap, theme, _, updates, managed) = run_load_captured(
        cx,
        r#"{"theme":{"mode":"light"},"updates":{"automatic":false}}"#,
        &NoPolicySource,
    );
    assert_missing_logged(&snap, "none", "NoPolicySource");
    assert_eq!(theme.mode, TestThemeMode::Light);
    assert!(!updates.automatic);
    assert_eq!(managed, [false, false, false]);
}

#[gpui::test]
fn macos_reader_logging_and_redaction(cx: &mut TestAppContext) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_logger();

    let user_json = r#"{"theme":{"mode":"light"}}"#;

    // 1. Missing / unforced only -> DEBUG outcome=missing, no WARN.
    let mut unforced = FakeCfPrefs::default();
    unforced.0.insert(
        "ProxyUrl".into(),
        (
            false,
            Some(CfPreferenceValue::String(
                "http://unforced-secret-host-91a2.internal:8443".into(),
            )),
        ),
    );
    let source = MacosPolicySource::with_backend(sample_yard_product(), unforced);
    let (snap, theme, _, _, managed) = run_load_captured(cx, user_json, &source);
    assert_missing_logged(&snap, "macos", "macos missing");
    assert_no_secrets(
        &snap,
        &["unforced-secret-host-91a2.internal", "8443"],
        "macos missing",
    );
    assert_eq!(theme.mode, TestThemeMode::Light);
    assert_eq!(managed, [false, false, false]);

    // 1b. Clean all-valid forced load -> DEBUG outcome=loaded accepted=3 refused=0, no WARN,
    //     planted proxy host/port never logged.
    let mut clean = FakeCfPrefs::default();
    clean.0.insert(
        "ThemeMode".into(),
        (true, Some(CfPreferenceValue::String("dark".into()))),
    );
    clean.0.insert(
        "ProxyUrl".into(),
        (
            true,
            Some(CfPreferenceValue::String(
                "http://clean-macos-proxy-5e1c.internal:8443".into(),
            )),
        ),
    );
    clean.0.insert(
        "AutomaticUpdates".into(),
        (true, Some(CfPreferenceValue::Bool(false))),
    );
    let source = MacosPolicySource::with_backend(sample_yard_product(), clean);
    let (snap, theme, network, updates, managed) = run_load_captured(cx, user_json, &source);
    assert_clean_loaded(&snap, "macos", "3", "macos clean loaded");
    assert_no_secrets(
        &snap,
        &["clean-macos-proxy-5e1c.internal", "8443"],
        "macos clean loaded",
    );
    assert_eq!(theme.mode, TestThemeMode::Dark);
    assert_eq!(
        network.proxy.as_deref(),
        Some("http://clean-macos-proxy-5e1c.internal:8443")
    );
    assert!(!updates.automatic);
    assert_eq!(managed, [true, true, true]);

    // 2. Planted proxy URL + refused CF type + bad proxy credentials -> WARN in both logs,
    //    zero leaks of host, port, userinfo, or values.
    let mut mixed = FakeCfPrefs::default();
    mixed
        .0
        .insert("ThemeMode".into(), (true, Some(CfPreferenceValue::Other)));
    mixed.0.insert(
        "ProxyUrl".into(),
        (
            true,
            Some(CfPreferenceValue::String(
                "http://corp-macos-proxy-7f4b.internal:8443".into(),
            )),
        ),
    );
    mixed.0.insert(
        "AutomaticUpdates".into(),
        (true, Some(CfPreferenceValue::Bool(false))),
    );
    let source = MacosPolicySource::with_backend(sample_yard_product(), mixed);
    let (snap, theme, network, updates, managed) = run_load_captured(cx, user_json, &source);
    assert_entries_refused_warned_in_both_logs(&snap, "macos", "macos refused entry");
    assert_no_secrets(
        &snap,
        &["corp-macos-proxy-7f4b.internal", "8443"],
        "macos refused entry",
    );
    assert_eq!(theme.mode, TestThemeMode::Light);
    assert_eq!(
        network.proxy.as_deref(),
        Some("http://corp-macos-proxy-7f4b.internal:8443")
    );
    assert!(!updates.automatic);
    assert_eq!(managed, [false, true, true]);

    // 3. Rejected proxy with credentials never leaks user, password, or host.
    let mut cred_proxy = FakeCfPrefs::default();
    cred_proxy.0.insert(
        "ProxyUrl".into(),
        (
            true,
            Some(CfPreferenceValue::String(
                "http://alice-secret-user:hunter2-secret-pass@evil-mac-proxy.internal:9443".into(),
            )),
        ),
    );
    let source = MacosPolicySource::with_backend(sample_yard_product(), cred_proxy);
    let (snap, _, _, _, managed) = run_load_captured(cx, user_json, &source);
    assert_entries_refused_warned_in_both_logs(&snap, "macos", "macos credential proxy");
    assert_no_secrets(
        &snap,
        &[
            "alice-secret-user",
            "hunter2-secret-pass",
            "evil-mac-proxy.internal",
            "9443",
        ],
        "macos credential proxy",
    );
    assert_eq!(managed, [false, false, false]);
}

#[gpui::test]
fn windows_reader_logging_and_redaction(cx: &mut TestAppContext) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_logger();

    let user_json = r#"{"theme":{"mode":"light"},"updates":{"automatic":true}}"#;

    // 1. Missing key -> DEBUG outcome=missing, no WARN.
    let source = WindowsPolicySource::with_backend(
        sample_yard_product(),
        FakeReg(Err(RegistryError::NotFound)),
    );
    let (snap, theme, _, updates, managed) = run_load_captured(cx, user_json, &source);
    assert_missing_logged(&snap, "windows", "windows missing");
    assert_eq!(theme.mode, TestThemeMode::Light);
    assert!(updates.automatic);
    assert_eq!(managed, [false, false, false]);

    // 1b. Clean all-valid registry load -> DEBUG outcome=loaded accepted=3 refused=0, no WARN,
    //     no proxy host/port or registry path leaked.
    let clean_values = BTreeMap::from([
        ("ThemeMode".into(), Ok(RegistryValue::Sz("dark".into()))),
        (
            "ProxyUrl".into(),
            Ok(RegistryValue::Sz(
                "http://clean-win-proxy-2d8a.internal:8443".into(),
            )),
        ),
        ("AutomaticUpdates".into(), Ok(RegistryValue::Dword(0))),
    ]);
    let source =
        WindowsPolicySource::with_backend(sample_yard_product(), FakeReg(Ok(clean_values)));
    let (snap, theme, network, updates, managed) = run_load_captured(cx, user_json, &source);
    assert_clean_loaded(&snap, "windows", "3", "windows clean loaded");
    assert_no_secrets(
        &snap,
        &[
            "clean-win-proxy-2d8a.internal",
            "8443",
            "SOFTWARE\\Policies",
            "vn.risotech",
        ],
        "windows clean loaded",
    );
    assert_eq!(theme.mode, TestThemeMode::Dark);
    assert_eq!(
        network.proxy.as_deref(),
        Some("http://clean-win-proxy-2d8a.internal:8443")
    );
    assert!(!updates.automatic);
    assert_eq!(managed, [true, true, true]);

    // 2. AccessDenied -> WARN in both trace and diagnostic log, ordinary settings kept.
    let source = WindowsPolicySource::with_backend(
        sample_yard_product(),
        FakeReg(Err(RegistryError::AccessDenied)),
    );
    let (snap, theme, _, updates, managed) = run_load_captured(cx, user_json, &source);
    assert_unreadable_warned_in_both_logs(&snap, "windows", "windows access denied");
    assert_no_secrets(
        &snap,
        &["SOFTWARE\\Policies", "vn.risotech"],
        "windows access denied",
    );
    assert_eq!(theme.mode, TestThemeMode::Light);
    assert!(updates.automatic);
    assert_eq!(managed, [false, false, false]);

    // 3. Refused REG_EXPAND_SZ, bad REG_DWORD, and planted valid proxy -> WARN in both logs,
    //    no values, machine/env names, or proxy hosts leaked.
    let values = BTreeMap::from([
        (
            "ThemeMode".into(),
            Ok(RegistryValue::ExpandSz("%SECRET_CORP_MACHINE_NAME%".into())),
        ),
        (
            "ProxyUrl".into(),
            Ok(RegistryValue::Sz(
                "http://corp-win-proxy-4c9d.internal:8443".into(),
            )),
        ),
        ("AutomaticUpdates".into(), Ok(RegistryValue::Dword(7))),
    ]);
    let source = WindowsPolicySource::with_backend(sample_yard_product(), FakeReg(Ok(values)));
    let (snap, theme, network, updates, managed) = run_load_captured(cx, user_json, &source);
    assert_entries_refused_warned_in_both_logs(&snap, "windows", "windows refused entries");
    assert_no_secrets(
        &snap,
        &[
            "SECRET_CORP_MACHINE_NAME",
            "corp-win-proxy-4c9d.internal",
            "8443",
            "SOFTWARE\\Policies",
        ],
        "windows refused entries",
    );
    assert_eq!(theme.mode, TestThemeMode::Light);
    assert_eq!(
        network.proxy.as_deref(),
        Some("http://corp-win-proxy-4c9d.internal:8443")
    );
    assert!(updates.automatic);
    assert_eq!(managed, [false, true, false]);
}

#[cfg(unix)]
#[gpui::test]
fn linux_reader_logging_and_redaction(cx: &mut TestAppContext) {
    use std::{
        os::unix::fs::{PermissionsExt, symlink},
        process::Command,
    };

    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_logger();

    let set_mode = |path: &Path, mode: u32| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    let user_json = r#"{"theme":{"mode":"light"},"updates":{"automatic":true}}"#;
    let product = sample_yard_product();
    let root_tag = "sentinel-secret-root-3a8f";

    // 1. Missing source -> DEBUG outcome=missing, no WARN, path never logged.
    {
        let temp = TempDir::new(root_tag);
        let source = LinuxPolicySource::with_root_and_owner_check(
            product,
            temp.path().to_path_buf(),
            |_, _| 0,
        );
        let (snap, theme, _, _, managed) = run_load_captured(cx, user_json, &source);
        assert_missing_logged(&snap, "linux", "linux missing");
        assert_no_secrets(
            &snap,
            &[root_tag, "policies.json", "/etc/"],
            "linux missing",
        );
        assert_eq!(theme.mode, TestThemeMode::Light);
        assert_eq!(managed, [false, false, false]);
    }

    // 1b. Clean all-valid Linux file -> DEBUG outcome=loaded accepted=3 refused=0, no WARN,
    //     no path, proxy host, or port leaked.
    {
        let temp = TempDir::new(root_tag);
        let etc = temp.path().join("etc");
        let dir = etc.join(product.file_name());
        fs::create_dir_all(&dir).unwrap();
        set_mode(&etc, 0o755);
        set_mode(&dir, 0o755);
        let file = dir.join("policies.json");
        fs::write(
            &file,
            br#"{
                "policies": {
                    "ThemeMode": "dark",
                    "ProxyUrl": "http://clean-linux-proxy-1f7c.internal:8443",
                    "AutomaticUpdates": false
                }
            }"#,
        )
        .unwrap();
        set_mode(&file, 0o644);

        let source = LinuxPolicySource::with_root_and_owner_check(
            product,
            temp.path().to_path_buf(),
            |_, _| 0,
        );
        let (snap, theme, network, updates, managed) = run_load_captured(cx, user_json, &source);
        assert_clean_loaded(&snap, "linux", "3", "linux clean loaded");
        assert_no_secrets(
            &snap,
            &[
                root_tag,
                "policies.json",
                "clean-linux-proxy-1f7c.internal",
                "8443",
            ],
            "linux clean loaded",
        );
        assert_eq!(theme.mode, TestThemeMode::Dark);
        assert_eq!(
            network.proxy.as_deref(),
            Some("http://clean-linux-proxy-1f7c.internal:8443")
        );
        assert!(!updates.automatic);
        assert_eq!(managed, [true, true, true]);
    }

    // 2. Loaded with valid proxy + unknown policy name + invalid ThemeMode ->
    //    WARN in both logs, no proxy host/port, unknown key, invalid value, or path leaked.
    {
        let temp = TempDir::new(root_tag);
        let etc = temp.path().join("etc");
        let dir = etc.join(product.file_name());
        fs::create_dir_all(&dir).unwrap();
        set_mode(&etc, 0o755);
        set_mode(&dir, 0o755);
        let file = dir.join("policies.json");
        fs::write(
            &file,
            br#"{
                "policies": {
                    "ThemeMode": "ultraviolet-secret-mode-7e2b",
                    "ProxyUrl": "http://corp-linux-proxy-8b1e.internal:8443",
                    "SecretUnknownPolicyKey99": "alice-workstation-04"
                }
            }"#,
        )
        .unwrap();
        set_mode(&file, 0o644);

        let source = LinuxPolicySource::with_root_and_owner_check(
            product,
            temp.path().to_path_buf(),
            |_, _| 0,
        );
        let (snap, theme, network, _, managed) = run_load_captured(cx, user_json, &source);
        assert_entries_refused_warned_in_both_logs(&snap, "linux", "linux refused entries");
        assert_no_secrets(
            &snap,
            &[
                root_tag,
                "policies.json",
                "ultraviolet-secret-mode-7e2b",
                "corp-linux-proxy-8b1e.internal",
                "8443",
                "SecretUnknownPolicyKey99",
                "alice-workstation-04",
            ],
            "linux refused entries",
        );
        assert_eq!(theme.mode, TestThemeMode::Light);
        assert_eq!(
            network.proxy.as_deref(),
            Some("http://corp-linux-proxy-8b1e.internal:8443")
        );
        assert_eq!(managed, [false, true, false]);
    }

    // 3. Every unreadable Linux security/parse failure logs WARN in BOTH logs, keeps
    //    ordinary user settings, and leaks neither path nor payload content.
    let check_unreadable = |cx: &mut TestAppContext, label: &str, source: &LinuxPolicySource| {
        let (snap, theme, _, updates, managed) = run_load_captured(cx, user_json, source);
        assert_unreadable_warned_in_both_logs(&snap, "linux", label);
        assert_no_secrets(
            &snap,
            &[
                root_tag,
                "policies.json",
                "admin-alice-workstation-04",
                "corp-bad-linux-proxy.internal",
            ],
            label,
        );
        assert_eq!(theme.mode, TestThemeMode::Light, "{label}");
        assert!(updates.automatic, "{label}");
        assert_eq!(managed, [false, false, false], "{label}");
    };

    // 3a. Non-root file owner & non-root dir owner.
    {
        let temp = TempDir::new(root_tag);
        let etc = temp.path().join("etc");
        let dir = etc.join(product.file_name());
        fs::create_dir_all(&dir).unwrap();
        set_mode(&etc, 0o755);
        set_mode(&dir, 0o755);
        let file = dir.join("policies.json");
        fs::write(
            &file,
            br#"{"policies":{"ProxyUrl":"http://corp-bad-linux-proxy.internal:8080"}}"#,
        )
        .unwrap();
        set_mode(&file, 0o644);

        let bad_file_owner = LinuxPolicySource::with_root_and_owner_check(
            product,
            temp.path().to_path_buf(),
            |target, _| match target {
                LinuxPolicyTarget::PolicyFile => 1000,
                LinuxPolicyTarget::EtcDir | LinuxPolicyTarget::ProductDir => 0,
            },
        );
        check_unreadable(cx, "linux non-root file", &bad_file_owner);

        let bad_dir_owner = LinuxPolicySource::with_root_and_owner_check(
            product,
            temp.path().to_path_buf(),
            |target, _| match target {
                LinuxPolicyTarget::ProductDir => 1000,
                LinuxPolicyTarget::EtcDir | LinuxPolicyTarget::PolicyFile => 0,
            },
        );
        check_unreadable(cx, "linux non-root dir", &bad_dir_owner);

        // 3b. Group-writable & world-writable file/dir.
        let source = LinuxPolicySource::with_root_and_owner_check(
            product,
            temp.path().to_path_buf(),
            |_, _| 0,
        );
        set_mode(&file, 0o664);
        check_unreadable(cx, "linux group-writable file", &source);
        set_mode(&file, 0o646);
        check_unreadable(cx, "linux other-writable file", &source);
        set_mode(&file, 0o644);
        set_mode(&dir, 0o775);
        check_unreadable(cx, "linux group-writable dir", &source);
        set_mode(&dir, 0o757);
        check_unreadable(cx, "linux other-writable dir", &source);
        set_mode(&dir, 0o755);

        // 3c. Oversized, malformed JSON (with planted machine/user name), and wrong shape.
        let oversized = " ".repeat(MAX_POLICY_FILE_BYTES + 1);
        fs::write(&file, oversized.as_bytes()).unwrap();
        set_mode(&file, 0o644);
        check_unreadable(cx, "linux oversized", &source);

        fs::write(&file, br#"{"policies": admin-alice-workstation-04"#).unwrap();
        set_mode(&file, 0o644);
        check_unreadable(cx, "linux malformed JSON", &source);

        fs::write(&file, br#"{"ThemeMode":"dark"}"#).unwrap();
        set_mode(&file, 0o644);
        check_unreadable(cx, "linux wrong shape", &source);
    }

    // 3d. Symlink file and FIFO.
    {
        let temp = TempDir::new(root_tag);
        let etc = temp.path().join("etc");
        let dir = etc.join(product.file_name());
        fs::create_dir_all(&dir).unwrap();
        set_mode(&etc, 0o755);
        set_mode(&dir, 0o755);

        let target = temp.path().join("real-target.json");
        fs::write(&target, br#"{"policies":{"ThemeMode":"dark"}}"#).unwrap();
        set_mode(&target, 0o644);
        let link = dir.join("policies.json");
        symlink(&target, &link).unwrap();

        let source = LinuxPolicySource::with_root_and_owner_check(
            product,
            temp.path().to_path_buf(),
            |_, _| 0,
        );
        check_unreadable(cx, "linux symlink file", &source);

        fs::remove_file(&link).unwrap();
        assert!(
            Command::new("mkfifo")
                .arg(&link)
                .status()
                .unwrap()
                .success()
        );
        set_mode(&link, 0o644);
        check_unreadable(cx, "linux fifo", &source);
    }

    // 3e. Symlink product folder.
    {
        let temp = TempDir::new(root_tag);
        let etc = temp.path().join("etc");
        let real_dir = temp.path().join("real-product-dir");
        fs::create_dir_all(&etc).unwrap();
        fs::create_dir_all(&real_dir).unwrap();
        set_mode(&etc, 0o755);
        set_mode(&real_dir, 0o755);

        let real_file = real_dir.join("policies.json");
        fs::write(
            &real_file,
            br#"{"policies":{"ProxyUrl":"http://corp-bad-linux-proxy.internal:8080"}}"#,
        )
        .unwrap();
        set_mode(&real_file, 0o644);
        symlink(&real_dir, etc.join(product.file_name())).unwrap();

        let source = LinuxPolicySource::with_root_and_owner_check(
            product,
            temp.path().to_path_buf(),
            |_, _| 0,
        );
        check_unreadable(cx, "linux symlink folder", &source);
    }
}
