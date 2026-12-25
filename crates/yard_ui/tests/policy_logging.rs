//! Logging and privacy checks for `yard_settings/policy` and policy-aware consumers
//! (`http-configure` and `theme-apply`).
//!
//! Alone in this binary: installs one diagnostic logger and uses a scoped tracing
//! subscriber (`tracing::subscriber::with_default`), never a process-wide subscriber,
//! so it can be run repeatedly without flakiness.

#![cfg(feature = "dev")]

use gpui::TestAppContext;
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
use yard_settings::{PolicyRead, PolicySource, init, is_managed, load, load_policies};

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
}

impl PolicySource for FakePolicySource {
    fn name(&self) -> &'static str {
        self.name
    }

    fn read(&self) -> PolicyRead {
        self.read.clone()
    }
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
    level: tracing::Level,
}

#[derive(Clone, Debug)]
struct Diagnostic {
    level: log::Level,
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
}

fn watched(target: &str) -> bool {
    target.starts_with("yard_settings")
        || target.starts_with("yard_http")
        || target.starts_with("yard_ui")
}

static CAPTURED: Mutex<Captured> = Mutex::new(Captured::new());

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
        let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        captured.diagnostics.push(Diagnostic {
            level: record.level(),
        });
    }

    fn flush(&self) {}
}

#[derive(Default)]
struct Fields {
    values: BTreeMap<&'static str, String>,
}

impl Fields {
    fn insert(&mut self, field: &tracing::field::Field, value: String) {
        if field.name() == "message" {
            // Event messages are not used by these consumer assertions.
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
        captured.events.push(Event {
            level: *metadata.level(),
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

fn text(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(value)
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

#[gpui::test]
fn managed_consumer_logging(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    // 7. `theme-apply` stops logging the mode value when `theme.mode` is managed,
    //    while still logging it when unmanaged.
    for (managed_mode, user_mode, expected_theme) in [
        ("dark", "light", "One Dark"),
        ("light", "dark", "One Light"),
    ] {
        let path = temp
            .path()
            .join(format!("theme-managed-{managed_mode}.json"));
        fs::write(&path, format!(r#"{{"theme": {{"mode": "{user_mode}"}}}}"#)).unwrap();
        let source = FakePolicySource::loaded("fake-theme", [("ThemeMode", json!(managed_mode))]);
        let app = cx.new_app();
        let snap = capture_scoped(|| {
            app.update(|cx| {
                init(cx);
                load(cx, path);
                load_policies(cx, &source);
                yard_ui::init(cx);
                yard_ui::apply_theme_setting(cx);
            });
        });
        app.read(|cx| {
            assert!(is_managed(cx, "theme", "mode"));
            assert_eq!(yard_ui::active_theme(cx), expected_theme);
        });
        let apply_spans: Vec<_> = snap
            .groups
            .iter()
            .filter(|g| g.name == "theme-apply")
            .collect();
        assert!(
            !apply_spans.is_empty(),
            "expected at least one theme-apply group: {:#?}",
            snap.groups
        );
        for span in &apply_spans {
            assert_eq!(span.level, tracing::Level::INFO);
            assert!(snap.entered_groups.contains(&span.id));
            if let Some(mode) = span.fields.get("mode") {
                assert!(
                    !text(mode).eq_ignore_ascii_case(managed_mode),
                    "theme-apply must not log managed mode value {managed_mode:?}: {span:?}"
                );
            }
        }
        assert_no_warnings_or_errors(&snap, "managed theme-apply");
    }

    // Control: unmanaged `theme.mode` still logs its mode value in `theme-apply`.
    {
        let path = temp.path().join("theme-unmanaged.json");
        fs::write(&path, r#"{"theme": {"mode": "light"}}"#).unwrap();
        let app = cx.new_app();
        let snap = capture_scoped(|| {
            app.update(|cx| {
                init(cx);
                load(cx, path);
                load_policies(cx, &FakePolicySource::missing("fake-none"));
                yard_ui::init(cx);
                yard_ui::apply_theme_setting(cx);
            });
        });
        app.read(|cx| {
            assert!(!is_managed(cx, "theme", "mode"));
            assert_eq!(yard_ui::active_theme(cx), "One Light");
        });
        let apply_span = snap
            .groups
            .iter()
            .find(|g| g.name == "theme-apply")
            .expect("unmanaged theme-apply span");
        assert_eq!(
            apply_span.fields.get("mode").map(|value| text(value)),
            Some("light"),
            "unmanaged theme-apply must retain existing mode diagnostic: {apply_span:?}"
        );
    }
}
