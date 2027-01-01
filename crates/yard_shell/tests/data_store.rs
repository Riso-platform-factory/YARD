#[path = "support/retry_time.rs"]
mod retry_time;

use gpui::{AnyWindowHandle, TestAppContext, WindowHandle, WindowOptions, px, size};
use std::{
    cell::Cell,
    path::Path,
    rc::Rc,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tracing::Level;
use yard_shell::{self as shell, CloseDecision, DataError, Db, Shell, rusqlite};
use yard_test::{Trace, capture_trace};

yard_test::install_before_main!();

const NOTES_STEPS: &[&str] = &[
    r#"CREATE TABLE "notes.items" (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"#,
    r#"ALTER TABLE "notes.items" ADD COLUMN done INTEGER NOT NULL DEFAULT 0"#,
];
const ALPHA_STEPS: &[&str] =
    &[r#"CREATE TABLE "alpha.items" (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"#];
const BETA_STEPS: &[&str] =
    &[r#"CREATE TABLE "beta.items" (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"#];

// Through the handle: `set_data_file` with `Paths::data_file()`, `migrate_data` in init,
// then `write_data` and `read_data` run off the main thread after migrations and return
// what was written.
#[gpui::test]
async fn extension_migrates_writes_and_reads_off_main_thread(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let paths = yard_paths::Paths::under(dir.path());
    let file = paths.data_file();
    assert_eq!(file, dir.path().join("data/data.sqlite"));

    let main_thread = thread::current().id();
    let app = cx.new_app();
    let notes = app.update(|cx| {
        shell::set_data_file(cx, file.clone());
        let ext = shell::Extension::new(cx, "notes").unwrap();
        ext.migrate_data(cx, NOTES_STEPS);
        ext
    });

    // Queued immediately after `migrate_data`: must wait for migrations and run off main thread.
    let write_task = app.read(|cx| {
        notes.write_data(cx, move |db: &Db| {
            assert_ne!(
                thread::current().id(),
                main_thread,
                "write_data must run off the main thread"
            );
            db.execute(
                r#"INSERT INTO "notes.items" (text, done) VALUES (?1, ?2)"#,
                ("buy milk", 1),
            )?;
            Ok(())
        })
    });
    write_task.await.unwrap();

    let read_task = app.read(|cx| {
        notes.read_data(cx, move |db: &Db| {
            assert_ne!(
                thread::current().id(),
                main_thread,
                "read_data must run off the main thread"
            );
            let mut stmt = db.prepare(r#"SELECT text, done FROM "notes.items" ORDER BY id"#)?;
            let mapped = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()
        })
    });
    let rows = read_task.await.unwrap();
    assert_eq!(rows, vec![("buy milk".to_owned(), 1)]);

    app.quit();
    app.run_until_parked();
}

// Quitting waits for writes already queued before quit, so they are in the file afterwards.
#[gpui::test]
async fn quitting_waits_for_queued_writes(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let file = yard_paths::Paths::under(dir.path()).data_file();

    let app = cx.new_app();
    let notes = app.update(|cx| {
        shell::set_data_file(cx, file.clone());
        let ext = shell::Extension::new(cx, "notes").unwrap();
        ext.migrate_data(cx, NOTES_STEPS);
        ext
    });

    // Queue a brief slow write followed by several more writes right before quit without awaiting.
    app.read(|cx| {
        notes
            .write_data(cx, |db: &Db| {
                thread::sleep(Duration::from_millis(30));
                db.execute(
                    r#"INSERT INTO "notes.items" (text, done) VALUES (?1, ?2)"#,
                    ("item-00", 0),
                )?;
                Ok(())
            })
            .detach();
        for index in 1..=10usize {
            notes
                .write_data(cx, move |db: &Db| {
                    db.execute(
                        r#"INSERT INTO "notes.items" (text, done) VALUES (?1, ?2)"#,
                        (format!("item-{index:02}"), 1),
                    )?;
                    Ok(())
                })
                .detach();
        }
    });

    app.quit();
    app.run_until_parked();

    let raw = rusqlite::Connection::open(&file).unwrap();
    let rows = raw
        .prepare(r#"SELECT text FROM "notes.items" ORDER BY id"#)
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    let expected: Vec<String> = (0..=10).map(|index| format!("item-{index:02}")).collect();
    assert_eq!(
        rows, expected,
        "every write queued before quit must be committed to the file"
    );
}

// Isolation through the handle: extension `alpha` cannot read extension `beta`'s table.
#[gpui::test]
async fn extension_cannot_read_another_extensions_table_through_handle(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let file = yard_paths::Paths::under(dir.path()).data_file();

    let app = cx.new_app();
    let (alpha, beta) = app.update(|cx| {
        shell::set_data_file(cx, file.clone());
        let alpha = shell::Extension::new(cx, "alpha").unwrap();
        let beta = shell::Extension::new(cx, "beta").unwrap();
        alpha.migrate_data(cx, ALPHA_STEPS);
        beta.migrate_data(cx, BETA_STEPS);
        (alpha, beta)
    });

    app.read(|cx| {
        beta.write_data(cx, |db: &Db| {
            db.execute(
                r#"INSERT INTO "beta.items" (text) VALUES (?1)"#,
                ["beta-only"],
            )?;
            Ok(())
        })
    })
    .await
    .unwrap();

    let peek = app
        .read(|cx| {
            alpha.read_data(cx, |db: &Db| {
                db.query_row(r#"SELECT text FROM "beta.items""#, [], |row| {
                    row.get::<_, String>(0)
                })
            })
        })
        .await;
    assert!(
        matches!(
            peek,
            Err(DataError::Sql(rusqlite::Error::SqliteFailure(ffi, _)))
                if ffi.code == rusqlite::ErrorCode::AuthorizationForStatementDenied
        ),
        "alpha reading beta's table must be refused by the authorizer, got {peek:?}"
    );

    let beta_text: String = app
        .read(|cx| {
            beta.read_data(cx, |db: &Db| {
                db.query_row(r#"SELECT text FROM "beta.items""#, [], |row| row.get(0))
            })
        })
        .await
        .unwrap();
    assert_eq!(beta_text, "beta-only");

    app.quit();
    app.run_until_parked();
}

fn quitting_count(trace: &Trace) -> usize {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "app-quit")
        .flat_map(|group| trace.lines_in(&group))
        .filter(|line| line.level == Level::DEBUG && line.message == "quitting")
        .count()
}

fn drain_results(trace: &Trace) -> Vec<String> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "app-quit")
        .flat_map(|group| trace.lines_in(&group))
        .filter(|line| line.level == Level::DEBUG)
        .filter_map(|line| line.fields.get("result").cloned())
        .collect()
}

fn setup_shell(app: &mut TestAppContext) {
    app.update(|cx| {
        yard_ui::init(cx);
        shell::bind_default_keys(cx);
        shell::handle_quit(cx);
    });
}

fn open_window(app: &mut TestAppContext) -> WindowHandle<Shell> {
    let window = {
        let open = app.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
        let slot = Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        app.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(open.await);
            })
            .detach();
        });
        app.run_until_parked();
        slot.borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    app.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    window
}

fn wait_until(app: &TestAppContext, timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        app.run_until_parked();
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::yield_now();
    }
}

fn hold_exclusive_lock(
    file: &Path,
    hold: Duration,
) -> (thread::JoinHandle<()>, mpsc::Receiver<()>) {
    let file = file.to_path_buf();
    let (locked_tx, locked_rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let locker = rusqlite::Connection::open(&file).unwrap();
        locker.execute_batch("BEGIN EXCLUSIVE").unwrap();
        locked_tx.send(()).unwrap();
        thread::sleep(hold);
        locker.execute_batch("ROLLBACK").unwrap();
    });
    (handle, locked_rx)
}

fn queue_note_items(app: &TestAppContext, notes: &shell::Extension, count: usize) {
    app.read(|cx| {
        for index in 0..count {
            notes
                .write_data(cx, move |db: &Db| {
                    db.execute(
                        r#"INSERT INTO "notes.items" (text, done) VALUES (?1, ?2)"#,
                        (format!("item-{index:02}"), 1),
                    )?;
                    Ok(())
                })
                .detach();
        }
    });
}

fn read_note_items(file: &Path) -> Vec<String> {
    let raw = rusqlite::Connection::open(file).unwrap();
    raw.prepare(r#"SELECT text FROM "notes.items" ORDER BY id"#)
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

async fn setup_notes_db(app: &mut TestAppContext, file: &Path) -> shell::Extension {
    let notes = app.update(|cx| {
        shell::set_data_file(cx, file.to_path_buf());
        let ext = shell::Extension::new(cx, "notes").unwrap();
        ext.migrate_data(cx, NOTES_STEPS);
        ext
    });
    // Ensure the table exists on disk before a second Connection opens BEGIN EXCLUSIVE.
    app.read(|cx| {
        notes.read_data(cx, |db: &Db| {
            db.query_row(r#"SELECT count(*) FROM "notes.items""#, [], |row| {
                row.get::<_, i64>(0)
            })
        })
    })
    .await
    .unwrap();
    notes
}

// 2. Dispatching `yard::Quit` waits past GPUI's 200 ms timeout for a 350 ms write lock.
#[gpui::test]
async fn quit_via_action_waits_beyond_200ms_lock_and_persists_all_writes(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let file = yard_paths::Paths::under(dir.path()).data_file();
    let mut app = cx.new_app();
    setup_shell(&mut app);
    let _window = open_window(&mut app);
    let notes = setup_notes_db(&mut app, &file).await;

    let (locker, elapsed) = capture_trace(|trace| {
        let (locker, locked_rx) = hold_exclusive_lock(&file, Duration::from_millis(350));
        locked_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        queue_note_items(&app, &notes, 10);
        let started = Instant::now();
        app.update(|cx| cx.dispatch_action(&shell::Quit));
        assert!(
            wait_until(&app, Duration::from_secs(5), || quitting_count(trace) == 1),
            "yard::Quit must finish quitting after the 350 ms lock clears"
        );
        (locker, started.elapsed())
    });
    locker.join().unwrap();

    assert!(
        elapsed >= Duration::from_millis(200),
        "yard::Quit must wait past GPUI's 200 ms timeout, finished in {elapsed:?}"
    );
    let expected: Vec<String> = (0..10).map(|index| format!("item-{index:02}")).collect();
    assert_eq!(read_note_items(&file), expected);
}

// 3a. The last-window close path drains queued writes via `prepare_to_quit` past 200 ms.
#[gpui::test]
async fn last_window_close_waits_for_queued_writes(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let file = yard_paths::Paths::under(dir.path()).data_file();
    let mut app = cx.new_app();
    setup_shell(&mut app);
    let notes = setup_notes_db(&mut app, &file).await;

    let finished = Rc::new(Cell::new(false));
    let finished_in_cb = finished.clone();
    let (locker, elapsed) = capture_trace(|_| {
        let (locker, locked_rx) = hold_exclusive_lock(&file, Duration::from_millis(350));
        locked_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let started = Instant::now();
        queue_note_items(&app, &notes, 6);
        app.update(|cx| {
            let allowed = shell::finish_last_window_close(true, cx, |cx| {
                shell::prepare_to_quit(cx, move |cx| {
                    finished_in_cb.set(true);
                    cx.quit();
                });
            });
            assert!(allowed);
        });
        assert!(
            wait_until(&app, Duration::from_secs(5), || finished.get()),
            "last-window quit must wait for queued writes and then run finish"
        );
        (locker, started.elapsed())
    });
    locker.join().unwrap();

    assert!(
        elapsed >= Duration::from_millis(200),
        "last-window quit must wait past 200 ms, finished in {elapsed:?}"
    );
    let expected: Vec<String> = (0..6).map(|index| format!("item-{index:02}")).collect();
    assert_eq!(read_note_items(&file), expected);
}

// 3b. The guarded quit path drains queued writes past 200 ms before quitting.
#[gpui::test]
async fn close_guard_quit_waits_for_queued_writes(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let file = yard_paths::Paths::under(dir.path()).data_file();
    let mut app = cx.new_app();
    setup_shell(&mut app);
    let notes = setup_notes_db(&mut app, &file).await;
    app.update(|cx| {
        let guard = shell::Extension::new(cx, "guard").unwrap();
        guard.on_close_request(cx, |_, _, _| CloseDecision::Allow);
    });
    let _window = open_window(&mut app);

    let (locker, elapsed) = capture_trace(|trace| {
        let (locker, locked_rx) = hold_exclusive_lock(&file, Duration::from_millis(350));
        locked_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        queue_note_items(&app, &notes, 6);
        let started = Instant::now();
        app.update(|cx| cx.dispatch_action(&shell::Quit));
        assert!(
            wait_until(&app, Duration::from_secs(5), || quitting_count(trace) == 1),
            "guarded quit must finish quitting after the 350 ms lock clears"
        );
        (locker, started.elapsed())
    });
    locker.join().unwrap();

    assert!(
        elapsed >= Duration::from_millis(200),
        "guarded quit must wait past 200 ms, finished in {elapsed:?}"
    );
    let expected: Vec<String> = (0..6).map(|index| format!("item-{index:02}")).collect();
    assert_eq!(read_note_items(&file), expected);
}

// 4. A failed/timed-out flush keeps the app open with a prompt; Retry drains once unblocked.
#[gpui::test]
async fn a_failed_flush_keeps_the_app_open_and_retry_saves_once_unblocked(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let file = yard_paths::Paths::under(dir.path()).data_file();
    let mut app = cx.new_app();
    setup_shell(&mut app);
    let _window = open_window(&mut app);
    let notes = setup_notes_db(&mut app, &file).await;

    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    capture_trace(|trace| {
        app.read(|cx| {
            notes
                .write_data(cx, move |db: &Db| {
                    let _ = started_tx.send(());
                    let _ = release_rx.recv();
                    db.execute(
                        r#"INSERT INTO "notes.items" (text, done) VALUES (?1, ?2)"#,
                        ("blocker", 1),
                    )?;
                    Ok(())
                })
                .detach();
            notes
                .write_data(cx, |db: &Db| {
                    db.execute(
                        r#"INSERT INTO "notes.items" (text, done) VALUES (?1, ?2)"#,
                        ("queued-after-blocker", 1),
                    )?;
                    Ok(())
                })
                .detach();
        });
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();

        app.update(|cx| cx.dispatch_action(&shell::Quit));
        assert!(
            wait_until(&app, Duration::from_secs(15), || app.has_pending_prompt()),
            "a timed-out drain must keep the app open and show a Retry / Quit Anyway prompt"
        );
        assert_eq!(
            quitting_count(trace),
            0,
            "the app must not quit while the failure prompt is open"
        );

        // Saving is accepted again after a failed drain; queue one more row and unblock.
        app.read(|cx| {
            notes
                .write_data(cx, |db: &Db| {
                    db.execute(
                        r#"INSERT INTO "notes.items" (text, done) VALUES (?1, ?2)"#,
                        ("queued-while-open", 1),
                    )?;
                    Ok(())
                })
                .detach();
        });
        let _ = release_tx.send(());
        app.simulate_prompt_answer("Retry");
        assert!(
            wait_until(&app, Duration::from_secs(5), || quitting_count(trace) == 1),
            "Retry must drain and quit once the writer is unblocked"
        );
    });

    assert_eq!(
        read_note_items(&file),
        vec![
            "blocker".to_owned(),
            "queued-after-blocker".to_owned(),
            "queued-while-open".to_owned(),
        ]
    );
}

// 5. Choosing Quit Anyway exits immediately without waiting for the drain timeout again.
#[gpui::test]
async fn quit_anyway_quits_without_waiting_again(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut retries = retry_time::RetryBudget::standard();
    loop {
        let dir = tempfile::tempdir().unwrap();
        let file = yard_paths::Paths::under(dir.path()).data_file();
        let mut app = cx.new_app();
        setup_shell(&mut app);
        let _window = open_window(&mut app);
        let notes = setup_notes_db(&mut app, &file).await;

        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (answer_elapsed, drain_count) = capture_trace(|trace| {
            app.read(|cx| {
                notes
                    .write_data(cx, move |_: &Db| {
                        let _ = started_tx.send(());
                        let _ = release_rx.recv();
                        Ok(())
                    })
                    .detach();
            });
            started_rx.recv_timeout(Duration::from_secs(30)).unwrap();

            app.update(|cx| cx.dispatch_action(&shell::Quit));
            assert!(
                wait_until(&app, Duration::from_secs(30), || app.has_pending_prompt()),
                "expected timeout prompt while writer is blocked"
            );
            assert_eq!(quitting_count(trace), 0);

            let started = Instant::now();
            app.simulate_prompt_answer("Quit Anyway");
            assert!(
                wait_until(&app, Duration::from_secs(30), || quitting_count(trace) == 1),
                "Quit Anyway must quit while the writer is still blocked"
            );
            (started.elapsed(), drain_results(trace).len())
        });
        let _ = release_tx.send(());
        assert_eq!(
            drain_count, 1,
            "Quit Anyway must not start a second drain before quitting"
        );

        if answer_elapsed < Duration::from_millis(500) {
            break;
        }
        retries.fail_or_retry(format_args!(
            "Quit Anyway must not wait for the drain timeout again, took {answer_elapsed:?}"
        ));
    }
}

// 6. A second Quit while a drain is running joins the first: one drain, at most one prompt.
#[gpui::test]
async fn a_second_quit_while_draining_joins_the_first(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let file = yard_paths::Paths::under(dir.path()).data_file();
    let mut app = cx.new_app();
    setup_shell(&mut app);
    let _window = open_window(&mut app);
    let notes = setup_notes_db(&mut app, &file).await;

    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    capture_trace(|trace| {
        app.read(|cx| {
            notes
                .write_data(cx, move |db: &Db| {
                    let _ = started_tx.send(());
                    let _ = release_rx.recv();
                    db.execute(
                        r#"INSERT INTO "notes.items" (text, done) VALUES (?1, ?2)"#,
                        ("item-joined", 1),
                    )?;
                    Ok(())
                })
                .detach();
        });
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();

        app.update(|cx| cx.dispatch_action(&shell::Quit));
        app.run_until_parked();
        app.update(|cx| cx.dispatch_action(&shell::Quit));

        assert!(
            wait_until(&app, Duration::from_secs(15), || app.has_pending_prompt()),
            "expected one timeout prompt"
        );
        let results = drain_results(trace);
        assert_eq!(
            results.len(),
            1,
            "a second Quit while draining must join the first drain: {results:?}"
        );
        assert_eq!(quitting_count(trace), 0);

        let _ = release_tx.send(());
        app.simulate_prompt_answer("Retry");
        assert!(
            !app.has_pending_prompt(),
            "at most one prompt must be shown for joined Quit calls"
        );
        assert!(
            wait_until(&app, Duration::from_secs(5), || quitting_count(trace) == 1),
            "Retry must complete the single joined quit"
        );
    });

    assert_eq!(read_note_items(&file), vec!["item-joined".to_owned()]);
}
