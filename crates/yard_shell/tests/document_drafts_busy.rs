//! Busy-database tests for unsaved document drafts (YARD #246).
//!
//! Each test holds a real second `rusqlite::Connection` write lock on another
//! thread (`BEGIN IMMEDIATE`, or `BEGIN EXCLUSIVE` where the file is not in WAL
//! mode yet) until the test itself observes the busy warning and releases the
//! lock. Cases a–d assert what a user needs when the lock is released; they may
//! fail today until `yard_shell/documents` retries after `DataError::Busy`.

#[path = "support/all_threads_lock.rs"]
mod all_threads_lock;

use gpui::{AnyWindowHandle, App, Task, TestAppContext, WindowHandle, WindowOptions, px, size};
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use yard_shell::{
    self as shell, Extension, RecoveredDraft, SaveResult, Shell, TrackedDocument, rusqlite,
};
use yard_test::{Trace, capture_logs_on_all_threads};

yard_test::install_before_main!();

const DRAFTS_TABLE: &str = "yard.unsaved_drafts";
const QUIET_DELAY: Duration = Duration::from_millis(500);
const CLOCK_STEP: Duration = Duration::from_millis(50);
const EXTRA_CLOCK_WAIT: Duration = Duration::from_secs(5);
const WAIT_LIMIT: Duration = Duration::from_secs(30);
const EMPTY_RECOVERY_WAIT: Duration = Duration::from_millis(500);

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

fn wait_for_warning(app: &mut TestAppContext, trace: &Trace, needle: &str) -> String {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        app.run_until_parked();
        if let Some(found) = trace
            .records()
            .into_iter()
            .find(|record| record.level == log::Level::Warn && record.message.contains(needle))
        {
            return format!("[{}] {}: {}", found.level, found.target, found.message);
        }
        assert!(
            Instant::now() < deadline,
            "timed out after {WAIT_LIMIT:?} waiting for WARN containing {needle:?}\nlogs (warnings/errors):\n{}",
            warnings_and_errors(trace)
        );
        thread::sleep(Duration::from_millis(10));
    }
}

struct LockHolder {
    release: Option<mpsc::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl LockHolder {
    fn hold(data_file: &Path, begin_sql: &'static str) -> Self {
        let file = data_file.to_path_buf();
        let (ready_tx, ready_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let thread = thread::spawn(move || {
            let conn = rusqlite::Connection::open(&file).expect("open locker connection");
            conn.busy_timeout(WAIT_LIMIT)
                .expect("set locker busy_timeout");
            conn.execute_batch(begin_sql).expect("acquire lock");
            ready_tx.send(()).expect("signal lock held");
            let _ = release_rx.recv();
            conn.execute_batch("ROLLBACK").expect("release lock");
        });
        ready_rx
            .recv_timeout(WAIT_LIMIT)
            .expect("locker thread must acquire lock");
        Self {
            release: Some(release_tx),
            thread: Some(thread),
        }
    }

    fn release(mut self) {
        if let Some(release) = self.release.take() {
            let _ = release.send(());
        }
        if let Some(thread) = self.thread.take() {
            thread.join().expect("locker thread panicked");
        }
    }
}

impl Drop for LockHolder {
    fn drop(&mut self) {
        if let Some(release) = self.release.take() {
            let _ = release.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn leave_wal(data_file: &Path) {
    let deadline = Instant::now() + WAIT_LIMIT;
    let conn = rusqlite::Connection::open(data_file).unwrap();
    conn.busy_timeout(Duration::from_millis(100)).unwrap();
    loop {
        // Leaving WAL does not honor SQLite's busy_timeout while the previous
        // app's database threads are still closing their connections.
        let problem = match conn.query_row("PRAGMA journal_mode = DELETE", [], |row| {
            row.get::<_, String>(0)
        }) {
            Ok(mode) if mode.eq_ignore_ascii_case("delete") => return,
            Ok(mode) => format!("journal_mode stayed {mode:?}"),
            Err(error)
                if matches!(
                    error.sqlite_error_code(),
                    Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
                ) =>
            {
                error.to_string()
            }
            Err(error) => panic!("unexpected SQLite error leaving WAL mode: {error}"),
        };

        assert!(
            Instant::now() < deadline,
            "timed out after {WAIT_LIMIT:?} waiting for {} to leave WAL mode: {problem}",
            data_file.display()
        );
        thread::sleep(Duration::from_millis(10));
    }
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

fn draft_bytes(data_file: &Path, extension: &str, key: &str) -> Option<Vec<u8>> {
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
        return None;
    }
    conn.query_row(
        &format!(r#"SELECT contents FROM "{DRAFTS_TABLE}" WHERE extension = ?1 AND key = ?2"#),
        (extension, key),
        |row| row.get(0),
    )
    .ok()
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

fn wait_for_row_count(app: &mut TestAppContext, data_file: &Path, expected: i64, trace: &Trace) {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        advance_and_settle(app, CLOCK_STEP);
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

fn wait_for_draft_bytes(
    app: &mut TestAppContext,
    data_file: &Path,
    extension: &str,
    key: &str,
    expected: &[u8],
    trace: &Trace,
) {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        advance_and_settle(app, CLOCK_STEP);
        if draft_bytes(data_file, extension, key).as_deref() == Some(expected) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out after {WAIT_LIMIT:?} waiting for draft bytes to reach {DRAFTS_TABLE} (present={}, len={:?})\nlogs (warnings/errors):\n{}",
            draft_bytes(data_file, extension, key).is_some(),
            draft_bytes(data_file, extension, key).map(|b| b.len()),
            warnings_and_errors(trace)
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for_db_flush(app: &mut TestAppContext) {
    static NEXT_SENTINEL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT_SENTINEL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name: &'static str = Box::leak(format!("busy_flush_sentinel_{n}").into_boxed_str());
    let sentinel = app.update(|cx| {
        let ext = Extension::new(cx, name).unwrap();
        ext.write_data(cx, |_| Ok(()))
    });
    let _ = app.update(|cx| cx.foreground_executor().block_on(sentinel));
    app.run_until_parked();
}

fn advance_and_settle(app: &mut TestAppContext, duration: Duration) {
    app.executor().advance_clock(duration);
    app.run_until_parked();
}

fn advance_in_steps(app: &mut TestAppContext, total: Duration) {
    let mut elapsed = Duration::ZERO;
    while elapsed < total {
        let step = CLOCK_STEP.min(total - elapsed);
        advance_and_settle(app, step);
        elapsed += step;
    }
}

// 2a: a write lock held past BUSY_TIMEOUT when a draft is due, then released:
// the draft lands in the file without another edit.
#[gpui::test]
fn busy_when_draft_write_is_due_lands_after_release_without_another_edit(cx: &mut TestAppContext) {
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
            let doc = track_doc(&notes, window, &mut app, "Busy Write.note");
            let payload = Rc::new(RefCell::new(b"before-lock".to_vec()));
            {
                let payload = payload.clone();
                app.update(|cx| {
                    doc.keep_drafts(cx, "busy-write", move |_| payload.borrow().clone());
                    let _ = doc.set_dirty(cx);
                });
            }
            advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
            wait_for_draft_bytes(
                &mut app,
                &data_file,
                "notes",
                "busy-write",
                b"before-lock",
                trace,
            );

            // DB is now in WAL mode with yard.unsaved_drafts present.
            let locker = LockHolder::hold(&data_file, "BEGIN IMMEDIATE");
            *payload.borrow_mut() = b"after-lock".to_vec();
            app.update(|cx| {
                let _ = doc.set_dirty(cx);
            });
            advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
            let _warn = wait_for_warning(&mut app, trace, "could not write document draft: busy");

            locker.release();
            wait_for_draft_bytes(
                &mut app,
                &data_file,
                "notes",
                "busy-write",
                b"after-lock",
                trace,
            );

            app.quit();
            app.run_until_parked();
        });
    });
}

// 2b: a lock held past BUSY_TIMEOUT when the drafts table is created for the first time,
// then released: the table is created and the draft lands without another edit.
#[gpui::test]
fn busy_when_table_is_first_created_lands_after_release_without_another_edit(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        capture_logs_on_all_threads(|trace| {
            cx.executor().allow_parking();
            let home = tempfile::tempdir().unwrap();
            let data_file = yard_paths::Paths::under(home.path()).data_file();
            std::fs::create_dir_all(data_file.parent().unwrap()).unwrap();
            {
                // Seed an empty non-WAL SQLite file without yard.unsaved_drafts.
                let conn = rusqlite::Connection::open(&data_file).unwrap();
                conn.execute_batch("CREATE TABLE seed (id INTEGER)")
                    .unwrap();
            }

            let locker = LockHolder::hold(&data_file, "BEGIN EXCLUSIVE");

            let mut app = cx.new_app();
            let notes = app.update(|cx| {
                init_app(cx, data_file.clone());
                let ext = Extension::new(cx, "notes").unwrap();
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
                ext
            });
            let window = open_window(&mut app);
            let doc = track_doc(&notes, window, &mut app, "First Table.note");
            app.update(|cx| {
                doc.keep_drafts(cx, "first-table", |_| b"first-draft".to_vec());
                let _ = doc.set_dirty(cx);
            });
            // Advance past the debounce while the lock is still held so both the initial
            // CREATE TABLE and the draft write run against the busy database.
            advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
            let _create_warn = wait_for_warning(
                &mut app,
                trace,
                "could not create the document drafts table: busy",
            );
            let _write_warn =
                wait_for_warning(&mut app, trace, "could not write document draft: busy");

            locker.release();
            wait_for_draft_bytes(
                &mut app,
                &data_file,
                "notes",
                "first-table",
                b"first-draft",
                trace,
            );

            app.quit();
            app.run_until_parked();
        });
    });
}

// 2c: a write lock held past BUSY_TIMEOUT when a draft is deleted after a save,
// then released: the row is gone and the next start does not offer it.
#[gpui::test]
fn busy_when_draft_is_deleted_after_save_removes_row_after_release(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        capture_logs_on_all_threads(|trace| {
            cx.executor().allow_parking();
            let home = tempfile::tempdir().unwrap();
            let data_file = yard_paths::Paths::under(home.path()).data_file();

            {
                let mut app = cx.new_app();
                let notes = app.update(|cx| {
                    init_app(cx, data_file.clone());
                    let ext = Extension::new(cx, "notes").unwrap();
                    shell::extensions_loaded(cx);
                    shell::files_ready(cx);
                    ext
                });
                let window = open_window(&mut app);
                let doc = track_doc(&notes, window, &mut app, "Busy Delete.note");
                let rev = app.update(|cx| {
                    doc.keep_drafts(cx, "busy-delete", |_| b"saved-later".to_vec());
                    doc.set_dirty(cx)
                });
                advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
                wait_for_row_count(&mut app, &data_file, 1, trace);

                let locker = LockHolder::hold(&data_file, "BEGIN IMMEDIATE");
                app.update(|cx| doc.set_clean(cx, rev));
                let _warn =
                    wait_for_warning(&mut app, trace, "could not delete document draft: busy");

                locker.release();
                wait_for_row_count(&mut app, &data_file, 0, trace);

                app.quit();
                app.run_until_parked();
            }

            // Next start must not offer the deleted draft.
            let app2 = cx.new_app();
            let calls = Rc::new(Cell::new(0usize));
            let count = Rc::new(Cell::new(0usize));
            let calls_cb = calls.clone();
            let count_cb = count.clone();
            app2.update(|cx| {
                init_app(cx, data_file.clone());
                let notes = Extension::new(cx, "notes").unwrap();
                notes.on_recovered_drafts(cx, move |incoming, _| {
                    calls_cb.set(calls_cb.get() + 1);
                    count_cb.set(count_cb.get() + incoming.len());
                });
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
            });
            let deadline = Instant::now() + EMPTY_RECOVERY_WAIT;
            while calls.get() == 0 && Instant::now() < deadline {
                app2.run_until_parked();
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(
                count.get(),
                0,
                "deleted draft must not be offered on next start"
            );
            app2.quit();
            app2.run_until_parked();
        });
    });
}

// 2d: at a start whose first read finds the file busy, then released:
// the handler still receives the drafts, once.
#[gpui::test]
fn busy_on_startup_recovery_delivers_drafts_once_after_release(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        capture_logs_on_all_threads(|trace| {
            cx.executor().allow_parking();
            let home = tempfile::tempdir().unwrap();
            let data_file = yard_paths::Paths::under(home.path()).data_file();

            {
                let mut app = cx.new_app();
                let notes = app.update(|cx| {
                    init_app(cx, data_file.clone());
                    let ext = Extension::new(cx, "notes").unwrap();
                    shell::extensions_loaded(cx);
                    shell::files_ready(cx);
                    ext
                });
                let window = open_window(&mut app);
                let doc = track_doc(&notes, window, &mut app, "Busy Recover.note");
                app.update(|cx| {
                    doc.keep_drafts(cx, "busy-recover", |_| b"recover-me".to_vec());
                    let _ = doc.set_dirty(cx);
                });
                advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
                wait_for_row_count(&mut app, &data_file, 1, trace);
                app.quit();
                app.run_until_parked();
            }

            // Switch to DELETE journal mode so BEGIN EXCLUSIVE blocks the next run's open/read.
            leave_wal(&data_file);
            let locker = LockHolder::hold(&data_file, "BEGIN EXCLUSIVE");

            let mut app2 = cx.new_app();
            let calls = Rc::new(Cell::new(0usize));
            let drafts: Rc<RefCell<Vec<RecoveredDraft>>> = Rc::new(RefCell::new(Vec::new()));
            let calls_cb = calls.clone();
            let drafts_cb = drafts.clone();
            app2.update(|cx| {
                init_app(cx, data_file.clone());
                let notes = Extension::new(cx, "notes").unwrap();
                notes.on_recovered_drafts(cx, move |incoming, _| {
                    calls_cb.set(calls_cb.get() + 1);
                    drafts_cb.borrow_mut().extend(incoming);
                });
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
            });
            let _warn =
                wait_for_warning(&mut app2, trace, "could not recover document drafts: busy");

            locker.release();

            let deadline = Instant::now() + WAIT_LIMIT;
            loop {
                advance_and_settle(&mut app2, CLOCK_STEP);
                if calls.get() > 0 {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "timed out after {WAIT_LIMIT:?} waiting for on_recovered_drafts after busy cleared\nlogs (warnings/errors):\n{}",
                    warnings_and_errors(trace)
                );
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(calls.get(), 1, "handler must be called once");
            assert_eq!(drafts.borrow().len(), 1);
            assert_eq!(drafts.borrow()[0].bytes(), b"recover-me");

            advance_in_steps(&mut app2, EXTRA_CLOCK_WAIT);
            wait_for_db_flush(&mut app2);
            assert_eq!(
                calls.get(),
                1,
                "handler must still have been called once after 5 s more"
            );

            app2.quit();
            app2.run_until_parked();
        });
    });
}

// A busy delete after save must not wipe a newer edit written before the retry runs.
#[gpui::test]
fn busy_delete_after_save_does_not_remove_newer_draft(cx: &mut TestAppContext) {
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
            let doc = track_doc(&notes, window, &mut app, "Delete Then Edit.note");
            let payload = Rc::new(RefCell::new(b"before-save".to_vec()));
            let rev = {
                let payload = payload.clone();
                app.update(|cx| {
                    doc.keep_drafts(cx, "delete-then-edit", move |_| payload.borrow().clone());
                    doc.set_dirty(cx)
                })
            };
            advance_and_settle(&mut app, QUIET_DELAY + Duration::from_millis(50));
            wait_for_draft_bytes(
                &mut app,
                &data_file,
                "notes",
                "delete-then-edit",
                b"before-save",
                trace,
            );

            let locker = LockHolder::hold(&data_file, "BEGIN IMMEDIATE");
            app.update(|cx| doc.set_clean(cx, rev));
            let _warn = wait_for_warning(&mut app, trace, "could not delete document draft: busy");

            *payload.borrow_mut() = b"after-edit".to_vec();
            app.update(|cx| {
                let _ = doc.set_dirty(cx);
            });
            locker.release();

            wait_for_draft_bytes(
                &mut app,
                &data_file,
                "notes",
                "delete-then-edit",
                b"after-edit",
                trace,
            );
            advance_in_steps(&mut app, EXTRA_CLOCK_WAIT);
            wait_for_db_flush(&mut app);
            assert_eq!(
                draft_bytes(&data_file, "notes", "delete-then-edit").as_deref(),
                Some(b"after-edit".as_slice()),
                "retried busy delete must not remove a newer draft"
            );

            app.quit();
            app.run_until_parked();
        });
    });
}

// With an untouched draft of the previous run: recovery hit Busy at start,
// then before it succeeds the extension writes a new draft and saves (deletes)
// a previous-run draft. Only the untouched previous-run draft is delivered once.
#[gpui::test]
fn busy_startup_recovery_excludes_current_run_write_and_save(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        capture_logs_on_all_threads(|trace| {
            cx.executor().allow_parking();
            let home = tempfile::tempdir().unwrap();
            let data_file = yard_paths::Paths::under(home.path()).data_file();

            {
                let mut app = cx.new_app();
                let notes = app.update(|cx| {
                    init_app(cx, data_file.clone());
                    let ext = Extension::new(cx, "notes").unwrap();
                    shell::extensions_loaded(cx);
                    shell::files_ready(cx);
                    ext
                });
                let window = open_window(&mut app);
                let doc_saved = track_doc(&notes, window, &mut app, "Saved In Run2.note");
                let doc_untouched = track_doc(&notes, window, &mut app, "Untouched.note");
                app.update(|cx| {
                    doc_saved.keep_drafts(cx, "saved-in-run2", |_| b"old-saved".to_vec());
                    doc_untouched.keep_drafts(cx, "untouched", |_| b"keep-me".to_vec());
                    let _ = doc_saved.set_dirty(cx);
                    let _ = doc_untouched.set_dirty(cx);
                });
                advance_and_settle(&mut app, QUIET_DELAY + CLOCK_STEP);
                wait_for_row_count(&mut app, &data_file, 2, trace);
                app.quit();
                app.run_until_parked();
            }

            leave_wal(&data_file);
            let locker = LockHolder::hold(&data_file, "BEGIN EXCLUSIVE");

            let mut app2 = cx.new_app();
            let calls = Rc::new(Cell::new(0usize));
            let drafts: Rc<RefCell<Vec<RecoveredDraft>>> = Rc::new(RefCell::new(Vec::new()));
            let calls_cb = calls.clone();
            let drafts_cb = drafts.clone();
            let notes2 = app2.update(|cx| {
                init_app(cx, data_file.clone());
                let notes = Extension::new(cx, "notes").unwrap();
                notes.on_recovered_drafts(cx, move |incoming, _| {
                    calls_cb.set(calls_cb.get() + 1);
                    drafts_cb.borrow_mut().extend(incoming);
                });
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
                notes
            });
            // Wait until recovery fails with Busy and parks on its 1 s retry timer (fake clock = 0).
            let _recover_warn =
                wait_for_warning(&mut app2, trace, "could not recover document drafts: busy");

            // (b) Reopen and save a previous-run draft while locked; delete parks on its 1 s timer.
            let window2 = open_window(&mut app2);
            let doc_saved = track_doc(&notes2, window2, &mut app2, "Saved In Run2.note");
            app2.update(|cx| {
                doc_saved.keep_drafts(cx, "saved-in-run2", |_| b"old-saved".to_vec());
                let rev = doc_saved.set_dirty(cx);
                doc_saved.set_clean(cx, rev);
            });
            let _delete_warn =
                wait_for_warning(&mut app2, trace, "could not delete document draft: busy");

            // (a) Keep and edit a new draft; advance 550 ms (< 1 s retry timers) so its write is queued.
            let doc_live = track_doc(&notes2, window2, &mut app2, "Live New.note");
            app2.update(|cx| {
                doc_live.keep_drafts(cx, "live-new", |_| b"live-bytes".to_vec());
                let _ = doc_live.set_dirty(cx);
            });
            advance_and_settle(&mut app2, QUIET_DELAY + CLOCK_STEP);

            // Release and flush before the 1 s timers fire so live-new is definitely on disk
            // when recovery retries, while saved-in-run2's delete retry is still pending.
            locker.release();
            wait_for_db_flush(&mut app2);
            assert_eq!(
                draft_bytes(&data_file, "notes", "live-new").as_deref(),
                Some(b"live-bytes".as_slice()),
                "live-new draft must be written before recovery retries"
            );

            let deadline = Instant::now() + WAIT_LIMIT;
            loop {
                advance_and_settle(&mut app2, CLOCK_STEP);
                if calls.get() > 0 && draft_bytes(&data_file, "notes", "saved-in-run2").is_none() {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "timed out after {WAIT_LIMIT:?} waiting for recovery and delete retry (calls={}, saved_present={})\nlogs (warnings/errors):\n{}",
                    calls.get(),
                    draft_bytes(&data_file, "notes", "saved-in-run2").is_some(),
                    warnings_and_errors(trace)
                );
                thread::sleep(Duration::from_millis(10));
            }
            advance_in_steps(&mut app2, EXTRA_CLOCK_WAIT);
            wait_for_db_flush(&mut app2);

            let recovered_keys: Vec<_> = drafts
                .borrow()
                .iter()
                .map(|draft| draft.key().to_owned())
                .collect();
            assert_eq!(calls.get(), 1, "handler must be called once");
            assert_eq!(
                recovered_keys,
                vec!["untouched".to_owned()],
                "recovery must exclude drafts written or saved in the current run"
            );
            assert_eq!(drafts.borrow()[0].bytes(), b"keep-me");
            assert_eq!(
                draft_bytes(&data_file, "notes", "live-new").as_deref(),
                Some(b"live-bytes".as_slice())
            );
            assert!(draft_bytes(&data_file, "notes", "saved-in-run2").is_none());

            app2.quit();
            app2.run_until_parked();
        });
    });
}

// With no untouched draft left: when every previous-run draft is saved in the
// current run and only a live new draft exists when busy recovery succeeds, the handler
// must not be called.
#[gpui::test]
fn busy_startup_recovery_skips_handler_when_no_untouched_draft_remains(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        capture_logs_on_all_threads(|trace| {
            cx.executor().allow_parking();
            let home = tempfile::tempdir().unwrap();
            let data_file = yard_paths::Paths::under(home.path()).data_file();

            {
                let mut app = cx.new_app();
                let notes = app.update(|cx| {
                    init_app(cx, data_file.clone());
                    let ext = Extension::new(cx, "notes").unwrap();
                    shell::extensions_loaded(cx);
                    shell::files_ready(cx);
                    ext
                });
                let window = open_window(&mut app);
                let doc_saved = track_doc(&notes, window, &mut app, "Saved In Run2.note");
                app.update(|cx| {
                    doc_saved.keep_drafts(cx, "saved-in-run2", |_| b"old-saved".to_vec());
                    let _ = doc_saved.set_dirty(cx);
                });
                advance_and_settle(&mut app, QUIET_DELAY + CLOCK_STEP);
                wait_for_row_count(&mut app, &data_file, 1, trace);
                app.quit();
                app.run_until_parked();
            }

            leave_wal(&data_file);
            let locker = LockHolder::hold(&data_file, "BEGIN EXCLUSIVE");

            let mut app2 = cx.new_app();
            let calls = Rc::new(Cell::new(0usize));
            let received_keys: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
            let calls_cb = calls.clone();
            let keys_cb = received_keys.clone();
            let notes2 = app2.update(|cx| {
                init_app(cx, data_file.clone());
                let notes = Extension::new(cx, "notes").unwrap();
                notes.on_recovered_drafts(cx, move |incoming, _| {
                    calls_cb.set(calls_cb.get() + 1);
                    keys_cb
                        .borrow_mut()
                        .extend(incoming.into_iter().map(|draft| draft.key().to_owned()));
                });
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
                notes
            });
            let _recover_warn =
                wait_for_warning(&mut app2, trace, "could not recover document drafts: busy");

            let window2 = open_window(&mut app2);
            let doc_saved = track_doc(&notes2, window2, &mut app2, "Saved In Run2.note");
            app2.update(|cx| {
                doc_saved.keep_drafts(cx, "saved-in-run2", |_| b"old-saved".to_vec());
                let rev = doc_saved.set_dirty(cx);
                doc_saved.set_clean(cx, rev);
            });
            let _delete_warn =
                wait_for_warning(&mut app2, trace, "could not delete document draft: busy");

            let doc_live = track_doc(&notes2, window2, &mut app2, "Live New.note");
            app2.update(|cx| {
                doc_live.keep_drafts(cx, "live-new", |_| b"live-bytes".to_vec());
                let _ = doc_live.set_dirty(cx);
            });
            advance_and_settle(&mut app2, QUIET_DELAY + CLOCK_STEP);

            locker.release();
            wait_for_db_flush(&mut app2);
            assert_eq!(
                draft_bytes(&data_file, "notes", "live-new").as_deref(),
                Some(b"live-bytes".as_slice()),
                "live-new draft must be written before recovery retries"
            );

            wait_for_row_count(&mut app2, &data_file, 1, trace);
            advance_in_steps(&mut app2, EXTRA_CLOCK_WAIT);
            wait_for_db_flush(&mut app2);

            assert_eq!(
                calls.get(),
                0,
                "handler must not be called when no untouched previous-run draft remains (got keys={:?})",
                *received_keys.borrow()
            );
            assert_eq!(
                draft_bytes(&data_file, "notes", "live-new").as_deref(),
                Some(b"live-bytes".as_slice())
            );
            assert!(draft_bytes(&data_file, "notes", "saved-in-run2").is_none());

            app2.quit();
            app2.run_until_parked();
        });
    });
}

// 2e: when a draft write ends as busy while prepare_to_quit waits for the
// database and the file stays busy, quit ends when that one write ends: no second
// snapshot/write is asked for, and no "Quit Anyway" prompt is shown.
#[gpui::test]
fn quitting_while_file_stays_busy_ends_within_limit_without_hang_or_panic(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        capture_logs_on_all_threads(|trace| {
            cx.executor().allow_parking();
            let home = tempfile::tempdir().unwrap();
            let data_file = yard_paths::Paths::under(home.path()).data_file();

            let mut app = cx.new_app();
            let (notes, blocker) = app.update(|cx| {
                init_app(cx, data_file.clone());
                let ext = Extension::new(cx, "notes").unwrap();
                let blocker = Extension::new(cx, "quit_blocker").unwrap();
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
                (ext, blocker)
            });
            let window = open_window(&mut app);
            let doc = track_doc(&notes, window, &mut app, "Busy Quit.note");
            let payload = Rc::new(RefCell::new(b"initial".to_vec()));
            let snapshots = Rc::new(Cell::new(0usize));
            {
                let payload = payload.clone();
                let snapshots = snapshots.clone();
                app.update(|cx| {
                    doc.keep_drafts(cx, "busy-quit", move |_| {
                        snapshots.set(snapshots.get() + 1);
                        payload.borrow().clone()
                    });
                    let _ = doc.set_dirty(cx);
                });
            }
            advance_and_settle(&mut app, QUIET_DELAY + CLOCK_STEP);
            wait_for_row_count(&mut app, &data_file, 1, trace);

            snapshots.set(0);
            let locker = LockHolder::hold(&data_file, "BEGIN IMMEDIATE");
            *payload.borrow_mut() = b"pending-at-quit".to_vec();
            app.update(|cx| {
                let _ = doc.set_dirty(cx);
            });
            advance_and_settle(&mut app, QUIET_DELAY + CLOCK_STEP);
            assert_eq!(
                snapshots.get(),
                1,
                "expected exactly one snapshot to queue the write before quit"
            );

            // Queue a read behind the busy write so wait_for_database stays active until
            // the busy write's completion task has run on the main thread (eliminating the
            // race between SaveQueue::changed and quit-database waking up).
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let blocker_task = app.read(|cx| {
                blocker.read_data(cx, move |_| {
                    let _ = entered_tx.send(());
                    let _ = release_rx.recv_timeout(WAIT_LIMIT);
                    Ok(())
                })
            });

            let started = Instant::now();
            let finished = Rc::new(Cell::new(false));
            let finished_cb = finished.clone();
            app.update(|cx| {
                shell::prepare_to_quit(cx, move |_| {
                    finished_cb.set(true);
                });
            });
            app.run_until_parked();

            let entered_deadline = Instant::now() + WAIT_LIMIT;
            loop {
                app.run_until_parked();
                if entered_rx.try_recv().is_ok() {
                    break;
                }
                assert!(
                    Instant::now() < entered_deadline,
                    "timed out waiting for blocker read after the busy draft write finished\nlogs (warnings/errors):\n{}",
                    warnings_and_errors(trace)
                );
                thread::sleep(Duration::from_millis(10));
            }
            let _warn = wait_for_warning(&mut app, trace, "could not write document draft: busy");
            // Ensure the busy-write continuation runs on the main thread before releasing.
            app.run_until_parked();
            release_tx.send(()).unwrap();
            let _ = app.update(|cx| cx.foreground_executor().block_on(blocker_task));

            let deadline = Instant::now() + WAIT_LIMIT;
            while !finished.get() && !app.has_pending_prompt() && Instant::now() < deadline {
                app.run_until_parked();
                thread::sleep(Duration::from_millis(10));
            }
            let elapsed = started.elapsed();
            let prompted = app.has_pending_prompt();
            if prompted {
                app.simulate_prompt_answer("Quit Anyway");
                app.run_until_parked();
            }

            // Release only after prepare_to_quit has settled.
            locker.release();
            assert!(
                trace
                    .records()
                    .into_iter()
                    .any(|r| r.level == log::Level::Warn
                        && r.message.contains("the database is busy")),
                "expected busy warning while quitting\nlogs (warnings/errors):\n{}",
                warnings_and_errors(trace)
            );
            assert!(
                trace
                    .records()
                    .into_iter()
                    .all(|r| r.level != log::Level::Error),
                "unexpected ERROR while quitting with busy database:\n{}",
                warnings_and_errors(trace)
            );
            assert!(
                !prompted,
                "quit showed the Quit Anyway prompt after {elapsed:?} (snapshots={})\nlogs (warnings/errors):\n{}",
                snapshots.get(),
                warnings_and_errors(trace)
            );
            assert!(
                finished.get(),
                "quit hung while database stayed busy after {elapsed:?}\nlogs (warnings/errors):\n{}",
                warnings_and_errors(trace)
            );
            assert_eq!(
                snapshots.get(),
                1,
                "quit must not request a second draft snapshot after the in-flight write ended as busy"
            );

            app.quit();
            app.run_until_parked();
        });
    });
}
