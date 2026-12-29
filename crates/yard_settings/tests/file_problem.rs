use gpui::TestAppContext;
use serde_json::json;
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_settings::edit::ParseErrorKind;
use yard_settings::{
    FileProblem, Settings, SettingsFileProblem, WriteOutcome, WriteRefusal, describe, file_problem,
    get, init, load, register, reset, reset_value, watch, write, write_value,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-file-problem-{}-{}-{nanos:x}",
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

#[derive(
    Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize, schemars::JsonSchema,
)]
#[serde(default)]
struct Sample {
    greeting: String,
    size: u32,
}

impl Default for Sample {
    fn default() -> Self {
        Self {
            greeting: "hello".into(),
            size: 14,
        }
    }
}

impl Settings for Sample {
    const KEY: &'static str = "sample";
}

fn settle<T: 'static>(cx: &TestAppContext, task: gpui::Task<T>) -> T {
    let slot = Rc::new(std::cell::RefCell::new(None));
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
fn file_problem_is_none_before_load_and_for_valid_or_missing_files(cx: &mut TestAppContext) {
    cx.read(|cx| assert_eq!(file_problem(cx), None));

    cx.update(init);
    cx.read(|cx| assert_eq!(file_problem(cx), None));

    let temp = TempDir::new();
    let missing = temp.path().join("settings.json");
    cx.update(|cx| load(cx, missing));
    cx.read(|cx| assert_eq!(file_problem(cx), None));

    let valid_app = cx.new_app();
    let valid = temp.path().join("valid.json");
    fs::write(&valid, r#"{"sample": {"size": 20}}"#).unwrap();
    valid_app.update(|cx| {
        init(cx);
        load(cx, valid);
        register::<Sample>(cx);
    });
    valid_app.read(|cx| {
        assert_eq!(file_problem(cx), None);
        assert_eq!(get::<Sample>(cx).size, 20);
    });
}

#[gpui::test]
fn load_records_parse_error_kinds_and_positions(cx: &mut TestAppContext) {
    type Case = (
        &'static str,
        &'static [u8],
        ParseErrorKind,
        Option<usize>,
        Option<usize>,
    );
    let cases: [Case; 4] = [
        (
            "syntax.json",
            b"{\n  \"a\": ?\n}",
            ParseErrorKind::Syntax,
            Some(2),
            Some(8),
        ),
        (
            "array.json",
            b"\n  [1, 2]",
            ParseErrorKind::NonObject,
            Some(2),
            Some(3),
        ),
        (
            "duplicate.json",
            b"{\n  \"a\": 1,\n  \"a\": 2\n}",
            ParseErrorKind::DuplicateKey,
            Some(3),
            Some(3),
        ),
        (
            "utf8.json",
            b"\xff\xfe",
            ParseErrorKind::InvalidUtf8,
            None,
            None,
        ),
    ];

    let temp = TempDir::new();
    for (name, bytes, expected_kind, expected_line, expected_col) in cases {
        let app = cx.new_app();
        let path = temp.path().join(name);
        fs::write(&path, bytes).unwrap();
        app.update(|cx| {
            init(cx);
            load(cx, path);
        });
        app.read(|cx| match file_problem(cx) {
            Some(FileProblem::Parse(err)) => {
                assert_eq!(err.kind(), expected_kind, "{name}: {err:?}");
                assert_eq!(err.line(), expected_line, "{name}: {err:?}");
                assert_eq!(err.column(), expected_col, "{name}: {err:?}");
            }
            other => panic!("{name}: expected FileProblem::Parse, got {other:?}"),
        });
    }
}

#[gpui::test]
fn load_records_unreadable_when_path_cannot_be_read(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let dir_as_file = temp.path().join("settings.json");
    fs::create_dir(&dir_as_file).unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, dir_as_file);
    });
    cx.read(|cx| assert_eq!(file_problem(cx), Some(FileProblem::Unreadable)));
}

#[gpui::test]
fn watch_notifies_settings_file_problem_only_when_it_changes(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"sample": {"greeting": "initial", "size": 5}}"#).unwrap();

    let calls = Rc::new(Cell::new(0usize));
    let _sub = cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
        let calls = calls.clone();
        let sub = cx.observe_global::<SettingsFileProblem>(move |_| {
            calls.set(calls.get() + 1);
        });
        watch(cx);
        sub
    });

    cx.read(|cx| assert_eq!(file_problem(cx), None));
    assert_eq!(calls.get(), 0);

    // valid -> broken: observer runs once.
    let broken_line2 = "{\n  \"a\": ?\n}";
    fs::write(&path, broken_line2).unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(calls.get(), 1);
    cx.read(|cx| match file_problem(cx) {
        Some(FileProblem::Parse(err)) => {
            assert_eq!(err.kind(), ParseErrorKind::Syntax);
            assert_eq!((err.line(), err.column()), (Some(2), Some(8)));
        }
        other => panic!("expected Parse error, got {other:?}"),
    });

    // Same broken bytes checked again: observer does not run.
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(calls.get(), 1);

    // Changed bytes with the same error kind and position: observer does not run.
    fs::write(&path, "{\n  \"a\": #\n}").unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(calls.get(), 1);

    // Broken at another position: observer runs and reports the new line and column.
    fs::write(&path, "{\n  \"a\": 1,\n  \"b\": ?\n}").unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(calls.get(), 2);
    cx.read(|cx| match file_problem(cx) {
        Some(FileProblem::Parse(err)) => {
            assert_eq!(err.kind(), ParseErrorKind::Syntax);
            assert_eq!((err.line(), err.column()), (Some(3), Some(8)));
        }
        other => panic!("expected Parse error at line 3, got {other:?}"),
    });

    // broken -> valid: problem cleared, observer runs, values applied.
    fs::write(&path, r#"{"sample": {"greeting": "recovered", "size": 9}}"#).unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(calls.get(), 3);
    cx.read(|cx| {
        assert_eq!(file_problem(cx), None);
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                greeting: "recovered".into(),
                size: 9,
            }
        );
    });

    // valid -> broken -> missing: problem cleared, observer runs.
    fs::write(&path, broken_line2).unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(calls.get(), 4);
    cx.read(|cx| assert!(file_problem(cx).is_some()));

    fs::remove_file(&path).unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(calls.get(), 5);
    cx.read(|cx| {
        assert_eq!(file_problem(cx), None);
        assert_eq!(get::<Sample>(cx), &Sample::default());
    });
}

#[gpui::test]
fn writes_are_refused_with_unreadable_file_while_broken(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let broken = b"{ not json";
    fs::write(&path, broken).unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
        describe::<Sample>(cx);
    });

    let expected = WriteOutcome::Refused(WriteRefusal::UnreadableFile);
    let task = cx.update(|cx| write::<Sample>(cx, "size", json!(20)));
    assert_eq!(settle(cx, task), expected);
    let task = cx.update(|cx| reset::<Sample>(cx, "greeting"));
    assert_eq!(settle(cx, task), expected);
    let task = cx.update(|cx| write_value(cx, "sample", "size", json!(20)));
    assert_eq!(settle(cx, task), expected);
    let task = cx.update(|cx| reset_value(cx, "sample", "greeting"));
    assert_eq!(settle(cx, task), expected);

    assert_eq!(fs::read(&path).unwrap(), broken);
}
