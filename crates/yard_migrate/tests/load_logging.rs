//! Lifecycle trace and diagnostic log tests for `yard_migrate::load`.

use serde_json::{Value, json};
use std::{fs, path::Path};
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine, group_and_descendants};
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

fn migrate_groups(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|g| g.target.starts_with("yard_migrate"))
        .collect()
}

fn migrate_lines(trace: &Trace) -> Vec<TraceLine> {
    trace
        .lines()
        .into_iter()
        .filter(|l| l.target.starts_with("yard_migrate"))
        .collect()
}

fn migrate_diagnostics(trace: &Trace) -> Vec<DiagnosticRecord> {
    trace
        .records()
        .into_iter()
        .filter(|r| r.target.starts_with("yard_migrate"))
        .collect()
}

fn diag_levels(records: &[DiagnosticRecord], level: log::Level) -> Vec<&DiagnosticRecord> {
    records.iter().filter(|r| r.level == level).collect()
}

fn lines_under(trace: &Trace, root_id: u64) -> Vec<TraceLine> {
    let groups = trace.groups();
    let ids = group_and_descendants(&groups, root_id);
    trace
        .lines()
        .into_iter()
        .filter(|l| {
            l.target.starts_with("yard_migrate") && l.group.is_some_and(|id| ids.contains(&id))
        })
        .collect()
}

fn is_under(groups: &[TraceGroup], group_id: Option<u64>, ancestor_id: u64) -> bool {
    group_id.is_some_and(|id| group_and_descendants(groups, ancestor_id).contains(&id))
}

fn assert_privacy(trace: &Trace, root: &Path, home: &Path, secrets: &[&str]) {
    trace.assert_absent(secrets, "yard_migrate log or trace leaked file content");

    let root_path_str = root.to_string_lossy().into_owned();
    let home_path_str = home.to_string_lossy().into_owned();
    let mut yard_migrate_lines = Vec::new();
    for group in migrate_groups(trace) {
        yard_migrate_lines.push(format!(
            "span {} {} {} {:?}",
            group.target, group.level, group.name, group.fields
        ));
    }
    for line in migrate_lines(trace) {
        yard_migrate_lines.push(format!(
            "event {} {} {} {:?}",
            line.target, line.level, line.message, line.fields
        ));
    }
    for diag in migrate_diagnostics(trace) {
        yard_migrate_lines.push(format!(
            "log {} {}: {}",
            diag.target, diag.level, diag.message
        ));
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
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join(HOME_SENTINEL);
    fs::create_dir_all(&home).unwrap();

    // 1. Missing: no group, no WARN/ERROR.
    yard_log_capture::capture_logs(|trace| {
        let missing_path = home.join("missing.json");
        let loaded = load(&missing_path, &FORMAT_V3, decode_v3);
        assert!(matches!(loaded.status, LoadStatus::Missing));

        let groups = migrate_groups(trace);
        let diags = migrate_diagnostics(trace);
        assert!(
            groups.is_empty(),
            "missing file must not open any group: {groups:#?}"
        );
        assert!(
            diags.is_empty(),
            "missing file must not log diagnostics: {diags:#?}"
        );
        assert_privacy(trace, root.path(), &home, &[SECRET_CURRENT]);
    });

    // 2. Current: no group, no WARN/ERROR.
    yard_log_capture::capture_logs(|trace| {
        let current_path = home.join("current.json");
        let payload = json!({
            "version": 3,
            "name": SECRET_CURRENT,
            "migrated_v3": true
        });
        fs::write(&current_path, serde_json::to_vec(&payload).unwrap()).unwrap();

        let loaded = load(&current_path, &FORMAT_V3, decode_v3);
        assert!(matches!(loaded.status, LoadStatus::Current));

        let groups = migrate_groups(trace);
        let diags = migrate_diagnostics(trace);
        assert!(
            groups.is_empty(),
            "current file must not open any group: {groups:#?}"
        );
        assert!(
            diags.is_empty(),
            "current file must not log diagnostics: {diags:#?}"
        );
        assert_privacy(trace, root.path(), &home, &[SECRET_CURRENT]);
    });

    // 3. Migration v1 -> v3: `file-migrate{file, from, to}` with two `step applied`
    //    debug events (with exact `from` and `to` fields) and `migrated`, plus
    //    `file-backup{file, backup}`.
    let migrate_path = home.join("migrate.json");
    yard_log_capture::capture_logs(|trace| {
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

        let groups = migrate_groups(trace);
        let diags = migrate_diagnostics(trace);
        let migrate_spans: Vec<_> = groups.iter().filter(|s| s.name == "file-migrate").collect();
        assert_eq!(
            migrate_spans.len(),
            1,
            "expected one `file-migrate` span: {groups:#?}"
        );
        let migrate_span = migrate_spans[0];
        assert_eq!(migrate_span.level, tracing::Level::INFO);
        assert!(
            migrate_span.entered,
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

        let migrate_events = lines_under(trace, migrate_span.id);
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

        let backup_spans: Vec<_> = groups.iter().filter(|s| s.name == "file-backup").collect();
        assert_eq!(
            backup_spans.len(),
            1,
            "expected one `file-backup` span: {groups:#?}"
        );
        let backup_span = backup_spans[0];
        assert_eq!(backup_span.level, tracing::Level::INFO);
        assert!(
            backup_span.entered,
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
            diag_levels(&diags, log::Level::Warn).is_empty(),
            "successful migration must not log WARN: {diags:#?}"
        );
        assert!(
            diag_levels(&diags, log::Level::Error).is_empty(),
            "successful migration must not log ERROR: {diags:#?}"
        );
        assert_privacy(trace, root.path(), &home, &[SECRET_V1]);
    });

    // Second load on the migrated file is Current and opens no group.
    yard_log_capture::capture_logs(|trace| {
        let second = load(&migrate_path, &FORMAT_V3, decode_v3);
        assert!(matches!(second.status, LoadStatus::Current));
        let groups = migrate_groups(trace);
        let diags = migrate_diagnostics(trace);
        assert!(
            groups.is_empty(),
            "second load after migration must not open any group: {groups:#?}"
        );
        assert!(diags.is_empty());
        assert_privacy(trace, root.path(), &home, &[SECRET_V1]);
    });

    // 4. Backup failed (folder at `<file>.v1.bak`): WARN once, no ERROR.
    yard_log_capture::capture_logs(|trace| {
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

        let groups = migrate_groups(trace);
        let diags = migrate_diagnostics(trace);
        assert_eq!(
            groups.iter().filter(|s| s.name == "file-backup").count(),
            1,
            "failed backup write must still run inside `file-backup`: {groups:#?}"
        );
        assert_eq!(
            diag_levels(&diags, log::Level::Warn).len(),
            1,
            "backup failure must log WARN once: {diags:#?}"
        );
        assert!(
            diag_levels(&diags, log::Level::Error).is_empty(),
            "backup failure must not log ERROR: {diags:#?}"
        );
        assert_privacy(trace, root.path(), &home, &[SECRET_BLOCKED]);
    });

    // 5. Newer file: no group, WARN once, no ERROR.
    yard_log_capture::capture_logs(|trace| {
        let newer_path = home.join("newer.json");
        let payload = json!({
            "version": 99,
            "name": SECRET_NEWER
        });
        fs::write(&newer_path, serde_json::to_vec(&payload).unwrap()).unwrap();

        let loaded = load(&newer_path, &FORMAT_V3, decode_v3);
        assert!(matches!(loaded.status, LoadStatus::Newer { found: 99 }));

        let groups = migrate_groups(trace);
        let diags = migrate_diagnostics(trace);
        assert!(
            groups.is_empty(),
            "newer file must not open any group: {groups:#?}"
        );
        assert_eq!(
            diag_levels(&diags, log::Level::Warn).len(),
            1,
            "newer file must log WARN once: {diags:#?}"
        );
        assert!(
            diag_levels(&diags, log::Level::Error).is_empty(),
            "newer file must not log ERROR: {diags:#?}"
        );
        assert_privacy(trace, root.path(), &home, &[SECRET_NEWER]);
    });

    // 6. Corrupt file: no group, WARN once, no ERROR.
    yard_log_capture::capture_logs(|trace| {
        let corrupt_path = home.join("corrupt.json");
        fs::write(&corrupt_path, format!("not json {SECRET_CORRUPT}")).unwrap();

        let loaded = load(&corrupt_path, &FORMAT_V3, decode_v3);
        assert!(matches!(loaded.status, LoadStatus::Corrupt));

        let groups = migrate_groups(trace);
        let diags = migrate_diagnostics(trace);
        assert!(
            groups.is_empty(),
            "corrupt file must not open any group: {groups:#?}"
        );
        assert_eq!(
            diag_levels(&diags, log::Level::Warn).len(),
            1,
            "corrupt file must log WARN once: {diags:#?}"
        );
        assert!(
            diag_levels(&diags, log::Level::Error).is_empty(),
            "corrupt file must not log ERROR: {diags:#?}"
        );
        assert_privacy(trace, root.path(), &home, &[SECRET_CORRUPT]);
    });

    // 7. Unreadable file (folder at path): no group, WARN once, no ERROR.
    yard_log_capture::capture_logs(|trace| {
        let unreadable_path = home.join("unreadable.json");
        fs::create_dir_all(&unreadable_path).unwrap();

        let loaded = load(&unreadable_path, &FORMAT_V3, decode_v3);
        assert!(matches!(loaded.status, LoadStatus::Unreadable));

        let groups = migrate_groups(trace);
        let diags = migrate_diagnostics(trace);
        assert!(
            groups.is_empty(),
            "unreadable file must not open any group: {groups:#?}"
        );
        assert_eq!(
            diag_levels(&diags, log::Level::Warn).len(),
            1,
            "unreadable file must log WARN once: {diags:#?}"
        );
        assert!(
            diag_levels(&diags, log::Level::Error).is_empty(),
            "unreadable file must not log ERROR: {diags:#?}"
        );
        assert_privacy(trace, root.path(), &home, &[]);
    });

    // 8. Failing migration step: `file-migrate` opened, ERROR once inside it,
    //    no `migrated` event, no `file-backup`, no WARN.
    yard_log_capture::capture_logs(|trace| {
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

        let all_groups = trace.groups();
        let groups = migrate_groups(trace);
        let events = migrate_lines(trace);
        let diags = migrate_diagnostics(trace);
        let migrate_spans: Vec<_> = groups.iter().filter(|s| s.name == "file-migrate").collect();
        assert_eq!(
            migrate_spans.len(),
            1,
            "failing migration must run inside `file-migrate`: {groups:#?}"
        );
        assert!(
            groups.iter().all(|s| s.name != "file-backup"),
            "failing migration must not open `file-backup`: {groups:#?}"
        );
        assert!(
            events.iter().all(|e| e.message != "migrated"),
            "failing migration must not log `migrated`: {events:#?}"
        );

        let errors = diag_levels(&diags, log::Level::Error);
        assert_eq!(
            errors.len(),
            1,
            "failing migration step must log ERROR once: {diags:#?}"
        );
        assert!(
            is_under(&all_groups, errors[0].group, migrate_spans[0].id),
            "failing step ERROR must be logged inside `file-migrate`: {errors:#?}"
        );
        assert!(
            diag_levels(&diags, log::Level::Warn).is_empty(),
            "failing migration step must not log WARN: {diags:#?}"
        );
        assert_privacy(trace, root.path(), &home, &[SECRET_FAILING]);
    });

    // 9. Reused existing `.v1.bak`: `file-migrate` opened, no `file-backup`, no WARN/ERROR.
    yard_log_capture::capture_logs(|trace| {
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

        let all_groups = trace.groups();
        let groups = migrate_groups(trace);
        let events = migrate_lines(trace);
        let diags = migrate_diagnostics(trace);
        let migrate_spans: Vec<_> = groups.iter().filter(|s| s.name == "file-migrate").collect();
        assert_eq!(
            migrate_spans.len(),
            1,
            "migration reusing `.v1.bak` must open one `file-migrate` span: {groups:#?}"
        );
        assert!(
            groups.iter().all(|s| s.name != "file-backup"),
            "reusing an existing `.v1.bak` must not open `file-backup`: {groups:#?}"
        );
        assert!(
            events.iter().any(|e| e.level == tracing::Level::DEBUG
                && e.message == "migrated"
                && is_under(&all_groups, e.group, migrate_spans[0].id)),
            "migration reusing `.v1.bak` must still log `migrated`: {events:#?}"
        );
        assert!(
            diag_levels(&diags, log::Level::Warn).is_empty(),
            "migration reusing `.v1.bak` must not log WARN: {diags:#?}"
        );
        assert!(
            diag_levels(&diags, log::Level::Error).is_empty(),
            "migration reusing `.v1.bak` must not log ERROR: {diags:#?}"
        );
        assert_privacy(
            trace,
            root.path(),
            &home,
            &[SECRET_REUSED, SECRET_REUSED_BACKUP],
        );
    });

    // 10. Steps whose result does not decode: `file-migrate` opened, ERROR once
    //     inside it, no `file-backup`, no `migrated`, no WARN.
    yard_log_capture::capture_logs(|trace| {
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

        let all_groups = trace.groups();
        let groups = migrate_groups(trace);
        let events = migrate_lines(trace);
        let diags = migrate_diagnostics(trace);
        let migrate_spans: Vec<_> = groups.iter().filter(|s| s.name == "file-migrate").collect();
        assert_eq!(
            migrate_spans.len(),
            1,
            "failed decode after steps must run inside `file-migrate`: {groups:#?}"
        );
        let step_applied_count = events
            .iter()
            .filter(|e| {
                e.level == tracing::Level::DEBUG
                    && e.message == "step applied"
                    && is_under(&all_groups, e.group, migrate_spans[0].id)
            })
            .count();
        assert_eq!(
            step_applied_count, 2,
            "all steps must have run before decode failed: {events:#?}"
        );
        assert!(
            groups.iter().all(|s| s.name != "file-backup"),
            "failed decode after steps must not open `file-backup`: {groups:#?}"
        );
        assert!(
            events.iter().all(|e| e.message != "migrated"),
            "failed decode after steps must not log `migrated`: {events:#?}"
        );

        let errors = diag_levels(&diags, log::Level::Error);
        assert_eq!(
            errors.len(),
            1,
            "failed decode after migration steps must log ERROR once: {diags:#?}"
        );
        assert!(
            is_under(&all_groups, errors[0].group, migrate_spans[0].id),
            "failed decode ERROR must be logged inside `file-migrate`: {errors:#?}"
        );
        assert!(
            diag_levels(&diags, log::Level::Warn).is_empty(),
            "failed decode after migration steps must not log WARN: {diags:#?}"
        );
        assert_privacy(trace, root.path(), &home, &[SECRET_DECODE_FAIL]);
    });
}

#[test]
fn migration_keeps_file_write_groups_nested_and_ordered() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join(HOME_SENTINEL);
    fs::create_dir_all(&home).unwrap();

    // 1. Fresh migration: backup `file-write` nested inside `file-backup`,
    //    followed by final replacement `file-write` nested inside `file-migrate`.
    yard_log_capture::capture_logs(|trace| {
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

        let all_groups = trace.groups();
        let migrate_spans: Vec<_> = all_groups
            .iter()
            .filter(|s| s.name == "file-migrate")
            .collect();
        assert_eq!(
            migrate_spans.len(),
            1,
            "expected one `file-migrate` span: {all_groups:#?}"
        );
        let migrate_span = migrate_spans[0];

        let backup_spans: Vec<_> = all_groups
            .iter()
            .filter(|s| s.name == "file-backup")
            .collect();
        assert_eq!(
            backup_spans.len(),
            1,
            "expected one `file-backup` span: {all_groups:#?}"
        );
        let backup_span = backup_spans[0];
        assert_eq!(
            backup_span.parent,
            Some(migrate_span.id),
            "`file-backup` must be nested inside `file-migrate`: {backup_span:#?}"
        );

        let file_writes: Vec<_> = all_groups
            .iter()
            .filter(|s| s.name == "file-write")
            .collect();
        assert_eq!(
            file_writes.len(),
            2,
            "migration must keep both `yard_paths::write_atomic` `file-write` groups (backup then final replacement): {all_groups:#?}"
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
        assert!(
            backup_write.entered,
            "backup `file-write` must be entered inside `file-backup`: {backup_write:#?}"
        );
        assert_eq!(
            backup_write.parent,
            Some(backup_span.id),
            "backup `file-write` must be nested inside `file-backup` (within `file-migrate`): {backup_write:#?}"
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
        assert!(
            final_write.entered,
            "final replacement `file-write` must be entered inside `file-migrate`: {final_write:#?}"
        );
        assert_eq!(
            final_write.parent,
            Some(migrate_span.id),
            "final replacement `file-write` must be nested directly inside `file-migrate` (after `file-backup` exits): {final_write:#?}"
        );
        let expected_target_str = write_order_path.display().to_string();
        assert_eq!(
            final_write.fields.get("path").map(String::as_str),
            Some(expected_target_str.as_str()),
            "final replacement `file-write` must record the target path: {final_write:#?}"
        );
        assert_privacy(trace, root.path(), &home, &[SECRET_FILE_WRITE]);
    });

    // 2. Reused existing `.v1.bak`: no `file-backup`, only the final replacement `file-write`
    //    nested directly inside `file-migrate`.
    yard_log_capture::capture_logs(|trace| {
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

        let all_groups = trace.groups();
        let migrate_spans: Vec<_> = all_groups
            .iter()
            .filter(|s| s.name == "file-migrate")
            .collect();
        assert_eq!(migrate_spans.len(), 1);
        let migrate_span = migrate_spans[0];
        assert!(
            all_groups.iter().all(|s| s.name != "file-backup"),
            "reused backup must not open `file-backup`: {all_groups:#?}"
        );

        let file_writes: Vec<_> = all_groups
            .iter()
            .filter(|s| s.name == "file-write")
            .collect();
        assert_eq!(
            file_writes.len(),
            1,
            "reused backup must emit only the final replacement `file-write`: {all_groups:#?}"
        );
        let final_write = file_writes[0];
        assert_eq!(final_write.parent, Some(migrate_span.id));
        let expected_reuse_str = reuse_path.display().to_string();
        assert_eq!(
            final_write.fields.get("path").map(String::as_str),
            Some(expected_reuse_str.as_str()),
            "final replacement `file-write` must record the target path: {final_write:#?}"
        );
        assert_privacy(trace, root.path(), &home, &[SECRET_REUSED_FILE_WRITE]);
    });
}
