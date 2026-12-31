#[path = "support/all_threads_lock.rs"]
mod all_threads_lock;

use futures::{FutureExt, channel::oneshot};
use gpui::TestAppContext;
use tracing::Level;
use yard_shell::{Extension, JobError, JobResult, JobSpec, Progress};
use yard_test::{Trace, TraceGroup, capture_logs_on_all_threads};

yard_test::install_before_main!();

const TITLE: &str = "PRIVATE_JOB_TITLE_05fd";
const RESULT: &str = "PRIVATE_JOB_RESULT_9b7e";
const ERROR: &str = "PRIVATE_JOB_ERROR_2a18";
const PROGRESS_VALUE: f64 = 87654321.;

fn run_group(trace: &Trace, operation: &str, job: &str) -> TraceGroup {
    let groups: Vec<_> = trace
        .groups()
        .into_iter()
        .filter(|group| {
            group.name == "job-run"
                && group
                    .fields
                    .get("operation")
                    .is_some_and(|value| value == operation)
                && group.fields.get("job").is_some_and(|value| value == job)
        })
        .collect();
    assert_eq!(groups.len(), 1, "{groups:#?}");
    let group = groups.into_iter().next().unwrap();
    assert_eq!(group.level, Level::INFO);
    assert_eq!(group.fields.len(), 3);
    assert_eq!(group.fields["extension"], "alpha");
    group
}

fn assert_terminal(trace: &Trace, group: &TraceGroup, result: &str) {
    let lines: Vec<_> = trace
        .lines_in(group)
        .into_iter()
        .filter(|line| line.fields.contains_key("result"))
        .collect();
    assert_eq!(lines.len(), 1, "{lines:#?}");
    assert_eq!(lines[0].level, Level::DEBUG);
    assert_eq!(lines[0].fields["result"], result);
}

#[gpui::test]
fn job_trace_groups_wrap_the_factory_and_suspended_work_and_redact_payloads(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let ext = cx.update(|app| Extension::new(app, "alpha").unwrap());
        capture_logs_on_all_threads(|trace| {
            let (resume, suspended) = oneshot::channel();
            let success = cx.update(|app| {
                ext.start_job(app, JobSpec::new("export", TITLE), move |context| {
                    tracing::info!("fixture factory");
                    async move {
                        tracing::info!("fixture first poll");
                        context.progress(Progress::Determinate {
                            completed: PROGRESS_VALUE,
                            total: PROGRESS_VALUE + 1.,
                        });
                        suspended.await.unwrap();
                        tracing::info!("fixture resumed poll");
                        JobResult::Ok(RESULT)
                    }
                })
                .unwrap()
            });
            let cancelled = cx.update(|app| {
                ext.start_job(
                    app,
                    JobSpec::new("cancel-export", TITLE),
                    |context| async move {
                        context.cancellation_token().cancelled().await;
                        JobResult::<()>::Cancelled
                    },
                )
                .unwrap()
            });
            cx.run_until_parked();
            assert!(
                !trace
                    .lines()
                    .iter()
                    .any(|line| line.message == "fixture resumed poll")
            );
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(100));
            cx.run_until_parked();
            let success_job = success.id().to_string();
            let live_run = run_group(trace, "export", &success_job);
            assert!(
                trace.lines_in(&live_run).iter().any(|line| {
                    line.message == "progress flushed"
                        && line.level == Level::TRACE
                        && line.fields.get("job") == Some(&success_job)
                }),
                "{:#?}",
                trace.lines()
            );
            let cancelled_id = cancelled.id().to_string();
            cancelled.cancel();
            resume.send(()).unwrap();
            cx.run_until_parked();

            let failed = cx.update(|app| {
                ext.start_job(app, JobSpec::new("fail-export", TITLE), |_| async {
                    JobResult::<()>::Failed(std::io::Error::other(ERROR).into())
                })
                .unwrap()
            });
            cx.run_until_parked();
            assert!(matches!(
                success.result().now_or_never(),
                Some(JobResult::Ok(RESULT))
            ));
            assert!(matches!(
                cancelled.result().now_or_never(),
                Some(JobResult::Cancelled)
            ));
            let failed_id = failed.id();
            assert!(matches!(
                failed.result().now_or_never(),
                Some(JobResult::Failed(_))
            ));

            for operation in ["export", "cancel-export", "fail-export"] {
                let submissions: Vec<_> = trace
                    .groups()
                    .into_iter()
                    .filter(|group| {
                        group.name == "job-submit"
                            && group
                                .fields
                                .get("operation")
                                .is_some_and(|value| value == operation)
                    })
                    .collect();
                assert_eq!(submissions.len(), 1, "{submissions:#?}");
                assert_eq!(submissions[0].level, Level::INFO);
                assert_eq!(submissions[0].fields.len(), 3);
                assert_eq!(submissions[0].fields["extension"], "alpha");
                assert_eq!(submissions[0].fields["result"], "queued");
            }
            let run = run_group(trace, "export", &success_job);
            for message in [
                "fixture factory",
                "fixture first poll",
                "fixture resumed poll",
            ] {
                assert!(
                    trace
                        .lines_in(&run)
                        .iter()
                        .any(|line| line.message == message),
                    "{message}"
                );
            }
            assert_terminal(trace, &run, "succeeded");
            assert_terminal(
                trace,
                &run_group(trace, "cancel-export", &cancelled_id),
                "cancelled",
            );
            let failed_run = run_group(trace, "fail-export", &failed_id.to_string());
            assert_terminal(trace, &failed_run, "failed");

            let cancel = trace.group("job-cancel").expect("cancel group");
            assert_eq!(cancel.level, Level::INFO);
            assert_eq!(cancel.fields.len(), 2);
            assert_eq!(cancel.fields["job"], cancelled_id);
            assert_eq!(cancel.fields["state"], "running");

            let progress = trace
                .lines()
                .into_iter()
                .filter(|line| line.message == "progress");
            let progress: Vec<_> = progress.collect();
            assert!(!progress.is_empty(), "expected progress trace");
            assert!(progress.iter().all(|line| line.level == Level::TRACE));
            assert!(
                progress
                    .iter()
                    .all(|line| !line.fields.contains_key("completed")
                        && !line.fields.contains_key("total"))
            );

            let errors: Vec<_> = trace
                .lines_in(&failed_run)
                .into_iter()
                .filter(|line| line.level == Level::ERROR)
                .collect();
            assert_eq!(errors.len(), 1, "{errors:#?}");
            assert_eq!(errors[0].fields["reason"], "failed");
            let diagnostics: Vec<_> = trace
                .records()
                .into_iter()
                .filter(|record| record.level == log::Level::Error)
                .collect();
            assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
            let logs = format!(
                "{:?} {:?} {:?}",
                trace.groups(),
                trace.lines(),
                trace.records()
            );
            for secret in [TITLE, RESULT, ERROR, "87654321", "87654322"] {
                assert!(!logs.contains(secret), "logs leaked {secret:?}: {logs}");
            }
        });
    });
}

#[gpui::test]
fn queue_full_is_an_info_submission_refusal(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let ext = cx.update(|app| Extension::new(app, "alpha").unwrap());
        capture_logs_on_all_threads(|trace| {
            let mut held = Vec::new();
            for _ in 0..34 {
                let (finish, done) = oneshot::channel();
                let job = cx.update(|app| {
                    ext.start_job(app, JobSpec::new("held", TITLE), |_| async move {
                        done.await.unwrap();
                        JobResult::Ok(())
                    })
                    .unwrap()
                });
                held.push((job, finish));
            }
            let refused = cx.update(|app| {
                ext.start_job(app, JobSpec::new("refused", TITLE), |_| async {
                    JobResult::Ok(())
                })
            });
            assert!(matches!(refused, Err(JobError::QueueFull)));
            cx.run_until_parked();
            let refusal = trace
                .groups()
                .into_iter()
                .find(|group| {
                    group.name == "job-submit"
                        && group
                            .fields
                            .get("operation")
                            .is_some_and(|value| value == "refused")
                })
                .expect("refusal group");
            assert_eq!(refusal.level, Level::INFO);
            assert_eq!(refusal.fields.len(), 3);
            let lines = trace.lines_in(&refusal);
            assert!(
                lines
                    .iter()
                    .any(|line| line.message == "refused" && line.level == Level::INFO),
                "{lines:#?}"
            );
            assert_eq!(refusal.fields["extension"], "alpha");
            assert_eq!(refusal.fields["result"], "queue-full");
            assert!(trace.groups().iter().all(|group| {
                group.name != "job-run"
                    || group
                        .fields
                        .get("operation")
                        .is_none_or(|value| value != "refused")
            }));
            for (_, finish) in held {
                finish.send(()).unwrap();
            }
            cx.run_until_parked();
            trace.assert_no_errors();
            let logs = format!(
                "{:?} {:?} {:?}",
                trace.groups(),
                trace.lines(),
                trace.records()
            );
            assert!(!logs.contains(TITLE), "{logs}");
        });
    });
}

#[gpui::test]
fn dropping_a_pending_result_waiter_preserves_the_real_outcome(cx: &mut TestAppContext) {
    use std::{future::Future, task::Context};

    all_threads_lock::run_locked_gpui(cx, |cx| {
        let ext = cx.update(|app| Extension::new(app, "alpha").unwrap());
        capture_logs_on_all_threads(|trace| {
            let (finish, gate) = oneshot::channel();
            let job = cx.update(|app| {
                ext.start_job(app, JobSpec::new("discard-waiter", TITLE), |_| async {
                    gate.await.unwrap();
                    JobResult::Failed::<()>(std::io::Error::other(ERROR).into())
                })
                .unwrap()
            });
            let handle = job.handle();
            let mut waiter = Box::pin(job.result());
            cx.run_until_parked();
            assert!(
                waiter
                    .as_mut()
                    .poll(&mut Context::from_waker(futures::task::noop_waker_ref()))
                    .is_pending()
            );
            drop(waiter);
            finish.send(()).unwrap();
            cx.run_until_parked();

            let rows = cx.read(yard_shell::background_jobs_snapshot);
            let rows: Vec<_> = rows.iter().filter(|row| row.id == handle.id()).collect();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].state, yard_shell::JobState::Failed);
            assert_terminal(
                trace,
                &run_group(trace, "discard-waiter", &handle.id().to_string()),
                "failed",
            );
        });
    });
}

struct UnobservedResult {
    executor: gpui::BackgroundExecutor,
    dropped: std::sync::mpsc::Sender<(std::thread::ThreadId, bool)>,
}

impl Drop for UnobservedResult {
    fn drop(&mut self) {
        let _ = self
            .dropped
            .send((std::thread::current().id(), self.executor.is_main_thread()));
        panic!("PRIVATE_UNOBSERVED_RESULT_DROP_518e");
    }
}

#[gpui::test]
fn panicking_unobserved_result_is_warned_and_preserves_success_and_capacity(
    cx: &mut TestAppContext,
) {
    use yard_shell::{JobState, background_jobs_snapshot};

    all_threads_lock::run_locked_gpui(cx, |cx| {
        let ext = cx.update(|app| Extension::new(app, "alpha").unwrap());
        capture_logs_on_all_threads(|trace| {
            // Exercise dropping the observer on both sides of successful result delivery.
            for abandon_before_finish in [true, false] {
                let (finish, gate) = oneshot::channel();
                let (dropped, disposal) = std::sync::mpsc::channel();
                let executor = cx.executor();
                let job = cx.update(|app| {
                    ext.start_job(app, JobSpec::new("discard-output", TITLE), move |_| async {
                        gate.await.unwrap();
                        JobResult::Ok(UnobservedResult { executor, dropped })
                    })
                    .unwrap()
                });
                let id = job.id();
                let mut job = Some(job);
                let held = [(); 3].map(|()| {
                    let (finish, gate) = oneshot::channel();
                    let job = cx.update(|app| {
                        ext.start_job(app, JobSpec::new("held-output", TITLE), |_| async {
                            gate.await.unwrap();
                            JobResult::Ok(())
                        })
                        .unwrap()
                    });
                    (job, finish)
                });

                cx.run_until_parked();
                if abandon_before_finish {
                    drop(job.take());
                }
                finish.send(()).unwrap();
                cx.run_until_parked();
                drop(job);
                cx.run_until_parked();
                let (_, on_ui) = disposal
                    .try_recv()
                    .expect("unobserved output was not dropped");
                assert!(!on_ui);

                let states: Vec<_> = cx
                    .read(background_jobs_snapshot)
                    .into_iter()
                    .filter(|row| row.id == id)
                    .map(|row| row.state)
                    .collect();
                assert_eq!(states, [JobState::Succeeded]);
                let active = cx.read(background_jobs_snapshot);
                for (index, (job, _)) in held.iter().enumerate() {
                    let row = active.iter().find(|row| row.id == job.id()).unwrap();
                    let expected = if index < 2 {
                        JobState::Running
                    } else {
                        JobState::Queued
                    };
                    assert_eq!(row.state, expected);
                }
                let run = run_group(trace, "discard-output", &id.to_string());
                assert_terminal(trace, &run, "succeeded");
                assert_eq!(
                    trace
                        .lines_in(&run)
                        .iter()
                        .filter(|line| line.level == Level::WARN)
                        .count(),
                    1
                );
                for (_, finish) in held {
                    finish.send(()).unwrap();
                }
                cx.run_until_parked();
            }

            trace.assert_no_errors();
            let records = trace.records();
            assert_eq!(
                records
                    .iter()
                    .filter(|record| record.level == log::Level::Warn
                        && record.target == "yard_shell::background_jobs")
                    .count(),
                2,
                "{records:#?}"
            );
            let logs = format!(
                "{:?} {:?} {:?}",
                trace.groups(),
                trace.lines(),
                trace.records()
            );
            assert!(!logs.contains("PRIVATE_UNOBSERVED_RESULT_DROP_518e"));
        });
    });
}
