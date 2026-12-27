#[path = "../../../extensions/settings_editor/tests/support/repair_policy.rs"]
mod policy;

use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_settings::{
    Settings, WriteOutcome, WriteRefusal, describe_with_schema, get, init, invalid_fields, load,
    load_policies, register, register_described, repair_value, reset_value, watch, write_value,
};

type CapturedDiagnostics = Vec<DiagnosticRecord>;
type CapturedEvents = Vec<String>;
type SpanMap = BTreeMap<u64, (&'static str, &'static str)>;

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    level: log::Level,
    span_name: Option<&'static str>,
    message: String,
}

struct Captured {
    next_id: u64,
    spans: SpanMap,
    entered: Vec<u64>,
    events: CapturedEvents,
    diagnostics: CapturedDiagnostics,
}

impl Captured {
    const fn new() -> Self {
        Self {
            next_id: 1,
            spans: BTreeMap::new(),
            entered: Vec::new(),
            events: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn current_settings_span(&self) -> Option<&'static str> {
        self.entered.iter().rev().find_map(|id| {
            self.spans
                .get(id)
                .filter(|(target, _)| target.starts_with("yard_settings"))
                .map(|(_, name)| *name)
        })
    }

    fn clear(&mut self) {
        self.events.clear();
        self.diagnostics.clear();
        self.entered.clear();
        self.spans.clear();
        self.next_id = 1;
    }
}

static TEST_LOCK: Mutex<()> = Mutex::new(());
static CAPTURED: Mutex<Captured> = Mutex::new(Captured::new());

// yard_settings does not depend on yard_test, and Cargo.toml cannot be edited in this task,
// so install the static log logger before main via ctor (matching existing yard_settings tests).
#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

fn test_lock() -> MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_settings")
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let mut captured = CAPTURED.lock().unwrap();
        let span_name = captured.current_settings_span();
        captured.diagnostics.push(DiagnosticRecord {
            level: record.level(),
            span_name,
            message: record.args().to_string(),
        });
    }

    fn flush(&self) {}
}

struct Trace;

struct FieldRecorder<'a>(&'a mut Vec<String>);

impl tracing::field::Visit for FieldRecorder<'_> {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.push(format!("{field}={value:?}"));
    }
}

impl tracing::Subscriber for Trace {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attrs: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let meta = attrs.metadata();
        let mut fields = Vec::new();
        attrs.record(&mut FieldRecorder(&mut fields));
        let mut captured = CAPTURED.lock().unwrap();
        let id = captured.next_id;
        captured.next_id += 1;
        captured.spans.insert(id, (meta.target(), meta.name()));
        if meta.target().starts_with("yard_settings") {
            captured
                .events
                .push(format!("span {} {}", meta.name(), fields.join(" ")));
        }
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, _: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Vec::new();
        values.record(&mut FieldRecorder(&mut fields));
        CAPTURED.lock().unwrap().events.push(fields.join(" "));
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if !event.metadata().target().starts_with("yard_settings") {
            return;
        }
        let mut fields = Vec::new();
        event.record(&mut FieldRecorder(&mut fields));
        CAPTURED.lock().unwrap().events.push(fields.join(" "));
    }

    fn enter(&self, id: &tracing::span::Id) {
        CAPTURED.lock().unwrap().entered.push(id.into_u64());
    }

    fn exit(&self, id: &tracing::span::Id) {
        let mut captured = CAPTURED.lock().unwrap();
        if let Some(pos) = captured
            .entered
            .iter()
            .rposition(|entry| *entry == id.into_u64())
        {
            captured.entered.remove(pos);
        }
    }
}

fn capture_logs<R>(f: impl FnOnce() -> R) -> (R, Vec<DiagnosticRecord>, Vec<String>) {
    CAPTURED.lock().unwrap().clear();
    let out = tracing::subscriber::with_default(Trace, f);
    let captured = CAPTURED.lock().unwrap();
    (out, captured.diagnostics.clone(), captured.events.clone())
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-per-field-{label}-{}-{}-{nanos:x}",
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

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Nested {
    background: String,
}

impl Default for Nested {
    fn default() -> Self {
        Self {
            background: "#000000".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Sample {
    greeting: String,
    size: u32,
    enabled: bool,
    nested: Nested,
    items: Vec<i64>,
    ratio: f64,
    count: u64,
}

impl Default for Sample {
    fn default() -> Self {
        Self {
            greeting: "hello".into(),
            size: 14,
            enabled: true,
            nested: Nested::default(),
            items: Vec::new(),
            ratio: 1.5,
            count: 0,
        }
    }
}

impl Settings for Sample {
    const KEY: &'static str = "sample";
}

const BLOCKED_REASON: &str = "blocked value is not allowed";

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Checked {
    blocked: bool,
    sibling: String,
    size: u32,
}

impl Default for Checked {
    fn default() -> Self {
        Self {
            blocked: false,
            sibling: "default".into(),
            size: 14,
        }
    }
}

impl Settings for Checked {
    const KEY: &'static str = "checked";

    fn validate(&self) -> Result<(), &'static str> {
        if self.blocked {
            Err(BLOCKED_REASON)
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default)]
struct PlainRegistered {
    greeting: String,
    size: u32,
}

impl Default for PlainRegistered {
    fn default() -> Self {
        Self {
            greeting: "hello".into(),
            size: 14,
        }
    }
}

impl Settings for PlainRegistered {
    const KEY: &'static str = "plain_registered";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
struct Range {
    min: u32,
    max: u32,
}

impl Default for Range {
    fn default() -> Self {
        Self { min: 0, max: 100 }
    }
}

impl<'de> Deserialize<'de> for Range {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(default)]
        struct Raw {
            min: u32,
            max: u32,
        }
        impl Default for Raw {
            fn default() -> Self {
                Self { min: 0, max: 100 }
            }
        }
        let raw = Raw::deserialize(deserializer)?;
        if raw.min > raw.max {
            return Err(serde::de::Error::custom("min must not exceed max"));
        }
        Ok(Self {
            min: raw.min,
            max: raw.max,
        })
    }
}

impl Settings for Range {
    const KEY: &'static str = "range";
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Deep {
    greeting: String,
    payload: Value,
}

impl Settings for Deep {
    const KEY: &'static str = "deep";
}

fn assert_no_value_leak(sentinel: &str, diagnostics: &[DiagnosticRecord], events: &[String]) {
    for diagnostic in diagnostics {
        assert!(
            !diagnostic.message.contains(sentinel),
            "diagnostic leaked {sentinel:?}: {diagnostic:?}"
        );
    }
    for event in events {
        assert!(
            !event.contains(sentinel),
            "trace leaked {sentinel:?}: {event:?}"
        );
    }
}

#[gpui::test]
fn one_wrong_field_keeps_valid_siblings_at_startup_and_reload(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new("startup-reload");
    let path = temp.path().join("settings.json");
    let startup_sentinel = "SENTINEL_BAD_STARTUP_SIZE_41a9";
    let reload_sentinel = "SENTINEL_BAD_RELOAD_SIZE_73c2";

    let startup_raw =
        format!(r#"{{"sample": {{"greeting": "from-file", "size": "{startup_sentinel}"}}}}"#);
    fs::write(&path, &startup_raw).unwrap();

    let ((), startup_diags, startup_events) = capture_logs(|| {
        cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register_described::<Sample>(cx);
            watch(cx);
        });
    });

    cx.read(|cx| {
        let sample = get::<Sample>(cx);
        assert_eq!(sample.greeting, "from-file");
        assert_eq!(sample.size, 14);
        assert!(sample.enabled);
    });
    assert_eq!(fs::read_to_string(&path).unwrap(), startup_raw);
    assert!(
        startup_diags.iter().any(|diag| {
            diag.level == log::Level::Warn
                && diag.span_name == Some("settings-register")
                && diag.message.contains("sample")
                && diag.message.contains("size")
        }),
        "expected WARN naming sample.size in settings-register, got {startup_diags:#?}"
    );
    assert_no_value_leak(startup_sentinel, &startup_diags, &startup_events);

    let reload_raw =
        format!(r#"{{"sample": {{"greeting": "reloaded", "size": "{reload_sentinel}"}}}}"#);
    fs::write(&path, &reload_raw).unwrap();

    let ((), reload_diags, reload_events) = capture_logs(|| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    });

    cx.read(|cx| {
        let sample = get::<Sample>(cx);
        assert_eq!(sample.greeting, "reloaded");
        assert_eq!(sample.size, 14);
    });
    assert_eq!(fs::read_to_string(&path).unwrap(), reload_raw);
    assert!(
        reload_diags.iter().any(|diag| {
            diag.level == log::Level::Warn
                && diag.span_name == Some("settings-reload")
                && diag.message.contains("sample")
                && diag.message.contains("size")
        }),
        "expected WARN naming sample.size in settings-reload, got {reload_diags:#?}"
    );
    assert_no_value_leak(reload_sentinel, &reload_diags, &reload_events);
}

#[gpui::test]
fn a_valid_sibling_can_be_written_and_reset_while_another_field_is_invalid(
    cx: &mut TestAppContext,
) {
    let _guard = test_lock();
    let temp = TempDir::new("sibling-write-reset");
    let path = temp.path().join("settings.json");
    fs::write(
        &path,
        r#"{"sample": {"greeting": "before", "size": "bad-size"}, "other": 1}"#,
    )
    .unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register_described::<Sample>(cx);
    });
    cx.read(|cx| {
        assert_eq!(get::<Sample>(cx).greeting, "before");
        assert_eq!(get::<Sample>(cx).size, 14);
    });

    let task = cx.update(|cx| write_value(cx, "sample", "greeting", json!("after")));
    assert_eq!(settle(cx, task), WriteOutcome::Written);
    let after_write: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(after_write["sample"]["greeting"], json!("after"));
    assert_eq!(after_write["sample"]["size"], json!("bad-size"));
    assert_eq!(after_write["other"], json!(1));
    cx.read(|cx| {
        assert_eq!(get::<Sample>(cx).greeting, "after");
        assert_eq!(get::<Sample>(cx).size, 14);
    });

    let before_refused = fs::read(&path).unwrap();
    let task = cx.update(|cx| write_value(cx, "sample", "greeting", json!(999)));
    assert_eq!(
        settle(cx, task),
        WriteOutcome::Refused(WriteRefusal::InvalidValue)
    );
    assert_eq!(fs::read(&path).unwrap(), before_refused);

    let task = cx.update(|cx| reset_value(cx, "sample", "greeting"));
    assert_eq!(settle(cx, task), WriteOutcome::Written);
    let after_reset: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(after_reset["sample"].get("greeting").is_none());
    assert_eq!(after_reset["sample"]["size"], json!("bad-size"));
    assert_eq!(after_reset["other"], json!(1));
    cx.read(|cx| {
        assert_eq!(get::<Sample>(cx).greeting, "hello");
        assert_eq!(get::<Sample>(cx).size, 14);
    });
}

#[gpui::test]
fn a_write_runs_validate_on_the_edited_field_but_loading_does_not(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new("validate-write-only");
    let loaded_path = temp.path().join("loaded.json");
    fs::write(
        &loaded_path,
        r#"{"checked": {"blocked": true, "sibling": "saved", "size": "bad"}}"#,
    )
    .unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, loaded_path.clone());
        register_described::<Checked>(cx);
    });
    cx.read(|cx| {
        let checked = get::<Checked>(cx);
        assert!(checked.blocked, "loading must not call Settings::validate");
        assert_eq!(checked.sibling, "saved");
        assert_eq!(checked.size, 14);
        assert_eq!(
            invalid_fields(cx, Checked::KEY),
            vec!["size"],
            "diagnosis must not call Settings::validate"
        );
    });

    let clean_path = temp.path().join("clean.json");
    let clean_raw = br#"{"checked": {"sibling": "saved"}}"#;
    fs::write(&clean_path, clean_raw).unwrap();
    let clean_app = cx.new_app();
    clean_app.update(|cx| {
        init(cx);
        load(cx, clean_path.clone());
        register_described::<Checked>(cx);
    });
    let task = clean_app.update(|cx| write_value(cx, Checked::KEY, "blocked", json!(true)));
    assert_eq!(
        settle(&clean_app, task),
        WriteOutcome::Refused(WriteRefusal::Invalid(BLOCKED_REASON))
    );
    assert_eq!(fs::read(&clean_path).unwrap(), clean_raw);
    let task = clean_app.update(|cx| write_value(cx, Checked::KEY, "blocked", json!(false)));
    assert_eq!(settle(&clean_app, task), WriteOutcome::Written);
}

#[gpui::test]
fn load_and_repair_agree_on_every_value_in_the_table(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new("agreement-table");

    type TableCase<'a> = (&'a str, Value, Vec<&'a str>, Sample, bool);
    let defaults = Sample::default();
    let cases: Vec<TableCase<'_>> = vec![
        (
            "wrong scalar",
            json!({"sample": {"greeting": "ok", "size": "bad"}}),
            vec!["size"],
            Sample {
                greeting: "ok".into(),
                ..defaults.clone()
            },
            true,
        ),
        (
            "wrong nested object property",
            json!({"sample": {"greeting": "ok", "nested": {"background": 42}}}),
            vec!["nested"],
            Sample {
                greeting: "ok".into(),
                ..defaults.clone()
            },
            true,
        ),
        (
            "wrong array item",
            json!({"sample": {"greeting": "ok", "items": [1, "wrong"]}}),
            vec!["items"],
            Sample {
                greeting: "ok".into(),
                ..defaults.clone()
            },
            true,
        ),
        (
            "unknown key",
            json!({"sample": {"greeting": "ok", "extra": [true]}}),
            vec![],
            Sample {
                greeting: "ok".into(),
                ..defaults.clone()
            },
            false,
        ),
        (
            "non-object section",
            json!({"sample": 42}),
            vec!["sample"],
            defaults.clone(),
            true,
        ),
        (
            "integral float on integer field",
            json!({"sample": {"greeting": "ok", "size": 42.0}}),
            vec!["size"],
            Sample {
                greeting: "ok".into(),
                ..defaults.clone()
            },
            true,
        ),
        (
            "integral float on float field",
            json!({"sample": {"greeting": "ok", "ratio": 42.0}}),
            vec![],
            Sample {
                greeting: "ok".into(),
                ratio: 42.0,
                ..defaults.clone()
            },
            false,
        ),
        (
            "large integer",
            json!({"sample": {"greeting": "ok", "count": 9007199254740993u64}}),
            vec![],
            Sample {
                greeting: "ok".into(),
                count: 9007199254740993u64,
                ..defaults.clone()
            },
            false,
        ),
    ];

    for (index, (label, input, expected_invalid, expected_value, expect_written)) in
        cases.into_iter().enumerate()
    {
        let path = temp.path().join(format!("case-{index}.json"));
        let raw = serde_json::to_vec(&input).unwrap();
        fs::write(&path, &raw).unwrap();

        let app = cx.new_app();
        app.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register_described::<Sample>(cx);
        });
        app.read(|cx| {
            assert_eq!(
                get::<Sample>(cx),
                &expected_value,
                "loaded value mismatch for case: {label}"
            );
            assert_eq!(
                invalid_fields(cx, Sample::KEY),
                expected_invalid,
                "invalid_fields mismatch for case: {label}"
            );
        });

        let task = app.update(|cx| repair_value(cx, Sample::KEY, None));
        let outcome = settle(&app, task);
        if expect_written {
            assert_eq!(
                outcome,
                WriteOutcome::Written,
                "expected repair write for case: {label}"
            );
            app.read(|cx| {
                assert!(
                    invalid_fields(cx, Sample::KEY).is_empty(),
                    "invalid_fields should be empty after repair for case: {label}"
                );
                assert_eq!(
                    get::<Sample>(cx),
                    &expected_value,
                    "repaired value must match loaded value for case: {label}"
                );
            });
        } else {
            assert_eq!(
                outcome,
                WriteOutcome::Unchanged,
                "expected unchanged repair for case: {label}"
            );
            assert_eq!(
                fs::read(&path).unwrap(),
                raw,
                "valid file must stay intact for case: {label}"
            );
        }
    }

    // Policy-locked bad field: shadowed before checking, never reported or repaired.
    let policy_path = temp.path().join("policy-only.json");
    let policy_raw = br#"{"theme": {"mode": 42, "dark": "User Dark"}}"#;
    fs::write(&policy_path, policy_raw).unwrap();
    let policy_app = cx.new_app();
    policy_app.update(|cx| {
        init(cx);
        load(cx, policy_path.clone());
        load_policies(cx, &policy::Source);
        register_described::<policy::DarkFirst>(cx);
    });
    policy_app.read(|cx| {
        let theme = get::<policy::DarkFirst>(cx);
        assert_eq!(theme.mode, "dark");
        assert_eq!(theme.dark, "User Dark");
        assert!(invalid_fields(cx, "theme").is_empty());
    });
    let task = policy_app.update(|cx| repair_value(cx, "theme", None));
    assert_eq!(settle(&policy_app, task), WriteOutcome::Unchanged);
    assert_eq!(fs::read(&policy_path).unwrap(), policy_raw);

    // Policy-locked bad field alongside an unlocked bad sibling.
    let mixed_path = temp.path().join("policy-mixed.json");
    fs::write(
        &mixed_path,
        br#"{"theme": {"mode": 42, "ui_font_size": "bad", "dark": "User Dark"}}"#,
    )
    .unwrap();
    let mixed_app = cx.new_app();
    mixed_app.update(|cx| {
        init(cx);
        load(cx, mixed_path.clone());
        load_policies(cx, &policy::Source);
        register_described::<policy::DarkFirst>(cx);
    });
    mixed_app.read(|cx| {
        let theme = get::<policy::DarkFirst>(cx);
        assert_eq!(theme.mode, "dark");
        assert_eq!(theme.dark, "User Dark");
        assert_eq!(theme.ui_font_size, 0);
        assert_eq!(invalid_fields(cx, "theme"), vec!["ui_font_size"]);
    });
    let task = mixed_app.update(|cx| repair_value(cx, "theme", None));
    assert_eq!(settle(&mixed_app, task), WriteOutcome::Written);
    let repaired: Value = serde_json::from_slice(&fs::read(&mixed_path).unwrap()).unwrap();
    assert_eq!(repaired["theme"], json!({"mode": 42, "dark": "User Dark"}));
}

#[gpui::test]
fn a_value_serde_accepts_is_never_reported_invalid(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new("serde-authoritative");
    let path = temp.path().join("settings.json");
    let raw = br#"{"sample": {"greeting": "not-digits-but-valid-string"}}"#;
    fs::write(&path, raw).unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
        describe_with_schema::<Sample>(cx, |root| {
            root.as_object_mut().unwrap().get_mut("properties").unwrap()["greeting"] =
                json!({"type": "string", "pattern": "^[0-9]+$"});
        });
    });

    cx.read(|cx| {
        assert_eq!(get::<Sample>(cx).greeting, "not-digits-but-valid-string");
        assert!(
            invalid_fields(cx, Sample::KEY).is_empty(),
            "serde accepts any string for greeting; schema pattern must not diagnose it invalid"
        );
    });
    let task = cx.update(|cx| repair_value(cx, Sample::KEY, None));
    assert_eq!(settle(cx, task), WriteOutcome::Unchanged);
    assert_eq!(fs::read(&path).unwrap(), raw);
}

#[gpui::test]
fn a_non_object_section_still_falls_back_and_respects_policy(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new("non-object");

    let path = temp.path().join("startup.json");
    let raw = br#"{"sample": [1, 2, 3]}"#;
    fs::write(&path, raw).unwrap();
    let ((), startup_diags, _) = capture_logs(|| {
        cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register_described::<Sample>(cx);
            watch(cx);
        });
    });
    cx.read(|cx| {
        assert_eq!(get::<Sample>(cx), &Sample::default());
        assert_eq!(invalid_fields(cx, Sample::KEY), vec!["sample"]);
    });
    assert!(
        startup_diags.iter().any(|diag| {
            diag.level == log::Level::Warn
                && diag.span_name == Some("settings-register")
                && diag.message.contains("sample")
        }),
        "expected WARN naming sample in settings-register, got {startup_diags:#?}"
    );
    assert_eq!(fs::read(&path).unwrap(), raw);

    // Reload from valid to non-object keeps the previous section value.
    fs::write(&path, r#"{"sample": {"greeting": "kept", "size": 22}}"#).unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(get::<Sample>(cx).greeting, "kept");
        assert_eq!(get::<Sample>(cx).size, 22);
    });

    fs::write(&path, r#"{"sample": "oops"}"#).unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(get::<Sample>(cx).greeting, "kept");
        assert_eq!(get::<Sample>(cx).size, 22);
        assert_eq!(invalid_fields(cx, Sample::KEY), vec!["sample"]);
    });

    // Policy lock blocks removing a non-object section.
    let policy_path = temp.path().join("policy.json");
    let policy_raw = br#"{"theme": 42}"#;
    fs::write(&policy_path, policy_raw).unwrap();
    let policy_app = cx.new_app();
    policy_app.update(|cx| {
        init(cx);
        load(cx, policy_path.clone());
        load_policies(cx, &policy::Source);
        register_described::<policy::DarkFirst>(cx);
    });
    policy_app.read(|cx| {
        assert_eq!(get::<policy::DarkFirst>(cx).mode, "dark");
        assert_eq!(invalid_fields(cx, "theme"), vec!["theme"]);
    });
    let task = policy_app.update(|cx| repair_value(cx, "theme", None));
    assert_eq!(
        settle(&policy_app, task),
        WriteOutcome::Refused(WriteRefusal::Managed)
    );
    assert_eq!(fs::read(&policy_path).unwrap(), policy_raw);
}

#[gpui::test]
fn a_type_registered_without_per_field_merge_keeps_the_whole_section_fallback(
    cx: &mut TestAppContext,
) {
    let _guard = test_lock();
    let temp = TempDir::new("plain-register");
    let path = temp.path().join("settings.json");
    fs::write(
        &path,
        r#"{"plain_registered": {"greeting": "from-file", "size": "bad"}}"#,
    )
    .unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<PlainRegistered>(cx);
        watch(cx);
    });
    cx.read(|cx| {
        assert_eq!(get::<PlainRegistered>(cx), &PlainRegistered::default());
    });

    fs::write(
        &path,
        r#"{"plain_registered": {"greeting": "initial", "size": 20}}"#,
    )
    .unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(get::<PlainRegistered>(cx).greeting, "initial");
        assert_eq!(get::<PlainRegistered>(cx).size, 20);
    });

    fs::write(
        &path,
        r#"{"plain_registered": {"greeting": "updated", "size": "bad"}}"#,
    )
    .unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(get::<PlainRegistered>(cx).greeting, "initial");
        assert_eq!(get::<PlainRegistered>(cx).size, 20);
    });
}

#[gpui::test]
fn cross_field_serde_failure_falls_back_cleanly(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new("cross-field");
    let path = temp.path().join("settings.json");
    let bad_raw = br#"{"range": {"min": 50, "max": 20}}"#;
    fs::write(&path, bad_raw).unwrap();

    let ((), startup_diags, _) = capture_logs(|| {
        cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register_described::<Range>(cx);
            watch(cx);
        });
    });
    cx.read(|cx| {
        assert_eq!(get::<Range>(cx), &Range::default());
    });
    assert!(
        startup_diags.iter().any(|diag| {
            diag.level == log::Level::Warn
                && diag.span_name == Some("settings-register")
                && diag.message.contains("range")
        }),
        "expected WARN naming range in settings-register, got {startup_diags:#?}"
    );
    assert_eq!(fs::read(&path).unwrap(), bad_raw);

    fs::write(&path, r#"{"range": {"min": 10, "max": 80}}"#).unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(get::<Range>(cx), &Range { min: 10, max: 80 });
    });

    fs::write(&path, bad_raw).unwrap();
    let ((), reload_diags, _) = capture_logs(|| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    });
    cx.read(|cx| {
        assert_eq!(get::<Range>(cx), &Range { min: 10, max: 80 });
    });
    assert!(
        reload_diags.iter().any(|diag| {
            diag.level == log::Level::Warn
                && diag.span_name == Some("settings-reload")
                && diag.message.contains("range")
        }),
        "expected WARN naming range in settings-reload, got {reload_diags:#?}"
    );
    assert_eq!(fs::read(&path).unwrap(), bad_raw);
}

#[test]
fn a_deeply_nested_value_is_bounded_without_stack_overflow() {
    if std::env::var("YARD_PER_FIELD_BOUNDED").as_deref() == Ok("1") {
        let _guard = test_lock();
        let temp = TempDir::new("bounded-child");
        let depth = 160;
        let mut raw_deep = String::from(r#"{"deep":{"greeting":"still-valid","payload":"#);
        for _ in 0..depth {
            raw_deep.push_str(r#"{"a":"#);
        }
        raw_deep.push('1');
        for _ in 0..depth {
            raw_deep.push('}');
        }
        raw_deep.push_str("}}");

        let deep_path = temp.path().join("deep.json");
        fs::write(&deep_path, &raw_deep).unwrap();
        let cx = TestAppContext::build(gpui::TestDispatcher::new(0), None);
        cx.update(|cx| {
            init(cx);
            load(cx, deep_path);
            register_described::<Deep>(cx);
        });
        cx.read(|cx| {
            let _ = invalid_fields(cx, Deep::KEY);
            let _ = get::<Deep>(cx);
        });

        let mut raw_wide = String::from(r#"{"deep":{"greeting":"still-valid","payload":["#);
        for i in 0..5000 {
            if i > 0 {
                raw_wide.push(',');
            }
            raw_wide.push('1');
        }
        raw_wide.push_str("]}}");

        let wide_path = temp.path().join("wide.json");
        fs::write(&wide_path, &raw_wide).unwrap();
        let wide_cx = TestAppContext::build(gpui::TestDispatcher::new(0), None);
        wide_cx.update(|cx| {
            init(cx);
            load(cx, wide_path);
            register_described::<Deep>(cx);
        });
        wide_cx.read(|cx| {
            let _ = invalid_fields(cx, Deep::KEY);
            let _ = get::<Deep>(cx);
        });
        return;
    }

    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_deeply_nested_value_is_bounded_without_stack_overflow",
            "--nocapture",
        ])
        .env("YARD_PER_FIELD_BOUNDED", "1")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let start = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "bounded value child failed: {status}");
            return;
        }
        if start.elapsed() > Duration::from_secs(5) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("bounded value check exceeded five seconds");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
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
