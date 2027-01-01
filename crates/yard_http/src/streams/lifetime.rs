use crate::HttpClient;
use futures::{
    channel::oneshot,
    future::{BoxFuture, FutureExt as _, Shared, join_all},
};
use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex},
};
use tracing::instrument::WithSubscriber as _;

type Signal = Shared<BoxFuture<'static, ()>>;

/// The cancellation boundary for streams owned by an application or window.
#[doc(hidden)]
#[derive(Clone)]
pub struct StreamScope(Arc<Scope>);

struct Scope {
    cancelled: Signal,
    state: Mutex<State>,
}

struct State {
    cancel: Option<oneshot::Sender<()>>,
    next_id: u64,
    active: HashMap<u64, Signal>,
}

impl Default for StreamScope {
    fn default() -> Self {
        let (cancel, cancelled) = oneshot::channel();
        Self(Arc::new(Scope {
            cancelled: cancelled.map(|_| ()).boxed().shared(),
            state: Mutex::new(State {
                cancel: Some(cancel),
                next_id: 0,
                active: HashMap::new(),
            }),
        }))
    }
}

impl StreamScope {
    /// Signals cancellation synchronously and returns a future for transport teardown.
    pub fn cancel(&self) -> impl Future<Output = ()> + use<> {
        let mut state = self.0.state.lock().unwrap();
        if let Some(cancel) = state.cancel.take() {
            // Fails only when the stream scope task has exited.
            cancel.send(()).ok();
        }
        let active = state.active.values().cloned().collect::<Vec<_>>();
        async move {
            join_all(active).await;
        }
    }

    fn register(&self) -> Result<Registration, ()> {
        let mut state = self.0.state.lock().unwrap();
        if state.cancel.is_none() {
            return Err(());
        }
        let id = state.next_id;
        state.next_id += 1;
        let (done, finished) = oneshot::channel();
        state
            .active
            .insert(id, finished.map(|_| ()).boxed().shared());
        Ok(Registration {
            scope: self.clone(),
            id,
            _done: done,
        })
    }
}

struct Registration {
    scope: StreamScope,
    id: u64,
    _done: oneshot::Sender<()>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.scope.0.state.lock().unwrap().active.remove(&self.id);
    }
}

pub(super) struct StreamLifetime {
    app: Option<Registration>,
    window: Option<Registration>,
}

impl StreamLifetime {
    pub(super) fn is_scoped(&self) -> bool {
        self.app.is_some() || self.window.is_some()
    }

    pub(super) async fn cancelled(&self) {
        async fn signal(registration: &Option<Registration>) {
            if let Some(registration) = registration {
                registration.scope.0.cancelled.clone().await;
            } else {
                std::future::pending::<()>().await;
            }
        }
        let app = std::pin::pin!(signal(&self.app));
        let window = std::pin::pin!(signal(&self.window));
        futures::future::select(app, window).await;
    }
}

impl HttpClient {
    /// Installs the app scope on the shared transport and all its caller handles.
    #[doc(hidden)]
    pub fn app_stream_scope(&self) -> StreamScope {
        self.stream_context()
            .map(|context| {
                context
                    .get_or_init(|| Arc::new(StreamScope::default()))
                    .downcast_ref::<StreamScope>()
                    .expect("the HTTP stream context stores a scope")
                    .clone()
            })
            .unwrap_or_default()
    }

    /// Scopes this caller's streams without changing its transport or finite requests.
    #[doc(hidden)]
    pub fn with_stream_scope(mut self, scope: StreamScope) -> Self {
        self.stream_owner = Some(Arc::new(scope));
        self
    }

    pub(super) fn stream_lifetime(&self) -> Result<StreamLifetime, ()> {
        let app = self
            .stream_context()
            .and_then(|context| context.get())
            .and_then(|scope| scope.downcast_ref::<StreamScope>())
            .map(StreamScope::register)
            .transpose()?;
        let window = self
            .stream_owner
            .as_ref()
            .and_then(|scope| scope.downcast_ref::<StreamScope>())
            .map(StreamScope::register)
            .transpose()?;
        Ok(StreamLifetime { app, window })
    }
}

// The HTTP runtime must be able to cancel an in-progress open even if its
// caller's executor has stopped polling. Dropping the caller still aborts it.
pub(super) async fn run_open<F: Future + Send + 'static>(scoped: bool, open: F) -> F::Output
where
    F::Output: Send + 'static,
{
    if !scoped {
        return open.await;
    }

    struct AbortOnDrop(tokio::task::AbortHandle);

    impl Drop for AbortOnDrop {
        fn drop(&mut self) {
            self.0.abort();
        }
    }

    let task = reqwest_client::runtime().spawn(open.with_current_subscriber());
    let _abort = AbortOnDrop(task.abort_handle());
    match task.await {
        Ok(output) => output,
        Err(error) => std::panic::resume_unwind(error.into_panic()),
    }
}
