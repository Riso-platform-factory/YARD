//! Diagnostic warnings remain available when no tracing subscriber listens.

use gpui::TestAppContext;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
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
        fs::remove_dir_all(&self.0).expect("remove temporary policy directory");
    }
}

use yard_settings::{PolicyRead, PolicySource, init, load, load_policies};

static TEST_LOCK: Mutex<()> = Mutex::new(());
static RECORDS: Mutex<Vec<Diagnostic>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    log::set_logger(&Diagnostics).expect("install diagnostic logger");
    log::set_max_level(log::LevelFilter::Trace);
}

struct Diagnostics;
impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_settings")
    }
    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            RECORDS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(Diagnostic {
                    target: record.target().to_owned(),
                    level: record.level(),
                    group: None,
                    message: record.args().to_string(),
                });
        }
    }
    fn flush(&self) {}
}

struct FakePolicySource {
    name: &'static str,
    read: PolicyRead,
}
impl FakePolicySource {
    fn unreadable(name: &'static str, reason: &'static str) -> Self {
        Self {
            name,
            read: PolicyRead::Unreadable(reason),
        }
    }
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
}
impl PolicySource for FakePolicySource {
    fn name(&self) -> &'static str {
        self.name
    }
    fn read(&self) -> PolicyRead {
        self.read.clone()
    }
}

#[derive(Debug)]
struct Diagnostic {
    target: String,
    level: log::Level,
    group: Option<u64>,
    message: String,
}
type Group = yard_log_capture::TraceGroup;
type Event = yard_log_capture::TraceLine;
struct Snapshot {
    groups: Vec<Group>,
    events: Vec<Event>,
    diagnostics: Vec<Diagnostic>,
}

fn capture_diagnostics_without_tracing(f: impl FnOnce()) -> Snapshot {
    RECORDS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::new(), f);
    Snapshot {
        groups: Vec::new(),
        events: Vec::new(),
        diagnostics: std::mem::take(&mut *RECORDS.lock().unwrap_or_else(|e| e.into_inner())),
    }
}
fn contains_number(message: &str, expected: u64) -> bool {
    let target = expected.to_string();
    message
        .split(|ch: char| !ch.is_ascii_digit())
        .any(|token| token == target)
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
            if event.message.contains(sentinel) {
                leaks.push(format!("event message leaked {sentinel:?}: {event:?}"));
            }
            for (name, value) in &event.fields {
                if name.contains(sentinel) || value.contains(sentinel) {
                    leaks.push(format!("event field leaked {sentinel:?}: {event:?}"));
                }
            }
        }
        for diagnostic in &snapshot.diagnostics {
            if diagnostic.message.contains(sentinel) || diagnostic.target.contains(sentinel) {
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

#[gpui::test]
fn unreadable_policy_source_warns_without_tracing(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    const PLANTED_USER_A: &str = "secret-user-alpha-19f";
    const PLANTED_DIR_A: &str = "secret-dir-alpha-28e";
    const PLANTED_ERR_A: &str = "secret-reason-alpha-37d";

    let temp = TempDir::new();
    let source_a = FakePolicySource::unreadable(
        "fake-unreadable",
        "/Users/secret-user-alpha-19f/Library/secret-dir-alpha-28e/policies.json: secret-reason-alpha-37d",
    );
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
    assert_eq!(
        diag_no_trace,
        "managed-config-load outcome=unreadable accepted=0"
    );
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
fn refused_policy_entries_warn_without_tracing(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    const PLANTED_BAD_MODE_A: &str = "secret-mode-alpha-71a";
    const PLANTED_UNKNOWN_NAME_A: &str = "SecretUnknownAlpha82b";
    const PLANTED_PATH_USER_A: &str = "secret-path-user-alpha-93c";
    const PLANTED_PATH_DIR_A: &str = "secret-path-dir-alpha-14d";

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
    assert_eq!(
        diag_no_trace,
        "managed-config-load outcome=entries-refused accepted=1 refused=2"
    );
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
