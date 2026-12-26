//! Production-logger tests for `documents` (#70) part C: file watching.
//!
//! Exercises `yard_shell`'s file watcher through `yard_log::start` and
//! `yard_log::open_files` so both the persistent diagnostic log (`sample.log`)
//! and the lifecycle trace (`lifecycle.jsonl`) — including the `log` -> `tracing`
//! bridge and `notify` suppression filter — are verified end-to-end:
//! - a single check failure's `WARN` lands inside its own `file-watch` group
//!   (not the phase group or an unrelated watch's group);
//! - a failure touching two subscriptions (both shared probe failure and shared
//!   backend failure) produces exactly one diagnostic `WARN` and one lifecycle
//!   trace `WARN` in each affected `file-watch` group;
//! - a transient registration failure (`unavailable`) with planted path and
//!   system error text keeps the subscription alive, logs one `WARN` and the
//!   retry/recovery `DEBUG` lines, recovers with one `Rescan`, and leaks neither;
//! - a non-transient registration failure (`folder-limit`) ends the
//!   subscription with `Refused(FolderLimitReached)`, one `WARN`, and the fixed
//!   refusal `INFO` reason, leaking neither;
//! - no planted path, folder name, file name, or system error text appears in
//!   either `sample.log` or `lifecycle.jsonl`, and zero `ERROR` records occur.
//!
//! Alone in this binary because `yard_log::start` installs the process-wide
//! logger and tracing subscriber once.

#[path = "../../yard_shell/tests/support/file_watch.rs"]
#[allow(dead_code)]
mod support;

use gpui::{App, TestAppContext};
use serde_json::Value;
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use support::{
    FakeWatchBackend, ManualWatchClock, QUIET_WAIT, WAIT, assert_stays, present, wait_until,
};
use yard_shell::{
    self as shell, Extension, FileWatchEvent, FileWatchProbe, FileWatchRefusal,
    FileWatchSubscription, RawWatchEvent,
};

const CANARY_ROOT: &str = "canary-prod-watch-root-5a1f";
const CANARY_SINGLE_DIR: &str = "canary-single-probe-dir-9b2c";
const CANARY_SINGLE_FILE: &str = "canary-single-probe-file-7d4e.note";
const CANARY_HEALTHY_DIR: &str = "canary-healthy-dir-3c8a";
const CANARY_HEALTHY_FILE: &str = "canary-healthy-file-6e2b.note";
const CANARY_SHARED_DIR: &str = "canary-shared-fail-dir-4f1d";
const CANARY_SHARED_FILE: &str = "canary-shared-fail-file-8a5c.note";
const CANARY_REG_DIR: &str = "canary-reg-fail-dir-2e9b";
const CANARY_REG_FILE: &str = "canary-reg-fail-file-1c7a.note";
const CANARY_REFUSED_DIR: &str = "canary-reg-refused-dir-3f8c";
const CANARY_REFUSED_FILE: &str = "canary-reg-refused-file-4d6b.note";
const CANARY_SYS_ERR_PROBE: &str = "CANARY_OS_ERR_EIO_DISK_UNREACHABLE_9182";
const CANARY_SYS_ERR_BACKEND: &str = "CANARY_OS_ERR_FSEVENTS_STREAM_BROKEN_6309";
const CANARY_SYS_ERR_REG: &str = "CANARY_OS_ERR_READDIRCHANGES_REJECTED_4721";
const CANARY_SYS_ERR_REFUSED: &str = "CANARY_OS_ERR_INOTIFY_LIMIT_5832";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-file-watch-prod-log-{}-{}-{nanos:x}",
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

fn abs_canary_path(parts: &[&str]) -> PathBuf {
    #[cfg(windows)]
    let mut path = PathBuf::from(r"C:\").join(CANARY_ROOT);
    #[cfg(not(windows))]
    let mut path = PathBuf::from("/").join(CANARY_ROOT);
    for part in parts {
        path.push(part);
    }
    path
}

fn wait_for_file_text(path: &Path, text: &str) -> String {
    for _ in 0..300 {
        if let Ok(content) = fs::read_to_string(path)
            && content.contains(text)
        {
            return content;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("{} never contained {text:?}", path.display());
}

fn init_shell_app(cx: &mut App) -> (Arc<FakeWatchBackend>, Arc<ManualWatchClock>) {
    yard_settings::init(cx);
    yard_i18n::init(cx);
    yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    yard_ui::init(cx);
    yard_ui::bind_text_input_keys(cx);
    shell::init(cx);
    shell::bind_default_keys(cx);
    let backend = Arc::new(FakeWatchBackend::new());
    let clock = Arc::new(ManualWatchClock::new());
    shell::set_file_watch_for_tests(cx, backend.clone(), clock.clone());
    (backend, clock)
}

fn slice_between_markers<'a>(text: &'a str, start_marker: &str, end_marker: &str) -> &'a str {
    let after_start = text
        .find(start_marker)
        .map(|idx| &text[idx + start_marker.len()..])
        .unwrap_or_else(|| panic!("missing start marker {start_marker:?} in:\n{text}"));
    let end_idx = after_start
        .find(end_marker)
        .unwrap_or_else(|| panic!("missing end marker {end_marker:?} after {start_marker:?}"));
    &after_start[..end_idx]
}

fn records_between_markers(records: &[Value], start_marker: &str, end_marker: &str) -> Vec<Value> {
    let start_idx = records
        .iter()
        .position(|r| r["kind"] == "line" && r["message"] == start_marker)
        .unwrap_or_else(|| panic!("missing lifecycle start marker {start_marker:?}"));
    let end_idx = records[start_idx + 1..]
        .iter()
        .position(|r| r["kind"] == "line" && r["message"] == end_marker)
        .map(|offset| start_idx + 1 + offset)
        .unwrap_or_else(|| panic!("missing lifecycle end marker {end_marker:?}"));
    records[start_idx + 1..end_idx].to_vec()
}

fn wait_until_ready(app: &mut TestAppContext, sub: &FileWatchSubscription, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        app.run_until_parked();
        if app.read(|cx| shell::file_watch_ready_for_tests(cx, sub)) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for confirmed file-watch registration"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

fn find_watch_group_id(records: &[Value], extension: &str) -> u64 {
    records
        .iter()
        .find_map(|r| {
            (r["kind"] == "group-start"
                && r["name"] == "file-watch"
                && r["fields"]["extension"] == extension)
                .then(|| r["id"].as_u64().unwrap())
        })
        .unwrap_or_else(|| panic!("missing file-watch group for extension {extension:?}"))
}

#[ctor::ctor(unsafe)]
fn init_production_logger() {
    // SAFETY: runs before main and before any test or background worker starts.
    unsafe {
        std::env::set_var("SAMPLE_LIFECYCLE", "trace");
        std::env::set_var("SAMPLE_LOG", "trace");
    }
    yard_log::start(yard_product::Product {
        name: "sample",
        version: "9.9.9",
        identifier: "com.example.sample",
    });
}

#[gpui::test]
async fn file_watch_warnings_and_registration_failures_through_production_logger(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let home = TempDir::new();
    let logs = home.path().join("logs");

    yard_log::open_files(&logs);
    yard_log::startup_finished();

    let mut app = cx.new_app();
    let (
        backend,
        clock,
        ext_fail,
        ext_ok,
        ext_shared_a,
        ext_shared_b,
        ext_unrelated,
        ext_reg,
        ext_refused,
    ) = app.update(|cx| {
        let (backend, clock) = init_shell_app(cx);
        (
            backend,
            clock,
            Extension::new(cx, "check-fail-ext").unwrap(),
            Extension::new(cx, "healthy-ext").unwrap(),
            Extension::new(cx, "shared-a").unwrap(),
            Extension::new(cx, "shared-b").unwrap(),
            Extension::new(cx, "unrelated-c").unwrap(),
            Extension::new(cx, "reg-fail-ext").unwrap(),
            Extension::new(cx, "reg-refused-ext").unwrap(),
        )
    });

    let single_dir = abs_canary_path(&[CANARY_SINGLE_DIR]);
    let single_file = single_dir.join(CANARY_SINGLE_FILE);
    let healthy_dir = abs_canary_path(&[CANARY_HEALTHY_DIR]);
    let healthy_file = healthy_dir.join(CANARY_HEALTHY_FILE);
    let shared_dir = abs_canary_path(&[CANARY_SHARED_DIR]);
    let shared_file = shared_dir.join(CANARY_SHARED_FILE);
    let reg_dir = abs_canary_path(&[CANARY_REG_DIR]);
    let reg_file = reg_dir.join(CANARY_REG_FILE);
    let refused_dir = abs_canary_path(&[CANARY_REFUSED_DIR]);
    let refused_file = refused_dir.join(CANARY_REFUSED_FILE);

    backend.set_probe(&single_file, present(10, 1));
    backend.set_probe(&healthy_file, present(10, 1));
    backend.set_probe(&shared_file, present(10, 1));
    backend.set_probe(&reg_file, present(10, 1));
    backend.set_probe(&refused_file, present(10, 1));

    // --- Phase 1: Single check failure lands its WARN in its own `file-watch` group ---
    log::info!("marker-phase-1-start");

    let single_batches: Rc<RefCell<Vec<Vec<FileWatchEvent>>>> = Rc::new(RefCell::new(Vec::new()));
    let single_sink = single_batches.clone();
    let single_sub = app.update(|cx| {
        ext_fail
            .watch_file(cx, single_file.clone(), move |events, _| {
                single_sink.borrow_mut().push(events.to_vec());
            })
            .unwrap()
    });
    let healthy_batches: Rc<RefCell<Vec<Vec<FileWatchEvent>>>> = Rc::new(RefCell::new(Vec::new()));
    let healthy_sink = healthy_batches.clone();
    let healthy_sub = app.update(|cx| {
        ext_ok
            .watch_file(cx, healthy_file.clone(), move |events, _| {
                healthy_sink.borrow_mut().push(events.to_vec());
            })
            .unwrap()
    });
    wait_until_ready(&mut app, &single_sub, WAIT);
    wait_until_ready(&mut app, &healthy_sub, WAIT);

    // Plant a suppressed `notify` log carrying system error text + watched path, then fail probe.
    log::error!(
        target: "notify::poll",
        "{CANARY_SYS_ERR_PROBE} {}",
        single_file.display()
    );
    backend.set_probe(&single_file, FileWatchProbe::Unavailable);
    backend.emit(RawWatchEvent::Changed(single_file.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || single_batches.borrow().len() == 1);
    assert_eq!(single_batches.borrow()[0], vec![FileWatchEvent::Rescan]);
    assert!(healthy_batches.borrow().is_empty());

    drop(single_sub);
    drop(healthy_sub);
    backend.wait_for_unwatch_count(&single_dir, 1, WAIT);
    backend.wait_for_unwatch_count(&healthy_dir, 1, WAIT);
    log::info!("marker-phase-1-end");

    // --- Phase 2a: Shared check failure touching two subscriptions ---
    log::info!("marker-phase-2a-start");

    let shared_a_batches: Rc<RefCell<Vec<Vec<FileWatchEvent>>>> = Rc::new(RefCell::new(Vec::new()));
    let shared_a_sink = shared_a_batches.clone();
    let shared_a_sub = app.update(|cx| {
        ext_shared_a
            .watch_file(cx, shared_file.clone(), move |events, _| {
                shared_a_sink.borrow_mut().push(events.to_vec());
            })
            .unwrap()
    });
    let shared_b_batches: Rc<RefCell<Vec<Vec<FileWatchEvent>>>> = Rc::new(RefCell::new(Vec::new()));
    let shared_b_sink = shared_b_batches.clone();
    let shared_b_sub = app.update(|cx| {
        ext_shared_b
            .watch_file(cx, shared_file.clone(), move |events, _| {
                shared_b_sink.borrow_mut().push(events.to_vec());
            })
            .unwrap()
    });
    let unrelated_batches: Rc<RefCell<Vec<Vec<FileWatchEvent>>>> =
        Rc::new(RefCell::new(Vec::new()));
    let unrelated_sink = unrelated_batches.clone();
    let unrelated_sub = app.update(|cx| {
        ext_unrelated
            .watch_file(cx, healthy_file.clone(), move |events, _| {
                unrelated_sink.borrow_mut().push(events.to_vec());
            })
            .unwrap()
    });
    wait_until_ready(&mut app, &shared_a_sub, WAIT);
    wait_until_ready(&mut app, &shared_b_sub, WAIT);
    wait_until_ready(&mut app, &unrelated_sub, WAIT);

    backend.set_probe(&shared_file, FileWatchProbe::Unavailable);
    backend.emit(RawWatchEvent::Changed(shared_file.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || {
        shared_a_batches.borrow().len() == 1 && shared_b_batches.borrow().len() == 1
    });
    assert_eq!(shared_a_batches.borrow()[0], vec![FileWatchEvent::Rescan]);
    assert_eq!(shared_b_batches.borrow()[0], vec![FileWatchEvent::Rescan]);
    assert!(unrelated_batches.borrow().is_empty());

    log::info!("marker-phase-2a-end");

    // --- Phase 2b: Shared backend failure touching two subscriptions ---
    log::info!("marker-phase-2b-start");
    backend.set_probe(&shared_file, present(10, 2));
    log::error!(
        target: "notify::fsevents",
        "{CANARY_SYS_ERR_BACKEND} {}",
        shared_dir.display()
    );
    backend.emit(RawWatchEvent::BackendFailed {
        paths: vec![shared_dir.clone()],
    });
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || {
        shared_a_batches.borrow().len() == 2 && shared_b_batches.borrow().len() == 2
    });
    assert_eq!(shared_a_batches.borrow()[1], vec![FileWatchEvent::Rescan]);
    assert_eq!(shared_b_batches.borrow()[1], vec![FileWatchEvent::Rescan]);
    assert!(unrelated_batches.borrow().is_empty());

    drop(shared_a_sub);
    drop(shared_b_sub);
    drop(unrelated_sub);
    backend.wait_for_unwatch_count(&shared_dir, 1, WAIT);
    backend.wait_for_unwatch_count(&healthy_dir, 2, WAIT);
    log::info!("marker-phase-2b-end");

    // --- Phase 3: Transient registration failure stays alive, retries, and recovers ---
    log::info!("marker-phase-3-start");
    backend.fail_watch_with_notify_error(
        &reg_dir,
        FileWatchRefusal::Unavailable,
        format!("{CANARY_SYS_ERR_REG} on {}", reg_file.display()),
    );
    let reg_batches: Rc<RefCell<Vec<Vec<FileWatchEvent>>>> = Rc::new(RefCell::new(Vec::new()));
    let reg_sink = reg_batches.clone();
    let reg_sub = app.update(|cx| {
        ext_reg
            .watch_file(cx, reg_file.clone(), move |events, _| {
                reg_sink.borrow_mut().push(events.to_vec());
            })
            .unwrap()
    });
    backend.wait_for_watch_count(&reg_dir, 1, WAIT);
    assert!(
        !backend.is_watching(&reg_dir),
        "failed registration must not leave folder watched"
    );
    assert_stays(&mut app, QUIET_WAIT, || reg_batches.borrow().is_empty());

    // Recover on the 5 s retry and deliver one live Rescan.
    backend.clear_watch_result(&reg_dir);
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(5));
    backend.wait_for_watch_count(&reg_dir, 2, WAIT);
    wait_until(&mut app, WAIT, || reg_batches.borrow().len() == 1);
    assert_eq!(
        reg_batches.borrow()[0].as_slice(),
        &[FileWatchEvent::Rescan],
        "recovery after transient failure must emit one Rescan"
    );
    assert!(
        backend.is_watching(&reg_dir),
        "recovered registration must watch the folder"
    );
    drop(reg_sub);
    backend.wait_for_unwatch_count(&reg_dir, 1, WAIT);
    log::info!("marker-phase-3-end");

    // --- Phase 3b: Non-transient refusal ends the subscription with Refused(..) ---
    log::info!("marker-phase-3b-start");
    backend.fail_watch_with_notify_error(
        &refused_dir,
        FileWatchRefusal::FolderLimitReached,
        format!("{CANARY_SYS_ERR_REFUSED} on {}", refused_file.display()),
    );
    let refused_batches: Rc<RefCell<Vec<Vec<FileWatchEvent>>>> = Rc::new(RefCell::new(Vec::new()));
    let refused_sink = refused_batches.clone();
    let refused_sub = app.update(|cx| {
        ext_refused
            .watch_file(cx, refused_file.clone(), move |events, _| {
                refused_sink.borrow_mut().push(events.to_vec());
            })
            .unwrap()
    });
    wait_until(&mut app, WAIT, || refused_batches.borrow().len() == 1);
    assert_eq!(
        refused_batches.borrow()[0].as_slice(),
        &[FileWatchEvent::Refused(
            FileWatchRefusal::FolderLimitReached
        )],
        "terminal registration failure must emit Refused(..), never Rescan"
    );
    assert!(
        !backend.is_watching(&refused_dir),
        "refused registration must not leave folder watched"
    );
    backend.emit(RawWatchEvent::Changed(refused_file.clone()));
    clock.advance(Duration::from_millis(200));
    assert_stays(&mut app, QUIET_WAIT, || refused_batches.borrow().len() == 1);
    drop(refused_sub);
    log::info!("marker-phase-3b-end");

    app.quit();
    app.run_until_parked();
    log::info!("marker-all-done");

    let diagnostic_log = wait_for_file_text(&logs.join("sample.log"), "marker-all-done");
    let lifecycle_text = wait_for_file_text(&logs.join("lifecycle.jsonl"), "marker-all-done");
    let records: Vec<Value> = lifecycle_text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();

    // Verify Phase 1: check failure WARN lands in `check-fail-ext`'s file-watch group only.
    let fail_group = find_watch_group_id(&records, "check-fail-ext");
    let healthy_group = find_watch_group_id(&records, "healthy-ext");
    let phase1_diag = slice_between_markers(
        &diagnostic_log,
        "marker-phase-1-start",
        "marker-phase-1-end",
    );
    let phase1_diag_warns: Vec<&str> = phase1_diag
        .lines()
        .filter(|line| line.contains("WARN"))
        .collect();
    assert_eq!(
        phase1_diag_warns.len(),
        1,
        "expected exactly 1 diagnostic WARN for single check failure:\n{phase1_diag}"
    );
    let phase1_records =
        records_between_markers(&records, "marker-phase-1-start", "marker-phase-1-end");
    let phase1_warns: Vec<&Value> = phase1_records
        .iter()
        .filter(|r| r["kind"] == "line" && r["level"] == "WARN")
        .collect();
    assert_eq!(
        phase1_warns.len(),
        1,
        "expected exactly 1 lifecycle WARN for single check failure: {phase1_warns:#?}"
    );
    assert_eq!(
        phase1_warns[0]["group"].as_u64(),
        Some(fail_group),
        "single check failure WARN must land in its own file-watch group ({fail_group}), got {:?}",
        phase1_warns[0]
    );
    assert_ne!(phase1_warns[0]["group"].as_u64(), Some(healthy_group));

    // Verify Phase 2a: shared probe failure -> 1 diagnostic WARN, 1 trace WARN in each group.
    let shared_a_group = find_watch_group_id(&records, "shared-a");
    let shared_b_group = find_watch_group_id(&records, "shared-b");
    let unrelated_group = find_watch_group_id(&records, "unrelated-c");

    let phase2a_diag = slice_between_markers(
        &diagnostic_log,
        "marker-phase-2a-start",
        "marker-phase-2a-end",
    );
    let phase2a_diag_warns: Vec<&str> = phase2a_diag
        .lines()
        .filter(|line| line.contains("WARN"))
        .collect();
    assert_eq!(
        phase2a_diag_warns.len(),
        1,
        "shared probe failure touching 2 subscriptions must emit exactly 1 diagnostic WARN:\n{phase2a_diag}"
    );
    let phase2a_records =
        records_between_markers(&records, "marker-phase-2a-start", "marker-phase-2a-end");
    let phase2a_warns: Vec<&Value> = phase2a_records
        .iter()
        .filter(|r| r["kind"] == "line" && r["level"] == "WARN")
        .collect();
    let phase2a_groups: Vec<u64> = phase2a_warns
        .iter()
        .filter_map(|r| r["group"].as_u64())
        .collect();
    assert_eq!(
        phase2a_warns.len(),
        2,
        "shared probe failure touching 2 subscriptions must emit 2 lifecycle WARNs (1 per group): {phase2a_warns:#?}"
    );
    assert!(
        phase2a_groups.contains(&shared_a_group) && phase2a_groups.contains(&shared_b_group),
        "shared probe failure WARNs must land in both shared-a ({shared_a_group}) and shared-b ({shared_b_group}); got {phase2a_warns:#?}"
    );
    assert!(!phase2a_groups.contains(&unrelated_group));

    // Verify Phase 2b: shared backend failure -> 1 diagnostic WARN, 1 trace WARN in each group.
    let phase2b_diag = slice_between_markers(
        &diagnostic_log,
        "marker-phase-2b-start",
        "marker-phase-2b-end",
    );
    let phase2b_diag_warns: Vec<&str> = phase2b_diag
        .lines()
        .filter(|line| line.contains("WARN"))
        .collect();
    assert_eq!(
        phase2b_diag_warns.len(),
        1,
        "shared backend failure touching 2 subscriptions must emit exactly 1 diagnostic WARN:\n{phase2b_diag}"
    );
    let phase2b_records =
        records_between_markers(&records, "marker-phase-2b-start", "marker-phase-2b-end");
    let phase2b_warns: Vec<&Value> = phase2b_records
        .iter()
        .filter(|r| r["kind"] == "line" && r["level"] == "WARN")
        .collect();
    let phase2b_groups: Vec<u64> = phase2b_warns
        .iter()
        .filter_map(|r| r["group"].as_u64())
        .collect();
    assert_eq!(
        phase2b_warns.len(),
        2,
        "shared backend failure touching 2 subscriptions must emit 2 lifecycle WARNs (1 per group): {phase2b_warns:#?}"
    );
    assert!(
        phase2b_groups.contains(&shared_a_group) && phase2b_groups.contains(&shared_b_group),
        "shared backend failure WARNs must land in both shared-a ({shared_a_group}) and shared-b ({shared_b_group}); got {phase2b_warns:#?}"
    );
    assert!(!phase2b_groups.contains(&unrelated_group));

    // Verify Phase 3: transient failure warns once and logs retry/resume DEBUG lines.
    let reg_group = find_watch_group_id(&records, "reg-fail-ext");
    let phase3_diag = slice_between_markers(
        &diagnostic_log,
        "marker-phase-3-start",
        "marker-phase-3-end",
    );
    let phase3_diag_warns: Vec<&str> = phase3_diag
        .lines()
        .filter(|line| line.contains("WARN"))
        .collect();
    assert_eq!(
        phase3_diag_warns.len(),
        1,
        "transient registration failure must emit 1 diagnostic WARN:\n{phase3_diag}"
    );
    assert!(
        phase3_diag_warns[0].contains("unavailable"),
        "registration failure diagnostic WARN must carry fixed reason `unavailable`: {}",
        phase3_diag_warns[0]
    );
    let phase3_records =
        records_between_markers(&records, "marker-phase-3-start", "marker-phase-3-end");
    let phase3_warns: Vec<&Value> = phase3_records
        .iter()
        .filter(|r| r["kind"] == "line" && r["level"] == "WARN")
        .collect();
    assert_eq!(
        phase3_warns.len(),
        1,
        "transient registration failure must emit 1 lifecycle WARN: {phase3_warns:#?}"
    );
    assert_eq!(phase3_warns[0]["group"].as_u64(), Some(reg_group));
    assert!(
        phase3_warns[0]["message"]
            .as_str()
            .is_some_and(|msg| msg.contains("unavailable")),
        "registration failure WARN with fixed reason must land in reg-fail-ext group ({reg_group}): {phase3_records:#?}"
    );
    assert!(
        phase3_records.iter().any(|r| {
            r["kind"] == "line"
                && r["group"].as_u64() == Some(reg_group)
                && r["level"] == "DEBUG"
                && r["message"] == "native watch retry scheduled"
                && r["fields"]["backoff_s"] == 5
        }),
        "expected DEBUG 'native watch retry scheduled' with backoff_s=5 in reg-fail-ext group ({reg_group}): {phase3_records:#?}"
    );
    assert!(
        phase3_records.iter().any(|r| {
            r["kind"] == "line"
                && r["group"].as_u64() == Some(reg_group)
                && r["level"] == "DEBUG"
                && r["message"] == "native watch resumed"
        }),
        "expected DEBUG 'native watch resumed' in reg-fail-ext group ({reg_group}): {phase3_records:#?}"
    );
    assert!(
        !phase3_records.iter().any(|r| {
            r["kind"] == "line"
                && r["group"].as_u64() == Some(reg_group)
                && r["level"] == "INFO"
                && r["fields"]["reason"] == "unavailable"
        }),
        "transient failure must not emit terminal refusal INFO: {phase3_records:#?}"
    );

    // Verify Phase 3b: terminal refusal logs one WARN and fixed refusal INFO reason.
    let refused_group = find_watch_group_id(&records, "reg-refused-ext");
    let phase3b_diag = slice_between_markers(
        &diagnostic_log,
        "marker-phase-3b-start",
        "marker-phase-3b-end",
    );
    let phase3b_diag_warns: Vec<&str> = phase3b_diag
        .lines()
        .filter(|line| line.contains("WARN"))
        .collect();
    assert_eq!(
        phase3b_diag_warns.len(),
        1,
        "terminal refusal must emit 1 diagnostic WARN:\n{phase3b_diag}"
    );
    assert!(
        phase3b_diag_warns[0].contains("folder-limit"),
        "terminal refusal diagnostic WARN must carry fixed reason `folder-limit`: {}",
        phase3b_diag_warns[0]
    );
    let phase3b_records =
        records_between_markers(&records, "marker-phase-3b-start", "marker-phase-3b-end");
    assert!(
        phase3b_records.iter().any(|r| {
            r["kind"] == "line"
                && r["group"].as_u64() == Some(refused_group)
                && r["level"] == "WARN"
                && r["message"]
                    .as_str()
                    .is_some_and(|msg| msg.contains("folder-limit"))
        }),
        "terminal refusal WARN with fixed reason must land in reg-refused-ext group ({refused_group}): {phase3b_records:#?}"
    );
    assert!(
        phase3b_records.iter().any(|r| {
            r["kind"] == "line"
                && r["group"].as_u64() == Some(refused_group)
                && r["level"] == "INFO"
                && r["fields"]["reason"] == "folder-limit"
        }),
        "terminal refusal must record fixed refusal reason=\"folder-limit\" in reg-refused-ext group ({refused_group}): {phase3b_records:#?}"
    );

    // Zero ERROR lines anywhere in either sink.
    assert!(
        !diagnostic_log.lines().any(|line| line.contains("ERROR")),
        "unexpected ERROR line in diagnostic log:\n{diagnostic_log}"
    );
    assert!(
        !records
            .iter()
            .any(|r| r["kind"] == "line" && r["level"] == "ERROR"),
        "unexpected ERROR line in lifecycle trace:\n{lifecycle_text}"
    );

    // Privacy: no planted path, folder, filename, or system error text in either log.
    let single_str = single_file.display().to_string();
    let healthy_str = healthy_file.display().to_string();
    let shared_str = shared_file.display().to_string();
    let reg_str = reg_file.display().to_string();
    let refused_str = refused_file.display().to_string();
    for secret in [
        CANARY_ROOT,
        CANARY_SINGLE_DIR,
        CANARY_SINGLE_FILE,
        CANARY_HEALTHY_DIR,
        CANARY_HEALTHY_FILE,
        CANARY_SHARED_DIR,
        CANARY_SHARED_FILE,
        CANARY_REG_DIR,
        CANARY_REG_FILE,
        CANARY_REFUSED_DIR,
        CANARY_REFUSED_FILE,
        CANARY_SYS_ERR_PROBE,
        CANARY_SYS_ERR_BACKEND,
        CANARY_SYS_ERR_REG,
        CANARY_SYS_ERR_REFUSED,
        single_str.as_str(),
        healthy_str.as_str(),
        shared_str.as_str(),
        reg_str.as_str(),
        refused_str.as_str(),
    ] {
        assert!(
            !diagnostic_log.contains(secret),
            "secret {secret:?} leaked into diagnostic log:\n{diagnostic_log}"
        );
        assert!(
            !lifecycle_text.contains(secret),
            "secret {secret:?} leaked into lifecycle trace:\n{lifecycle_text}"
        );
    }
}
