//! Integration tests for `documents` (#70) part C: file watching.
//!
//! Assumed APIs and test seams in `yard_shell` (kept intentionally small):
//! - `Extension::watch_file(&self, cx: &mut App, path: PathBuf, callback: impl FnMut(&[FileWatchEvent], &mut App) + 'static) -> Result<FileWatchSubscription, FileWatchRefusal>`:
//!   watches one file via its parent folder (native backend by default; `notify` 8.2.0 in production)
//!   and returns an owned subscription whose `Drop` stops the watch. Batches arrive on the UI thread
//!   100 ms after the first change.
//! - `Extension::watch_file_polling(&self, cx: &mut App, path: PathBuf, callback: impl FnMut(&[FileWatchEvent], &mut App) + 'static) -> Result<FileWatchSubscription, FileWatchRefusal>`:
//!   same contract and limits, polling metadata once per second off the UI thread instead of using
//!   native folder watches.
//! - `yard_shell::FileWatchSubscription`: owned handle (`Drop` stops delivery and releases shared
//!   folder watches; redacted `Debug` never prints paths).
//! - `yard_shell::FileWatchEvent` (`Clone + Eq + PartialEq`, redacted `Debug` never prints paths):
//!   - `Changed`
//!   - `Removed`
//!   - `Renamed { from: PathBuf, to: PathBuf }`
//!   - `Rescan`
//!   - `FolderRemoved` (parent folder disappeared or identity changed; ends the subscription)
//!   - `Refused(FileWatchRefusal)` (asynchronous background quota refusal)
//! - `yard_shell::FileWatchRefusal` (`Clone + Copy + Debug + Eq + PartialEq + Display + Error`):
//!   - `InvalidPath` (relative path or path with no parent/file name)
//!   - `ExtensionLimitReached` (more than 64 active subscriptions for one extension)
//!   - `FolderLimitReached` (more than 256 distinct physical watched folders across the application)
//!   - `Unavailable` (backend unavailable)
//! - Test seams (`#[doc(hidden)]`, gated by `cx.is_test()`):
//!   - `yard_shell::set_file_watch_for_tests(cx: &mut App, backend: Arc<dyn FileWatchBackend>, clock: Arc<dyn FileWatchClock>)`
//!   - `yard_shell::file_watch_ready_for_tests(cx: &App, subscription: &FileWatchSubscription) -> bool`
//!   - `yard_shell::file_watch_worker_running_for_tests(cx: &App) -> bool`
//!   - `yard_shell::FileWatchBackend: Send + Sync + 'static` with:
//!     `start(&self, emit: Arc<dyn Fn(RawWatchEvent) + Send + Sync>)`,
//!     `watch_folder(&self, folder: &Path) -> Result<(), FileWatchRefusal>`,
//!     `unwatch_folder(&self, folder: &Path)`,
//!     `probe(&self, path: &Path) -> FileWatchProbe`,
//!     `before_worker_start(&self)`,
//!     `case_sensitive(&self, folder: &Path) -> bool`,
//!     `resolve_folder(&self, folder: &Path) -> PathBuf`.
//!   - `yard_shell::RawWatchEvent`: `Changed(PathBuf)`, `Removed(PathBuf)`,
//!     `Renamed { from: PathBuf, to: PathBuf }`, `RenamedFrom(PathBuf)`, `RenamedTo(PathBuf)`,
//!     `RenamedAny(PathBuf)`, `Rescan { folder: Option<PathBuf> }`, `BackendFailed { paths: Vec<PathBuf> }`.
//!   - `yard_shell::FileWatchProbe`: `Present { len: u64, modified: Option<SystemTime> }`,
//!     `PresentWithIdentity { len: u64, modified: Option<SystemTime>, identity: (u64, u128) }`,
//!     `Missing`, `FolderMissing`, `Unavailable`.
//!   - `yard_shell::FileWatchClock: Send + Sync + 'static`: `now(&self) -> Instant`,
//!     `sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send>>`.
//!   - Production default (when `set_file_watch_for_tests` is not called) uses `notify` 8.2.0 and a
//!     real wall-clock timer on a background worker thread so real-backend temp-folder tests settle
//!     under `cx.executor().allow_parking()`.
//!   - Bounded pending raw-event queue (<= 1024 events per batch/folder) overflows to one `Rescan`.

#[path = "support/file_watch.rs"]
#[allow(dead_code)]
mod support;

use gpui::{App, TestAppContext, WindowOptions};
use std::{
    cell::RefCell,
    fs,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    thread::{self, ThreadId},
    time::{Duration, Instant},
};
use support::{
    FakeWatchBackend, ManualWatchClock, QUIET_WAIT, WAIT, assert_stays, present, present_with_id,
    wait_until,
};
use yard_shell::{
    self as shell, Extension, FileWatchEvent, FileWatchProbe, FileWatchRefusal,
    FileWatchSubscription, RawWatchEvent, SaveResult,
};

type BatchLog = Rc<RefCell<Vec<(ThreadId, Vec<FileWatchEvent>)>>>;

fn abs_path(parts: &[&str]) -> PathBuf {
    #[cfg(windows)]
    let mut path = PathBuf::from(r"C:\yard-watch-test");
    #[cfg(not(windows))]
    let mut path = PathBuf::from("/yard-watch-test");
    for part in parts {
        path.push(part);
    }
    path
}

fn root_path() -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(r"C:\")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/")
    }
}

fn init_shell_base(cx: &mut App) {
    yard_settings::init(cx);
    yard_i18n::init(cx);
    yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    yard_ui::init(cx);
    yard_ui::bind_text_input_keys(cx);
    shell::init(cx);
    shell::bind_default_keys(cx);
}

fn setup_fake_watch(cx: &mut App) -> (Arc<FakeWatchBackend>, Arc<ManualWatchClock>, Extension) {
    init_shell_base(cx);
    let backend = Arc::new(FakeWatchBackend::new());
    let clock = Arc::new(ManualWatchClock::new());
    shell::set_file_watch_for_tests(cx, backend.clone(), clock.clone());
    let ext = Extension::new(cx, "notes").unwrap();
    (backend, clock, ext)
}

fn watch_recording(
    ext: &Extension,
    cx: &mut App,
    path: PathBuf,
    polling: bool,
) -> (FileWatchSubscription, BatchLog) {
    let batches: BatchLog = Rc::new(RefCell::new(Vec::new()));
    let sink = batches.clone();
    let callback = move |events: &[FileWatchEvent], _cx: &mut App| {
        sink.borrow_mut()
            .push((thread::current().id(), events.to_vec()));
    };
    let sub = if polling {
        ext.watch_file_polling(cx, path, callback)
    } else {
        ext.watch_file(cx, path, callback)
    }
    .expect("watch registration must succeed");
    (sub, batches)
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

fn wait_until_all_ready(
    app: &mut TestAppContext,
    subs: &[FileWatchSubscription],
    timeout: Duration,
) {
    let deadline = Instant::now() + timeout;
    loop {
        app.run_until_parked();
        if app.read(|cx| {
            subs.iter()
                .all(|sub| shell::file_watch_ready_for_tests(cx, sub))
        }) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {} file-watch subscriptions to confirm registration",
            subs.len()
        );
        thread::sleep(Duration::from_millis(2));
    }
}

fn expect_folder_limit_refused(
    app: &mut TestAppContext,
    ext: &Extension,
    path: PathBuf,
    polling: bool,
) {
    let batches: BatchLog = Rc::new(RefCell::new(Vec::new()));
    let sink = batches.clone();
    let result = app.update(|cx| {
        let cb = move |events: &[FileWatchEvent], _cx: &mut App| {
            sink.borrow_mut()
                .push((thread::current().id(), events.to_vec()));
        };
        if polling {
            ext.watch_file_polling(cx, path, cb)
        } else {
            ext.watch_file(cx, path, cb)
        }
    });
    match result {
        Err(err) => assert_eq!(err, FileWatchRefusal::FolderLimitReached),
        Ok(sub) => {
            wait_until(app, WAIT, || batches.borrow().len() == 1);
            assert_eq!(
                batches.borrow()[0].1,
                vec![FileWatchEvent::Refused(
                    FileWatchRefusal::FolderLimitReached
                )]
            );
            drop(sub);
        }
    }
}

#[gpui::test]
async fn batching_delivers_on_ui_thread_100ms_after_first_change_and_drop_stops_watch(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let ui_thread = thread::current().id();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["batch-dir"]);
    let file = dir.join("draft.note");
    backend.set_probe(&file, present(10, 1));

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), false));
    wait_until_ready(&mut app, &sub, WAIT);
    backend.wait_for_watch_count(&dir, 1, WAIT);

    // First change starts the 100 ms batch window.
    backend.emit(RawWatchEvent::Changed(file.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));

    // 50 ms after the first change: nothing delivered yet; a second change does NOT slide the window.
    clock.advance(Duration::from_millis(50));
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().is_empty());

    backend.emit(RawWatchEvent::Changed(file.clone()));
    clock.advance(Duration::from_millis(49));
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().is_empty());

    // 100 ms after the first change: one coalesced batch arrives on the UI thread.
    clock.advance(Duration::from_millis(1));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    {
        let recorded = batches.borrow();
        assert_eq!(recorded[0].0, ui_thread, "callback must run on UI thread");
        assert_eq!(recorded[0].1, vec![FileWatchEvent::Changed]);
    }

    // A later change starts a fresh 100 ms window.
    backend.emit(RawWatchEvent::Changed(file.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(99));
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().len() == 1);
    clock.advance(Duration::from_millis(1));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 2);
    assert_eq!(batches.borrow()[1].1, vec![FileWatchEvent::Changed]);

    // Dropping the subscription stops delivery and releases the folder watch.
    drop(sub);
    backend.wait_for_unwatch_count(&dir, 1, WAIT);
    backend.emit(RawWatchEvent::Changed(file));
    clock.advance(Duration::from_millis(200));
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().len() == 2);

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn paired_rename_reports_old_and_new_paths(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["rename-paired"]);
    let old_path = dir.join("chapter-1.note");
    let new_path = dir.join("chapter-2.note");
    backend.set_probe(&old_path, present(20, 1));

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, old_path.clone(), false));
    wait_until_ready(&mut app, &sub, WAIT);
    backend.wait_for_watch_count(&dir, 1, WAIT);

    backend.set_probe(&old_path, FileWatchProbe::Missing);
    backend.set_probe(&new_path, present(20, 1));
    backend.emit(RawWatchEvent::Renamed {
        from: old_path.clone(),
        to: new_path.clone(),
    });
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));

    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(
        batches.borrow()[0].1,
        vec![FileWatchEvent::Renamed {
            from: old_path,
            to: new_path,
        }]
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn unpaired_rename_rechecks_off_ui_thread_and_reports_removed_or_changed(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let ui_thread = thread::current().id();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["rename-unpaired"]);
    let file = dir.join("memo.note");
    backend.set_probe(&file, present(30, 1));

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), false));
    wait_until_ready(&mut app, &sub, WAIT);
    backend.wait_for_watch_count(&dir, 1, WAIT);

    // 1. Unpaired RenameFrom when file is gone -> rechecked off UI thread -> Removed.
    backend.set_probe(&file, FileWatchProbe::Missing);
    backend.emit(RawWatchEvent::RenamedFrom(file.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(batches.borrow()[0].1, vec![FileWatchEvent::Removed]);

    // 2. Unpaired RenameFrom when a file is present at batch time -> Changed.
    backend.set_probe(&file, present(35, 2));
    backend.emit(RawWatchEvent::RenamedFrom(file.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 2);
    assert_eq!(batches.borrow()[1].1, vec![FileWatchEvent::Changed]);

    // 3. Ambiguous RenameAny when absent -> Removed; when present -> Changed.
    backend.set_probe(&file, FileWatchProbe::Missing);
    backend.emit(RawWatchEvent::RenamedAny(file.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 3);
    assert_eq!(batches.borrow()[2].1, vec![FileWatchEvent::Removed]);

    backend.set_probe(&file, present(40, 3));
    backend.emit(RawWatchEvent::RenamedAny(file.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 4);
    assert_eq!(batches.borrow()[3].1, vec![FileWatchEvent::Changed]);

    let probe_threads = backend.probe_threads();
    assert!(
        !probe_threads.is_empty(),
        "unpaired renames must recheck the file via probe"
    );
    assert!(
        probe_threads.iter().all(|id| *id != ui_thread),
        "all file probes must run off the UI thread"
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn atomic_save_replace_reports_changed_and_keeps_watching(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["atomic-save"]);
    let file = dir.join("report.note");
    let temp = dir.join(".report.note.tmp");
    backend.set_probe(&file, present(10, 1));

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), false));
    wait_until_ready(&mut app, &sub, WAIT);
    backend.wait_for_watch_count(&dir, 1, WAIT);

    // Atomic save #1: paired rename from temp file over watched file -> Changed (not Renamed).
    backend.set_probe(&file, present(20, 2));
    backend.emit(RawWatchEvent::Renamed {
        from: temp,
        to: file.clone(),
    });
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(batches.borrow()[0].1, vec![FileWatchEvent::Changed]);

    // Atomic save #2: unpaired RenameTo onto watched file -> Changed.
    backend.set_probe(&file, present(30, 3));
    backend.emit(RawWatchEvent::RenamedTo(file.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 2);
    assert_eq!(batches.borrow()[1].1, vec![FileWatchEvent::Changed]);

    // Atomic save #3: remove + recreate inside the same 100 ms batch while file exists -> Changed.
    backend.set_probe(&file, present(40, 4));
    backend.emit(RawWatchEvent::Removed(file.clone()));
    backend.emit(RawWatchEvent::Changed(file.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 3);
    assert_eq!(batches.borrow()[2].1, vec![FileWatchEvent::Changed]);

    // Subsequent ordinary change is still seen on the same subscription.
    backend.set_probe(&file, present(50, 5));
    backend.emit(RawWatchEvent::Changed(file));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 4);
    assert_eq!(batches.borrow()[3].1, vec![FileWatchEvent::Changed]);
    assert_eq!(
        backend.watch_count(&dir),
        1,
        "parent folder watch must stay shared without re-registering"
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn delete_and_recreate_is_seen_again(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["delete-recreate"]);
    let file = dir.join("scratch.note");
    backend.set_probe(&file, present(12, 1));

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), false));
    wait_until_ready(&mut app, &sub, WAIT);
    backend.wait_for_watch_count(&dir, 1, WAIT);

    // Delete file while parent folder survives.
    backend.set_probe(&file, FileWatchProbe::Missing);
    backend.emit(RawWatchEvent::Removed(file.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(batches.borrow()[0].1, vec![FileWatchEvent::Removed]);
    assert!(
        backend.is_watching(&dir),
        "parent folder watch must remain active after file removal"
    );

    // Recreate file at the same path -> seen again as Changed.
    backend.set_probe(&file, present(24, 2));
    backend.emit(RawWatchEvent::Changed(file));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 2);
    assert_eq!(batches.borrow()[1].1, vec![FileWatchEvent::Changed]);

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn folder_going_away_delivers_folder_removed_and_recovers(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    // Case 1: backend reports removal of the watched folder itself.
    let dir_a = abs_path(&["gone-folder-a"]);
    let file_a = dir_a.join("note-a.note");
    backend.set_probe(&file_a, present(10, 1));
    let (sub_a, batches_a) = app.update(|cx| watch_recording(&ext, cx, file_a.clone(), false));
    wait_until_ready(&mut app, &sub_a, WAIT);
    backend.wait_for_watch_count(&dir_a, 1, WAIT);

    backend.set_probe(&file_a, FileWatchProbe::FolderMissing);
    backend.emit(RawWatchEvent::Removed(dir_a.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches_a.borrow().len() == 1);
    assert_eq!(batches_a.borrow()[0].1, vec![FileWatchEvent::FolderRemoved]);

    // FolderRemoved does not end the watch: the old native watch is released,
    // native events are ignored while unregistered, and recreating the folder
    // re-registers it and sends one Rescan.
    backend.wait_for_unwatch_count(&dir_a, 1, WAIT);
    backend.emit(RawWatchEvent::Changed(file_a.clone()));
    clock.advance(Duration::from_millis(200));
    assert_stays(&mut app, QUIET_WAIT, || batches_a.borrow().len() == 1);
    backend.set_probe(&file_a, present(20, 2));
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(5));
    backend.wait_for_watch_count(&dir_a, 2, WAIT);
    wait_until(&mut app, WAIT, || batches_a.borrow().len() == 2);
    assert_eq!(batches_a.borrow()[1].1, vec![FileWatchEvent::Rescan]);
    drop(sub_a);
    backend.wait_for_unwatch_count(&dir_a, 2, WAIT);

    // Case 2: backend reports file removal and probe discovers parent folder is gone.
    let dir_b = abs_path(&["gone-folder-b"]);
    let file_b = dir_b.join("note-b.note");
    backend.set_probe(&file_b, present(10, 1));
    let (sub_b, batches_b) = app.update(|cx| watch_recording(&ext, cx, file_b.clone(), false));
    wait_until_ready(&mut app, &sub_b, WAIT);
    backend.wait_for_watch_count(&dir_b, 1, WAIT);

    backend.set_probe(&file_b, FileWatchProbe::FolderMissing);
    backend.emit(RawWatchEvent::Removed(file_b.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches_b.borrow().len() == 1);
    assert_eq!(batches_b.borrow()[0].1, vec![FileWatchEvent::FolderRemoved]);
    backend.wait_for_unwatch_count(&dir_b, 1, WAIT);
    backend.set_probe(&file_b, present(20, 2));
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(5));
    backend.wait_for_watch_count(&dir_b, 2, WAIT);
    wait_until(&mut app, WAIT, || batches_b.borrow().len() == 2);
    assert_eq!(batches_b.borrow()[1].1, vec![FileWatchEvent::Rescan]);
    drop(sub_b);
    backend.wait_for_unwatch_count(&dir_b, 2, WAIT);

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn lost_events_deliver_one_rescan_scoped_to_affected_folder(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir_a = abs_path(&["rescan-a"]);
    let file_a = dir_a.join("a.note");
    let dir_b = abs_path(&["rescan-b"]);
    let file_b = dir_b.join("b.note");
    backend.set_probe(&file_a, present(10, 1));
    backend.set_probe(&file_b, present(10, 1));

    let (sub_a, batches_a) = app.update(|cx| watch_recording(&ext, cx, file_a.clone(), false));
    let (sub_b, batches_b) = app.update(|cx| watch_recording(&ext, cx, file_b.clone(), false));
    wait_until_ready(&mut app, &sub_a, WAIT);
    wait_until_ready(&mut app, &sub_b, WAIT);
    backend.wait_for_watch_count(&dir_a, 1, WAIT);
    backend.wait_for_watch_count(&dir_b, 1, WAIT);

    // Multiple lost-event signals for `dir_a` coalesce into one Rescan for `a`, none for `b`.
    backend.emit(RawWatchEvent::Changed(file_a.clone()));
    backend.emit(RawWatchEvent::Rescan {
        folder: Some(dir_a.clone()),
    });
    backend.emit(RawWatchEvent::Rescan {
        folder: Some(dir_a),
    });
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));

    wait_until(&mut app, WAIT, || batches_a.borrow().len() == 1);
    assert_eq!(batches_a.borrow()[0].1, vec![FileWatchEvent::Rescan]);
    assert_stays(&mut app, QUIET_WAIT, || batches_b.borrow().is_empty());

    // Global rescan reaches every watched folder with one Rescan each.
    backend.emit(RawWatchEvent::Rescan { folder: None });
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));

    wait_until(&mut app, WAIT, || {
        batches_a.borrow().len() == 2 && batches_b.borrow().len() == 1
    });
    assert_eq!(batches_a.borrow()[1].1, vec![FileWatchEvent::Rescan]);
    assert_eq!(batches_b.borrow()[0].1, vec![FileWatchEvent::Rescan]);

    // Subscription stays alive after Rescan.
    backend.emit(RawWatchEvent::Changed(file_a));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches_a.borrow().len() == 3);
    assert_eq!(batches_a.borrow()[2].1, vec![FileWatchEvent::Changed]);

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn event_flood_coalesces_to_one_rescan_instead_of_unbounded_queue(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["flood-dir"]);
    let file = dir.join("watched.note");
    backend.set_probe(&file, present(10, 1));

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), false));
    wait_until_ready(&mut app, &sub, WAIT);
    backend.wait_for_watch_count(&dir, 1, WAIT);

    // Flood well past any bounded raw-event queue before the 100 ms batch fires.
    backend.emit(RawWatchEvent::Changed(file.clone()));
    for i in 0..4_096 {
        backend.emit(RawWatchEvent::Changed(
            dir.join(format!("sibling-{i}.note")),
        ));
    }
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));

    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(
        batches.borrow()[0].1,
        vec![FileWatchEvent::Rescan],
        "event flood must collapse to one Rescan instead of buffering unboundedly"
    );

    // Subsequent normal change works after overflow recovery.
    backend.emit(RawWatchEvent::Changed(file));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 2);
    assert_eq!(batches.borrow()[1].1, vec![FileWatchEvent::Changed]);

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn folders_are_shared_between_subscriptions_and_released_when_last_drops(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext_a, ext_b) = app.update(|cx| {
        let (backend, clock, ext_a) = setup_fake_watch(cx);
        let ext_b = Extension::new(cx, "draw").unwrap();
        (backend, clock, ext_a, ext_b)
    });

    let dir = abs_path(&["shared-folder"]);
    let file_a = dir.join("a.note");
    let file_b = dir.join("b.sketch");
    let unwatched = dir.join("other.txt");
    backend.set_probe(&file_a, present(10, 1));
    backend.set_probe(&file_b, present(10, 1));

    let (sub_a1, batches_a1) = app.update(|cx| watch_recording(&ext_a, cx, file_a.clone(), false));
    let (sub_a2, batches_a2) = app.update(|cx| watch_recording(&ext_a, cx, file_a.clone(), false));
    let (sub_b, batches_b) = app.update(|cx| watch_recording(&ext_b, cx, file_b.clone(), false));
    wait_until_ready(&mut app, &sub_a1, WAIT);
    wait_until_ready(&mut app, &sub_a2, WAIT);
    wait_until_ready(&mut app, &sub_b, WAIT);
    backend.wait_for_watch_count(&dir, 1, WAIT);
    assert_stays(&mut app, QUIET_WAIT, || backend.watch_count(&dir) == 1);

    // Events route only to matching subscriptions; unwatched siblings are ignored.
    backend.emit(RawWatchEvent::Changed(unwatched));
    backend.emit(RawWatchEvent::Changed(file_a.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || {
        batches_a1.borrow().len() == 1 && batches_a2.borrow().len() == 1
    });
    assert_stays(&mut app, QUIET_WAIT, || batches_b.borrow().is_empty());

    backend.emit(RawWatchEvent::Changed(file_b));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches_b.borrow().len() == 1);
    assert_eq!(batches_a1.borrow().len(), 1);
    assert_eq!(batches_a2.borrow().len(), 1);

    // Dropping the first two subscriptions keeps the shared folder watched.
    drop(sub_a1);
    assert_stays(&mut app, QUIET_WAIT, || {
        backend.unwatch_count(&dir) == 0 && backend.is_watching(&dir)
    });
    drop(sub_a2);
    assert_stays(&mut app, QUIET_WAIT, || {
        backend.unwatch_count(&dir) == 0 && backend.is_watching(&dir)
    });

    // Dropping the final subscription releases the folder watch.
    drop(sub_b);
    backend.wait_for_unwatch_count(&dir, 1, WAIT);
    assert!(!backend.is_watching(&dir));

    // Re-subscribing watches the folder again cleanly.
    let (_sub_again, _) = app.update(|cx| watch_recording(&ext_a, cx, file_a, false));
    backend.wait_for_watch_count(&dir, 2, WAIT);

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn extension_limit_of_64_and_folder_limit_of_256_refuse_with_typed_errors(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, _clock, extensions) = app.update(|cx| {
        let (backend, clock, ext0) = setup_fake_watch(cx);
        let ext1 = Extension::new(cx, "ext-1").unwrap();
        let ext2 = Extension::new(cx, "ext-2").unwrap();
        let ext3 = Extension::new(cx, "ext-3").unwrap();
        let ext4 = Extension::new(cx, "ext-4").unwrap();
        (backend, clock, [ext0, ext1, ext2, ext3, ext4])
    });

    // Invalid paths (relative and root) are refused with a typed error.
    app.update(|cx| {
        assert_eq!(
            extensions[0]
                .watch_file(cx, PathBuf::from("relative/doc.note"), |_, _| {})
                .unwrap_err(),
            FileWatchRefusal::InvalidPath
        );
        assert_eq!(
            extensions[0]
                .watch_file(cx, root_path(), |_, _| {})
                .unwrap_err(),
            FileWatchRefusal::InvalidPath
        );
    });

    // 4 extensions x 64 distinct folders = 256 watched folders (hitting both limits).
    let mut held: Vec<FileWatchSubscription> = Vec::with_capacity(256);
    app.update(|cx| {
        for (ext_idx, ext) in extensions[..4].iter().enumerate() {
            for slot in 0..64 {
                let path = abs_path(&[&format!("limit-folder-{ext_idx}-{slot}"), "doc.note"]);
                let sub = ext
                    .watch_file(cx, path, |_, _| {})
                    .expect("subscription within 64-per-ext and 256-folder caps must succeed");
                held.push(sub);
            }
        }
    });
    wait_until_all_ready(&mut app, &held, WAIT);

    // 65th subscription on extensions[0] is refused even inside an already-watched folder.
    let shared_existing_folder = abs_path(&["limit-folder-0-0"]);
    app.update(|cx| {
        assert_eq!(
            extensions[0]
                .watch_file(cx, shared_existing_folder.join("second.note"), |_, _| {})
                .unwrap_err(),
            FileWatchRefusal::ExtensionLimitReached
        );
    });

    // 257th distinct folder on extensions[4] (which has 0 subscriptions) is refused with FolderLimitReached.
    let extra_folder_file = abs_path(&["limit-folder-257", "doc.note"]);
    expect_folder_limit_refused(&mut app, &extensions[4], extra_folder_file.clone(), false);

    // While at 256 folders, extensions[4] CAN still watch a file inside an already-watched folder.
    let (shared_sub, shared_batches) = app.update(|cx| {
        watch_recording(
            &extensions[4],
            cx,
            shared_existing_folder.join("shared.note"),
            false,
        )
    });
    wait_until_ready(&mut app, &shared_sub, WAIT);
    assert!(
        shared_batches.borrow().is_empty(),
        "sharing an existing watched folder must succeed at the 256-folder cap"
    );

    // Dropping the sole subscription for one folder frees both an ext slot and a folder slot.
    let freed_folder = abs_path(&["limit-folder-3-63"]);
    backend.wait_for_watch_count(&freed_folder, 1, WAIT);
    held.pop();
    backend.wait_for_unwatch_count(&freed_folder, 1, WAIT);

    let (new_folder_sub, new_folder_batches) =
        app.update(|cx| watch_recording(&extensions[4], cx, extra_folder_file, false));
    wait_until_ready(&mut app, &new_folder_sub, WAIT);
    assert!(
        new_folder_batches.borrow().is_empty(),
        "releasing a watched folder must allow a new distinct folder"
    );
    let (reused_ext_slot, reused_batches) = app.update(|cx| {
        watch_recording(
            &extensions[3],
            cx,
            shared_existing_folder.join("reused.note"),
            false,
        )
    });
    wait_until_ready(&mut app, &reused_ext_slot, WAIT);
    assert!(
        reused_batches.borrow().is_empty(),
        "releasing an extension subscription must allow a new one"
    );

    drop(shared_sub);
    drop(new_folder_sub);
    drop(reused_ext_slot);
    drop(held);

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn cancel_during_registration_releases_folder_and_delivers_no_events(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["cancel-register"]);
    let file = dir.join("race.note");
    backend.set_probe(&file, present(10, 1));

    let (entered_rx, release_tx) = backend.block_next_watch();
    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), false));

    // Confirm background registration has started and is blocked inside `watch_folder`.
    let registered_dir = entered_rx
        .recv_timeout(WAIT)
        .expect("registration must enter backend.watch_folder off the UI thread");
    assert_eq!(registered_dir, dir);

    // Drop the subscription BEFORE registration finishes.
    drop(sub);
    release_tx.send(Ok(())).unwrap();

    // The folder watch must be unwatched once registration completes, and no events may fire.
    backend.wait_for_unwatch_count(&dir, 1, WAIT);
    assert!(!backend.is_watching(&dir));

    backend.emit(RawWatchEvent::Changed(file));
    clock.advance(Duration::from_millis(200));
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().is_empty());

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn cancel_during_batch_and_before_ui_delivery_delivers_no_events(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    // 1. Drop during an active 100 ms batch window.
    let dir_a = abs_path(&["cancel-batch-a"]);
    let file_a = dir_a.join("mid-batch.note");
    backend.set_probe(&file_a, present(10, 1));

    let (sub_a, batches_a) = app.update(|cx| watch_recording(&ext, cx, file_a.clone(), false));
    wait_until_ready(&mut app, &sub_a, WAIT);
    backend.wait_for_watch_count(&dir_a, 1, WAIT);

    backend.emit(RawWatchEvent::Changed(file_a));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(50));
    drop(sub_a);
    clock.advance(Duration::from_millis(100));

    backend.wait_for_unwatch_count(&dir_a, 1, WAIT);
    assert_stays(&mut app, QUIET_WAIT, || batches_a.borrow().is_empty());

    // 2. Drop after the 100 ms batch fires on the worker thread, before the UI thread pumps it.
    let dir_b = abs_path(&["cancel-batch-b"]);
    let file_b = dir_b.join("queued-ui.note");
    backend.set_probe(&file_b, present(10, 1));

    let (sub_b, batches_b) = app.update(|cx| watch_recording(&ext, cx, file_b.clone(), false));
    wait_until_ready(&mut app, &sub_b, WAIT);
    backend.wait_for_watch_count(&dir_b, 1, WAIT);
    clock.wait_for_polled_sleep_matching(WAIT, |d| d >= Duration::from_secs(4));

    let probes_before = backend.probe_count(&file_b);
    backend.emit(RawWatchEvent::Changed(file_b.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    // Wait until the worker finishes the batch check and re-arms the 5 s timer (proving it
    // already published onto the UI channel) without pumping the UI thread yet.
    backend.wait_for_probe_count(&file_b, probes_before + 1, WAIT);
    clock.wait_for_polled_sleep_matching(WAIT, |d| d >= Duration::from_secs(4));
    drop(sub_b);

    backend.wait_for_unwatch_count(&dir_b, 1, WAIT);
    assert_stays(&mut app, QUIET_WAIT, || batches_b.borrow().is_empty());

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn polling_ticks_once_a_second_off_ui_thread_and_shares_limits(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let ui_thread = thread::current().id();
    let mut app = cx.new_app();
    let (backend, clock, ext, others) = app.update(|cx| {
        let (backend, clock, ext) = setup_fake_watch(cx);
        let others = [
            Extension::new(cx, "poll-1").unwrap(),
            Extension::new(cx, "poll-2").unwrap(),
            Extension::new(cx, "poll-3").unwrap(),
            Extension::new(cx, "poll-4").unwrap(),
        ];
        (backend, clock, ext, others)
    });

    let dir = abs_path(&["poll-mount"]);
    let file = dir.join("remote.note");
    backend.set_probe(&file, present(10, 1));

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), true));

    // Initial baseline probe runs off UI thread; polling does NOT register a native folder watch.
    wait_until_ready(&mut app, &sub, WAIT);
    backend.wait_for_probe_count(&file, 1, WAIT);
    clock.wait_for_polled_sleep(WAIT);
    assert_eq!(
        backend.total_watch_calls(),
        0,
        "polling subscription must not register a native folder watch"
    );

    // Mutate metadata; must NOT report at 999 ms, MUST report Changed at 1000 ms on UI thread.
    backend.set_probe(&file, present(25, 2));
    clock.advance(Duration::from_millis(999));
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().is_empty());

    clock.advance(Duration::from_millis(1));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(batches.borrow()[0].0, ui_thread);
    assert_eq!(batches.borrow()[0].1, vec![FileWatchEvent::Changed]);

    // Unchanged tick produces no callback.
    clock.wait_for_polled_sleep(WAIT);
    let probes = backend.probe_count(&file);
    clock.advance(Duration::from_secs(1));
    backend.wait_for_probe_count(&file, probes + 1, WAIT);
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().len() == 1);

    // File missing -> Removed on next 1 s tick.
    backend.set_probe(&file, FileWatchProbe::Missing);
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(1));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 2);
    assert_eq!(batches.borrow()[1].1, vec![FileWatchEvent::Removed]);

    // File recreated -> Changed on next 1 s tick.
    backend.set_probe(&file, present(5, 3));
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(1));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 3);
    assert_eq!(batches.borrow()[2].1, vec![FileWatchEvent::Changed]);

    // Parent folder missing -> FolderRemoved once, and polling continues waiting for return.
    backend.set_probe(&file, FileWatchProbe::FolderMissing);
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(1));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 4);
    assert_eq!(batches.borrow()[3].1, vec![FileWatchEvent::FolderRemoved]);

    let probes_while_missing = backend.probe_count(&file);
    clock.advance(Duration::from_secs(1));
    backend.wait_for_probe_count(&file, probes_while_missing + 1, WAIT);
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().len() == 4);
    backend.set_probe(&file, present(5, 4));
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(1));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 5);
    assert_eq!(batches.borrow()[4].1, vec![FileWatchEvent::Rescan]);
    drop(sub);

    assert!(
        backend.probe_threads().iter().all(|id| *id != ui_thread),
        "all polling probes must run off the UI thread"
    );

    // Polling counts against the same 64-per-extension and 256-folder limits.
    let mut held: Vec<FileWatchSubscription> = Vec::with_capacity(256);
    app.update(|cx| {
        // 63 native + 1 polling = 64 on `ext`.
        for i in 0..63 {
            let path = abs_path(&[&format!("mix-ext-0-{i}"), "f.note"]);
            held.push(ext.watch_file(cx, path, |_, _| {}).unwrap());
        }
        let poll_64 = abs_path(&["mix-ext-0-63", "f.note"]);
        held.push(ext.watch_file_polling(cx, poll_64, |_, _| {}).unwrap());

        assert_eq!(
            ext.watch_file_polling(cx, abs_path(&["mix-ext-0-0", "extra.note"]), |_, _| {})
                .unwrap_err(),
            FileWatchRefusal::ExtensionLimitReached
        );
        assert_eq!(
            ext.watch_file(cx, abs_path(&["mix-ext-0-0", "extra2.note"]), |_, _| {})
                .unwrap_err(),
            FileWatchRefusal::ExtensionLimitReached
        );

        // Fill remaining 192 distinct folders across `others[0..3]` (mixing polling on the last).
        for (idx, other) in others[..3].iter().enumerate() {
            for slot in 0..64 {
                let path = abs_path(&[&format!("mix-ext-{}-{slot}", idx + 1), "f.note"]);
                let sub = if idx == 2 && slot == 63 {
                    other.watch_file_polling(cx, path, |_, _| {}).unwrap()
                } else {
                    other.watch_file(cx, path, |_, _| {}).unwrap()
                };
                held.push(sub);
            }
        }
    });
    wait_until_all_ready(&mut app, &held, WAIT);

    // 257th distinct folder refused for both polling and native.
    expect_folder_limit_refused(
        &mut app,
        &others[3],
        abs_path(&["mix-folder-257", "f.note"]),
        true,
    );
    expect_folder_limit_refused(
        &mut app,
        &others[3],
        abs_path(&["mix-folder-257", "f.note"]),
        false,
    );

    drop(held);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn registration_batching_and_file_checks_run_off_ui_thread(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let ui_thread = thread::current().id();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["thread-check"]);
    let native_file = dir.join("native.note");
    let polled_file = dir.join("polled.note");
    backend.set_probe(&native_file, present(10, 1));
    backend.set_probe(&polled_file, present(10, 1));

    let (native_sub, native_batches) =
        app.update(|cx| watch_recording(&ext, cx, native_file.clone(), false));
    let (polled_sub, polled_batches) =
        app.update(|cx| watch_recording(&ext, cx, polled_file.clone(), true));

    wait_until_ready(&mut app, &native_sub, WAIT);
    wait_until_ready(&mut app, &polled_sub, WAIT);
    backend.wait_for_watch_count(&dir, 1, WAIT);
    backend.wait_for_probe_count(&polled_file, 1, WAIT);
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_secs(1));

    // Trigger native batching + file probe via unpaired rename.
    backend.set_probe(&native_file, FileWatchProbe::Missing);
    backend.emit(RawWatchEvent::RenamedFrom(native_file.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || native_batches.borrow().len() == 1);

    // Trigger polling probe + delivery on the 1 s tick.
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_secs(1));
    backend.set_probe(&polled_file, present(99, 2));
    clock.advance(Duration::from_secs(1));
    wait_until(&mut app, WAIT, || polled_batches.borrow().len() == 1);

    drop(native_sub);
    drop(polled_sub);
    backend.wait_for_unwatch_count(&dir, 1, WAIT);

    // Verify every background phase ran off the UI thread.
    let watch_threads = backend.watch_threads();
    let unwatch_threads = backend.unwatch_threads();
    let probe_threads = backend.probe_threads();
    let sleep_calls = clock.sleep_calls();

    assert!(!watch_threads.is_empty());
    assert!(!unwatch_threads.is_empty());
    assert!(!probe_threads.is_empty());
    assert!(!sleep_calls.is_empty());

    assert!(
        watch_threads.iter().all(|id| *id != ui_thread),
        "watch_folder registration must run off the UI thread"
    );
    assert!(
        unwatch_threads.iter().all(|id| *id != ui_thread),
        "unwatch_folder must run off the UI thread"
    );
    assert!(
        probe_threads.iter().all(|id| *id != ui_thread),
        "file checks/probes must run off the UI thread"
    );
    assert!(
        sleep_calls.iter().all(|(_, id)| *id != ui_thread),
        "batching and polling timers must run off the UI thread"
    );

    // Verify callbacks ran ON the UI thread.
    assert_eq!(native_batches.borrow()[0].0, ui_thread);
    assert_eq!(polled_batches.borrow()[0].0, ui_thread);

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn yard_never_reloads_or_changes_document_path_on_watch_events(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let data_file = yard_paths::Paths::under(home.path()).data_file();
    let mut app = cx.new_app();

    let reopened: Rc<RefCell<Vec<Vec<PathBuf>>>> = Rc::new(RefCell::new(Vec::new()));
    let reopened_sink = reopened.clone();

    let (backend, clock, ext) = app.update(|cx| {
        let (backend, clock, ext) = setup_fake_watch(cx);
        shell::install_recent_documents_for_tests(cx);
        shell::set_data_file(cx, data_file);
        ext.on_open_files(cx, &["note"], move |paths, _| {
            reopened_sink.borrow_mut().push(paths.to_vec());
        });
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        (backend, clock, ext)
    });

    let window = {
        let __yard_open =
            app.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        app.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        app.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    app.run_until_parked();

    let dir = abs_path(&["no-auto-reload"]);
    let original = dir.join("active.note");
    let renamed = dir.join("moved.note");
    backend.set_probe(&original, present(10, 1));

    // Record as recent AND track as dirty unsaved document.
    app.update(|cx| ext.record_recent_document(cx, original.clone()));
    let initial_recents = app.read(shell::recent_documents).await;
    assert_eq!(initial_recents.len(), 1);
    assert_eq!(initial_recents[0].path, original);

    let tracked = window
        .update(&mut app, |_, window, cx| {
            let doc = ext.track_document(window, cx, "active.note", |_, _| {
                gpui::Task::ready(SaveResult::Saved)
            });
            doc.set_dirty(cx);
            doc
        })
        .unwrap();

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, original.clone(), false));
    wait_until_ready(&mut app, &sub, WAIT);
    backend.wait_for_watch_count(&dir, 1, WAIT);

    // Emit Changed, Removed, and paired Renamed.
    backend.emit(RawWatchEvent::Changed(original.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);

    backend.set_probe(&original, FileWatchProbe::Missing);
    backend.set_probe(&renamed, present(10, 1));
    backend.emit(RawWatchEvent::Renamed {
        from: original.clone(),
        to: renamed.clone(),
    });
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 2);

    // YARD must not reload, touch recent_documents, clear dirty state, or retarget the watch.
    assert!(
        reopened.borrow().is_empty(),
        "watch events must never trigger on_open_files reload"
    );
    let recents_after = app.read(shell::recent_documents).await;
    assert_eq!(
        recents_after
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>(),
        vec![original.clone()],
        "watch events must never modify recent document paths"
    );
    assert!(
        app.read(|cx| tracked.is_dirty(cx)),
        "watch events must never alter unsaved document state"
    );

    // Changes to the rename destination do NOT fire on the original subscription.
    backend.emit(RawWatchEvent::Changed(renamed));
    clock.advance(Duration::from_millis(200));
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().len() == 2);

    // Recreating/changing the original path still fires on the original subscription.
    backend.set_probe(&original, present(15, 2));
    backend.emit(RawWatchEvent::Changed(original));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 3);
    assert_eq!(batches.borrow()[2].1, vec![FileWatchEvent::Changed]);

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn real_backend_sees_two_atomic_replaces_and_a_change_in_temp_folder(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let ui_thread = thread::current().id();
    let temp = tempfile::tempdir().unwrap();
    let target = temp.path().join("document.note");
    fs::write(&target, b"initial").unwrap();

    // Real backend and real clock (do NOT install fake seams).
    let mut app = cx.new_app();
    let ext = app.update(|cx| {
        init_shell_base(cx);
        Extension::new(cx, "notes").unwrap()
    });

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, target.clone(), false));

    let real_wait = Duration::from_secs(12);
    // Wait for confirmed background registration instead of sleeping blindly.
    wait_until_ready(&mut app, &sub, real_wait);
    app.run_until_parked();
    let baseline = batches.borrow().len();

    // Atomic replace #1: write temp sibling and rename over target.
    let tmp1 = temp.path().join(".document.note.tmp1");
    fs::write(&tmp1, b"atomic-replace-1").unwrap();
    fs::rename(&tmp1, &target).unwrap();
    wait_until(&mut app, real_wait, || {
        batches.borrow()[baseline..]
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Changed))
    });
    let after_replace_1 = batches.borrow().len();

    // Atomic replace #2: a second temp-file rename over target must still be watched.
    let tmp2 = temp.path().join(".document.note.tmp2");
    fs::write(&tmp2, b"atomic-replace-2").unwrap();
    fs::rename(&tmp2, &target).unwrap();
    wait_until(&mut app, real_wait, || {
        batches.borrow()[after_replace_1..]
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Changed))
    });
    let after_replace_2 = batches.borrow().len();

    // Direct modification after two atomic replaces must still be seen.
    fs::write(&target, b"direct-edit-after-replaces").unwrap();
    wait_until(&mut app, real_wait, || {
        batches.borrow()[after_replace_2..]
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Changed))
    });

    assert!(
        batches.borrow().iter().all(|(id, _)| *id == ui_thread),
        "real backend callbacks must arrive on the UI thread"
    );

    drop(sub);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn native_thirty_second_check_reports_unreported_changes_and_removal_off_ui_thread(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let ui_thread = thread::current().id();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["thirty-second-check"]);
    let file = dir.join("doc.note");
    backend.set_probe(&file, present_with_id(10, 1, 1, 100));

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), false));
    wait_until_ready(&mut app, &sub, WAIT);
    backend.wait_for_watch_count(&dir, 1, WAIT);
    clock.wait_for_polled_sleep_matching(WAIT, |d| d >= Duration::from_secs(29));

    // 1. Nothing changed at 30 s -> check runs off UI thread, nothing delivered.
    let probes = backend.probe_count(&file);
    clock.advance(Duration::from_secs(30));
    backend.wait_for_probe_count(&file, probes + 1, WAIT);
    clock.wait_for_polled_sleep_matching(WAIT, |d| d >= Duration::from_secs(29));
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().is_empty());

    // 2. Size differs (backend never reports an event): quiet at 29999 ms, Changed at 30000 ms.
    backend.set_probe(&file, present_with_id(25, 1, 1, 100));
    clock.advance(Duration::from_millis(29_999));
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().is_empty());
    clock.advance(Duration::from_millis(1));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(batches.borrow()[0].0, ui_thread);
    assert_eq!(batches.borrow()[0].1, vec![FileWatchEvent::Changed]);

    // 3. Modification time differs (same size and identity, no backend event) -> Changed.
    clock.wait_for_polled_sleep_matching(WAIT, |d| d >= Duration::from_secs(29));
    backend.set_probe(&file, present_with_id(25, 2, 1, 100));
    clock.advance(Duration::from_secs(30));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 2);
    assert_eq!(batches.borrow()[1].0, ui_thread);
    assert_eq!(batches.borrow()[1].1, vec![FileWatchEvent::Changed]);

    // 4. Identity differs (same size and modification time, no backend event) -> Changed.
    clock.wait_for_polled_sleep_matching(WAIT, |d| d >= Duration::from_secs(29));
    backend.set_probe(&file, present_with_id(25, 2, 1, 101));
    clock.advance(Duration::from_secs(30));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 3);
    assert_eq!(batches.borrow()[2].0, ui_thread);
    assert_eq!(batches.borrow()[2].1, vec![FileWatchEvent::Changed]);

    // 5. File becomes absent (no backend event) -> Removed.
    clock.wait_for_polled_sleep_matching(WAIT, |d| d >= Duration::from_secs(29));
    backend.set_probe(&file, FileWatchProbe::Missing);
    clock.advance(Duration::from_secs(30));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 4);
    assert_eq!(batches.borrow()[3].0, ui_thread);
    assert_eq!(batches.borrow()[3].1, vec![FileWatchEvent::Removed]);

    // 6. Still absent at the next 30 s check -> no duplicate delivery.
    clock.wait_for_polled_sleep_matching(WAIT, |d| d >= Duration::from_secs(29));
    let probes = backend.probe_count(&file);
    clock.advance(Duration::from_secs(30));
    backend.wait_for_probe_count(&file, probes + 1, WAIT);
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().len() == 4);

    assert!(
        backend.probe_threads().iter().all(|id| *id != ui_thread),
        "all 30-second checks must run off the UI thread"
    );

    drop(sub);
    backend.wait_for_unwatch_count(&dir, 1, WAIT);
    app.quit();
    app.run_until_parked();
}

#[cfg(unix)]
#[gpui::test]
async fn real_symlink_alias_removed_or_retargeted_releases_old_folder(cx: &mut TestAppContext) {
    use std::os::unix::fs::symlink;

    cx.executor().allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let real_wait = Duration::from_secs(12);

    let mut app = cx.new_app();
    let ext = app.update(|cx| {
        init_shell_base(cx);
        Extension::new(cx, "notes").unwrap()
    });

    // Subcase 1: symlink alias removed while target folder and file stay intact.
    let real_a = temp.path().join("real-a");
    fs::create_dir(&real_a).unwrap();
    let target_a = real_a.join("doc.note");
    fs::write(&target_a, b"initial-a").unwrap();
    let alias_rm = temp.path().join("alias-remove");
    symlink(&real_a, &alias_rm).unwrap();

    let (sub_rm, batches_rm) =
        app.update(|cx| watch_recording(&ext, cx, alias_rm.join("doc.note"), false));
    wait_until_ready(&mut app, &sub_rm, real_wait);

    fs::remove_file(&alias_rm).unwrap();
    wait_until(&mut app, real_wait, || {
        batches_rm
            .borrow()
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::FolderRemoved))
    });
    let count_after_rm = batches_rm.borrow().len();
    fs::write(&target_a, b"edited-after-unlink").unwrap();
    assert_stays(&mut app, Duration::from_millis(300), || {
        batches_rm.borrow().len() == count_after_rm
    });
    drop(sub_rm);

    // Subcase 2: symlink alias atomically retargeted to another existing folder.
    let real_b = temp.path().join("real-b");
    let real_c = temp.path().join("real-c");
    fs::create_dir(&real_b).unwrap();
    fs::create_dir(&real_c).unwrap();
    let target_b = real_b.join("doc.note");
    let target_c = real_c.join("doc.note");
    fs::write(&target_b, b"initial-b").unwrap();
    fs::write(&target_c, b"initial-c").unwrap();
    let alias_rt = temp.path().join("alias-retarget");
    symlink(&real_b, &alias_rt).unwrap();

    let (sub_rt, batches_rt) =
        app.update(|cx| watch_recording(&ext, cx, alias_rt.join("doc.note"), false));
    wait_until_ready(&mut app, &sub_rt, real_wait);

    let alias_tmp = temp.path().join("alias-retarget-tmp");
    symlink(&real_c, &alias_tmp).unwrap();
    fs::rename(&alias_tmp, &alias_rt).unwrap();

    wait_until(&mut app, real_wait, || {
        batches_rt
            .borrow()
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::FolderRemoved))
    });
    wait_until(&mut app, real_wait, || {
        batches_rt
            .borrow()
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Rescan))
    });
    let count_after_rt = batches_rt.borrow().len();
    fs::write(&target_b, b"edited-old-target").unwrap();
    assert_stays(&mut app, Duration::from_millis(300), || {
        batches_rt.borrow().len() == count_after_rt
    });
    fs::write(&target_c, b"edited-new-target").unwrap();
    wait_until(&mut app, real_wait, || {
        batches_rt.borrow()[count_after_rt..]
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Changed))
    });
    drop(sub_rt);

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn real_watched_folder_replaced_quickly_recovers(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let real_wait = Duration::from_secs(12);

    let watched = temp.path().join("watched");
    let replacement = temp.path().join("replacement");
    let moved_aside = temp.path().join("watched-old");
    fs::create_dir(&watched).unwrap();
    fs::create_dir(&replacement).unwrap();
    fs::write(watched.join("doc.note"), b"original").unwrap();
    fs::write(replacement.join("doc.note"), b"replacement").unwrap();

    let mut app = cx.new_app();
    let ext = app.update(|cx| {
        init_shell_base(cx);
        Extension::new(cx, "notes").unwrap()
    });

    let (sub, batches) =
        app.update(|cx| watch_recording(&ext, cx, watched.join("doc.note"), false));
    wait_until_ready(&mut app, &sub, real_wait);

    // Replace the watched folder immediately so the path exists continuously with a new identity.
    fs::rename(&watched, &moved_aside).unwrap();
    fs::rename(&replacement, &watched).unwrap();

    wait_until(&mut app, real_wait, || {
        batches
            .borrow()
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::FolderRemoved))
    });
    wait_until(&mut app, real_wait, || {
        batches
            .borrow()
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Rescan))
    });
    let count_after_rescan = batches.borrow().len();
    fs::write(moved_aside.join("doc.note"), b"edit-old").unwrap();
    assert_stays(&mut app, Duration::from_millis(300), || {
        batches.borrow().len() == count_after_rescan
    });
    fs::write(watched.join("doc.note"), b"edit-new").unwrap();
    wait_until(&mut app, real_wait, || {
        batches.borrow()[count_after_rescan..]
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Changed))
    });

    drop(sub);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn real_ancestor_move_releases_old_folder(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let real_wait = Duration::from_secs(12);

    let ancestor = temp.path().join("ancestor");
    let nested = ancestor.join("nested");
    let moved_ancestor = temp.path().join("ancestor-moved");
    fs::create_dir_all(&nested).unwrap();
    fs::write(nested.join("doc.note"), b"initial").unwrap();

    let mut app = cx.new_app();
    let ext = app.update(|cx| {
        init_shell_base(cx);
        Extension::new(cx, "notes").unwrap()
    });

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, nested.join("doc.note"), false));
    wait_until_ready(&mut app, &sub, real_wait);

    // Move an ancestor directory; the watched child inode stays intact at a new path.
    let moved = fs::rename(&ancestor, &moved_ancestor);
    #[cfg(not(windows))]
    moved.unwrap();
    #[cfg(windows)]
    let (sub, batches) = match moved {
        Ok(()) => (sub, batches),
        Err(error) => {
            // YARD#38: ReadDirectoryChangesW holds a handle on `nested`. Windows
            // refuses an ancestor rename with an open descendant, even with
            // FILE_SHARE_DELETE. This is an OS refusal, not a lost subscription.
            assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
            assert_eq!(error.raw_os_error(), Some(5));
            assert!(nested.join("doc.note").exists());
            assert!(!moved_ancestor.exists());
            assert!(batches.borrow().is_empty());
            fs::write(nested.join("doc.note"), b"changed-after-refused-move").unwrap();
            wait_until(&mut app, real_wait, || {
                batches
                    .borrow()
                    .iter()
                    .any(|(_, events)| events.contains(&FileWatchEvent::Changed))
            });
            assert!(
                batches
                    .borrow()
                    .iter()
                    .all(|(_, events)| !events.contains(&FileWatchEvent::FolderRemoved))
            );

            // Release the native handle, then use the contract's polling mode,
            // which holds no directory handle. The same real ancestor move must
            // now succeed, report FolderRemoved, and terminate delivery below.
            drop(sub);
            let deadline = Instant::now() + real_wait;
            while app.read(shell::file_watch_worker_running_for_tests) {
                app.run_until_parked();
                assert!(
                    Instant::now() < deadline,
                    "native watch worker must release its handle"
                );
                thread::sleep(Duration::from_millis(2));
            }
            let (sub, batches) =
                app.update(|cx| watch_recording(&ext, cx, nested.join("doc.note"), true));
            wait_until_ready(&mut app, &sub, real_wait);
            fs::rename(&ancestor, &moved_ancestor).unwrap();
            (sub, batches)
        }
    };

    // inotify does not report an ancestor's move; the 30 s check does.
    #[cfg(target_os = "linux")]
    let removed_wait = Duration::from_secs(40);
    #[cfg(not(target_os = "linux"))]
    let removed_wait = real_wait;
    wait_until(&mut app, removed_wait, || {
        batches
            .borrow()
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::FolderRemoved))
    });
    let count_after_end = batches.borrow().len();
    fs::write(
        moved_ancestor.join("nested").join("doc.note"),
        b"after-move",
    )
    .unwrap();
    assert_stays(&mut app, Duration::from_millis(300), || {
        batches.borrow().len() == count_after_end
    });

    // The Windows fallback polls once a second; observe past a polling tick too.
    #[cfg(windows)]
    assert_stays(&mut app, Duration::from_millis(1200), || {
        batches.borrow().len() == count_after_end
    });

    drop(sub);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn quota_counts_two_paths_to_one_folder_once_at_256_limit(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, extensions) = app.update(|cx| {
        let (backend, clock, ext0) = setup_fake_watch(cx);
        let ext1 = Extension::new(cx, "q-ext-1").unwrap();
        let ext2 = Extension::new(cx, "q-ext-2").unwrap();
        let ext3 = Extension::new(cx, "q-ext-3").unwrap();
        let ext4 = Extension::new(cx, "q-ext-4").unwrap();
        (backend, clock, [ext0, ext1, ext2, ext3, ext4])
    });

    let real_dir = abs_path(&["quota-physical-0"]);
    let alias_dir = abs_path(&["quota-alias-0"]);
    backend.set_resolved_folder(&alias_dir, &real_dir);

    // Register 256 requested paths where two (`real_dir` and `alias_dir`) resolve to one folder:
    // that occupies only 255 physical folders.
    let mut held: Vec<FileWatchSubscription> = Vec::with_capacity(256);
    app.update(|cx| {
        held.push(
            extensions[0]
                .watch_file(cx, real_dir.join("a.note"), |_, _| {})
                .unwrap(),
        );
        held.push(
            extensions[0]
                .watch_file(cx, alias_dir.join("b.note"), |_, _| {})
                .unwrap(),
        );
        for slot in 2..64 {
            let path = abs_path(&[&format!("quota-dir-0-{slot}"), "doc.note"]);
            held.push(extensions[0].watch_file(cx, path, |_, _| {}).unwrap());
        }
        for (ext_idx, ext) in extensions[1..4].iter().enumerate() {
            for slot in 0..64 {
                let path = abs_path(&[&format!("quota-dir-{}-{slot}", ext_idx + 1), "doc.note"]);
                held.push(ext.watch_file(cx, path, |_, _| {}).unwrap());
            }
        }
    });
    wait_until_all_ready(&mut app, &held, WAIT);
    assert_eq!(
        backend.watch_count(&real_dir),
        1,
        "two paths to the same folder must share one backend folder watch"
    );

    // Because only 255 physical folders are used, a 256th distinct physical folder MUST succeed.
    let folder_256 = abs_path(&["quota-dir-256"]);
    let (sub_256, batches_256) =
        app.update(|cx| watch_recording(&extensions[4], cx, folder_256.join("doc.note"), false));
    wait_until_ready(&mut app, &sub_256, WAIT);
    assert!(
        batches_256.borrow().is_empty(),
        "256th distinct physical folder must succeed when two earlier paths share one folder"
    );

    // Now at 256 physical folders: another alias to `real_dir` STILL succeeds and delivers events.
    let alias_dir_2 = abs_path(&["quota-alias-0-second"]);
    backend.set_resolved_folder(&alias_dir_2, &real_dir);
    let alias_2_file = alias_dir_2.join("c.note");
    backend.set_probe(&real_dir.join("c.note"), present(12, 1));
    let (alias_2_sub, alias_2_batches) =
        app.update(|cx| watch_recording(&extensions[4], cx, alias_2_file, false));
    wait_until_ready(&mut app, &alias_2_sub, WAIT);
    assert_eq!(backend.watch_count(&real_dir), 1);

    backend.set_probe(&real_dir.join("c.note"), present(24, 2));
    backend.emit(RawWatchEvent::Changed(real_dir.join("c.note")));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || alias_2_batches.borrow().len() == 1);
    assert_eq!(alias_2_batches.borrow()[0].1, vec![FileWatchEvent::Changed]);

    // A 257th distinct physical folder IS refused with FolderLimitReached.
    expect_folder_limit_refused(
        &mut app,
        &extensions[4],
        abs_path(&["quota-dir-257", "doc.note"]),
        false,
    );

    drop(alias_2_sub);
    drop(sub_256);
    drop(held);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn case_sensitivity_follows_volume_and_renames_keep_caller_paths(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    // 1. Case-insensitive volume: `Memo.note` reaches a watch of `memo.note`,
    //    and rename events keep the caller's path spelling.
    let dir_ci = abs_path(&["case-insensitive"]);
    let caller_ci = dir_ci.join("memo.note");
    let event_ci_upper = dir_ci.join("Memo.note");
    let renamed_ci = dir_ci.join("Saved.note");
    backend.set_case_sensitive(&dir_ci, false);
    backend.set_probe(&caller_ci, present(10, 1));

    let (sub_ci, batches_ci) = app.update(|cx| watch_recording(&ext, cx, caller_ci.clone(), false));
    wait_until_ready(&mut app, &sub_ci, WAIT);

    backend.set_probe(&caller_ci, present(20, 2));
    backend.emit(RawWatchEvent::Changed(event_ci_upper.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches_ci.borrow().len() == 1);
    assert_eq!(batches_ci.borrow()[0].1, vec![FileWatchEvent::Changed]);

    backend.set_probe(&caller_ci, FileWatchProbe::Missing);
    backend.set_probe(&renamed_ci, present(20, 2));
    backend.emit(RawWatchEvent::Renamed {
        from: event_ci_upper,
        to: renamed_ci.clone(),
    });
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches_ci.borrow().len() == 2);
    assert_eq!(
        batches_ci.borrow()[1].1,
        vec![FileWatchEvent::Renamed {
            from: caller_ci,
            to: renamed_ci,
        }],
        "rename events on case-insensitive volumes must keep the caller's path spelling"
    );

    // Also verify alias folder prefix is preserved on rename in a case-insensitive volume.
    let real_ci = abs_path(&["case-insensitive-real"]);
    let alias_ci = abs_path(&["case-insensitive-alias"]);
    backend.set_resolved_folder(&alias_ci, &real_ci);
    backend.set_case_sensitive(&real_ci, false);
    backend.set_probe(&real_ci.join("memo.note"), present(10, 1));
    let (sub_alias, batches_alias) =
        app.update(|cx| watch_recording(&ext, cx, alias_ci.join("memo.note"), false));
    wait_until_ready(&mut app, &sub_alias, WAIT);

    backend.set_probe(&real_ci.join("memo.note"), FileWatchProbe::Missing);
    backend.emit(RawWatchEvent::Renamed {
        from: real_ci.join("Memo.note"),
        to: real_ci.join("Final.note"),
    });
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches_alias.borrow().len() == 1);
    assert_eq!(
        batches_alias.borrow()[0].1,
        vec![FileWatchEvent::Renamed {
            from: alias_ci.join("memo.note"),
            to: alias_ci.join("Final.note"),
        }]
    );

    // 2. Case-sensitive volume: `Memo.note` does NOT reach `memo.note`; exact `memo.note` does.
    let dir_cs = abs_path(&["case-sensitive"]);
    let caller_cs = dir_cs.join("memo.note");
    let event_cs_upper = dir_cs.join("Memo.note");
    backend.set_case_sensitive(&dir_cs, true);
    backend.set_probe(&caller_cs, present(10, 1));

    let (sub_cs, batches_cs) = app.update(|cx| watch_recording(&ext, cx, caller_cs.clone(), false));
    wait_until_ready(&mut app, &sub_cs, WAIT);

    backend.emit(RawWatchEvent::Changed(event_cs_upper.clone()));
    backend.emit(RawWatchEvent::Renamed {
        from: event_cs_upper,
        to: dir_cs.join("Other.note"),
    });
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    assert_stays(&mut app, QUIET_WAIT, || batches_cs.borrow().is_empty());

    backend.set_probe(&caller_cs, present(30, 3));
    backend.emit(RawWatchEvent::Changed(caller_cs));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches_cs.borrow().len() == 1);
    assert_eq!(batches_cs.borrow()[0].1, vec![FileWatchEvent::Changed]);

    drop(sub_ci);
    drop(sub_alias);
    drop(sub_cs);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn paired_rename_followed_by_new_file_with_old_name_in_same_batch_delivers_both(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["rename-then-new"]);
    let draft = dir.join("draft.note");
    let saved = dir.join("saved.note");
    backend.set_probe(&draft, present_with_id(10, 1, 1, 10));

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, draft.clone(), false));
    wait_until_ready(&mut app, &sub, WAIT);

    // Same 100 ms batch: `draft.note` -> `saved.note` (paired), then a new `draft.note` is created.
    backend.set_probe(&saved, present_with_id(10, 1, 1, 10));
    backend.set_probe(&draft, present_with_id(25, 2, 1, 20));
    backend.emit(RawWatchEvent::Renamed {
        from: draft.clone(),
        to: saved.clone(),
    });
    backend.emit(RawWatchEvent::Changed(draft.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));

    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(
        batches.borrow()[0].1,
        vec![
            FileWatchEvent::Renamed {
                from: draft,
                to: saved,
            },
            FileWatchEvent::Changed,
        ]
    );

    drop(sub);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn slow_drive_probe_never_stalls_unrelated_watch_or_drop_release(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    // Part 1: Polling probe held pending while unrelated native watch delivers on time
    // and a dropped watch releases immediately.
    let local_dir = abs_path(&["slow-drive-local"]);
    let local_file = local_dir.join("fast.note");
    let drop_dir = abs_path(&["slow-drive-droppable"]);
    let drop_file = drop_dir.join("drop.note");
    let remote_dir = abs_path(&["slow-drive-remote-poll"]);
    let remote_file = remote_dir.join("slow.note");

    backend.set_probe(&local_file, present(10, 1));
    backend.set_probe(&drop_file, present(10, 1));
    backend.set_probe(&remote_file, present(10, 1));

    let (local_sub, local_batches) =
        app.update(|cx| watch_recording(&ext, cx, local_file.clone(), false));
    let (drop_sub, _drop_batches) =
        app.update(|cx| watch_recording(&ext, cx, drop_file.clone(), false));
    let (slow_poll_sub, slow_poll_batches) =
        app.update(|cx| watch_recording(&ext, cx, remote_file.clone(), true));

    wait_until_ready(&mut app, &local_sub, WAIT);
    wait_until_ready(&mut app, &drop_sub, WAIT);
    wait_until_ready(&mut app, &slow_poll_sub, WAIT);
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_secs(1));

    // Gate the next polling probe on the slow drive and trigger the 1-second tick.
    let (poll_entered_rx, poll_release_tx) = backend.block_next_probe(&remote_file);
    clock.advance(Duration::from_secs(1));
    let blocked_path = poll_entered_rx
        .recv_timeout(WAIT)
        .expect("slow drive polling probe must start off the UI thread");
    assert_eq!(blocked_path, remote_file);

    // While the remote poll is STILL blocked:
    // (a) Unrelated local watch delivers within its 100 ms batch window.
    backend.set_probe(&local_file, present(20, 2));
    backend.emit(RawWatchEvent::Changed(local_file.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || local_batches.borrow().len() == 1);
    assert_eq!(local_batches.borrow()[0].1, vec![FileWatchEvent::Changed]);

    // (b) Dropping an unrelated watch releases its backend folder watch immediately.
    drop(drop_sub);
    backend.wait_for_unwatch_count(&drop_dir, 1, WAIT);

    // (c) Dropping the stalled polling subscription releases immediately; late return delivers nothing.
    drop(slow_poll_sub);
    let _ = poll_release_tx.send(present(99, 9));
    assert_stays(&mut app, QUIET_WAIT, || {
        slow_poll_batches.borrow().is_empty()
    });

    // Part 2: Native 30-second check held pending while unrelated watch delivers and drop releases.
    // Stagger `remote_native_file` so `local_file`'s own 30-second check completes before we block
    // `remote_native_file` and mutate `local_file` (otherwise both 30-second checks fire on the
    // same tick and `local_file`'s periodic check can race with the emitted change).
    clock.wait_for_polled_sleep_matching(WAIT, |d| d >= Duration::from_secs(29));
    clock.advance(Duration::from_secs(29));

    let remote_native_dir = abs_path(&["slow-drive-remote-native"]);
    let remote_native_file = remote_native_dir.join("slow-native.note");
    backend.set_probe(&remote_native_file, present(10, 1));
    let (slow_native_sub, slow_native_batches) =
        app.update(|cx| watch_recording(&ext, cx, remote_native_file.clone(), false));
    wait_until_ready(&mut app, &slow_native_sub, WAIT);

    // Let `local_file`'s 30-second check fire cleanly (1 s remaining on the existing 31.1 s timer)
    // so its next check is 30 s out (t = 61.1 s), while `remote_native_file` is due at t = 60.1 s.
    clock.wait_for_polled_sleep(WAIT);
    let local_probes = backend.probe_count(&local_file);
    clock.advance(Duration::from_secs(1));
    backend.wait_for_probe_count(&local_file, local_probes + 1, WAIT);
    clock.wait_for_polled_sleep_matching(WAIT, |d| d >= Duration::from_secs(28));

    let (check_entered_rx, check_release_tx) = backend.block_next_probe(&remote_native_file);
    clock.advance(Duration::from_secs(29));
    let blocked_native = check_entered_rx
        .recv_timeout(WAIT)
        .expect("slow drive 30-second check must enter probe");
    assert_eq!(blocked_native, remote_native_file);

    // While the 30-second check is STILL blocked: unrelated watch delivers on time...
    backend.set_probe(&local_file, present(30, 3));
    backend.emit(RawWatchEvent::Changed(local_file));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || local_batches.borrow().len() == 2);
    assert_eq!(local_batches.borrow()[1].1, vec![FileWatchEvent::Changed]);

    // ...and dropping the stalled native subscription unwatches its folder at once.
    drop(slow_native_sub);
    backend.wait_for_unwatch_count(&remote_native_dir, 1, WAIT);
    let _ = check_release_tx.send(present(77, 7));
    assert_stays(&mut app, QUIET_WAIT, || {
        slow_native_batches.borrow().is_empty()
    });

    drop(local_sub);
    backend.wait_for_unwatch_count(&local_dir, 1, WAIT);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn polling_detects_replacement_with_same_size_and_mtime_but_different_identity(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["poll-identity"]);
    let file = dir.join("replaced.note");
    backend.set_probe(&file, present_with_id(42, 100, 7, 1001));

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), true));
    wait_until_ready(&mut app, &sub, WAIT);
    clock.wait_for_polled_sleep(WAIT);

    // Identical size, mtime, and identity -> no event.
    let probes = backend.probe_count(&file);
    clock.advance(Duration::from_secs(1));
    backend.wait_for_probe_count(&file, probes + 1, WAIT);
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().is_empty());

    // Exact same size (42) and mtime (100), different file id -> Changed.
    clock.wait_for_polled_sleep(WAIT);
    backend.set_probe(&file, present_with_id(42, 100, 7, 1002));
    clock.advance(Duration::from_secs(1));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(batches.borrow()[0].1, vec![FileWatchEvent::Changed]);

    // Same new identity on next tick -> no event.
    clock.wait_for_polled_sleep(WAIT);
    let probes = backend.probe_count(&file);
    clock.advance(Duration::from_secs(1));
    backend.wait_for_probe_count(&file, probes + 1, WAIT);
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().len() == 1);

    // Exact same size (42), mtime (100), and file id (1002), different device id -> Changed.
    clock.wait_for_polled_sleep(WAIT);
    backend.set_probe(&file, present_with_id(42, 100, 8, 1002));
    clock.advance(Duration::from_secs(1));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 2);
    assert_eq!(batches.borrow()[1].1, vec![FileWatchEvent::Changed]);

    drop(sub);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn transient_registration_failure_keeps_subscription_alive_and_retries(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["reg-fail-planted-dir"]);
    let file = dir.join("reg-fail-planted.note");
    backend.set_probe(&file, present(10, 1));
    backend.fail_watch_with_notify_error(
        &dir,
        FileWatchRefusal::Unavailable,
        format!("planted system error EACCES for {}", file.display()),
    );

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), false));
    backend.wait_for_watch_count(&dir, 1, WAIT);
    assert!(!backend.is_watching(&dir));
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().is_empty());

    // First retry at 5 s still fails: subscription stays alive with no terminal event.
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(5));
    backend.wait_for_watch_count(&dir, 2, WAIT);
    assert!(!backend.is_watching(&dir));
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().is_empty());

    // Recovery on the next retry (10 s pause) emits one live Rescan.
    backend.clear_watch_result(&dir);
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(10));
    backend.wait_for_watch_count(&dir, 3, WAIT);
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(batches.borrow()[0].1, vec![FileWatchEvent::Rescan]);
    assert!(backend.is_watching(&dir));
    wait_until_ready(&mut app, &sub, WAIT);

    drop(sub);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn failed_native_registration_keeps_checking_and_registers_again(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["reg-recover"]);
    let file = dir.join("recovering.note");
    backend.set_probe(&file, present(10, 1));
    backend.fail_watch_with_notify_error(
        &dir,
        FileWatchRefusal::Unavailable,
        "transient watch registration failure",
    );

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), false));
    backend.wait_for_watch_count(&dir, 1, WAIT);
    assert!(!backend.is_watching(&dir));
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().is_empty());

    // File changes while native registration is still failing (retry #1 at 5 s also fails so
    // the 5 s check's Changed is not coalesced into recovery's Rescan by Delivery::publish).
    backend.set_probe(&file, present(20, 2));
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(5));
    backend.wait_for_watch_count(&dir, 2, WAIT);
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(batches.borrow()[0].1, vec![FileWatchEvent::Changed]);
    assert!(!backend.is_watching(&dir));

    // File removal is also detected by the 5 s check before retry #2 (at t = 15 s).
    backend.set_probe(&file, FileWatchProbe::Missing);
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(5));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 2);
    assert_eq!(batches.borrow()[1].1, vec![FileWatchEvent::Removed]);
    assert_eq!(backend.watch_count(&dir), 2);
    assert!(!backend.is_watching(&dir));

    // Next retry (5 s later, t = 15 s total) succeeds and sends exactly one Rescan.
    backend.set_probe(&file, present(30, 3));
    backend.clear_watch_result(&dir);
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(5));
    backend.wait_for_watch_count(&dir, 3, WAIT);
    wait_until(&mut app, WAIT, || batches.borrow().len() == 3);
    assert_eq!(batches.borrow()[2].1, vec![FileWatchEvent::Rescan]);
    assert!(backend.is_watching(&dir));
    wait_until_ready(&mut app, &sub, WAIT);

    // Later native event arrives after the 100 ms batch window without waiting 5 s.
    backend.set_probe(&file, present(40, 4));
    backend.emit(RawWatchEvent::Changed(file));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d == Duration::from_millis(100));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 4);
    assert_eq!(batches.borrow()[3].1, vec![FileWatchEvent::Changed]);
    assert_eq!(backend.watch_count(&dir), 3);

    drop(sub);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn registration_retry_pauses_grow_and_cap_at_60_seconds(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["reg-backoff"]);
    let file = dir.join("backoff.note");
    backend.set_probe(&file, present(10, 1));
    backend.fail_watch_with_notify_error(
        &dir,
        FileWatchRefusal::Unavailable,
        "persistent transient error",
    );

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file, false));
    backend.wait_for_watch_count(&dir, 1, WAIT);

    let pauses_secs = [5_u64, 10, 20, 40, 60, 60];
    for (index, pause_secs) in pauses_secs.into_iter().enumerate() {
        let expected_before = index + 1;
        clock.wait_for_polled_sleep(WAIT);
        clock.advance(Duration::from_secs(pause_secs - 1));
        assert_stays(&mut app, QUIET_WAIT, || {
            backend.watch_count(&dir) == expected_before
        });

        clock.advance(Duration::from_secs(1));
        backend.wait_for_watch_count(&dir, expected_before + 1, WAIT);
        assert_eq!(backend.watch_count(&dir), expected_before + 1);
    }

    assert!(!backend.is_watching(&dir));
    assert!(batches.borrow().is_empty());

    drop(sub);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn dropping_the_watch_during_a_retry_pause_stops_retries(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, _ext) = app.update(setup_fake_watch);
    let extensions = app.update(|cx| {
        [
            Extension::new(cx, "retry-drop-1").unwrap(),
            Extension::new(cx, "retry-drop-2").unwrap(),
            Extension::new(cx, "retry-drop-3").unwrap(),
            Extension::new(cx, "retry-drop-4").unwrap(),
        ]
    });

    let dir = abs_path(&["reg-drop-during-pause"]);
    let file = dir.join("dropped.note");
    backend.set_probe(&file, present(10, 1));
    backend.fail_watch_with_notify_error(
        &dir,
        FileWatchRefusal::Unavailable,
        "transient error before drop",
    );

    let (sub, batches) = app.update(|cx| watch_recording(&extensions[0], cx, file, false));
    backend.wait_for_watch_count(&dir, 1, WAIT);
    clock.wait_for_polled_sleep(WAIT);

    drop(sub);
    backend.wait_for_worker_exit(WAIT);
    let deadline = Instant::now() + WAIT;
    loop {
        app.run_until_parked();
        if !app.read(shell::file_watch_worker_running_for_tests) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for file-watch worker to stop"
        );
        thread::sleep(Duration::from_millis(2));
    }
    clock.wait_for_zero_active_timers(WAIT);

    clock.advance(Duration::from_secs(120));
    assert_stays(&mut app, QUIET_WAIT, || {
        backend.watch_count(&dir) == 1 && batches.borrow().is_empty()
    });

    // All 256 distinct folder slots must still be available (no leaked reservation).
    let mut held: Vec<FileWatchSubscription> = Vec::with_capacity(256);
    app.update(|cx| {
        for (ext_idx, ext) in extensions.iter().enumerate() {
            for slot in 0..64 {
                let path = abs_path(&[&format!("drop-quota-{ext_idx}-{slot}"), "doc.note"]);
                held.push(
                    ext.watch_file(cx, path, |_, _| {})
                        .expect("all 256 folder slots must be free after dropping retrying watch"),
                );
            }
        }
    });
    wait_until_all_ready(&mut app, &held, WAIT);

    drop(held);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn a_failed_initial_probe_retries_instead_of_ending(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["reg-initial-probe-fail"]);
    let file = dir.join("late-probe.note");
    backend.set_probe(&file, FileWatchProbe::Unavailable);

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), false));
    backend.wait_for_probe_count(&file, 1, WAIT);
    assert_eq!(backend.watch_count(&dir), 0);
    assert!(!app.read(|cx| shell::file_watch_ready_for_tests(cx, &sub)));
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().is_empty());

    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(4));
    assert_stays(&mut app, QUIET_WAIT, || {
        backend.probe_count(&file) == 1 && backend.watch_count(&dir) == 0
    });

    backend.set_probe(&file, present(24, 2));
    clock.advance(Duration::from_secs(1));
    backend.wait_for_probe_count(&file, 2, WAIT);
    backend.wait_for_watch_count(&dir, 1, WAIT);
    wait_until_ready(&mut app, &sub, WAIT);
    assert!(backend.is_watching(&dir));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(batches.borrow()[0].1, vec![FileWatchEvent::Rescan]);

    backend.set_probe(&file, present(32, 3));
    backend.emit(RawWatchEvent::Changed(file));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d == Duration::from_millis(100));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 2);
    assert_eq!(batches.borrow()[1].1, vec![FileWatchEvent::Changed]);

    drop(sub);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn retrying_watches_do_not_double_count_the_folder_limit(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, _ext) = app.update(setup_fake_watch);
    let extensions = app.update(|cx| {
        [
            Extension::new(cx, "retry-cap-1").unwrap(),
            Extension::new(cx, "retry-cap-2").unwrap(),
            Extension::new(cx, "retry-cap-3").unwrap(),
            Extension::new(cx, "retry-cap-4").unwrap(),
            Extension::new(cx, "retry-cap-5").unwrap(),
        ]
    });

    // Start the failing watch first (total = 1) so its initial timer is armed before other
    // watches share the clock.
    let retry_dir = abs_path(&["retry-cap-failing"]);
    let retry_file = retry_dir.join("doc.note");
    backend.set_probe(&retry_file, present(10, 1));
    backend.fail_watch_with_notify_error(
        &retry_dir,
        FileWatchRefusal::Unavailable,
        "transient quota test error",
    );
    let (retry_sub, retry_batches) =
        app.update(|cx| watch_recording(&extensions[4], cx, retry_file, false));
    backend.wait_for_watch_count(&retry_dir, 1, WAIT);
    clock.wait_for_polled_sleep(WAIT);

    // Reserve 254 healthy distinct folders (64 + 64 + 64 + 62) -> total = 255.
    let mut held: Vec<FileWatchSubscription> = Vec::with_capacity(254);
    app.update(|cx| {
        for (ext_idx, ext) in extensions[..4].iter().enumerate() {
            let count = if ext_idx == 3 { 62 } else { 64 };
            for slot in 0..count {
                let path = abs_path(&[&format!("retry-cap-folder-{ext_idx}-{slot}"), "doc.note"]);
                held.push(ext.watch_file(cx, path, |_, _| {}).unwrap());
            }
        }
    });
    wait_until_all_ready(&mut app, &held, WAIT);

    for (delay, expected) in [(5, 2), (10, 3), (20, 4)] {
        clock.wait_for_polled_sleep(WAIT);
        clock.advance(Duration::from_secs(delay));
        backend.wait_for_watch_count(&retry_dir, expected, WAIT);
        app.run_until_parked();
    }
    assert!(retry_batches.borrow().is_empty());

    // A 256th distinct folder must still succeed (no double counting across retries).
    let (folder_256, folder_256_batches) = app.update(|cx| {
        watch_recording(
            &extensions[4],
            cx,
            abs_path(&["retry-cap-256", "doc.note"]),
            false,
        )
    });
    wait_until_ready(&mut app, &folder_256, WAIT);
    assert!(folder_256_batches.borrow().is_empty());

    // A 257th distinct folder must be refused (the retrying watch keeps its single reservation).
    expect_folder_limit_refused(
        &mut app,
        &extensions[4],
        abs_path(&["retry-cap-257", "doc.note"]),
        false,
    );

    // Recovery does not add a second reservation either.
    backend.clear_watch_result(&retry_dir);
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(40));
    backend.wait_for_watch_count(&retry_dir, 5, WAIT);
    wait_until(&mut app, WAIT, || retry_batches.borrow().len() == 1);
    assert_eq!(retry_batches.borrow()[0].1, vec![FileWatchEvent::Rescan]);
    assert!(backend.is_watching(&retry_dir));

    expect_folder_limit_refused(
        &mut app,
        &extensions[4],
        abs_path(&["retry-cap-258", "doc.note"]),
        false,
    );

    // Dropping the recovered watch frees its single reservation.
    drop(retry_sub);
    backend.wait_for_unwatch_count(&retry_dir, 1, WAIT);
    let (folder_259, folder_259_batches) = app.update(|cx| {
        watch_recording(
            &extensions[4],
            cx,
            abs_path(&["retry-cap-259", "doc.note"]),
            false,
        )
    });
    wait_until_ready(&mut app, &folder_259, WAIT);
    assert!(folder_259_batches.borrow().is_empty());

    drop(folder_259);
    drop(folder_256);
    drop(held);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn cancel_while_worker_start_is_held_registers_zero_watches_and_shuts_down_worker_and_timers(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["cancel-worker-start"]);
    let file = dir.join("never-started.note");
    backend.set_probe(&file, present(10, 1));

    let (entered_rx, release_tx) = backend.block_next_worker_start();
    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), false));

    // Confirm the worker thread has been spawned and is held before its start loop.
    let _worker_1 = entered_rx
        .recv_timeout(WAIT)
        .expect("worker thread must enter before_worker_start");
    assert!(app.read(shell::file_watch_worker_running_for_tests));

    // Drop the ONLY handle before the worker even begins reconciling.
    drop(sub);
    release_tx.send(()).unwrap();

    // Wait for the worker and its timers to shut down completely.
    let deadline = Instant::now() + WAIT;
    loop {
        app.run_until_parked();
        if !app.read(shell::file_watch_worker_running_for_tests) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for file-watch worker to exit after sole handle dropped"
        );
        thread::sleep(Duration::from_millis(2));
    }
    clock.wait_for_zero_active_timers(WAIT);

    assert_eq!(
        backend.total_watch_calls(),
        0,
        "dropping the only handle before worker start must register zero backend watches"
    );
    assert_eq!(
        backend.probe_count(&file),
        0,
        "dropping the only handle before worker start must run zero probes"
    );
    assert_eq!(
        clock.active_timer_count(),
        0,
        "no active timers may remain after worker shutdown"
    );
    assert!(
        clock.sleep_calls().is_empty(),
        "no timers should be scheduled when the sole handle was dropped before worker start"
    );
    assert!(batches.borrow().is_empty());

    // Starting a new watch later spawns a fresh worker (confirming the earlier worker exited).
    let (entered_2_rx, release_2_tx) = backend.block_next_worker_start();
    let dir_2 = abs_path(&["cancel-worker-start-after"]);
    let file_2 = dir_2.join("fresh.note");
    backend.set_probe(&file_2, present(10, 1));
    let (sub_2, _batches_2) = app.update(|cx| watch_recording(&ext, cx, file_2, false));
    let _worker_2 = entered_2_rx
        .recv_timeout(WAIT)
        .expect("a new subscription must spawn a fresh worker after the previous one exited");
    assert_eq!(backend.worker_start_count(), 2);
    release_2_tx.send(()).unwrap();
    wait_until_ready(&mut app, &sub_2, WAIT);
    drop(sub_2);
    backend.wait_for_unwatch_count(&dir_2, 1, WAIT);
    clock.wait_for_zero_active_timers(WAIT);

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn several_due_batches_backed_up_behind_ui_coalesce_to_one_delivery(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let ui_thread = thread::current().id();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["ui-backlog-coalesce"]);
    let file = dir.join("busy.note");
    backend.set_probe(&file, present(10, 1));

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), false));
    wait_until_ready(&mut app, &sub, WAIT);
    clock.wait_for_polled_sleep_matching(WAIT, |d| d >= Duration::from_secs(4));

    // Fire 3 separate due 100 ms batches on the worker WITHOUT pumping the UI thread.
    let mut expected_probes = backend.probe_count(&file);
    for step in 1_u64..=3 {
        backend.set_probe(&file, present(10 + step * 5, step + 1));
        backend.emit(RawWatchEvent::Changed(file.clone()));
        clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
        clock.advance(Duration::from_millis(100));
        expected_probes += 1;
        backend.wait_for_probe_count(&file, expected_probes, WAIT);
        // Re-arming the 5-second timer proves `entry.finish` has already published this batch.
        clock.wait_for_polled_sleep_matching(WAIT, |d| d >= Duration::from_secs(4));
    }

    // Pump the UI now: all 3 backed-up batches must coalesce into a single Rescan delivery.
    wait_until(&mut app, WAIT, || !batches.borrow().is_empty());
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().len() == 1);
    assert_eq!(batches.borrow()[0].0, ui_thread);
    assert_eq!(
        batches.borrow()[0].1,
        vec![FileWatchEvent::Rescan],
        "several due batches backed up behind the UI must coalesce to one Rescan delivery"
    );

    // Once the UI catches up, a normal change delivers Changed again.
    backend.set_probe(&file, present(99, 10));
    backend.emit(RawWatchEvent::Changed(file));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 2);
    assert_eq!(batches.borrow()[1].1, vec![FileWatchEvent::Changed]);

    drop(sub);
    backend.wait_for_unwatch_count(&dir, 1, WAIT);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn polling_continues_after_initial_check_completes_past_first_interval(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["poll-after-slow-init"]);
    let file = dir.join("remote.note");
    backend.set_probe(&file, present(10, 1));

    let (entered_rx, release_tx) = backend.block_next_probe(&file);
    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), true));

    // Initial registration check is running off the UI thread (next = t0 + 1s).
    let probed = entered_rx
        .recv_timeout(WAIT)
        .expect("initial polling probe must start");
    assert_eq!(probed, file);

    // Advance clock to t0 + 1s before the worker processes the completed initial check
    // (on a real clock, this happens whenever an initial probe on a slow drive completes
    // just under CHECK_TIMEOUT = 1s and the worker wakes >= 1s after spawning it).
    // Stage the next probe value before releasing the gated initial probe (`present(10, 1)`),
    // so the very next poll after registration must see `present(20, 2)` and deliver Changed.
    backend.set_probe(&file, present(20, 2));
    clock.advance(Duration::from_secs(1));
    release_tx.send(present(10, 1)).unwrap();
    wait_until_ready(&mut app, &sub, WAIT);

    // A subsequent change must be detected on the next 1-second poll tick.
    clock.advance(Duration::from_secs(1));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(batches.borrow()[0].1, vec![FileWatchEvent::Changed]);

    drop(sub);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn a_watch_refused_in_background_frees_its_extension_slot_while_another_extension_runs(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, _clock, ext_a, ext_b) = app.update(|cx| {
        let (backend, clock, ext_a) = setup_fake_watch(cx);
        let ext_b = Extension::new(cx, "other-ext").unwrap();
        (backend, clock, ext_a, ext_b)
    });

    let refused_dir = abs_path(&["refusal-frees-slot"]);
    let refused_file = refused_dir.join("refused.note");
    backend.set_probe(&refused_file, present(8, 1));
    backend.fail_watch_with_notify_error(
        &refused_dir,
        FileWatchRefusal::FolderLimitReached,
        "folder limit",
    );

    let (refused_sub, refused_batches) =
        app.update(|cx| watch_recording(&ext_a, cx, refused_file, false));
    wait_until(&mut app, WAIT, || refused_batches.borrow().len() == 1);
    assert_eq!(
        refused_batches.borrow()[0].1,
        vec![FileWatchEvent::Refused(
            FileWatchRefusal::FolderLimitReached
        )]
    );

    // Keep `refused_sub` alive so the slot must have been freed by the refusal itself.
    let mut held: Vec<FileWatchSubscription> = Vec::with_capacity(64);
    app.update(|cx| {
        for slot in 0..64 {
            let path = abs_path(&[&format!("after-refusal-{slot}"), "doc.note"]);
            held.push(
                ext_a
                    .watch_file(cx, path, |_, _| {})
                    .expect("a refused watch must free its extension slot for 64 new watches"),
            );
        }
    });
    wait_until_all_ready(&mut app, &held, WAIT);

    app.update(|cx| {
        let extra = abs_path(&["after-refusal-0", "extra.note"]);
        assert_eq!(
            ext_a.watch_file(cx, extra, |_, _| {}).unwrap_err(),
            FileWatchRefusal::ExtensionLimitReached
        );
    });

    let (other_sub, other_batches) = app.update(|cx| {
        watch_recording(
            &ext_b,
            cx,
            abs_path(&["after-refusal-other", "doc.note"]),
            false,
        )
    });
    wait_until_ready(&mut app, &other_sub, WAIT);
    assert!(other_batches.borrow().is_empty());

    drop(other_sub);
    drop(held);
    drop(refused_sub);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn after_shutdown_nothing_is_registered_and_nothing_is_delivered(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let first_dir = abs_path(&["shutdown-existing"]);
    let first_file = first_dir.join("doc.note");
    backend.set_probe(&first_file, present(10, 1));
    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, first_file.clone(), false));
    wait_until_ready(&mut app, &sub, WAIT);

    app.quit();
    app.run_until_parked();
    backend.wait_for_worker_exit(WAIT);

    backend.emit(RawWatchEvent::Changed(first_file));
    clock.advance(Duration::from_millis(200));
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().is_empty());

    let second_dir = abs_path(&["shutdown-new"]);
    let second_file = second_dir.join("doc.note");
    backend.set_probe(&second_file, present(10, 1));
    let err = app.update(|cx| ext.watch_file(cx, second_file, |_, _| {}).unwrap_err());
    assert_eq!(err, FileWatchRefusal::Unavailable);
    assert_eq!(backend.watch_count(&second_dir), 0);

    drop(sub);
}
