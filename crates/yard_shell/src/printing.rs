//! Exports and prints an owned print snapshot.

mod print;
mod writer;

#[cfg(any(test, feature = "test-support"))]
use std::path::Path;
#[cfg(any(test, feature = "test-support"))]
use std::rc::Rc;
use std::{
    fmt,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
};

use futures::{
    channel::oneshot,
    future::{Either, select},
};
#[cfg(any(test, feature = "test-support"))]
use gpui::Global;
use gpui::{AnyWindowHandle, App, AppContext as _, AsyncApp, PromptButton, PromptLevel, Window};
use tracing::{Instrument as _, instrument::WithSubscriber as _};
use yard_ui::print_layout::{Pages, PrintDocument, PrintOptions, Refused, layout_until};

use crate::{
    Extension, FileDialogError, Prompt,
    background_jobs::{CancellationToken, Job, JobError, JobResult, JobSpec},
};
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use print::{
    ExportedParent, ParentExporter, PortalError, PortalResponse, PortalTransport, PrintBackend,
    PrintJob, PrintOutcome, PrintSeam, PrintSystem, set_parent_exporter, set_portal_transport,
    set_print_seam, set_print_system,
};
pub use print::{PrintFailure, PrintResult, set_print_product_name};
#[cfg(all(windows, any(test, feature = "test-support")))]
#[doc(hidden)]
pub use print::{
    WindowsDialogAnswer, WindowsDialogRequest, WindowsFontCleanup, WindowsLayoutGlyph,
    WindowsLayoutPage, WindowsLayoutRect, WindowsPrintHooks, WindowsSpoolOperation,
    set_windows_print_hooks, windows_layout_for_tests, windows_print_to_pdf_for_tests,
};
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use writer::{
    PdfOverwriteApproval, PdfTemporaryFile, PdfWriteError, PdfWriter, default_pdf_writer,
    set_pdf_writer,
};
#[cfg(not(any(test, feature = "test-support")))]
use writer::{PdfOverwriteApproval, PdfWriter};

#[derive(Clone, PartialEq, Eq)]
pub enum PdfDestination {
    Choose,
    Path(PathBuf),
}

impl fmt::Debug for PdfDestination {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Choose => "Choose",
            Self::Path(_) => "Path(..)",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PdfExportResult {
    Saved { pages: usize },
    Cancelled,
    Unavailable,
    Refused(PdfExportRefused),
    Failed(PdfExportFailure),
}

impl PdfExportResult {
    fn log(self, pages: usize) {
        let result = match self {
            Self::Saved { .. } => "saved",
            Self::Cancelled => "cancelled",
            Self::Unavailable => "unavailable",
            Self::Refused(_) => "refused",
            Self::Failed(failure) => {
                log::error!("{failure}");
                tracing::error!(?failure, "PDF export failed");
                "failed"
            }
        };
        tracing::debug!(result, pages, "export finished");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PdfExportRefused {
    Layout(Refused),
    AlreadyExists,
    InvalidPath,
}

impl fmt::Display for PdfExportRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Layout(reason) => reason.fmt(f),
            Self::AlreadyExists => f.write_str("A file already exists at the export destination."),
            Self::InvalidPath => f.write_str("The PDF export destination is invalid."),
        }
    }
}

impl std::error::Error for PdfExportRefused {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PdfExportFailure {
    Dialog,
    Write,
    Move,
    Cleanup,
}

impl fmt::Display for PdfExportFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Dialog => "Could not show the PDF save dialog.",
            Self::Write => "Could not write the temporary PDF.",
            Self::Move => "Could not move the PDF into place.",
            Self::Cleanup => "Could not remove the temporary PDF.",
        })
    }
}

impl std::error::Error for PdfExportFailure {}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub enum PdfChooserOutcome {
    Chosen(PathBuf),
    Approved {
        path: PathBuf,
        approval: PdfOverwriteApproval,
    },
    Cancelled,
    Unavailable,
    Failed,
}

#[cfg(any(test, feature = "test-support"))]
impl fmt::Debug for PdfChooserOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Chosen(_) => "Chosen(..)",
            Self::Approved { .. } => "Approved(..)",
            Self::Cancelled => "Cancelled",
            Self::Unavailable => "Unavailable",
            Self::Failed => "Failed",
        })
    }
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub trait PdfChooser: 'static {
    fn choose(
        &self,
        directory: &Path,
        suggested_name: &str,
        window: AnyWindowHandle,
        cx: &mut App,
    ) -> oneshot::Receiver<PdfChooserOutcome>;
}

#[cfg(any(test, feature = "test-support"))]
struct ExportChooser(Rc<dyn PdfChooser>);
#[cfg(any(test, feature = "test-support"))]
impl Global for ExportChooser {}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn set_pdf_chooser(cx: &mut App, chooser: Box<dyn PdfChooser>) {
    cx.set_global(ExportChooser(Rc::from(chooser)));
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub trait PdfStartDirectoryResolver: Send + Sync + 'static {
    fn resolve(&self) -> Option<PathBuf>;
}

#[cfg(any(test, feature = "test-support"))]
struct StartDirectoryResolver(Arc<dyn PdfStartDirectoryResolver>);
#[cfg(any(test, feature = "test-support"))]
impl Global for StartDirectoryResolver {}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn set_pdf_start_directory_resolver(
    cx: &mut App,
    resolver: Arc<dyn PdfStartDirectoryResolver>,
) {
    cx.set_global(StartDirectoryResolver(resolver));
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub trait PrintAdapter: Send + Sync + 'static {
    fn print(&self, pdf_bytes: &[u8], window: AnyWindowHandle);
}

#[cfg(any(test, feature = "test-support"))]
struct InstalledPrintAdapter {
    _adapter: Arc<dyn PrintAdapter>,
}

#[cfg(any(test, feature = "test-support"))]
impl Global for InstalledPrintAdapter {}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn set_print_adapter(cx: &mut App, adapter: Arc<dyn PrintAdapter>) {
    cx.set_global(InstalledPrintAdapter { _adapter: adapter });
}

#[derive(Default)]
struct Publication {
    state: AtomicU8,
    token: Mutex<Option<CancellationToken>>,
}

impl Publication {
    const PENDING: u8 = 0;
    const CANCELLED: u8 = 1;
    const PUBLISHING: u8 = 2;

    fn cancel(&self) -> bool {
        self.transition(Self::CANCELLED)
    }

    fn begin(&self) -> bool {
        let token = self.token.lock().unwrap();
        match token.as_ref() {
            Some(token) => token
                .run_unless_cancelled(|| self.transition(Self::PUBLISHING))
                .unwrap_or_else(|| {
                    self.cancel();
                    false
                }),
            None => self.transition(Self::PUBLISHING),
        }
    }

    fn cancelled(&self) -> bool {
        if self
            .token
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(CancellationToken::is_cancelled)
        {
            self.cancel();
        }
        self.state.load(Ordering::Acquire) == Self::CANCELLED
    }

    fn transition(&self, next: u8) -> bool {
        self.state
            .compare_exchange(Self::PENDING, next, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

impl Extension {
    /// Exports a PDF and delivers the result on the app thread.
    /// Only the system save dialog can approve replacing an existing file.
    pub fn export_pdf(
        &self,
        document: PrintDocument,
        options: PrintOptions,
        destination: PdfDestination,
        window: &mut Window,
        cx: &mut App,
        done: impl FnOnce(PdfExportResult, &mut App) + 'static,
    ) {
        let window = window.window_handle();
        let kind = match destination {
            PdfDestination::Choose => "chosen",
            PdfDestination::Path(_) => "given",
        };
        let span = tracing::info_span!("pdf-export", destination = kind);
        let subscriber = tracing::dispatcher::get_default(Clone::clone);
        let extension = self.clone();
        let writer = writer::pdf_writer(cx);
        let publication = Arc::new(Publication::default());
        let closed = publication.clone();
        let (sender, receiver) = oneshot::channel();
        let mut sender = Some(sender);
        let subscription = cx.on_window_closed(move |_, id| {
            if id == window.window_id()
                && closed.cancel()
                && let Some(sender) = sender.take()
            {
                // Fails only when the caller stopped waiting.
                sender.send(()).ok();
            }
        });

        let refused = matches!(destination, PdfDestination::Choose)
            && self.refuse_job_while_quitting(cx, "pdf-export");
        let started = match &destination {
            PdfDestination::Path(target) => Some(
                ExportWork {
                    document: document.clone(),
                    options,
                    pages: None,
                    target: target.clone(),
                    approval: None,
                    chosen: false,
                    writer: writer.clone(),
                    publication: publication.clone(),
                    span: span.clone(),
                }
                .start(self, cx),
            ),
            PdfDestination::Choose => None,
        };
        cx.spawn(async move |cx| {
            let mut pages_laid_out = 0;
            let mut completion = None;
            let result = async {
                if started.is_none() && publication.cancelled() {
                    return PdfExportResult::Cancelled;
                }
                if refused {
                    return PdfExportResult::Unavailable;
                }
                // Preserve validation before the save dialog without counting the
                // time the user spends choosing a destination as background work.
                let preflight = if matches!(destination, PdfDestination::Choose) {
                    let document = document.clone();
                    let layout_publication = publication.clone();
                    let layout_token = layout_publication.token.lock().unwrap().clone();
                    let laid_out = cx
                        .background_spawn(
                            async move {
                                layout_until(&document, options, &|| {
                                    layout_token
                                        .as_ref()
                                        .is_some_and(CancellationToken::is_cancelled)
                                        || layout_publication.state.load(Ordering::Acquire)
                                            == Publication::CANCELLED
                                })
                            }
                            .instrument(span.clone())
                            .with_current_subscriber(),
                        )
                        .await;
                    if publication.cancelled() {
                        return PdfExportResult::Cancelled;
                    }
                    match laid_out {
                        Ok(None) => return PdfExportResult::Cancelled,
                        Ok(Some(pages)) => {
                            pages_laid_out = pages.page_count();
                            Some(pages)
                        }
                        Err(reason) => {
                            return PdfExportResult::Refused(PdfExportRefused::Layout(reason));
                        }
                    }
                } else {
                    None
                };
                let (target, approval) = match destination {
                    PdfDestination::Choose => {
                        let chooser = choose_target(&extension, window, cx);
                        match select(receiver, std::pin::pin!(chooser)).await {
                            Either::Left(_) => return PdfExportResult::Cancelled,
                            Either::Right((Err(result), _)) => return result,
                            Either::Right((Ok(target), _)) => target,
                        }
                    }
                    PdfDestination::Path(target) => (target, None),
                };
                let export = if let Some(started) = started {
                    started
                } else {
                    cx.update(|cx| {
                        ExportWork {
                            document,
                            options,
                            pages: preflight,
                            target,
                            approval,
                            chosen: true,
                            writer,
                            publication,
                            span: span.clone(),
                        }
                        .start(&extension, cx)
                    })
                };
                let Ok(ExportJob { job, receive }) = export else {
                    return PdfExportResult::Unavailable;
                };
                let output = receive.await;
                completion = job.delivery().await;
                match output {
                    Ok((result, pages)) => {
                        pages_laid_out = pages;
                        result
                    }
                    // A queued cancellation does not run the factory.
                    Err(_) => PdfExportResult::Cancelled,
                }
            }
            .instrument(span.clone())
            .with_subscriber(subscriber.clone())
            .await;
            drop(subscription);
            tracing::dispatcher::with_default(&subscriber, || {
                span.in_scope(|| result.log(pages_laid_out));
            });
            cx.update(|cx| done(result, cx));
            drop(completion);
        })
        .detach();
    }
}

// Foreground delivery owns the registry slot until the result callback returns.
struct ExportJob {
    job: Job<()>,
    receive: oneshot::Receiver<(PdfExportResult, usize)>,
}

struct ExportWork {
    document: PrintDocument,
    options: PrintOptions,
    pages: Option<Pages>,
    target: PathBuf,
    approval: Option<PdfOverwriteApproval>,
    chosen: bool,
    writer: Arc<dyn PdfWriter>,
    publication: Arc<Publication>,
    span: tracing::Span,
}

impl ExportWork {
    fn start(self, extension: &Extension, cx: &mut App) -> Result<ExportJob, JobError> {
        let (send, receive) = oneshot::channel();
        let title = yard_i18n::t(cx, "yard_shell.printing.export_pdf");
        let job = extension.start_job(
            cx,
            JobSpec::new("pdf-export", title)
                .failure_logged()
                .finish_on_delivery(),
            move |job| async move {
                let layout_token = job.cancellation_token();
                *self.publication.token.lock().unwrap() = Some(layout_token.clone());
                let (result, pages) = async {
                    if self.publication.cancelled() {
                        return (PdfExportResult::Cancelled, 0);
                    }
                    let pages = match self.pages.map(|pages| Ok(Some(pages))).unwrap_or_else(|| {
                        layout_until(&self.document, self.options, &|| {
                            layout_token.is_cancelled()
                                || self.publication.state.load(Ordering::Acquire)
                                    == Publication::CANCELLED
                        })
                    }) {
                        Ok(Some(pages)) => pages,
                        Ok(None) => return (PdfExportResult::Cancelled, 0),
                        Err(reason) => {
                            return (
                                PdfExportResult::Refused(PdfExportRefused::Layout(reason)),
                                0,
                            );
                        }
                    };
                    let result = writer::save_pdf(
                        &*self.writer,
                        &pages,
                        &self.target,
                        self.approval,
                        self.chosen,
                        &self.publication,
                    );
                    (result, pages.page_count())
                }
                .instrument(self.span)
                .await;
                // Fails only when the caller stopped waiting.
                send.send((result, pages)).ok();
                match result {
                    PdfExportResult::Cancelled => JobResult::Cancelled,
                    PdfExportResult::Failed(error) => JobResult::Failed(Box::new(error)),
                    _ => JobResult::Ok(()),
                }
            },
        )?;
        Ok(ExportJob { job, receive })
    }
}

async fn choose_target(
    extension: &Extension,
    window: AnyWindowHandle,
    cx: &AsyncApp,
) -> Result<(PathBuf, Option<PdfOverwriteApproval>), PdfExportResult> {
    const SUGGESTED_NAME: &str = "Document.pdf";
    #[cfg(any(test, feature = "test-support"))]
    let resolver = cx.update(|cx| {
        cx.try_global::<StartDirectoryResolver>()
            .map(|entry| entry.0.clone())
    });
    let directory = cx
        .background_spawn(async move {
            #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
            let resolved = {
                #[cfg(any(test, feature = "test-support"))]
                let dir = resolver.map_or_else(std::env::home_dir, |resolver| resolver.resolve());
                #[cfg(not(any(test, feature = "test-support")))]
                let dir = std::env::home_dir();
                dir
            };
            #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
            resolved
                .filter(|path| {
                    path.is_absolute()
                        && path.is_dir()
                        && !path.as_os_str().as_encoded_bytes().contains(&0)
                })
                .unwrap_or_default()
        })
        .await;
    #[cfg(any(test, feature = "test-support"))]
    let chooser = cx.update(|cx| {
        cx.try_global::<ExportChooser>()
            .map(|entry| entry.0.clone())
    });
    #[cfg(any(test, feature = "test-support"))]
    if let Some(chooser) = chooser {
        let outcome = cx
            .update(|cx| chooser.choose(&directory, SUGGESTED_NAME, window, cx))
            .await
            .unwrap_or(PdfChooserOutcome::Cancelled);
        return match outcome {
            PdfChooserOutcome::Chosen(path) => Ok((path, None)),
            PdfChooserOutcome::Approved { path, approval } => Ok((path, Some(approval))),
            PdfChooserOutcome::Cancelled => Err(PdfExportResult::Cancelled),
            PdfChooserOutcome::Unavailable => Err(PdfExportResult::Unavailable),
            PdfChooserOutcome::Failed => Err(PdfExportResult::Failed(PdfExportFailure::Dialog)),
        };
    }
    match cx
        .update(|cx| extension.choose_new_path_private(&directory, Some(SUGGESTED_NAME), cx))
        .await
    {
        Ok(Some(path)) => confirm_existing_target(extension, window, path, cx).await,
        Ok(None) => Err(PdfExportResult::Cancelled),
        Err(FileDialogError::Unavailable) => Err(PdfExportResult::Unavailable),
        Err(FileDialogError::Failed) => Err(PdfExportResult::Failed(PdfExportFailure::Dialog)),
    }
}

async fn confirm_existing_target(
    extension: &Extension,
    window: AnyWindowHandle,
    path: PathBuf,
    cx: &AsyncApp,
) -> Result<(PathBuf, Option<PdfOverwriteApproval>), PdfExportResult> {
    let selected = path.clone();
    let approval = match cx
        .background_spawn(async move { PdfOverwriteApproval::capture(&selected) })
        .await
    {
        Ok(approval) => approval,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((path, None)),
        Err(_) => return Err(PdfExportResult::Failed(PdfExportFailure::Move)),
    };
    let display_path = path
        .to_str()
        .ok_or(PdfExportResult::Failed(PdfExportFailure::Move))?;
    let (send, receive) = oneshot::channel();
    cx.update(|cx| {
        window.update(cx, |_, window, cx| {
            use yard_i18n::t;
            let prompt = Prompt::with_buttons(
                PromptLevel::Warning,
                t(cx, "yard_shell.printing.replace_title"),
                vec![
                    PromptButton::cancel(t(cx, "yard_shell.documents.cancel")),
                    PromptButton::new(t(cx, "yard_shell.printing.replace")),
                ],
            )
            .detail(display_path.to_owned());
            extension.prompt(prompt, window, cx, move |answer, _| {
                // Fails only when the caller stopped waiting.
                send.send(answer == Some(1)).ok();
            });
        })
    })
    .map_err(|_| PdfExportResult::Cancelled)?;
    if receive.await == Ok(true) {
        Ok((path, Some(approval)))
    } else {
        Err(PdfExportResult::Cancelled)
    }
}
