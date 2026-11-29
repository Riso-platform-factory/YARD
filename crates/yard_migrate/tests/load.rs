#![cfg(feature = "dev")]
//! Acceptance tests for `yard_migrate::load`: every `LoadStatus`, `writable`,
//! backups, corrupt files, failure recovery, and on-disk invariants.

use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    sync::{Mutex, MutexGuard},
};
use yard_migrate::{Format, LoadStatus, Loaded, MigrationStep, load};

/// Serializes tests in this binary because the Unix final-replacement failure test
/// installs a scoped `tracing` subscriber to lock the directory after `file-backup`.
static TEST_LOCK: Mutex<()> = Mutex::new(());

fn test_lock() -> MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

const V1_BYTES: &[u8] = include_bytes!("fixtures/v1.json");
const V2_BYTES: &[u8] = include_bytes!("fixtures/v2.json");
const V3_BYTES: &[u8] = include_bytes!("fixtures/v3.json");

#[derive(Debug, PartialEq, Eq)]
struct SampleV3 {
    name: String,
    items: Vec<(String, bool)>,
    pinned: bool,
}

fn expected_v3() -> SampleV3 {
    SampleV3 {
        name: "Workspace Alpha".to_owned(),
        items: vec![("inbox".to_owned(), true), ("notes".to_owned(), true)],
        pinned: false,
    }
}

fn step_1_to_2(value: &mut Value) -> Result<(), String> {
    let map = value
        .as_object_mut()
        .ok_or_else(|| "expected JSON object".to_owned())?;
    let title = map
        .remove("title")
        .ok_or_else(|| "missing title in v1".to_owned())?;
    map.insert("name".to_owned(), title);
    map.insert("pinned".to_owned(), json!(false));
    Ok(())
}

fn step_2_to_3(value: &mut Value) -> Result<(), String> {
    let map = value
        .as_object_mut()
        .ok_or_else(|| "expected JSON object".to_owned())?;
    let raw_items = map
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing items array in v2".to_owned())?;
    let mut upgraded_items = Vec::with_capacity(raw_items.len());
    for entry in raw_items {
        let id = entry
            .as_str()
            .ok_or_else(|| "expected string item in v2".to_owned())?;
        upgraded_items.push(json!({ "id": id, "open": true }));
    }
    let pinned = map
        .remove("pinned")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| "missing pinned bool in v2".to_owned())?;
    map.insert("items".to_owned(), Value::Array(upgraded_items));
    map.insert("flags".to_owned(), json!({ "pinned": pinned }));
    Ok(())
}

fn step_2_fails_after_step_1(value: &mut Value) -> Result<(), String> {
    assert!(
        value.get("name").is_some(),
        "step 1 should have run before step 2 failed"
    );
    Err("simulated step 2 failure".to_owned())
}

const STEPS_V3: &[MigrationStep] = &[step_1_to_2, step_2_to_3];
const STEPS_FAILING_HALFWAY: &[MigrationStep] = &[step_1_to_2, step_2_fails_after_step_1];

const FORMAT_V1: Format = Format {
    name: "sample",
    current: 1,
    steps: &[],
};

const FORMAT_V3: Format = Format {
    name: "sample",
    current: 3,
    steps: STEPS_V3,
};

const FORMAT_FAILING_HALFWAY: Format = Format {
    name: "sample",
    current: 3,
    steps: STEPS_FAILING_HALFWAY,
};

fn decode_v1_title(value: Value) -> Result<String, String> {
    if value.get("version").and_then(Value::as_u64) != Some(1) {
        return Err("expected version 1".to_owned());
    }
    value
        .get("title")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "missing title".to_owned())
}

fn decode_v3(value: Value) -> Result<SampleV3, String> {
    if value.get("version").and_then(Value::as_u64) != Some(3) {
        return Err("expected version 3 after migration".to_owned());
    }
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing name".to_owned())?
        .to_owned();
    let raw_items = value
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing items".to_owned())?;
    let mut items = Vec::with_capacity(raw_items.len());
    for entry in raw_items {
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing item id".to_owned())?
            .to_owned();
        let open = entry
            .get("open")
            .and_then(Value::as_bool)
            .ok_or_else(|| "missing item open".to_owned())?;
        items.push((id, open));
    }
    let pinned = value
        .get("flags")
        .and_then(|flags| flags.get("pinned"))
        .and_then(Value::as_bool)
        .ok_or_else(|| "missing flags.pinned".to_owned())?;
    Ok(SampleV3 {
        name,
        items,
        pinned,
    })
}

fn dir_entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn describe_status(status: &LoadStatus) -> String {
    match status {
        LoadStatus::Missing => "Missing".to_owned(),
        LoadStatus::Current => "Current".to_owned(),
        LoadStatus::Migrated { from, to } => format!("Migrated {{ from: {from}, to: {to} }}"),
        LoadStatus::Newer { found } => format!("Newer {{ found: {found} }}"),
        LoadStatus::MigrationFailed { from } => format!("MigrationFailed {{ from: {from} }}"),
        LoadStatus::Corrupt => "Corrupt".to_owned(),
        LoadStatus::Unreadable => "Unreadable".to_owned(),
    }
}

fn expected_v3_json() -> Value {
    serde_json::from_slice(V3_BYTES).unwrap()
}

#[test]
fn missing_file_is_missing_and_writable_and_leaves_folder_empty() {
    let _lock = test_lock();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.json");

    let loaded: Loaded<SampleV3> = load(&path, &FORMAT_V3, |_| {
        panic!("decode must not be called for a missing file");
    });

    assert!(
        matches!(loaded.status, LoadStatus::Missing),
        "expected Missing, got {}",
        describe_status(&loaded.status)
    );
    assert!(loaded.value.is_none());
    assert!(loaded.writable);
    assert!(!path.exists());
    assert!(dir_entries(dir.path()).is_empty());
}

#[test]
fn current_file_loads_untouched_without_backup() {
    let _lock = test_lock();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.json");
    fs::write(&path, V3_BYTES).unwrap();

    let loaded = load(&path, &FORMAT_V3, decode_v3);

    assert!(
        matches!(loaded.status, LoadStatus::Current),
        "expected Current, got {}",
        describe_status(&loaded.status)
    );
    assert_eq!(loaded.value, Some(expected_v3()));
    assert!(loaded.writable);
    assert_eq!(fs::read(&path).unwrap(), V3_BYTES);
    assert_eq!(dir_entries(dir.path()), ["sample.json"]);
}

#[test]
fn v1_format_with_no_steps_handles_missing_current_and_newer() {
    let _lock = test_lock();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.json");

    let missing = load(&path, &FORMAT_V1, decode_v1_title);
    assert!(
        matches!(missing.status, LoadStatus::Missing),
        "expected Missing, got {}",
        describe_status(&missing.status)
    );
    assert!(missing.writable);
    assert!(missing.value.is_none());

    fs::write(&path, V1_BYTES).unwrap();
    let current = load(&path, &FORMAT_V1, decode_v1_title);
    assert!(
        matches!(current.status, LoadStatus::Current),
        "expected Current, got {}",
        describe_status(&current.status)
    );
    assert!(current.writable);
    assert_eq!(current.value.as_deref(), Some("Workspace Alpha"));
    assert_eq!(fs::read(&path).unwrap(), V1_BYTES);
    assert_eq!(dir_entries(dir.path()), ["sample.json"]);

    fs::write(&path, V2_BYTES).unwrap();
    let newer = load(&path, &FORMAT_V1, decode_v1_title);
    assert!(
        matches!(newer.status, LoadStatus::Newer { found: 2 }),
        "expected Newer {{ found: 2 }}, got {}",
        describe_status(&newer.status)
    );
    assert!(!newer.writable);
    assert!(newer.value.is_none());
    assert_eq!(fs::read(&path).unwrap(), V2_BYTES);
    assert_eq!(dir_entries(dir.path()), ["sample.json"]);
}

#[test]
fn three_version_chain_migrates_v1_to_v3_with_exact_backup_and_second_load_is_current() {
    let _lock = test_lock();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.json");
    let backup = dir.path().join("sample.json.v1.bak");
    fs::write(&path, V1_BYTES).unwrap();

    let first = load(&path, &FORMAT_V3, decode_v3);

    assert!(
        matches!(first.status, LoadStatus::Migrated { from: 1, to: 3 }),
        "expected Migrated {{ from: 1, to: 3 }}, got {}",
        describe_status(&first.status)
    );
    assert_eq!(first.value, Some(expected_v3()));
    assert!(first.writable);
    assert_eq!(
        fs::read(&backup).unwrap(),
        V1_BYTES,
        "backup must be byte-for-byte equal to the original v1 file"
    );

    let on_disk_after_first = fs::read(&path).unwrap();
    let parsed_on_disk: Value = serde_json::from_slice(&on_disk_after_first).unwrap();
    assert_eq!(parsed_on_disk, expected_v3_json());
    assert_eq!(
        dir_entries(dir.path()),
        ["sample.json", "sample.json.v1.bak"]
    );

    let second = load(&path, &FORMAT_V3, decode_v3);

    assert!(
        matches!(second.status, LoadStatus::Current),
        "expected Current on second load, got {}",
        describe_status(&second.status)
    );
    assert_eq!(second.value, Some(expected_v3()));
    assert!(second.writable);
    assert_eq!(
        fs::read(&path).unwrap(),
        on_disk_after_first,
        "second load must leave the migrated file unchanged"
    );
    assert_eq!(fs::read(&backup).unwrap(), V1_BYTES);
    assert_eq!(
        dir_entries(dir.path()),
        ["sample.json", "sample.json.v1.bak"]
    );
}

#[test]
fn three_version_chain_migrates_v2_to_v3_with_exact_backup_and_second_load_is_current() {
    let _lock = test_lock();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.json");
    let backup = dir.path().join("sample.json.v2.bak");
    fs::write(&path, V2_BYTES).unwrap();

    let first = load(&path, &FORMAT_V3, decode_v3);

    assert!(
        matches!(first.status, LoadStatus::Migrated { from: 2, to: 3 }),
        "expected Migrated {{ from: 2, to: 3 }}, got {}",
        describe_status(&first.status)
    );
    assert_eq!(first.value, Some(expected_v3()));
    assert!(first.writable);
    assert_eq!(
        fs::read(&backup).unwrap(),
        V2_BYTES,
        "backup must be byte-for-byte equal to the original v2 file"
    );

    let on_disk_after_first = fs::read(&path).unwrap();
    let parsed_on_disk: Value = serde_json::from_slice(&on_disk_after_first).unwrap();
    assert_eq!(parsed_on_disk, expected_v3_json());
    assert_eq!(
        dir_entries(dir.path()),
        ["sample.json", "sample.json.v2.bak"]
    );

    let second = load(&path, &FORMAT_V3, decode_v3);

    assert!(
        matches!(second.status, LoadStatus::Current),
        "expected Current on second load, got {}",
        describe_status(&second.status)
    );
    assert_eq!(second.value, Some(expected_v3()));
    assert!(second.writable);
    assert_eq!(fs::read(&path).unwrap(), on_disk_after_first);
    assert_eq!(fs::read(&backup).unwrap(), V2_BYTES);
    assert_eq!(
        dir_entries(dir.path()),
        ["sample.json", "sample.json.v2.bak"]
    );
}

#[test]
fn newer_version_is_left_untouched_and_not_writable() {
    let _lock = test_lock();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.json");
    let newer_bytes = br#"{"version": 99, "name": "future", "items": [], "flags": {"pinned": true}}
"#;
    fs::write(&path, newer_bytes).unwrap();

    let loaded: Loaded<SampleV3> = load(&path, &FORMAT_V3, |_| {
        panic!("decode must not be called for a newer version");
    });

    assert!(
        matches!(loaded.status, LoadStatus::Newer { found: 99 }),
        "expected Newer {{ found: 99 }}, got {}",
        describe_status(&loaded.status)
    );
    assert!(loaded.value.is_none());
    assert!(!loaded.writable);
    assert_eq!(fs::read(&path).unwrap(), newer_bytes);
    assert_eq!(dir_entries(dir.path()), ["sample.json"]);
}

#[test]
fn u64_max_version_is_newer_and_untouched() {
    let _lock = test_lock();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.json");
    let max_bytes = format!(r#"{{"version": {}, "name": "max"}}"#, u64::MAX);
    fs::write(&path, max_bytes.as_bytes()).unwrap();

    let loaded: Loaded<SampleV3> = load(&path, &FORMAT_V3, |_| {
        panic!("decode must not be called for a newer version");
    });

    assert!(
        matches!(loaded.status, LoadStatus::Newer { found } if found == u64::MAX),
        "expected Newer {{ found: {} }}, got {}",
        u64::MAX,
        describe_status(&loaded.status)
    );
    assert!(loaded.value.is_none());
    assert!(!loaded.writable);
    assert_eq!(fs::read(&path).unwrap(), max_bytes.as_bytes());
    assert_eq!(dir_entries(dir.path()), ["sample.json"]);
}

#[test]
fn corrupt_files_are_renamed_to_corrupt_bak_and_writable() {
    let _lock = test_lock();
    let cases: &[(&str, &[u8])] = &[
        ("not json", b"{not valid json at all"),
        ("no version field", br#"{"name": "no version"}"#),
        ("version only nested", br#"{"data": {"version": 1}}"#),
        ("non-object json", b"[1, 2, 3]"),
        ("version zero", br#"{"version": 0, "name": "zero"}"#),
        ("negative version", br#"{"version": -1, "name": "neg"}"#),
        ("fractional version", br#"{"version": 1.5, "name": "frac"}"#),
        ("float 1.0 version", br#"{"version": 1.0, "name": "float"}"#),
        (
            "exponent 1e0 version",
            br#"{"version": 1e0, "name": "exponent"}"#,
        ),
        (
            "version above u64::MAX",
            br#"{"version": 18446744073709551616, "name": "overflow"}"#,
        ),
        ("string version", br#"{"version": "1", "name": "str"}"#),
        (
            "decode failure at current version",
            br#"{"version": 3, "name": 42, "items": [], "flags": {"pinned": false}}"#,
        ),
    ];

    for &(label, raw) in cases {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.json");
        let corrupt_bak = dir.path().join("sample.json.corrupt.bak");
        fs::write(&path, raw).unwrap();

        let loaded = load(&path, &FORMAT_V3, decode_v3);

        assert!(
            matches!(loaded.status, LoadStatus::Corrupt),
            "case `{label}`: expected Corrupt, got {}",
            describe_status(&loaded.status)
        );
        assert!(loaded.value.is_none(), "case `{label}`: expected None");
        assert!(
            loaded.writable,
            "case `{label}`: corrupt file moved aside must be writable"
        );
        assert!(
            !path.exists(),
            "case `{label}`: original path must be renamed away"
        );
        assert_eq!(
            fs::read(&corrupt_bak).unwrap(),
            raw,
            "case `{label}`: .corrupt.bak must hold exact original bytes"
        );
        assert_eq!(
            dir_entries(dir.path()),
            ["sample.json.corrupt.bak"],
            "case `{label}`: unexpected extra or temporary files"
        );
    }
}

#[test]
fn earlier_corrupt_backup_is_replaced() {
    let _lock = test_lock();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.json");
    let corrupt_bak = dir.path().join("sample.json.corrupt.bak");
    fs::write(&corrupt_bak, b"older corrupt contents").unwrap();
    let new_corrupt = b"brand new broken bytes";
    fs::write(&path, new_corrupt).unwrap();

    let loaded = load(&path, &FORMAT_V3, decode_v3);

    assert!(
        matches!(loaded.status, LoadStatus::Corrupt),
        "expected Corrupt, got {}",
        describe_status(&loaded.status)
    );
    assert!(loaded.value.is_none());
    assert!(loaded.writable);
    assert!(!path.exists());
    assert_eq!(fs::read(&corrupt_bak).unwrap(), new_corrupt);
    assert_eq!(dir_entries(dir.path()), ["sample.json.corrupt.bak"]);
}

#[test]
fn corrupt_rename_failure_leaves_file_untouched_and_not_writable() {
    let _lock = test_lock();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.json");
    let corrupt_bak_dir = dir.path().join("sample.json.corrupt.bak");
    fs::create_dir_all(&corrupt_bak_dir).unwrap();
    fs::write(corrupt_bak_dir.join("blocker"), b"keep").unwrap();
    let broken = b"{not json";
    fs::write(&path, broken).unwrap();

    let loaded = load(&path, &FORMAT_V3, decode_v3);

    assert!(
        matches!(loaded.status, LoadStatus::Corrupt),
        "expected Corrupt, got {}",
        describe_status(&loaded.status)
    );
    assert!(loaded.value.is_none());
    assert!(
        !loaded.writable,
        "failed rename of corrupt file must not be writable"
    );
    assert_eq!(fs::read(&path).unwrap(), broken);
    assert!(corrupt_bak_dir.is_dir());
    assert_eq!(fs::read(corrupt_bak_dir.join("blocker")).unwrap(), b"keep");
    assert_eq!(
        dir_entries(dir.path()),
        ["sample.json", "sample.json.corrupt.bak"]
    );
}

#[test]
fn step_failing_halfway_returns_migration_failed_and_leaves_folder_unchanged() {
    let _lock = test_lock();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.json");
    fs::write(&path, V1_BYTES).unwrap();

    let loaded: Loaded<SampleV3> = load(&path, &FORMAT_FAILING_HALFWAY, |_| {
        panic!("decode must not be called when a migration step fails");
    });

    assert!(
        matches!(loaded.status, LoadStatus::MigrationFailed { from: 1 }),
        "expected MigrationFailed {{ from: 1 }}, got {}",
        describe_status(&loaded.status)
    );
    assert!(loaded.value.is_none());
    assert!(!loaded.writable);
    assert_eq!(fs::read(&path).unwrap(), V1_BYTES);
    assert_eq!(dir_entries(dir.path()), ["sample.json"]);
}

#[test]
fn decode_failing_after_steps_returns_migration_failed_and_leaves_folder_unchanged() {
    let _lock = test_lock();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.json");
    fs::write(&path, V1_BYTES).unwrap();

    let loaded: Loaded<SampleV3> = load(&path, &FORMAT_V3, |value| {
        assert_eq!(
            value.get("version").and_then(Value::as_u64),
            Some(3),
            "version must be updated to current before decode"
        );
        Err("decode rejected migrated payload".to_owned())
    });

    assert!(
        matches!(loaded.status, LoadStatus::MigrationFailed { from: 1 }),
        "expected MigrationFailed {{ from: 1 }}, got {}",
        describe_status(&loaded.status)
    );
    assert!(loaded.value.is_none());
    assert!(!loaded.writable);
    assert_eq!(fs::read(&path).unwrap(), V1_BYTES);
    assert_eq!(dir_entries(dir.path()), ["sample.json"]);
}

#[test]
fn blocked_backup_path_uses_value_marks_unwritable_keeps_original_and_retries_next_load() {
    let _lock = test_lock();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.json");
    let backup_blocker = dir.path().join("sample.json.v1.bak");
    fs::write(&path, V1_BYTES).unwrap();
    fs::create_dir_all(&backup_blocker).unwrap();
    fs::write(backup_blocker.join("blocker"), b"keep").unwrap();

    let blocked = load(&path, &FORMAT_V3, decode_v3);

    assert!(
        matches!(blocked.status, LoadStatus::Migrated { from: 1, to: 3 }),
        "expected Migrated {{ from: 1, to: 3 }}, got {}",
        describe_status(&blocked.status)
    );
    assert_eq!(
        blocked.value,
        Some(expected_v3()),
        "migrated value must still be used when backup write fails"
    );
    assert!(
        !blocked.writable,
        "result must not be writable when backup cannot be written"
    );
    assert_eq!(
        fs::read(&path).unwrap(),
        V1_BYTES,
        "original file must stay untouched when backup write fails"
    );
    assert!(backup_blocker.is_dir());
    assert_eq!(
        dir_entries(dir.path()),
        ["sample.json", "sample.json.v1.bak"],
        "no temporary file may remain after a failed backup"
    );

    // Clearing the blocker lets the next start migrate and write the backup cleanly.
    fs::remove_dir_all(&backup_blocker).unwrap();
    let retried = load(&path, &FORMAT_V3, decode_v3);
    assert!(
        matches!(retried.status, LoadStatus::Migrated { from: 1, to: 3 }),
        "expected Migrated {{ from: 1, to: 3 }} on retry, got {}",
        describe_status(&retried.status)
    );
    assert_eq!(retried.value, Some(expected_v3()));
    assert!(retried.writable);
    assert_eq!(fs::read(&backup_blocker).unwrap(), V1_BYTES);
    let parsed_on_disk: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(parsed_on_disk, expected_v3_json());
    assert_eq!(
        dir_entries(dir.path()),
        ["sample.json", "sample.json.v1.bak"]
    );
}

#[test]
fn existing_version_backup_is_kept_as_it_is() {
    let _lock = test_lock();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.json");
    let backup = dir.path().join("sample.json.v1.bak");
    let earlier_backup = b"earlier preserved v1 backup bytes";
    fs::write(&path, V1_BYTES).unwrap();
    fs::write(&backup, earlier_backup).unwrap();

    let loaded = load(&path, &FORMAT_V3, decode_v3);

    assert!(
        matches!(loaded.status, LoadStatus::Migrated { from: 1, to: 3 }),
        "expected Migrated {{ from: 1, to: 3 }}, got {}",
        describe_status(&loaded.status)
    );
    assert_eq!(loaded.value, Some(expected_v3()));
    assert!(loaded.writable);
    assert_eq!(
        fs::read(&backup).unwrap(),
        earlier_backup,
        "an existing .v1.bak must not be overwritten"
    );
    let parsed_on_disk: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(parsed_on_disk, expected_v3_json());
    assert_eq!(
        dir_entries(dir.path()),
        ["sample.json", "sample.json.v1.bak"]
    );
}

#[test]
fn unreadable_folder_at_file_path_is_untouched_and_not_writable() {
    let _lock = test_lock();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.json");
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("inside.txt"), b"keep").unwrap();

    let loaded: Loaded<SampleV3> = load(&path, &FORMAT_V3, |_| {
        panic!("decode must not be called for an unreadable path");
    });

    assert!(
        matches!(loaded.status, LoadStatus::Unreadable),
        "expected Unreadable, got {}",
        describe_status(&loaded.status)
    );
    assert!(loaded.value.is_none());
    assert!(!loaded.writable);
    assert!(path.is_dir());
    assert_eq!(fs::read(path.join("inside.txt")).unwrap(), b"keep");
    assert_eq!(dir_entries(dir.path()), ["sample.json"]);
}

#[cfg(unix)]
#[test]
fn unreadable_file_without_read_permission_is_untouched_and_not_writable() {
    use std::os::unix::fs::PermissionsExt;

    let _lock = test_lock();

    struct RestorePermissions<'a>(&'a Path);
    impl Drop for RestorePermissions<'_> {
        fn drop(&mut self) {
            let _ = fs::set_permissions(self.0, fs::Permissions::from_mode(0o644));
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.json");
    fs::write(&path, V3_BYTES).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let restore = RestorePermissions(&path);

    // Root ignores mode 0o000; skip the permission-based check if the OS still allows reading.
    if fs::read(&path).is_ok() {
        return;
    }

    let loaded: Loaded<SampleV3> = load(&path, &FORMAT_V3, |_| {
        panic!("decode must not be called for an unreadable file");
    });

    assert!(
        matches!(loaded.status, LoadStatus::Unreadable),
        "expected Unreadable, got {}",
        describe_status(&loaded.status)
    );
    assert!(loaded.value.is_none());
    assert!(!loaded.writable);
    assert_eq!(dir_entries(dir.path()), ["sample.json"]);

    drop(restore);
    assert_eq!(fs::read(&path).unwrap(), V3_BYTES);
}

#[cfg(unix)]
#[test]
fn failed_final_replacement_after_backup_keeps_original_and_backup_and_is_not_writable() {
    use std::{
        os::unix::fs::PermissionsExt,
        path::PathBuf,
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicU64, Ordering},
        },
    };

    let _lock = test_lock();

    struct RestoreDirPermissions<'a>(&'a Path);
    impl Drop for RestoreDirPermissions<'_> {
        fn drop(&mut self) {
            let _ = fs::set_permissions(self.0, fs::Permissions::from_mode(0o755));
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let _restore_dir = RestoreDirPermissions(dir.path());

    // Root ignores mode 0o555; skip the permission-based check if the OS still allows writing.
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
    let probe = dir.path().join("write-probe.tmp");
    let write_blocked = fs::write(&probe, b"probe").is_err();
    let _ = fs::remove_file(&probe);
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    if !write_blocked {
        return;
    }

    let path = dir.path().join("sample.json");
    let backup = dir.path().join("sample.json.v1.bak");
    fs::write(&path, V1_BYTES).unwrap();

    struct LockDirState {
        dir: PathBuf,
        backup: PathBuf,
        next_id: AtomicU64,
        backup_span_id: AtomicU64,
        locked: AtomicBool,
    }

    #[derive(Clone)]
    struct LockDirAfterBackup(Arc<LockDirState>);

    impl tracing::Subscriber for LockDirAfterBackup {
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
            let id = self.0.next_id.fetch_add(1, Ordering::SeqCst) + 1;
            if attributes.metadata().name() == "file-backup" {
                self.0.backup_span_id.store(id, Ordering::SeqCst);
            }
            tracing::span::Id::from_u64(id)
        }

        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, _: &tracing::Event<'_>) {}
        fn enter(&self, _: &tracing::span::Id) {}

        fn exit(&self, span: &tracing::span::Id) {
            let id = span.into_u64();
            if self
                .0
                .backup_span_id
                .compare_exchange(id, 0, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                assert!(
                    self.0.backup.is_file(),
                    "backup file must already exist when `file-backup` exits"
                );
                fs::set_permissions(&self.0.dir, fs::Permissions::from_mode(0o555)).unwrap();
                self.0.locked.store(true, Ordering::SeqCst);
            }
        }
    }

    let hook = LockDirAfterBackup(Arc::new(LockDirState {
        dir: dir.path().to_path_buf(),
        backup: backup.clone(),
        next_id: AtomicU64::new(0),
        backup_span_id: AtomicU64::new(0),
        locked: AtomicBool::new(false),
    }));

    let loaded =
        tracing::subscriber::with_default(hook.clone(), || load(&path, &FORMAT_V3, decode_v3));

    assert!(
        hook.0.locked.load(Ordering::SeqCst),
        "folder must have been made read-only right after `file-backup` finished"
    );
    assert!(
        matches!(loaded.status, LoadStatus::Migrated { from: 1, to: 3 }),
        "expected Migrated {{ from: 1, to: 3 }}, got {}",
        describe_status(&loaded.status)
    );
    assert_eq!(
        loaded.value,
        Some(expected_v3()),
        "migrated value must still be returned when final replacement fails"
    );
    assert!(
        !loaded.writable,
        "result must not be writable when final replacement fails"
    );
    assert_eq!(
        fs::read(&path).unwrap(),
        V1_BYTES,
        "original file must stay byte-for-byte intact when final replacement fails"
    );
    assert_eq!(
        fs::read(&backup).unwrap(),
        V1_BYTES,
        "backup must hold the exact original bytes"
    );
    assert_eq!(
        dir_entries(dir.path()),
        ["sample.json", "sample.json.v1.bak"],
        "no temporary file may remain after a failed final replacement"
    );
}
