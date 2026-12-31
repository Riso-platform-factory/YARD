//! Tests for C3 batch 4 (`c3-watch`, YARD #172 items 5 and 3):
//! - Item 5: reused named check threads bounded by `CONCURRENT_CHECKS` (32) that exit when
//!   every watch is dropped; 30-second healthy native safety check vs 5-second retry check
//!   with backoff (5, 10, 20, 40, 60 s) vs 1-second polling; hung checks past `CHECK_TIMEOUT`
//!   never delay checks of other folders.
//! - Item 3: `FolderRemoved` is non-terminal; the watch waits on the retry backoff, registers
//!   again when the folder returns, and sends one `Rescan`; a replaced folder releases the old
//!   reservation and registers the new one without leaking quota; a full `FOLDER_LIMIT` on
//!   recreation keeps the watch alive on the 5-second check instead of refusing it.

#[path = "support/file_watch.rs"]
#[allow(dead_code)]
mod support;

use gpui::{App, TestAppContext};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, ThreadId},
    time::{Duration, Instant},
};
use support::{
    FakeWatchBackend, ManualWatchClock, QUIET_WAIT, WAIT, assert_stays, present, present_with_id,
    wait_until,
};
use yard_shell::{
    self as shell, Extension, FileWatchBackend, FileWatchEvent, FileWatchProbe, FileWatchRefusal,
    FileWatchSubscription, RawWatchEvent,
};

type BatchLog = Rc<RefCell<Vec<(ThreadId, Vec<FileWatchEvent>)>>>;

const CONCURRENT_CHECKS_LIMIT: usize = 32;
const HEALTHY_NATIVE_CHECK_INTERVAL: Duration = Duration::from_secs(30);
const RETRY_CHECK_INTERVAL: Duration = Duration::from_secs(5);
const CHECK_TIMEOUT: Duration = Duration::from_secs(1);

fn abs_path(parts: &[&str]) -> PathBuf {
    #[cfg(windows)]
    let mut path = PathBuf::from(r"C:\yard-watch-pool-test");
    #[cfg(not(windows))]
    let mut path = PathBuf::from("/yard-watch-pool-test");
    for part in parts {
        path.push(part);
    }
    path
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

fn wait_for_worker_exit(app: &mut TestAppContext, backend: &FakeWatchBackend, timeout: Duration) {
    backend.wait_for_worker_exit(timeout);
    let deadline = Instant::now() + timeout;
    loop {
        app.run_until_parked();
        if !app.read(shell::file_watch_worker_running_for_tests) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for file-watch worker to exit"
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

static NEXT_TRACKER_ID: AtomicU64 = AtomicU64::new(1);

struct ThreadExitSignal(mpsc::Sender<ThreadId>, ThreadId);

impl Drop for ThreadExitSignal {
    fn drop(&mut self) {
        let _ = self.0.send(self.1);
    }
}

thread_local! {
    static EXIT_SIGNALS: RefCell<HashMap<u64, ThreadExitSignal>> = RefCell::new(HashMap::new());
}

struct TrackingBackend {
    inner: Arc<FakeWatchBackend>,
    tracker_id: u64,
    seen_threads: Mutex<HashMap<ThreadId, String>>,
    exit_tx: mpsc::Sender<ThreadId>,
}

impl FileWatchBackend for TrackingBackend {
    fn start(&self, emit: Arc<dyn Fn(RawWatchEvent) + Send + Sync>) {
        self.inner.start(emit);
    }

    fn watch_folder(&self, folder: &Path) -> Result<(), FileWatchRefusal> {
        self.inner.watch_folder(folder)
    }

    fn unwatch_folder(&self, folder: &Path) {
        self.inner.unwatch_folder(folder);
    }

    fn probe(&self, path: &Path) -> FileWatchProbe {
        let current = thread::current();
        let id = current.id();
        let name = current.name().unwrap_or("<unnamed>").to_owned();
        let mut seen = self.seen_threads.lock().unwrap();
        if seen.insert(id, name).is_none() {
            let tx = self.exit_tx.clone();
            let tracker_id = self.tracker_id;
            EXIT_SIGNALS.with(|signals| {
                signals
                    .borrow_mut()
                    .insert(tracker_id, ThreadExitSignal(tx, id));
            });
        }
        drop(seen);
        self.inner.probe(path)
    }

    fn before_worker_start(&self) {
        self.inner.before_worker_start();
    }

    fn case_sensitive(&self, folder: &Path) -> bool {
        self.inner.case_sensitive(folder)
    }

    fn resolve_folder(&self, folder: &Path) -> PathBuf {
        self.inner.resolve_folder(folder)
    }
}

#[gpui::test]
async fn check_threads_are_reused_named_bounded_at_32_and_exit_when_watches_drop(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let ui_thread = thread::current().id();
    let inner = Arc::new(FakeWatchBackend::new());
    let clock = Arc::new(ManualWatchClock::new());
    let (exit_tx, exit_rx) = mpsc::channel();
    let tracking = Arc::new(TrackingBackend {
        inner: inner.clone(),
        tracker_id: NEXT_TRACKER_ID.fetch_add(1, Ordering::Relaxed),
        seen_threads: Mutex::new(HashMap::new()),
        exit_tx,
    });

    let mut app = cx.new_app();
    let ext = app.update(|cx| {
        init_shell_base(cx);
        shell::set_file_watch_for_tests(cx, tracking.clone(), clock.clone());
        Extension::new(cx, "notes").unwrap()
    });

    let files: Vec<PathBuf> = (0..60)
        .map(|i| abs_path(&[&format!("pool-folder-{i}"), "doc.note"]))
        .collect();
    for (i, file) in files.iter().enumerate() {
        inner.set_probe(file, present(10 + i as u64, 1));
    }

    let (subs, batches): (Vec<_>, Vec<_>) = app.update(|cx| {
        files
            .iter()
            .map(|file| watch_recording(&ext, cx, file.clone(), true))
            .unzip()
    });
    wait_until_all_ready(&mut app, &subs, WAIT);

    // Run 5 full polling cycles across all 60 files (>= 360 probes total).
    for cycle in 2..=6_usize {
        for (i, file) in files.iter().enumerate() {
            inner.set_probe(file, present(10 + i as u64, cycle as u64));
        }
        clock.wait_for_polled_sleep(WAIT);
        clock.advance(Duration::from_secs(1));
        for file in &files {
            inner.wait_for_probe_count(file, cycle, WAIT);
        }
        // One timer covers all files. Each Changed callback confirms the worker
        // has consumed that probe and set the file's next deadline.
        wait_until(&mut app, WAIT, || {
            batches.iter().all(|log| log.borrow().len() == cycle - 1)
        });
        for log in &batches {
            assert_eq!(log.borrow().last().unwrap().1, [FileWatchEvent::Changed]);
        }
    }

    let threads = tracking.seen_threads.lock().unwrap().clone();
    assert!(!threads.is_empty(), "checks must run on check threads");
    assert!(
        !threads.contains_key(&ui_thread),
        "checks must never run on the UI thread"
    );
    assert!(
        threads.len() <= CONCURRENT_CHECKS_LIMIT,
        "expected at most {CONCURRENT_CHECKS_LIMIT} reused check threads across 60 files x 6 cycles, saw {} distinct threads",
        threads.len()
    );
    for name in threads.values() {
        assert!(
            name.starts_with("yard-file-watch-check"),
            "expected named check thread starting with 'yard-file-watch-check', got {name:?}"
        );
    }

    // Dropping every watch must shut down all check threads too.
    drop(subs);
    wait_for_worker_exit(&mut app, &inner, WAIT);
    let mut exited = HashSet::new();
    let deadline = Instant::now() + WAIT;
    while exited.len() < threads.len() {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .unwrap_or_else(|| {
                panic!(
                    "expected all {} check threads to exit after dropping watches, only {} exited",
                    threads.len(),
                    exited.len()
                )
            });
        match exit_rx.recv_timeout(remaining) {
            Ok(id) => {
                exited.insert(id);
            }
            Err(_) => panic!(
                "timed out waiting for check threads to exit: {} / {} exited",
                exited.len(),
                threads.len()
            ),
        }
    }

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn healthy_native_check_runs_every_30s_retry_every_5s_with_backoff_and_polling_every_1s(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    // 1. Healthy native watch: safety check runs every 30 s, NOT every 5 s.
    let healthy_dir = abs_path(&["cadence-healthy"]);
    let healthy_file = healthy_dir.join("doc.note");
    backend.set_probe(&healthy_file, present_with_id(10, 1, 1, 100));
    let (healthy_sub, healthy_batches) =
        app.update(|cx| watch_recording(&ext, cx, healthy_file.clone(), false));
    wait_until_ready(&mut app, &healthy_sub, WAIT);
    backend.wait_for_watch_count(&healthy_dir, 1, WAIT);
    clock.wait_for_polled_sleep(WAIT);

    let probes_before = backend.probe_count(&healthy_file);
    backend.set_probe(&healthy_file, present_with_id(20, 2, 1, 100));

    // At 5 s and even at 29 s, a healthy native watch must NOT run its safety check yet.
    clock.advance(Duration::from_secs(5));
    assert_stays(&mut app, QUIET_WAIT, || {
        backend.probe_count(&healthy_file) == probes_before && healthy_batches.borrow().is_empty()
    });
    clock.advance(Duration::from_secs(24));
    assert_stays(&mut app, QUIET_WAIT, || {
        backend.probe_count(&healthy_file) == probes_before && healthy_batches.borrow().is_empty()
    });

    // At 30 s total, the safety check runs and delivers Changed.
    clock.advance(Duration::from_secs(1));
    backend.wait_for_probe_count(&healthy_file, probes_before + 1, WAIT);
    wait_until(&mut app, WAIT, || healthy_batches.borrow().len() == 1);
    assert_eq!(healthy_batches.borrow()[0].1, vec![FileWatchEvent::Changed]);
    assert_eq!(HEALTHY_NATIVE_CHECK_INTERVAL, Duration::from_secs(30));
    drop(healthy_sub);
    backend.wait_for_unwatch_count(&healthy_dir, 1, WAIT);

    // 2. Watch in registration retry: keeps checking every 5 s with backoff 5, 10, 20, 40, 60, 60 s.
    let retry_dir = abs_path(&["cadence-retry"]);
    let retry_file = retry_dir.join("doc.note");
    backend.set_probe(&retry_file, present(10, 1));
    backend.fail_watch_with_notify_error(
        &retry_dir,
        FileWatchRefusal::Unavailable,
        "transient failure",
    );
    let (retry_sub, retry_batches) =
        app.update(|cx| watch_recording(&ext, cx, retry_file.clone(), false));
    backend.wait_for_watch_count(&retry_dir, 1, WAIT);

    // First retry pause is 5 s; a change made while retrying is reported at 5 s.
    backend.set_probe(&retry_file, present(20, 2));
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(RETRY_CHECK_INTERVAL);
    backend.wait_for_watch_count(&retry_dir, 2, WAIT);
    wait_until(&mut app, WAIT, || retry_batches.borrow().len() == 1);
    assert_eq!(retry_batches.borrow()[0].1, vec![FileWatchEvent::Changed]);

    // Second retry pause is 10 s; a 5 s safety check still runs halfway through it.
    backend.set_probe(&retry_file, present(30, 3));
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(RETRY_CHECK_INTERVAL);
    wait_until(&mut app, WAIT, || retry_batches.borrow().len() == 2);
    assert_eq!(retry_batches.borrow()[1].1, vec![FileWatchEvent::Changed]);
    assert_eq!(backend.watch_count(&retry_dir), 2);
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(RETRY_CHECK_INTERVAL);
    backend.wait_for_watch_count(&retry_dir, 3, WAIT);

    // Remaining backoff pauses: 20, 40, 60, 60 s.
    for (index, pause_secs) in [20_u64, 40, 60, 60].into_iter().enumerate() {
        let expected_before = index + 3;
        let mut remaining = pause_secs;
        while remaining > 5 {
            clock.wait_for_polled_sleep(WAIT);
            clock.advance(Duration::from_secs(5));
            remaining -= 5;
            assert_stays(&mut app, QUIET_WAIT, || {
                backend.watch_count(&retry_dir) == expected_before
            });
        }
        clock.wait_for_polled_sleep(WAIT);
        clock.advance(Duration::from_secs(remaining));
        backend.wait_for_watch_count(&retry_dir, expected_before + 1, WAIT);
    }
    drop(retry_sub);

    // 3. Explicit polling stays at 1 second.
    let poll_dir = abs_path(&["cadence-poll"]);
    let poll_file = poll_dir.join("remote.note");
    backend.set_probe(&poll_file, present(10, 1));
    let (poll_sub, poll_batches) =
        app.update(|cx| watch_recording(&ext, cx, poll_file.clone(), true));
    wait_until_ready(&mut app, &poll_sub, WAIT);
    clock.wait_for_polled_sleep(WAIT);

    backend.set_probe(&poll_file, present(99, 2));
    clock.advance(Duration::from_millis(999));
    assert_stays(&mut app, QUIET_WAIT, || poll_batches.borrow().is_empty());
    clock.advance(Duration::from_millis(1));
    wait_until(&mut app, WAIT, || poll_batches.borrow().len() == 1);
    assert_eq!(poll_batches.borrow()[0].1, vec![FileWatchEvent::Changed]);
    drop(poll_sub);

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn hung_checks_past_timeout_do_not_delay_other_folders(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let hung_files: Vec<PathBuf> = (0..8)
        .map(|i| abs_path(&[&format!("hung-dir-{i}"), "doc.note"]))
        .collect();
    let fast_files: Vec<PathBuf> = (0..4)
        .map(|i| abs_path(&[&format!("fast-dir-{i}"), "doc.note"]))
        .collect();
    for file in hung_files.iter().chain(fast_files.iter()) {
        backend.set_probe(file, present(10, 1));
    }

    let mut subs = Vec::new();
    let mut fast_batches = Vec::new();
    app.update(|cx| {
        for file in &hung_files {
            subs.push(watch_recording(&ext, cx, file.clone(), true).0);
        }
        for file in &fast_files {
            let (sub, log) = watch_recording(&ext, cx, file.clone(), true);
            subs.push(sub);
            fast_batches.push(log);
        }
    });
    wait_until_all_ready(&mut app, &subs, WAIT);
    clock.wait_for_polled_sleep(WAIT);

    // Block all 8 hung folders on their next check.
    let mut gates = Vec::new();
    for file in &hung_files {
        gates.push(backend.block_next_probe(file));
    }
    for file in &fast_files {
        backend.set_probe(file, present(20, 2));
    }
    clock.advance(Duration::from_secs(1));

    for (index, (entered_rx, _)) in gates.iter().enumerate() {
        let path = entered_rx
            .recv_timeout(WAIT)
            .expect("hung probe must start on a check thread");
        assert_eq!(path, hung_files[index]);
    }

    // While all 8 hung checks are still blocked, fast folders complete cycle 1 on time.
    wait_until(&mut app, WAIT, || {
        fast_batches.iter().all(|log| log.borrow().len() == 1)
    });

    // Hold the hung checks past CHECK_TIMEOUT (1 s) and verify fast folders still run cycle 2.
    thread::sleep(CHECK_TIMEOUT + Duration::from_millis(150));
    for file in &fast_files {
        backend.set_probe(file, present(30, 3));
    }
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(1));
    wait_until(&mut app, WAIT, || {
        fast_batches.iter().all(|log| log.borrow().len() == 2)
    });
    for log in &fast_batches {
        assert_eq!(log.borrow()[0].1, vec![FileWatchEvent::Changed]);
        assert_eq!(log.borrow()[1].1, vec![FileWatchEvent::Changed]);
    }

    // Release the hung probes cleanly before exiting.
    for (_, release_tx) in gates {
        let _ = release_tx.send(present(10, 1));
    }
    drop(subs);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn deleted_and_recreated_folder_emits_folder_removed_once_retries_and_resends_one_rescan(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["recreate-dir"]);
    let file = dir.join("doc.note");
    backend.set_probe(&file, present(10, 1));

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), false));
    wait_until_ready(&mut app, &sub, WAIT);
    backend.wait_for_watch_count(&dir, 1, WAIT);

    // Folder removed: subscriber gets FolderRemoved once, old native watch is released.
    backend.set_probe(&file, FileWatchProbe::FolderMissing);
    backend.emit(RawWatchEvent::Removed(dir.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(batches.borrow()[0].1, vec![FileWatchEvent::FolderRemoved]);
    backend.wait_for_unwatch_count(&dir, 1, WAIT);

    // Still missing across backoff pauses 5 s and 10 s: probes keep running, no second FolderRemoved.
    let mut expected_probes = backend.probe_count(&file);
    for pause_secs in [5_u64, 10] {
        clock.wait_for_polled_sleep(WAIT);
        clock.advance(Duration::from_secs(pause_secs - 1));
        assert_stays(&mut app, QUIET_WAIT, || {
            backend.probe_count(&file) == expected_probes && batches.borrow().len() == 1
        });
        clock.advance(Duration::from_secs(1));
        expected_probes += 1;
        backend.wait_for_probe_count(&file, expected_probes, WAIT);
        assert_stays(&mut app, QUIET_WAIT, || {
            batches.borrow().len() == 1 && !backend.is_watching(&dir)
        });
    }

    // Folder recreated before the 20 s retry fires: native watch re-registers and sends one Rescan.
    backend.set_probe(&file, present(20, 2));
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(20));
    backend.wait_for_watch_count(&dir, 2, WAIT);
    wait_until(&mut app, WAIT, || batches.borrow().len() == 2);
    assert_eq!(batches.borrow()[1].1, vec![FileWatchEvent::Rescan]);
    assert!(backend.is_watching(&dir));
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().len() == 2);

    // A later change to the file in the new folder sends Changed within the 100 ms batch window.
    backend.set_probe(&file, present(30, 3));
    backend.emit(RawWatchEvent::Changed(file));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d == Duration::from_millis(100));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 3);
    assert_eq!(batches.borrow()[2].1, vec![FileWatchEvent::Changed]);

    drop(sub);
    backend.wait_for_unwatch_count(&dir, 2, WAIT);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn folder_missing_detected_by_safety_check_recovers_after_recreation(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["safety-missing-dir"]);
    let file = dir.join("doc.note");
    backend.set_probe(&file, present(10, 1));

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), false));
    wait_until_ready(&mut app, &sub, WAIT);
    backend.wait_for_watch_count(&dir, 1, WAIT);

    // No native event; the 30 s safety check discovers the folder is missing.
    backend.set_probe(&file, FileWatchProbe::FolderMissing);
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(HEALTHY_NATIVE_CHECK_INTERVAL);
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(batches.borrow()[0].1, vec![FileWatchEvent::FolderRemoved]);
    backend.wait_for_unwatch_count(&dir, 1, WAIT);

    // Folder reappears: 5 s retry re-registers and sends one Rescan.
    backend.set_probe(&file, present(20, 2));
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(RETRY_CHECK_INTERVAL);
    backend.wait_for_watch_count(&dir, 2, WAIT);
    wait_until(&mut app, WAIT, || batches.borrow().len() == 2);
    assert_eq!(batches.borrow()[1].1, vec![FileWatchEvent::Rescan]);
    assert!(backend.is_watching(&dir));

    drop(sub);
    backend.wait_for_unwatch_count(&dir, 2, WAIT);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn polling_watch_folder_removed_and_recreated_recovers_with_rescan(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(setup_fake_watch);

    let dir = abs_path(&["poll-recreate-dir"]);
    let file = dir.join("remote.note");
    backend.set_probe(&file, present(10, 1));

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, file.clone(), true));
    wait_until_ready(&mut app, &sub, WAIT);
    clock.wait_for_polled_sleep(WAIT);

    backend.set_probe(&file, FileWatchProbe::FolderMissing);
    clock.advance(Duration::from_secs(1));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(batches.borrow()[0].1, vec![FileWatchEvent::FolderRemoved]);

    // Still missing: continues probing without a second FolderRemoved.
    let probes = backend.probe_count(&file);
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(1));
    backend.wait_for_probe_count(&file, probes + 1, WAIT);
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().len() == 1);

    // Recreated: emits Rescan once and detects later edits.
    backend.set_probe(&file, present(20, 2));
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(1));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 2);
    assert_eq!(batches.borrow()[1].1, vec![FileWatchEvent::Rescan]);

    backend.set_probe(&file, present(30, 3));
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(1));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 3);
    assert_eq!(batches.borrow()[2].1, vec![FileWatchEvent::Changed]);

    drop(sub);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn replaced_folder_releases_old_reservation_and_registers_new_without_leaking_quota(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, extensions) = app.update(|cx| {
        let (backend, clock, ext0) = setup_fake_watch(cx);
        let ext1 = Extension::new(cx, "rep-1").unwrap();
        let ext2 = Extension::new(cx, "rep-2").unwrap();
        let ext3 = Extension::new(cx, "rep-3").unwrap();
        let ext4 = Extension::new(cx, "rep-4").unwrap();
        (backend, clock, [ext0, ext1, ext2, ext3, ext4])
    });

    let alias_dir = abs_path(&["replaced-alias"]);
    let old_real = abs_path(&["replaced-old-real"]);
    let new_real = abs_path(&["replaced-new-real"]);
    backend.set_resolved_folder(&alias_dir, &old_real);
    backend.set_probe(&old_real.join("doc.note"), present(10, 1));
    backend.set_probe(&new_real.join("doc.note"), present(20, 2));

    let (sub, batches) =
        app.update(|cx| watch_recording(&extensions[4], cx, alias_dir.join("doc.note"), false));
    wait_until_ready(&mut app, &sub, WAIT);
    backend.wait_for_watch_count(&old_real, 1, WAIT);

    // Fill 254 other folders -> total 255/256.
    let mut held = Vec::with_capacity(254);
    app.update(|cx| {
        for (ext_idx, ext) in extensions[..4].iter().enumerate() {
            let count = if ext_idx == 3 { 62 } else { 64 };
            for slot in 0..count {
                let path = abs_path(&[&format!("rep-cap-{ext_idx}-{slot}"), "doc.note"]);
                held.push(ext.watch_file(cx, path, |_, _| {}).unwrap());
            }
        }
    });
    wait_until_all_ready(&mut app, &held, WAIT);

    // Replace the folder behind `alias_dir` with `new_real` (different identity).
    backend.set_resolved_folder(&alias_dir, &new_real);
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(HEALTHY_NATIVE_CHECK_INTERVAL);
    backend.wait_for_unwatch_count(&old_real, 1, WAIT);
    assert!(!backend.is_watching(&old_real));

    // If re-registration happens after a retry pause, advance it.
    if !backend.is_watching(&new_real) {
        clock.wait_for_polled_sleep(WAIT);
        clock.advance(RETRY_CHECK_INTERVAL);
    }
    backend.wait_for_watch_count(&new_real, 1, WAIT);
    assert!(backend.is_watching(&new_real));
    wait_until(&mut app, WAIT, || {
        batches
            .borrow()
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Rescan))
    });

    // No quota leaked: still 255/256, so folder 256 succeeds and 257 is refused.
    let (slot_256, _) = app.update(|cx| {
        watch_recording(
            &extensions[4],
            cx,
            abs_path(&["rep-slot-256", "doc.note"]),
            false,
        )
    });
    wait_until_ready(&mut app, &slot_256, WAIT);
    expect_folder_limit_refused(
        &mut app,
        &extensions[4],
        abs_path(&["rep-slot-257", "doc.note"]),
        false,
    );

    // Changes in `new_real` arrive promptly.
    let before_change = batches.borrow().len();
    backend.set_probe(&new_real.join("doc.note"), present(30, 3));
    backend.emit(RawWatchEvent::Changed(new_real.join("doc.note")));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d == Duration::from_millis(100));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() > before_change);
    assert_eq!(
        batches.borrow()[before_change].1,
        vec![FileWatchEvent::Changed]
    );

    // Dropping the replaced watch releases `new_real` and frees its quota slot.
    drop(sub);
    backend.wait_for_unwatch_count(&new_real, 1, WAIT);
    let (freed_slot, _) = app.update(|cx| {
        watch_recording(
            &extensions[4],
            cx,
            abs_path(&["rep-freed-slot", "doc.note"]),
            false,
        )
    });
    wait_until_ready(&mut app, &freed_slot, WAIT);

    drop(freed_slot);
    drop(slot_256);
    drop(held);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn folder_limit_full_on_recreation_keeps_working_on_five_second_check_without_refusal(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let (backend, clock, extensions) = app.update(|cx| {
        let (backend, clock, ext0) = setup_fake_watch(cx);
        let ext1 = Extension::new(cx, "full-1").unwrap();
        let ext2 = Extension::new(cx, "full-2").unwrap();
        let ext3 = Extension::new(cx, "full-3").unwrap();
        let ext4 = Extension::new(cx, "full-4").unwrap();
        (backend, clock, [ext0, ext1, ext2, ext3, ext4])
    });

    let dir = abs_path(&["full-recreate-dir"]);
    let file = dir.join("doc.note");
    backend.set_probe(&file, present(10, 1));

    let (sub, batches) = app.update(|cx| watch_recording(&extensions[4], cx, file.clone(), false));
    wait_until_ready(&mut app, &sub, WAIT);
    backend.wait_for_watch_count(&dir, 1, WAIT);

    // Remove the folder; its reservation is released while waiting.
    backend.set_probe(&file, FileWatchProbe::FolderMissing);
    backend.emit(RawWatchEvent::Removed(dir.clone()));
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(batches.borrow()[0].1, vec![FileWatchEvent::FolderRemoved]);
    backend.wait_for_unwatch_count(&dir, 1, WAIT);

    // Fill all 256 folder slots with other watches while `dir` is gone.
    let mut held = Vec::with_capacity(256);
    app.update(|cx| {
        for (ext_idx, ext) in extensions[..4].iter().enumerate() {
            for slot in 0..64 {
                let path = abs_path(&[&format!("full-cap-{ext_idx}-{slot}"), "doc.note"]);
                held.push(ext.watch_file(cx, path, |_, _| {}).unwrap());
            }
        }
    });
    wait_until_all_ready(&mut app, &held, WAIT);

    // Recreate `dir` while the folder limit is full.
    let probes_before_recreate = backend.probe_count(&file);
    backend.set_probe(&file, present(20, 2));
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(RETRY_CHECK_INTERVAL);
    backend.wait_for_probe_count(&file, probes_before_recreate + 1, WAIT);
    app.run_until_parked();

    // Must NOT be refused, and must NOT register a 257th native watch.
    assert_stays(&mut app, QUIET_WAIT, || {
        !backend.is_watching(&dir)
            && backend.watch_count(&dir) == 1
            && batches.borrow().iter().all(|(_, events)| {
                !events
                    .iter()
                    .any(|e| matches!(e, FileWatchEvent::Refused(_)))
            })
    });

    // Must still detect edits on the 5-second check (not 30 s).
    let before_edit = batches.borrow().len();
    backend.set_probe(&file, present(30, 3));
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(RETRY_CHECK_INTERVAL);
    wait_until(&mut app, WAIT, || batches.borrow().len() > before_edit);
    assert!(batches.borrow()[before_edit..].iter().any(|(_, events)| {
        events.contains(&FileWatchEvent::Changed) || events.contains(&FileWatchEvent::Rescan)
    }));

    let before_second_edit = batches.borrow().len();
    backend.set_probe(&file, present(40, 4));
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(RETRY_CHECK_INTERVAL);
    wait_until(&mut app, WAIT, || {
        batches.borrow().len() > before_second_edit
    });
    assert!(
        batches.borrow()[before_second_edit..]
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Changed))
    );
    assert!(batches.borrow().iter().all(|(_, events)| {
        !events
            .iter()
            .any(|e| matches!(e, FileWatchEvent::Refused(_)))
    }));

    drop(sub);
    drop(held);
    app.quit();
    app.run_until_parked();
}
