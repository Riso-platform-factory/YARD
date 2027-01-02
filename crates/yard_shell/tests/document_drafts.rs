//! Integration tests for C3 batch 6 (`c3-drafts`, YARD #172 item 2):
//! unsaved document drafts persisted in `data.sqlite` and recovered on startup.
//!
//! Assumed APIs in `yard_shell`:
//! - `TrackedDocument::keep_drafts(&self, cx: &mut App, key: impl Into<SharedString>, snapshot: impl Fn(&mut App) -> Vec<u8> + 'static)`
//! - `Extension::on_recovered_drafts(&self, cx: &mut App, handler: impl Fn(Vec<RecoveredDraft>, &mut App) + 'static)`
//! - `yard_shell::RecoveredDraft`:
//!   - `key(&self) -> &str`
//!   - `title(&self) -> &str`
//!   - `bytes(&self) -> &[u8]`
//!   - `discard(&self, cx: &mut App)` (or `discard(self, cx: &mut App)`)
//! - Table name `"yard.unsaved_drafts"` in `data.sqlite`, owned by `Extension::shell()`,
//!   created lazily on first use, one row per `(extension, key)`.
//! - Delays: 500 ms quiet debounce, 5 s maximum wait during continuous edits.
//! - Size cap: 16 MiB (`16 * 1024 * 1024` bytes). Larger drafts are not written and
//!   any existing row for that key is deleted.

#[path = "support/all_threads_lock.rs"]
mod all_threads_lock;
mod undo_stack_support;

use gpui::{
    AnyWindowHandle, App, Task, TestAppContext, VisualTestContext, WindowHandle, WindowOptions, px,
    size,
};
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use undo_stack_support::{add, stack as undo_stack};
use yard_shell::{
    self as shell, CloseDecision, DataError, DocumentRevision, Extension, Quit, RecoveredDraft,
    SaveResult, Shell, TrackedDocument, rusqlite,
};
use yard_test::{Trace, capture_logs_on_all_threads};

yard_test::install_before_main!();

const DISCARD_ALL: &str = "Discard All";
const CANCEL: &str = "Cancel";
const DRAFTS_TABLE: &str = "yard.unsaved_drafts";
const MAX_DRAFT_BYTES: usize = 16 * 1024 * 1024;
const QUIET_DELAY: Duration = Duration::from_millis(500);
const WAIT_LIMIT: Duration = Duration::from_secs(30);
const EMPTY_RECOVERY_WAIT: Duration = Duration::from_millis(500);
const CLOCK_STEP: Duration = Duration::from_millis(50);

fn warnings_and_errors(trace: &Trace) -> String {
    let lines: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|record| matches!(record.level, log::Level::Warn | log::Level::Error))
        .map(|record| format!("[{}] {}: {}", record.level, record.target, record.message))
        .collect();
    if lines.is_empty() {
        "none".to_owned()
    } else {
        lines.join("\n")
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Snapshot {
    key: String,
    title: String,
    bytes: Vec<u8>,
}

fn init_app(cx: &mut App, data_file: std::path::PathBuf) {
    yard_settings::init(cx);
    yard_i18n::init(cx);
    yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    yard_ui::init(cx);
    shell::init(cx);
    shell::bind_default_keys(cx);
    shell::handle_quit(cx);
    shell::set_data_file(cx, data_file);
    shell::install_recent_documents_for_tests(cx);
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let window = {
        let open = cx.update(|app| app.open_window(WindowOptions::default(), shell::new_shell));
        let slot = Rc::new(RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(open.await);
            })
            .detach();
        });
        cx.run_until_parked();
        slot.borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            window.activate_window();
            window.refresh();
            window.draw(app).clear(app);
        })
        .unwrap();
    cx.run_until_parked();
    window
}

fn track_doc(
    ext: &Extension,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    title: impl Into<gpui::SharedString>,
) -> TrackedDocument {
    let ext = ext.clone();
    let title = title.into();
    AnyWindowHandle::from(window)
        .update(cx, move |_, window, app| {
            ext.track_document(window, app, title, |_, _| Task::ready(SaveResult::Saved))
        })
        .unwrap()
}

fn request_close(window: WindowHandle<Shell>, cx: &TestAppContext) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert!(
        !visual.simulate_close(),
        "YARD owns the window close commit"
    );
    visual.run_until_parked();
}

fn table_exists(data_file: &Path) -> bool {
    let Ok(conn) = rusqlite::Connection::open(data_file) else {
        return false;
    };
    let _ = conn.busy_timeout(Duration::from_millis(50));
    conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [DRAFTS_TABLE],
        |row| row.get::<_, i64>(0),
    )
    .unwrap_or(0)
        > 0
}

fn draft_row_count(data_file: &Path) -> Option<i64> {
    let conn = rusqlite::Connection::open(data_file).ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(50));
    let exists = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [DRAFTS_TABLE],
            |row| row.get::<_, i64>(0),
        )
        .ok()?;
    if exists == 0 {
        return Some(0);
    }
    conn.query_row(
        &format!(r#"SELECT count(*) FROM "{DRAFTS_TABLE}""#),
        [],
        |row| row.get::<_, i64>(0),
    )
    .ok()
}

/// A busy database makes the product retry after a delay on the test's clock,
/// which nothing else moves while a test waits. Other tests measure the draft
/// delays, so the clock moves only once the database was busy.
fn advance_if_busy(app: &mut TestAppContext, trace: &Trace) {
    let busy = trace
        .records()
        .into_iter()
        .any(|record| record.level == log::Level::Warn && record.message.ends_with(": busy"));
    if busy {
        app.executor().advance_clock(CLOCK_STEP);
    }
    app.run_until_parked();
}

fn wait_for_row_count(app: &mut TestAppContext, data_file: &Path, expected: i64, trace: &Trace) {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        advance_if_busy(app, trace);
        if draft_row_count(data_file) == Some(expected) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out after {WAIT_LIMIT:?} waiting for {DRAFTS_TABLE} row count == {expected}, last={:?}\nlogs (warnings/errors):\n{}",
            draft_row_count(data_file),
            warnings_and_errors(trace)
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for_db_flush(app: &mut TestAppContext) {
    static NEXT_SENTINEL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT_SENTINEL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name: &'static str = Box::leak(format!("flush_sentinel_{n}").into_boxed_str());
    let sentinel = app.update(|cx| {
        let ext = Extension::new(cx, name).unwrap();
        ext.write_data(cx, |_| Ok(()))
    });
    let _ = app.update(|cx| cx.foreground_executor().block_on(sentinel));
    app.run_until_parked();
}

fn wait_for_recovery(
    app: &mut TestAppContext,
    calls: &Rc<Cell<usize>>,
    expected_calls: usize,
    trace: &Trace,
) {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        app.executor().advance_clock(CLOCK_STEP);
        app.run_until_parked();
        if calls.get() >= expected_calls {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out after {WAIT_LIMIT:?} waiting for on_recovered_drafts ({} < {expected_calls})\nlogs (warnings/errors):\n{}",
            calls.get(),
            warnings_and_errors(trace)
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn collect_recovered(
    ext: &Extension,
    cx: &mut App,
) -> (Rc<Cell<usize>>, Rc<RefCell<Vec<RecoveredDraft>>>) {
    let calls = Rc::new(Cell::new(0usize));
    let drafts = Rc::new(RefCell::new(Vec::new()));
    let calls_cb = calls.clone();
    let drafts_cb = drafts.clone();
    ext.on_recovered_drafts(cx, move |incoming, _| {
        calls_cb.set(calls_cb.get() + 1);
        drafts_cb.borrow_mut().extend(incoming);
    });
    (calls, drafts)
}

fn snapshots_of(drafts: &Rc<RefCell<Vec<RecoveredDraft>>>) -> Vec<Snapshot> {
    let mut out: Vec<_> = drafts
        .borrow()
        .iter()
        .map(|draft| Snapshot {
            key: draft.key().to_owned(),
            title: draft.title().to_owned(),
            bytes: draft.bytes().to_vec(),
        })
        .collect();
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

fn recover_some(
    cx: &mut TestAppContext,
    data_file: &Path,
    ext_name: &'static str,
    trace: &Trace,
) -> Vec<Snapshot> {
    let mut app = cx.new_app();
    let (calls, drafts) = app.update(|cx| {
        init_app(cx, data_file.to_path_buf());
        let ext = Extension::new(cx, ext_name).unwrap();
        let rec = collect_recovered(&ext, cx);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        rec
    });
    wait_for_recovery(&mut app, &calls, 1, trace);
    let out = snapshots_of(&drafts);
    app.quit();
    app.run_until_parked();
    out
}

fn recover_empty(
    cx: &mut TestAppContext,
    data_file: &Path,
    ext_name: &'static str,
) -> Vec<Snapshot> {
    let app = cx.new_app();
    let (calls, drafts) = app.update(|cx| {
        init_app(cx, data_file.to_path_buf());
        let ext = Extension::new(cx, ext_name).unwrap();
        let rec = collect_recovered(&ext, cx);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        rec
    });
    let deadline = Instant::now() + EMPTY_RECOVERY_WAIT;
    while calls.get() == 0 && Instant::now() < deadline {
        app.executor().advance_clock(CLOCK_STEP);
        app.run_until_parked();
        thread::sleep(Duration::from_millis(10));
    }
    let out = snapshots_of(&drafts);
    app.quit();
    app.run_until_parked();
    out
}

fn advance_and_settle(app: &mut TestAppContext, duration: Duration) {
    app.executor().advance_clock(duration);
    app.run_until_parked();
}

// Item 1: without `keep_drafts`, nothing is written and no snapshot runs.
#[gpui::test]
fn without_keep_drafts_nothing_is_written_and_table_is_not_created(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        capture_logs_on_all_threads(|_trace| {
            cx.executor().allow_parking();
            let home = tempfile::tempdir().unwrap();
            let data_file = yard_paths::Paths::under(home.path()).data_file();

            let mut app = cx.new_app();
            let notes = app.update(|cx| {
                init_app(cx, data_file.clone());
                let ext = Extension::new(cx, "notes").unwrap();
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
                ext
            });
            let window = open_window(&mut app);
            let doc = track_doc(&notes, window, &mut app, "Plain.note");
            app.update(|cx| {
                let _ = doc.set_dirty(cx);
            });
            advance_and_settle(&mut app, Duration::from_secs(10));
            wait_for_db_flush(&mut app);

            assert!(
                !table_exists(&data_file),
                "{DRAFTS_TABLE} must not be created when no document enables drafts"
            );
            app.quit();
            app.run_until_parked();
        });
    });
}

// Item 2: 500 ms quiet debounce, 5 s maximum wait on continuous edits, and
// snapshot runs on the UI thread with the latest title and bytes.
#[gpui::test]
fn debounce_500ms_max_wait_5s_and_snapshot_on_ui_thread(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        capture_logs_on_all_threads(|trace| {
            cx.executor().allow_parking();
            let home = tempfile::tempdir().unwrap();
            let data_file = yard_paths::Paths::under(home.path()).data_file();
            let main_thread = thread::current().id();

            let mut app = cx.new_app();
            let notes = app.update(|cx| {
                init_app(cx, data_file.clone());
                let ext = Extension::new(cx, "notes").unwrap();
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
                ext
            });
            let window = open_window(&mut app);
            let doc = track_doc(&notes, window, &mut app, "Initial.note");

            let text = Rc::new(RefCell::new(String::from("v0")));
            let snapshot_calls = Rc::new(Cell::new(0usize));
            let snapshot_threads = Arc::new(Mutex::new(Vec::new()));

            {
                let text = text.clone();
                let snapshot_calls = snapshot_calls.clone();
                let snapshot_threads = snapshot_threads.clone();
                app.update(|cx| {
                    doc.keep_drafts(cx, "note-1", move |_| {
                        snapshot_calls.set(snapshot_calls.get() + 1);
                        snapshot_threads
                            .lock()
                            .unwrap()
                            .push(thread::current().id());
                        text.borrow().as_bytes().to_vec()
                    });
                });
            }

            // Tracking with drafts enabled does not call snapshot while still clean.
            advance_and_settle(&mut app, Duration::from_secs(6));
            assert_eq!(snapshot_calls.get(), 0);
            wait_for_db_flush(&mut app);
            assert_eq!(draft_row_count(&data_file), Some(0));

            // Burst of 5 edits 100 ms apart coalesces into one snapshot after 500 ms quiet.
            for i in 1..=5 {
                *text.borrow_mut() = format!("burst-{i}");
                app.update(|cx| {
                    let _ = doc.set_dirty(cx);
                });
                if i < 5 {
                    advance_and_settle(&mut app, Duration::from_millis(100));
                }
            }
            assert_eq!(
                snapshot_calls.get(),
                0,
                "must not snapshot during the burst"
            );

            advance_and_settle(&mut app, Duration::from_millis(499));
            assert_eq!(
                snapshot_calls.get(),
                0,
                "must wait the full 500 ms quiet period before snapshotting"
            );

            app.update(|cx| doc.set_title(cx, "Renamed.note"));
            advance_and_settle(&mut app, Duration::from_millis(10));
            assert_eq!(
                snapshot_calls.get(),
                1,
                "burst must coalesce into one snapshot"
            );
            wait_for_row_count(&mut app, &data_file, 1, trace);

            // Steady stream of edits every 200 ms for 6 s must flush at most 5 s after the first edit.
            let before_stream = snapshot_calls.get();
            for step in 1..=30 {
                *text.borrow_mut() = format!("stream-{step}");
                app.update(|cx| {
                    let _ = doc.set_dirty(cx);
                });
                advance_and_settle(&mut app, Duration::from_millis(200));
                if step == 26 {
                    // 26 * 200 ms = 5.2 s since first edit of the stream.
                    assert!(
                        snapshot_calls.get() > before_stream,
                        "continuous edits must still snapshot by the 5 s max wait"
                    );
                }
            }

            // Wait for quiet period after the stream ends so the final text lands.
            advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
            wait_for_row_count(&mut app, &data_file, 1, trace);
            wait_for_db_flush(&mut app);

            let threads = snapshot_threads.lock().unwrap();
            assert!(!threads.is_empty());
            assert!(
                threads.iter().all(|&id| id == main_thread),
                "snapshot callback must run on the UI thread"
            );
            drop(threads);

            app.quit();
            app.run_until_parked();

            let recovered = recover_some(cx, &data_file, "notes", trace);
            assert_eq!(
                recovered,
                vec![Snapshot {
                    key: "note-1".into(),
                    title: "Renamed.note".into(),
                    bytes: b"stream-30".to_vec(),
                }]
            );
        });
    });
}

// Item 3: rows live in `"yard.unsaved_drafts"` owned by `Extension::shell()`,
// denied to ordinary extensions, and replaced per `(extension, key)`.
#[gpui::test]
fn stored_in_yard_unsaved_drafts_denied_to_extensions_and_replaced_per_extension_key(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        capture_logs_on_all_threads(|trace| {
            cx.executor().allow_parking();
            let home = tempfile::tempdir().unwrap();
            let data_file = yard_paths::Paths::under(home.path()).data_file();

            let mut app = cx.new_app();
            let (alpha, beta) = app.update(|cx| {
                init_app(cx, data_file.clone());
                let alpha = Extension::new(cx, "alpha").unwrap();
                let beta = Extension::new(cx, "beta").unwrap();
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
                (alpha, beta)
            });
            let window = open_window(&mut app);
            let doc_a = track_doc(&alpha, window, &mut app, "Alpha One");
            let doc_b = track_doc(&beta, window, &mut app, "Beta One");
            let payload_a = Rc::new(RefCell::new(b"alpha-v1".to_vec()));
            let payload_b = Rc::new(RefCell::new(b"beta-v1".to_vec()));

            app.update(|cx| {
                let payload_a = payload_a.clone();
                doc_a.keep_drafts(cx, "shared-key", move |_| payload_a.borrow().clone());
                let payload_b = payload_b.clone();
                doc_b.keep_drafts(cx, "shared-key", move |_| payload_b.borrow().clone());
                let _ = doc_a.set_dirty(cx);
                let _ = doc_b.set_dirty(cx);
            });
            advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
            wait_for_row_count(&mut app, &data_file, 2, trace);
            assert!(table_exists(&data_file), "expected {DRAFTS_TABLE} table");

            // Replacing the same (extension, key) keeps row count at 2.
            *payload_a.borrow_mut() = b"alpha-v2".to_vec();
            app.update(|cx| {
                doc_a.set_title(cx, "Alpha Two");
                let _ = doc_a.set_dirty(cx);
            });
            advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
            wait_for_db_flush(&mut app);
            assert_eq!(draft_row_count(&data_file), Some(2));

            // Ordinary extensions cannot query the shell-owned table directly.
            let denied = app.update(|cx| {
                let task = alpha.read_data(cx, |db| {
                    db.prepare(&format!(r#"SELECT * FROM "{DRAFTS_TABLE}""#))?;
                    Ok(())
                });
                cx.foreground_executor().block_on(task)
            });
            assert!(
                matches!(
                    denied,
                    Err(DataError::Sql(rusqlite::Error::SqliteFailure(ffi, _)))
                        if ffi.code == rusqlite::ErrorCode::AuthorizationForStatementDenied
                ),
                "ordinary extension must not access {DRAFTS_TABLE}: {denied:?}"
            );

            app.quit();
            app.run_until_parked();

            assert_eq!(
                recover_some(cx, &data_file, "alpha", trace),
                vec![Snapshot {
                    key: "shared-key".into(),
                    title: "Alpha Two".into(),
                    bytes: b"alpha-v2".to_vec(),
                }]
            );
            assert_eq!(
                recover_some(cx, &data_file, "beta", trace),
                vec![Snapshot {
                    key: "shared-key".into(),
                    title: "Beta One".into(),
                    bytes: b"beta-v1".to_vec(),
                }]
            );
        });
    });
}

// Item 4: a draft over 16 MiB is not written and deletes any existing row for that key.
#[gpui::test]
fn draft_over_16_mib_is_not_written_and_deletes_existing_row(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        capture_logs_on_all_threads(|trace| {
            cx.executor().allow_parking();
            let home = tempfile::tempdir().unwrap();
            let data_file = yard_paths::Paths::under(home.path()).data_file();

            let mut app = cx.new_app();
            let notes = app.update(|cx| {
                init_app(cx, data_file.clone());
                let ext = Extension::new(cx, "notes").unwrap();
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
                ext
            });
            let window = open_window(&mut app);
            let doc = track_doc(&notes, window, &mut app, "Big.note");
            let oversized = Rc::new(Cell::new(false));
            {
                let oversized = oversized.clone();
                app.update(|cx| {
                    doc.keep_drafts(cx, "big-doc", move |_| {
                        if oversized.get() {
                            vec![0x5Au8; MAX_DRAFT_BYTES + 1]
                        } else {
                            b"small-valid".to_vec()
                        }
                    });
                    let _ = doc.set_dirty(cx);
                });
            }
            advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
            wait_for_row_count(&mut app, &data_file, 1, trace);

            oversized.set(true);
            app.update(|cx| {
                let _ = doc.set_dirty(cx);
            });
            advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
            wait_for_row_count(&mut app, &data_file, 0, trace);

            app.quit();
            app.run_until_parked();

            assert!(recover_empty(cx, &data_file, "notes").is_empty());
        });
    });
}

// Item 5: `set_clean` deletes the draft only for the current revision.
#[gpui::test]
fn set_clean_deletes_only_for_current_revision(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        capture_logs_on_all_threads(|trace| {
            cx.executor().allow_parking();
            let home = tempfile::tempdir().unwrap();
            let data_file = yard_paths::Paths::under(home.path()).data_file();

            let mut app = cx.new_app();
            let notes = app.update(|cx| {
                init_app(cx, data_file.clone());
                let ext = Extension::new(cx, "notes").unwrap();
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
                ext
            });
            let window = open_window(&mut app);
            let doc = track_doc(&notes, window, &mut app, "Rev.note");
            let payload = Rc::new(RefCell::new(b"rev-1".to_vec()));
            {
                let payload = payload.clone();
                app.update(|cx| {
                    doc.keep_drafts(cx, "rev-doc", move |_| payload.borrow().clone());
                });
            }

            let rev1: DocumentRevision = app.update(|cx| doc.set_dirty(cx));
            advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
            wait_for_row_count(&mut app, &data_file, 1, trace);

            *payload.borrow_mut() = b"rev-2".to_vec();
            let _rev2 = app.update(|cx| doc.set_dirty(cx));
            // Cleaning the older revision while rev2's debounce is pending keeps rev2.
            app.update(|cx| doc.set_clean(cx, rev1));
            advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
            wait_for_row_count(&mut app, &data_file, 1, trace);
            wait_for_db_flush(&mut app);

            // Cleaning the older revision after rev2 is written also keeps rev2.
            app.update(|cx| doc.set_clean(cx, rev1));
            wait_for_db_flush(&mut app);
            assert_eq!(draft_row_count(&data_file), Some(1));

            app.quit();
            app.run_until_parked();
            assert_eq!(
                recover_some(cx, &data_file, "notes", trace),
                vec![Snapshot {
                    key: "rev-doc".into(),
                    title: "Rev.note".into(),
                    bytes: b"rev-2".to_vec(),
                }]
            );

            // Now reopen, edit again, and clean with the current revision -> deleted.
            let mut app2 = cx.new_app();
            let notes2 = app2.update(|cx| {
                init_app(cx, data_file.clone());
                let ext = Extension::new(cx, "notes").unwrap();
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
                ext
            });
            let window2 = open_window(&mut app2);
            let doc2 = track_doc(&notes2, window2, &mut app2, "Rev.note");
            app2.update(|cx| {
                doc2.keep_drafts(cx, "rev-doc", |_| b"rev-3".to_vec());
                let rev3 = doc2.set_dirty(cx);
                doc2.set_clean(cx, rev3);
            });
            wait_for_row_count(&mut app2, &data_file, 0, trace);
            app2.quit();
            app2.run_until_parked();
            assert!(recover_empty(cx, &data_file, "notes").is_empty());
        });
    });
}

// Item 5: a delete is never overtaken by an earlier queued write.
#[gpui::test]
fn delete_is_never_overtaken_by_earlier_queued_write(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        capture_logs_on_all_threads(|trace| {
            cx.executor().allow_parking();
            let home = tempfile::tempdir().unwrap();
            let data_file = yard_paths::Paths::under(home.path()).data_file();

            let mut app = cx.new_app();
            let (notes, blocker) = app.update(|cx| {
                init_app(cx, data_file.clone());
                let notes = Extension::new(cx, "notes").unwrap();
                let blocker = Extension::new(cx, "blocker").unwrap();
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
                (notes, blocker)
            });
            let window = open_window(&mut app);
            let doc = track_doc(&notes, window, &mut app, "Order.note");
            app.update(|cx| {
                doc.keep_drafts(cx, "order-doc", |_| b"stale-payload".to_vec());
            });

            // Hold the single `yard-data` writer thread so the upcoming upsert and delete
            // both queue up in order behind the blocker.
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let block_task = app.read(|cx| {
                blocker.write_data(cx, move |_| {
                    let _ = entered_tx.send(());
                    let _ = release_rx.recv_timeout(WAIT_LIMIT);
                    Ok(())
                })
            });
            entered_rx.recv_timeout(WAIT_LIMIT).unwrap_or_else(|err| {
                panic!(
                    "blocker must enter the yard-data writer thread within {WAIT_LIMIT:?}: {err}\nlogs (warnings/errors):\n{}",
                    warnings_and_errors(trace)
                )
            });

            let rev = app.update(|cx| doc.set_dirty(cx));
            advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
            // Delete while the writer thread is still blocked on the earlier write.
            app.update(|cx| doc.set_clean(cx, rev));

            release_tx.send(()).unwrap();
            let _ = app.update(|cx| cx.foreground_executor().block_on(block_task));
            wait_for_db_flush(&mut app);
            assert_eq!(
                draft_row_count(&data_file),
                Some(0),
                "delete must never be overtaken by an earlier queued upsert"
            );

            app.quit();
            app.run_until_parked();
            assert!(recover_empty(cx, &data_file, "notes").is_empty());
        });
    });
}

// Item 5: Discard All in close check deletes the draft only when the close commits.
#[gpui::test]
fn discard_all_deletes_draft_only_when_close_commits(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        capture_logs_on_all_threads(|trace| {
            cx.executor().allow_parking();
            let home = tempfile::tempdir().unwrap();
            let data_file = yard_paths::Paths::under(home.path()).data_file();

            let mut app = cx.new_app();
            let veto = Rc::new(Cell::new(true));
            let notes = app.update(|cx| {
                init_app(cx, data_file.clone());
                let notes = Extension::new(cx, "notes").unwrap();
                let veto = veto.clone();
                notes.on_close_request(cx, move |_, _, _| {
                    if veto.get() {
                        CloseDecision::Cancel
                    } else {
                        CloseDecision::Allow
                    }
                });
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
                notes
            });
            let window = open_window(&mut app);
            let doc = track_doc(&notes, window, &mut app, "Discard.note");
            app.update(|cx| {
                doc.keep_drafts(cx, "discard-doc", |_| b"keep-until-commit".to_vec());
                let _ = doc.set_dirty(cx);
            });
            advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
            wait_for_row_count(&mut app, &data_file, 1, trace);

            // First close: Discard All, then extension guard vetoes -> draft MUST stay.
            request_close(window, &app);
            assert!(app.has_pending_prompt());
            app.simulate_prompt_answer(DISCARD_ALL);
            app.run_until_parked();
            assert_eq!(app.read(|cx| cx.windows().len()), 1);
            wait_for_db_flush(&mut app);
            assert_eq!(
                draft_row_count(&data_file),
                Some(1),
                "vetoed Discard All must keep the draft"
            );

            // Second close: Quit across two windows, Discard All on first, Cancel on second -> draft stays.
            let window2 = open_window(&mut app);
            let doc2 = track_doc(&notes, window2, &mut app, "Second.note");
            app.update(|cx| {
                let _ = doc2.set_dirty(cx);
            });
            veto.set(false);
            app.update(|cx| shell::dispatch_action(cx, &Quit));
            app.run_until_parked();
            assert!(app.has_pending_prompt());
            app.simulate_prompt_answer(DISCARD_ALL);
            app.run_until_parked();
            assert!(app.has_pending_prompt());
            app.simulate_prompt_answer(CANCEL);
            app.run_until_parked();
            assert_eq!(app.read(|cx| cx.windows().len()), 2);
            wait_for_db_flush(&mut app);
            assert_eq!(
                draft_row_count(&data_file),
                Some(1),
                "Discard All vetoed by Cancel on another window during Quit must keep the draft"
            );

            // Third close: close `window` directly with Discard All and guard allowing -> draft deleted.
            request_close(window, &app);
            assert!(app.has_pending_prompt());
            app.simulate_prompt_answer(DISCARD_ALL);
            app.run_until_parked();
            wait_for_row_count(&mut app, &data_file, 0, trace);

            app.quit();
            app.run_until_parked();
            assert!(recover_empty(cx, &data_file, "notes").is_empty());
        });
    });
}

// Item 5: `TrackedDocument::remove` cancels pending snapshot and deletes any saved row.
#[gpui::test]
fn remove_cancels_pending_snapshot_and_deletes_row(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        capture_logs_on_all_threads(|trace| {
            cx.executor().allow_parking();
            let home = tempfile::tempdir().unwrap();
            let data_file = yard_paths::Paths::under(home.path()).data_file();

            let mut app = cx.new_app();
            let notes = app.update(|cx| {
                init_app(cx, data_file.clone());
                let ext = Extension::new(cx, "notes").unwrap();
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
                ext
            });
            let window = open_window(&mut app);

            let pending_calls = Rc::new(Cell::new(0usize));
            let doc_pending = track_doc(&notes, window, &mut app, "Pending.note");
            {
                let pending_calls = pending_calls.clone();
                app.update(|cx| {
                    doc_pending.keep_drafts(cx, "pending-doc", move |_| {
                        pending_calls.set(pending_calls.get() + 1);
                        b"never".to_vec()
                    });
                    let _ = doc_pending.set_dirty(cx);
                    doc_pending.remove(cx);
                });
            }
            advance_and_settle(&mut app, Duration::from_secs(6));
            assert_eq!(
                pending_calls.get(),
                0,
                "remove must cancel pending snapshot"
            );

            let doc_saved = track_doc(&notes, window, &mut app, "Saved.note");
            app.update(|cx| {
                doc_saved.keep_drafts(cx, "saved-doc", |_| b"to-delete".to_vec());
                let _ = doc_saved.set_dirty(cx);
            });
            advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
            wait_for_row_count(&mut app, &data_file, 1, trace);

            app.update(|cx| doc_saved.remove(cx));
            wait_for_row_count(&mut app, &data_file, 0, trace);

            app.quit();
            app.run_until_parked();
        });
    });
}

// Items 2 & 5: UndoStack `sync` drives draft writes and deletes.
#[gpui::test]
fn undo_stack_sync_drives_draft_write_and_delete(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        capture_logs_on_all_threads(|trace| {
            cx.executor().allow_parking();
            let home = tempfile::tempdir().unwrap();
            let data_file = yard_paths::Paths::under(home.path()).data_file();

            let mut app = cx.new_app();
            let notes = app.update(|cx| {
                init_app(cx, data_file.clone());
                let ext = Extension::new(cx, "notes").unwrap();
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
                ext
            });
            let window = open_window(&mut app);
            let doc = track_doc(&notes, window, &mut app, "Undo.list");
            let (mut stack, _) = undo_stack();
            stack.track(doc.clone());

            let latest = Rc::new(RefCell::new(String::new()));
            {
                let latest = latest.clone();
                app.update(|cx| {
                    doc.keep_drafts(cx, "undo-doc", move |_| latest.borrow().as_bytes().to_vec());
                });
            }

            // Edit + sync writes a draft after 500 ms.
            add(&mut stack, "add-item", "milk");
            *latest.borrow_mut() = "milk".into();
            app.update(|cx| stack.sync(cx));
            advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
            wait_for_row_count(&mut app, &data_file, 1, trace);

            // Undo back to saved state + sync deletes the draft.
            assert!(stack.undo());
            app.update(|cx| stack.sync(cx));
            wait_for_row_count(&mut app, &data_file, 0, trace);

            // Redo + sync writes the draft again.
            assert!(stack.redo());
            *latest.borrow_mut() = "milk-redone".into();
            app.update(|cx| stack.sync(cx));
            advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
            wait_for_row_count(&mut app, &data_file, 1, trace);

            // Saving through the stack + sync deletes the draft.
            let token = stack.begin_save();
            stack.saved(token);
            app.update(|cx| stack.sync(cx));
            wait_for_row_count(&mut app, &data_file, 0, trace);

            app.quit();
            app.run_until_parked();
        });
    });
}

// Items 6 & 7: per-extension recovery independent of clean/unclean exit,
// called once, drafts stay until discarded, and unhandled/disabled extensions keep theirs.
#[gpui::test]
fn recovery_is_per_extension_called_once_and_preserves_unhandled_and_disabled_drafts(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        capture_logs_on_all_threads(|trace| {
            cx.executor().allow_parking();
            let home = tempfile::tempdir().unwrap();
            let data_file = yard_paths::Paths::under(home.path()).data_file();

            // Run 1: write drafts across 4 extensions, then quit cleanly without saving/discarding.
            {
                let mut app = cx.new_app();
                let (alpha, beta, no_handler, disabled_ext) = app.update(|cx| {
                    init_app(cx, data_file.clone());
                    let alpha = Extension::new(cx, "alpha").unwrap();
                    let beta = Extension::new(cx, "beta").unwrap();
                    let no_handler = Extension::new(cx, "no_handler").unwrap();
                    let disabled_ext = Extension::new(cx, "disabled_ext").unwrap();
                    shell::extensions_loaded(cx);
                    shell::files_ready(cx);
                    (alpha, beta, no_handler, disabled_ext)
                });
                let window = open_window(&mut app);
                for (ext, key, title, bytes) in [
                    (&alpha, "a-key", "Alpha Doc", b"alpha-bytes".as_slice()),
                    (&beta, "b-key", "Beta Doc", b"beta-bytes".as_slice()),
                    (
                        &no_handler,
                        "n-key",
                        "Unhandled Doc",
                        b"unhandled-bytes".as_slice(),
                    ),
                    (
                        &disabled_ext,
                        "d-key",
                        "Disabled Doc",
                        b"disabled-bytes".as_slice(),
                    ),
                ] {
                    let doc = track_doc(ext, window, &mut app, title);
                    let bytes = bytes.to_vec();
                    app.update(|cx| {
                        doc.keep_drafts(cx, key, move |_| bytes.clone());
                        let _ = doc.set_dirty(cx);
                    });
                }
                advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
                wait_for_row_count(&mut app, &data_file, 4, trace);
                app.quit();
                app.run_until_parked();
            }

            // Run 2: alpha & beta register handlers; no_handler has none; disabled_ext is disabled.
            {
                let mut app = cx.new_app();
                let ((alpha_calls, alpha_drafts), (beta_calls, beta_drafts)) = app.update(|cx| {
                    init_app(cx, data_file.clone());
                    shell::set_extensions_off(cx, true);
                    let alpha = Extension::new(cx, "alpha").unwrap();
                    let beta = Extension::new(cx, "beta").unwrap();
                    let _no_handler = Extension::new(cx, "no_handler").unwrap();
                    let _disabled_ext = Extension::new_for_startup(cx, "disabled_ext", false);
                    let a = collect_recovered(&alpha, cx);
                    let b = collect_recovered(&beta, cx);
                    shell::extensions_loaded(cx);
                    shell::files_ready(cx);
                    (a, b)
                });
                wait_for_recovery(&mut app, &alpha_calls, 1, trace);
                wait_for_recovery(&mut app, &beta_calls, 1, trace);
                // Triggering startup hooks again must not call handlers a second time.
                app.update(|cx| {
                    shell::extensions_loaded(cx);
                    shell::files_ready(cx);
                });
                app.run_until_parked();
                assert_eq!(alpha_calls.get(), 1, "alpha handler must be called once");
                assert_eq!(beta_calls.get(), 1, "beta handler must be called once");

                assert_eq!(
                    snapshots_of(&alpha_drafts),
                    vec![Snapshot {
                        key: "a-key".into(),
                        title: "Alpha Doc".into(),
                        bytes: b"alpha-bytes".to_vec(),
                    }]
                );
                assert_eq!(
                    snapshots_of(&beta_drafts),
                    vec![Snapshot {
                        key: "b-key".into(),
                        title: "Beta Doc".into(),
                        bytes: b"beta-bytes".to_vec(),
                    }]
                );

                // Discard beta's draft; leave alpha's draft un-discarded.
                let beta_draft = beta_drafts.borrow_mut().pop().unwrap();
                app.update(|cx| beta_draft.discard(cx));
                wait_for_row_count(&mut app, &data_file, 3, trace);

                app.quit();
                app.run_until_parked();
            }

            // Run 3: re-enable disabled_ext and give every extension a handler.
            assert_eq!(
                recover_some(cx, &data_file, "alpha", trace),
                vec![Snapshot {
                    key: "a-key".into(),
                    title: "Alpha Doc".into(),
                    bytes: b"alpha-bytes".to_vec(),
                }],
                "un-discarded draft must remain across restarts"
            );
            assert!(
                recover_empty(cx, &data_file, "beta").is_empty(),
                "discarded draft must not reappear"
            );
            assert_eq!(
                recover_some(cx, &data_file, "no_handler", trace),
                vec![Snapshot {
                    key: "n-key".into(),
                    title: "Unhandled Doc".into(),
                    bytes: b"unhandled-bytes".to_vec(),
                }],
                "draft of extension with no handler must stay untouched"
            );
            assert_eq!(
                recover_some(cx, &data_file, "disabled_ext", trace),
                vec![Snapshot {
                    key: "d-key".into(),
                    title: "Disabled Doc".into(),
                    bytes: b"disabled-bytes".to_vec(),
                }],
                "draft of disabled extension must stay untouched until re-enabled"
            );
        });
    });
}

// Item 6: a leftover draft is cleared when a tracked document of that extension
// with the same key is saved (`set_clean`), discarded, or removed.
#[gpui::test]
fn tracking_same_key_clean_discard_or_remove_clears_leftover_draft(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        capture_logs_on_all_threads(|trace| {
            cx.executor().allow_parking();
            let home = tempfile::tempdir().unwrap();
            let data_file = yard_paths::Paths::under(home.path()).data_file();

            // Run 1: leave 3 drafts for `alpha`.
            {
                let mut app = cx.new_app();
                let alpha = app.update(|cx| {
                    init_app(cx, data_file.clone());
                    let ext = Extension::new(cx, "alpha").unwrap();
                    shell::extensions_loaded(cx);
                    shell::files_ready(cx);
                    ext
                });
                let window = open_window(&mut app);
                for key in ["k-save", "k-discard", "k-remove"] {
                    let doc = track_doc(&alpha, window, &mut app, key);
                    app.update(|cx| {
                        doc.keep_drafts(cx, key, move |_| key.as_bytes().to_vec());
                        let _ = doc.set_dirty(cx);
                    });
                }
                advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
                wait_for_row_count(&mut app, &data_file, 3, trace);
                app.quit();
                app.run_until_parked();
            }

            // Run 2: resolve the 3 keys through save, discard, and remove (without calling draft.discard).
            {
                let mut app = cx.new_app();
                let (alpha, calls, drafts) = app.update(|cx| {
                    init_app(cx, data_file.clone());
                    let alpha = Extension::new(cx, "alpha").unwrap();
                    let (calls, drafts) = collect_recovered(&alpha, cx);
                    shell::extensions_loaded(cx);
                    shell::files_ready(cx);
                    (alpha, calls, drafts)
                });
                wait_for_recovery(&mut app, &calls, 1, trace);
                assert_eq!(drafts.borrow().len(), 3);

                let window = open_window(&mut app);
                let doc_save = track_doc(&alpha, window, &mut app, "k-save");
                let doc_discard = track_doc(&alpha, window, &mut app, "k-discard");
                let doc_remove = track_doc(&alpha, window, &mut app, "k-remove");
                app.update(|cx| {
                    doc_save.keep_drafts(cx, "k-save", |_| b"saved".to_vec());
                    doc_discard.keep_drafts(cx, "k-discard", |_| b"discarded".to_vec());
                    doc_remove.keep_drafts(cx, "k-remove", |_| b"removed".to_vec());

                    let rev_save = doc_save.set_dirty(cx);
                    doc_save.set_clean(cx, rev_save);
                    doc_remove.remove(cx);
                    let _ = doc_discard.set_dirty(cx);
                });
                request_close(window, &app);
                assert!(app.has_pending_prompt());
                app.simulate_prompt_answer(DISCARD_ALL);
                app.run_until_parked();
                wait_for_row_count(&mut app, &data_file, 0, trace);

                app.quit();
                app.run_until_parked();
            }

            // Run 3: nothing left to recover.
            assert!(recover_empty(cx, &data_file, "alpha").is_empty());
        });
    });
}
