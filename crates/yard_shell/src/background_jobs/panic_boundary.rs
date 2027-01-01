use crate::JobResult;
use std::{
    cell::Cell,
    future::Future,
    panic::{self, AssertUnwindSafe},
    pin::Pin,
    sync::Once,
    task::{Context, Poll},
};

thread_local! {
    static IN_JOB: Cell<bool> = const { Cell::new(false) };
}

/// Whether a background job catches panics on this thread.
pub fn in_background_job() -> bool {
    IN_JOB.get()
}

pub(super) fn install_hook() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            if !in_background_job() {
                previous(info);
            }
        }));
    });
}

pub(super) fn catch<T>(run: impl FnOnce() -> T) -> Result<T, ()> {
    IN_JOB.with(|active| {
        let previous = active.replace(true);
        let result = panic::catch_unwind(AssertUnwindSafe(run)).map_err(|payload| {
            if let Err(payload) = panic::catch_unwind(AssertUnwindSafe(|| drop(payload))) {
                // A panic payload can have a panicking destructor of its own.
                std::mem::forget(payload);
            }
        });
        active.set(previous);
        result
    })
}

pub(super) struct JobFuture<F>(Option<Pin<Box<F>>>);

impl<F> JobFuture<F> {
    pub(super) fn new(future: F) -> Self {
        Self(Some(Box::pin(future)))
    }
}

impl<T, F: Future<Output = JobResult<T>>> Future for JobFuture<F> {
    type Output = JobResult<T>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let future = self.0.as_mut().expect("job polled after completion");
        let result = match catch(|| future.as_mut().poll(cx)) {
            Ok(Poll::Pending) => return Poll::Pending,
            Ok(Poll::Ready(result)) => result,
            Err(()) => JobResult::Panicked,
        };
        // Dispose of the future outside the poll's unwind so that even a future
        // whose poll and destructor both panic gets one terminal outcome.
        let future = self.0.take();
        if catch(|| drop(future)).is_err() {
            // A panicking destructor inside a job is absorbed.
            catch(|| drop(result)).ok();
            return Poll::Ready(JobResult::Panicked);
        }
        Poll::Ready(result)
    }
}

impl<F> Drop for JobFuture<F> {
    fn drop(&mut self) {
        if let Some(future) = self.0.take() {
            // A panicking destructor inside a job is absorbed.
            catch(|| drop(future)).ok();
        }
    }
}
