#[path = "support/all_threads_lock.rs"]
mod all_threads_lock;

use futures::channel::oneshot;
use gpui::{AnyWindowHandle, TestAppContext};
use std::time::Duration;
use tracing::Level;
use yard_shell::{Extension, JobResult, JobSpec, Quit};
use yard_test::{Trace, TraceGroup, capture_logs_on_all_threads};

yard_test::install_before_main!();

const TITLE: &str = "PRIVATE_QUIT_JOB_TITLE_fe6a";

fn checks(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "job-quit-check")
        .collect()
}

fn setup(cx: &TestAppContext) -> Extension {
    cx.update(|app| {
        yard_settings::init(app);
        yard_i18n::init(app);
        yard_i18n::set_system_locale_for_tests(app, Some("en"));
        yard_ui::init(app);
        yard_shell::handle_quit(app);
        yard_shell::install_background_jobs_status(app);
        Extension::new(app, "quit-logging").unwrap()
    })
}

fn assert_finished(trace: &Trace, group: &TraceGroup, answer: &str, outcome: &str) {
    assert_eq!(group.level, Level::INFO);
    assert_eq!(group.fields.len(), 2, "{group:#?}");
    assert_eq!(group.fields["jobs"], "1");
    assert_eq!(group.fields["answer"], answer);
    let lines = trace.lines_in(group);
    let terminal = lines.last().expect("check has a terminal event");
    assert_eq!(terminal.level, Level::DEBUG);
    assert_eq!(terminal.fields["outcome"], outcome);
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.fields.contains_key("outcome"))
            .count(),
        1,
        "{lines:#?}"
    );
}

#[gpui::test]
fn quit_check_traces_each_attempt_from_prompt_to_debug_outcome_without_titles(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let ext = setup(cx);
        let task = cx.update(|app| app.open_window(Default::default(), yard_shell::new_shell));
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        cx.update(|app| {
            app.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        let window = slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap();
        cx.update(|app| {
            AnyWindowHandle::from(window)
                .update(app, |_, window, app| {
                    window.activate_window();
                    window.draw(app).clear(app);
                })
                .unwrap();
        });
        cx.run_until_parked();

        capture_logs_on_all_threads(|trace| {
            let (finish, gate) = oneshot::channel();
            let _job = cx.update(|app| {
                ext.start_job(app, JobSpec::new("hold-for-quit", TITLE), |_| async {
                    gate.await.unwrap();
                    JobResult::Ok(())
                })
                .unwrap()
            });
            let mut finish = Some(finish);
            for (index, (button, answer, outcome)) in [
                ("Keep Open", "keep-open", "kept-open"),
                ("Wait and Quit", "wait-and-quit", "timed-out"),
                ("Cancel Jobs and Quit", "cancel-jobs-and-quit", "quit"),
            ]
            .into_iter()
            .enumerate()
            {
                cx.update(|app| yard_shell::dispatch_action(app, &Quit));
                cx.run_until_parked();

                let groups = checks(trace);
                assert_eq!(groups.len(), index + 1, "{groups:#?}");
                let running = &groups[index];
                assert_eq!(running.level, Level::INFO);
                assert_eq!(running.fields["jobs"], "1");
                assert!(cx.has_pending_prompt());
                assert!(
                    trace
                        .lines_in(running)
                        .iter()
                        .all(|line| !line.fields.contains_key("outcome")),
                    "the check must begin before an answer, with no terminal outcome yet"
                );

                cx.simulate_prompt_answer(button);
                cx.run_until_parked();
                if outcome != "kept-open" {
                    assert!(
                        trace
                            .lines_in(running)
                            .iter()
                            .all(|line| !line.fields.contains_key("outcome")),
                        "a waiting check still has no terminal outcome"
                    );
                }
                match outcome {
                    "timed-out" => cx.executor().advance_clock(Duration::from_secs(10)),
                    "quit" => finish.take().unwrap().send(()).unwrap(),
                    _ => {}
                }
                cx.run_until_parked();
                assert!(!cx.has_pending_prompt());

                let groups = checks(trace);
                assert_eq!(groups.len(), index + 1, "{groups:#?}");
                let ended = &groups[index];
                assert_eq!(ended.id, running.id);
                assert_finished(trace, ended, answer, outcome);
            }
            trace.assert_no_errors();
            let logs = format!(
                "{:?} {:?} {:?}",
                trace.groups(),
                trace.lines(),
                trace.records()
            );
            assert!(
                !logs.contains(TITLE),
                "quit leaked a private job title: {logs}"
            );
        });
    });
}

#[gpui::test]
fn no_window_quit_logs_each_timeout_or_successful_drain_once(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let ext = setup(cx);
        capture_logs_on_all_threads(|trace| {
            let (finish, gate) = oneshot::channel();
            let _job = cx.update(|app| {
                ext.start_job(app, JobSpec::new("hold-resident", TITLE), |_| async {
                    gate.await.unwrap();
                    JobResult::Ok(())
                })
                .unwrap()
            });
            let dispatch = || {
                assert!(cx.read(|app| app.windows().is_empty()));
                cx.update(|app| yard_shell::dispatch_action(app, &Quit));
                cx.run_until_parked();
                assert!(!cx.has_pending_prompt());
            };
            dispatch();
            cx.executor().advance_clock(Duration::from_secs(10));
            cx.run_until_parked();
            let groups = checks(trace);
            assert_eq!(groups.len(), 1);
            assert_finished(trace, &groups[0], "no-window", "timed-out");

            dispatch();
            finish.send(()).unwrap();
            cx.run_until_parked();
            let groups = checks(trace);
            assert_eq!(groups.len(), 2);
            assert_finished(trace, &groups[1], "no-window", "quit");
            trace.assert_no_errors();
        });
    });
}
