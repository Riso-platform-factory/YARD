use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_log_capture::Trace;
use yard_settings::{
    SchemaWrite, Settings, describe, get, init, load, register, reset, reset_value,
    write_schema_file, write_value,
};

yard_log_capture::install_before_main!();

const SECRET_GREETING: &str = "distinctive-secret-greeting-7b9e4a";
const SECOND_GREETING: &str = "distinctive-second-greeting-3c8d1f";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-schema-logging-{}-{}-{nanos:x}",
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

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Unregistered {
    flag: bool,
}

impl Settings for Unregistered {
    const KEY: &'static str = "unregistered";
}

fn clean_field(value: &str) -> &str {
    value.trim_matches('"')
}

fn settings_groups(trace: &Trace) -> Vec<yard_log_capture::TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|g| g.target.starts_with("yard_settings"))
        .collect()
}

fn settings_events(trace: &Trace) -> Vec<yard_log_capture::TraceLine> {
    trace
        .lines()
        .into_iter()
        .filter(|e| e.target.starts_with("yard_settings"))
        .collect()
}

fn assert_no_secret_logged(trace: &Trace) {
    trace.assert_absent(
        &[SECRET_GREETING, SECOND_GREETING],
        "setting value leaked into logs",
    );
    let errors: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|d| d.target.starts_with("yard_settings") && d.level == log::Level::Error)
        .collect();
    assert!(
        errors.is_empty(),
        "unexpected ERROR diagnostic: {errors:#?}"
    );
}

#[gpui::test]
fn schema_and_reset_operations_log_contract_groups_and_never_log_values(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let settings_path = temp.path().join("settings.json");
    let schema_path = temp.path().join("settings.schema.json");
    fs::write(
        &settings_path,
        serde_json::to_vec(&json!({
            "sample": {
                "greeting": SECRET_GREETING,
                "preview": true
            }
        }))
        .unwrap(),
    )
    .unwrap();

    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            init(cx);
            load(cx, settings_path.clone());
            register::<Sample>(cx);
        });
        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, SECRET_GREETING));

        let (mut groups_cursor, mut events_cursor) =
            (settings_groups(trace).len(), settings_events(trace).len());

        // 1. `settings-describe{section}` with `described`
        cx.update(describe::<Sample>);
        {
            let all_groups = settings_groups(trace);
            let groups = &all_groups[groups_cursor..];
            let describe_group = groups
                .iter()
                .find(|group| group.name == "settings-describe")
                .unwrap_or_else(|| panic!("expected settings-describe group in {groups:#?}"));
            assert!(describe_group.entered);
            assert_eq!(describe_group.level, tracing::Level::INFO);
            assert_eq!(
                describe_group.fields.get("section").map(|s| clean_field(s)),
                Some("sample"),
                "unexpected settings-describe fields: {:#?}",
                describe_group.fields
            );
            let all_events = settings_events(trace);
            let events = &all_events[events_cursor..];
            assert!(
                events.iter().any(|event| {
                    event.group == Some(describe_group.id)
                        && event.level == tracing::Level::DEBUG
                        && event.message == "described"
                }),
                "expected DEBUG 'described' inside settings-describe, got {events:#?}"
            );
            groups_cursor = all_groups.len();
            events_cursor = all_events.len();
        }

        // 2. `settings-schema-write{sections}` with `written`, then `unchanged`
        let first_write = cx
            .read(|cx| write_schema_file(cx, &schema_path))
            .expect("first write_schema_file succeeds");
        assert_eq!(first_write, SchemaWrite::Written);
        {
            let all_groups = settings_groups(trace);
            let groups = &all_groups[groups_cursor..];
            let schema_group = groups
                .iter()
                .find(|group| group.name == "settings-schema-write")
                .unwrap_or_else(|| panic!("expected settings-schema-write group in {groups:#?}"));
            assert!(schema_group.entered);
            assert_eq!(schema_group.level, tracing::Level::INFO);
            assert_eq!(
                schema_group.fields.get("sections").map(|s| clean_field(s)),
                Some("1"),
                "unexpected settings-schema-write fields: {:#?}",
                schema_group.fields
            );
            let all_events = settings_events(trace);
            let events = &all_events[events_cursor..];
            assert!(
                events.iter().any(|event| {
                    event.group == Some(schema_group.id)
                        && event.level == tracing::Level::DEBUG
                        && event.message == "written"
                }),
                "expected DEBUG 'written' inside settings-schema-write, got {events:#?}"
            );
            groups_cursor = all_groups.len();
            events_cursor = all_events.len();
        }

        let second_write = cx
            .read(|cx| write_schema_file(cx, &schema_path))
            .expect("second write_schema_file succeeds");
        assert_eq!(second_write, SchemaWrite::Unchanged);
        {
            let all_groups = settings_groups(trace);
            let groups = &all_groups[groups_cursor..];
            let schema_group = groups
                .iter()
                .find(|group| group.name == "settings-schema-write")
                .unwrap_or_else(|| panic!("expected settings-schema-write group in {groups:#?}"));
            assert!(schema_group.entered);
            assert_eq!(schema_group.level, tracing::Level::INFO);
            assert_eq!(
                schema_group.fields.get("sections").map(|s| clean_field(s)),
                Some("1"),
                "unexpected settings-schema-write fields: {:#?}",
                schema_group.fields
            );
            let all_events = settings_events(trace);
            let events = &all_events[events_cursor..];
            assert!(
                events.iter().any(|event| {
                    event.group == Some(schema_group.id)
                        && event.level == tracing::Level::DEBUG
                        && event.message == "unchanged"
                }),
                "expected DEBUG 'unchanged' inside settings-schema-write, got {events:#?}"
            );
        }

        // Write a second distinctive greeting, then reset it so both write_value and reset run on it.
        let task = cx.update(|cx| write_value(cx, "sample", "greeting", json!(SECOND_GREETING)));
        let _ = settle(cx, task);
        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, SECOND_GREETING));
        groups_cursor = settings_groups(trace).len();
        events_cursor = settings_events(trace).len();

        // 3. `settings-reset{section, field}` with `reset`
        let task = cx.update(|cx| reset::<Sample>(cx, "greeting"));
        let _ = settle(cx, task);
        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, "hi"));
        {
            let all_groups = settings_groups(trace);
            let groups = &all_groups[groups_cursor..];
            let reset_group = groups
                .iter()
                .find(|group| group.name == "settings-reset")
                .unwrap_or_else(|| panic!("expected settings-reset group in {groups:#?}"));
            assert!(reset_group.entered);
            assert_eq!(reset_group.level, tracing::Level::INFO);
            assert_eq!(
                reset_group.fields.get("section").map(|s| clean_field(s)),
                Some("sample")
            );
            assert_eq!(
                reset_group.fields.get("field").map(|s| clean_field(s)),
                Some("greeting")
            );
            let all_events = settings_events(trace);
            let events = &all_events[events_cursor..];
            assert!(
                events.iter().any(|event| {
                    event.group == Some(reset_group.id)
                        && event.level == tracing::Level::DEBUG
                        && event.message == "reset"
                }),
                "expected DEBUG 'reset' inside settings-reset, got {events:#?}"
            );
            groups_cursor = all_groups.len();
            events_cursor = all_events.len();
        }

        // 4. `settings-reset{section, field}` refused (`info` `refused` with `reason`) for unknown field & unknown section
        let task = cx.update(|cx| reset::<Sample>(cx, "no_such_field"));
        let _ = settle(cx, task);
        {
            let all_groups = settings_groups(trace);
            let groups = &all_groups[groups_cursor..];
            let reset_group = groups
                .iter()
                .find(|group| group.name == "settings-reset")
                .unwrap_or_else(|| panic!("expected settings-reset group in {groups:#?}"));
            assert!(reset_group.entered);
            assert_eq!(reset_group.level, tracing::Level::INFO);
            assert_eq!(
                reset_group.fields.get("section").map(|s| clean_field(s)),
                Some("sample")
            );
            assert_eq!(
                reset_group.fields.get("field").map(|s| clean_field(s)),
                Some("no_such_field")
            );
            let all_events = settings_events(trace);
            let events = &all_events[events_cursor..];
            assert!(
                events.iter().any(|event| {
                    event.group == Some(reset_group.id)
                        && event.level == tracing::Level::INFO
                        && event.message == "refused"
                        && event
                            .fields
                            .get("reason")
                            .is_some_and(|reason| !clean_field(reason).trim().is_empty())
                }),
                "expected INFO 'refused' with non-empty reason inside settings-reset, got {events:#?}"
            );
            groups_cursor = all_groups.len();
            events_cursor = all_events.len();
        }

        let task = cx.update(|cx| reset::<Unregistered>(cx, "flag"));
        let _ = settle(cx, task);
        let task = cx.update(|cx| reset_value(cx, "unregistered", "flag"));
        let _ = settle(cx, task);
        {
            let all_groups = settings_groups(trace);
            let groups = &all_groups[groups_cursor..];
            assert!(
                groups.iter().any(|group| {
                    group.name == "settings-reset"
                        && group.fields.get("section").map(|s| clean_field(s))
                            == Some("unregistered")
                        && group.fields.get("field").map(|s| clean_field(s)) == Some("flag")
                }),
                "expected settings-reset group for unregistered section, got {groups:#?}"
            );
            let all_events = settings_events(trace);
            let events = &all_events[events_cursor..];
            assert!(
                events.iter().any(|event| {
                    event.level == tracing::Level::INFO
                        && event.message == "refused"
                        && event
                            .fields
                            .get("reason")
                            .is_some_and(|reason| !clean_field(reason).trim().is_empty())
                }),
                "expected INFO 'refused' with reason for unregistered section, got {events:#?}"
            );
        }

        assert_no_secret_logged(trace);
    });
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
