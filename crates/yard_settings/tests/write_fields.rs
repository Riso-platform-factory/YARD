use gpui::{Task, TestAppContext};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_settings::{
    PolicyRead, PolicySource, Settings, WriteOutcome, WriteRefusal, debug_write_count, get,
    hold_writes, init, load, load_policies, observe, register, watch, write_fields,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-write-fields-{}-{}-{nanos:x}",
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
        // Best-effort cleanup of the test temporary directory.
        fs::remove_dir_all(&self.0).ok();
    }
}

#[derive(serde::Deserialize, serde::Serialize, PartialEq, Debug)]
#[serde(default)]
struct Theme {
    mode: String,
    dark: String,
    light: String,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            mode: "system".into(),
            dark: "One Dark".into(),
            light: "One Light".into(),
        }
    }
}

impl Settings for Theme {
    const KEY: &'static str = "theme";

    fn validate(&self) -> Result<(), &'static str> {
        if !matches!(self.mode.as_str(), "system" | "dark" | "light") {
            return Err("invalid mode");
        }
        Ok(())
    }
}

struct ModePolicy;

impl PolicySource for ModePolicy {
    fn name(&self) -> &'static str {
        "test-mode-policy"
    }

    fn read(&self) -> PolicyRead {
        PolicyRead::Loaded(BTreeMap::from([("ThemeMode".to_owned(), json!("dark"))]))
    }
}

fn settle<T: 'static>(cx: &TestAppContext, task: Task<T>) -> T {
    let slot = Rc::new(RefCell::new(None));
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
fn write_fields_updates_multiple_fields_in_one_replacement_and_one_publication(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(
        &path,
        r#"{"b": 1, "theme": {"mode": "dark", "dark": "One Dark"}, "a": 2}"#,
    )
    .unwrap();

    let calls = Rc::new(Cell::new(0usize));
    let seen = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
    let _sub = cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Theme>(cx);
        let calls = calls.clone();
        let seen = seen.clone();
        let sub = observe::<Theme>(cx, move |cx| {
            calls.set(calls.get() + 1);
            let theme = get::<Theme>(cx);
            seen.borrow_mut()
                .push((theme.light.clone(), theme.mode.clone()));
        });
        watch(cx);
        sub
    });
    let writes_before = cx.read(debug_write_count);

    let task = cx.update(|cx| {
        write_fields::<Theme>(
            cx,
            &[
                ("light", json!("Solarized Light")),
                ("mode", json!("light")),
            ],
        )
    });
    assert_eq!(settle(cx, task), WriteOutcome::Written);

    assert_eq!(cx.read(debug_write_count), writes_before + 1);
    assert_eq!(calls.get(), 1, "must publish once");
    assert_eq!(
        *seen.borrow(),
        vec![("Solarized Light".to_owned(), "light".to_owned())],
        "observer must never see the new name with the old mode"
    );

    let parsed: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        parsed,
        json!({
            "b": 1,
            "theme": {
                "mode": "light",
                "dark": "One Dark",
                "light": "Solarized Light"
            },
            "a": 2
        })
    );
    assert_eq!(
        parsed
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["b", "theme", "a"]
    );
    assert_eq!(
        parsed["theme"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["mode", "dark", "light"]
    );

    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(calls.get(), 1, "watcher must not re-publish the write");
}

#[gpui::test]
fn write_fields_preserves_comments_other_fields_and_symlink(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let initial = "{\n  // header comment\n  \"other\": true,\n  \"theme\": {\n    // mode comment\n    \"mode\": \"dark\",\n    \"dark\": \"One Dark\"\n  }\n}\n";
    let settings = temp.path().join("settings.json");

    #[cfg(unix)]
    let target = {
        let dir = temp.path().join("real");
        fs::create_dir(&dir).unwrap();
        let target = dir.join("user.json");
        fs::write(&target, initial).unwrap();
        std::os::unix::fs::symlink("real/user.json", &settings).unwrap();
        target
    };
    #[cfg(not(unix))]
    let target = {
        fs::write(&settings, initial).unwrap();
        settings.clone()
    };

    let task = cx.update(|cx| {
        init(cx);
        load(cx, settings.clone());
        register::<Theme>(cx);
        write_fields::<Theme>(
            cx,
            &[("light", json!("One Light")), ("mode", json!("light"))],
        )
    });
    assert_eq!(settle(cx, task), WriteOutcome::Written);

    #[cfg(unix)]
    assert!(settings.is_symlink(), "symlink must survive write_fields");
    let text = fs::read_to_string(&target).unwrap();
    assert!(text.contains("// header comment"), "{text}");
    assert!(text.contains("// mode comment"), "{text}");
    assert!(text.contains("\"other\": true"), "{text}");
    assert!(text.contains("\"dark\": \"One Dark\""), "{text}");
    assert!(text.contains("\"light\": \"One Light\""), "{text}");
    assert!(text.contains("\"mode\": \"light\""), "{text}");
}

#[gpui::test]
fn write_fields_empty_or_unchanged_writes_nothing(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"theme": {"mode": "dark", "dark": "One Dark"}}"#).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000))
        .unwrap();
    let before = fs::read(&path).unwrap();
    let before_mtime = fs::metadata(&path).unwrap().modified().unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Theme>(cx);
    });
    let writes_before = cx.read(debug_write_count);

    let empty = cx.update(|cx| write_fields::<Theme>(cx, &[]));
    assert_eq!(settle(cx, empty), WriteOutcome::Unchanged);
    assert_eq!(cx.read(debug_write_count), writes_before);
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(
        fs::metadata(&path).unwrap().modified().unwrap(),
        before_mtime
    );

    let same = cx.update(|cx| {
        write_fields::<Theme>(cx, &[("dark", json!("One Dark")), ("mode", json!("dark"))])
    });
    assert_eq!(settle(cx, same), WriteOutcome::Unchanged);
    assert_eq!(cx.read(debug_write_count), writes_before);
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(
        fs::metadata(&path).unwrap().modified().unwrap(),
        before_mtime
    );
}

#[gpui::test]
fn write_fields_refuses_all_when_any_field_cannot_be_written(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let initial = br#"{"theme": {"mode": "dark", "dark": "One Dark"}}"#;

    // Managed second field: neither `light` nor `mode` is written.
    let managed_path = temp.path().join("managed.json");
    fs::write(&managed_path, initial).unwrap();
    cx.update(|cx| {
        init(cx);
        load(cx, managed_path.clone());
        load_policies(cx, &ModePolicy);
        register::<Theme>(cx);
    });
    let writes_before = cx.read(debug_write_count);
    let task = cx.update(|cx| {
        write_fields::<Theme>(
            cx,
            &[("light", json!("One Light")), ("mode", json!("light"))],
        )
    });
    assert_eq!(
        settle(cx, task),
        WriteOutcome::Refused(WriteRefusal::Managed)
    );
    assert_eq!(fs::read(&managed_path).unwrap(), initial);
    assert_eq!(cx.read(debug_write_count), writes_before);

    // Managed first field: neither `mode` nor `light` is written.
    let task = cx.update(|cx| {
        write_fields::<Theme>(
            cx,
            &[("mode", json!("light")), ("light", json!("One Light"))],
        )
    });
    assert_eq!(
        settle(cx, task),
        WriteOutcome::Refused(WriteRefusal::Managed)
    );
    assert_eq!(fs::read(&managed_path).unwrap(), initial);
    assert_eq!(cx.read(debug_write_count), writes_before);

    // Validation failure, type mismatch, unknown field, malformed file, non-object section.
    let plain_app = cx.new_app();
    let path = temp.path().join("plain.json");
    fs::write(&path, initial).unwrap();
    plain_app.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Theme>(cx);
    });

    for (fields, expected) in [
        (
            vec![("light", json!("One Light")), ("mode", json!("sepia"))],
            WriteRefusal::Invalid("invalid mode"),
        ),
        (
            vec![("mode", json!("light")), ("light", json!(42))],
            WriteRefusal::InvalidValue,
        ),
        (
            vec![("light", json!("One Light")), ("nope", json!("x"))],
            WriteRefusal::UnknownField,
        ),
        (
            vec![("nope", json!("x")), ("mode", json!("light"))],
            WriteRefusal::UnknownField,
        ),
    ] {
        let task = plain_app.update(|cx| write_fields::<Theme>(cx, &fields));
        assert_eq!(
            settle(&plain_app, task),
            WriteOutcome::Refused(expected),
            "fields: {fields:?}"
        );
        assert_eq!(fs::read(&path).unwrap(), initial);
    }

    let broken = b"{ not json";
    fs::write(&path, broken).unwrap();
    let task = plain_app.update(|cx| {
        write_fields::<Theme>(
            cx,
            &[("light", json!("One Light")), ("mode", json!("light"))],
        )
    });
    assert_eq!(
        settle(&plain_app, task),
        WriteOutcome::Refused(WriteRefusal::UnreadableFile)
    );
    assert_eq!(fs::read(&path).unwrap(), broken);

    let non_object = br#"{"theme": 42}"#;
    fs::write(&path, non_object).unwrap();
    let task = plain_app.update(|cx| {
        write_fields::<Theme>(
            cx,
            &[("light", json!("One Light")), ("mode", json!("light"))],
        )
    });
    assert_eq!(
        settle(&plain_app, task),
        WriteOutcome::Refused(WriteRefusal::NonObjectSection)
    );
    assert_eq!(fs::read(&path).unwrap(), non_object);
}

#[gpui::test]
fn write_fields_runs_off_ui_thread_and_flushes_on_quit(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"theme": {"mode": "dark"}}"#).unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Theme>(cx);
    });
    let gate = cx.update(hold_writes).expect("write gate");
    let task = cx.update(|cx| {
        write_fields::<Theme>(
            cx,
            &[("light", json!("One Light")), ("mode", json!("light"))],
        )
    });
    drop(task);
    cx.run_until_parked();
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap()["theme"]["mode"],
        "dark"
    );
    cx.update(|cx| gate.release(cx));
    cx.run_until_parked();
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap(),
        json!({"theme": {"mode": "light", "light": "One Light"}})
    );

    let dropped = cx.update(|cx| {
        write_fields::<Theme>(
            cx,
            &[("dark", json!("One Evening")), ("mode", json!("dark"))],
        )
    });
    drop(dropped);
    cx.quit();
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap(),
        json!({"theme": {"mode": "dark", "light": "One Light", "dark": "One Evening"}})
    );
}

#[gpui::test]
fn write_fields_handles_one_field_unchanged_and_one_changed(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"theme": {"mode": "dark", "dark": "One Dark"}}"#).unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Theme>(cx);
    });
    let task = cx.update(|cx| {
        write_fields::<Theme>(cx, &[("dark", json!("One Dark")), ("mode", json!("light"))])
    });
    assert_eq!(settle(cx, task), WriteOutcome::Written);
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap(),
        json!({"theme": {"mode": "light", "dark": "One Dark"}})
    );
}
