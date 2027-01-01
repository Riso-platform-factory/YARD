use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_settings::{
    Settings, WriteOutcome, describe, described_sections, get, init, json_schema, load, register,
    reset, reset_value, write, write_value,
};

yard_log_capture::install_before_main!();

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn test_lock() -> MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

struct CapturedLogs {
    diagnostics: Vec<(log::Level, String)>,
    traces: Vec<(tracing::Level, String)>,
}

fn capture_logs<R>(f: impl FnOnce() -> R) -> (R, CapturedLogs) {
    yard_log_capture::capture_logs(|trace| {
        let out = f();
        let diagnostics = trace
            .records()
            .into_iter()
            .filter(|r| r.target.starts_with("yard_settings"))
            .map(|r| (r.level, r.message))
            .collect();
        let traces = trace
            .lines()
            .into_iter()
            .filter(|l| l.target.starts_with("yard_settings"))
            .map(|l| (l.level, l.message))
            .collect();
        (
            out,
            CapturedLogs {
                diagnostics,
                traces,
            },
        )
    })
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-reset-{}-{}-{nanos:x}",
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Order {
    #[default]
    Name,
    Date,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Advanced {
    flag: bool,
}

/// Test section
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Sample {
    /// Show the preview.
    preview: bool,
    /// Sort order.
    sort: Order,
    /// Items per page.
    #[schemars(range(min = 1, max = 100))]
    page_size: u32,
    /// Greeting.
    greeting: String,
    /// Nested.
    advanced: Advanced,
}

impl Default for Sample {
    fn default() -> Self {
        Self {
            preview: false,
            sort: Order::Name,
            page_size: 10,
            greeting: "hi".into(),
            advanced: Advanced::default(),
        }
    }
}

impl Settings for Sample {
    const KEY: &'static str = "sample";
}

fn read_object(path: &Path) -> Map<String, Value> {
    let text = fs::read_to_string(path).unwrap();
    serde_json::from_str(&text).unwrap()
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

#[gpui::test]
fn reset_removes_field_preserves_key_order_removes_empty_section_and_updates_store(
    cx: &mut TestAppContext,
) {
    let _guard = test_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(
        &path,
        r#"{"other": {"x": 1}, "sample": {"preview": true, "page_size": 20}}"#,
    )
    .unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
    });
    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                preview: true,
                page_size: 20,
                ..Sample::default()
            }
        );
    });

    let task = cx.update(|cx| reset::<Sample>(cx, "preview"));
    let _ = settle(cx, task);

    let after_first = read_object(&path);
    assert_eq!(
        after_first.keys().map(String::as_str).collect::<Vec<_>>(),
        vec!["other", "sample"]
    );
    assert_eq!(
        Value::Object(after_first),
        json!({"other": {"x": 1}, "sample": {"page_size": 20}})
    );
    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                preview: false,
                page_size: 20,
                ..Sample::default()
            }
        );
    });

    let task = cx.update(|cx| reset::<Sample>(cx, "page_size"));
    let _ = settle(cx, task);

    let after_second = read_object(&path);
    assert_eq!(
        after_second.keys().map(String::as_str).collect::<Vec<_>>(),
        vec!["other"]
    );
    assert_eq!(Value::Object(after_second), json!({"other": {"x": 1}}));
    cx.read(|cx| assert_eq!(get::<Sample>(cx), &Sample::default()));
}

#[gpui::test]
fn unknown_field_is_refused_and_missing_field_does_not_write(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"sample": {"preview": true}}"#).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000))
        .unwrap();
    let before_bytes = fs::read(&path).unwrap();
    let before_mtime = fs::metadata(&path).unwrap().modified().unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
    });

    // A field the section does not have is refused and leaves the file untouched.
    let task = cx.update(|cx| reset::<Sample>(cx, "unknown_field"));
    let _ = settle(cx, task);
    assert_eq!(fs::read(&path).unwrap(), before_bytes);
    assert_eq!(
        fs::metadata(&path).unwrap().modified().unwrap(),
        before_mtime
    );
    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                preview: true,
                ..Sample::default()
            }
        );
    });

    // A valid field missing from the file succeeds without rewriting the file.
    let task = cx.update(|cx| reset::<Sample>(cx, "page_size"));
    let _ = settle(cx, task);
    assert_eq!(fs::read(&path).unwrap(), before_bytes);
    assert_eq!(
        fs::metadata(&path).unwrap().modified().unwrap(),
        before_mtime
    );
    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                preview: true,
                ..Sample::default()
            }
        );
    });
}

#[gpui::test]
fn write_value_and_reset_value_update_the_file_and_published_section(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(
        &path,
        r#"{"other": {"x": 1}, "sample": {"preview": true, "page_size": 20}}"#,
    )
    .unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
        describe::<Sample>(cx);
    });

    let task = cx.update(|cx| reset_value(cx, "sample", "preview"));
    let _ = settle(cx, task);
    let after_reset = read_object(&path);
    assert_eq!(
        after_reset.keys().map(String::as_str).collect::<Vec<_>>(),
        vec!["other", "sample"]
    );
    assert_eq!(
        Value::Object(after_reset),
        json!({"other": {"x": 1}, "sample": {"page_size": 20}})
    );
    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                preview: false,
                page_size: 20,
                ..Sample::default()
            }
        );
    });

    let task = cx.update(|cx| write_value(cx, "sample", "page_size", json!(30)));
    let _ = settle(cx, task);
    let after_write = read_object(&path);
    assert_eq!(
        after_write.keys().map(String::as_str).collect::<Vec<_>>(),
        vec!["other", "sample"]
    );
    assert_eq!(
        Value::Object(after_write),
        json!({"other": {"x": 1}, "sample": {"page_size": 30}})
    );
    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                preview: false,
                page_size: 30,
                ..Sample::default()
            }
        );
    });

    let task = cx.update(|cx| reset_value(cx, "sample", "page_size"));
    let _ = settle(cx, task);
    let after_clear = read_object(&path);
    assert_eq!(
        after_clear.keys().map(String::as_str).collect::<Vec<_>>(),
        vec!["other"]
    );
    assert_eq!(Value::Object(after_clear), json!({"other": {"x": 1}}));
    cx.read(|cx| assert_eq!(get::<Sample>(cx), &Sample::default()));
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Impostor {
    preview: bool,
    extra: u32,
}

impl Settings for Impostor {
    const KEY: &'static str = "sample";
}

#[gpui::test]
fn malformed_settings_json_stays_byte_for_byte_after_write_reset_write_value_and_reset_value(
    cx: &mut TestAppContext,
) {
    let _guard = test_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"sample": {"preview": true, "page_size": 20}}"#).unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
        describe::<Sample>(cx);
    });

    let broken = b"{ not json";
    fs::write(&path, broken).unwrap();

    let task = cx.update(|cx| write::<Sample>(cx, "page_size", json!(30)));
    let _ = settle(cx, task);
    assert_eq!(fs::read(&path).unwrap(), broken);

    let task = cx.update(|cx| reset::<Sample>(cx, "preview"));
    let _ = settle(cx, task);
    assert_eq!(fs::read(&path).unwrap(), broken);

    let task = cx.update(|cx| write_value(cx, "sample", "page_size", json!(30)));
    let _ = settle(cx, task);
    assert_eq!(fs::read(&path).unwrap(), broken);

    let task = cx.update(|cx| reset_value(cx, "sample", "preview"));
    let _ = settle(cx, task);
    assert_eq!(fs::read(&path).unwrap(), broken);

    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                preview: true,
                page_size: 20,
                ..Sample::default()
            }
        );
    });

    // Also when the file was already malformed when `load` ran.
    let fresh_path = temp.path().join("broken-at-load.json");
    fs::write(&fresh_path, broken).unwrap();
    let app = cx.new_app();
    let task = app.update(|cx| {
        init(cx);
        load(cx, fresh_path.clone());
        register::<Sample>(cx);
        describe::<Sample>(cx);
        write::<Sample>(cx, "page_size", json!(30))
    });
    let _ = settle(&app, task);
    assert_eq!(fs::read(&fresh_path).unwrap(), broken);
    let task = app.update(|cx| reset::<Sample>(cx, "preview"));
    let _ = settle(&app, task);
    assert_eq!(fs::read(&fresh_path).unwrap(), broken);
    let task = app.update(|cx| write_value(cx, "sample", "page_size", json!(30)));
    let _ = settle(&app, task);
    assert_eq!(fs::read(&fresh_path).unwrap(), broken);
    let task = app.update(|cx| reset_value(cx, "sample", "preview"));
    let _ = settle(&app, task);
    assert_eq!(fs::read(&fresh_path).unwrap(), broken);
    app.read(|cx| assert_eq!(get::<Sample>(cx), &Sample::default()));
}

#[gpui::test]
fn dollar_schema_at_top_is_kept_by_write_and_reset(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(
        &path,
        r#"{"$schema": "./settings.schema.json", "sample": {"preview": true}}"#,
    )
    .unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
        describe::<Sample>(cx);
    });
    cx.read(|cx| assert!(get::<Sample>(cx).preview));

    let task = cx.update(|cx| write::<Sample>(cx, "page_size", json!(25)));
    let _ = settle(cx, task);
    let after_write = read_object(&path);
    assert_eq!(
        after_write.keys().map(String::as_str).collect::<Vec<_>>(),
        vec!["$schema", "sample"]
    );
    assert_eq!(
        Value::Object(after_write),
        json!({
            "$schema": "./settings.schema.json",
            "sample": {"preview": true, "page_size": 25}
        })
    );

    let task = cx.update(|cx| reset::<Sample>(cx, "preview"));
    let _ = settle(cx, task);
    let after_reset = read_object(&path);
    assert_eq!(
        after_reset.keys().map(String::as_str).collect::<Vec<_>>(),
        vec!["$schema", "sample"]
    );
    assert_eq!(
        Value::Object(after_reset),
        json!({
            "$schema": "./settings.schema.json",
            "sample": {"page_size": 25}
        })
    );

    let task = cx.update(|cx| reset::<Sample>(cx, "page_size"));
    let _ = settle(cx, task);
    let after_empty_section = read_object(&path);
    assert_eq!(
        after_empty_section
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["$schema"]
    );
    assert_eq!(
        Value::Object(after_empty_section),
        json!({"$schema": "./settings.schema.json"})
    );
}

#[gpui::test]
fn disk_edits_between_yard_writes_and_resets_are_kept(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");

    let task = cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
        describe::<Sample>(cx);
        write::<Sample>(cx, "preview", json!(true))
    });
    let _ = settle(cx, task);

    // External edit on disk between two YARD writes (with no watch tick).
    fs::write(
        &path,
        r#"{"$schema": "./settings.schema.json", "sample": {"preview": true, "greeting": "from disk"}, "extra": {"x": 1}}"#,
    )
    .unwrap();

    let task = cx.update(|cx| write_value(cx, "sample", "page_size", json!(40)));
    let _ = settle(cx, task);
    assert_eq!(
        Value::Object(read_object(&path)),
        json!({
            "$schema": "./settings.schema.json",
            "sample": {
                "preview": true,
                "greeting": "from disk",
                "page_size": 40
            },
            "extra": {"x": 1}
        })
    );
    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                preview: true,
                greeting: "from disk".into(),
                page_size: 40,
                ..Sample::default()
            }
        );
    });

    // Another external edit before a reset; both changes are kept.
    fs::write(
        &path,
        r#"{"$schema": "./settings.schema.json", "sample": {"preview": true, "greeting": "second disk edit", "page_size": 40}, "extra": {"x": 2}}"#,
    )
    .unwrap();

    let task = cx.update(|cx| reset_value(cx, "sample", "preview"));
    let _ = settle(cx, task);
    assert_eq!(
        Value::Object(read_object(&path)),
        json!({
            "$schema": "./settings.schema.json",
            "sample": {
                "greeting": "second disk edit",
                "page_size": 40
            },
            "extra": {"x": 2}
        })
    );
    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                preview: false,
                greeting: "second disk edit".into(),
                page_size: 40,
                ..Sample::default()
            }
        );
    });
}

#[gpui::test]
fn describe_and_reset_refuse_wrong_type_registered_under_same_key(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"sample": {"preview": true}}"#).unwrap();
    let before = fs::read(&path).unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
        describe::<Impostor>(cx);
    });

    cx.read(|cx| {
        let sections = described_sections(cx);
        assert!(
            sections.is_empty(),
            "describe::<Impostor> after register::<Sample> must be refused"
        );
        assert!(
            json_schema(cx)["properties"].get("sample").is_none(),
            "refused describe must not add section to json_schema"
        );
    });

    let task = cx.update(|cx| reset::<Impostor>(cx, "preview"));
    let _ = settle(cx, task);
    assert_eq!(fs::read(&path).unwrap(), before);
    cx.read(|cx| assert!(get::<Sample>(cx).preview));
}

#[gpui::test]
fn reset_against_non_object_section_refuses_and_logs_exactly_one_warn(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"sample": {"preview": true}}"#).unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
        describe::<Sample>(cx);
    });

    let non_object = br#"{"sample": 5}"#;
    fs::write(&path, non_object).unwrap();

    let (outcome, reset_value_logs) = capture_logs(|| {
        let task = cx.update(|cx| reset_value(cx, "sample", "preview"));
        settle(cx, task)
    });
    assert!(
        matches!(outcome, WriteOutcome::Refused(_)),
        "reset_value against non-object section must refuse, got {outcome:?}"
    );
    assert_eq!(fs::read(&path).unwrap(), non_object);
    let log_warns: Vec<_> = reset_value_logs
        .diagnostics
        .iter()
        .filter(|(level, _)| *level == log::Level::Warn)
        .collect();
    let log_errors: Vec<_> = reset_value_logs
        .diagnostics
        .iter()
        .filter(|(level, _)| *level == log::Level::Error)
        .collect();
    assert!(
        log_errors.is_empty(),
        "unexpected error diagnostics: {log_errors:?}"
    );
    assert_eq!(
        log_warns.len(),
        1,
        "reset_value against non-object section must log exactly one log::warn!, got: {:?}",
        reset_value_logs.diagnostics
    );

    let (_outcome, reset_logs) = capture_logs(|| {
        let task = cx.update(|cx| reset::<Sample>(cx, "preview"));
        settle(cx, task)
    });
    assert_eq!(fs::read(&path).unwrap(), non_object);
    let typed_warns: Vec<_> = reset_logs
        .diagnostics
        .iter()
        .filter(|(level, _)| *level == log::Level::Warn)
        .collect();
    let typed_errors: Vec<_> = reset_logs
        .diagnostics
        .iter()
        .filter(|(level, _)| *level == log::Level::Error)
        .collect();
    assert!(
        typed_errors.is_empty(),
        "unexpected error diagnostics: {typed_errors:?}"
    );
    assert_eq!(
        typed_warns.len(),
        1,
        "reset::<Sample> against non-object section must log exactly one log::warn!, got: {:?}",
        reset_logs.diagnostics
    );
}

#[gpui::test]
fn register_describe_type_mismatch_refuses_with_no_warn(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"sample": {"preview": true}}"#).unwrap();
    let before = fs::read(&path).unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
    });

    let ((), describe_logs) = capture_logs(|| cx.update(describe::<Impostor>));
    cx.read(|cx| {
        assert!(described_sections(cx).is_empty());
        assert!(json_schema(cx)["properties"].get("sample").is_none());
    });
    assert!(
        describe_logs
            .diagnostics
            .iter()
            .all(|(level, _)| *level > log::Level::Warn),
        "register::<Sample>/describe::<Impostor> mismatch must log no diagnostic warn/error, got: {:?}",
        describe_logs.diagnostics
    );
    assert!(
        describe_logs
            .traces
            .iter()
            .all(|(level, _)| *level > tracing::Level::WARN),
        "register::<Sample>/describe::<Impostor> mismatch must log no trace warn/error, got: {:?}",
        describe_logs.traces
    );

    let (_outcome, reset_logs) = capture_logs(|| {
        let task = cx.update(|cx| reset::<Impostor>(cx, "preview"));
        settle(cx, task)
    });
    assert_eq!(fs::read(&path).unwrap(), before);
    cx.read(|cx| assert!(get::<Sample>(cx).preview));
    assert!(
        reset_logs
            .diagnostics
            .iter()
            .all(|(level, _)| *level > log::Level::Warn),
        "register::<Sample>/reset::<Impostor> mismatch must log no diagnostic warn/error, got: {:?}",
        reset_logs.diagnostics
    );
    assert!(
        reset_logs
            .traces
            .iter()
            .all(|(level, _)| *level > tracing::Level::WARN),
        "register::<Sample>/reset::<Impostor> mismatch must log no trace warn/error, got: {:?}",
        reset_logs.traces
    );
}

#[test]
fn logger_is_installed_before_main_and_routes_to_diagnostics() {
    let _guard = test_lock();
    let ((), captured) = capture_logs(|| {
        log::warn!(target: "yard_settings::guard", "installed before main");
    });
    assert_eq!(
        captured.diagnostics,
        vec![(log::Level::Warn, "installed before main".to_owned())],
        "log::logger() must route to Diagnostics capture"
    );
}
