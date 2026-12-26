//! Logging contract test for `prepare_to_quit` (`app-quit` group).

use gpui::{AnyWindowHandle, TestAppContext, WindowHandle, WindowOptions, px, size};
use std::{
    fs,
    sync::mpsc,
    time::{Duration, Instant},
};
use tracing::Level;
use yard_shell::{self as shell, Db, Shell};
use yard_test::{Trace, TraceLine, capture_logs};

yard_test::install_before_main!();

const NOTES_STEPS: &[&str] =
    &[r#"CREATE TABLE "notes.items" (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"#];
const SECRET_SQL_MARKER: &str = "SECRET_QUIT_SQL_VALUE_99";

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
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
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
        std::thread::yield_now();
    }
}

fn app_quit_result_lines(trace: &Trace) -> Vec<TraceLine> {
    drain_result_lines(trace, "app-quit")
}

fn drain_result_lines(trace: &Trace, group_name: &str) -> Vec<TraceLine> {
    let group_ids: Vec<u64> = trace
        .groups()
        .into_iter()
        .filter(|group| group.name == group_name)
        .map(|group| group.id)
        .collect();
    trace
        .lines()
        .into_iter()
        .filter(|line| {
            line.level == Level::DEBUG
                && line.group.is_some_and(|id| group_ids.contains(&id))
                && line.fields.contains_key("result")
        })
        .collect()
}

fn assert_no_path_or_sql(trace: &Trace, forbidden: &[&str]) {
    for group in trace.groups().into_iter().filter(|g| g.name == "app-quit") {
        for (key, value) in &group.fields {
            for needle in forbidden {
                assert!(
                    !value.contains(needle),
                    "app-quit group field {key} leaked {needle:?}: {value}"
                );
            }
        }
        for line in trace.lines_in(&group) {
            for needle in forbidden {
                assert!(
                    !line.message.contains(needle),
                    "app-quit line message leaked {needle:?}: {}",
                    line.message
                );
                for (key, value) in &line.fields {
                    assert!(
                        !value.contains(needle),
                        "app-quit line field {key} leaked {needle:?}: {value}"
                    );
                }
            }
        }
    }
    for record in trace.records() {
        for needle in forbidden {
            assert!(
                !record.message.contains(needle),
                "diagnostic log leaked {needle:?}: {}",
                record.message
            );
        }
    }
}

#[gpui::test]
fn app_quit_group_logs_result_and_elapsed_without_path_or_sql(cx: &mut TestAppContext) {
    // 1. result = "ok"
    {
        let dir = tempfile::tempdir().unwrap();
        let data_file = dir.path().join("data.sqlite");
        let dir_text = dir.path().to_string_lossy().into_owned();
        let mut app = cx.new_app();
        app.executor().allow_parking();
        setup_shell(&mut app);
        let _window = open_window(&mut app);
        let notes = app.update(|cx| {
            shell::set_data_file(cx, data_file.clone());
            let ext = shell::Extension::new(cx, "notes").unwrap();
            ext.migrate_data(cx, NOTES_STEPS);
            ext
        });
        capture_logs(|trace| {
            app.update(|cx| {
                notes
                    .write_data(cx, |db: &Db| {
                        db.execute(
                            r#"INSERT INTO "notes.items" (text) VALUES (?1)"#,
                            [SECRET_SQL_MARKER],
                        )?;
                        Ok(())
                    })
                    .detach();
                cx.dispatch_action(&shell::Quit);
            });
            assert!(
                wait_until(&app, Duration::from_secs(5), || {
                    !app_quit_result_lines(trace).is_empty()
                }),
                "expected debug! with result inside app-quit"
            );
            let lines = app_quit_result_lines(trace);
            assert_eq!(lines.len(), 1, "{lines:#?}");
            assert_eq!(
                lines[0].fields.get("result").map(String::as_str),
                Some("ok")
            );
            let elapsed = lines[0]
                .fields
                .get("elapsed_ms")
                .expect("app-quit debug line must include elapsed_ms");
            assert!(
                elapsed.parse::<u64>().is_ok(),
                "elapsed_ms must be numeric: {elapsed}"
            );
            assert_no_path_or_sql(
                trace,
                &[
                    dir_text.as_str(),
                    "data.sqlite",
                    "state.json",
                    "session.json",
                    "INSERT INTO",
                    "SELECT ",
                    SECRET_SQL_MARKER,
                ],
            );
        });
    }

    // 2. result = "failed"
    {
        let dir = tempfile::tempdir().unwrap();
        let state_file = dir.path().join("state.json");
        let dir_text = dir.path().to_string_lossy().into_owned();
        let mut app = cx.new_app();
        setup_shell(&mut app);
        app.update(|cx| {
            shell::set_state_file(cx, state_file.clone());
        });
        let _window = open_window(&mut app);
        app.run_until_parked();
        // Obstruct the path only after startup recorded it as writable; creating
        // the directory beforehand would mark it Unreadable/Protected (skipped).
        if state_file.exists() {
            fs::remove_file(&state_file).unwrap();
        }
        fs::create_dir(&state_file).unwrap();
        app.update(|cx| {
            shell::state_changed(cx);
        });
        capture_logs(|trace| {
            app.update(|cx| cx.dispatch_action(&shell::Quit));
            app.run_until_parked();
            let lines = app_quit_result_lines(trace);
            assert_eq!(lines.len(), 1, "{lines:#?}");
            assert_eq!(
                lines[0].fields.get("result").map(String::as_str),
                Some("failed")
            );
            let elapsed = lines[0]
                .fields
                .get("elapsed_ms")
                .expect("app-quit debug line must include elapsed_ms");
            assert!(
                elapsed.parse::<u64>().is_ok(),
                "elapsed_ms must be numeric: {elapsed}"
            );
            assert_no_path_or_sql(
                trace,
                &[
                    dir_text.as_str(),
                    "state.json",
                    "data.sqlite",
                    "session.json",
                    "INSERT INTO",
                    "SELECT ",
                ],
            );
            app.simulate_prompt_answer("Quit Anyway");
            app.run_until_parked();
        });
    }

    // 3. result = "timeout"
    {
        let dir = tempfile::tempdir().unwrap();
        let data_file = dir.path().join("data.sqlite");
        let dir_text = dir.path().to_string_lossy().into_owned();
        let mut app = cx.new_app();
        app.executor().allow_parking();
        setup_shell(&mut app);
        let _window = open_window(&mut app);
        let notes = app.update(|cx| {
            shell::set_data_file(cx, data_file.clone());
            let ext = shell::Extension::new(cx, "notes").unwrap();
            ext.migrate_data(cx, NOTES_STEPS);
            ext
        });
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        capture_logs(|trace| {
            app.update(|cx| {
                notes
                    .write_data(cx, move |db: &Db| {
                        let _ = started_tx.send(());
                        let _ = release_rx.recv();
                        db.execute(
                            r#"INSERT INTO "notes.items" (text) VALUES (?1)"#,
                            [SECRET_SQL_MARKER],
                        )?;
                        Ok(())
                    })
                    .detach();
            });
            started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            app.update(|cx| cx.dispatch_action(&shell::Quit));
            assert!(
                wait_until(&app, Duration::from_secs(15), || app.has_pending_prompt()),
                "expected timeout prompt while database writer is blocked"
            );
            let lines = app_quit_result_lines(trace);
            assert_eq!(lines.len(), 1, "{lines:#?}");
            assert_eq!(
                lines[0].fields.get("result").map(String::as_str),
                Some("timeout")
            );
            let elapsed = lines[0]
                .fields
                .get("elapsed_ms")
                .expect("app-quit debug line must include elapsed_ms");
            assert!(
                elapsed.parse::<u64>().is_ok(),
                "elapsed_ms must be numeric: {elapsed}"
            );
            assert_no_path_or_sql(
                trace,
                &[
                    dir_text.as_str(),
                    "data.sqlite",
                    "state.json",
                    "session.json",
                    "INSERT INTO",
                    "SELECT ",
                    SECRET_SQL_MARKER,
                ],
            );
            app.simulate_prompt_answer("Quit Anyway");
            app.run_until_parked();
        });
        let _ = release_tx.send(());
    }
}

#[gpui::test]
fn last_close_without_a_job_hook_keeps_the_prompt_and_drains_once(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state.json");
    let mut app = cx.new_app();
    app.executor().allow_parking();
    setup_shell(&mut app);
    let (release, blocked) = mpsc::channel();
    app.update(|cx| {
        shell::set_last_window_policy(cx, shell::LastWindowPolicy::Quit);
        shell::set_state_file(cx, state.clone());
        shell::set_data_file(cx, dir.path().join("data.sqlite"));
        let notes = shell::Extension::new(cx, "notes").unwrap();
        notes
            .write_data(cx, move |_| {
                let _ = blocked.recv();
                Ok(())
            })
            .detach();
    });
    let window = open_window(&mut app);
    let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
    fs::create_dir(&state).unwrap();
    capture_logs(|trace| {
        assert!(!visual.simulate_close());
        app.run_until_parked();
        assert!(
            app.has_pending_prompt(),
            "file failure must surface while SQLite is blocked"
        );
        let results = drain_result_lines(trace, "window-close-request");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].fields["result"], "failed");
        assert!(
            trace
                .groups()
                .iter()
                .filter(|g| g.name == "file-write")
                .all(|g| !g.fields.contains_key("path"))
        );

        assert!(!visual.simulate_close());
        app.run_until_parked();
        assert!(app.has_pending_prompt());
        assert!(
            trace
                .lines()
                .iter()
                .any(|line| line.level == Level::INFO && line.message == "already in progress")
        );

        app.simulate_prompt_answer("Quit Anyway");
        app.run_until_parked();
        assert!(app.windows().is_empty());
        assert!(app.read(shell::last_window_close_pending));
        assert!(
            app.update(
                |cx| shell::finish_last_window_close(true, cx, |cx| shell::commit_saves(cx))
            )
        );
        assert_eq!(drain_result_lines(trace, "window-close-request").len(), 1);
    });
    release.send(()).unwrap();
}
