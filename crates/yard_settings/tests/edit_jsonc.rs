use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use yard_settings::{
    Settings, WriteOutcome, describe, get, init, load, register, repair_value, reset_value,
    write_value,
};

type CapturedLines = Vec<String>;
type SharedLines = Mutex<CapturedLines>;

// yard_settings does not depend on yard_test, and Cargo.toml cannot be edited in this task,
// so install the static log logger before main via ctor (matching round_four_duplicates.rs).
static TEST_LOCK: Mutex<()> = Mutex::new(());
static DIAGNOSTICS: SharedLines = Mutex::new(Vec::new());
static TRACE_LINES: SharedLines = Mutex::new(Vec::new());
static SPAN_NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());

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
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        DIAGNOSTICS.lock().unwrap().push(record.args().to_string());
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
        let target = meta.target();
        if target.starts_with("yard_settings") || target.starts_with("yard_paths") {
            SPAN_NAMES.lock().unwrap().insert(meta.name());
        }
        let mut fields = Vec::new();
        attrs.record(&mut FieldRecorder(&mut fields));
        TRACE_LINES
            .lock()
            .unwrap()
            .push(format!("{} {}", meta.name(), fields.join(" ")));
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Vec::new();
        values.record(&mut FieldRecorder(&mut fields));
        TRACE_LINES.lock().unwrap().push(fields.join(" "));
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Vec::new();
        event.record(&mut FieldRecorder(&mut fields));
        TRACE_LINES.lock().unwrap().push(fields.join(" "));
    }

    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

fn capture_logs<R>(f: impl FnOnce() -> R) -> (R, String, BTreeSet<&'static str>) {
    DIAGNOSTICS.lock().unwrap().clear();
    TRACE_LINES.lock().unwrap().clear();
    SPAN_NAMES.lock().unwrap().clear();
    let out = tracing::subscriber::with_default(Trace, f);
    let combined = format!(
        "{}\n{}",
        DIAGNOSTICS.lock().unwrap().join("\n"),
        TRACE_LINES.lock().unwrap().join("\n")
    );
    let spans = SPAN_NAMES.lock().unwrap().clone();
    (out, combined, spans)
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-edit-jsonc-{}-{}-{nanos:x}",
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
struct Sample {
    greeting: String,
    size: u32,
    enabled: bool,
}

impl Default for Sample {
    fn default() -> Self {
        Self {
            greeting: "hello".into(),
            size: 14,
            enabled: true,
        }
    }
}

impl Settings for Sample {
    const KEY: &'static str = "sample";
}

fn load_sample(cx: &mut TestAppContext, path: &Path) {
    cx.update(|cx| {
        init(cx);
        load(cx, path.to_owned());
        register::<Sample>(cx);
        describe::<Sample>(cx);
    });
}

fn assert_expected_spans(spans: &BTreeSet<&'static str>) {
    let allowed: BTreeSet<&'static str> = BTreeSet::from([
        "settings-init",
        "settings-load",
        "settings-register",
        "settings-describe",
        "settings-write",
        "settings-reset",
        "settings-repair",
        "settings-reload",
        "settings-watch",
        "file-write",
    ]);
    for name in spans {
        assert!(
            allowed.contains(name),
            "unexpected span name {name:?}; allowed: {allowed:?}"
        );
    }
}

#[gpui::test]
fn changing_one_field_leaves_all_other_bytes_unchanged(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let before = concat!(
        "// top comment: café Tiếng Việt\r\n",
        "{\r\n",
        "  \"$schema\" : \"https://example.test/my.schema.json\", // hand-written schema\r\n",
        "  /* block comment\r\n",
        "     with café and Tiếng Việt */\r\n",
        "  \"sample\":   {\r\n",
        "    \"greeting\":\t\"café Tiếng Việt\", /* keep greeting */\r\n",
        "\r\n",
        "    \"size\"  :  14 , // change only 14\r\n",
        "  },\r\n",
        "  \"other\" : {  \"note\": \"Tiếng Việt café\",  },\r\n",
        "}\r\n",
    );
    fs::write(&path, before.as_bytes()).unwrap();
    load_sample(cx, &path);

    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                greeting: "café Tiếng Việt".into(),
                size: 14,
                enabled: true,
            }
        );
    });

    let (outcome, _logs, spans) = capture_logs(|| {
        let task = cx.update(|cx| write_value(cx, "sample", "size", json!(28)));
        settle(cx, task)
    });
    assert_eq!(outcome, WriteOutcome::Written);
    assert_expected_spans(&spans);

    let after = fs::read_to_string(&path).unwrap();
    let expected = before.replacen("14", "28", 1);
    assert_eq!(
        after, expected,
        "only the edited value bytes may change (CRLF, comments, spacing, trailing commas, multibyte UTF-8, and $schema must stay identical)"
    );

    // Also edit a multibyte string value itself to verify UTF-8 byte spans.
    let task = cx.update(|cx| write_value(cx, "sample", "greeting", json!("xin chào café")));
    let outcome = settle(cx, task);
    assert_eq!(outcome, WriteOutcome::Written);
    let after_greeting = fs::read_to_string(&path).unwrap();
    let expected_greeting = expected.replacen("\"café Tiếng Việt\"", "\"xin chào café\"", 1);
    assert_eq!(after_greeting, expected_greeting);
    cx.read(|cx| {
        assert_eq!(get::<Sample>(cx).greeting, "xin chào café");
        assert_eq!(get::<Sample>(cx).size, 28);
    });
}

#[gpui::test]
fn reset_and_repair_remove_only_the_target_key_and_keep_comments(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();

    // Case 1: first, middle, and last key (last key WITH trailing comma).
    let with_trailing = concat!(
        "{\n",
        "  \"other\": { \"keep\": [1,  2] }, // keep other\n",
        "  \"sample\": {\n",
        "    // above first\n",
        "    \"greeting\": \"café\", // inline first\n",
        "    /* above middle */\n",
        "    \"size\": 20, // inline middle\n",
        "    // above last\n",
        "    \"enabled\": false, // inline last\n",
        "  },\n",
        "}\n",
    );
    let path_trailing = temp.path().join("trailing.json");
    fs::write(&path_trailing, with_trailing).unwrap();
    let app = cx.new_app();
    app.update(|cx| {
        init(cx);
        load(cx, path_trailing.clone());
        register::<Sample>(cx);
        describe::<Sample>(cx);
    });

    // Remove first key.
    let task = app.update(|cx| reset_value(cx, "sample", "greeting"));
    assert_eq!(settle(&app, task), WriteOutcome::Written);
    let after_first = fs::read_to_string(&path_trailing).unwrap();
    for comment in [
        "// keep other",
        "// above first",
        "// inline first",
        "/* above middle */",
        "// inline middle",
        "// above last",
        "// inline last",
    ] {
        assert!(
            after_first.contains(comment),
            "comment {comment:?} lost after removing first key:\n{after_first}"
        );
    }
    assert!(after_first.contains("\"other\": { \"keep\": [1,  2] }, // keep other"));
    let parsed_first: Map<String, Value> =
        yard_settings::edit::parse_object(after_first.as_bytes()).unwrap();
    assert_eq!(
        Value::Object(parsed_first),
        json!({
            "other": { "keep": [1, 2] },
            "sample": { "size": 20, "enabled": false }
        })
    );

    // Remove middle key (now the first remaining key in sample).
    let with_middle = concat!(
        "{\n",
        "  \"other\": { \"keep\": [1,  2] }, // keep other\n",
        "  \"sample\": {\n",
        "    \"greeting\": \"café\", // inline first\n",
        "    // above middle\n",
        "    \"size\": 20, // inline middle\n",
        "    \"enabled\": false, // inline last\n",
        "  },\n",
        "}\n",
    );
    let path_middle = temp.path().join("middle.json");
    fs::write(&path_middle, with_middle).unwrap();
    let app_middle = cx.new_app();
    app_middle.update(|cx| {
        init(cx);
        load(cx, path_middle.clone());
        register::<Sample>(cx);
        describe::<Sample>(cx);
    });
    let task = app_middle.update(|cx| reset_value(cx, "sample", "size"));
    assert_eq!(settle(&app_middle, task), WriteOutcome::Written);
    let after_middle = fs::read_to_string(&path_middle).unwrap();
    for comment in [
        "// keep other",
        "// inline first",
        "// above middle",
        "// inline middle",
        "// inline last",
    ] {
        assert!(
            after_middle.contains(comment),
            "comment {comment:?} lost after removing middle key:\n{after_middle}"
        );
    }
    assert!(after_middle.contains("\"other\": { \"keep\": [1,  2] }, // keep other"));
    let parsed_middle = yard_settings::edit::parse_object(after_middle.as_bytes()).unwrap();
    assert_eq!(
        Value::Object(parsed_middle),
        json!({
            "other": { "keep": [1, 2] },
            "sample": { "greeting": "café", "enabled": false }
        })
    );

    // Remove last key WITH trailing comma.
    let task = app.update(|cx| reset_value(cx, "sample", "enabled"));
    assert_eq!(settle(&app, task), WriteOutcome::Written);
    let after_last_trailing = fs::read_to_string(&path_trailing).unwrap();
    for comment in [
        "// keep other",
        "// inline middle",
        "// above last",
        "// inline last",
    ] {
        assert!(
            after_last_trailing.contains(comment),
            "comment {comment:?} lost after removing last key with trailing comma:\n{after_last_trailing}"
        );
    }
    let parsed_last_trailing =
        yard_settings::edit::parse_object(after_last_trailing.as_bytes()).unwrap();
    assert_eq!(
        Value::Object(parsed_last_trailing),
        json!({
            "other": { "keep": [1, 2] },
            "sample": { "size": 20 }
        })
    );

    // Remove last remaining key so the section becomes empty and is removed entirely.
    let task = app.update(|cx| reset_value(cx, "sample", "size"));
    assert_eq!(settle(&app, task), WriteOutcome::Written);
    let after_empty = fs::read_to_string(&path_trailing).unwrap();
    assert!(after_empty.contains("// keep other"));
    assert!(after_empty.contains("\"other\": { \"keep\": [1,  2] }, // keep other"));
    let parsed_empty = yard_settings::edit::parse_object(after_empty.as_bytes()).unwrap();
    assert_eq!(
        Value::Object(parsed_empty),
        json!({ "other": { "keep": [1, 2] } })
    );
    app.read(|cx| assert_eq!(get::<Sample>(cx), &Sample::default()));

    // Case 2: last key WITHOUT trailing comma, with comments on line above and same line.
    let without_trailing = concat!(
        "{\n",
        "  \"other\": 1, // keep other\n",
        "  \"sample\": {\n",
        "    \"greeting\": \"hi\", // keep greeting\n",
        "    // above last without comma\n",
        "    \"size\": 20 // inline last without comma\n",
        "  }\n",
        "}\n",
    );
    let path_no_comma = temp.path().join("no_comma.json");
    fs::write(&path_no_comma, without_trailing).unwrap();
    let app_no_comma = cx.new_app();
    app_no_comma.update(|cx| {
        init(cx);
        load(cx, path_no_comma.clone());
        register::<Sample>(cx);
        describe::<Sample>(cx);
    });
    let task = app_no_comma.update(|cx| reset_value(cx, "sample", "size"));
    assert_eq!(settle(&app_no_comma, task), WriteOutcome::Written);
    let after_no_comma = fs::read_to_string(&path_no_comma).unwrap();
    for comment in [
        "// keep other",
        "// keep greeting",
        "// above last without comma",
        "// inline last without comma",
    ] {
        assert!(
            after_no_comma.contains(comment),
            "comment {comment:?} lost after removing last key without trailing comma:\n{after_no_comma}"
        );
    }
    let parsed_no_comma = yard_settings::edit::parse_object(after_no_comma.as_bytes()).unwrap();
    assert_eq!(
        Value::Object(parsed_no_comma),
        json!({
            "other": 1,
            "sample": { "greeting": "hi" }
        })
    );

    // Case 3: repair_value removes only the invalid key and preserves comments.
    let repair_raw = concat!(
        "{\n",
        "  \"other\": { \"keep\": [1,  2] }, // keep other\n",
        "  \"sample\": {\n",
        "    \"greeting\": \"café\", // keep valid\n",
        "    // above invalid\n",
        "    \"size\": \"bad\", // inline invalid\n",
        "  },\n",
        "}\n",
    );
    let path_repair = temp.path().join("repair.json");
    fs::write(&path_repair, repair_raw).unwrap();
    let app_repair = cx.new_app();
    app_repair.update(|cx| {
        init(cx);
        load(cx, path_repair.clone());
        register::<Sample>(cx);
        describe::<Sample>(cx);
    });
    let (outcome, _logs, spans) = capture_logs(|| {
        let task = app_repair.update(|cx| repair_value(cx, "sample", Some("size")));
        settle(&app_repair, task)
    });
    assert_eq!(outcome, WriteOutcome::Written);
    assert_expected_spans(&spans);
    let after_repair = fs::read_to_string(&path_repair).unwrap();
    for comment in [
        "// keep other",
        "// keep valid",
        "// above invalid",
        "// inline invalid",
    ] {
        assert!(
            after_repair.contains(comment),
            "comment {comment:?} lost after repair_value:\n{after_repair}"
        );
    }
    assert!(after_repair.contains("\"other\": { \"keep\": [1,  2] }, // keep other"));
    let parsed_repair = yard_settings::edit::parse_object(after_repair.as_bytes()).unwrap();
    assert_eq!(
        Value::Object(parsed_repair),
        json!({
            "other": { "keep": [1, 2] },
            "sample": { "greeting": "café" }
        })
    );
}

#[gpui::test]
fn adding_a_field_or_section_keeps_existing_comments_and_trailing_commas(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();

    // Adding a field to an existing 4-space-indented section keeps comments, trailing commas, and 4-space indent.
    let existing_section = concat!(
        "// file header\n",
        "{\n",
        "    \"sample\": {\n",
        "        // existing field\n",
        "        \"size\": 20, /* trailing comma stays */\n",
        "    },\n",
        "    \"other\": {\n",
        "        \"keep\": true, // untouched\n",
        "    },\n",
        "}\n",
    );
    let path_field = temp.path().join("add_field.json");
    fs::write(&path_field, existing_section).unwrap();
    let app_field = cx.new_app();
    app_field.update(|cx| {
        init(cx);
        load(cx, path_field.clone());
        register::<Sample>(cx);
        describe::<Sample>(cx);
    });
    let task = app_field.update(|cx| write_value(cx, "sample", "enabled", json!(false)));
    assert_eq!(settle(&app_field, task), WriteOutcome::Written);
    let after_field = fs::read_to_string(&path_field).unwrap();
    for snippet in [
        "// file header",
        "// existing field",
        "\"size\": 20, /* trailing comma stays */",
        "\"keep\": true, // untouched",
        "        \"enabled\": false",
    ] {
        assert!(
            after_field.contains(snippet),
            "expected {snippet:?} in:\n{after_field}"
        );
    }
    let parsed_field = yard_settings::edit::parse_object(after_field.as_bytes()).unwrap();
    assert_eq!(
        Value::Object(parsed_field),
        json!({
            "sample": { "size": 20, "enabled": false },
            "other": { "keep": true }
        })
    );

    // Adding a brand-new section to a 4-space-indented file keeps comments, trailing commas, and 4-space indent.
    let no_section = concat!(
        "// header\n",
        "{\n",
        "    \"other\": {\n",
        "        \"keep\": true, // untouched\n",
        "    },\n",
        "}\n",
    );
    let path_section = temp.path().join("add_section.json");
    fs::write(&path_section, no_section).unwrap();
    let app_section = cx.new_app();
    app_section.update(|cx| {
        init(cx);
        load(cx, path_section.clone());
        register::<Sample>(cx);
        describe::<Sample>(cx);
    });
    let task = app_section.update(|cx| write_value(cx, "sample", "size", json!(25)));
    assert_eq!(settle(&app_section, task), WriteOutcome::Written);
    let after_section = fs::read_to_string(&path_section).unwrap();
    for snippet in [
        "// header",
        "\"keep\": true, // untouched",
        "    \"sample\": {",
        "        \"size\": 25",
    ] {
        assert!(
            after_section.contains(snippet),
            "expected {snippet:?} in:\n{after_section}"
        );
    }
    let parsed_section = yard_settings::edit::parse_object(after_section.as_bytes()).unwrap();
    assert_eq!(
        Value::Object(parsed_section),
        json!({
            "other": { "keep": true },
            "sample": { "size": 25 }
        })
    );
}

#[gpui::test]
fn creating_a_new_file_writes_two_space_json_with_trailing_newline(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    assert!(!path.exists());
    load_sample(cx, &path);

    let task = cx.update(|cx| write_value(cx, "sample", "size", json!(22)));
    let outcome = settle(cx, task);
    assert_eq!(outcome, WriteOutcome::Written);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "{\n  \"sample\": {\n    \"size\": 22\n  }\n}\n"
    );
}

#[gpui::test]
fn duplicate_keys_with_comments_are_still_refused(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();
    let secret_value = "SECRET_DUP_VALUE_8a4c";
    let secret_comment = "SECRET_DUP_COMMENT_9f1e";

    let cases: [(&str, String); 3] = [
        (
            "duplicate_section_repair",
            format!(
                "{{\n  // {secret_comment}\n  \"sample\": {{ \"size\": 1 }},\n  /* between */\n  \"sample\": {{ \"greeting\": \"{secret_value}\" }},\n}}\n"
            ),
        ),
        (
            "duplicate_section_write",
            format!(
                "{{\n  \"sample\": {{ \"greeting\": \"first\" }}, // {secret_comment}\n  \"sample\": {{ \"greeting\": \"{secret_value}\" }},\n}}\n"
            ),
        ),
        (
            "duplicate_field_inside_section",
            format!(
                "{{\n  \"sample\": {{\n    \"greeting\": \"first\", // {secret_comment}\n    /* second copy */\n    \"greeting\": \"{secret_value}\",\n  }},\n}}\n"
            ),
        ),
    ];

    for (name, raw) in cases {
        let path = temp.path().join(format!("{name}.json"));
        fs::write(&path, &raw).unwrap();

        let err = yard_settings::edit::parse_object(raw.as_bytes())
            .expect_err("duplicate keys with comments must be refused by parse_object");
        let err_text = format!("{err}\n{err:?}");
        assert!(
            !err_text.contains(secret_value) && !err_text.contains(secret_comment),
            "{name}: parse_object error leaked value or comment text: {err_text}"
        );

        let app = cx.new_app();
        let (outcomes, logs, spans) = capture_logs(|| {
            let (w, r, p) = app.update(|cx| {
                init(cx);
                load(cx, path.clone());
                register::<Sample>(cx);
                describe::<Sample>(cx);
                let w = write_value(cx, "sample", "greeting", json!("replacement"));
                let r = reset_value(cx, "sample", "greeting");
                let p = repair_value(cx, "sample", None);
                (w, r, p)
            });
            (settle(&app, w), settle(&app, r), settle(&app, p))
        });
        assert_expected_spans(&spans);
        assert!(
            matches!(outcomes.0, WriteOutcome::Refused(_))
                && matches!(outcomes.1, WriteOutcome::Refused(_))
                && matches!(outcomes.2, WriteOutcome::Refused(_)),
            "{name}: expected all operations refused, got {outcomes:?}"
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            raw,
            "{name}: refusal must leave file unchanged"
        );
        let combined = format!("{outcomes:?}\n{logs}");
        assert!(
            !combined.contains(secret_value) && !combined.contains(secret_comment),
            "{name}: leaked value or comment text in logs/outcomes:\n{combined}"
        );
    }
}

#[test]
fn parse_errors_report_line_and_column() {
    let secret_comment = "SECRET_SYNTAX_COMMENT_2b7d";
    let secret_value = "SECRET_SYNTAX_VALUE_4e9a";

    // Syntax error on line 3, column 15 (1-based).
    let malformed = format!("{{\n  // {secret_comment}\n  \"greeting\": ,\"{secret_value}\"\n}}\n");
    let err = yard_settings::edit::parse_object(malformed.as_bytes())
        .expect_err("malformed JSONC must fail");
    assert_eq!(err.line(), Some(3));
    assert_eq!(err.column(), Some(15));
    let rendered = format!("{err}\n{err:?}");
    assert!(
        !rendered.contains(secret_comment) && !rendered.contains(secret_value),
        "ParseError leaked file text: {rendered}"
    );

    // Syntax error after a multibyte comment on line 1.
    let after_utf8 = "{\n  /* café Tiếng Việt */\n  \"size\": @\n}\n";
    let err = yard_settings::edit::parse_object(after_utf8.as_bytes())
        .expect_err("unexpected token must fail");
    assert_eq!(err.line(), Some(3));
    assert_eq!(err.column(), Some(11));

    // Non-object roots are rejected without leaking values.
    let secret_root = "SECRET_ROOT_TEXT_6c3f";
    for raw in [
        "[1, 2]".to_owned(),
        format!("\"{secret_root}\""),
        "42".to_owned(),
        "null".to_owned(),
        "true".to_owned(),
    ] {
        let err = yard_settings::edit::parse_object(raw.as_bytes())
            .expect_err("non-object root must fail");
        let rendered = format!("{err}\n{err:?}");
        assert!(
            !rendered.contains(secret_root),
            "ParseError leaked root value: {rendered}"
        );
    }

    // Invalid UTF-8 is rejected.
    yard_settings::edit::parse_object(b"{\"greeting\": \"\xff\"}")
        .expect_err("invalid UTF-8 must fail");
}

#[cfg(unix)]
#[gpui::test]
fn a_symlinked_settings_file_is_edited_in_place_through_the_link(cx: &mut TestAppContext) {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let _guard = test_lock();
    let temp = TempDir::new();
    let real_dir = temp.path().join("real");
    fs::create_dir(&real_dir).unwrap();
    let target = real_dir.join("user.json");
    let link = temp.path().join("settings.json");

    let before = concat!(
        "// symlinked settings: café\n",
        "{\n",
        "  \"sample\": {\n",
        "    \"size\": 14, /* edit in place */\n",
        "  },\n",
        "  \"other\" : { \"keep\": true, }, // untouched\n",
        "}\n",
    );
    fs::write(&target, before).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
    symlink("real/user.json", &link).unwrap();

    load_sample(cx, &link);

    let task = cx.update(|cx| write_value(cx, "sample", "size", json!(99)));
    let outcome = settle(cx, task);
    assert_eq!(outcome, WriteOutcome::Written);
    assert!(link.is_symlink());
    assert_eq!(fs::read_link(&link).unwrap(), Path::new("real/user.json"));
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        before.replacen("14", "99", 1)
    );
    for dir in [temp.path(), real_dir.as_path()] {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            assert_ne!(path.extension(), Some("tmp".as_ref()), "{path:?}");
        }
    }

    let task = cx.update(|cx| reset_value(cx, "sample", "size"));
    let reset_outcome = settle(cx, task);
    assert_eq!(reset_outcome, WriteOutcome::Written);
    assert!(link.is_symlink());
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let after_reset = fs::read_to_string(&target).unwrap();
    assert!(after_reset.contains("// symlinked settings: café"));
    assert!(after_reset.contains("/* edit in place */"));
    assert!(after_reset.contains("\"other\" : { \"keep\": true, }, // untouched"));
    cx.read(|cx| assert_eq!(get::<Sample>(cx).size, 14));
}

fn assert_no_whitespace_only_lines(text: &str, context: &str) {
    for (index, line) in text.lines().enumerate() {
        assert!(
            !line.bytes().all(|b| matches!(b, b' ' | b'\t')),
            "{context}: line {} is empty or whitespace-only ({line:?}) in:\n{text:?}",
            index + 1,
        );
    }
}

fn assert_crlf_everywhere(text: &str, context: &str) {
    let bytes = text.as_bytes();
    for (index, &byte) in bytes.iter().enumerate() {
        if byte == b'\n' {
            assert!(
                index > 0 && bytes[index - 1] == b'\r',
                "{context}: found bare LF at byte {index} in:\n{text:?}"
            );
        } else if byte == b'\r' {
            assert!(
                bytes.get(index + 1) == Some(&b'\n'),
                "{context}: found bare CR at byte {index} in:\n{text:?}"
            );
        }
    }
}

fn reset_fixture(cx: &mut TestAppContext, path: &Path, input: &str, field: &str) -> String {
    fs::write(path, input.as_bytes()).unwrap();
    let app = cx.new_app();
    app.update(|cx| {
        init(cx);
        load(cx, path.to_owned());
        register::<Sample>(cx);
        describe::<Sample>(cx);
    });
    let task = app.update(|cx| reset_value(cx, "sample", field));
    assert_eq!(settle(&app, task), WriteOutcome::Written);
    fs::read_to_string(path).unwrap()
}

#[gpui::test]
fn resetting_a_field_removes_its_entire_line_in_all_positions(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();

    // Representative exact outputs for LF (middle, first, last without trailing comma)
    // and CRLF (middle with tab indentation).
    let exact_cases = [
        (
            "lf_middle",
            "{\n  \"sample\": {\n    \"greeting\": \"café\",\n    \"size\": 20,\n    \"enabled\": false\n  }\n}\n",
            "size",
            "{\n  \"sample\": {\n    \"greeting\": \"café\",\n    \"enabled\": false\n  }\n}\n",
        ),
        (
            "lf_first_with_trailing",
            "{\n  \"sample\": {\n    \"greeting\": \"café\",\n    \"size\": 20,\n    \"enabled\": false,\n  }\n}\n",
            "greeting",
            "{\n  \"sample\": {\n    \"size\": 20,\n    \"enabled\": false,\n  }\n}\n",
        ),
        (
            "lf_last_without_trailing",
            "{\n  \"sample\": {\n    \"greeting\": \"café\",\n    \"size\": 20,\n    \"enabled\": false\n  }\n}\n",
            "enabled",
            "{\n  \"sample\": {\n    \"greeting\": \"café\",\n    \"size\": 20\n  }\n}\n",
        ),
        (
            "crlf_middle_tabs",
            "{\r\n\t\"sample\": {\r\n\t\t\"greeting\": \"café\",\r\n\t\t\"size\": 20,\r\n\t\t\"enabled\": false,\r\n\t},\r\n}\r\n",
            "size",
            "{\r\n\t\"sample\": {\r\n\t\t\"greeting\": \"café\",\r\n\t\t\"enabled\": false,\r\n\t},\r\n}\r\n",
        ),
    ];
    for (name, input, field, expected) in exact_cases {
        let path = temp.path().join(format!("{name}.json"));
        let actual = reset_fixture(cx, &path, input, field);
        assert_eq!(actual, expected, "{name}");
        assert_no_whitespace_only_lines(&actual, name);
    }

    // Matrix: first, middle, and last x with/without trailing comma x LF/CRLF.
    for (eol_name, eol) in [("lf", "\n"), ("crlf", "\r\n")] {
        for trailing in [false, true] {
            let final_comma = if trailing { "," } else { "" };
            let input = format!(
                "{{{eol}  \"sample\": {{{eol}    \"greeting\": \"café\",{eol}    \"size\": 20,{eol}    \"enabled\": false{final_comma}{eol}  }}{eol}}}{eol}"
            );
            for (position, field, expected_sample) in [
                ("first", "greeting", json!({ "size": 20, "enabled": false })),
                (
                    "middle",
                    "size",
                    json!({ "greeting": "café", "enabled": false }),
                ),
                ("last", "enabled", json!({ "greeting": "café", "size": 20 })),
            ] {
                let name = format!("{eol_name}_{position}_trailing_{trailing}");
                let path = temp.path().join(format!("{name}.json"));
                let actual = reset_fixture(cx, &path, &input, field);
                assert_no_whitespace_only_lines(&actual, &name);
                if eol == "\r\n" {
                    assert_crlf_everywhere(&actual, &name);
                } else {
                    assert!(
                        !actual.contains('\r'),
                        "{name}: unexpected CR in {actual:?}"
                    );
                }
                let parsed = yard_settings::edit::parse_object(actual.as_bytes()).unwrap();
                assert_eq!(
                    Value::Object(parsed),
                    json!({ "sample": expected_sample }),
                    "{name}"
                );
            }
        }
    }
}

#[gpui::test]
fn resetting_a_field_preserves_neighbouring_and_inline_comments(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();

    // Comments directly above and below a removed field without an inline comment stay byte for byte,
    // and the removed field's line disappears completely (both LF and CRLF).
    for (eol_name, eol) in [("lf", "\n"), ("crlf", "\r\n")] {
        let input = format!(
            "{{{eol}  \"sample\": {{{eol}    \"greeting\": \"café\", // keep greeting{eol}    // above size{eol}    \"size\": 20,{eol}    // below size{eol}    \"enabled\": false // keep enabled{eol}  }}{eol}}}{eol}"
        );
        let expected = format!(
            "{{{eol}  \"sample\": {{{eol}    \"greeting\": \"café\", // keep greeting{eol}    // above size{eol}    // below size{eol}    \"enabled\": false // keep enabled{eol}  }}{eol}}}{eol}"
        );
        let name = format!("comments_around_{eol_name}");
        let path = temp.path().join(format!("{name}.json"));
        let actual = reset_fixture(cx, &path, &input, "size");
        assert_eq!(actual, expected, "{name}");
        assert_no_whitespace_only_lines(&actual, &name);
        if eol == "\r\n" {
            assert_crlf_everywhere(&actual, &name);
        }
    }

    // Inline comment on the removed field's own line stays on its own line without trailing spaces,
    // while neighbouring lines and the comment above stay byte for byte.
    for (name, field, inline_comment, expected_sample) in [
        (
            "inline_middle",
            "size",
            "// inline size",
            json!({ "greeting": "café", "enabled": false }),
        ),
        (
            "inline_last_no_comma",
            "enabled",
            "// inline last",
            json!({ "greeting": "café", "size": 20 }),
        ),
    ] {
        let input = concat!(
            "{\n",
            "  \"sample\": {\n",
            "    \"greeting\": \"café\", // keep greeting\n",
            "    // above size\n",
            "    \"size\": 20, // inline size\n",
            "    \"enabled\": false // inline last\n",
            "  }\n",
            "}\n",
        );
        let path = temp.path().join(format!("{name}.json"));
        let actual = reset_fixture(cx, &path, input, field);
        assert_no_whitespace_only_lines(&actual, name);
        assert!(
            actual.contains("    \"greeting\": \"café\", // keep greeting\n"),
            "{name}: neighbouring line changed:\n{actual:?}"
        );
        assert!(
            actual.contains("    // above size\n"),
            "{name}: comment above changed:\n{actual:?}"
        );
        let comment_line = actual
            .lines()
            .find(|line| line.contains(inline_comment))
            .unwrap_or_else(|| {
                panic!("{name}: inline comment {inline_comment:?} lost:\n{actual:?}")
            });
        assert_eq!(comment_line, format!("    {inline_comment}"), "{name}");
        assert!(
            !comment_line.ends_with([' ', '\t']),
            "{name}: comment line has trailing whitespace: {comment_line:?}"
        );
        let parsed = yard_settings::edit::parse_object(actual.as_bytes()).unwrap();
        assert_eq!(
            Value::Object(parsed),
            json!({ "sample": expected_sample }),
            "{name}"
        );
    }
}

#[gpui::test]
fn resetting_a_field_in_a_one_line_object_keeps_braces_and_siblings(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();

    for (name, input, field, expected, expected_sample) in [
        (
            "one_line_first",
            "{\"sample\": {\"greeting\": \"café\", \"size\": 20}}\n",
            "greeting",
            "{\"sample\": { \"size\": 20}}\n",
            json!({ "size": 20 }),
        ),
        (
            "one_line_last",
            "{\"sample\": {\"greeting\": \"café\", \"size\": 20}}\n",
            "size",
            "{\"sample\": {\"greeting\": \"café\" }}\n",
            json!({ "greeting": "café" }),
        ),
        (
            "one_line_middle",
            "{\"sample\": {\"greeting\": \"café\", \"size\": 20, \"enabled\": false}}\n",
            "size",
            "{\"sample\": {\"greeting\": \"café\",  \"enabled\": false}}\n",
            json!({ "greeting": "café", "enabled": false }),
        ),
    ] {
        let path = temp.path().join(format!("{name}.json"));
        let actual = reset_fixture(cx, &path, input, field);
        assert_eq!(actual, expected, "{name}");
        assert_eq!(actual.lines().count(), 1, "{name}: must stay on one line");
        let parsed = yard_settings::edit::parse_object(actual.as_bytes()).unwrap();
        assert_eq!(
            Value::Object(parsed),
            json!({ "sample": expected_sample }),
            "{name}"
        );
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
