use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, PromptLevel, TestAppContext, TestDispatcher, VisualTestContext, WindowHandle,
    point, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
use tracing::Level;
use yard_shell::{
    CloseDecision, CloseIntent, CloseOutcome, Extension, Job, JobError, JobResult, JobSpec,
    JobState, LastWindowPolicy, Prompt, Quit, Shell, background_jobs_snapshot,
    install_background_jobs_status, set_last_window_policy,
};
use yard_test::{TestApp, Trace, capture_trace};

yard_test::install_before_main!();

const TITLE: &str = "Background jobs are still running";
const KEEP: &str = "Keep Open";
const CANCEL: &str = "Cancel Jobs and Quit";
const WAIT: &str = "Wait and Quit";

fn setup(cx: &TestAppContext) -> Extension {
    setup_shell(cx, true)
}

fn setup_shell(cx: &TestAppContext, install_jobs: bool) -> Extension {
    cx.update(|app| {
        yard_settings::init(app);
        yard_i18n::init(app);
        yard_i18n::set_system_locale_for_tests(app, Some("en"));
        yard_ui::init(app);
        yard_shell::bind_default_keys(app);
        yard_shell::handle_quit(app);
        if install_jobs {
            install_background_jobs_status(app);
        }
        Extension::new(app, "quit-test").unwrap()
    })
}

fn startup(cx: &mut TestAppContext) -> (TestApp, Extension) {
    let app = TestApp::builder()
        .extension("jobs", |cx, _| {
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));
            install_background_jobs_status(cx);
        })
        .boot(cx);
    let ext = cx.update(|cx| Extension::new(cx, "quit-test").unwrap());
    (app, ext)
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let window = {
        let __yard_open =
            cx.update(|app| app.open_window(Default::default(), yard_shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            window.activate_window();
            window.draw(app).clear(app);
        })
        .unwrap();
    cx.run_until_parked();
    window
}

fn close(cx: &TestAppContext, window: WindowHandle<Shell>) {
    // Let callers send two platform close requests before polling either task.
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert!(!visual.simulate_close(), "YARD owns the close commit");
}

fn quit(cx: &TestAppContext) {
    dispatch_quit(cx);
    cx.run_until_parked();
}

fn dispatch_quit(cx: &TestAppContext) {
    cx.update(|app| yard_shell::dispatch_action(app, &Quit));
}

fn answer(cx: &TestAppContext, label: &str) {
    cx.simulate_prompt_answer(label);
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt(), "a quit attempt asks once");
}

fn advance(cx: &TestAppContext, millis: u64) {
    cx.executor().advance_clock(Duration::from_millis(millis));
    cx.run_until_parked();
}

fn held_job(cx: &TestAppContext, ext: &Extension) -> (Job<()>, oneshot::Sender<()>) {
    let (finish, gate) = oneshot::channel();
    let job = cx.update(|app| {
        ext.start_job(app, JobSpec::new("held", "Held job"), |_| async {
            gate.await.unwrap();
            JobResult::Ok(())
        })
        .unwrap()
    });
    (job, finish)
}

fn submit(cx: &TestAppContext, ext: &Extension) -> Result<Job<()>, JobError> {
    cx.update(|app| {
        ext.start_job(app, JobSpec::new("offer", "New job"), |_| async {
            JobResult::Ok(())
        })
    })
}

fn state(cx: &TestAppContext, job: &Job<()>) -> JobState {
    cx.read(background_jobs_snapshot)
        .into_iter()
        .find(|row| row.id == job.id())
        .expect("job remains in the list")
        .state
}

fn released(cx: &TestAppContext, ext: &Extension) {
    submit(cx, ext).expect("job admission resumes after quit is refused");
    cx.run_until_parked();
}

// GPUI's test platform implements App::quit as a no-op. Observe the existing
// trace at the call to App::quit, and use real window state for close requests.
fn quit_commits(trace: &Trace, group: &str) -> usize {
    trace
        .groups()
        .iter()
        .filter(|span| span.name == group)
        .flat_map(|span| trace.lines_in(span))
        .filter(|line| line.level == Level::DEBUG && line.message == "quitting")
        .count()
}

fn has_toast(cx: &mut TestAppContext, window: WindowHandle<Shell>) -> bool {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, app| yard_shell::has_toast(window, app))
        .unwrap()
}

fn assert_check(trace: &Trace, answer: &str, outcome: &str) {
    let groups: Vec<_> = trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "job-quit-check")
        .collect();
    assert_eq!(groups.len(), 1, "{groups:#?}");
    assert_eq!(groups[0].fields["answer"], answer);
    let lines = trace.lines_in(&groups[0]);
    let outcomes: Vec<_> = lines
        .iter()
        .filter_map(|line| line.fields.get("outcome"))
        .collect();
    assert_eq!(outcomes, [outcome]);
}

fn remove(cx: &mut TestAppContext, window: WindowHandle<Shell>) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
}

#[gpui::test]
fn quit_without_jobs_commits_without_prompt(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        setup(cx);
        open_window(cx);
        quit(cx);
        assert!(!cx.has_pending_prompt());
        assert_eq!(quit_commits(trace, "app-quit"), 1);
    });
}

#[gpui::test]
fn keep_open_leaves_jobs_running_and_releases_admission(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let ext = setup(cx);
        let window = open_window(cx);
        let (job, finish) = held_job(cx, &ext);

        quit(cx);
        assert_eq!(cx.pending_prompt().unwrap().0, TITLE);
        answer(cx, KEEP);

        assert_eq!(cx.read(|app| app.windows()), vec![window.into()]);
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        assert_eq!(state(cx, &job), JobState::Running);
        released(cx, &ext);
        finish.send(()).unwrap();
        cx.run_until_parked();
    });
}

#[gpui::test]
fn native_prompt_count_includes_queued_jobs_but_excludes_finished_jobs(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let ext = setup(cx);
        let first = open_window(cx);
        let window = open_window(cx);
        let windows = cx.read(|app| app.windows());
        assert!(windows.contains(&first.into()));
        assert_eq!(cx.read(|app| app.active_window()), Some(window.into()));
        let completed = submit(cx, &ext).unwrap();
        cx.run_until_parked();
        assert_eq!(state(cx, &completed), JobState::Succeeded);
        let (_, finish_first) = held_job(cx, &ext);
        let (_, finish_second) = held_job(cx, &ext);
        let (queued, finish_queued) = held_job(cx, &ext);
        assert_eq!(state(cx, &queued), JobState::Queued);
        quit(cx);
        let (title, detail) = cx.pending_prompt().expect("the warning prompt");
        assert_eq!(title, TITLE);
        assert!(
            detail.split_whitespace().any(|word| word == "3"),
            "{detail}"
        );
        answer(cx, KEEP);
        assert_eq!(cx.read(|app| app.windows()), windows);
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        released(cx, &ext);
        finish_first.send(()).unwrap();
        finish_second.send(()).unwrap();
        finish_queued.send(()).unwrap();
        cx.run_until_parked();
    });
}

#[gpui::test]
fn yard_prompt_renderer_shows_warning_and_handles_escape_and_backdrop(cx: &mut TestAppContext) {
    for backdrop in [false, true] {
        let prompts: [Option<&[&str]>; 3] = [None, Some(&["Save", "Cancel"]), Some(&["Save"])];
        for guard_buttons in prompts {
            let mut app = cx.new_app();
            capture_trace(|trace| {
                let ext = setup(&app);
                app.update(yard_shell::install_prompt_renderer);
                let first = open_window(&mut app);
                let host = open_window(&mut app);
                let before_prompt = trace.lines().len();
                let guard_answer = Rc::new(Cell::new(None));
                let finish = if let Some(buttons) = guard_buttons {
                    let seen = guard_answer.clone();
                    app.update(|app| {
                        ext.on_close_request(app, move |intent, _, _| {
                            assert_eq!(intent, CloseIntent::CloseWindow);
                            let seen = seen.clone();
                            CloseDecision::prompt(
                                Prompt::new(PromptLevel::Warning, "Save before closing?", buttons),
                                move |answer, _, _| {
                                    seen.set(answer);
                                    if answer == Some(0) {
                                        CloseOutcome::Allow
                                    } else {
                                        CloseOutcome::Cancel
                                    }
                                },
                            )
                        });
                    });
                    close(&app, host);
                    app.run_until_parked();
                    None
                } else {
                    let (_, finish) = held_job(&app, &ext);
                    quit(&app);
                    Some(finish)
                };

                let mut visual = VisualTestContext::from_window(host.into(), &app);
                visual.update(|window, app| {
                    assert!(window.has_active_prompt());
                    window.refresh();
                    window.draw(app).clear(app);
                });
                let warning = yard_ui::IconId::from(yard_ui::IconName::Warning);
                assert!(
                    trace.lines()[before_prompt..].iter().any(|line| {
                        line.level == Level::TRACE
                            && line.message == "rendering icon"
                            && line
                                .fields
                                .get("id")
                                .is_some_and(|id| id == warning.as_str())
                            && line
                                .fields
                                .get("color")
                                .is_some_and(|color| color == "Warning")
                    }),
                    "the warning icon must be painted with the warning color"
                );
                if backdrop {
                    visual.simulate_click(point(px(30.), px(100.)), Default::default());
                } else {
                    visual.simulate_keystrokes("escape");
                }
                app.run_until_parked();
                assert!(!visual.update(|window, _| window.has_active_prompt()));
                let windows = app.read(|app| app.windows());
                assert_eq!(windows.len(), 2);
                assert!(windows.contains(&first.into()) && windows.contains(&host.into()));
                if let Some(finish) = finish {
                    assert_check(trace, "keep-open", "kept-open");
                    assert!(trace.lines().iter().any(|line| {
                        line.message == "answered"
                            && line
                                .fields
                                .get("answer")
                                .is_some_and(|answer| answer == "0")
                    }));
                    assert_eq!(quit_commits(trace, "app-quit"), 0);
                    released(&app, &ext);
                    finish.send(()).unwrap();
                    app.run_until_parked();
                } else {
                    let expected = guard_buttons
                        .unwrap()
                        .iter()
                        .position(|label| *label == "Cancel");
                    assert_eq!(guard_answer.get(), expected);
                    if expected.is_none() {
                        let prompt = trace.group("prompt").expect("the close guard prompt");
                        assert!(
                            trace
                                .lines_in(&prompt)
                                .iter()
                                .any(|line| line.message == "no answer")
                        );
                    }
                }
            });
        }
    }
}

#[gpui::test]
fn yard_jobs_prompt_buttons_follow_the_contract_order(cx: &mut TestAppContext) {
    for (keys, index) in [("enter", "0"), ("tab enter", "1"), ("tab tab enter", "2")] {
        let mut app = cx.new_app();
        capture_trace(|trace| {
            let ext = setup(&app);
            app.update(yard_shell::install_prompt_renderer);
            let window = open_window(&mut app);
            let (_, finish) = held_job(&app, &ext);
            quit(&app);

            let mut visual = VisualTestContext::from_window(window.into(), &app);
            visual.update(|window, app| {
                assert!(window.has_active_prompt());
                window.refresh();
                window.draw(app).clear(app);
            });
            visual.simulate_keystrokes(keys);
            assert!(!visual.update(|window, _| window.has_active_prompt()));
            assert!(trace.lines().iter().any(|line| {
                line.message == "answered"
                    && line
                        .fields
                        .get("answer")
                        .is_some_and(|answer| answer == index)
            }));
            finish.send(()).unwrap();
            app.run_until_parked();
        });
    }
}

#[gpui::test]
fn dropping_the_prompt_without_an_answer_keeps_open_and_releases_admission(
    cx: &mut TestAppContext,
) {
    capture_trace(|trace| {
        let ext = setup(cx);
        let window = open_window(cx);
        let (_, finish) = held_job(cx, &ext);
        cx.update(|app| app.set_prompt_builder(gpui::fallback_prompt_renderer));

        quit(cx);
        AnyWindowHandle::from(window)
            .update(cx, |_, window, app| {
                assert!(window.has_active_prompt());
                // Replacing the view drops its response sender.
                drop(window.prompt(PromptLevel::Info, "Dismiss", None, &["OK"], app));
            })
            .unwrap();
        cx.run_until_parked();

        assert_eq!(cx.read(|app| app.windows()), vec![window.into()]);
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        released(cx, &ext);
        finish.send(()).unwrap();
        cx.run_until_parked();
    });
}

#[gpui::test]
fn wait_refuses_new_jobs_but_lets_queued_jobs_start_before_quitting(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let ext = setup(cx);
        open_window(cx);
        let (first, finish_first) = held_job(cx, &ext);
        let (_, finish_second) = held_job(cx, &ext);
        let (queued, finish_queued) = held_job(cx, &ext);
        assert_eq!(state(cx, &queued), JobState::Queued);

        quit(cx);
        assert!(cx.has_pending_prompt());
        assert!(matches!(submit(cx, &ext), Err(JobError::Quitting)));
        answer(cx, WAIT);
        assert!(matches!(submit(cx, &ext), Err(JobError::Quitting)));
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        assert_eq!(state(cx, &first), JobState::Running);

        finish_first.send(()).unwrap();
        cx.run_until_parked();
        assert_eq!(state(cx, &first), JobState::Succeeded);
        assert_eq!(state(cx, &queued), JobState::Running);
        finish_second.send(()).unwrap();
        cx.run_until_parked();
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        finish_queued.send(()).unwrap();
        cx.run_until_parked();
        assert_eq!(state(cx, &queued), JobState::Succeeded);
        assert_eq!(quit_commits(trace, "app-quit"), 1);
    });
}

fn slow_cancel_job(cx: &TestAppContext, ext: &Extension) -> (Job<()>, oneshot::Sender<()>) {
    let (stop, gate) = oneshot::channel();
    let job = cx.update(|app| {
        ext.start_job(
            app,
            JobSpec::new("slow-cancel", "Slow job"),
            |context| async move {
                context.cancellation_token().cancelled().await;
                gate.await.unwrap();
                JobResult::Cancelled
            },
        )
        .unwrap()
    });
    (job, stop)
}

#[gpui::test]
fn cancel_jobs_and_quit_signals_running_jobs_and_cancels_queued_jobs(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let ext = setup(cx);
        open_window(cx);
        let (first, stop_first) = slow_cancel_job(cx, &ext);
        let (second, stop_second) = slow_cancel_job(cx, &ext);
        let queued = cx.update(|app| {
            ext.start_job(app, JobSpec::new("queued", "Queued job"), |_| async {
                panic!("cancelled queued job was started");
            })
            .unwrap()
        });
        assert_eq!(state(cx, &queued), JobState::Queued);

        quit(cx);
        answer(cx, CANCEL);
        assert_eq!(state(cx, &first), JobState::Cancelling);
        assert_eq!(state(cx, &second), JobState::Cancelling);
        assert_eq!(state(cx, &queued), JobState::Cancelled);
        assert_eq!(quit_commits(trace, "app-quit"), 0);

        stop_first.send(()).unwrap();
        cx.run_until_parked();
        assert_eq!(state(cx, &first), JobState::Cancelled);
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        stop_second.send(()).unwrap();
        cx.run_until_parked();
        assert_eq!(state(cx, &second), JobState::Cancelled);
        assert_eq!(quit_commits(trace, "app-quit"), 1);
    });
}

#[gpui::test]
fn both_wait_choices_time_out_ten_seconds_after_the_answer_and_can_be_retried(
    cx: &mut TestAppContext,
) {
    for (choice, expected) in [(WAIT, JobState::Running), (CANCEL, JobState::Cancelling)] {
        let mut app = cx.new_app();
        capture_trace(|trace| {
            let ext = setup(&app);
            let window = open_window(&mut app);
            let (job, finish) = if choice == WAIT {
                held_job(&app, &ext)
            } else {
                slow_cancel_job(&app, &ext)
            };

            quit(&app);
            advance(&app, 15_000);
            assert!(app.has_pending_prompt());
            answer(&app, choice);
            advance(&app, 9_999);
            assert_eq!(quit_commits(trace, "app-quit"), 0);
            assert!(matches!(submit(&app, &ext), Err(JobError::Quitting)));
            assert!(!has_toast(&mut app, window));

            advance(&app, 1);
            assert_eq!(app.read(|app| app.windows()), vec![window.into()]);
            assert_eq!(quit_commits(trace, "app-quit"), 0);
            assert_eq!(state(&app, &job), expected);
            assert!(
                has_toast(&mut app, window),
                "the timeout explains why quit was refused"
            );
            released(&app, &ext);

            quit(&app);
            assert!(
                app.has_pending_prompt(),
                "a second quit gets a fresh attempt"
            );
            answer(&app, WAIT);
            assert_eq!(quit_commits(trace, "app-quit"), 0);
            finish.send(()).unwrap();
            app.run_until_parked();
            assert_eq!(quit_commits(trace, "app-quit"), 1);
        });
    }
}

#[gpui::test]
fn quit_rechecks_jobs_that_finish_while_the_prompt_is_open(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let ext = setup(cx);
        open_window(cx);
        let (job, finish) = held_job(cx, &ext);
        quit(cx);
        assert!(cx.has_pending_prompt());

        finish.send(()).unwrap();
        cx.run_until_parked();
        assert_eq!(state(cx, &job), JobState::Succeeded);
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        answer(cx, WAIT);
        assert_eq!(quit_commits(trace, "app-quit"), 1, "no extra clock tick");
    });
}

#[gpui::test]
fn closing_one_of_two_windows_does_not_ask_or_freeze_jobs(cx: &mut TestAppContext) {
    let (app, ext) = startup(cx);
    capture_trace(|trace| {
        set_policy(cx, LastWindowPolicy::Quit);
        let second = open_window(cx);
        let (job, finish) = held_job(cx, &ext);

        close(cx, app.window());
        cx.run_until_parked();
        assert_eq!(cx.read(|app| app.windows()), vec![second.into()]);
        assert!(!cx.has_pending_prompt());
        assert_eq!(quit_commits(trace, "last-window-closed"), 0);
        assert_eq!(state(cx, &job), JobState::Running);
        released(cx, &ext);
        finish.send(()).unwrap();
        cx.run_until_parked();
    });
}

fn set_policy(cx: &TestAppContext, policy: LastWindowPolicy) {
    cx.update(|app| set_last_window_policy(app, policy));
}

#[gpui::test]
fn last_window_asks_only_if_policy_and_keep_alive_would_allow_quit(cx: &mut TestAppContext) {
    for (policy, keep_alive, exits) in [
        (LastWindowPolicy::Quit, false, true),
        (LastWindowPolicy::KeepAlive, false, false),
        (
            LastWindowPolicy::PlatformDefault,
            false,
            !cfg!(target_os = "macos"),
        ),
        (LastWindowPolicy::Quit, true, false),
    ] {
        let mut cx = cx.new_app();
        let (app, ext) = startup(&mut cx);
        capture_trace(|trace| {
            set_policy(&cx, policy);
            cx.update(|app| ext.set_keep_alive(keep_alive, app));
            let window = app.window();
            let (job, finish) = held_job(&cx, &ext);

            close(&cx, window);
            cx.run_until_parked();
            assert_eq!(cx.has_pending_prompt(), exits, "{policy:?}, {keep_alive}");
            if exits {
                assert_eq!(cx.read(|app| app.windows()), vec![window.into()]);
                answer(&cx, WAIT);
                assert_eq!(cx.read(|app| app.windows()), vec![window.into()]);
            } else {
                assert!(cx.read(|app| app.windows().is_empty()));
                assert_eq!(state(&cx, &job), JobState::Running);
                released(&cx, &ext);
            }

            finish.send(()).unwrap();
            cx.run_until_parked();
            assert!(cx.read(|app| app.windows().is_empty()));
            assert_eq!(
                quit_commits(trace, "last-window-closed"),
                usize::from(exits)
            );
        });
    }
}

#[gpui::test]
fn two_simultaneous_closes_cannot_bypass_or_duplicate_the_last_window_check(
    cx: &mut TestAppContext,
) {
    let (app, ext) = startup(cx);
    capture_trace(|trace| {
        set_policy(cx, LastWindowPolicy::Quit);
        let second = open_window(cx);
        let (_, finish) = held_job(cx, &ext);

        close(cx, app.window());
        close(cx, second);
        cx.run_until_parked();
        assert_eq!(cx.read(|app| app.windows().len()), 1);
        assert_eq!(cx.pending_prompt().unwrap().0, TITLE);
        assert_eq!(quit_commits(trace, "last-window-closed"), 0);
        answer(cx, WAIT);
        assert_eq!(cx.read(|app| app.windows().len()), 1);
        finish.send(()).unwrap();
        cx.run_until_parked();
        assert!(cx.read(|app| app.windows().is_empty()));
        assert_eq!(quit_commits(trace, "last-window-closed"), 1);
    });
}

#[gpui::test]
fn opening_a_window_during_last_window_check_keeps_the_app_alive_and_releases_admission(
    cx: &mut TestAppContext,
) {
    let (app, ext) = startup(cx);
    capture_trace(|trace| {
        set_policy(cx, LastWindowPolicy::Quit);
        let (_, finish) = held_job(cx, &ext);
        close(cx, app.window());
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        answer(cx, WAIT);

        let second = open_window(cx);
        finish.send(()).unwrap();
        cx.run_until_parked();
        assert_eq!(cx.read(|app| app.windows()), vec![second.into()]);
        assert_eq!(quit_commits(trace, "last-window-closed"), 0);
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        assert_check(trace, "wait-and-quit", "kept-open");
        released(cx, &ext);
    });
}

#[gpui::test]
fn explicit_quit_checks_the_guard_of_a_window_opened_during_the_jobs_check(
    cx: &mut TestAppContext,
) {
    capture_trace(|trace| {
        let ext = setup(cx);
        let first = open_window(cx);
        let first_handle = AnyWindowHandle::from(first);
        let guarded = Rc::new(RefCell::new(Vec::new()));
        let guard_calls = guarded.clone();
        cx.update(|app| {
            ext.on_close_request(app, move |intent, window, _| {
                let handle = window.window_handle();
                guard_calls.borrow_mut().push((handle, intent));
                if handle == first_handle {
                    CloseDecision::Allow
                } else {
                    CloseDecision::Cancel
                }
            });
        });
        let (_, finish) = held_job(cx, &ext);
        quit(cx);
        assert!(cx.has_pending_prompt());
        assert_eq!(*guarded.borrow(), [(first_handle, CloseIntent::Quit)]);

        let second = open_window(cx);
        answer(cx, WAIT);
        finish.send(()).unwrap();
        cx.run_until_parked();
        assert_eq!(
            *guarded.borrow(),
            [
                (first_handle, CloseIntent::Quit),
                (second.into(), CloseIntent::Quit),
            ]
        );
        assert_eq!(cx.read(|app| app.windows().len()), 2);
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        assert!(!cx.has_pending_prompt());
        assert_check(trace, "wait-and-quit", "kept-open");
        released(cx, &ext);
    });
}

#[gpui::test]
fn extension_guard_refuses_before_the_jobs_check(cx: &mut TestAppContext) {
    let (app, ext) = startup(cx);
    capture_trace(|trace| {
        set_policy(cx, LastWindowPolicy::Quit);
        let intents = Rc::new(RefCell::new(Vec::new()));
        let guard_intents = intents.clone();
        cx.update(|app| {
            ext.on_close_request(app, move |intent, _, _| {
                guard_intents.borrow_mut().push(intent);
                CloseDecision::Cancel
            });
        });
        let (job, finish) = held_job(cx, &ext);
        quit(cx);
        close(cx, app.window());
        cx.run_until_parked();

        assert_eq!(
            *intents.borrow(),
            [CloseIntent::Quit, CloseIntent::CloseWindow]
        );
        assert!(!cx.has_pending_prompt());
        assert!(trace.group("job-quit-check").is_none());
        assert_eq!(cx.read(|app| app.windows()), vec![app.window().into()]);
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        assert_eq!(state(cx, &job), JobState::Running);
        released(cx, &ext);
        finish.send(()).unwrap();
        cx.run_until_parked();
    });
}

#[gpui::test]
fn resident_quit_waits_without_a_window_then_refuses_or_commits_from_real_job_state(
    cx: &mut TestAppContext,
) {
    let (app, ext) = startup(cx);
    capture_trace(|trace| {
        set_policy(cx, LastWindowPolicy::KeepAlive);
        let (job, finish) = held_job(cx, &ext);
        close(cx, app.window());
        cx.run_until_parked();
        assert!(cx.read(|app| app.windows().is_empty()));
        assert!(!cx.has_pending_prompt());

        quit(cx);
        assert!(!cx.has_pending_prompt());
        advance(cx, 9_999);
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        assert!(matches!(submit(cx, &ext), Err(JobError::Quitting)));
        advance(cx, 1);
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        assert_eq!(state(cx, &job), JobState::Running);
        assert!(cx.read(|app| app.windows().is_empty()));
        assert!(!cx.has_pending_prompt());
        assert_check(trace, "no-window", "timed-out");
        released(cx, &ext);

        let reopened = open_window(cx);
        assert!(
            has_toast(cx, reopened),
            "the first reopened window shows the resident timeout"
        );
        let toast_count = || {
            trace
                .groups()
                .iter()
                .filter(|group| group.name == "toast-show")
                .count()
        };
        assert_eq!(toast_count(), 1);
        let other = open_window(cx);
        assert!(!has_toast(cx, other));
        assert_eq!(toast_count(), 1);
        remove(cx, reopened);
        remove(cx, other);
        cx.run_until_parked();

        quit(cx);
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        assert!(!cx.has_pending_prompt());
        finish.send(()).unwrap();
        cx.run_until_parked();
        assert_eq!(quit_commits(trace, "app-quit"), 1);
    });
}

#[gpui::test]
fn unguarded_same_turn_close_and_quit_without_the_part(cx: &mut TestAppContext) {
    assert_same_turn_close_and_quit(cx, Jobs::Absent, Documents::Absent);
}

#[gpui::test]
fn idle_jobs_preserve_unguarded_same_turn_close_and_quit(cx: &mut TestAppContext) {
    assert_same_turn_close_and_quit(cx, Jobs::NoRegistry, Documents::Absent);
    assert_same_turn_close_and_quit(cx, Jobs::Drained, Documents::Absent);
}

#[cfg(feature = "dev")]
#[gpui::test]
fn clean_or_removed_documents_preserve_unguarded_same_turn_close_and_quit(cx: &mut TestAppContext) {
    for jobs in [Jobs::Absent, Jobs::NoRegistry, Jobs::Drained] {
        assert_same_turn_close_and_quit(cx, jobs, Documents::Removed);
        assert_same_turn_close_and_quit(cx, jobs, Documents::Clean);
    }
}

#[cfg(feature = "dev")]
#[gpui::test]
fn clean_window_becoming_dirty_before_deferred_close_commits_is_caught(cx: &mut TestAppContext) {
    for start_removed in [false, true] {
        let mut app = cx.new_app();
        capture_trace(|trace| {
            let ext = setup_shell(&app, false);
            let first = open_window(&mut app);
            let second = open_window(&mut app);

            let initial = AnyWindowHandle::from(first)
                .update(&mut app, |_, window, cx| {
                    ext.track_document(window, cx, "Deferred.md", |_, _| {
                        gpui::Task::ready(yard_shell::SaveResult::Saved)
                    })
                })
                .unwrap();
            let doc = if start_removed {
                app.update(|cx| initial.remove(cx));
                app.run_until_parked();
                None
            } else {
                Some(initial)
            };

            // Queue a deferred unguarded close, then dirty the window before it commits.
            close(&app, first);
            assert_eq!(app.read(|app| app.windows().len()), 2);

            let dirty_doc = match doc {
                Some(doc) => {
                    app.update(|cx| {
                        let _ = doc.set_dirty(cx);
                    });
                    doc
                }
                None => AnyWindowHandle::from(first)
                    .update(&mut app, |_, window, cx| {
                        let doc = ext.track_document(window, cx, "LateDirty.md", |_, _| {
                            gpui::Task::ready(yard_shell::SaveResult::Saved)
                        });
                        let _ = doc.set_dirty(cx);
                        doc
                    })
                    .unwrap(),
            };

            app.run_until_parked();
            let windows = app.read(|app| app.windows());
            assert_eq!(
                windows,
                vec![AnyWindowHandle::from(first), AnyWindowHandle::from(second)],
                "a clean window becoming dirty before deferred close commits must stay open \
                 (start_removed={start_removed})"
            );
            assert!(app.read(|cx| dirty_doc.is_dirty(cx)));
            assert!(
                AnyWindowHandle::from(first)
                    .update(&mut app, |_, window, cx| yard_shell::is_window_edited(
                        window, cx
                    ))
                    .unwrap()
            );
            assert!(trace.group("document-close-check").is_none());

            // A subsequent close runs the documents prompt and closes cleanly on Discard All.
            close(&app, first);
            app.run_until_parked();
            assert!(app.has_pending_prompt());
            answer(&app, "Discard All");
            assert_eq!(
                app.read(|app| app.windows()),
                vec![AnyWindowHandle::from(second)]
            );
        });
    }
}

#[derive(Clone, Copy, Debug)]
enum Jobs {
    Absent,
    NoRegistry,
    Drained,
}

#[derive(Clone, Copy, Debug)]
enum Documents {
    Absent,
    #[cfg(feature = "dev")]
    Removed,
    #[cfg(feature = "dev")]
    Clean,
}

fn assert_same_turn_close_and_quit(cx: &TestAppContext, jobs: Jobs, documents: Documents) {
    #[derive(Clone, Copy, Debug)]
    enum Requests {
        CloseThenQuit,
        QuitThenClose,
        QuitTwice,
    }
    for requests in [
        Requests::CloseThenQuit,
        Requests::QuitThenClose,
        Requests::QuitTwice,
    ] {
        let mut app = cx.new_app();
        capture_trace(|trace| {
            let ext = setup_shell(&app, !matches!(jobs, Jobs::Absent));
            let first = open_window(&mut app);
            let second = open_window(&mut app);
            if matches!(jobs, Jobs::Drained) {
                let job = submit(&app, &ext).unwrap();
                app.run_until_parked();
                assert_eq!(state(&app, &job), JobState::Succeeded);
            }
            #[cfg(feature = "dev")]
            let _tracked = match documents {
                Documents::Absent => None,
                Documents::Removed => {
                    let doc = AnyWindowHandle::from(first)
                        .update(&mut app, |_, window, cx| {
                            ext.track_document(window, cx, "Removed.md", |_, _| {
                                gpui::Task::ready(yard_shell::SaveResult::Saved)
                            })
                        })
                        .unwrap();
                    app.update(|cx| doc.remove(cx));
                    app.run_until_parked();
                    None
                }
                Documents::Clean => {
                    let doc = AnyWindowHandle::from(first)
                        .update(&mut app, |_, window, cx| {
                            ext.track_document(window, cx, "Clean.md", |_, _| {
                                gpui::Task::ready(yard_shell::SaveResult::Saved)
                            })
                        })
                        .unwrap();
                    Some(doc)
                }
            };
            #[cfg(not(feature = "dev"))]
            let _ = documents;

            let (commits, remaining) = match requests {
                Requests::CloseThenQuit => {
                    close(&app, first);
                    dispatch_quit(&app);
                    (1, 1)
                }
                Requests::QuitThenClose => {
                    dispatch_quit(&app);
                    close(&app, first);
                    (1, 1)
                }
                Requests::QuitTwice => {
                    dispatch_quit(&app);
                    dispatch_quit(&app);
                    (2, 2)
                }
            };
            assert_eq!(
                quit_commits(trace, "app-quit"),
                commits,
                "Quit commits in the original turn with {jobs:?}, {documents:?}, {requests:?}"
            );
            assert_eq!(
                app.read(|app| app.windows().len()),
                2,
                "Close is still deferred"
            );
            app.run_until_parked();
            let windows = app.read(|app| app.windows());
            assert_eq!(
                windows.len(),
                remaining,
                "{jobs:?}, {documents:?}, {requests:?}"
            );
            assert!(windows.contains(&second.into()));
            assert_eq!(quit_commits(trace, "app-quit"), commits);
            assert!(!app.has_pending_prompt());
            assert!(trace.group("job-quit-check").is_none());
            assert!(trace.group("document-close-check").is_none());
        });
    }
}

#[gpui::test]
fn quit_dispatched_by_window_closed_observer_is_not_lost_after_an_allowing_guard(
    cx: &mut TestAppContext,
) {
    for install_jobs in [false, true] {
        let mut app = cx.new_app();
        capture_trace(|trace| {
            let ext = setup_shell(&app, install_jobs);
            let closing = open_window(&mut app);
            let survivor = open_window(&mut app);
            let seen = Rc::new(RefCell::new(Vec::new()));
            let guard_calls = seen.clone();
            let closing_id = AnyWindowHandle::from(closing).window_id();
            app.update(|app| {
                ext.on_close_request(app, move |intent, window, _| {
                    guard_calls
                        .borrow_mut()
                        .push((intent, window.window_handle()));
                    CloseDecision::Allow
                });
                app.on_window_closed(move |app, id| {
                    if id == closing_id {
                        yard_shell::dispatch_action(app, &Quit);
                    }
                })
                .detach();
            });

            close(&app, closing);
            app.run_until_parked();
            assert_eq!(
                *seen.borrow(),
                [
                    (CloseIntent::CloseWindow, closing.into()),
                    (CloseIntent::Quit, survivor.into()),
                ]
            );
            assert_eq!(quit_commits(trace, "app-quit"), 1, "{install_jobs}");
            assert!(!app.has_pending_prompt());
        });
    }
}

#[gpui::test]
fn releasing_the_last_view_can_set_keep_alive_or_open_a_replacement(cx: &mut TestAppContext) {
    for open_replacement in [false, true] {
        let mut cx = cx.new_app();
        let (app, ext) = startup(&mut cx);
        capture_trace(|trace| {
            set_policy(&cx, LastWindowPolicy::Quit);
            let window = app.window();
            let released_view = Rc::new(Cell::new(false));
            let observed_release = released_view.clone();
            let boundary_extension = ext.clone();
            AnyWindowHandle::from(window)
                .update(&mut cx, |_, window, app| {
                    let shell = window.root::<Shell>().unwrap().unwrap();
                    app.observe_release(&shell, move |_, app| {
                        observed_release.set(true);
                        assert!(
                            matches!(
                                boundary_extension.start_job(
                                    app,
                                    JobSpec::new("release-offer", "Release offer"),
                                    |_| async { JobResult::Ok(()) }
                                ),
                                Err(JobError::Quitting)
                            ),
                            "admission stays frozen during view release"
                        );
                        if open_replacement {
                            let task = boundary_extension
                                .open_window(app, Default::default())
                                .expect("extension open_window accepted");
                            app.spawn(async move |_| {
                                let _ = task.await;
                            })
                            .detach();
                        } else {
                            boundary_extension.set_keep_alive(true, app);
                        }
                    })
                    .detach();
                })
                .unwrap();
            let (_, finish) = held_job(&cx, &ext);

            close(&cx, window);
            cx.run_until_parked();
            answer(&cx, WAIT);
            finish.send(()).unwrap();
            cx.run_until_parked();

            assert!(released_view.get());
            let windows = cx.read(|app| app.windows());
            assert!(!windows.contains(&window.into()));
            assert_eq!(windows.len(), usize::from(open_replacement));
            assert_eq!(quit_commits(trace, "last-window-closed"), 0);
            assert_eq!(quit_commits(trace, "app-quit"), 0);
            assert_check(trace, "wait-and-quit", "kept-open");
            released(&cx, &ext);
        });
    }
}

#[gpui::test]
fn admission_is_held_at_the_idle_last_window_boundary(cx: &mut TestAppContext) {
    let (app, ext) = startup(cx);
    capture_trace(|trace| {
        set_policy(cx, LastWindowPolicy::Quit);
        let window = app.window();
        let offer = Rc::new(Cell::new(None));
        let boundary_offer = offer.clone();
        let boundary_extension = ext.clone();
        AnyWindowHandle::from(window)
            .update(cx, |_, window, app| {
                let shell = window.root::<Shell>().unwrap().unwrap();
                app.observe_release(&shell, move |_, app| {
                    let job = boundary_extension.start_job(
                        app,
                        JobSpec::new("boundary-offer", "Boundary offer"),
                        |_| async { JobResult::Ok(()) },
                    );
                    boundary_offer.set(Some(job.map(drop)));
                })
                .detach();
            })
            .unwrap();

        close(cx, window);
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert_eq!(offer.get(), Some(Err(JobError::Quitting)));
        assert_eq!(quit_commits(trace, "last-window-closed"), 1);
        assert!(trace.group("job-quit-check").is_none());
    });
}

#[gpui::test]
fn losing_the_prompt_host_ends_the_attempt_before_or_after_either_wait_answer(
    cx: &mut TestAppContext,
) {
    for choice in [None, Some(WAIT), Some(CANCEL)] {
        let mut cx = cx.new_app();
        capture_trace(|trace| {
            let ext = setup(&cx);
            let survivor = open_window(&mut cx);
            let host = open_window(&mut cx);
            let (_, finish) = if choice == Some(CANCEL) {
                slow_cancel_job(&cx, &ext)
            } else {
                held_job(&cx, &ext)
            };
            assert_eq!(cx.read(|app| app.active_window()), Some(host.into()));
            quit(&cx);
            assert!(cx.has_pending_prompt());
            if let Some(button) = choice {
                answer(&cx, button);
            }
            assert!(matches!(submit(&cx, &ext), Err(JobError::Quitting)));

            remove(&mut cx, host);
            cx.run_until_parked();
            assert_eq!(cx.read(|app| app.windows()), vec![survivor.into()]);
            assert_eq!(quit_commits(trace, "app-quit"), 0);
            released(&cx, &ext);
            if cx.has_pending_prompt() {
                // The test platform retains the simulated native sender after window removal.
                answer(&cx, WAIT);
            }
            finish.send(()).unwrap();
            advance(&cx, 10_000);
            assert_eq!(quit_commits(trace, "app-quit"), 0);
            assert!(!has_toast(&mut cx, survivor));
            let expected = match choice {
                Some(CANCEL) => "cancel-jobs-and-quit",
                Some(WAIT) => "wait-and-quit",
                _ => "keep-open",
            };
            assert_check(trace, expected, "kept-open");
        });
    }
}

#[gpui::test]
fn a_job_that_finishes_after_the_deadline_still_times_out_before_foreground_resumes() {
    for prompted in [true, false] {
        let dispatcher = TestDispatcher::new(0);
        let mut cx = TestAppContext::build(dispatcher.clone(), None);
        capture_trace(|trace| {
            let ext = setup(&cx);
            let window = open_window(&mut cx);
            let (job, finish) = held_job(&cx, &ext);
            if !prompted {
                remove(&mut cx, window);
            }
            quit(&cx);
            if prompted {
                answer(&cx, WAIT);
            } else {
                assert!(!cx.has_pending_prompt());
            }

            // The clock can move without running the foreground tasks that observe the timer.
            dispatcher
                .scheduler()
                .clock()
                .advance(Duration::from_millis(10_001));
            assert_eq!(state(&cx, &job), JobState::Running);
            finish.send(()).unwrap();
            while dispatcher.tick(true) {}
            assert_eq!(state(&cx, &job), JobState::Succeeded);
            assert_eq!(quit_commits(trace, "app-quit"), 0);

            cx.run_until_parked();
            assert_eq!(quit_commits(trace, "app-quit"), 0);
            assert_check(
                trace,
                if prompted {
                    "wait-and-quit"
                } else {
                    "no-window"
                },
                "timed-out",
            );
            let visible = if prompted {
                window
            } else {
                open_window(&mut cx)
            };
            assert!(
                has_toast(&mut cx, visible),
                "timeout toast for prompted={prompted}"
            );
            released(&cx, &ext);
        });
        cx.quit();
    }
}

#[gpui::test]
fn a_ninth_window_opened_during_the_jobs_check_preserves_the_rescan_bound(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let ext = setup(cx);
        open_window(cx);
        let rounds = Rc::new(Cell::new(0));
        let seen = rounds.clone();
        cx.update(|app| {
            ext.on_close_request(app, move |intent, _, app| {
                assert_eq!(intent, CloseIntent::Quit);
                let round = seen.get() + 1;
                seen.set(round);
                if round < 8 {
                    let task = app.open_window(Default::default(), yard_shell::new_shell);
                    return CloseDecision::Wait(app.spawn(async move |_| {
                        task.await.unwrap();
                        true
                    }));
                }
                CloseDecision::Allow
            });
        });
        let (_, finish) = held_job(cx, &ext);
        quit(cx);
        assert_eq!(rounds.get(), 8);
        assert!(cx.has_pending_prompt());
        answer(cx, WAIT);

        open_window(cx);
        finish.send(()).unwrap();
        cx.run_until_parked();
        assert_eq!(rounds.get(), 8);
        assert_eq!(cx.read(|app| app.windows().len()), 9);
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        assert_check(trace, "wait-and-quit", "kept-open");
        released(cx, &ext);
    });
}
