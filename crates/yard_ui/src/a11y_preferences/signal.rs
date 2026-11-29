use std::{
    future::poll_fn,
    sync::{Arc, Mutex},
    task::{Poll, Waker},
};

/// Coalesces native notifications and wakes the app-thread reader.
#[derive(Clone, Default)]
pub(super) struct Signal(Arc<Mutex<(bool, Option<Waker>)>>);

impl Signal {
    pub fn notify(&self) {
        let mut state = self.0.lock().expect("accessibility signal");
        state.0 = true;
        let waker = state.1.take();
        drop(state);
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub async fn next(&self) {
        poll_fn(|cx| {
            let mut state = self.0.lock().expect("accessibility signal");
            if std::mem::take(&mut state.0) {
                Poll::Ready(())
            } else {
                state.1 = Some(cx.waker().clone());
                Poll::Pending
            }
        })
        .await
    }
}
