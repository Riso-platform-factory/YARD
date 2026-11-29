#![cfg(feature = "dev")]
//! Lifecycle trace and diagnostic log acceptance tests for `yard_migrate::load`.
//!
//! Alone in this binary: installs a process-wide `log` logger once and serializes
//! every test behind a shared lock under `tracing::subscriber::with_default` so
//! no parallel test can race on tracing's callsite interest cache.

use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::{Arc, Mutex, Once},
};
use yard_migrate::{Format, LoadStatus, MigrationStep, load};

const HOME_SENTINEL: &str = "yard-migrate-secret-home-9f4a";
const SECRET_CURRENT: &str = "SECRET_PAYLOAD_CURRENT_7f9a";
const SECRET_V1: &str = "SECRET_PAYLOAD_V1_3c8e";
const SECRET_BLOCKED: &str = "SECRET_PAYLOAD_BLOCKED_9a4b";
const SECRET_NEWER: &str = "SECRET_PAYLOAD_NEWER_2d6f";
const SECRET_CORRUPT: &str = "SECRET_PAYLOAD_CORRUPT_5e1c";
const SECRET_FAILING: &str = "SECRET_PAYLOAD_FAILSTEP_8b3d";
const SECRET_REUSED: &str = "SECRET_PAYLOAD_REUSED_4a9e";
const SECRET_REUSED_BACKUP: &str = "SECRET_PAYLOAD_REUSED_BAK_6c2d";
const SECRET_DECODE_FAIL: &str = "SECRET_PAYLOAD_DECODE_FAIL_1e7b";
const SECRET_FILE_WRITE: &str = "SECRET_PAYLOAD_FILE_WRITE_5f8a";
const SECRET_REUSED_FILE_WRITE: &str = "SECRET_PAYLOAD_REUSED_WRITE_3b6c";

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    target: String,
    level: tracing::Level,
    name: String,
    span_stack: Vec<u64>,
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

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    target: String,
    level: log::Level,
    span_stack: Vec<u64>,
    message: String,
}

#[derive(Default)]
struct Captured {
    next_id: u64,
    spans: BTreeMap<u64, SpanRecord>,
    entered: Vec<u64>,
    entered_spans: BTreeSet<u64>,
    entered_under: BTreeMap<u64, Vec<u64>>,
    step_span_ids: Vec<u64>,
    step_events: Vec<EventRecord>,
    step_diagnostics: Vec<DiagnosticRecord>,
    all_spans: Vec<SpanRecord>,
    all_events: Vec<EventRecord>,
    all_diagnostics: Vec<DiagnosticRecord>,
}

struct Step {
    spans: Vec<SpanRecord>,
    events: Vec<EventRecord>,
    diagnostics: Vec<DiagnosticRecord>,
}

static LOG_LOCK: Mutex<()> = Mutex::new(());
static INIT_LOGGER: Once = Once::new();
static ACTIVE_CAPTURE: Mutex<Option<Arc<Mutex<Captured>>>> = Mutex::new(None);

fn init_logger() {
    INIT_LOGGER.call_once(|| {
        log::set_logger(&Diagnostics).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
    });
}

struct ActiveCaptureGuard;

impl Drop for ActiveCaptureGuard {
    fn drop(&mut self) {
        *ACTIVE_CAPTURE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        let target = ACTIVE_CAPTURE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(captured) = target {
            let mut captured = captured.lock().unwrap_or_else(|e| e.into_inner());
            let entry = DiagnosticRecord {
                target: record.target().to_owned(),
                level: record.level(),
                span_stack: captured.entered.clone(),
                message: record.args().to_string(),
            };
            captured.all_diagnostics.push(entry.clone());
            if entry.target.starts_with("yard_migrate") {
                captured.step_diagnostics.push(entry);
            }
        }
    }

    fn flush(&self) {}
}

#[derive(Default)]
struct FieldMap(BTreeMap<String, String>);

impl tracing::field::Visit for FieldMap {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_u128(&mut self, field: &tracing::field::Field, value: u128) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_i128(&mut self, field: &tracing::field::Field, value: i128) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(
            field.name().to_owned(),
            format!("{value:?}").trim_matches('"').to_owned(),
        );
    }
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

impl Trace {
    fn take_step(&self) -> Step {
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let span_ids = std::mem::take(&mut captured.step_span_ids);
        let spans = span_ids
            .into_iter()
            .filter_map(|id| captured.spans.get(&id).cloned())
            .collect();
        let events = std::mem::take(&mut captured.step_events);
        let diagnostics = std::mem::take(&mut captured.step_diagnostics);
        Step {
            spans,
            events,
            diagnostics,
        }
    }

    fn was_entered(&self, span_id: u64) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entered_spans
            .contains(&span_id)
    }

    fn entered_under(&self, span_id: u64) -> Option<Vec<u64>> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entered_under
            .get(&span_id)
            .cloned()
    }
}

impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::always()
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
        let metadata = attributes.metadata();
        let record = SpanRecord {
            id,
            target: metadata.target().to_owned(),
            level: *metadata.level(),
            name: metadata.name().to_owned(),
            span_stack: captured.entered.clone(),
            fields: fields.0,
        };
        captured.spans.insert(id, record.clone());
        captured.all_spans.push(record);
        if metadata.target().starts_with("yard_migrate")
            || metadata.target().starts_with("yard_paths")
        {
            captured.step_span_ids.push(id);
        }
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, span: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = FieldMap::default();
        values.record(&mut fields);
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(record) = captured.spans.get_mut(&span.into_u64()) {
            record.fields.extend(fields.0.clone());
        }
        if let Some(record) = captured
            .all_spans
            .iter_mut()
            .find(|s| s.id == span.into_u64())
        {
            record.fields.extend(fields.0);
        }
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let metadata = event.metadata();
        let mut fields = FieldMap::default();
        event.record(&mut fields);
        let message = fields.0.remove("message").unwrap_or_default();
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let record = EventRecord {
            target: metadata.target().to_owned(),
            level: *metadata.level(),
            span_stack: captured.entered.clone(),
            message,
            fields: fields.0,
        };
        captured.all_events.push(record.clone());
        if record.target.starts_with("yard_migrate") {
            captured.step_events.push(record);
        }
    }

    fn enter(&self, span: &tracing::span::Id) {
        let id = span.into_u64();
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let parent_stack = captured.entered.clone();
        captured.entered_under.entry(id).or_insert(parent_stack);
        captured.entered.push(id);
        captured.entered_spans.insert(id);
    }

    fn exit(&self, span: &tracing::span::Id) {
        let id = span.into_u64();
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = captured.entered.iter().rposition(|&open| open == id) {
            captured.entered.remove(pos);
        }
    }
}

fn step_1_to_2(value: &mut Value) -> Result<(), String> {
    let map = value
        .as_object_mut()
        .ok_or_else(|| "expected object".to_owned())?;
    let title = map
        .remove("title")
        .ok_or_else(|| "missing title".to_owned())?;
    map.insert("name".to_owned(), title);
    Ok(())
}

fn step_2_to_3(value: &mut Value) -> Result<(), String> {
    let map = value
        .as_object_mut()
        .ok_or_else(|| "expected object".to_owned())?;
    map.insert("migrated_v3".to_owned(), json!(true));
    Ok(())
}

fn step_2_fail(_: &mut Value) -> Result<(), String> {
    Err("step 2 invariant violated".to_owned())
}

const STEPS_V3: &[MigrationStep] = &[step_1_to_2, step_2_to_3];
const STEPS_FAILING: &[MigrationStep] = &[step_1_to_2, step_2_fail];

const FORMAT_V3: Format = Format {
    name: "sample",
    current: 3,
    steps: STEPS_V3,
};

const FORMAT_FAILING: Format = Format {
    name: "sample",
    current: 3,
    steps: STEPS_FAILING,
};

fn decode_v3(value: Value) -> Result<String, String> {
    if value.get("version").and_then(Value::as_u64) != Some(3) {
        return Err("expected version 3".to_owned());
    }
    value
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "missing name".to_owned())
}

fn diag_levels(records: &[DiagnosticRecord], level: log::Level) -> Vec<&DiagnosticRecord> {
    records.iter().filter(|r| r.level == level).collect()
}

fn format_fields(fields: &BTreeMap<String, String>) -> String {
    fields
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn assert_privacy(trace: &Trace, root: &Path, home: &Path, secrets: &[&str]) {
    let captured = trace.0.lock().unwrap_or_else(|e| e.into_inner());
    let root_path_str = root.to_string_lossy().into_owned();
    let home_path_str = home.to_string_lossy().into_owned();

    let mut all_lines = Vec::new();
    let mut yard_migrate_lines = Vec::new();

    for span in &captured.all_spans {
        let line = format!(
            "span {} {} {} {}",
            span.target,
            span.level,
            span.name,
            format_fields(&span.fields)
        );
        if span.target.starts_with("yard_migrate") {
            yard_migrate_lines.push(line.clone());
        }
        all_lines.push(line);
    }
    for event in &captured.all_events {
        let line = format!(
            "event {} {} {} {}",
            event.target,
            event.level,
            event.message,
            format_fields(&event.fields)
        );
        if event.target.starts_with("yard_migrate") {
            yard_migrate_lines.push(line.clone());
        }
        all_lines.push(line);
    }
    for diag in &captured.all_diagnostics {
        let line = format!("log {} {}: {}", diag.target, diag.level, diag.message);
        if diag.target.starts_with("yard_migrate") {
            yard_migrate_lines.push(line.clone());
        }
        all_lines.push(line);
    }

    for &secret in secrets {
        assert!(
            all_lines.iter().all(|line| !line.contains(secret)),
            "a log or trace line leaked file content ({secret}): {all_lines:#?}"
        );
    }

    for forbidden_path in [
        root_path_str.as_str(),
        home_path_str.as_str(),
        HOME_SENTINEL,
    ] {
        assert!(
            yard_migrate_lines
                .iter()
                .all(|line| !line.contains(forbidden_path)),
            "a `yard_migrate` log or trace line leaked the temporary folder path ({forbidden_path}): {yard_migrate_lines:#?}"
        );
    }
}

#[test]
fn load_logging_groups_levels_and_privacy() {
    let _lock = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    init_logger();

    let trace = Trace::default();
    *ACTIVE_CAPTURE.lock().unwrap_or_else(|e| e.into_inner()) = Some(trace.0.clone());
    let _capture_guard = ActiveCaptureGuard;

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join(HOME_SENTINEL);
    fs::create_dir_all(&home).unwrap();

    tracing::subscriber::with_default(trace.clone(), || {
        // 1. Missing: no group, no WARN/ERROR.
        {
            let missing_path = home.join("missing.json");
            let loaded = load(&missing_path, &FORMAT_V3, decode_v3);
            assert!(matches!(loaded.status, LoadStatus::Missing));

            let step = trace.take_step();
            assert!(
                step.spans.is_empty(),
                "missing file must not open any group: {:#?}",
                step.spans
            );
            assert!(
                step.diagnostics.is_empty(),
                "missing file must not log diagnostics: {:#?}",
                step.diagnostics
            );
        }

        // 2. Current: no group, no WARN/ERROR.
        {
            let current_path = home.join("current.json");
            let payload = json!({
                "version": 3,
                "name": SECRET_CURRENT,
                "migrated_v3": true
            });
            fs::write(&current_path, serde_json::to_vec(&payload).unwrap()).unwrap();

            let loaded = load(&current_path, &FORMAT_V3, decode_v3);
            assert!(matches!(loaded.status, LoadStatus::Current));

            let step = trace.take_step();
            assert!(
                step.spans.is_empty(),
                "current file must not open any group: {:#?}",
                step.spans
            );
            assert!(
                step.diagnostics.is_empty(),
                "current file must not log diagnostics: {:#?}",
                step.diagnostics
            );
        }

        // 3. Migration v1 -> v3: `file-migrate{file, from, to}` with two `step applied`
        //    debug events (with exact `from` and `to` fields) and `migrated`, plus
        //    `file-backup{file, backup}`.
        {
            let migrate_path = home.join("migrate.json");
            let payload = json!({
                "version": 1,
                "title": SECRET_V1
            });
            fs::write(&migrate_path, serde_json::to_vec(&payload).unwrap()).unwrap();

            let loaded = load(&migrate_path, &FORMAT_V3, decode_v3);
            assert!(matches!(
                loaded.status,
                LoadStatus::Migrated { from: 1, to: 3 }
            ));

            let step = trace.take_step();
            let migrate_spans: Vec<_> = step
                .spans
                .iter()
                .filter(|s| s.name == "file-migrate")
                .collect();
            assert_eq!(
                migrate_spans.len(),
                1,
                "expected one `file-migrate` span: {:#?}",
                step.spans
            );
            let migrate_span = migrate_spans[0];
            assert_eq!(migrate_span.level, tracing::Level::INFO);
            assert!(
                trace.was_entered(migrate_span.id),
                "`file-migrate` span must be entered while migrating"
            );
            assert_eq!(
                migrate_span.fields.get("file").map(String::as_str),
                Some("sample"),
                "`file-migrate` must log Format::name in `file`: {migrate_span:#?}"
            );
            assert_eq!(
                migrate_span.fields.get("from").map(String::as_str),
                Some("1"),
                "`file-migrate` must log from=1: {migrate_span:#?}"
            );
            assert_eq!(
                migrate_span.fields.get("to").map(String::as_str),
                Some("3"),
                "`file-migrate` must log to=3: {migrate_span:#?}"
            );

            let migrate_events: Vec<_> = step
                .events
                .iter()
                .filter(|e| e.span_stack.contains(&migrate_span.id))
                .collect();

            let step_applied: Vec<_> = migrate_events
                .iter()
                .filter(|e| e.level == tracing::Level::DEBUG && e.message == "step applied")
                .collect();
            assert_eq!(
                step_applied.len(),
                2,
                "expected one `debug!(\"step applied\")` per step inside `file-migrate`: {migrate_events:#?}"
            );
            assert_eq!(
                step_applied[0].fields.get("from").map(String::as_str),
                Some("1"),
                "first `step applied` must log from=1: {:?}",
                step_applied[0]
            );
            assert_eq!(
                step_applied[0].fields.get("to").map(String::as_str),
                Some("2"),
                "first `step applied` must log to=2: {:?}",
                step_applied[0]
            );
            assert_eq!(
                step_applied[1].fields.get("from").map(String::as_str),
                Some("2"),
                "second `step applied` must log from=2: {:?}",
                step_applied[1]
            );
            assert_eq!(
                step_applied[1].fields.get("to").map(String::as_str),
                Some("3"),
                "second `step applied` must log to=3: {:?}",
                step_applied[1]
            );

            let migrated_events: Vec<_> = migrate_events
                .iter()
                .filter(|e| e.level == tracing::Level::DEBUG && e.message == "migrated")
                .collect();
            assert_eq!(
                migrated_events.len(),
                1,
                "expected one `debug!(\"migrated\")` inside `file-migrate`: {migrate_events:#?}"
            );

            let backup_spans: Vec<_> = step
                .spans
                .iter()
                .filter(|s| s.name == "file-backup")
                .collect();
            assert_eq!(
                backup_spans.len(),
                1,
                "expected one `file-backup` span: {:#?}",
                step.spans
            );
            let backup_span = backup_spans[0];
            assert_eq!(backup_span.level, tracing::Level::INFO);
            assert!(
                trace.was_entered(backup_span.id),
                "`file-backup` span must be entered while writing backup"
            );
            assert_eq!(
                backup_span.fields.get("file").map(String::as_str),
                Some("sample"),
                "`file-backup` must log Format::name in `file`: {backup_span:#?}"
            );
            let backup_field = backup_span
                .fields
                .get("backup")
                .expect("`file-backup` must carry `backup` field");
            assert!(
                backup_field.contains("v1.bak")
                    && !backup_field.contains('/')
                    && !backup_field.contains('\\'),
                "`file-backup` `backup` field must name the backup without a directory path: {backup_span:#?}"
            );

            assert!(
                diag_levels(&step.diagnostics, log::Level::Warn).is_empty(),
                "successful migration must not log WARN: {:#?}",
                step.diagnostics
            );
            assert!(
                diag_levels(&step.diagnostics, log::Level::Error).is_empty(),
                "successful migration must not log ERROR: {:#?}",
                step.diagnostics
            );

            // Second load on the migrated file is Current and opens no group.
            let second = load(&migrate_path, &FORMAT_V3, decode_v3);
            assert!(matches!(second.status, LoadStatus::Current));
            let second_step = trace.take_step();
            assert!(
                second_step.spans.is_empty(),
                "second load after migration must not open any group: {:#?}",
                second_step.spans
            );
            assert!(second_step.diagnostics.is_empty());
        }

        // 4. Backup failed (folder at `<file>.v1.bak`): WARN once, no ERROR.
        {
            let blocked_dir = home.join("blocked");
            fs::create_dir_all(&blocked_dir).unwrap();
            let blocked_path = blocked_dir.join("sample.json");
            let payload = json!({
                "version": 1,
                "title": SECRET_BLOCKED
            });
            fs::write(&blocked_path, serde_json::to_vec(&payload).unwrap()).unwrap();
            let blocker = blocked_dir.join("sample.json.v1.bak");
            fs::create_dir_all(&blocker).unwrap();
            fs::write(blocker.join("keep"), b"x").unwrap();

            let loaded = load(&blocked_path, &FORMAT_V3, decode_v3);
            assert!(matches!(
                loaded.status,
                LoadStatus::Migrated { from: 1, to: 3 }
            ));
            assert!(!loaded.writable);

            let step = trace.take_step();
            assert_eq!(
                step.spans
                    .iter()
                    .filter(|s| s.name == "file-backup")
                    .count(),
                1,
                "failed backup write must still run inside `file-backup`: {:#?}",
                step.spans
            );
            assert_eq!(
                diag_levels(&step.diagnostics, log::Level::Warn).len(),
                1,
                "backup failure must log WARN once: {:#?}",
                step.diagnostics
            );
            assert!(
                diag_levels(&step.diagnostics, log::Level::Error).is_empty(),
                "backup failure must not log ERROR: {:#?}",
                step.diagnostics
            );
        }

        // 5. Newer file: no group, WARN once, no ERROR.
        {
            let newer_path = home.join("newer.json");
            let payload = json!({
                "version": 99,
                "name": SECRET_NEWER
            });
            fs::write(&newer_path, serde_json::to_vec(&payload).unwrap()).unwrap();

            let loaded = load(&newer_path, &FORMAT_V3, decode_v3);
            assert!(matches!(loaded.status, LoadStatus::Newer { found: 99 }));

            let step = trace.take_step();
            assert!(
                step.spans.is_empty(),
                "newer file must not open any group: {:#?}",
                step.spans
            );
            assert_eq!(
                diag_levels(&step.diagnostics, log::Level::Warn).len(),
                1,
                "newer file must log WARN once: {:#?}",
                step.diagnostics
            );
            assert!(
                diag_levels(&step.diagnostics, log::Level::Error).is_empty(),
                "newer file must not log ERROR: {:#?}",
                step.diagnostics
            );
        }

        // 6. Corrupt file: no group, WARN once, no ERROR.
        {
            let corrupt_path = home.join("corrupt.json");
            fs::write(&corrupt_path, format!("not json {SECRET_CORRUPT}")).unwrap();

            let loaded = load(&corrupt_path, &FORMAT_V3, decode_v3);
            assert!(matches!(loaded.status, LoadStatus::Corrupt));

            let step = trace.take_step();
            assert!(
                step.spans.is_empty(),
                "corrupt file must not open any group: {:#?}",
                step.spans
            );
            assert_eq!(
                diag_levels(&step.diagnostics, log::Level::Warn).len(),
                1,
                "corrupt file must log WARN once: {:#?}",
                step.diagnostics
            );
            assert!(
                diag_levels(&step.diagnostics, log::Level::Error).is_empty(),
                "corrupt file must not log ERROR: {:#?}",
                step.diagnostics
            );
        }

        // 7. Unreadable file (folder at path): no group, WARN once, no ERROR.
        {
            let unreadable_path = home.join("unreadable.json");
            fs::create_dir_all(&unreadable_path).unwrap();

            let loaded = load(&unreadable_path, &FORMAT_V3, decode_v3);
            assert!(matches!(loaded.status, LoadStatus::Unreadable));

            let step = trace.take_step();
            assert!(
                step.spans.is_empty(),
                "unreadable file must not open any group: {:#?}",
                step.spans
            );
            assert_eq!(
                diag_levels(&step.diagnostics, log::Level::Warn).len(),
                1,
                "unreadable file must log WARN once: {:#?}",
                step.diagnostics
            );
            assert!(
                diag_levels(&step.diagnostics, log::Level::Error).is_empty(),
                "unreadable file must not log ERROR: {:#?}",
                step.diagnostics
            );
        }

        // 8. Failing migration step: `file-migrate` opened, ERROR once inside it,
        //    no `migrated` event, no `file-backup`, no WARN.
        {
            let failing_path = home.join("failing.json");
            let payload = json!({
                "version": 1,
                "title": SECRET_FAILING
            });
            fs::write(&failing_path, serde_json::to_vec(&payload).unwrap()).unwrap();

            let loaded = load(&failing_path, &FORMAT_FAILING, decode_v3);
            assert!(matches!(
                loaded.status,
                LoadStatus::MigrationFailed { from: 1 }
            ));

            let step = trace.take_step();
            let migrate_spans: Vec<_> = step
                .spans
                .iter()
                .filter(|s| s.name == "file-migrate")
                .collect();
            assert_eq!(
                migrate_spans.len(),
                1,
                "failing migration must run inside `file-migrate`: {:#?}",
                step.spans
            );
            assert!(
                step.spans.iter().all(|s| s.name != "file-backup"),
                "failing migration must not open `file-backup`: {:#?}",
                step.spans
            );
            assert!(
                step.events.iter().all(|e| e.message != "migrated"),
                "failing migration must not log `migrated`: {:#?}",
                step.events
            );

            let errors = diag_levels(&step.diagnostics, log::Level::Error);
            assert_eq!(
                errors.len(),
                1,
                "failing migration step must log ERROR once: {:#?}",
                step.diagnostics
            );
            assert!(
                errors[0].span_stack.contains(&migrate_spans[0].id),
                "failing step ERROR must be logged inside `file-migrate`: {errors:#?}"
            );
            assert!(
                diag_levels(&step.diagnostics, log::Level::Warn).is_empty(),
                "failing migration step must not log WARN: {:#?}",
                step.diagnostics
            );
        }

        // 9. Reused existing `.v1.bak`: `file-migrate` opened, no `file-backup`, no WARN/ERROR.
        {
            let reused_path = home.join("reused.json");
            let reused_backup = home.join("reused.json.v1.bak");
            let payload = json!({
                "version": 1,
                "title": SECRET_REUSED
            });
            fs::write(&reused_path, serde_json::to_vec(&payload).unwrap()).unwrap();
            fs::write(
                &reused_backup,
                format!("earlier preserved backup {SECRET_REUSED_BACKUP}"),
            )
            .unwrap();

            let loaded = load(&reused_path, &FORMAT_V3, decode_v3);
            assert!(matches!(
                loaded.status,
                LoadStatus::Migrated { from: 1, to: 3 }
            ));
            assert!(loaded.writable);

            let step = trace.take_step();
            let migrate_spans: Vec<_> = step
                .spans
                .iter()
                .filter(|s| s.name == "file-migrate")
                .collect();
            assert_eq!(
                migrate_spans.len(),
                1,
                "migration reusing `.v1.bak` must open one `file-migrate` span: {:#?}",
                step.spans
            );
            assert!(
                step.spans.iter().all(|s| s.name != "file-backup"),
                "reusing an existing `.v1.bak` must not open `file-backup`: {:#?}",
                step.spans
            );
            assert!(
                step.events.iter().any(|e| e.level == tracing::Level::DEBUG
                    && e.message == "migrated"
                    && e.span_stack.contains(&migrate_spans[0].id)),
                "migration reusing `.v1.bak` must still log `migrated`: {:#?}",
                step.events
            );
            assert!(
                diag_levels(&step.diagnostics, log::Level::Warn).is_empty(),
                "migration reusing `.v1.bak` must not log WARN: {:#?}",
                step.diagnostics
            );
            assert!(
                diag_levels(&step.diagnostics, log::Level::Error).is_empty(),
                "migration reusing `.v1.bak` must not log ERROR: {:#?}",
                step.diagnostics
            );
        }

        // 10. Steps whose result does not decode: `file-migrate` opened, ERROR once
        //     inside it, no `file-backup`, no `migrated`, no WARN.
        {
            let decode_fail_path = home.join("decode_fail.json");
            let payload = json!({
                "version": 1,
                "title": SECRET_DECODE_FAIL
            });
            fs::write(&decode_fail_path, serde_json::to_vec(&payload).unwrap()).unwrap();

            let loaded: yard_migrate::Loaded<String> = load(&decode_fail_path, &FORMAT_V3, |_| {
                Err("migrated payload failed to decode".to_owned())
            });
            assert!(matches!(
                loaded.status,
                LoadStatus::MigrationFailed { from: 1 }
            ));
            assert!(loaded.value.is_none());
            assert!(!loaded.writable);

            let step = trace.take_step();
            let migrate_spans: Vec<_> = step
                .spans
                .iter()
                .filter(|s| s.name == "file-migrate")
                .collect();
            assert_eq!(
                migrate_spans.len(),
                1,
                "failed decode after steps must run inside `file-migrate`: {:#?}",
                step.spans
            );
            let step_applied_count = step
                .events
                .iter()
                .filter(|e| {
                    e.level == tracing::Level::DEBUG
                        && e.message == "step applied"
                        && e.span_stack.contains(&migrate_spans[0].id)
                })
                .count();
            assert_eq!(
                step_applied_count, 2,
                "all steps must have run before decode failed: {:#?}",
                step.events
            );
            assert!(
                step.spans.iter().all(|s| s.name != "file-backup"),
                "failed decode after steps must not open `file-backup`: {:#?}",
                step.spans
            );
            assert!(
                step.events.iter().all(|e| e.message != "migrated"),
                "failed decode after steps must not log `migrated`: {:#?}",
                step.events
            );

            let errors = diag_levels(&step.diagnostics, log::Level::Error);
            assert_eq!(
                errors.len(),
                1,
                "failed decode after migration steps must log ERROR once: {:#?}",
                step.diagnostics
            );
            assert!(
                errors[0].span_stack.contains(&migrate_spans[0].id),
                "failed decode ERROR must be logged inside `file-migrate`: {errors:#?}"
            );
            assert!(
                diag_levels(&step.diagnostics, log::Level::Warn).is_empty(),
                "failed decode after migration steps must not log WARN: {:#?}",
                step.diagnostics
            );
        }
    });

    assert_privacy(
        &trace,
        root.path(),
        &home,
        &[
            SECRET_CURRENT,
            SECRET_V1,
            SECRET_BLOCKED,
            SECRET_NEWER,
            SECRET_CORRUPT,
            SECRET_FAILING,
            SECRET_REUSED,
            SECRET_REUSED_BACKUP,
            SECRET_DECODE_FAIL,
        ],
    );
}

#[test]
fn migration_keeps_file_write_groups_nested_and_ordered() {
    let _lock = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    init_logger();

    let trace = Trace::default();
    *ACTIVE_CAPTURE.lock().unwrap_or_else(|e| e.into_inner()) = Some(trace.0.clone());
    let _capture_guard = ActiveCaptureGuard;

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join(HOME_SENTINEL);
    fs::create_dir_all(&home).unwrap();

    tracing::subscriber::with_default(trace.clone(), || {
        // 1. Fresh migration: backup `file-write` nested inside `file-backup`,
        //    followed by final replacement `file-write` nested inside `file-migrate`.
        {
            let write_order_path = home.join("write_order.json");
            let expected_backup_path = home.join("write_order.json.v1.bak");
            let payload = json!({
                "version": 1,
                "title": SECRET_FILE_WRITE
            });
            fs::write(&write_order_path, serde_json::to_vec(&payload).unwrap()).unwrap();

            let loaded = load(&write_order_path, &FORMAT_V3, decode_v3);
            assert!(matches!(
                loaded.status,
                LoadStatus::Migrated { from: 1, to: 3 }
            ));
            assert!(loaded.writable);

            let step = trace.take_step();
            let migrate_spans: Vec<_> = step
                .spans
                .iter()
                .filter(|s| s.name == "file-migrate")
                .collect();
            assert_eq!(
                migrate_spans.len(),
                1,
                "expected one `file-migrate` span: {:#?}",
                step.spans
            );
            let migrate_span = migrate_spans[0];

            let backup_spans: Vec<_> = step
                .spans
                .iter()
                .filter(|s| s.name == "file-backup")
                .collect();
            assert_eq!(
                backup_spans.len(),
                1,
                "expected one `file-backup` span: {:#?}",
                step.spans
            );
            let backup_span = backup_spans[0];
            assert_eq!(
                backup_span.span_stack,
                vec![migrate_span.id],
                "`file-backup` must be nested inside `file-migrate`: {backup_span:#?}"
            );
            assert_eq!(
                trace.entered_under(backup_span.id),
                Some(vec![migrate_span.id]),
                "`file-backup` must be entered inside `file-migrate`: {backup_span:#?}"
            );

            let file_writes: Vec<_> = step
                .spans
                .iter()
                .filter(|s| s.name == "file-write")
                .collect();
            assert_eq!(
                file_writes.len(),
                2,
                "migration must keep both `yard_paths::write_atomic` `file-write` groups (backup then final replacement): {:#?}",
                step.spans
            );

            let backup_write = file_writes[0];
            let final_write = file_writes[1];
            assert!(
                backup_write.id < final_write.id,
                "backup `file-write` must precede final replacement `file-write`: {file_writes:#?}"
            );

            assert!(
                backup_write.target.starts_with("yard_paths"),
                "backup `file-write` must come from `yard_paths`: {backup_write:#?}"
            );
            assert_eq!(backup_write.level, tracing::Level::INFO);
            assert!(trace.was_entered(backup_write.id));
            assert_eq!(
                backup_write.span_stack,
                vec![migrate_span.id, backup_span.id],
                "backup `file-write` must be nested inside `file-backup` (within `file-migrate`): {backup_write:#?}"
            );
            assert_eq!(
                trace.entered_under(backup_write.id),
                Some(vec![migrate_span.id, backup_span.id]),
                "backup `file-write` must be entered inside `file-backup`: {backup_write:#?}"
            );
            let expected_backup_str = expected_backup_path.display().to_string();
            assert_eq!(
                backup_write.fields.get("path").map(String::as_str),
                Some(expected_backup_str.as_str()),
                "backup `file-write` must record the backup path: {backup_write:#?}"
            );

            assert!(
                final_write.target.starts_with("yard_paths"),
                "final `file-write` must come from `yard_paths`: {final_write:#?}"
            );
            assert_eq!(final_write.level, tracing::Level::INFO);
            assert!(trace.was_entered(final_write.id));
            assert_eq!(
                final_write.span_stack,
                vec![migrate_span.id],
                "final replacement `file-write` must be nested directly inside `file-migrate` (after `file-backup` exits): {final_write:#?}"
            );
            assert_eq!(
                trace.entered_under(final_write.id),
                Some(vec![migrate_span.id]),
                "final replacement `file-write` must be entered inside `file-migrate`: {final_write:#?}"
            );
            let expected_target_str = write_order_path.display().to_string();
            assert_eq!(
                final_write.fields.get("path").map(String::as_str),
                Some(expected_target_str.as_str()),
                "final replacement `file-write` must record the target path: {final_write:#?}"
            );
        }

        // 2. Reused existing `.v1.bak`: no `file-backup`, only the final replacement `file-write`
        //    nested directly inside `file-migrate`.
        {
            let reuse_path = home.join("reuse_write.json");
            let reuse_backup = home.join("reuse_write.json.v1.bak");
            let payload = json!({
                "version": 1,
                "title": SECRET_REUSED_FILE_WRITE
            });
            fs::write(&reuse_path, serde_json::to_vec(&payload).unwrap()).unwrap();
            fs::write(&reuse_backup, b"existing backup").unwrap();

            let loaded = load(&reuse_path, &FORMAT_V3, decode_v3);
            assert!(matches!(
                loaded.status,
                LoadStatus::Migrated { from: 1, to: 3 }
            ));
            assert!(loaded.writable);

            let step = trace.take_step();
            let migrate_spans: Vec<_> = step
                .spans
                .iter()
                .filter(|s| s.name == "file-migrate")
                .collect();
            assert_eq!(migrate_spans.len(), 1);
            let migrate_span = migrate_spans[0];
            assert!(
                step.spans.iter().all(|s| s.name != "file-backup"),
                "reused backup must not open `file-backup`: {:#?}",
                step.spans
            );

            let file_writes: Vec<_> = step
                .spans
                .iter()
                .filter(|s| s.name == "file-write")
                .collect();
            assert_eq!(
                file_writes.len(),
                1,
                "reused backup must emit only the final replacement `file-write`: {:#?}",
                step.spans
            );
            let final_write = file_writes[0];
            assert_eq!(final_write.span_stack, vec![migrate_span.id]);
            assert_eq!(
                trace.entered_under(final_write.id),
                Some(vec![migrate_span.id])
            );
            let expected_reuse_str = reuse_path.display().to_string();
            assert_eq!(
                final_write.fields.get("path").map(String::as_str),
                Some(expected_reuse_str.as_str()),
                "final replacement `file-write` must record the target path: {final_write:#?}"
            );
        }
    });

    assert_privacy(
        &trace,
        root.path(),
        &home,
        &[SECRET_FILE_WRITE, SECRET_REUSED_FILE_WRITE],
    );
}
