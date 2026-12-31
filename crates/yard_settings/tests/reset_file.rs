use gpui::TestAppContext;
use serde_json::{Map, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
#[cfg(unix)]
use yard_settings::WriteRefusal;
use yard_settings::{
    FileResetOutcome, Settings, file_problem, get, init, load, register, reset_file,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-reset-file-{}-{}-{nanos:x}",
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
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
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

fn assert_empty_object(bytes: &[u8]) {
    let value: Value = serde_json::from_slice(bytes).expect("reset file parses as JSON");
    assert_eq!(value, Value::Object(Map::new()));
}

#[gpui::test]
fn reset_file_backs_up_broken_bytes_writes_empty_object_and_clears_problem(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let broken = b"{ not valid json\n";
    fs::write(&path, broken).unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
    });
    cx.read(|cx| assert!(file_problem(cx).is_some()));

    let task = cx.update(reset_file);
    let outcome = settle(cx, task);
    assert_eq!(
        outcome,
        FileResetOutcome::Reset {
            backup: "settings.json.bak".into(),
        }
    );
    assert_eq!(
        fs::read(temp.path().join("settings.json.bak")).unwrap(),
        broken
    );
    assert_empty_object(&fs::read(&path).unwrap());
    cx.read(|cx| {
        assert_eq!(file_problem(cx), None);
        assert_eq!(get::<Sample>(cx), &Sample::default());
    });
}

#[gpui::test]
fn reset_file_names_backup_from_configured_file_name(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("prefs.json");
    let broken = b"[1, 2, 3]";
    fs::write(&path, broken).unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
    });

    let task = cx.update(reset_file);
    let outcome = settle(cx, task);
    assert_eq!(
        outcome,
        FileResetOutcome::Reset {
            backup: "prefs.json.bak".into(),
        }
    );
    assert_eq!(
        fs::read(temp.path().join("prefs.json.bak")).unwrap(),
        broken
    );
    assert_empty_object(&fs::read(&path).unwrap());
    cx.read(|cx| assert_eq!(file_problem(cx), None));
}

#[gpui::test]
fn repeated_resets_never_overwrite_existing_backups(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let handmade = b"user backup kept untouched";
    fs::write(temp.path().join("settings.json.bak"), handmade).unwrap();

    let first_broken = b"{ first broken";
    fs::write(&path, first_broken).unwrap();
    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
    });

    let task = cx.update(reset_file);
    assert_eq!(
        settle(cx, task),
        FileResetOutcome::Reset {
            backup: "settings.json.bak.2".into(),
        }
    );
    assert_eq!(
        fs::read(temp.path().join("settings.json.bak")).unwrap(),
        handmade
    );
    assert_eq!(
        fs::read(temp.path().join("settings.json.bak.2")).unwrap(),
        first_broken
    );

    let second_broken = b"{ second broken";
    fs::write(&path, second_broken).unwrap();
    let task = cx.update(reset_file);
    assert_eq!(
        settle(cx, task),
        FileResetOutcome::Reset {
            backup: "settings.json.bak.3".into(),
        }
    );
    assert_eq!(
        fs::read(temp.path().join("settings.json.bak")).unwrap(),
        handmade
    );
    assert_eq!(
        fs::read(temp.path().join("settings.json.bak.2")).unwrap(),
        first_broken
    );
    assert_eq!(
        fs::read(temp.path().join("settings.json.bak.3")).unwrap(),
        second_broken
    );
    assert_empty_object(&fs::read(&path).unwrap());
}

#[gpui::test]
fn reset_file_is_unchanged_when_fixed_on_disk_or_missing(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(&path, b"{ broken").unwrap();
    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
    });

    // Fixed on disk before reset_file runs, with no watcher tick in between.
    let valid = b"{\n  \"sample\": { \"greeting\": \"fixed\", \"size\": 7 }\n}\n";
    fs::write(&path, valid).unwrap();
    let task = cx.update(reset_file);
    assert_eq!(settle(cx, task), FileResetOutcome::Unchanged);
    assert_eq!(fs::read(&path).unwrap(), valid);
    assert!(!temp.path().join("settings.json.bak").exists());

    // Missing file also returns Unchanged and creates nothing.
    let missing_app = cx.new_app();
    let missing = temp.path().join("missing.json");
    missing_app.update(|cx| {
        init(cx);
        load(cx, missing.clone());
        register::<Sample>(cx);
    });
    let task = missing_app.update(reset_file);
    assert_eq!(settle(&missing_app, task), FileResetOutcome::Unchanged);
    assert!(!missing.exists());
    assert!(!temp.path().join("missing.json.bak").exists());
}

#[cfg(unix)]
#[gpui::test]
fn reset_file_follows_symlink_keeps_mode_and_places_backup_beside_configured_path(
    cx: &mut TestAppContext,
) {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let temp = TempDir::new();
    let config_dir = temp.path().join("config");
    let target_dir = temp.path().join("real");
    fs::create_dir(&config_dir).unwrap();
    fs::create_dir(&target_dir).unwrap();

    let configured = config_dir.join("settings.json");
    let target = target_dir.join("user.json");
    let broken = b"{ broken target";
    fs::write(&target, broken).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
    symlink(&target, &configured).unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, configured.clone());
        register::<Sample>(cx);
    });

    let task = cx.update(reset_file);
    assert_eq!(
        settle(cx, task),
        FileResetOutcome::Reset {
            backup: "settings.json.bak".into(),
        }
    );
    assert!(configured.is_symlink());
    assert_eq!(fs::read_link(&configured).unwrap(), target);
    assert_empty_object(&fs::read(&target).unwrap());
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::read(config_dir.join("settings.json.bak")).unwrap(),
        broken
    );
    assert!(!target_dir.join("settings.json.bak").exists());
    assert!(!target_dir.join("user.json.bak").exists());
}

#[cfg(unix)]
struct RestorePermissions {
    path: PathBuf,
    mode: u32,
}

#[cfg(unix)]
impl RestorePermissions {
    fn set(path: &Path, new_mode: u32, restore_mode: u32) -> Self {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(new_mode)).unwrap();
        Self {
            path: path.to_path_buf(),
            mode: restore_mode,
        }
    }
}

#[cfg(unix)]
impl Drop for RestorePermissions {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(self.mode));
    }
}

#[cfg(unix)]
#[gpui::test]
fn failed_target_replacement_frees_the_backup_name_for_retry(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let dir = temp.path().join("readonly");
    fs::create_dir(&dir).unwrap();
    let target = dir.join("user.json");
    let path = temp.path().join("settings.json");
    let backup = temp.path().join("settings.json.bak");
    fs::write(&target, b"{ broken").unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
    });

    let restore = RestorePermissions::set(&dir, 0o555, 0o700);
    let outcome = settle(cx, cx.update(reset_file));
    drop(restore);
    assert_eq!(
        outcome,
        FileResetOutcome::Refused(WriteRefusal::WriteFailed)
    );
    assert!(path.is_symlink());
    assert_eq!(fs::read(&target).unwrap(), b"{ broken");
    assert!(!backup.exists());
    assert_eq!(
        settle(cx, cx.update(reset_file)),
        FileResetOutcome::Reset {
            backup: "settings.json.bak".into()
        }
    );
    assert_eq!(fs::read(backup).unwrap(), b"{ broken");
}

#[cfg(unix)]
#[gpui::test]
fn reset_file_keeps_original_when_backup_cannot_be_created(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let dir = temp.path().join("readonly");
    fs::create_dir(&dir).unwrap();
    let path = dir.join("settings.json");
    let broken = b"{ broken and protected";
    fs::write(&path, broken).unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
    });

    let restore = RestorePermissions::set(&dir, 0o555, 0o700);
    let task = cx.update(reset_file);
    let outcome = settle(cx, task);
    drop(restore);

    assert_eq!(
        outcome,
        FileResetOutcome::Refused(WriteRefusal::WriteFailed)
    );
    assert_eq!(fs::read(&path).unwrap(), broken);
}
