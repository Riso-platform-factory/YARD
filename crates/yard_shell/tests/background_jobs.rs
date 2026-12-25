use futures::{FutureExt, channel::oneshot, task::noop_waker_ref};
use gpui::TestAppContext;
use std::{future::Future, task::Context, time::Duration};
use yard_shell::{
    Extension, Job, JobContext, JobError, JobHandle, JobResult, JobSpec, JobState, Progress,
    background_jobs_snapshot,
};

yard_test::install_before_main!();

fn state(cx: &TestAppContext, job: &Job<()>) -> JobState {
    state_of(cx, job.id())
}

fn state_of(cx: &TestAppContext, id: u64) -> JobState {
    cx.read(|app| {
        background_jobs_snapshot(app)
            .into_iter()
            .find(|row| row.id == id)
            .expect("job in registry")
            .state
    })
}

fn start<T: Send + 'static, F: Future<Output = JobResult<T>> + Send + 'static>(
    cx: &TestAppContext,
    ext: &Extension,
    factory: impl FnOnce(JobContext) -> F + Send + 'static,
) -> Job<T> {
    cx.update(|app| ext.start_job(app, JobSpec::new("test-job", "Test job"), factory))
        .unwrap()
}

struct HeldJob {
    job: Job<()>,
    finish: oneshot::Sender<JobResult<()>>,
    invoked: oneshot::Receiver<()>,
}

fn hold(cx: &TestAppContext, ext: &Extension) -> HeldJob {
    let (finish, done) = oneshot::channel();
    let (entered, invoked) = oneshot::channel();
    let job = start(cx, ext, move |_| {
        let _ = entered.send(());
        async move { done.await.expect("test retains the completion sender") }
    });
    HeldJob {
        job,
        finish,
        invoked,
    }
}

#[gpui::test]
fn oldest_eligible_job_uses_each_freed_slot_immediately(cx: &mut TestAppContext) {
    let [alpha, beta, gamma, delta] = cx.update(|app| {
        ["alpha", "beta", "gamma", "delta"].map(|owner| Extension::new(app, owner).unwrap())
    });
    let mut a1 = hold(cx, &alpha);
    let mut a2 = hold(cx, &alpha);
    let mut a3 = hold(cx, &alpha);
    let mut b1 = hold(cx, &beta);
    let mut b2 = hold(cx, &beta);
    let mut c1 = hold(cx, &gamma);
    let mut d1 = hold(cx, &delta);
    let mut a4 = hold(cx, &alpha);
    cx.run_until_parked();

    for active in [&mut a1, &mut a2, &mut b1, &mut b2] {
        assert_eq!(state(cx, &active.job), JobState::Running);
        assert_eq!(active.invoked.try_recv().unwrap(), Some(()));
    }
    for queued in [&mut a3, &mut c1, &mut d1, &mut a4] {
        assert_eq!(state(cx, &queued.job), JobState::Queued);
        assert_eq!(queued.invoked.try_recv().unwrap(), None);
    }

    assert!(b1.finish.send(JobResult::Ok(())).is_ok());
    cx.run_until_parked();
    assert_eq!(state(cx, &c1.job), JobState::Running);
    assert_eq!(c1.invoked.try_recv().unwrap(), Some(()));
    assert_eq!(state(cx, &a3.job), JobState::Queued);
    assert_eq!(state(cx, &d1.job), JobState::Queued);

    assert!(a1.finish.send(JobResult::Ok(())).is_ok());
    cx.run_until_parked();
    assert_eq!(state(cx, &a3.job), JobState::Running);
    assert_eq!(a3.invoked.try_recv().unwrap(), Some(()));
    assert_eq!(state(cx, &a4.job), JobState::Queued);
    assert_eq!(state(cx, &d1.job), JobState::Queued);

    assert!(a3.finish.send(JobResult::Ok(())).is_ok());
    cx.run_until_parked();
    assert_eq!(state(cx, &d1.job), JobState::Running);
    assert_eq!(d1.invoked.try_recv().unwrap(), Some(()));
    assert_eq!(state(cx, &a4.job), JobState::Queued);
    for remaining in [a2, b2, c1, d1, a4] {
        assert!(remaining.finish.send(JobResult::Ok(())).is_ok());
    }
    cx.run_until_parked();
}

#[gpui::test]
fn thirty_two_waiting_jobs_fill_the_queue_and_queued_cancel_restores_admission(
    cx: &mut TestAppContext,
) {
    let [alpha, beta] =
        cx.update(|app| ["alpha", "beta"].map(|owner| Extension::new(app, owner).unwrap()));
    let running = [
        hold(cx, &alpha),
        hold(cx, &alpha),
        hold(cx, &beta),
        hold(cx, &beta),
    ];
    let mut waiting: Vec<_> = (0..32).map(|_| hold(cx, &alpha)).collect();
    cx.run_until_parked();
    assert!(waiting.iter_mut().all(|held| {
        state(cx, &held.job) == JobState::Queued && matches!(held.invoked.try_recv(), Ok(None))
    }));
    let (offered, mut refused_factory) = oneshot::channel();
    let refusal = cx.update(|app| {
        alpha.start_job(app, JobSpec::new("overflow", "Overflow"), move |_| {
            let _ = offered.send(());
            async { JobResult::Ok(()) }
        })
    });
    assert!(matches!(refusal, Err(JobError::QueueFull)));
    cx.run_until_parked();
    assert!(refused_factory.try_recv().is_err());

    let mut cancelled = waiting.remove(0);
    let cancelled_id = cancelled.job.id();
    cancelled.job.cancel();
    cancelled.job.cancel();
    cx.run_until_parked();
    assert!(matches!(
        cancelled.job.result().now_or_never(),
        Some(JobResult::Cancelled)
    ));
    assert_eq!(state_of(cx, cancelled_id), JobState::Cancelled);
    assert!(!matches!(cancelled.invoked.try_recv(), Ok(Some(()))));
    waiting.push(hold(cx, &alpha));

    for held in &waiting {
        held.job.cancel();
    }
    cx.run_until_parked();
    for held in running {
        assert!(held.finish.send(JobResult::Ok(())).is_ok());
    }
    cx.run_until_parked();
    assert!(!matches!(cancelled.invoked.try_recv(), Ok(Some(()))));
}

#[gpui::test]
fn factory_and_polls_use_the_background_executor(cx: &mut TestAppContext) {
    let ext = cx.update(|app| Extension::new(app, "alpha").unwrap());
    let executor = cx.executor().clone();
    let (release, continue_work) = oneshot::channel();
    assert!(cx.executor().is_main_thread());
    // GPUI's deterministic scheduler shares an OS thread across executors.
    let job = start(cx, &ext, move |_| {
        let factory_on_ui = executor.is_main_thread();
        async move {
            let first_poll_on_ui = executor.is_main_thread();
            continue_work.await.unwrap();
            JobResult::Ok((factory_on_ui, first_poll_on_ui, executor.is_main_thread()))
        }
    });
    cx.run_until_parked();
    release.send(()).unwrap();
    cx.run_until_parked();
    assert!(matches!(
        job.result().now_or_never(),
        Some(JobResult::Ok((false, false, false)))
    ));
}

#[gpui::test]
fn cooperative_cancel_wakes_the_waiter_and_releases_one_slot(cx: &mut TestAppContext) {
    let ext = cx.update(|app| Extension::new(app, "alpha").unwrap());
    let (acknowledge, allow_ack) = oneshot::channel();
    let (observed, mut observation) = oneshot::channel();
    let job = start(cx, &ext, move |context| async move {
        let token = context.cancellation_token();
        let before = token.is_cancelled();
        token.cancelled().await;
        observed.send((before, token.is_cancelled())).unwrap();
        allow_ack.await.unwrap();
        JobResult::Cancelled
    });
    let other = hold(cx, &ext);
    let next = hold(cx, &ext);
    let following = hold(cx, &ext);
    cx.run_until_parked();
    assert_eq!(observation.try_recv().unwrap(), None);

    job.cancel();
    job.cancel();
    cx.run_until_parked();
    assert_eq!(observation.try_recv().unwrap(), Some((false, true)));
    assert_eq!(state(cx, &job), JobState::Cancelling);
    assert_eq!(state(cx, &next.job), JobState::Queued);
    let handle = job.handle();
    let mut result = Box::pin(job.result());
    assert!(
        result
            .as_mut()
            .poll(&mut Context::from_waker(noop_waker_ref()))
            .is_pending()
    );

    acknowledge.send(()).unwrap();
    cx.run_until_parked();
    assert!(matches!(result.now_or_never(), Some(JobResult::Cancelled)));
    assert_eq!(state(cx, &next.job), JobState::Running);
    handle.cancel();
    cx.run_until_parked();
    assert_eq!(state(cx, &following.job), JobState::Queued);

    for remaining in [other, next, following] {
        assert!(remaining.finish.send(JobResult::Ok(())).is_ok());
    }
    cx.run_until_parked();
}

#[gpui::test]
fn cancel_does_not_timeout_or_override_a_real_completion(cx: &mut TestAppContext) {
    let [alpha, beta, gamma] = cx
        .update(|app| ["alpha", "beta", "gamma"].map(|owner| Extension::new(app, owner).unwrap()));
    let stubborn = hold(cx, &alpha);
    let other = hold(cx, &alpha);
    let b1 = hold(cx, &beta);
    let b2 = hold(cx, &beta);
    let next = hold(cx, &gamma);
    let following = hold(cx, &gamma);
    cx.run_until_parked();

    stubborn.job.cancel();
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(60));
    cx.run_until_parked();
    assert_eq!(state(cx, &stubborn.job), JobState::Cancelling);
    assert_eq!(state(cx, &next.job), JobState::Queued);
    let handle = stubborn.job.handle();
    let mut result = Box::pin(stubborn.job.result());
    assert!(
        result
            .as_mut()
            .poll(&mut Context::from_waker(noop_waker_ref()))
            .is_pending()
    );

    // The future completes successfully after observing the cancelling state.
    assert!(stubborn.finish.send(JobResult::Ok(())).is_ok());
    handle.cancel();
    cx.run_until_parked();
    assert!(matches!(result.now_or_never(), Some(JobResult::Ok(()))));
    assert_eq!(state_of(cx, handle.id()), JobState::Succeeded);
    assert_eq!(state(cx, &next.job), JobState::Running);
    assert_eq!(state(cx, &following.job), JobState::Queued);

    for remaining in [other, b1, b2, next, following] {
        assert!(remaining.finish.send(JobResult::Ok(())).is_ok());
    }
    cx.run_until_parked();
}

#[gpui::test]
fn failure_during_cancel_stays_failed_and_cancel_after_end_preserves_state(
    cx: &mut TestAppContext,
) {
    let ext = cx.update(|app| Extension::new(app, "alpha").unwrap());
    let failing = hold(cx, &ext);
    let other = hold(cx, &ext);
    let next = hold(cx, &ext);
    let following = hold(cx, &ext);
    cx.run_until_parked();

    assert!(
        failing
            .finish
            .send(JobResult::Failed(
                std::io::Error::other("fixture failure").into()
            ))
            .is_ok()
    );
    let handle = failing.job.handle();
    handle.cancel();
    cx.run_until_parked();
    assert!(matches!(
        failing.job.result().now_or_never(),
        Some(JobResult::Failed(_))
    ));
    assert_eq!(state_of(cx, handle.id()), JobState::Failed);
    assert_eq!(state(cx, &next.job), JobState::Running);
    handle.cancel();
    cx.run_until_parked();
    assert_eq!(state_of(cx, handle.id()), JobState::Failed);
    assert_eq!(state(cx, &following.job), JobState::Queued);

    for remaining in [other, next, following] {
        assert!(remaining.finish.send(JobResult::Ok(())).is_ok());
    }
    cx.run_until_parked();
}

#[gpui::test]
fn progress_is_normalized_latest_and_ignored_after_completion(cx: &mut TestAppContext) {
    let ext = cx.update(|app| Extension::new(app, "alpha").unwrap());
    let (reporter, mut context) = oneshot::channel();
    let (finish, done) = oneshot::channel();
    let job = start(cx, &ext, move |context| async move {
        assert!(reporter.send(context).is_ok());
        done.await.unwrap();
        JobResult::Ok(())
    });
    cx.run_until_parked();
    let context = context.try_recv().unwrap().unwrap();
    let progress = || {
        cx.read(|app| {
            background_jobs_snapshot(app)
                .into_iter()
                .find(|row| row.id == job.id())
                .unwrap()
                .progress
        })
    };
    let flush = || {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
    };
    assert_eq!(progress(), Progress::Indeterminate);
    let cases = [
        (
            (25., 10.),
            Progress::Determinate {
                completed: 10.,
                total: 10.,
            },
        ),
        (
            (-3., 10.),
            Progress::Determinate {
                completed: 0.,
                total: 10.,
            },
        ),
        ((1., 0.), Progress::Indeterminate),
        ((1., -1.), Progress::Indeterminate),
        ((1., f64::NAN), Progress::Indeterminate),
        ((1., f64::INFINITY), Progress::Indeterminate),
    ];
    for ((completed, total), expected) in cases {
        context.progress(Progress::Determinate { completed, total });
        flush();
        assert_eq!(progress(), expected, "progress input {completed}/{total}");
    }

    context.progress(Progress::Determinate {
        completed: 2.,
        total: 10.,
    });
    flush();
    context.progress(Progress::Indeterminate);
    flush();
    assert_eq!(progress(), Progress::Indeterminate);

    context.progress(Progress::Determinate {
        completed: 2.,
        total: 10.,
    });
    context.progress(Progress::Determinate {
        completed: 7.,
        total: 10.,
    });
    flush();
    assert_eq!(
        progress(),
        Progress::Determinate {
            completed: 7.,
            total: 10.
        }
    );

    finish.send(()).unwrap();
    cx.run_until_parked();
    let terminal_progress = progress();
    context.progress(Progress::Determinate {
        completed: 1.,
        total: 99.,
    });
    flush();
    assert_eq!(state(cx, &job), JobState::Succeeded);
    assert_eq!(progress(), terminal_progress);
}

const CALLBACK_TIMEOUT: Duration = Duration::from_secs(5);

struct SchedulerSubscriber<F> {
    span: &'static str,
    callback: F,
}

impl<F: Fn() + Send + Sync + 'static> tracing::Subscriber for SchedulerSubscriber<F> {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.is_span() && metadata.name() == self.span
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        (self.callback)();
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, _: &tracing::Event<'_>) {}
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

fn with_scheduler_callback<T>(
    span: &'static str,
    callback: impl Fn() + Send + Sync + 'static,
    operation: impl FnOnce() -> T,
) -> T {
    // Install yard_test's global router before using a scoped subscriber.
    // Otherwise another test can first register the span on a thread with
    // no subscriber and cache Interest::never for the callback's callsite.
    yard_test::capture_trace(|_| {});
    tracing::subscriber::with_default(SchedulerSubscriber { span, callback }, operation)
}

fn cancel_with_callback(
    handle: JobHandle,
    callback: impl Fn() + Send + Sync + 'static,
) -> std::sync::mpsc::Receiver<()> {
    let (finished, completion) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        with_scheduler_callback("job-cancel", callback, || handle.cancel());
        let _ = finished.send(());
    });
    completion
}

#[gpui::test]
fn logging_a_submission_can_reenter_the_scheduler(cx: &mut TestAppContext) {
    let ext = cx.update(|app| Extension::new(app, "alpha").unwrap());
    let first = hold(cx, &ext);
    cx.run_until_parked();
    let handle = first.job.handle();
    let (checked, check) = std::sync::mpsc::channel();
    let second = with_scheduler_callback(
        "job-submit",
        move || {
            // A separate thread lets the callback time out and return
            // even if the submitting thread holds the schedule lock.
            let handle = handle.clone();
            let (finished, completion) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                handle.cancel();
                let _ = finished.send(());
            });
            let _ = checked.send(completion.recv_timeout(CALLBACK_TIMEOUT));
        },
        || hold(cx, &ext),
    );
    check
        .try_recv()
        .unwrap()
        .expect("submission callback waited on the scheduler lock");
    cx.run_until_parked();
    assert_eq!(state(cx, &first.job), JobState::Cancelling);
    for job in [first, second] {
        assert!(job.finish.send(JobResult::Cancelled).is_ok());
    }
    cx.run_until_parked();
}

#[gpui::test]
fn logging_a_cancel_can_reenter_the_scheduler(cx: &mut TestAppContext) {
    let ext = cx.update(|app| Extension::new(app, "alpha").unwrap());
    let first = hold(cx, &ext);
    let second = hold(cx, &ext);
    cx.run_until_parked();
    let nested = second.job.handle();
    let done = cancel_with_callback(first.job.handle(), move || nested.cancel());
    // A synchronous mutex deadlock cannot advance GPUI's fake clock. Bound
    // the worker-thread handshake so a deadlock fails this test.
    done.recv_timeout(CALLBACK_TIMEOUT)
        .expect("reentrant cancel deadlocked");
    cx.run_until_parked();
    assert_eq!(state(cx, &first.job), JobState::Cancelling);
    assert_eq!(state(cx, &second.job), JobState::Cancelling);
    for job in [first, second] {
        assert!(job.finish.send(JobResult::Cancelled).is_ok());
    }
    cx.run_until_parked();
}

#[gpui::test]
fn completion_overlaps_the_first_cancel_callback(cx: &mut TestAppContext) {
    let ext = cx.update(|app| Extension::new(app, "alpha").unwrap());
    let racing = hold(cx, &ext);
    let other = hold(cx, &ext);
    let next = hold(cx, &ext);
    let following = hold(cx, &ext);
    cx.run_until_parked();

    let (entered, callback_entered) = std::sync::mpsc::channel();
    let (resume, callback_resume) = std::sync::mpsc::channel();
    let callback_resume = std::sync::Mutex::new(callback_resume);
    let (exited, callback_exited) = std::sync::mpsc::channel();
    let handle = racing.job.handle();
    let done = cancel_with_callback(handle.clone(), move || {
        let _ = entered.send(());
        let resumed = callback_resume
            .lock()
            .unwrap()
            .recv_timeout(CALLBACK_TIMEOUT)
            .is_ok();
        let _ = exited.send(resumed);
    });

    callback_entered
        .recv_timeout(CALLBACK_TIMEOUT)
        .expect("first cancel did not reach its tracing callback");
    assert!(racing.finish.send(JobResult::Ok(())).is_ok());
    cx.run_until_parked();
    assert_eq!(state_of(cx, handle.id()), JobState::Succeeded);
    assert!(
        resume.send(()).is_ok(),
        "completion waited for the cancel callback"
    );
    assert!(callback_exited.recv_timeout(CALLBACK_TIMEOUT).unwrap());
    done.recv_timeout(CALLBACK_TIMEOUT).unwrap();
    assert_eq!(state_of(cx, handle.id()), JobState::Succeeded);
    assert!(matches!(
        racing.job.result().now_or_never(),
        Some(JobResult::Ok(()))
    ));
    assert_eq!(state(cx, &next.job), JobState::Running);
    assert_eq!(state(cx, &following.job), JobState::Queued);

    for job in [other, next, following] {
        assert!(job.finish.send(JobResult::Ok(())).is_ok());
    }
    cx.run_until_parked();
}

#[gpui::test]
fn dropping_a_job_without_taking_its_result_keeps_the_job_running(cx: &mut TestAppContext) {
    let ext = cx.update(|app| Extension::new(app, "alpha").unwrap());
    let held = hold(cx, &ext);
    let handle = held.job.handle();
    drop(held.job);
    cx.run_until_parked();
    assert_eq!(state_of(cx, handle.id()), JobState::Running);
    assert!(held.finish.send(JobResult::Ok(())).is_ok());
    cx.run_until_parked();
    assert_eq!(state_of(cx, handle.id()), JobState::Succeeded);
}

struct FactoryCapture {
    executor: gpui::BackgroundExecutor,
    dropped: std::sync::mpsc::Sender<(std::thread::ThreadId, bool)>,
}

impl Drop for FactoryCapture {
    fn drop(&mut self) {
        let _ = self
            .dropped
            .send((std::thread::current().id(), self.executor.is_main_thread()));
        panic!("PRIVATE_FACTORY_CAPTURE_DROP_48cc");
    }
}

#[gpui::test]
fn queued_and_refused_factories_are_disposed_in_the_background(cx: &mut TestAppContext) {
    let ext = cx.update(|app| Extension::new(app, "alpha").unwrap());
    let running = [hold(cx, &ext), hold(cx, &ext)];
    let mut waiting: Vec<_> = (0..31).map(|_| hold(cx, &ext)).collect();
    let (invocations, called) = std::sync::mpsc::channel();
    let (dropped, disposal) = std::sync::mpsc::channel();
    let factory = || {
        let probe = FactoryCapture {
            executor: cx.executor(),
            dropped: dropped.clone(),
        };
        let invocations = invocations.clone();
        move |_| {
            let _ = invocations.send(());
            async move {
                drop(probe);
                JobResult::Ok(())
            }
        }
    };
    let queued = start(cx, &ext, factory());
    let queued_id = queued.id();
    let refused =
        cx.update(|app| ext.start_job(app, JobSpec::new("refused-capture", "Test job"), factory()));
    assert!(matches!(refused, Err(JobError::QueueFull)));
    assert!(matches!(
        disposal.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));
    cx.run_until_parked();
    // GPUI's deterministic executors share an OS thread and distinguish the
    // UI from background work with is_main_thread().
    let caller = (std::thread::current().id(), cx.executor().is_main_thread());
    assert!(caller.1);
    assert_ne!(disposal.try_recv().unwrap(), caller);
    queued.cancel();
    assert!(matches!(
        disposal.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));
    cx.run_until_parked();
    assert_ne!(disposal.try_recv().unwrap(), caller);
    assert!(called.try_recv().is_err());
    assert_eq!(state_of(cx, queued_id), JobState::Cancelled);
    assert!(matches!(
        queued.result().now_or_never(),
        Some(JobResult::Cancelled)
    ));

    for job in waiting.drain(..) {
        job.job.cancel();
    }
    cx.run_until_parked();
    for job in running {
        assert!(job.finish.send(JobResult::Ok(())).is_ok());
    }
    cx.run_until_parked();
}
