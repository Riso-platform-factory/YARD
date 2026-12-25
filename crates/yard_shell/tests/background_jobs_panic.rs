use futures::{FutureExt, channel::oneshot};
use gpui::TestAppContext;
use std::{
    future::{Future, poll_fn},
    panic::{catch_unwind, panic_any, set_hook, take_hook},
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};
use tracing::Level;
use yard_shell::{
    Extension, Job, JobContext, JobResult, JobSpec, JobState, background_jobs_snapshot,
};
use yard_test::{Trace, capture_logs_on_all_threads};

yard_test::install_before_main!();

const FACTORY_PANIC: &str = "PRIVATE_FACTORY_PANIC_7fc2";
const POLL_PANIC: &str = "PRIVATE_POLL_PANIC_8ee3";
const DROP_PANIC: &str = "PRIVATE_DROP_PANIC_6a12";
const PAYLOAD_DROP: &str = "PRIVATE_PANIC_PAYLOAD_DROP_98c1";
const OTHER_PANIC: &str = "unrelated fixture panic";
const TITLE: &str = "PRIVATE_PANIC_JOB_TITLE_975f";

struct PanicsOnDrop {
    poll_panics: bool,
}

impl Future for PanicsOnDrop {
    type Output = JobResult<()>;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        assert!(!self.poll_panics, "{POLL_PANIC}");
        Poll::Ready(JobResult::Ok(()))
    }
}

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        panic!("{DROP_PANIC}");
    }
}

struct PanickingPayload(std::sync::mpsc::Sender<()>);

impl Drop for PanickingPayload {
    fn drop(&mut self) {
        let _ = self.0.send(());
        panic!("{PAYLOAD_DROP}");
    }
}

fn held(cx: &TestAppContext, ext: &Extension) -> (Job<()>, oneshot::Sender<()>) {
    let (release, gate) = oneshot::channel();
    let job = cx.update(|app| {
        ext.start_job(app, JobSpec::new("held-panic-slot", TITLE), |_| async {
            gate.await.unwrap();
            JobResult::Ok(())
        })
        .unwrap()
    });
    (job, release)
}

fn installed_hook_address() -> *const () {
    // This binary owns the hook and GPUI's executor is parked at these samples.
    let hook = take_hook();
    let address = std::ptr::from_ref(&*hook).cast::<()>();
    set_hook(hook);
    address
}

fn check_panicking_job<F: Future<Output = JobResult<()>> + Send + 'static>(
    cx: &TestAppContext,
    ext: &Extension,
    trace: &Trace,
    operation: &'static str,
    factory: impl FnOnce(JobContext) -> F + Send + 'static,
) {
    let (other, release_other) = held(cx, ext);
    let job = cx.update(|app| {
        ext.start_job(app, JobSpec::new(operation, TITLE), factory)
            .unwrap()
    });
    let (next, release_next) = held(cx, ext);
    let (following, release_following) = held(cx, ext);

    cx.run_until_parked();
    let id = job.id();
    assert!(matches!(
        job.result().now_or_never(),
        Some(JobResult::Panicked)
    ));
    let rows = cx.read(background_jobs_snapshot);
    for (id, expected) in [
        (id, JobState::Failed),
        (other.id(), JobState::Running),
        (next.id(), JobState::Running),
        (following.id(), JobState::Queued),
    ] {
        let states: Vec<_> = rows
            .iter()
            .filter(|row| row.id == id)
            .map(|row| row.state)
            .collect();
        assert_eq!(states, [expected]);
    }

    let id = id.to_string();
    let run = trace
        .groups()
        .into_iter()
        .find(|group| group.name == "job-run" && group.fields.get("job") == Some(&id))
        .expect("panic run group");
    let lines = trace.lines_in(&run);
    let errors: Vec<_> = lines
        .iter()
        .filter(|line| line.level == Level::ERROR)
        .collect();
    assert_eq!(errors.len(), 1, "{lines:#?}");
    assert_eq!(errors[0].fields["reason"], "panicked");
    let terminal: Vec<_> = lines
        .iter()
        .filter(|line| line.fields.contains_key("result"))
        .collect();
    assert_eq!(terminal.len(), 1, "{lines:#?}");
    assert_eq!(terminal[0].level, Level::DEBUG);
    assert_eq!(terminal[0].fields["result"], "panicked");

    for release in [release_other, release_next, release_following] {
        release.send(()).unwrap();
    }
    cx.run_until_parked();
}

// The sole test in this integration binary owns the process-wide hook.
#[gpui::test]
fn job_panics_are_sanitized_and_the_global_hook_still_handles_unrelated_panics(
    cx: &mut TestAppContext,
) {
    let previous = take_hook();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let hook_calls = calls.clone();
    set_hook(Box::new(move |info| {
        let payload = info.payload().downcast_ref::<&str>().copied();
        hook_calls
            .lock()
            .unwrap()
            .push((std::thread::current().id(), payload));
        if payload != Some(OTHER_PANIC) {
            log::error!("{info}");
        }
        previous(info);
    }));

    let original = installed_hook_address();
    let ext = cx.update(|app| Extension::new(app, "alpha").unwrap());
    let (warmup, release) = held(cx, &ext);
    let installed = installed_hook_address();
    assert_ne!(
        installed, original,
        "job hook was not installed before the runner"
    );
    release.send(()).unwrap();
    cx.run_until_parked();
    assert!(matches!(
        warmup.result().now_or_never(),
        Some(JobResult::Ok(()))
    ));

    capture_logs_on_all_threads(|trace| {
        let (thread, unrelated_thread) = std::sync::mpsc::channel();
        check_panicking_job(
            cx,
            &ext,
            trace,
            "panic-factory",
            move |_| -> std::future::Ready<JobResult<()>> {
                // The factory cannot leave its guarded call before the other
                // thread has finished invoking the chained hook.
                let id = std::thread::spawn(|| {
                    assert!(catch_unwind(|| panic!("unrelated fixture panic")).is_err());
                    std::thread::current().id()
                })
                .join()
                .unwrap();
                thread.send(id).unwrap();
                panic!("{FACTORY_PANIC}");
            },
        );
        let unrelated_thread = unrelated_thread.try_recv().unwrap();

        check_panicking_job(cx, &ext, trace, "panic-poll", |_| {
            poll_fn(|_| -> Poll<JobResult<()>> { panic!("{POLL_PANIC}") })
        });
        check_panicking_job(cx, &ext, trace, "panic-drop", |_| PanicsOnDrop {
            poll_panics: false,
        });
        check_panicking_job(cx, &ext, trace, "panic-poll-and-drop", |_| PanicsOnDrop {
            poll_panics: true,
        });
        let (dropped, payload_dropped) = std::sync::mpsc::channel();
        check_panicking_job(
            cx,
            &ext,
            trace,
            "panic-payload-drop",
            move |_| -> std::future::Ready<JobResult<()>> {
                panic_any(PanickingPayload(dropped));
            },
        );
        payload_dropped
            .try_recv()
            .expect("the original panic payload was not disposed");
        assert_eq!(
            *calls.lock().unwrap(),
            [(unrelated_thread, Some(OTHER_PANIC))]
        );

        let diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.level == log::Level::Error)
            .collect();
        assert_eq!(diagnostics.len(), 5, "{diagnostics:#?}");
        assert_eq!(
            trace
                .lines()
                .iter()
                .filter(|line| line.level == Level::ERROR)
                .count(),
            5
        );
        let logs = format!(
            "{:?} {:?} {:?}",
            trace.groups(),
            trace.lines(),
            trace.records()
        );
        for secret in [TITLE, FACTORY_PANIC, POLL_PANIC, DROP_PANIC, PAYLOAD_DROP] {
            assert!(!logs.contains(secret), "logs leaked {secret:?}: {logs}");
        }
    });
    assert_eq!(installed_hook_address(), installed, "job hook was replaced");
}
