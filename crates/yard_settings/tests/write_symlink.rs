#![cfg(unix)]

use gpui::TestAppContext;
use serde_json::json;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use yard_settings::{
    Settings, WriteOutcome, WriteRefusal, describe, get, init, load, register, reset_value, watch,
    write, write_value,
};

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct Sample {
    a: u32,
}

impl Settings for Sample {
    const KEY: &'static str = "x";
}

struct Files {
    dir: PathBuf,
    settings: PathBuf,
    target: PathBuf,
}

impl Files {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "yard-settings-links-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(dir.join("real")).unwrap();
        Self {
            settings: dir.join("settings.json"),
            target: dir.join("real/user.json"),
            dir,
        }
    }

    fn load(&self, cx: &mut TestAppContext) {
        cx.update(|cx| {
            init(cx);
            load(cx, self.settings.clone());
            register::<Sample>(cx);
            describe::<Sample>(cx);
        });
    }

    fn assert_target(&self, expected: serde_json::Value) {
        assert!(self.settings.is_symlink());
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&fs::read(&self.target).unwrap()).unwrap(),
            expected
        );
        assert_eq!(mode(&self.target), 0o600);
        for dir in [
            self.settings.parent().unwrap(),
            self.target.parent().unwrap(),
        ] {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                assert_ne!(path.extension(), Some("tmp".as_ref()), "{path:?}");
            }
        }
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn seed(path: &Path, mode: u32) {
    fs::write(path, br#"{"x":{"a":1},"other":7}"#).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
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
fn a_relative_link_survives_a_typed_write_and_the_watcher_follows_a_retarget(
    cx: &mut TestAppContext,
) {
    let files = Files::new();
    seed(&files.target, 0o600);
    symlink("real/user.json", &files.settings).unwrap();
    files.load(cx);
    let task = cx.update(|cx| {
        watch(cx);
        write::<Sample>(cx, "a", json!(2))
    });
    let _ = settle(cx, task);
    cx.read(|cx| assert_eq!(get::<Sample>(cx).a, 2));
    files.assert_target(json!({"x":{"a":2},"other":7}));
    assert_eq!(
        fs::read_link(&files.settings).unwrap(),
        Path::new("real/user.json")
    );
    cx.run_until_parked();
    seed(&files.dir.join("next.json"), 0o600);
    fs::remove_file(&files.settings).unwrap();
    symlink("next.json", &files.settings).unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.read(|cx| assert_eq!(get::<Sample>(cx).a, 1));
}

#[gpui::test]
fn an_absolute_link_survives_a_reset(cx: &mut TestAppContext) {
    let mut files = Files::new();
    let config = files.dir.join("config");
    fs::create_dir(&config).unwrap();
    files.settings = config.join("settings.json");
    seed(&files.target, 0o600);
    symlink(&files.target, &files.settings).unwrap();
    files.load(cx);
    // Only the target's directory can accept the temporary file.
    fs::set_permissions(&config, fs::Permissions::from_mode(0o555)).unwrap();
    let task = cx.update(|cx| reset_value(cx, "x", "a"));
    let outcome = settle(cx, task);
    fs::set_permissions(&config, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(outcome, WriteOutcome::Written);
    cx.read(|cx| assert_eq!(get::<Sample>(cx).a, 0));
    files.assert_target(json!({"other":7}));
    assert_eq!(fs::read_link(&files.settings).unwrap(), files.target);
}

#[gpui::test]
fn a_chain_of_links_resolves_to_the_final_file(cx: &mut TestAppContext) {
    let files = Files::new();
    seed(&files.target, 0o600);
    let middle = files.dir.join("real/middle");
    symlink("user.json", &middle).unwrap();
    symlink("real/middle", &files.settings).unwrap();
    files.load(cx);
    let task = cx.update(|cx| write_value(cx, "x", "a", json!(3)));
    assert_eq!(settle(cx, task), WriteOutcome::Written);
    files.assert_target(json!({"x":{"a":3},"other":7}));
    assert_eq!(fs::read_link(middle).unwrap(), Path::new("user.json"));
    assert_eq!(
        fs::read_link(&files.settings).unwrap(),
        Path::new("real/middle")
    );
}

#[gpui::test]
fn a_regular_file_keeps_its_mode_on_write_and_reset(cx: &mut TestAppContext) {
    let files = Files::new();
    seed(&files.settings, 0o600);
    files.load(cx);
    let task = cx.update(|cx| write_value(cx, "x", "a", json!(2)));
    assert_eq!(settle(cx, task), WriteOutcome::Written);
    assert_eq!(mode(&files.settings), 0o600);
    fs::set_permissions(&files.settings, fs::Permissions::from_mode(0o640)).unwrap();
    let task = cx.update(|cx| reset_value(cx, "x", "a"));
    assert_eq!(settle(cx, task), WriteOutcome::Written);
    assert_eq!(mode(&files.settings), 0o640);
}

#[gpui::test]
fn a_broken_link_refuses_both_reset_and_write(cx: &mut TestAppContext) {
    let files = Files::new();
    symlink("real/user.json", &files.settings).unwrap();
    files.load(cx);
    let failed = WriteOutcome::Refused(WriteRefusal::WriteFailed);
    let (reset_task, write_task) = cx.update(|cx| {
        (
            reset_value(cx, "x", "a"),
            write_value(cx, "x", "a", json!(2)),
        )
    });
    let reset = settle(cx, reset_task);
    let write = settle(cx, write_task);
    assert_eq!((reset, write), (failed, failed));
    cx.read(|cx| assert_eq!(get::<Sample>(cx).a, 0));
    assert_eq!(
        fs::read_link(&files.settings).unwrap(),
        Path::new("real/user.json")
    );
    assert!(!files.target.try_exists().unwrap());
}
