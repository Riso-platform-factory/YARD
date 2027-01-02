#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
mod portal;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(any(target_os = "linux", test, feature = "test-support"))]
pub use portal::*;

#[cfg(any(windows, test, feature = "test-support"))]
use std::sync::Arc;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fmt,
    rc::Rc,
    task::Poll,
};

use futures::{
    channel::oneshot,
    future::{FutureExt as _, LocalBoxFuture, poll_fn},
};
use gpui::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Global, Subscription, Task, Window, WindowId,
};
use tracing::{Instrument as _, instrument::WithSubscriber as _};
use yard_ui::print_layout::{PrintDocument, PrintOptions, Refused, layout, write_pdf};

use crate::Extension;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrintResult {
    /// The native backend accepted the job.
    HandedOff,
    Cancelled,
    Incomplete,
    Unavailable,
    Failed(PrintFailure),
}

impl PrintResult {
    fn log(self, pages: usize) {
        let result = match self {
            Self::HandedOff => "handed-off",
            Self::Cancelled => "cancelled",
            Self::Incomplete => "incomplete",
            Self::Unavailable => "unavailable",
            Self::Failed(PrintFailure::Refused(_) | PrintFailure::Busy) => "refused",
            Self::Failed(failure @ PrintFailure::Native) => {
                log::warn!("{failure}");
                tracing::warn!(reason = "native", "{failure}");
                "failed"
            }
        };
        tracing::debug!(result, pages, "print finished");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrintFailure {
    Refused(Refused),
    Busy,
    Native,
}

impl fmt::Display for PrintFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(reason) => reason.fmt(f),
            Self::Busy => f.write_str("This window already has a print request."),
            Self::Native => f.write_str("Could not complete the system print request."),
        }
    }
}

impl std::error::Error for PrintFailure {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PrintBackend {
    Windows,
    PdfKit,
    Portal,
}

impl PrintBackend {
    fn name(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::PdfKit => "pdfkit",
            Self::Portal => "portal",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrintSystem {
    MacOs,
    Linux { portal: bool },
    Windows,
    Other,
}

impl PrintSystem {
    fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "linux") {
            Self::Linux { portal: true }
        } else if cfg!(windows) {
            Self::Windows
        } else {
            Self::Other
        }
    }

    fn backend(self) -> Option<PrintBackend> {
        match self {
            Self::MacOs => Some(PrintBackend::PdfKit),
            Self::Linux { portal: true } => Some(PrintBackend::Portal),
            Self::Windows => Some(PrintBackend::Windows),
            Self::Linux { portal: false } | Self::Other => None,
        }
    }
}

pub struct PrintJob {
    pub pdf: Vec<u8>,
    pub window: AnyWindowHandle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrintOutcome {
    HandedOff,
    Cancelled,
    Incomplete,
    Unavailable,
    NoWindow,
    Failed,
}

impl From<PrintOutcome> for PrintResult {
    fn from(value: PrintOutcome) -> Self {
        match value {
            PrintOutcome::HandedOff => Self::HandedOff,
            PrintOutcome::Cancelled => Self::Cancelled,
            PrintOutcome::Incomplete => Self::Incomplete,
            PrintOutcome::Unavailable | PrintOutcome::NoWindow => Self::Unavailable,
            PrintOutcome::Failed => Self::Failed(PrintFailure::Native),
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub trait PrintSeam: Send + Sync + 'static {
    fn print(&self, job: PrintJob) -> oneshot::Receiver<PrintOutcome>;
}

#[derive(Clone, Default)]
struct Completion(Rc<Cell<Option<PrintResult>>>);

impl Completion {
    fn record(&self, result: PrintResult) {
        if self.0.get().is_none() {
            self.0.set(Some(result));
        }
    }
}

type Done = Box<dyn FnOnce(PrintResult, &mut App)>;

struct Request {
    completion: Completion,
    #[cfg(windows)]
    native_cancel: Arc<windows::NativePrintState>,
    reply: Rc<RefCell<Option<oneshot::Receiver<PrintOutcome>>>>,
    work: RefCell<Option<LocalBoxFuture<'static, PrintResult>>>,
    runner: RefCell<Option<Task<()>>>,
    pages: Cell<usize>,
    span: tracing::Span,
    subscriber: tracing::Dispatch,
    done: RefCell<Option<Done>>,
}

impl Request {
    fn record_reply(&self) {
        if let Some(reply) = self.reply.borrow_mut().as_mut()
            && let Ok(Some(outcome)) = reply.try_recv()
        {
            self.completion.record(outcome.into());
        }
    }

    fn settle(&self, fallback: PrintResult, cx: &mut App) {
        self.record_reply();
        #[cfg(windows)]
        self.completion.record(self.native_cancel.settle(fallback));
        self.completion.record(fallback);
        let work = self.work.borrow_mut().take();
        tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::default(), || {
            drop(work);
        });
        let reply = self.reply.borrow_mut().take();
        drop(reply);
        let runner = self.runner.borrow_mut().take();
        drop(runner);
        let done = self.done.borrow_mut().take();
        if let Some(done) = done {
            let result = self.completion.0.get().expect("print result recorded");
            tracing::dispatcher::with_default(&self.subscriber, || {
                self.span.in_scope(|| result.log(self.pages.get()));
            });
            done(result, cx);
        }
    }
}

#[derive(Default)]
struct Printing {
    product_name: String,
    #[cfg(any(test, feature = "test-support"))]
    system: Option<PrintSystem>,
    #[cfg(any(test, feature = "test-support"))]
    seams: HashMap<PrintBackend, Arc<dyn PrintSeam>>,
    #[cfg(any(test, feature = "test-support"))]
    portal: portal::Configuration,
    #[cfg(all(windows, any(test, feature = "test-support")))]
    windows_hooks: Option<Arc<dyn windows::WindowsPrintHooks>>,
    active: HashMap<WindowId, Rc<Request>>,
    observers: Option<(Subscription, Subscription)>,
    quitting: bool,
}

impl Global for Printing {}

fn finish(id: WindowId, result: PrintResult, cx: &mut App) {
    let request = cx.default_global::<Printing>().active.remove(&id);
    if let Some(request) = request {
        request.settle(result, cx);
    }
}

fn observe_print_lifetime(cx: &mut App) {
    if cx.default_global::<Printing>().observers.is_some() {
        return;
    }
    let closed = cx.on_window_closed(|cx, id| finish(id, PrintResult::Cancelled, cx));
    let quit = cx.on_app_quit(|cx| {
        let state = cx.default_global::<Printing>();
        state.quitting = true;
        let active = std::mem::take(&mut state.active);
        for request in active.into_values() {
            request.settle(PrintResult::Cancelled, cx);
        }
        std::future::ready(())
    });
    cx.default_global::<Printing>().observers = Some((closed, quit));
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn set_print_system(cx: &mut App, system: PrintSystem) {
    cx.default_global::<Printing>().system = Some(system);
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn set_print_seam(cx: &mut App, backend: PrintBackend, seam: Arc<dyn PrintSeam>) {
    cx.default_global::<Printing>().seams.insert(backend, seam);
}

enum Ready {
    #[cfg(any(test, feature = "test-support"))]
    Seam(Arc<dyn PrintSeam>),
    #[cfg(windows)]
    Windows,
    Portal(portal::Ready),
    #[cfg(target_os = "macos")]
    MacOs(macos::Ready),
}

impl Ready {
    async fn prepare(
        backend: PrintBackend,
        window: AnyWindowHandle,
        cx: &AsyncApp,
    ) -> Result<Self, PrintOutcome> {
        #[cfg(windows)]
        if backend == PrintBackend::Windows {
            return windows::available(window, cx)
                .then_some(Self::Windows)
                .ok_or(PrintOutcome::Unavailable);
        }
        if backend == PrintBackend::Portal {
            return portal::prepare(window, cx).await.map(Self::Portal);
        }
        #[cfg(target_os = "macos")]
        if backend == PrintBackend::PdfKit {
            return macos::prepare(window, cx)
                .await
                .map(Self::MacOs)
                .ok_or(PrintOutcome::Unavailable);
        }
        let _ = (backend, window, cx);
        Err(PrintOutcome::Unavailable)
    }

    async fn submit(
        self,
        job: PrintJob,
        reply: Rc<RefCell<Option<oneshot::Receiver<PrintOutcome>>>>,
        completion: Completion,
        cx: &AsyncApp,
    ) -> PrintOutcome {
        let _ = cx;
        let _ = (&reply, &completion);
        match self {
            #[cfg(windows)]
            Self::Windows => PrintOutcome::Failed,
            #[cfg(any(test, feature = "test-support"))]
            Self::Seam(seam) => {
                *reply.borrow_mut() = Some(seam.print(job));
                poll_fn(|cx| match reply.borrow_mut().as_mut() {
                    Some(reply) => reply
                        .poll_unpin(cx)
                        .map(|result| result.unwrap_or(PrintOutcome::Incomplete)),
                    None => Poll::Ready(PrintOutcome::Cancelled),
                })
                .await
            }
            Self::Portal(ready) => ready.submit(job, &completion, cx).await,
            #[cfg(target_os = "macos")]
            Self::MacOs(ready) => ready.submit(job, completion, cx).await,
        }
    }
}

impl Extension {
    /// Opens the system print dialog for an owned document.
    /// Delivers one result on the app thread.
    pub fn print(
        &self,
        document: PrintDocument,
        options: PrintOptions,
        window: &mut Window,
        cx: &mut App,
        done: impl FnOnce(PrintResult, &mut App) + 'static,
    ) {
        observe_print_lifetime(cx);
        let window = window.window_handle();
        let id = window.window_id();
        let state = cx.default_global::<Printing>();
        #[cfg(any(test, feature = "test-support"))]
        let backend = state.system.unwrap_or_else(PrintSystem::current).backend();
        #[cfg(not(any(test, feature = "test-support")))]
        let backend = PrintSystem::current().backend();
        let span = tracing::info_span!(
            "print",
            backend = backend.map_or("none", PrintBackend::name)
        );
        let subscriber = tracing::dispatcher::get_default(Clone::clone);
        if state.quitting || state.active.contains_key(&id) {
            let result = if state.quitting {
                PrintResult::Cancelled
            } else {
                PrintResult::Failed(PrintFailure::Busy)
            };
            cx.defer(move |cx| {
                tracing::dispatcher::with_default(&subscriber, || span.in_scope(|| result.log(0)));
                drop(span);
                done(result, cx);
            });
            return;
        }

        #[cfg(any(test, feature = "test-support"))]
        let seam = backend.and_then(|backend| state.seams.get(&backend).cloned());
        let request = Rc::new(Request {
            completion: Completion::default(),
            #[cfg(windows)]
            native_cancel: Arc::default(),
            reply: Rc::default(),
            work: RefCell::default(),
            runner: RefCell::default(),
            pages: Cell::default(),
            span,
            subscriber,
            done: RefCell::new(Some(Box::new(done))),
        });
        state.active.insert(id, request.clone());

        let weak = Rc::downgrade(&request);
        let async_cx = cx.to_async();
        *request.work.borrow_mut() = Some(
            async move {
                let Some(backend) = backend else {
                    return PrintResult::Unavailable;
                };
                let ready = {
                    #[cfg(any(test, feature = "test-support"))]
                    if let Some(seam) = seam {
                        Ready::Seam(seam)
                    } else {
                        match Ready::prepare(backend, window, &async_cx).await {
                            Ok(ready) => ready,
                            Err(outcome) => return outcome.into(),
                        }
                    }
                    #[cfg(not(any(test, feature = "test-support")))]
                    match Ready::prepare(backend, window, &async_cx).await {
                        Ok(ready) => ready,
                        Err(outcome) => return outcome.into(),
                    }
                };
                #[cfg(windows)]
                if matches!(ready, Ready::Windows) {
                    let Some(request) = weak.upgrade() else {
                        return PrintResult::Cancelled;
                    };
                    let cancel = request.native_cancel.clone();
                    let native_reply = request.reply.clone();
                    drop(request);
                    let laid_out = async_cx
                        .background_spawn(
                            async move { layout(&document, options) }
                                .instrument(tracing::Span::current())
                                .with_current_subscriber(),
                        )
                        .await;
                    let pages = match laid_out {
                        Ok(pages) => pages,
                        Err(reason) => return PrintResult::Failed(PrintFailure::Refused(reason)),
                    };
                    if let Some(request) = weak.upgrade() {
                        request.pages.set(pages.page_count());
                    }
                    return windows::submit(
                        pages,
                        options.paper,
                        window,
                        cancel,
                        native_reply,
                        &async_cx,
                    )
                    .await
                    .into();
                }
                let pdf = async_cx
                    .background_spawn(
                        async move {
                            let laid_out = layout(&document, options)?;
                            Ok((laid_out.page_count(), write_pdf(&laid_out)))
                        }
                        .instrument(tracing::Span::current())
                        .with_current_subscriber(),
                    )
                    .await;
                let Some(request) = weak.upgrade() else {
                    return PrintResult::Cancelled;
                };
                let pdf = match pdf {
                    Ok((count, pdf)) => {
                        request.pages.set(count);
                        pdf
                    }
                    Err(reason) => return PrintResult::Failed(PrintFailure::Refused(reason)),
                };
                let reply = request.reply.clone();
                let completion = request.completion.clone();
                drop(request);
                ready
                    .submit(PrintJob { pdf, window }, reply, completion, &async_cx)
                    .await
                    .into()
            }
            .instrument(request.span.clone())
            .with_subscriber(request.subscriber.clone())
            .boxed_local(),
        );

        let weak = Rc::downgrade(&request);
        *request.runner.borrow_mut() = Some(cx.spawn(async move |cx| {
            let result = poll_fn(|cx| {
                let Some(request) = weak.upgrade() else {
                    return Poll::Ready(PrintResult::Cancelled);
                };
                let Some(mut work) = request.work.borrow_mut().take() else {
                    return Poll::Ready(PrintResult::Cancelled);
                };
                // Native code may reenter the app during the poll. Never hold
                // the slot borrow across that call or restore settled work.
                let result = work.poll_unpin(cx);
                if request.done.borrow().is_none() {
                    return Poll::Ready(PrintResult::Cancelled);
                }
                if result.is_pending() {
                    *request.work.borrow_mut() = Some(work);
                }
                result
            })
            .await;
            if let Some(request) = weak.upgrade()
                && request.done.borrow().is_some()
            {
                cx.update(|cx| finish(id, result, cx));
            }
        }));
    }
}

/// Sets the product identity used for native print job names.
pub fn set_print_product_name(cx: &mut App, product_name: &str) {
    cx.default_global::<Printing>().product_name = product_name.to_owned();
}
