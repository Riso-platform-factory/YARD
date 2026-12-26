//! Shared helpers for the `ext.print` tests (#79 part C).
//!
//! # Seam assumed by these tests (does not exist yet; named here)
//!
//! Re-exported from `yard_shell` (`#[doc(hidden)]`, dev only), next to the part B
//! export seams, which are left unchanged:
//!
//! - `PrintBackend::{PdfKit, Portal}`: the two native backends of this slice.
//! - `PrintSystem::{MacOs, Linux { portal: bool }, Windows, Other}` and
//!   `set_print_system(cx, PrintSystem)`: what the running system offers. Unset,
//!   it is what the build target is.
//! - `PrintJob { pdf: Vec<u8>, window: AnyWindowHandle }`, the in-memory PDF.
//! - `PrintOutcome::{HandedOff, Cancelled, Incomplete, Unavailable, NoWindow, Failed}`:
//!   what a backend reports. `NoWindow` means the window has no native handle.
//! - `trait PrintSeam: Send + Sync + 'static { fn print(&self, job: PrintJob) -> futures::channel::oneshot::Receiver<PrintOutcome>; }`
//!   and `set_print_seam(cx, PrintBackend, Arc<dyn PrintSeam>)`. Replaces the native
//!   code of one backend. A dropped sender is `Incomplete`.
//! - `PrintResult::{HandedOff, Cancelled, Incomplete, Unavailable, Failed(PrintFailure)}`
//!   (`Clone`, `Copy`, `Debug`, `PartialEq`, `Eq`);
//!   `PrintFailure::{Refused(Refused), Busy, Native}` (`Display` without text, path,
//!   printer name, or native error text).
//! - `ext.print(document, options, window, cx, done)` with
//!   `done: impl FnOnce(PrintResult, &mut App) + 'static`.
#![allow(dead_code)]

use futures::channel::oneshot;
use gpui::{AnyWindowHandle, App, TestAppContext, WindowHandle, WindowOptions, px, size};
use lopdf::Document;
use std::{
    cell::RefCell,
    collections::VecDeque,
    path::Path,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use yard_shell::{
    Extension, PdfChooser, PdfChooserOutcome, PdfTemporaryFile, PdfWriteError, PdfWriter,
    PrintBackend, PrintJob, PrintOutcome, PrintResult, PrintSeam, PrintSystem, Shell,
    default_pdf_writer, new_shell, set_pdf_chooser, set_pdf_writer, set_print_seam,
    set_print_system,
};
use yard_ui::{
    RichText,
    print_layout::{PrintDocument, PrintOptions},
};

pub struct RecordedJob {
    pub bytes: Vec<u8>,
    pub window: AnyWindowHandle,
}

#[derive(Default)]
struct SeamState {
    script: VecDeque<PrintOutcome>,
    manual: bool,
    pending: VecDeque<oneshot::Sender<PrintOutcome>>,
    jobs: Vec<RecordedJob>,
}

/// A recording print seam. Answers from a script (default `HandedOff`) or, in
/// manual mode, waits until the test answers.
#[derive(Clone, Default)]
pub struct RecordingSeam {
    state: Arc<Mutex<SeamState>>,
}

impl RecordingSeam {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, outcome: PrintOutcome) {
        self.state.lock().unwrap().script.push_back(outcome);
    }

    pub fn set_manual(&self, manual: bool) {
        self.state.lock().unwrap().manual = manual;
    }

    pub fn take_pending(&self) -> Option<oneshot::Sender<PrintOutcome>> {
        self.state.lock().unwrap().pending.pop_front()
    }

    pub fn calls(&self) -> usize {
        self.state.lock().unwrap().jobs.len()
    }

    pub fn bytes(&self, index: usize) -> Vec<u8> {
        self.state.lock().unwrap().jobs[index].bytes.clone()
    }

    pub fn window(&self, index: usize) -> AnyWindowHandle {
        self.state.lock().unwrap().jobs[index].window
    }
}

impl PrintSeam for RecordingSeam {
    fn print(&self, job: PrintJob) -> oneshot::Receiver<PrintOutcome> {
        let mut state = self.state.lock().unwrap();
        state.jobs.push(RecordedJob {
            bytes: job.pdf,
            window: job.window,
        });
        let (sender, receiver) = oneshot::channel();
        if state.manual {
            state.pending.push_back(sender);
        } else {
            let outcome = state.script.pop_front().unwrap_or(PrintOutcome::HandedOff);
            let _ = sender.send(outcome);
        }
        receiver
    }
}

/// Counts every touch of the export side: save dialog and file writer.
#[derive(Clone, Default)]
pub struct ExportWatch {
    chooser_calls: Arc<AtomicUsize>,
    writer_calls: Arc<AtomicUsize>,
}

impl ExportWatch {
    pub fn touches(&self) -> usize {
        self.chooser_calls.load(Ordering::SeqCst) + self.writer_calls.load(Ordering::SeqCst)
    }
}

struct WatchedChooser(Arc<AtomicUsize>);

impl PdfChooser for WatchedChooser {
    fn choose(
        &self,
        _directory: &Path,
        _suggested_name: &str,
        _window: AnyWindowHandle,
        _cx: &mut App,
    ) -> oneshot::Receiver<PdfChooserOutcome> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = oneshot::channel();
        let _ = sender.send(PdfChooserOutcome::Cancelled);
        receiver
    }
}

struct WatchedWriter {
    inner: Arc<dyn PdfWriter>,
    calls: Arc<AtomicUsize>,
}

impl PdfWriter for WatchedWriter {
    fn write_temp(
        &self,
        temp: &mut PdfTemporaryFile,
        bytes: &[u8],
    ) -> Result<(), yard_shell::PdfExportFailure> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.write_temp(temp, bytes)
    }

    fn commit_temp(
        &self,
        temp: &PdfTemporaryFile,
        target: &Path,
        overwrite: bool,
    ) -> Result<(), PdfWriteError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.commit_temp(temp, target, overwrite)
    }

    fn remove_temp(&self, temp: &PdfTemporaryFile) -> Result<(), yard_shell::PdfExportFailure> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.remove_temp(temp)
    }
}

pub fn watch_export(cx: &mut TestAppContext) -> ExportWatch {
    let watch = ExportWatch::default();
    let chooser = WatchedChooser(watch.chooser_calls.clone());
    let writer = Arc::new(WatchedWriter {
        inner: default_pdf_writer(),
        calls: watch.writer_calls.clone(),
    });
    cx.update(|cx| {
        set_pdf_chooser(cx, Box::new(chooser));
        set_pdf_writer(cx, writer);
    });
    watch
}

/// Both backends are replaced by recording seams, so nothing native can run.
pub struct Seams {
    pub pdfkit: RecordingSeam,
    pub portal: RecordingSeam,
}

impl Seams {
    pub fn total_calls(&self) -> usize {
        self.pdfkit.calls() + self.portal.calls()
    }
}

pub fn install_seams(cx: &mut TestAppContext, system: PrintSystem) -> Seams {
    let seams = Seams {
        pdfkit: RecordingSeam::new(),
        portal: RecordingSeam::new(),
    };
    let pdfkit = seams.pdfkit.clone();
    let portal = seams.portal.clone();
    cx.update(|cx| {
        set_print_system(cx, system);
        set_print_seam(cx, PrintBackend::PdfKit, Arc::new(pdfkit));
        set_print_seam(cx, PrintBackend::Portal, Arc::new(portal));
    });
    seams
}

pub fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let window = {
        let __yard_open = cx.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(640.), px(480.)));
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
}

pub fn setup_app(cx: &mut TestAppContext) -> (Extension, WindowHandle<Shell>) {
    cx.update(yard_ui::init);
    let ext = cx.update(|cx| Extension::new(cx, "notes").unwrap());
    let window = open_window(cx);
    (ext, window)
}

pub type Results = Rc<RefCell<Vec<PrintResult>>>;

pub fn start_print(
    ext: &Extension,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    document: PrintDocument,
    options: PrintOptions,
) -> Results {
    let results = Rc::new(RefCell::new(Vec::new()));
    let sink = results.clone();
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.print(document, options, window, cx, move |result, _| {
                sink.borrow_mut().push(result);
            });
        })
        .unwrap();
    results
}

pub fn sample_document(marker: &str, extra_lines: usize) -> PrintDocument {
    let mut rich = RichText::new()
        .bold(marker)
        .text("\n")
        .text("Office waffle ")
        .italic("Tiếng Việt: Phở bò")
        .text("\n");
    for idx in 1..=extra_lines {
        rich = rich.text(format!("Line-{idx:04} of {marker}\n"));
    }
    PrintDocument::from_rich_text(&rich)
}

pub fn expected_pages(document: &PrintDocument, options: PrintOptions) -> usize {
    yard_ui::print_layout::layout(document, options)
        .expect("sample document lays out")
        .page_count()
}

pub fn assert_pdf_pages(bytes: &[u8], expected: usize) {
    assert!(bytes.starts_with(b"%PDF-"), "seam must get a PDF");
    let doc = Document::load_mem(bytes).expect("PDF handed to the seam reopens with lopdf");
    assert_eq!(doc.get_pages().len(), expected, "page count of handed PDF");
}

pub fn close_window(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    AnyWindowHandle::from(window)
        .update(cx, |_, win, _| win.remove_window())
        .unwrap();
}
