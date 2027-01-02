use super::{
    Diagnostics, DockTaskbarFailure, DockTaskbarResult, DockTaskbarUnavailable, Native, Service,
    Work,
};
use DockTaskbarResult::{AlreadyOwned, Failed, Submitted, Unavailable};
use DockTaskbarUnavailable::{NoBackend, NoSurface, ShuttingDown};
use futures::channel::{mpsc, oneshot};
use gpui::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Entity, Subscription, Task, Window, WindowId,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    fmt,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use tracing::{Instrument as _, Span};

pub const DOCK_ATTENTION_TIMEOUT: Duration = Duration::from_secs(15);

/// Identifies an attention request made by this extension.
#[derive(Clone, PartialEq, Eq)]
pub struct DockAttentionRequest {
    extension: String,
    generation: u64,
}

impl fmt::Debug for DockAttentionRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DockAttentionRequest { .. }")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DockAttentionResult {
    Requested(DockAttentionRequest),
    AlreadyActive,
    AlreadyOwned,
    Unavailable(DockTaskbarUnavailable),
    Failed(DockTaskbarFailure),
}

impl DockAttentionResult {
    fn from_backend_refusal(result: DockTaskbarResult) -> Self {
        match result {
            AlreadyOwned => Self::AlreadyOwned,
            Unavailable(reason) => Self::Unavailable(reason),
            Failed(failure) => Self::Failed(failure),
            DockTaskbarResult::InvalidProgress => Self::Failed(DockTaskbarFailure::Attention),
            Submitted => unreachable!("attention refusal must carry a reason"),
        }
    }

    fn report(&self, diagnostics: &Diagnostics) {
        match self {
            Self::Requested(_) => diagnostics.report(Submitted, "submitted"),
            Self::AlreadyActive => {
                tracing::info!(reason = "already-active", "dock attention request refused");
                tracing::debug!(result = "already-active", "dock taskbar operation finished");
            }
            Self::AlreadyOwned => diagnostics.report(AlreadyOwned, "submitted"),
            Self::Unavailable(reason) => diagnostics.report(Unavailable(*reason), "submitted"),
            Self::Failed(failure) => diagnostics.report(Failed(*failure), "submitted"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    Application,
    Window,
}

#[derive(Clone, Copy)]
enum End {
    Activated,
    Closed,
    Expired,
    Cancelled,
    Failed,
}

struct Current {
    token: DockAttentionRequest,
    window: AnyWindowHandle,
    scope: Scope,
    end: Option<End>,
    timeout: Option<Task<()>>,
    submitted: bool,
    activation_watch: Option<Task<()>>,
    retry: Option<Task<()>>,
}

struct Observer;

pub(super) struct Attention {
    native: Native,
    observer: Entity<Observer>,
    subscriptions: RefCell<HashMap<WindowId, Subscription>>,
    current: RefCell<Option<Current>>,
}

impl Attention {
    pub(super) fn new(cx: &mut App, native: Native) -> Rc<Self> {
        Rc::new(Self {
            native,
            observer: cx.new(|_| Observer),
            subscriptions: RefCell::default(),
            current: RefCell::default(),
        })
    }

    pub(super) fn install(cx: &mut App) {
        cx.observe_new::<crate::Shell>(|_, window, cx| {
            if let Some(window) = window {
                Self::observe(window, cx);
                if window.is_window_active() {
                    Self::end(window.window_handle().window_id(), End::Activated, cx);
                }
            }
        })
        .detach();
        cx.on_window_closed(|cx, id| {
            if let Some(installed) = installed(cx) {
                installed.attention.subscriptions.borrow_mut().remove(&id);
            }
            Self::end(id, End::Closed, cx);
        })
        .detach();
        cx.defer(Self::observe_open_windows);
    }

    fn observe_open_windows(cx: &mut App) {
        let Some(installed) = installed(cx) else {
            return;
        };
        let attention = installed.attention.clone();
        for handle in cx.windows() {
            if !attention
                .subscriptions
                .borrow()
                .contains_key(&handle.window_id())
            {
                // Fails only when the window has gone.
                handle
                    .update(cx, |_, window, cx| Self::observe(window, cx))
                    .ok();
            }
        }
    }

    fn observe(window: &mut Window, cx: &mut App) {
        let Some(installed) = installed(cx) else {
            return;
        };
        let attention = installed.attention.clone();
        let id = window.window_handle().window_id();
        attention
            .subscriptions
            .borrow_mut()
            .entry(id)
            .or_insert_with(|| {
                attention.observer.update(cx, |_, cx| {
                    cx.observe_window_activation(window, move |_, window, cx| {
                        if window.is_window_active() {
                            Self::end(id, End::Activated, cx);
                        }
                    })
                })
            });
    }

    fn end(window: WindowId, end: End, cx: &App) {
        let Some(installed) = installed(cx) else {
            return;
        };
        installed.attention.end_if(
            end,
            installed.backend.code(),
            Some(&installed.clears),
            |current| {
                current.window.window_id() == window
                    || matches!(end, End::Activated) && current.scope == Scope::Application
            },
        );
    }

    #[cfg(target_os = "macos")]
    pub(super) fn observe_application_activation(
        self: &Rc<Self>,
        native: &Native,
        code: &'static str,
        clears: mpsc::UnboundedSender<Request>,
    ) {
        let attention = Rc::downgrade(self);
        native.on_application_activated(move || {
            if let Some(attention) = attention.upgrade() {
                attention.end_if(End::Activated, code, Some(&clears), |current| {
                    current.scope == Scope::Application
                });
            }
        });
    }

    fn end_if(
        &self,
        end: End,
        code: &'static str,
        clears: Option<&mpsc::UnboundedSender<Request>>,
        matches: impl FnOnce(&Current) -> bool,
    ) {
        let mut current = self.current.borrow_mut();
        if let Some(current) = current.as_mut()
            && matches(current)
        {
            let first_end = current.end.is_none();
            if first_end || matches!(end, End::Closed) {
                current.end = Some(end);
            }
            current.activation_watch.take();
            self.native.end_attention(current.scope);
            if first_end
                && current.submitted
                && let Some(clears) = clears
            {
                // Fails only when the clear receiver has gone.
                clears
                    .unbounded_send(Request::cancel(
                        current.token.extension.clone(),
                        code,
                        current.token.clone(),
                        None,
                    ))
                    .ok();
            }
        }
    }

    pub(super) fn stop(&self) {
        self.current.borrow_mut().take();
    }

    pub(super) fn stop_for_quit(&self, native: &Native, cx: &mut App) -> DockTaskbarResult {
        let current = self.current.borrow_mut().take();
        if let Some(current) = current.filter(|current| current.submitted) {
            return native.stop_window_attention_for_quit(current.window, current.scope, cx);
        }
        Submitted
    }

    async fn request(
        self: &Rc<Self>,
        extension: String,
        window: AnyWindowHandle,
        worker: &super::Worker,
        cx: &mut AsyncApp,
    ) -> DockAttentionResult {
        if self.current.borrow().is_some() {
            return DockAttentionResult::AlreadyActive;
        }
        let (scope, active) = match window.update(cx, |_, window, cx| {
            Self::observe(window, cx);
            let scope = worker.native.attention_scope(window)?;
            let active = worker.native.attention_is_active(scope, window, cx);
            Ok((scope, active))
        }) {
            Ok(Ok(details)) => details,
            Ok(Err(reason)) => return DockAttentionResult::Unavailable(reason),
            Err(_) => return DockAttentionResult::Unavailable(NoSurface),
        };
        if active {
            return DockAttentionResult::AlreadyActive;
        }
        if scope == Scope::Application {
            cx.update(Self::observe_open_windows);
        }
        static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);
        let token = DockAttentionRequest {
            extension,
            generation: NEXT_GENERATION.fetch_add(1, Ordering::Relaxed),
        };
        self.current.replace(Some(Current {
            token: token.clone(),
            window,
            scope,
            end: None,
            timeout: None,
            submitted: false,
            activation_watch: None,
            retry: None,
        }));

        worker
            .native
            .wait_for_memory_delay(cx.background_executor().clone())
            .await;
        let result = if let Some(refusal) = self.request_refusal(worker, window, cx) {
            refusal
        } else {
            self.start_timeout(&token, worker, cx);
            let result = worker.native.attention(window, scope, true, cx).await;
            if worker.quitting.get() {
                return DockAttentionResult::Unavailable(ShuttingDown);
            }
            if result == Submitted {
                if let Some(current) = self.current.borrow_mut().as_mut() {
                    current.submitted = true;
                }
                if let Some(refusal) = self.request_refusal(worker, window, cx) {
                    self.end_if(End::Cancelled, worker.code, None, |current| {
                        current.token == token
                    });
                    let span = attention_span(&token.extension, worker.code, "cancel");
                    let result = self
                        .cancel(&token, worker, cx)
                        .instrument(span.clone())
                        .await;
                    span.in_scope(|| worker.diagnostics.report(result, "cleared"));
                    return refusal;
                }
                if scope == Scope::Application && !worker.native.has_native_application_activation()
                {
                    self.watch_all_windows(&token, worker, cx);
                }
                return DockAttentionResult::Requested(token);
            }
            if worker.native.may_need_attention_cleanup(scope) {
                self.end_if(End::Failed, worker.code, None, |current| {
                    current.token == token
                });
                let span = attention_span(&token.extension, worker.code, "cancel");
                let clear = self
                    .cancel(&token, worker, cx)
                    .instrument(span.clone())
                    .await;
                span.in_scope(|| worker.diagnostics.report(clear, "cleared"));
                return DockAttentionResult::from_backend_refusal(result);
            }
            DockAttentionResult::from_backend_refusal(result)
        };
        self.stop();
        result
    }

    fn request_refusal(
        &self,
        worker: &super::Worker,
        window: AnyWindowHandle,
        cx: &mut AsyncApp,
    ) -> Option<DockAttentionResult> {
        if worker.quitting.get() {
            return Some(DockAttentionResult::Unavailable(ShuttingDown));
        }
        let (scope, end) = {
            let current = self.current.borrow();
            let current = current.as_ref()?;
            (current.scope, current.end)
        };
        match window.update(cx, |_, window, cx| {
            worker.native.attention_is_active(scope, window, cx)
        }) {
            Err(_) => Some(DockAttentionResult::Unavailable(NoSurface)),
            Ok(_) if matches!(end, Some(End::Closed)) => {
                Some(DockAttentionResult::Unavailable(NoSurface))
            }
            Ok(active) if active || matches!(end, Some(End::Activated)) => {
                Some(DockAttentionResult::AlreadyActive)
            }
            Ok(_) if matches!(end, Some(End::Expired)) => {
                Some(DockAttentionResult::Failed(DockTaskbarFailure::Attention))
            }
            Ok(_) => None,
        }
    }

    fn watch_all_windows(
        self: &Rc<Self>,
        token: &DockAttentionRequest,
        worker: &super::Worker,
        cx: &AsyncApp,
    ) {
        let weak = Rc::downgrade(self);
        let token = token.clone();
        let code = worker.code;
        let clears = worker.clears.clone();
        let task = cx.spawn(async move |cx| {
            // TODO(dock-attention-window-hook): Use an all-window activation hook in GPUI.
            // GPUI currently exposes window creation only through typed observers.
            // https://github.com/Riso-platform-factory/YARD/issues/56
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let Some(attention) = weak.upgrade() else {
                    break;
                };
                let active = cx.update(|cx| {
                    Self::observe_open_windows(cx);
                    #[allow(
                        clippy::disallowed_methods,
                        reason = "application attention clears when any window becomes active"
                    )]
                    cx.active_window().is_some()
                });
                if active {
                    attention.end_if(End::Activated, code, Some(&clears), |current| {
                        current.token == token
                    });
                    break;
                }
            }
        });
        if let Some(current) = self.current.borrow_mut().as_mut() {
            current.activation_watch = Some(task);
        }
    }

    fn start_timeout(
        self: &Rc<Self>,
        token: &DockAttentionRequest,
        worker: &super::Worker,
        cx: &AsyncApp,
    ) {
        let weak = Rc::downgrade(self);
        let token = token.clone();
        let code = worker.code;
        let clears = worker.clears.clone();
        let task = cx.spawn(async move |cx| {
            cx.background_executor().timer(DOCK_ATTENTION_TIMEOUT).await;
            if let Some(attention) = weak.upgrade() {
                attention.end_if(End::Expired, code, Some(&clears), |current| {
                    current.token == token
                });
            }
        });
        if let Some(current) = self.current.borrow_mut().as_mut() {
            current.timeout = Some(task);
        }
    }

    async fn cancel(
        &self,
        token: &DockAttentionRequest,
        worker: &super::Worker,
        cx: &mut AsyncApp,
    ) -> DockTaskbarResult {
        let (window, scope) = {
            let current = self.current.borrow();
            let Some(current) = current.as_ref().filter(|current| &current.token == token) else {
                return Submitted;
            };
            (current.window, current.scope)
        };
        let result = worker.native.attention(window, scope, false, cx).await;
        if result == Submitted {
            self.stop();
        } else if !worker.quitting.get()
            && let Some(current) = self.current.borrow_mut().as_mut()
        {
            let clears = worker.clears.clone();
            let token = token.clone();
            let code = worker.code;
            current.retry = Some(cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                // Fails only when the clear receiver has gone.
                clears
                    .unbounded_send(Request::cancel(token.extension.clone(), code, token, None))
                    .ok();
            }));
        }
        result
    }
}

enum Operation {
    Request(
        AnyWindowHandle,
        Option<oneshot::Sender<DockAttentionResult>>,
    ),
    Cancel(
        DockAttentionRequest,
        Option<oneshot::Sender<DockTaskbarResult>>,
    ),
}

pub(super) struct Request {
    extension: String,
    span: Span,
    operation: Operation,
}

impl Request {
    fn cancel(
        extension: String,
        code: &'static str,
        token: DockAttentionRequest,
        reply: Option<oneshot::Sender<DockTaskbarResult>>,
    ) -> Self {
        Self {
            span: attention_span(&extension, code, "cancel"),
            extension,
            operation: Operation::Cancel(token, reply),
        }
    }

    pub(super) async fn run(mut self, worker: &super::Worker, cx: &mut AsyncApp) {
        let span = self.span.clone();
        async {
            match &mut self.operation {
                Operation::Request(window, reply) => {
                    let result = if worker.quitting.get() {
                        DockAttentionResult::Unavailable(ShuttingDown)
                    } else {
                        worker
                            .attention
                            .request(std::mem::take(&mut self.extension), *window, worker, cx)
                            .await
                    };
                    result.report(&worker.diagnostics);
                    if let Some(reply) = reply.take() {
                        // Fails only when the caller stopped waiting.
                        reply.send(result).ok();
                    }
                }
                Operation::Cancel(token, reply) => {
                    let result = if worker.quitting.get() {
                        Unavailable(ShuttingDown)
                    } else if token.extension != self.extension {
                        AlreadyOwned
                    } else {
                        worker.attention.cancel(token, worker, cx).await
                    };
                    worker.diagnostics.report(result, "cleared");
                    if let Some(reply) = reply.take() {
                        // Fails only when the caller stopped waiting.
                        reply.send(result).ok();
                    }
                }
            }
        }
        .instrument(span)
        .await;
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        self.span.in_scope(|| {
            let diagnostics = Diagnostics::default();
            match &mut self.operation {
                Operation::Request(_, reply) => {
                    if let Some(reply) = reply.take() {
                        let result = DockAttentionResult::Unavailable(ShuttingDown);
                        result.report(&diagnostics);
                        // Fails only when the caller stopped waiting.
                        reply.send(result).ok();
                    }
                }
                Operation::Cancel(_, reply) => {
                    if let Some(reply) = reply.take() {
                        let result = Unavailable(ShuttingDown);
                        diagnostics.report(result, "cleared");
                        // Fails only when the caller stopped waiting.
                        reply.send(result).ok();
                    }
                }
            }
        });
    }
}

fn installed(cx: &App) -> Option<&super::Installed> {
    let service = cx.try_global::<Service>()?;
    if service.quitting {
        return None;
    }
    service.installed.as_ref()
}

fn backend(cx: &App) -> &'static str {
    cx.try_global::<Service>()
        .and_then(|service| service.installed.as_ref())
        .map_or("none", |installed| installed.backend.code())
}

fn refusal(cx: &App) -> DockTaskbarUnavailable {
    if cx
        .try_global::<Service>()
        .is_some_and(|service| service.quitting)
    {
        ShuttingDown
    } else {
        NoBackend
    }
}

fn attention_span(extension: &str, backend: &'static str, operation: &'static str) -> Span {
    tracing::info_span!("dock-attention", extension, backend, operation)
}

fn enqueue<R: 'static>(
    cx: &App,
    reply: oneshot::Receiver<R>,
    request: Request,
    writes: &mpsc::UnboundedSender<Work>,
    closed: R,
) -> Task<R> {
    // Fails only when the write receiver has gone; caller gets ShuttingDown.
    writes.unbounded_send(Work::Attention(request)).ok();
    cx.spawn(async move |_| reply.await.unwrap_or(closed))
}

impl crate::Extension {
    /// Requests bounded attention for a background window without activating it.
    pub fn request_dock_attention(
        &self,
        window: &Window,
        cx: &mut App,
    ) -> Task<DockAttentionResult> {
        let code = backend(cx);
        let span = attention_span(&self.name, code, "request");
        let Some(installed) = installed(cx) else {
            let result = DockAttentionResult::Unavailable(refusal(cx));
            span.in_scope(|| result.report(&Diagnostics::default()));
            return Task::ready(result);
        };
        if installed
            .attention
            .current
            .borrow()
            .as_ref()
            .is_some_and(|current| current.end.is_none())
        {
            let result = DockAttentionResult::AlreadyActive;
            span.in_scope(|| result.report(&Diagnostics::default()));
            return Task::ready(result);
        }
        let (reply, response) = oneshot::channel();
        enqueue(
            cx,
            response,
            Request {
                extension: self.name.clone(),
                span,
                operation: Operation::Request(window.window_handle(), Some(reply)),
            },
            &installed.writes,
            DockAttentionResult::Unavailable(ShuttingDown),
        )
    }

    /// Cancels this extension's request. An expired request has no effect.
    pub fn cancel_dock_attention(
        &self,
        request: DockAttentionRequest,
        cx: &mut App,
    ) -> Task<DockTaskbarResult> {
        let code = backend(cx);
        let Some(installed) = installed(cx) else {
            let result = Unavailable(refusal(cx));
            attention_span(&self.name, code, "cancel")
                .in_scope(|| Diagnostics::default().report(result, "cleared"));
            return Task::ready(result);
        };
        if request.extension == self.name {
            installed
                .attention
                .end_if(End::Cancelled, code, None, |current| {
                    current.token == request
                });
        }
        let (reply, response) = oneshot::channel();
        // Fails only when the clear receiver has gone; caller gets ShuttingDown.
        installed
            .clears
            .unbounded_send(Request::cancel(
                self.name.clone(),
                code,
                request,
                Some(reply),
            ))
            .ok();
        cx.spawn(async move |_| response.await.unwrap_or(Unavailable(ShuttingDown)))
    }
}
