//! Logging and privacy checks for `yard_settings/policy` and policy-aware consumers
//! (`http-configure` and `theme-apply`).
//!
//! Every test in this binary shares one diagnostic logger (`Once`) and one lock (`TEST_LOCK`)
//! and uses a scoped tracing subscriber (`tracing::subscriber::with_default`), never a
//! process-wide subscriber, so it can be run repeatedly without flakiness.

use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use yard_settings::{
    PolicyRead, PolicySource, Settings, WriteOutcome, WriteRefusal, init, load, load_policies,
    register_described, reset, reset_value, write, write_value,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-policy-logging-{}-{}-{nanos:x}",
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
                    .map(|(key, value)| (key.to_owned(), value))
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum TestThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct TestTheme {
    mode: TestThemeMode,
}

impl Settings for TestTheme {
    const KEY: &'static str = "theme";
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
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

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct NetworkSettings {
    proxy: Option<String>,
}
impl Settings for NetworkSettings {
    const KEY: &'static str = "network";
}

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
    group: Option<u64>,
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
        || target.starts_with("yard_http")
        || target.starts_with("yard_ui")
}

static CAPTURED: Mutex<Captured> = Mutex::new(Captured::new());
static TEST_LOCK: Mutex<()> = Mutex::new(());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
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
        let group = captured.current_watched_group();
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
            group,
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
        "every entered span must exit cleanly, still entered: {:?}",
        captured.entered
    );
    Snapshot {
        entered_groups: captured.entered_groups.clone(),
        groups: captured.groups.clone(),
        events: captured.events.clone(),
        diagnostics: captured.diagnostics.clone(),
    }
}

fn capture_diagnostics_without_tracing(f: impl FnOnce()) -> Snapshot {
    CAPTURED.lock().unwrap_or_else(|e| e.into_inner()).clear();
    tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::new(), || {
        tracing::callsite::rebuild_interest_cache();
        f();
    });
    let captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        captured.entered.is_empty(),
        "no spans should remain entered: {:?}",
        captured.entered
    );
    Snapshot {
        entered_groups: captured.entered_groups.clone(),
        groups: captured.groups.clone(),
        events: captured.events.clone(),
        diagnostics: captured.diagnostics.clone(),
    }
}

fn contains_number(message: &str, expected: u64) -> bool {
    let target = expected.to_string();
    message
        .split(|ch: char| !ch.is_ascii_digit())
        .any(|token| token == target)
}

fn assert_trace_warn_with_counts_and_outcome(
    snap: &Snapshot,
    group_id: u64,
    expected: &str,
    context: &str,
) {
    let trace_warns: Vec<_> = snap
        .events
        .iter()
        .filter(|e| e.group == Some(group_id) && e.level == tracing::Level::WARN)
        .collect();
    assert_eq!(
        trace_warns.len(),
        1,
        "{context}: exactly one lifecycle WARN: {trace_warns:?}"
    );
    assert_eq!(
        trace_warns[0].message.as_deref(),
        Some(expected),
        "{context}: counts and fixed outcome in diagnostic text"
    );
}

fn assert_diagnostic_warn_with_counts(
    snap: &Snapshot,
    group_id: Option<u64>,
    expected_counts: &[u64],
    context: &str,
) -> String {
    let diag_warns: Vec<_> = snap
        .diagnostics
        .iter()
        .filter(|d| d.level == log::Level::Warn && (group_id.is_none() || d.group == group_id))
        .collect();
    assert_eq!(
        diag_warns.len(),
        1,
        "{context} must log exactly one warn in the diagnostic log (`log`): diagnostics={:?}, events={:?}",
        snap.diagnostics,
        snap.events
    );
    let matched = diag_warns.iter().find(|d| {
        d.message.chars().any(char::is_alphabetic)
            && expected_counts
                .iter()
                .all(|count| contains_number(&d.message, *count))
    });
    let Some(diagnostic) = matched else {
        panic!(
            "{context} diagnostic warn must include counts {expected_counts:?} and a fixed outcome: {diag_warns:?}"
        );
    };
    diagnostic.message.clone()
}

fn text(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(value)
}

fn assert_no_secrets(snapshot: &Snapshot, sentinels: &[&str], context: &str) {
    let mut leaks = Vec::new();
    for sentinel in sentinels {
        for group in &snapshot.groups {
            if group.name.contains(sentinel) {
                leaks.push(format!("span name leaked {sentinel:?}: {group:?}"));
            }
            for (name, value) in &group.fields {
                if name.contains(sentinel) || value.contains(sentinel) {
                    leaks.push(format!("span field leaked {sentinel:?}: {group:?}"));
                }
            }
        }
        for event in &snapshot.events {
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
        for diagnostic in &snapshot.diagnostics {
            if diagnostic.message.contains(sentinel) {
                leaks.push(format!("diagnostic leaked {sentinel:?}: {diagnostic:?}"));
            }
        }
    }
    assert!(
        leaks.is_empty(),
        "secret or forbidden value leaked during {context}:\n{}",
        leaks.join("\n")
    );
}

fn assert_no_errors(snapshot: &Snapshot, context: &str) {
    let diag_errors: Vec<_> = snapshot
        .diagnostics
        .iter()
        .filter(|d| d.level == log::Level::Error)
        .collect();
    let trace_errors: Vec<_> = snapshot
        .events
        .iter()
        .filter(|e| e.level == tracing::Level::ERROR)
        .collect();
    assert!(
        diag_errors.is_empty() && trace_errors.is_empty(),
        "unexpected ERROR during {context}: diagnostics={diag_errors:?}, traces={trace_errors:?}"
    );
}

fn assert_no_warnings_or_errors(snapshot: &Snapshot, context: &str) {
    assert_no_errors(snapshot, context);
    let diag_warns: Vec<_> = snapshot
        .diagnostics
        .iter()
        .filter(|d| d.level == log::Level::Warn)
        .collect();
    let trace_warns: Vec<_> = snapshot
        .events
        .iter()
        .filter(|e| e.level == tracing::Level::WARN)
        .collect();
    assert!(
        diag_warns.is_empty() && trace_warns.is_empty(),
        "unexpected WARN during {context}: diagnostics={diag_warns:?}, traces={trace_warns:?}"
    );
}

fn find_load_group<'a>(snapshot: &'a Snapshot, expected_source: &str) -> &'a Group {
    let load_groups: Vec<_> = snapshot
        .groups
        .iter()
        .filter(|g| g.name == "managed-config-load")
        .collect();
    assert_eq!(
        load_groups.len(),
        1,
        "expected exactly one managed-config-load group, got: {load_groups:#?}"
    );
    let group = load_groups[0];
    assert_eq!(group.level, tracing::Level::INFO);
    assert!(
        snapshot.entered_groups.contains(&group.id),
        "managed-config-load group must be entered"
    );
    let source = group
        .fields
        .get("source")
        .unwrap_or_else(|| panic!("managed-config-load must record `source`: {group:?}"));
    assert_eq!(text(source), expected_source);
    group
}

// Serialized via `TEST_LOCK`: installs the process-wide diagnostic logger once, and uses
// scoped tracing capture (`tracing::subscriber::with_default`) for every scenario.
#[gpui::test]
fn managed_config_logging_and_privacy_contract(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let temp = TempDir::new();

    // 1. Missing source: `managed-config-load{source}` logs at `debug`, no WARN/ERROR.
    {
        let path = temp.path().join("missing.json");
        let source = FakePolicySource::missing("fake-missing");
        let app = cx.new_app();
        let snap = capture_scoped(|| {
            app.update(|cx| {
                init(cx);
                load(cx, path);
                load_policies(cx, &source);
            });
        });
        let group = find_load_group(&snap, "fake-missing");
        assert!(
            snap.events
                .iter()
                .any(|e| e.group == Some(group.id) && e.level == tracing::Level::DEBUG),
            "missing source must log a DEBUG outcome inside managed-config-load: {:?}",
            snap.events
        );
        assert_no_warnings_or_errors(&snap, "missing source");
    }

    // 2. Bad / unreadable source: `managed-config-load{source}` logs a `WARN` in both the
    //    lifecycle trace and the diagnostic log, with counts and fixed outcomes only, no ERROR.
    const PLANTED_UNREADABLE_USER: &str = "secret-unreadable-user-6a1d";
    const PLANTED_UNREADABLE_DIR: &str = "secret-unreadable-dir-8c3e";
    const PLANTED_UNREADABLE_ERR: &str = "secret-unreadable-err-4b9c";
    {
        let path = temp.path().join("unreadable.json");
        let source = FakePolicySource::unreadable(
            "fake-unreadable",
            "/Users/secret-unreadable-user-6a1d/Library/secret-unreadable-dir-8c3e/policies.json: secret-unreadable-err-4b9c",
        );
        let app = cx.new_app();
        let snap = capture_scoped(|| {
            app.update(|cx| {
                init(cx);
                load(cx, path);
                load_policies(cx, &source);
            });
        });
        let group = find_load_group(&snap, "fake-unreadable");
        assert_trace_warn_with_counts_and_outcome(
            &snap,
            group.id,
            "managed-config-load outcome=unreadable accepted=0",
            "unreadable source",
        );
        assert_diagnostic_warn_with_counts(&snap, Some(group.id), &[0], "unreadable source");
        assert_no_errors(&snap, "unreadable source");
        assert_no_secrets(
            &snap,
            &[
                PLANTED_UNREADABLE_USER,
                PLANTED_UNREADABLE_DIR,
                PLANTED_UNREADABLE_ERR,
            ],
            "unreadable source",
        );
    }

    // 3. Valid policies loaded: counts recorded inside `managed-config-load{source}`,
    //    no WARN/ERROR, and planted proxy host/port never logged.
    const PLANTED_VALID_PROXY_HOST: &str = "corp-proxy-7f3a.internal";
    const PLANTED_VALID_PROXY_PORT: &str = "8443";
    const PLANTED_VALID_PROXY: &str = "http://corp-proxy-7f3a.internal:8443";
    {
        let path = temp.path().join("valid.json");
        let source = FakePolicySource::loaded(
            "fake-valid",
            [
                ("ThemeMode", json!("dark")),
                ("ProxyUrl", json!(PLANTED_VALID_PROXY)),
                ("AutomaticUpdates", json!(false)),
            ],
        );
        let app = cx.new_app();
        let snap = capture_scoped(|| {
            app.update(|cx| {
                init(cx);
                load(cx, path);
                load_policies(cx, &source);
            });
        });
        let group = find_load_group(&snap, "fake-valid");
        let has_counts = snap.events.iter().any(|e| {
            e.group == Some(group.id)
                && e.level == tracing::Level::DEBUG
                && e.fields.values().any(|value| value.parse::<u64>().is_ok())
        });
        assert!(
            has_counts,
            "managed-config-load must log numeric counts at DEBUG: {:?}",
            snap.events
        );
        assert_no_warnings_or_errors(&snap, "valid policies");
        assert_no_secrets(
            &snap,
            &[PLANTED_VALID_PROXY_HOST, PLANTED_VALID_PROXY_PORT],
            "valid policies load",
        );
    }

    // 4. Invalid values (including a credentialed proxy URL), planted unknown policy names,
    //    and planted paths: refused with WARN (never ERROR), counts logged, zero leaks.
    const PLANTED_CRED_USER: &str = "secret-user-91a";
    const PLANTED_CRED_PASS: &str = "secret-pass-82b";
    const PLANTED_BAD_PROXY_HOST: &str = "bad-proxy-4c1d.internal";
    const PLANTED_BAD_PROXY_PORT: &str = "9443";
    const PLANTED_BAD_MODE: &str = "secret-mode-val-5e2b";
    const PLANTED_UNKNOWN_NAME: &str = "SecretUnknownKey3d8e";
    const PLANTED_UNKNOWN_VAL: &str = "secret-unknown-val-7b4f";
    const PLANTED_PATH_KEY: &str = "SecretPathKey4a7d";
    const PLANTED_PATH_USER: &str = "secret-admin-2f1c";
    const PLANTED_PATH_DIR: &str = "secret-policy-dir";
    {
        let path = temp.path().join("invalid.json");
        let source = FakePolicySource::loaded(
            "fake-invalid",
            [
                ("ThemeMode", json!(PLANTED_BAD_MODE)),
                (
                    "ProxyUrl",
                    json!(format!(
                        "http://{PLANTED_CRED_USER}:{PLANTED_CRED_PASS}@{PLANTED_BAD_PROXY_HOST}:{PLANTED_BAD_PROXY_PORT}"
                    )),
                ),
                ("AutomaticUpdates", json!(true)),
                (PLANTED_UNKNOWN_NAME, json!(PLANTED_UNKNOWN_VAL)),
                (
                    PLANTED_PATH_KEY,
                    json!(format!(
                        "/Users/{PLANTED_PATH_USER}/Library/{PLANTED_PATH_DIR}/policies.json"
                    )),
                ),
            ],
        );
        let app = cx.new_app();
        let snap = capture_scoped(|| {
            app.update(|cx| {
                init(cx);
                load(cx, path);
                load_policies(cx, &source);
            });
        });
        let group = find_load_group(&snap, "fake-invalid");
        let has_counts = snap.events.iter().any(|e| {
            e.group == Some(group.id) && e.fields.values().any(|value| value.parse::<u64>().is_ok())
        });
        assert!(
            has_counts,
            "managed-config-load with invalid/unknown entries must record counts: {:?}",
            snap.events
        );
        assert_trace_warn_with_counts_and_outcome(
            &snap,
            group.id,
            "managed-config-load outcome=entries-refused accepted=1 refused=4",
            "invalid and unknown policies",
        );
        assert_diagnostic_warn_with_counts(
            &snap,
            Some(group.id),
            &[1, 4],
            "invalid and unknown policies",
        );
        assert_no_errors(&snap, "invalid and unknown policies");
        assert_no_secrets(
            &snap,
            &[
                PLANTED_CRED_USER,
                PLANTED_CRED_PASS,
                PLANTED_BAD_PROXY_HOST,
                PLANTED_BAD_PROXY_PORT,
                PLANTED_BAD_MODE,
                PLANTED_UNKNOWN_NAME,
                PLANTED_UNKNOWN_VAL,
                PLANTED_PATH_KEY,
                PLANTED_PATH_USER,
                PLANTED_PATH_DIR,
            ],
            "invalid and unknown policies load",
        );
    }

    // 5. Refused writes and refused resets on locked fields log at `info` (never WARN/ERROR),
    //    and never leak attempted values or managed proxy hosts.
    const PLANTED_WRITE_PROXY_HOST: &str = "user-write-proxy-88f.internal";
    const PLANTED_TYPED_PROXY_HOST: &str = "typed-write-proxy-99e.internal";
    {
        let path = temp.path().join("refused-writes.json");
        fs::write(&path, r#"{"theme": {"mode": "light"}}"#).unwrap();
        let source = FakePolicySource::loaded(
            "fake-refused-write",
            [
                ("ThemeMode", json!("dark")),
                ("ProxyUrl", json!(PLANTED_VALID_PROXY)),
                ("AutomaticUpdates", json!(false)),
            ],
        );
        let app = cx.new_app();
        app.update(|cx| {
            init(cx);
            load(cx, path);
            load_policies(cx, &source);
            register_described::<TestTheme>(cx);
            register_described::<NetworkSettings>(cx);
            register_described::<TestUpdates>(cx);
        });

        let snap = capture_scoped(|| {
            let task = app.update(|cx| {
                write_value(
                    cx,
                    "network",
                    "proxy",
                    json!(format!("http://{PLANTED_WRITE_PROXY_HOST}:3128")),
                )
            });
            assert_eq!(
                settle(&app, task),
                WriteOutcome::Refused(WriteRefusal::Managed)
            );
            let task = app.update(|cx| reset_value(cx, "network", "proxy"));
            assert_eq!(
                settle(&app, task),
                WriteOutcome::Refused(WriteRefusal::Managed)
            );
            let task = app.update(|cx| write_value(cx, "theme", "mode", json!("light")));
            assert_eq!(
                settle(&app, task),
                WriteOutcome::Refused(WriteRefusal::Managed)
            );
            let task = app.update(|cx| reset_value(cx, "theme", "mode"));
            assert_eq!(
                settle(&app, task),
                WriteOutcome::Refused(WriteRefusal::Managed)
            );
            let (write_task, reset_task) = app.update(|cx| {
                (
                    write::<NetworkSettings>(
                        cx,
                        "proxy",
                        json!(format!("http://{PLANTED_TYPED_PROXY_HOST}:3128")),
                    ),
                    reset::<NetworkSettings>(cx, "proxy"),
                )
            });
            let _ = settle(&app, write_task);
            let _ = settle(&app, reset_task);
        });

        let write_group_ids: BTreeSet<u64> = snap
            .groups
            .iter()
            .filter(|g| g.name == "settings-write")
            .map(|g| g.id)
            .collect();
        let reset_group_ids: BTreeSet<u64> = snap
            .groups
            .iter()
            .filter(|g| g.name == "settings-reset")
            .map(|g| g.id)
            .collect();
        assert!(
            snap.events.iter().any(|e| {
                e.group.is_some_and(|id| write_group_ids.contains(&id))
                    && e.level == tracing::Level::INFO
            }),
            "refused managed write must log an INFO event inside settings-write: {:?}",
            snap.events
        );
        assert!(
            snap.events.iter().any(|e| {
                e.group.is_some_and(|id| reset_group_ids.contains(&id))
                    && e.level == tracing::Level::INFO
            }),
            "refused managed reset must log an INFO event inside settings-reset: {:?}",
            snap.events
        );
        assert_no_warnings_or_errors(&snap, "refused managed write/reset");
        assert_no_secrets(
            &snap,
            &[
                PLANTED_VALID_PROXY_HOST,
                PLANTED_VALID_PROXY_PORT,
                PLANTED_WRITE_PROXY_HOST,
                PLANTED_TYPED_PROXY_HOST,
            ],
            "refused managed write/reset",
        );
    }
}

#[gpui::test]
fn unreadable_policy_source_warns_in_trace_and_diagnostic_log(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    const PLANTED_USER_A: &str = "secret-user-alpha-19f";
    const PLANTED_DIR_A: &str = "secret-dir-alpha-28e";
    const PLANTED_ERR_A: &str = "secret-reason-alpha-37d";
    const PLANTED_USER_B: &str = "secret-user-beta-46c";
    const PLANTED_DIR_B: &str = "secret-dir-beta-55b";
    const PLANTED_ERR_B: &str = "secret-reason-beta-64a";

    let temp = TempDir::new();
    let source_a = FakePolicySource::unreadable(
        "fake-unreadable",
        "/Users/secret-user-alpha-19f/Library/secret-dir-alpha-28e/policies.json: secret-reason-alpha-37d",
    );
    let source_b = FakePolicySource::unreadable(
        "fake-unreadable",
        "/Users/secret-user-beta-46c/Library/secret-dir-beta-55b/policies.json: secret-reason-beta-64a",
    );

    // 1. With lifecycle tracing enabled: WARN appears in the trace AND separately in `log`.
    let path_a = temp.path().join("unreadable-a.json");
    let app_a = cx.new_app();
    let snap_a = capture_scoped(|| {
        app_a.update(|cx| {
            init(cx);
            load(cx, path_a);
            load_policies(cx, &source_a);
        });
    });
    let group_a = find_load_group(&snap_a, "fake-unreadable");
    assert_trace_warn_with_counts_and_outcome(
        &snap_a,
        group_a.id,
        "managed-config-load outcome=unreadable accepted=0",
        "unreadable source A",
    );
    let diag_a =
        assert_diagnostic_warn_with_counts(&snap_a, Some(group_a.id), &[0], "unreadable source A");
    assert_no_errors(&snap_a, "unreadable source A");
    assert_no_secrets(
        &snap_a,
        &[PLANTED_USER_A, PLANTED_DIR_A, PLANTED_ERR_A],
        "unreadable source A",
    );

    // 2. A different planted path/reason produces the exact same fixed diagnostic message.
    let path_b = temp.path().join("unreadable-b.json");
    let app_b = cx.new_app();
    let snap_b = capture_scoped(|| {
        app_b.update(|cx| {
            init(cx);
            load(cx, path_b);
            load_policies(cx, &source_b);
        });
    });
    let group_b = find_load_group(&snap_b, "fake-unreadable");
    assert_trace_warn_with_counts_and_outcome(
        &snap_b,
        group_b.id,
        "managed-config-load outcome=unreadable accepted=0",
        "unreadable source B",
    );
    let diag_b =
        assert_diagnostic_warn_with_counts(&snap_b, Some(group_b.id), &[0], "unreadable source B");
    assert_eq!(
        diag_a, diag_b,
        "unreadable diagnostic warn must contain counts and fixed outcomes only"
    );
    assert_no_errors(&snap_b, "unreadable source B");
    assert_no_secrets(
        &snap_b,
        &[PLANTED_USER_B, PLANTED_DIR_B, PLANTED_ERR_B],
        "unreadable source B",
    );

    // 3. With lifecycle tracing disabled (`NoSubscriber`), the diagnostic warn is still emitted.
    let path_c = temp.path().join("unreadable-no-trace.json");
    let app_c = cx.new_app();
    let snap_no_trace = capture_diagnostics_without_tracing(|| {
        app_c.update(|cx| {
            init(cx);
            load(cx, path_c);
            load_policies(cx, &source_a);
        });
    });
    let diag_no_trace = assert_diagnostic_warn_with_counts(
        &snap_no_trace,
        None,
        &[0],
        "unreadable source without lifecycle tracing",
    );
    assert_eq!(diag_no_trace, diag_a);
    assert_no_errors(
        &snap_no_trace,
        "unreadable source without lifecycle tracing",
    );
    assert_no_secrets(
        &snap_no_trace,
        &[PLANTED_USER_A, PLANTED_DIR_A, PLANTED_ERR_A],
        "unreadable source without lifecycle tracing",
    );
}

#[gpui::test]
fn refused_policy_entries_warn_in_trace_and_diagnostic_log(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    const PLANTED_BAD_MODE_A: &str = "secret-mode-alpha-71a";
    const PLANTED_UNKNOWN_NAME_A: &str = "SecretUnknownAlpha82b";
    const PLANTED_PATH_USER_A: &str = "secret-path-user-alpha-93c";
    const PLANTED_PATH_DIR_A: &str = "secret-path-dir-alpha-14d";

    const PLANTED_BAD_MODE_B: &str = "secret-mode-beta-25e";
    const PLANTED_UNKNOWN_NAME_B: &str = "SecretUnknownBeta36f";
    const PLANTED_PATH_USER_B: &str = "secret-path-user-beta-47a";
    const PLANTED_PATH_DIR_B: &str = "secret-path-dir-beta-58b";

    let temp = TempDir::new();
    let source_a = FakePolicySource::loaded(
        "fake-refused",
        [
            ("ThemeMode", json!(PLANTED_BAD_MODE_A)),
            (
                PLANTED_UNKNOWN_NAME_A,
                json!(format!(
                    "/Users/{PLANTED_PATH_USER_A}/Library/{PLANTED_PATH_DIR_A}/policies.json"
                )),
            ),
            ("AutomaticUpdates", json!(true)),
        ],
    );
    let source_b = FakePolicySource::loaded(
        "fake-refused",
        [
            ("ThemeMode", json!(PLANTED_BAD_MODE_B)),
            (
                PLANTED_UNKNOWN_NAME_B,
                json!(format!(
                    "/Users/{PLANTED_PATH_USER_B}/Library/{PLANTED_PATH_DIR_B}/policies.json"
                )),
            ),
            ("AutomaticUpdates", json!(false)),
        ],
    );

    // 1. With lifecycle tracing enabled: WARN appears in the trace AND separately in `log`.
    let path_a = temp.path().join("refused-a.json");
    let app_a = cx.new_app();
    let snap_a = capture_scoped(|| {
        app_a.update(|cx| {
            init(cx);
            load(cx, path_a);
            load_policies(cx, &source_a);
        });
    });
    let group_a = find_load_group(&snap_a, "fake-refused");
    assert_trace_warn_with_counts_and_outcome(
        &snap_a,
        group_a.id,
        "managed-config-load outcome=entries-refused accepted=1 refused=2",
        "refused entries A",
    );
    let diag_a =
        assert_diagnostic_warn_with_counts(&snap_a, Some(group_a.id), &[1, 2], "refused entries A");
    assert_no_errors(&snap_a, "refused entries A");
    assert_no_secrets(
        &snap_a,
        &[
            PLANTED_BAD_MODE_A,
            PLANTED_UNKNOWN_NAME_A,
            PLANTED_PATH_USER_A,
            PLANTED_PATH_DIR_A,
        ],
        "refused entries A",
    );

    // 2. Different planted values/names/paths with the same counts produce the same fixed warning.
    let path_b = temp.path().join("refused-b.json");
    let app_b = cx.new_app();
    let snap_b = capture_scoped(|| {
        app_b.update(|cx| {
            init(cx);
            load(cx, path_b);
            load_policies(cx, &source_b);
        });
    });
    let group_b = find_load_group(&snap_b, "fake-refused");
    assert_trace_warn_with_counts_and_outcome(
        &snap_b,
        group_b.id,
        "managed-config-load outcome=entries-refused accepted=1 refused=2",
        "refused entries B",
    );
    let diag_b =
        assert_diagnostic_warn_with_counts(&snap_b, Some(group_b.id), &[1, 2], "refused entries B");
    assert_eq!(
        diag_a, diag_b,
        "refused-entries diagnostic warn must contain counts and fixed outcomes only"
    );
    assert_no_errors(&snap_b, "refused entries B");
    assert_no_secrets(
        &snap_b,
        &[
            PLANTED_BAD_MODE_B,
            PLANTED_UNKNOWN_NAME_B,
            PLANTED_PATH_USER_B,
            PLANTED_PATH_DIR_B,
        ],
        "refused entries B",
    );

    // 3. With lifecycle tracing disabled (`NoSubscriber`), the diagnostic warn is still emitted.
    let path_c = temp.path().join("refused-no-trace.json");
    let app_c = cx.new_app();
    let snap_no_trace = capture_diagnostics_without_tracing(|| {
        app_c.update(|cx| {
            init(cx);
            load(cx, path_c);
            load_policies(cx, &source_a);
        });
    });
    let diag_no_trace = assert_diagnostic_warn_with_counts(
        &snap_no_trace,
        None,
        &[1, 2],
        "refused entries without lifecycle tracing",
    );
    assert_eq!(diag_no_trace, diag_a);
    assert_no_errors(&snap_no_trace, "refused entries without lifecycle tracing");
    assert_no_secrets(
        &snap_no_trace,
        &[
            PLANTED_BAD_MODE_A,
            PLANTED_UNKNOWN_NAME_A,
            PLANTED_PATH_USER_A,
            PLANTED_PATH_DIR_A,
        ],
        "refused entries without lifecycle tracing",
    );
}

fn settle<T: 'static>(cx: &TestAppContext, task: gpui::Task<T>) -> T {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    slot.borrow_mut().take().expect("task did not complete")
}
