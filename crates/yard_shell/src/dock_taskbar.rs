//! Application-wide badge and taskbar progress owned by extensions.

use futures::{
    StreamExt as _,
    channel::{mpsc, oneshot},
    future::poll_fn,
};
use gpui::{App, Global, Task};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
};
use tracing::{Instrument as _, Span};

mod backend;
pub use backend::DockTaskbarBackend;
#[cfg(any(test, feature = "test-support"))]
pub use backend::{DockTaskbarNativeDetails, DockTaskbarOp};
mod attention;
pub use attention::{DOCK_ATTENTION_TIMEOUT, DockAttentionRequest, DockAttentionResult};

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod dock_taskbar_adapters;
#[cfg(not(any(test, feature = "test-support")))]
pub(crate) mod dock_taskbar_adapters;
use backend::Native;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum TaskbarProgress {
    #[default]
    None,
    Indeterminate,
    Normal(u8),
    Error(u8),
    Paused(u8),
}

impl std::fmt::Debug for TaskbarProgress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::None => "None",
            Self::Indeterminate => "Indeterminate",
            Self::Normal(_) => "Normal(..)",
            Self::Error(_) => "Error(..)",
            Self::Paused(_) => "Paused(..)",
        })
    }
}

impl TaskbarProgress {
    fn mode(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Indeterminate => "indeterminate",
            Self::Normal(_) => "normal",
            Self::Error(_) => "error",
            Self::Paused(_) => "paused",
        }
    }

    fn is_valid(self) -> bool {
        !matches!(
            self,
            Self::Normal(101..) | Self::Error(101..) | Self::Paused(101..)
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockTaskbarResult {
    Submitted,
    AlreadyOwned,
    InvalidProgress,
    Unavailable(DockTaskbarUnavailable),
    Failed(DockTaskbarFailure),
}

impl From<Result<(), DockTaskbarFailure>> for DockTaskbarResult {
    fn from(result: Result<(), DockTaskbarFailure>) -> Self {
        match result {
            Ok(()) => Self::Submitted,
            Err(failure) => Self::Failed(failure),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockTaskbarUnavailable {
    NoBackend,
    ShuttingDown,
    NoSurface,
    NoLauncher,
    MissingDesktopFile,
    UnsupportedMode,
}

impl DockTaskbarUnavailable {
    fn reason(self) -> &'static str {
        match self {
            Self::NoBackend => "no-backend",
            Self::ShuttingDown => "shutting-down",
            Self::NoSurface => "no-surface",
            Self::NoLauncher => "no-launcher",
            Self::MissingDesktopFile => "missing-desktop-file",
            Self::UnsupportedMode => "unsupported-mode",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DockTaskbarFailure {
    Badge,
    Progress,
    Connection,
    Clear,
    Attention,
}

impl DockTaskbarFailure {
    fn reason(self) -> &'static str {
        match self {
            Self::Badge => "badge",
            Self::Progress => "progress",
            Self::Connection => "connection",
            Self::Clear => "clear",
            Self::Attention => "attention",
        }
    }
}

type Outcome = DockTaskbarResult;
use DockTaskbarResult::{AlreadyOwned, Failed, InvalidProgress, Submitted, Unavailable};
use DockTaskbarUnavailable::{NoBackend, ShuttingDown};

#[derive(Clone, Copy)]
enum Write {
    Badge(u32),
    Progress(TaskbarProgress),
}

impl Write {
    fn clears(self) -> bool {
        matches!(self, Self::Badge(0) | Self::Progress(TaskbarProgress::None))
    }

    fn span(self, extension: &str, backend: &'static str) -> Span {
        match self {
            Self::Badge(_) => {
                tracing::info_span!("dock-badge-set", extension, backend, clear = self.clears())
            }
            Self::Progress(progress) => tracing::info_span!(
                "taskbar-progress-set",
                extension,
                backend,
                mode = progress.mode()
            ),
        }
    }
}

#[derive(Default)]
struct Service {
    installed: Option<Installed>,
    quitting: bool,
}

impl Global for Service {}

struct Installed {
    backend: DockTaskbarBackend,
    attention: Rc<attention::Attention>,
    writes: mpsc::UnboundedSender<Work>,
    incoming: Rc<RefCell<mpsc::UnboundedReceiver<Work>>>,
    clears: mpsc::UnboundedSender<attention::Request>,
    clearing: Rc<RefCell<mpsc::UnboundedReceiver<attention::Request>>>,
    // The quit observer owns the worker until cleanup reaches its boundary.
    worker: Option<Task<()>>,
}

enum Work {
    Write(Request),
    Attention(attention::Request),
}

struct Worker {
    native: Native,
    attention: Rc<attention::Attention>,
    quitting: Rc<Cell<bool>>,
    diagnostics: std::sync::Arc<Diagnostics>,
    code: &'static str,
    clears: mpsc::UnboundedSender<attention::Request>,
}

struct Request {
    extension: String,
    write: Write,
    span: Span,
    reply: Option<oneshot::Sender<Outcome>>,
}

impl Request {
    fn reply(&mut self, result: Outcome) {
        if let Some(reply) = self.reply.take() {
            // Fails only when the caller stopped waiting.
            reply.send(result).ok();
        }
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        if self.reply.is_some() {
            let result = Unavailable(ShuttingDown);
            self.span
                .in_scope(|| Diagnostics::default().report(result, "submitted"));
            self.reply(result);
        }
    }
}

#[derive(Default)]
struct Owners {
    badge: Option<String>,
    progress: Option<String>,
}

#[derive(Default)]
struct Diagnostics(std::sync::Mutex<HashSet<DockTaskbarFailure>>);

impl Diagnostics {
    fn report(&self, result: Outcome, success: &'static str) {
        let result = match result {
            Submitted => success,
            AlreadyOwned => {
                tracing::info!(reason = "already-owned", "dock taskbar update refused");
                "already-owned"
            }
            InvalidProgress => {
                tracing::info!(reason = "invalid-progress", "dock taskbar update refused");
                "invalid-progress"
            }
            Unavailable(reason) => {
                tracing::info!(reason = reason.reason(), "dock taskbar unavailable");
                "unavailable"
            }
            Failed(failure) => {
                self.failure(failure);
                "failed"
            }
        };
        tracing::debug!(result, "dock taskbar operation finished");
    }

    fn failure(&self, failure: DockTaskbarFailure) {
        self.failure_with_reason(failure, failure.reason());
    }

    fn failure_with_reason(&self, failure: DockTaskbarFailure, reason: &'static str) {
        tracing::warn!(reason, "dock taskbar operation failed");
        if self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(failure)
        {
            log::warn!("dock taskbar operation failed: {reason}");
        }
    }
}

/// Returns the installed dock and taskbar backend, if any.
pub fn dock_taskbar_backend(cx: &App) -> Option<&DockTaskbarBackend> {
    Some(&cx.try_global::<Service>()?.installed.as_ref()?.backend)
}

/// Installs and starts the dock and taskbar backend if none is active.
pub fn set_dock_taskbar_backend(cx: &mut App, backend: DockTaskbarBackend) {
    let service = cx.default_global::<Service>();
    if service.installed.is_some() || service.quitting {
        return;
    }

    let (writes, incoming) = mpsc::unbounded::<Work>();
    let incoming = Rc::new(RefCell::new(incoming));
    let worker_incoming = incoming.clone();
    let (clears, clearing) = mpsc::unbounded::<attention::Request>();
    let clearing = Rc::new(RefCell::new(clearing));
    let worker_clearing = clearing.clone();
    let quitting = Rc::new(Cell::new(false));
    let diagnostics = std::sync::Arc::new(Diagnostics::default());
    let native = backend.connect(cx, diagnostics.clone());
    let attention = attention::Attention::new(cx, native.clone());
    let code = backend.code();
    #[cfg(target_os = "macos")]
    attention.observe_application_activation(&native, code, clears.clone());
    let state = Worker {
        native: native.clone(),
        attention: attention.clone(),
        quitting: quitting.clone(),
        diagnostics: diagnostics.clone(),
        code,
        clears: clears.clone(),
    };
    let worker = cx.spawn(async move |cx| {
        let mut owners = Owners::default();
        while let Some(work) = poll_fn(|cx| {
            if let std::task::Poll::Ready(Some(clear)) =
                worker_clearing.borrow_mut().poll_next_unpin(cx)
            {
                return std::task::Poll::Ready(Some(Work::Attention(clear)));
            }
            worker_incoming.borrow_mut().poll_next_unpin(cx)
        })
        .await
        {
            let mut request = match work {
                Work::Write(request) => request,
                Work::Attention(request) => {
                    request.run(&state, cx).await;
                    continue;
                }
            };
            let extension = std::mem::take(&mut request.extension);
            let write = request.write;
            let result = async {
                let result = if state.quitting.get() {
                    Unavailable(ShuttingDown)
                } else {
                    submit(&state, &worker_clearing, &mut owners, extension, write, cx).await
                };
                state.diagnostics.report(result, "submitted");
                result
            }
            .instrument(request.span.clone())
            .await;
            request.reply(result);
        }
    });

    cx.global_mut::<Service>().installed = Some(Installed {
        backend,
        attention: attention.clone(),
        writes,
        incoming,
        clears,
        clearing,
        worker: Some(worker),
    });
    attention::Attention::install(cx);
    cx.on_app_quit(move |cx| {
        quitting.set(true);
        let service = cx.global_mut::<Service>();
        service.quitting = true;
        let worker = service.installed.as_mut().and_then(|installed| {
            installed.writes.close_channel();
            installed.clears.close_channel();
            while let Ok(request) = installed.clearing.borrow_mut().try_recv() {
                drop(request);
            }
            let mut incoming = installed.incoming.borrow_mut();
            while let Ok(request) = incoming.try_recv() {
                drop(request);
            }
            installed.worker.take()
        });
        // Linux serializes cleanup with the transport. Keep the task alive until
        // the current frame drains or the connection is discarded.
        let worker = worker.filter(|_| native.drains_writes_on_quit());
        let native = native.clone();
        let diagnostics = diagnostics.clone();
        let span = tracing::info_span!("dock-taskbar-clear", backend = code, reason = "quit");
        let attention_result = span.in_scope(|| attention.stop_for_quit(&native, cx));
        native.start_quit(&span);
        async move {
            let result = native.quit().await;
            drop(worker);
            diagnostics.report(
                if attention_result == Submitted {
                    result
                } else {
                    attention_result
                },
                "cleared",
            );
        }
        .instrument(span)
    })
    .detach();
}

async fn submit(
    worker: &Worker,
    clearing: &RefCell<mpsc::UnboundedReceiver<attention::Request>>,
    owners: &mut Owners,
    extension: String,
    write: Write,
    cx: &mut gpui::AsyncApp,
) -> Outcome {
    let owner = match write {
        Write::Badge(_) => &mut owners.badge,
        Write::Progress(progress) => {
            if !progress.is_valid() {
                return InvalidProgress;
            }
            &mut owners.progress
        }
    };
    if owner.as_ref().is_some_and(|name| *name != extension) {
        return AlreadyOwned;
    }
    // A delayed memory write has not entered its transport yet.
    // Keep its deadline while allowing priority clears to run.
    let mut ready = std::pin::pin!(
        worker
            .native
            .wait_for_memory_delay(cx.background_executor().clone())
    );
    loop {
        let clear = poll_fn(|cx| {
            if let std::task::Poll::Ready(Some(clear)) = clearing.borrow_mut().poll_next_unpin(cx) {
                return std::task::Poll::Ready(Some(clear));
            }
            std::future::Future::poll(ready.as_mut(), cx).map(|()| None)
        })
        .await;
        let Some(clear) = clear else { break };
        clear.run(worker, cx).await;
    }
    let result = if worker.quitting.get() {
        Unavailable(ShuttingDown)
    } else {
        worker.native.write(write, cx).await
    };
    if result == Submitted {
        *owner = (!write.clears()).then_some(extension);
    }
    result
}

impl crate::Extension {
    /// Sets the application badge. A count of zero clears this extension's badge.
    pub fn set_dock_badge(&self, count: u32, cx: &mut App) -> Task<DockTaskbarResult> {
        self.write_dock_taskbar(Write::Badge(count), cx)
    }

    /// Sets the application progress indicator. `None` clears this extension's progress.
    pub fn set_taskbar_progress(
        &self,
        progress: TaskbarProgress,
        cx: &mut App,
    ) -> Task<DockTaskbarResult> {
        self.write_dock_taskbar(Write::Progress(progress), cx)
    }

    fn write_dock_taskbar(&self, write: Write, cx: &App) -> Task<Outcome> {
        let service = cx.try_global::<Service>();
        let installed = service.and_then(|service| service.installed.as_ref());
        let backend = installed.map_or("none", |installed| installed.backend.code());
        let span = write.span(&self.name, backend);
        let refusal = match installed {
            _ if service.is_some_and(|service| service.quitting) => ShuttingDown,
            None => NoBackend,
            Some(installed) => {
                let (reply, response) = oneshot::channel();
                return if installed
                    .writes
                    .unbounded_send(Work::Write(Request {
                        extension: self.name.clone(),
                        write,
                        span,
                        reply: Some(reply),
                    }))
                    .is_ok()
                {
                    cx.spawn(async move |_| response.await.unwrap_or(Unavailable(ShuttingDown)))
                } else {
                    Task::ready(Unavailable(ShuttingDown))
                };
            }
        };
        let _group = span.enter();
        let result = Unavailable(refusal);
        Diagnostics::default().report(result, "submitted");
        Task::ready(result)
    }
}
