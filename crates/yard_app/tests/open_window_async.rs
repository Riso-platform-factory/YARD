//! Contract tests for YARD#199 slice 3: async `yard_app::open_window` /
//! `try_open_window`, single-flight window opening across concurrent reopens,
//! saved `window.json` restore, and the fatal-error (`already_running`) window.

#[allow(dead_code)]
#[path = "support/keyboard_layout_trace.rs"]
mod capture;
#[allow(dead_code)]
#[path = "support/window_sizes.rs"]
mod support;

use futures::FutureExt as _;
use gpui::{AppContext as _, TestAppContext};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use support::{Fixture, application, bounds, dimensions, rect, save_window, saved_rect};

// Every test reaches the same tracing callsites, including those without a capture.
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[gpui::test]
fn second_reopen_while_first_window_open_is_pending_opens_one_window(root: &mut TestAppContext) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    let cx = root.new_app();
    let app = application();
    let trace = capture::Trace::default();
    let opened = Rc::new(Cell::new(0usize));
    cx.update(|cx| {
        fixture.init(cx, app);
        let count = opened.clone();
        yard_app::observe_window_creation(cx, move |_| {
            count.set(count.get() + 1);
        });
    });
    tracing::subscriber::with_default(trace.clone(), || {
        cx.update(|cx| {
            assert!(cx.windows().is_empty());
            yard_shell::reopen(cx);
            yard_shell::reopen(cx);
        });
        cx.run_until_parked();
    });
    assert_eq!(cx.windows().len(), 1, "only one window should open");
    assert_eq!(
        opened.get(),
        1,
        "only one platform window creation should run"
    );
    let captured = trace.0.lock().unwrap();
    let reopen_groups: Vec<_> = captured
        .groups
        .iter()
        .enumerate()
        .filter(|(_, group)| group.name == "app-reopen")
        .collect();
    assert_eq!(reopen_groups.len(), 2, "{reopen_groups:#?}");
    let second_id = tracing::span::Id::from_u64(reopen_groups[1].0 as u64 + 1);
    assert!(
        captured.lines.iter().any(|line| {
            line.group.as_ref() == Some(&second_id)
                && line.level == tracing::Level::DEBUG
                && line
                    .fields
                    .get("message")
                    .is_some_and(|message| message == "window open pending")
        }),
        "expected debug!(\"window open pending\") in the second app-reopen group: {:#?}",
        captured.lines
    );
}

#[gpui::test]
fn saved_window_json_restores_into_one_window_at_saved_bounds_after_task_resolves(
    root: &mut TestAppContext,
) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    let mut cx = root.new_app();
    let app = application();
    let expected = rect(110., 125., 860., 610.);
    let pending = cx.update(|cx| {
        fixture.init(cx, app);
        let display = cx.primary_display().unwrap().uuid().unwrap().to_string();
        let file = fixture.paths.window_file();
        save_window(&file, &display, saved_rect(110., 125., 860., 610.));
        yard_app::open_window(cx, app, Some(file), None)
    });
    cx.run_until_parked();
    let window = pending
        .now_or_never()
        .expect("saved window open task completed");
    assert_eq!(cx.windows(), [window]);
    assert_eq!(bounds(&mut cx, window), expected);
}

#[gpui::test]
fn fatal_error_window_opens_prompt_and_exits_one_when_dismissed(root: &mut TestAppContext) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut cx = root.new_app();
    let app = application();
    let observed_sizes = Rc::new(RefCell::new(Vec::new()));
    let exit_code = Rc::new(Cell::new(None));
    let pending = cx.update(|cx| {
        let sizes = observed_sizes.clone();
        yard_app::observe_window_creation(cx, move |options| {
            sizes
                .borrow_mut()
                .push(options.window_bounds.map(|bounds| bounds.get_bounds().size));
        });
        let code_slot = exit_code.clone();
        yard_app::open_already_running_window(cx, app, move |code| {
            code_slot.set(Some(code));
        })
    });
    cx.run_until_parked();
    assert_eq!(*observed_sizes.borrow(), [Some(dimensions(420., 160.))]);
    assert_eq!(cx.windows().len(), 1);
    let window = cx.windows()[0];
    assert_eq!(bounds(&mut cx, window).size, dimensions(420., 160.));
    assert_eq!(exit_code.get(), None, "stays open until prompt is answered");
    if cfg!(any(target_os = "linux", target_os = "freebsd")) {
        let mut visual = gpui::VisualTestContext::from_window(window, &cx);
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(window.has_active_prompt());
        });
        visual.simulate_keystrokes("enter");
    } else {
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("OK");
    }
    cx.run_until_parked();
    assert!(
        pending.now_or_never().is_some(),
        "fatal-error window task finished after dismissal"
    );
    assert_eq!(exit_code.get(), Some(1));
}

#[gpui::test]
fn fatal_error_window_exits_one_when_gpui_refuses_the_window(root: &mut TestAppContext) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let cx = root.new_app();
    let app = application();
    let exit_code = Rc::new(Cell::new(None));
    let pending = cx.update(|cx| {
        yard_app::refuse_window_creation(cx);
        let code_slot = exit_code.clone();
        yard_app::open_already_running_window(cx, app, move |code| {
            code_slot.set(Some(code));
        })
    });
    cx.run_until_parked();
    assert!(
        pending.now_or_never().is_some(),
        "fatal-error window task finished after refusal"
    );
    assert!(cx.windows().is_empty());
    assert_eq!(exit_code.get(), Some(1));
}

#[gpui::test]
fn last_window_close_waits_for_pending_extension_open_and_quits_when_refused(
    root: &mut TestAppContext,
) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    let mut cx = root.new_app();
    let app = application();
    let trace = capture::Trace::default();
    let ext = cx.update(|cx| {
        fixture.init(cx, app);
        let ext = yard_shell::Extension::new(cx, "replace-test").unwrap();
        yard_shell::set_last_window_policy(cx, yard_shell::LastWindowPolicy::Quit);
        ext
    });
    let pending = cx.update(|cx| yard_app::open_window(cx, app, None, None));
    cx.run_until_parked();
    let handle = pending.now_or_never().expect("initial window opened");

    let released = Rc::new(Cell::new(false));
    let observed_release = released.clone();
    let open_result = Rc::new(RefCell::new(None));
    let result_slot = open_result.clone();
    handle
        .update(&mut cx, |_, window, cx| {
            let shell = window.root::<yard_shell::Shell>().unwrap().unwrap();
            cx.observe_release(&shell, move |_, cx| {
                observed_release.set(true);
                yard_app::refuse_window_creation(cx);
                let task = ext
                    .open_window(cx, Default::default())
                    .expect("extension open_window accepted");
                let result_slot = result_slot.clone();
                cx.spawn(async move |_| {
                    *result_slot.borrow_mut() = Some(task.await);
                })
                .detach();
            })
            .detach();
        })
        .unwrap();

    tracing::subscriber::with_default(trace.clone(), || {
        handle
            .update(&mut cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
    });

    assert!(released.get(), "observe_release ran");
    assert!(
        matches!(
            open_result.borrow().as_ref(),
            Some(Err(yard_shell::WindowOpenError::Platform))
        ),
        "expected platform refusal, got {:?}",
        open_result.borrow()
    );
    assert!(cx.windows().is_empty());
    assert!(
        !cx.update(|cx| yard_shell::has_pending_window_open(cx)),
        "pending open counter settled to zero"
    );

    let captured = trace.0.lock().unwrap();
    let last_window_groups: Vec<_> = captured
        .groups
        .iter()
        .enumerate()
        .filter(|(_, group)| group.name == "last-window-closed")
        .collect();
    assert_eq!(
        last_window_groups.len(),
        2,
        "expected initial waiting group plus retry quit group: {last_window_groups:#?}"
    );
    let first_id = tracing::span::Id::from_u64(last_window_groups[0].0 as u64 + 1);
    let second_id = tracing::span::Id::from_u64(last_window_groups[1].0 as u64 + 1);
    let has_debug = |id: &tracing::span::Id, msg: &str| {
        captured.lines.iter().any(|line| {
            line.group.as_ref() == Some(id)
                && line.level == tracing::Level::DEBUG
                && line.fields.get("message").is_some_and(|m| m == msg)
        })
    };
    assert!(
        has_debug(&first_id, "quit waits for a window being opened"),
        "expected wait log in first last-window-closed group: {:#?}",
        captured.lines
    );
    assert!(
        !has_debug(&first_id, "quitting"),
        "must not quit while pending open is in flight: {:#?}",
        captured.lines
    );
    let quit_count = captured
        .lines
        .iter()
        .filter(|line| {
            line.level == tracing::Level::DEBUG
                && line.fields.get("message").is_some_and(|m| m == "quitting")
        })
        .count();
    assert_eq!(
        quit_count, 1,
        "expected exactly one quit: {:#?}",
        captured.lines
    );
    assert!(
        has_debug(&second_id, "quitting"),
        "expected quitting in second last-window-closed group: {:#?}",
        captured.lines
    );
}

#[gpui::test]
fn removing_the_last_window_waits_for_sqlite_before_quitting(root: &mut TestAppContext) {
    use std::time::{Duration, Instant};
    use yard_shell::rusqlite::Connection;

    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    let mut cx = root.new_app();
    cx.executor().allow_parking();
    let app = application();
    let notes = cx.update(|cx| {
        fixture.init(cx, app);
        yard_shell::set_last_window_policy(cx, yard_shell::LastWindowPolicy::Quit);
        let notes = yard_shell::Extension::new(cx, "notes").unwrap();
        notes.migrate_data(
            cx,
            &[r#"CREATE TABLE "notes.items" (id INTEGER PRIMARY KEY)"#],
        );
        notes
    });
    let ready = cx.read(|cx| notes.read_data(cx, |_| Ok(())));
    cx.foreground_executor().block_test(ready).unwrap();
    let open = cx.update(|cx| yard_app::open_window(cx, app, None, None));
    cx.run_until_parked();
    let window = open.now_or_never().unwrap();
    let locker = Connection::open(fixture.paths.data_file()).unwrap();
    locker.execute_batch("BEGIN EXCLUSIVE").unwrap();
    cx.read(|cx| {
        for id in 1..=6 {
            notes
                .write_data(cx, move |db| {
                    db.execute(r#"INSERT INTO "notes.items" (id) VALUES (?1)"#, [id])
                })
                .detach();
        }
    });

    let trace = capture::Trace::default();
    let started = Instant::now();
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(350));
        locker.execute_batch("ROLLBACK").unwrap();
    });
    tracing::subscriber::with_default(trace.clone(), || {
        window
            .update(&mut cx, |_, window, _| window.remove_window())
            .unwrap();
        loop {
            cx.run_until_parked();
            if trace
                .0
                .lock()
                .unwrap()
                .lines
                .iter()
                .any(|line| line.fields.get("message").is_some_and(|m| m == "quitting"))
            {
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "last window never quit"
            );
            std::thread::yield_now();
        }
    });
    assert!(cx.windows().is_empty());
    assert!(started.elapsed() >= Duration::from_millis(200));
    let db = Connection::open(fixture.paths.data_file()).unwrap();
    let rows = db
        .prepare(r#"SELECT id FROM "notes.items" ORDER BY id"#)
        .unwrap()
        .query_map([], |row| row.get::<_, i32>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(rows, [1, 2, 3, 4, 5, 6]);
    release.join().unwrap();
}

#[gpui::test]
fn open_recent_with_one_refusal_retries_and_total_refusal_reports_unavailable(
    root: &mut TestAppContext,
) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for refuse_count in [1usize, 3] {
        let fixture = Fixture::new();
        let cx = root.new_app();
        cx.executor().allow_parking();
        let app = application();
        let trace = capture::Trace::default();
        let delivered = Rc::new(RefCell::new(Vec::new()));
        let delivered_cb = delivered.clone();
        let note_path = fixture.paths.data_dir().join("retry.note");
        std::fs::create_dir_all(note_path.parent().unwrap()).unwrap();
        std::fs::write(&note_path, b"hello").unwrap();

        let ext = cx.update(|cx| {
            let ext = fixture.init(cx, app);
            yard_shell::install_recent_documents_for_tests(cx);
            yard_shell::set_last_window_policy(cx, yard_shell::LastWindowPolicy::KeepAlive);
            yard_shell::set_recent_file_checker(cx, |_| {
                Box::pin(async { yard_shell::RecentFileCheck::Available })
            });
            ext.on_open_files(cx, &["note"], move |paths, cx| {
                delivered_cb
                    .borrow_mut()
                    .push((cx.windows().len(), paths.to_vec()));
            });
            yard_shell::extensions_loaded(cx);
            ext
        });

        cx.update(|cx| yard_app::open_initial_windows(cx, app, &fixture.paths));
        cx.run_until_parked();
        let first = cx.windows()[0];
        cx.update(|cx| ext.record_recent_document(cx, note_path.clone()));
        let entries = cx
            .foreground_executor()
            .block_test(cx.read(yard_shell::recent_documents));
        assert_eq!(entries.len(), 1);
        let id = entries[0].id;

        // Close the kept window so Open Recent triggers a windowless reopen with a kept session.
        let mut visual = gpui::VisualTestContext::from_window(first, &cx);
        assert!(!visual.simulate_close());
        cx.run_until_parked();
        assert!(cx.windows().is_empty());

        tracing::subscriber::with_default(trace.clone(), || {
            cx.update(|cx| {
                yard_app::refuse_window_creations(cx, refuse_count);
                yard_shell::open_recent_document(cx, id);
            });
            cx.run_until_parked();
        });

        let captured = trace.0.lock().unwrap();
        let results: Vec<_> = captured
            .lines
            .iter()
            .filter(|line| {
                line.level == tracing::Level::DEBUG
                    && line
                        .fields
                        .get("message")
                        .is_some_and(|m| m == "recent open finished")
            })
            .filter_map(|line| line.fields.get("result").cloned())
            .collect();
        drop(captured);

        if refuse_count == 1 {
            assert_eq!(
                results,
                vec!["opened"],
                "single refusal followed by fallback open must report opened"
            );
            assert_eq!(
                *delivered.borrow(),
                vec![(1, vec![note_path])],
                "file must be delivered once the fallback window opens"
            );
            assert_eq!(cx.windows().len(), 1);
        } else {
            assert_eq!(
                results,
                vec!["unavailable"],
                "total refusal must report unavailable, not opened"
            );
            assert!(
                delivered.borrow().is_empty(),
                "total refusal must not deliver the file"
            );
            assert!(cx.windows().is_empty());
        }
        cx.quit();
        cx.run_until_parked();
    }
}

#[gpui::test]
fn running_job_with_pending_extension_open_handles_success_and_refusal(root: &mut TestAppContext) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for refuse in [false, true] {
        let fixture = Fixture::new();
        let cx = root.new_app();
        let app = application();
        let ext = cx.update(|cx| {
            let ext = fixture.init(cx, app);
            yard_shell::install_background_jobs_status(cx);
            yard_shell::set_last_window_policy(cx, yard_shell::LastWindowPolicy::Quit);
            yard_app::install_options_opener(cx, app, &fixture.paths);
            ext
        });
        let pending = cx.update(|cx| yard_app::open_window(cx, app, None, None));
        cx.run_until_parked();
        let old = pending.now_or_never().expect("initial window opened");

        let (finish_tx, finish_rx) = futures::channel::oneshot::channel::<()>();
        let job = cx.update(|cx| {
            ext.start_job(
                cx,
                yard_shell::JobSpec::new("held", "Held job"),
                |_| async move {
                    let _ = finish_rx.await;
                    yard_shell::JobResult::Ok(())
                },
            )
            .expect("job started")
        });

        // The close task must run first, with a replacement still pending.
        let mut visual = gpui::VisualTestContext::from_window(old, &cx);
        assert!(!visual.simulate_close(), "YARD owns close");
        let (release, wait) = futures::channel::oneshot::channel();
        let pending = cx.update(|cx| {
            let wait = Cell::new(Some(wait));
            yard_shell::set_window_options_opener(cx, move |cx, _| {
                let wait = wait.take().unwrap();
                Ok(cx.spawn(async move |cx| {
                    wait.await.unwrap();
                    cx.update(|cx| yard_app::try_open_window(cx, app, None, None))
                        .await
                        .map_err(|_| yard_shell::WindowOpenError::Platform)
                }))
            });
            if refuse {
                yard_app::refuse_window_creation(cx);
            }
            ext.open_window(cx, Default::default())
                .expect("replacement accepted")
        });
        cx.run_until_parked();
        assert!(cx.read(yard_shell::has_pending_window_open));
        assert_eq!(cx.windows(), [old]);
        assert!(!cx.has_pending_prompt(), "must wait before checking jobs");
        cx.update(|cx| {
            ext.start_job(
                cx,
                yard_shell::JobSpec::new("during", "During"),
                |_| async { yard_shell::JobResult::Ok(()) },
            )
            .expect("admission stays open while the replacement is pending");
        });
        release.send(()).unwrap();
        cx.run_until_parked();
        let open_result = pending.now_or_never().expect("replacement settled");

        if refuse {
            assert_eq!(open_result, Err(yard_shell::WindowOpenError::Platform));
            assert!(
                cx.has_pending_prompt(),
                "when pending replacement fails, the old window stays alive and prompts for running jobs"
            );
            assert_eq!(cx.windows(), vec![old]);
            cx.simulate_prompt_answer("Keep Open");
            cx.run_until_parked();
            assert_eq!(cx.windows(), vec![old]);
        } else {
            let replacement = open_result.expect("replacement opened");
            assert!(
                !cx.has_pending_prompt(),
                "running job must not prompt when a pending replacement succeeds"
            );
            assert_eq!(cx.windows(), vec![replacement]);
            assert_ne!(replacement, old);
            // Job admission must NOT have been frozen.
            cx.update(|cx| {
                ext.start_job(cx, yard_shell::JobSpec::new("after", "After"), |_| async {
                    yard_shell::JobResult::Ok(())
                })
                .expect("job admission stays open when replacement keeps app alive");
            });
        }
        let _ = job;
        let _ = finish_tx.send(());
        cx.run_until_parked();
        cx.quit();
        cx.run_until_parked();
    }
}

#[gpui::test]
fn two_same_turn_extension_opens_preserve_main_window_json(root: &mut TestAppContext) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    let mut cx = root.new_app();
    let app = application();
    let window_file = fixture.paths.window_file();
    let ext = cx.update(|cx| {
        let ext = fixture.init(cx, app);
        yard_app::install_options_opener(cx, app, &fixture.paths);
        ext
    });
    assert!(cx.windows().is_empty());

    let first_slot = Rc::new(RefCell::new(None));
    let second_slot = Rc::new(RefCell::new(None));
    let (s1, s2) = (first_slot.clone(), second_slot.clone());
    cx.update(|cx| {
        let t1 = ext
            .open_window(
                cx,
                yard_shell::WindowOptions {
                    title: Some("Main".into()),
                    ..Default::default()
                },
            )
            .expect("first open accepted");
        let t2 = ext
            .open_window(
                cx,
                yard_shell::WindowOptions {
                    title: Some("Secondary".into()),
                    ..Default::default()
                },
            )
            .expect("second open accepted");
        cx.spawn(async move |_| {
            *s1.borrow_mut() = Some(t1.await);
        })
        .detach();
        cx.spawn(async move |_| {
            *s2.borrow_mut() = Some(t2.await);
        })
        .detach();
    });
    cx.run_until_parked();

    let first = first_slot
        .borrow()
        .as_ref()
        .and_then(|r| r.as_ref().ok().copied())
        .expect("first window opened");
    let second = second_slot
        .borrow()
        .as_ref()
        .and_then(|r| r.as_ref().ok().copied())
        .expect("second window opened");
    assert_ne!(first, second);
    assert_eq!(cx.windows().len(), 2);

    // Resize/move the secondary window and let save debounce flush: window.json must
    // track only the main window, not the secondary one.
    let main_bounds = bounds(&mut cx, first);
    cx.simulate_window_resize(second, dimensions(640., 480.));
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();

    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&window_file).expect("window.json written"))
            .expect("valid window.json");
    let saved_w = saved["bounds"]["width"].as_f64().unwrap() as f32;
    let saved_h = saved["bounds"]["height"].as_f64().unwrap() as f32;
    assert_eq!(
        (saved_w, saved_h),
        (
            f32::from(main_bounds.size.width),
            f32::from(main_bounds.size.height)
        ),
        "moving/resizing secondary window must not overwrite main window.json: {saved}"
    );
}

#[gpui::test]
fn first_same_turn_extension_open_refusal_transfers_window_json_ownership(
    root: &mut TestAppContext,
) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    let cx = root.new_app();
    let app = application();
    let window_file = fixture.paths.window_file();
    let ext = cx.update(|cx| {
        let ext = fixture.init(cx, app);
        yard_app::install_options_opener(cx, app, &fixture.paths);
        ext
    });

    let trace = capture::Trace::default();
    let (first, second) = tracing::subscriber::with_default(trace.clone(), || {
        let tasks = cx.update(|cx| {
            yard_app::refuse_next_window_creation_async(cx);
            let first = ext.open_window(cx, Default::default()).unwrap();
            let second = ext.open_window(cx, Default::default()).unwrap();
            (first, second)
        });
        cx.run_until_parked();
        tasks
    });
    assert!(matches!(
        first.now_or_never(),
        Some(Err(yard_shell::WindowOpenError::Platform))
    ));
    let second = second
        .now_or_never()
        .unwrap()
        .expect("second window opened after first failed");
    {
        let records = trace.0.lock().unwrap();
        let messages: Vec<_> = records
            .lines
            .iter()
            .filter_map(|line| line.fields.get("message").map(String::as_str))
            .filter(|message| {
                matches!(
                    *message,
                    "resolved window size" | "could not open the requested window"
                )
            })
            .collect();
        assert_eq!(
            messages,
            [
                "resolved window size",
                "could not open the requested window",
                "resolved window size"
            ],
            "second open must wait for the first async refusal"
        );
    }

    cx.simulate_window_resize(second, dimensions(777., 555.));
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();

    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&window_file).expect("window.json written"))
            .expect("valid window.json");
    assert_eq!(saved["bounds"]["width"].as_f64().unwrap() as f32, 777.);
    assert_eq!(saved["bounds"]["height"].as_f64().unwrap() as f32, 555.);
}

#[gpui::test]
fn kept_reopen_and_extension_open_track_only_main_bounds(root: &mut TestAppContext) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for refusals in 0..=2 {
        let fixture = Fixture::new();
        let cx = root.new_app();
        let app = application();
        let ext = cx.update(|cx| {
            let ext = fixture.init(cx, app);
            yard_shell::set_last_window_policy(cx, yard_shell::LastWindowPolicy::KeepAlive);
            yard_app::open_initial_windows(cx, app, &fixture.paths);
            ext
        });
        cx.run_until_parked();
        let mut visual = gpui::VisualTestContext::from_window(cx.windows()[0], &cx);
        assert!(!visual.simulate_close());
        cx.run_until_parked();
        let pending = cx.update(|cx| {
            assert!(yard_shell::kept_session_window(cx).is_some());
            yard_app::refuse_window_creations(cx, refusals);
            yard_shell::reopen(cx);
            ext.open_window(cx, Default::default()).unwrap()
        });
        cx.run_until_parked();
        let secondary = pending.now_or_never().unwrap().unwrap();
        assert_eq!(cx.windows().len(), 2);
        let main = cx.windows().into_iter().find(|w| *w != secondary).unwrap();
        let flush = || {
            cx.run_until_parked();
            cx.executor()
                .advance_clock(std::time::Duration::from_secs(2));
            cx.run_until_parked();
            std::fs::read_to_string(fixture.paths.window_file()).unwrap()
        };
        gpui::VisualTestContext::from_window(main, &cx)
            .update(|window, cx| yard_shell::activate_window(window, cx));
        cx.run_until_parked();
        cx.simulate_window_resize(main, dimensions(812., 612.));
        let original = flush();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&original).unwrap()["bounds"]["width"]
                .as_f64(),
            Some(812.)
        );
        gpui::VisualTestContext::from_window(secondary, &cx)
            .update(|window, cx| yard_shell::activate_window(window, cx));
        cx.run_until_parked();
        cx.simulate_window_resize(secondary, dimensions(640., 480.));
        assert_eq!(
            flush(),
            original,
            "only the reopened window tracks placement"
        );
        cx.quit();
        cx.run_until_parked();
    }
}

#[gpui::test]
fn startup_restore_deferred_close_of_first_window_keeps_second_window_state(
    root: &mut TestAppContext,
) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    restore_two_windows(root, false);
}

#[gpui::test]
fn startup_restore_and_extension_open_keep_both_saved_states(root: &mut TestAppContext) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    restore_two_windows(root, true);
}

fn restore_two_windows(root: &mut TestAppContext, open_extension: bool) {
    struct CounterCard {
        value: u64,
    }
    impl gpui::Render for CounterCard {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }
    impl yard_shell::NodeState for CounterCard {
        fn save_state(&self, _: &gpui::App) -> serde_json::Value {
            serde_json::json!({ "value": self.value })
        }
        fn restore_state(
            &mut self,
            state: serde_json::Value,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) {
            if let Some(v) = state.get("value").and_then(serde_json::Value::as_u64) {
                self.value = v;
            }
        }
    }
    #[derive(Default)]
    struct ProbeCards(Vec<(gpui::WindowId, gpui::WeakEntity<CounterCard>)>);
    impl gpui::Global for ProbeCards {}

    fn install_probe(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        ext.register(cx, "restore-probe.card", &[], |_, _, window, cx| {
            let card = cx.new(|_| CounterCard { value: 0 });
            let id = window.window_handle().window_id();
            cx.default_global::<ProbeCards>()
                .0
                .push((id, card.downgrade()));
            card.into()
        });
        ext.register_state::<CounterCard>(cx, "restore-probe.card");
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "card", "restore-probe.card", "root", "children");
    }

    let fixture = Fixture::new();
    let app = application();

    // Run 1: open two windows with distinct node state (111 and 222) and quit so
    // real `session.json` and `state.json` files are written.
    {
        let cx = root.new_app();
        let open_urls = RefCell::new(yard_app::OpenUrls::default());
        cx.update(|cx| {
            cx.set_app_identity(app.product.identifier, app.product.name);
            yard_app::init_with_backends(
                cx,
                app,
                &fixture.paths,
                &[("restore-probe", install_probe)],
                |_, _| Vec::new(),
                &open_urls,
                yard_app::Backends {
                    tray_backend: Some(yard_shell::TrayBackend::memory()),
                    autostart_backend: Some(yard_shell::AutostartBackend::memory()),
                    secret_store: Some(yard_shell::SecretStore::memory()),
                },
            );
            yard_shell::set_state_file(cx, fixture.paths.state_file());
            yard_shell::track_session(cx, fixture.paths.session_file());
        });
        let t1 =
            cx.update(|cx| yard_app::open_window(cx, app, Some(fixture.paths.window_file()), None));
        let t2 = cx.update(|cx| yard_app::open_window(cx, app, None, None));
        cx.run_until_parked();
        let w1 = t1.now_or_never().expect("window 1 opened");
        let w2 = t2.now_or_never().expect("window 2 opened");
        let windows = cx.windows();
        assert_eq!(windows.len(), 2);
        let (first_id, second_id) = (w1.window_id(), w2.window_id());
        cx.update(|cx| {
            for (id, weak) in cx.global::<ProbeCards>().0.clone() {
                if let Some(card) = weak.upgrade() {
                    let value = if id == first_id {
                        111
                    } else if id == second_id {
                        222
                    } else {
                        panic!("unexpected window id {id:?}");
                    };
                    card.update(cx, |card, _| card.value = value);
                }
            }
            yard_shell::state_changed(cx);
        });
        cx.run_until_parked();
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(2));
        cx.run_until_parked();
        cx.update(|cx| yard_shell::dispatch_action(cx, &yard_shell::Quit));
        cx.run_until_parked();
        cx.quit();
        cx.run_until_parked();
    }

    // Run 2: interleave either a deferred close of A or an extension open with restore.
    let cx = root.new_app();
    let closed_first = Rc::new(Cell::new(false));
    let closed_flag = closed_first.clone();
    let ext_file = fixture.paths.data_dir().join("kick.note");
    std::fs::create_dir_all(ext_file.parent().unwrap()).unwrap();
    std::fs::write(&ext_file, b"x").unwrap();
    let open_urls = RefCell::new(yard_app::OpenUrls::default());
    struct ClosedFirst(Rc<Cell<bool>>);
    impl gpui::Global for ClosedFirst {}
    fn init_restore_closing(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        let flag = cx.global::<ClosedFirst>().0.clone();
        install_probe(cx, ext);
        ext.on_open_files(cx, &["note"], move |_, cx| {
            if flag.replace(true) {
                return;
            }
            if let Some(first) = cx.windows().first().copied() {
                let _ = first.update(cx, |_, window, cx| {
                    window.defer(cx, |window, _| window.remove_window());
                });
            }
        });
    }
    let extension_task = cx.update(|cx| {
        cx.set_app_identity(app.product.identifier, app.product.name);
        cx.set_global(ClosedFirst(closed_flag));
        yard_app::init_with_backends(
            cx,
            app,
            &fixture.paths,
            &[("restore-probe", init_restore_closing)],
            |_, _| Vec::new(),
            &open_urls,
            yard_app::Backends {
                tray_backend: Some(yard_shell::TrayBackend::memory()),
                autostart_backend: Some(yard_shell::AutostartBackend::memory()),
                secret_store: Some(yard_shell::SecretStore::memory()),
            },
        );
        yard_shell::set_last_window_policy(cx, yard_shell::LastWindowPolicy::KeepAlive);
        if !open_extension {
            yard_shell::open_files(cx, vec![ext_file]);
        }
        yard_app::open_initial_windows(cx, app, &fixture.paths);
        open_extension.then(|| {
            let ext = yard_shell::Extension::new(cx, "other").unwrap();
            ext.open_window(cx, Default::default()).unwrap()
        })
    });
    cx.run_until_parked();
    if let Some(task) = extension_task {
        let other = task.now_or_never().unwrap().unwrap();
        assert_eq!(cx.windows().len(), 3);
        cx.read(|cx| {
            let mut restored = Vec::new();
            for (id, weak) in &cx.global::<ProbeCards>().0 {
                let value = weak.upgrade().unwrap().read(cx).value;
                if *id == other.window_id() {
                    assert_eq!(value, 0, "fresh window cannot consume saved state");
                } else {
                    restored.push(value);
                }
            }
            assert_eq!(restored, [111, 222], "A and B retain their own saved state");
        });
        cx.quit();
        cx.run_until_parked();
        return;
    }

    assert!(
        closed_first.get(),
        "first file delivery ran and closed window A"
    );
    let remaining = cx.windows();
    assert_eq!(remaining.len(), 1, "only window B should remain open");
    let surviving_id = remaining[0].window_id();
    let surviving_value = cx.read(|cx| {
        cx.global::<ProbeCards>()
            .0
            .iter()
            .find(|(id, _)| *id == surviving_id)
            .and_then(|(_, weak)| weak.upgrade())
            .map(|card| card.read(cx).value)
    });
    assert_eq!(
        surviving_value,
        Some(222),
        "window B must restore its own saved state (222), not window A's last_closed state (111)"
    );
    cx.quit();
    cx.run_until_parked();
}

#[gpui::test]
fn open_initial_windows_runs_completion_after_restore_and_files_ready(root: &mut TestAppContext) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    let cx = root.new_app();
    let app = application();
    let trace = capture::Trace::default();
    let order = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let file_order = order.clone();
    let done_order = order.clone();
    let note = fixture.paths.data_dir().join("startup.note");
    std::fs::create_dir_all(note.parent().unwrap()).unwrap();
    std::fs::write(&note, b"s").unwrap();

    cx.update(|cx| {
        let ext = fixture.init(cx, app);
        ext.place_root(cx, "root", "yard.row");
        ext.on_open_files(cx, &["note"], move |_, _| {
            file_order.borrow_mut().push("files_ready_delivered");
        });
        yard_shell::open_files(cx, vec![note]);
    });
    tracing::subscriber::with_default(trace.clone(), || {
        cx.update(|cx| {
            yard_app::open_initial_windows_with_completion(cx, app, &fixture.paths, move |cx| {
                assert_eq!(
                    cx.windows().len(),
                    1,
                    "on_complete must run after the initial window is open"
                );
                done_order.borrow_mut().push("on_complete");
            });
        });
        cx.run_until_parked();
    });
    assert_eq!(
        *order.borrow(),
        vec!["files_ready_delivered", "on_complete"],
        "completion callback must run after files_ready delivery"
    );
    let captured = trace.0.lock().unwrap();
    let has_group = |name: &str| captured.groups.iter().any(|g| g.name == name);
    assert!(has_group("window-open"), "window-open span recorded");
    assert!(has_group("shell-create"), "shell-create span recorded");
}

#[gpui::test]
fn async_window_open_failure_logs_inside_window_open_and_window_new(root: &mut TestAppContext) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    let mut cx = root.new_app();
    let app = application();
    let trace = capture::Trace::default();
    cx.update(|cx| {
        fixture.init(cx, app);
    });
    let pending = cx.update(|cx| yard_app::open_window(cx, app, None, None));
    cx.run_until_parked();
    let first = pending.now_or_never().expect("first window opened");

    tracing::subscriber::with_default(trace.clone(), || {
        cx.update(yard_app::refuse_next_window_creation_async);
        cx.dispatch_action(first, yard_shell::NewWindow);
        cx.run_until_parked();
    });

    assert_eq!(cx.windows(), vec![first]);
    let captured = trace.0.lock().unwrap();
    let has_parent_named = |id: &tracing::span::Id, name: &str| {
        let mut cursor = Some(id.clone());
        while let Some(current) = cursor {
            let group = &captured.groups[current.into_u64() as usize - 1];
            if group.name == name {
                return true;
            }
            cursor = group.parent.clone();
        }
        false
    };
    let refused_line = captured
        .lines
        .iter()
        .find(|line| {
            line.level == tracing::Level::WARN
                && line
                    .fields
                    .get("message")
                    .is_some_and(|m| m == "could not open the requested window")
        })
        .unwrap_or_else(|| panic!("expected async refusal warning: {:#?}", captured.lines));
    let refused_group = refused_line
        .group
        .as_ref()
        .expect("refusal warning must be inside a span");
    assert!(
        has_parent_named(refused_group, "window-open"),
        "async refusal must log inside window-open: {refused_line:#?}"
    );
    assert!(
        has_parent_named(refused_group, "window-new"),
        "window-open must descend from window-new: {refused_line:#?}"
    );
}

#[gpui::test]
fn new_window_action_records_real_parentage_through_yard_app_opener(root: &mut TestAppContext) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    let mut cx = root.new_app();
    let app = application();
    let trace = capture::Trace::default();
    cx.update(|cx| {
        fixture.init(cx, app);
    });
    let pending = cx.update(|cx| yard_app::open_window(cx, app, None, None));
    cx.run_until_parked();
    let first = pending.now_or_never().expect("first window opened");

    tracing::subscriber::with_default(trace.clone(), || {
        cx.dispatch_action(first, yard_shell::NewWindow);
        cx.run_until_parked();
    });

    assert_eq!(cx.windows().len(), 2);
    let second_id = cx.windows()[1].window_id().as_u64();
    let captured = trace.0.lock().unwrap();
    let group_id = |pred: &dyn Fn(&capture::Group) -> bool| -> tracing::span::Id {
        let (idx, _) = captured
            .groups
            .iter()
            .enumerate()
            .find(|(_, g)| pred(g))
            .unwrap_or_else(|| panic!("missing span in {:#?}", captured.groups));
        tracing::span::Id::from_u64(idx as u64 + 1)
    };
    let is_ancestor = |child: &tracing::span::Id, ancestor: &tracing::span::Id| -> bool {
        let mut cursor = captured.groups[child.into_u64() as usize - 1]
            .parent
            .clone();
        while let Some(current) = cursor {
            if &current == ancestor {
                return true;
            }
            cursor = captured.groups[current.into_u64() as usize - 1]
                .parent
                .clone();
        }
        false
    };
    let window_new = group_id(&|g| g.name == "window-new");
    let window_open = group_id(&|g| g.name == "window-open");
    let window_span = group_id(&|g| {
        g.name == "window"
            && g.fields
                .get("id")
                .is_some_and(|v| v == &second_id.to_string())
    });
    let shell_create = group_id(&|g| {
        g.name == "shell-create"
            && g.fields
                .get("window")
                .is_some_and(|v| v == &second_id.to_string())
    });
    assert!(
        is_ancestor(&window_open, &window_new),
        "window-open must have real parent window-new: {:#?}",
        captured.groups
    );
    assert!(
        is_ancestor(&window_span, &window_open),
        "window{{id}} must descend from window-open: {:#?}",
        captured.groups
    );
    assert!(
        is_ancestor(&shell_create, &window_open),
        "shell-create must descend from window-open: {:#?}",
        captured.groups
    );
    assert!(
        is_ancestor(&shell_create, &window_new),
        "shell-create must descend from window-new: {:#?}",
        captured.groups
    );
}

// 10. A window whose open is still pending when the last window closes is settled first,
// and the last-window rule is checked again after it (staying alive on success, then
// quitting via `prepare_to_quit` once that replacement window also closes).
#[gpui::test]
fn last_window_close_settles_pending_open_and_rechecks_last_window_rule(root: &mut TestAppContext) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    let mut cx = root.new_app();
    let app = application();
    let trace = capture::Trace::default();
    let (release_tx, release_rx) = futures::channel::oneshot::channel::<()>();

    let ext = cx.update(|cx| {
        let ext = fixture.init(cx, app);
        yard_shell::set_last_window_policy(cx, yard_shell::LastWindowPolicy::Quit);
        yard_app::install_options_opener(cx, app, &fixture.paths);
        let wait = Cell::new(Some(release_rx));
        yard_shell::set_window_options_opener(cx, move |cx, _| {
            let wait = wait.take().expect("single held replacement open");
            Ok(cx.spawn(async move |cx| {
                let _ = wait.await;
                cx.update(|cx| yard_app::try_open_window(cx, app, None, None))
                    .await
                    .map_err(|_| yard_shell::WindowOpenError::Platform)
            }))
        });
        ext
    });

    let initial = cx.update(|cx| yard_app::open_window(cx, app, None, None));
    cx.run_until_parked();
    let old = initial.now_or_never().expect("initial window opened");

    let replacement_task = tracing::subscriber::with_default(trace.clone(), || {
        // Start a replacement window open that stays pending across the last-window close.
        let replacement = cx.update(|cx| ext.open_window(cx, Default::default()).unwrap());
        cx.run_until_parked();
        assert!(cx.read(yard_shell::has_pending_window_open));

        old.update(&mut cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        replacement
    });

    assert!(
        cx.windows().is_empty(),
        "old window is closed while replacement is pending"
    );
    assert!(
        cx.read(yard_shell::has_pending_window_open),
        "replacement open is still pending"
    );
    {
        let captured = trace.0.lock().unwrap();
        assert!(
            captured
                .groups
                .iter()
                .any(|g| g.name == "last-window-closed"),
            "last-window-closed must run and wait for the pending open"
        );
        assert!(
            !captured.groups.iter().any(|g| g.name == "app-quit"),
            "must not start app-quit while a window open is still pending: {:#?}",
            captured.groups
        );
    }

    // Settle the pending open: it succeeds, so the last-window rule must re-evaluate and stay alive.
    let replacement = tracing::subscriber::with_default(trace.clone(), || {
        release_tx.send(()).unwrap();
        cx.run_until_parked();
        replacement_task
            .now_or_never()
            .expect("replacement settled")
            .expect("replacement window opened")
    });
    assert_eq!(cx.windows(), vec![replacement]);
    assert!(!cx.read(yard_shell::has_pending_window_open));
    {
        let captured = trace.0.lock().unwrap();
        assert!(
            !captured.groups.iter().any(|g| g.name == "app-quit"),
            "when the settled open succeeds, the app must stay alive and not quit: {:#?}",
            captured.groups
        );
    }

    // Closing the replacement with no pending opens drains in the close request.
    tracing::subscriber::with_default(trace.clone(), || {
        let mut visual = gpui::VisualTestContext::from_window(replacement, &cx);
        assert!(!visual.simulate_close());
        cx.run_until_parked();
    });
    assert!(cx.windows().is_empty());
    let captured = trace.0.lock().unwrap();
    let close_request_ids: Vec<_> = captured
        .groups
        .iter()
        .enumerate()
        .filter(|(_, group)| group.name == "window-close-request")
        .map(|(idx, _)| tracing::span::Id::from_u64(idx as u64 + 1))
        .collect();
    assert_eq!(
        close_request_ids.len(),
        1,
        "closing the replacement must drain in one window-close-request group: {:#?}",
        captured.groups
    );
    assert!(
        captured.lines.iter().any(|line| {
            line.group.as_ref() == Some(&close_request_ids[0])
                && line.level == tracing::Level::DEBUG
                && line.fields.get("result").is_some_and(|r| r == "ok")
        }),
        "expected debug!(result = \"ok\") in window-close-request: {:#?}",
        captured.lines
    );
}
