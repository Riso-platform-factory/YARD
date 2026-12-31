use gpui::TestAppContext;
use std::{
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
#[cfg(unix)]
use yard_settings::WriteRefusal;
use yard_settings::{FileResetOutcome, Settings, init, load, register, reset_file};
use yard_test::{Trace, capture_logs, capture_trace};

yard_test::install_before_main!();

const FOLDER_MARKER: &str = "folder-sentinel-c3s8-9f4a21";
const CONTENT_MARKER: &str = "content-sentinel-c3s8-7b1e03";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "{FOLDER_MARKER}-{}-{}-{nanos:x}",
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

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
struct Sample {
    greeting: String,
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

fn assert_no_leaks(trace: &Trace, forbidden: &[&str]) {
    for group in trace.groups() {
        for needle in forbidden {
            assert!(
                !group.name.contains(needle),
                "span name leaked {needle:?}: {group:?}"
            );
            for (key, value) in &group.fields {
                assert!(
                    !key.contains(needle) && !value.contains(needle),
                    "span field leaked {needle:?}: {group:?}"
                );
            }
        }
    }
    for line in trace.lines() {
        for needle in forbidden {
            assert!(
                !line.message.contains(needle),
                "trace line leaked {needle:?}: {line:?}"
            );
            for (key, value) in &line.fields {
                assert!(
                    !key.contains(needle) && !value.contains(needle),
                    "trace field leaked {needle:?}: {line:?}"
                );
            }
        }
    }
    for record in trace.records() {
        for needle in forbidden {
            assert!(
                !record.message.contains(needle),
                "diagnostic log leaked {needle:?}: {record:?}"
            );
        }
    }
}

#[gpui::test]
fn reset_file_logs_repair_group_without_path_backup_name_or_contents(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let broken = format!("{{ \"{CONTENT_MARKER}\": ");
    fs::write(&path, broken.as_bytes()).unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
    });

    let folder = temp.path().to_string_lossy().into_owned();
    let outcome = capture_logs(|trace| {
        let task = cx.update(reset_file);
        let outcome = settle(cx, task);
        let group = trace
            .group("settings-repair")
            .expect("settings-repair span");
        assert_eq!(
            group.fields.get("kind").map(String::as_str),
            Some("file"),
            "settings-repair must record kind = \"file\": {group:?}"
        );
        trace.assert_no_errors();
        assert!(
            trace.warnings().is_empty(),
            "successful reset must log no warnings: {:?}",
            trace.warnings()
        );
        assert_no_leaks(
            trace,
            &[FOLDER_MARKER, &folder, "settings.json.bak", CONTENT_MARKER],
        );
        outcome
    });
    assert_eq!(
        outcome,
        FileResetOutcome::Reset {
            backup: "settings.json.bak".into(),
        }
    );
}

#[gpui::test]
fn reset_file_trace_opens_settings_repair_group_with_kind_file(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let broken = format!("{{ \"{CONTENT_MARKER}\": ");
    fs::write(&path, broken.as_bytes()).unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
    });

    let folder = temp.path().to_string_lossy().into_owned();
    let outcome = capture_trace(|trace| {
        let task = cx.update(reset_file);
        let outcome = settle(cx, task);
        let group = trace
            .group("settings-repair")
            .expect("settings-repair span");
        assert_eq!(
            group.fields.get("kind").map(String::as_str),
            Some("file"),
            "settings-repair must record kind = \"file\": {group:?}"
        );
        trace.assert_no_errors();
        assert!(
            trace.warnings().is_empty(),
            "successful reset must log no warnings: {:?}",
            trace.warnings()
        );
        assert_no_leaks(
            trace,
            &[FOLDER_MARKER, &folder, "settings.json.bak", CONTENT_MARKER],
        );
        outcome
    });
    assert_eq!(
        outcome,
        FileResetOutcome::Reset {
            backup: "settings.json.bak".into(),
        }
    );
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
fn failed_backup_logs_one_warn_without_error_or_leaks(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let dir = temp.path().join("readonly");
    fs::create_dir(&dir).unwrap();
    let path = dir.join("settings.json");
    let broken = format!("{{ \"{CONTENT_MARKER}\": ");
    fs::write(&path, broken.as_bytes()).unwrap();

    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
    });

    let restore = RestorePermissions::set(&dir, 0o555, 0o700);
    let folder = dir.to_string_lossy().into_owned();
    let outcome = capture_logs(|trace| {
        let task = cx.update(reset_file);
        let outcome = settle(cx, task);
        let group = trace
            .group("settings-repair")
            .expect("settings-repair span");
        assert_eq!(
            group.fields.get("kind").map(String::as_str),
            Some("file"),
            "settings-repair must record kind = \"file\": {group:?}"
        );
        trace.assert_no_errors();
        let warn_records: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|r| r.level == log::Level::Warn)
            .collect();
        assert_eq!(
            warn_records.len(),
            1,
            "failed backup must log exactly one WARN diagnostic record: {warn_records:#?}"
        );
        assert_no_leaks(
            trace,
            &[FOLDER_MARKER, &folder, "settings.json.bak", CONTENT_MARKER],
        );
        outcome
    });
    drop(restore);
    assert_eq!(
        outcome,
        FileResetOutcome::Refused(WriteRefusal::WriteFailed)
    );
}
