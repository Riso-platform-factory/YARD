#[cfg(any(test, feature = "test-support"))]
mod fake;

use super::{Installed, Service, Status};
use crate::Extension;
use futures::channel::oneshot;
use gpui::{ActivityGuard, App, SharedString, Task};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fmt,
    pin::Pin,
    rc::{Rc, Weak},
    sync::{Arc, Mutex, Weak as SyncWeak},
    task::{Context, Poll, ready},
};
use tracing::{Instrument as _, Span};

#[cfg(any(test, feature = "test-support"))]
pub(super) use fake::FakeKeepAwake;
#[cfg(any(test, feature = "test-support"))]
pub use fake::{FakeKeepAwakeAssertion, FakeKeepAwakeMode, PendingKeepAwake};

const MAX_REASON_BYTES: usize = 256;

/// Why the extension could not keep the computer awake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeepAwakeError {
    InvalidReason,
    Unavailable,
}

impl fmt::Display for KeepAwakeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidReason => "invalid keep-awake reason",
            Self::Unavailable => "keep-awake is unavailable",
        })
    }
}

impl std::error::Error for KeepAwakeError {}

/// Keeps the computer from idle sleep until this token is dropped or the app quits.
#[must_use = "idle sleep is prevented only while the token is held"]
pub struct KeepAwake {
    service: Weak<Service>,
    id: u64,
    request: Arc<Request>,
}

impl fmt::Debug for KeepAwake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeepAwake").finish_non_exhaustive()
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        if let Some(service) = self.service.upgrade() {
            service.keep_awake.open.borrow_mut().remove(&self.id);
        }
        self.request.close();
    }
}

#[derive(Default)]
pub(super) struct Requests {
    next_id: Cell<u64>,
    open: RefCell<BTreeMap<u64, Arc<Request>>>,
}

impl Requests {
    pub(super) fn release_all(&self) {
        for (_, request) in self.open.take() {
            request.close();
        }
    }
}

impl Drop for Requests {
    fn drop(&mut self) {
        self.release_all();
    }
}

#[derive(Clone, Copy)]
pub(super) enum Failure {
    InvalidReason,
    Unavailable,
    #[cfg(any(test, feature = "test-support"))]
    Refused,
}

impl Failure {
    fn result(self) -> &'static str {
        match self {
            Self::InvalidReason => "invalid",
            Self::Unavailable => "unavailable",
            #[cfg(any(test, feature = "test-support"))]
            Self::Refused => "refused",
        }
    }

    fn public_error(self) -> KeepAwakeError {
        match self {
            Self::InvalidReason => KeepAwakeError::InvalidReason,
            Self::Unavailable => KeepAwakeError::Unavailable,
            #[cfg(any(test, feature = "test-support"))]
            Self::Refused => KeepAwakeError::Unavailable,
        }
    }
}

struct Assertion {
    extension: SharedString,
    guard: Option<ActivityGuard>,
}

impl Drop for Assertion {
    fn drop(&mut self) {
        let _group = tracing::info_span!(
            "system-keep-awake-release",
            extension = self.extension.as_ref()
        )
        .entered();
        // TODO(system-events-portal-release): Await the Linux portal close when GPUI exposes it.
        // https://github.com/Riso-platform-factory/YARD/issues/74
        // TODO(system-events-gpui-release-log): Redact release errors when GPUI returns them to callers.
        // https://github.com/Riso-platform-factory/YARD/issues/73
        drop(self.guard.take());
    }
}

enum State {
    Pending(oneshot::Sender<Result<(), Failure>>),
    Held(Assertion),
    Closed,
}

struct Request(Mutex<State>);

impl Request {
    fn complete(&self, result: Result<Assertion, Failure>) {
        let mut state = self.0.lock().unwrap();
        if !matches!(*state, State::Pending(_)) {
            return;
        }
        let (next, result) = match result {
            Ok(assertion) => (State::Held(assertion), Ok(())),
            Err(failure) => (State::Closed, Err(failure)),
        };
        let previous = std::mem::replace(&mut *state, next);
        drop(state);
        if let State::Pending(sender) = previous {
            // Fails only when the caller stopped waiting.
            sender.send(result).ok();
        }
    }

    fn close(&self) {
        let previous = std::mem::replace(&mut *self.0.lock().unwrap(), State::Closed);
        if let State::Held(assertion) = previous {
            drop(assertion);
        }
    }

    fn is_held(&self) -> bool {
        matches!(*self.0.lock().unwrap(), State::Held(_))
    }
}

/// Lets the backend finish even after the caller has dropped its task or the app has quit.
pub(super) struct Completion {
    request: Option<SyncWeak<Request>>,
    extension: SharedString,
}

impl Completion {
    pub(super) fn finish(mut self, result: Result<ActivityGuard, Failure>) {
        let result = result.map(|guard| Assertion {
            extension: self.extension.clone(),
            guard: Some(guard),
        });
        if let Some(request) = self.take_request() {
            request.complete(result);
        }
    }

    fn take_request(&mut self) -> Option<Arc<Request>> {
        self.request.take().and_then(|request| request.upgrade())
    }
}

impl Drop for Completion {
    fn drop(&mut self) {
        if let Some(request) = self.take_request() {
            request.complete(Err(Failure::Unavailable));
        }
    }
}

struct RequestTrace(Option<Span>);

impl RequestTrace {
    fn finish(&mut self, result: &'static str) {
        if let Some(span) = self.0.take() {
            span.in_scope(|| tracing::debug!(result));
        }
    }
}

impl Drop for RequestTrace {
    fn drop(&mut self) {
        self.finish("cancelled");
    }
}

/// An in-flight idle-sleep inhibitor request. Dropping it cancels delivery.
#[must_use = "the request must be awaited to receive the keep-awake token"]
pub struct KeepAwakeRequest {
    task: Task<Result<KeepAwake, Failure>>,
    trace: RequestTrace,
}

impl KeepAwakeRequest {
    fn rejected(failure: Failure) -> Self {
        tracing::debug!(result = failure.result());
        Self {
            task: Task::ready(Err(failure)),
            trace: RequestTrace(None),
        }
    }

    /// Returns whether the request can be polled to completion.
    pub fn is_ready(&self) -> bool {
        self.task.is_ready()
    }
}

impl Future for KeepAwakeRequest {
    type Output = Result<KeepAwake, KeepAwakeError>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let result = ready!(Pin::new(&mut this.task).poll(cx));
        // Quit can release a grant while it is buffered in the task. Check again at delivery.
        let result = match result {
            Ok(token) if !token.request.is_held() => Err(Failure::Unavailable),
            result => result,
        };
        this.trace.finish(
            result
                .as_ref()
                .map_or_else(|failure| failure.result(), |_| "held"),
        );
        Poll::Ready(result.map_err(Failure::public_error))
    }
}

impl Extension {
    /// Requests an idle-sleep inhibitor using a short, user-facing reason.
    /// The reason must contain text, contain no control characters, and fit in 256 bytes.
    pub fn prevent_idle_sleep(
        &self,
        reason: impl Into<SharedString>,
        cx: &App,
    ) -> KeepAwakeRequest {
        let span = tracing::info_span!("system-keep-awake-request", extension = self.name.as_str());
        let _entered = span.enter();
        let service = cx.try_global::<Installed>().map(|installed| &installed.0);
        if service.is_some_and(|service| service.status.get() == Status::Stopped) {
            return KeepAwakeRequest::rejected(Failure::Unavailable);
        }
        let reason = reason.into();
        if reason.len() > MAX_REASON_BYTES
            || reason.trim().is_empty()
            || reason.chars().any(char::is_control)
        {
            return KeepAwakeRequest::rejected(Failure::InvalidReason);
        }
        let Some((service, backend)) =
            service.and_then(|service| Some((service, service.backend.get()?)))
        else {
            return KeepAwakeRequest::rejected(Failure::Unavailable);
        };

        let (sender, receiver) = oneshot::channel();
        let request = Arc::new(Request(Mutex::new(State::Pending(sender))));
        let id = service.keep_awake.next_id.get();
        service.keep_awake.next_id.set(id + 1);
        service
            .keep_awake
            .open
            .borrow_mut()
            .insert(id, request.clone());
        let completion = Completion {
            request: Some(Arc::downgrade(&request)),
            extension: self.name.clone().into(),
        };
        let token = KeepAwake {
            service: Rc::downgrade(service),
            id,
            request,
        };
        backend.request_keep_awake(reason, completion, &span, cx);

        let task = cx.foreground_executor().spawn(
            async move {
                receiver.await.unwrap_or(Err(Failure::Unavailable))?;
                Ok(token)
            }
            .instrument(span.clone()),
        );
        KeepAwakeRequest {
            task,
            trace: RequestTrace(Some(span.clone())),
        }
    }
}
