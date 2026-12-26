//! Regression test for `yard_shell/printing` (#79 part B review finding 8):
//! the starting folder for `PdfDestination::Choose` is resolved off the UI
//! thread before opening the save dialog.
//!
//! # Assumed test seam (`#[doc(hidden)]`, re-exported from `yard_shell`)
//!
//! ```ignore
//! #[doc(hidden)]
//! pub trait PdfStartDirectoryResolver: Send + Sync + 'static {
//!     fn resolve(&self) -> Option<PathBuf>;
//! }
//!
//! #[doc(hidden)]
//! pub fn set_pdf_start_directory_resolver(
//!     cx: &mut App,
//!     resolver: Arc<dyn PdfStartDirectoryResolver>,
//! );
//! ```
//!
//! When installed, `choose_target` calls `resolver.resolve()` inside the
//! background task that otherwise calls `std::env::home_dir()`.

#[path = "support/printing_platform.rs"]
mod platform;

use futures::channel::oneshot;
use gpui::{AnyWindowHandle, App, WindowOptions};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread::{self, ThreadId},
};
use tempfile::TempDir;
use yard_shell::{
    Extension, PdfChooser, PdfChooserOutcome, PdfDestination, PdfExportResult,
    PdfStartDirectoryResolver, new_shell, set_pdf_chooser, set_pdf_start_directory_resolver,
};
use yard_ui::{
    RichText,
    print_layout::{PrintDocument, PrintOptions, layout},
};

struct RecordingStartDirectoryResolver {
    directory: Option<PathBuf>,
    threads: Arc<Mutex<Vec<ThreadId>>>,
}

impl RecordingStartDirectoryResolver {
    fn new(directory: Option<PathBuf>) -> (Arc<Self>, Arc<Mutex<Vec<ThreadId>>>) {
        let threads = Arc::new(Mutex::new(Vec::new()));
        let resolver = Arc::new(Self {
            directory,
            threads: threads.clone(),
        });
        (resolver, threads)
    }
}

impl PdfStartDirectoryResolver for RecordingStartDirectoryResolver {
    fn resolve(&self) -> Option<PathBuf> {
        self.threads.lock().unwrap().push(thread::current().id());
        self.directory.clone()
    }
}

#[derive(Clone, Default)]
struct RecordingCancelChooser {
    calls: Arc<Mutex<Vec<(PathBuf, String)>>>,
}

impl PdfChooser for RecordingCancelChooser {
    fn choose(
        &self,
        directory: &Path,
        suggested_name: &str,
        _window: AnyWindowHandle,
        _cx: &mut App,
    ) -> oneshot::Receiver<PdfChooserOutcome> {
        self.calls
            .lock()
            .unwrap()
            .push((directory.to_path_buf(), suggested_name.to_owned()));
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(PdfChooserOutcome::Cancelled);
        rx
    }
}

fn sample_document(marker: &str) -> PrintDocument {
    PrintDocument::from_rich_text(&RichText::new().text(marker))
}

#[test]
fn starting_folder_for_choose_is_resolved_off_the_ui_thread() {
    let start_dir = TempDir::new().unwrap();
    let expected_dir = start_dir.path().to_path_buf();
    let (resolver, resolver_threads) =
        RecordingStartDirectoryResolver::new(Some(expected_dir.clone()));
    let chooser = RecordingCancelChooser::default();
    let chooser_calls = chooser.calls.clone();
    let results: Arc<Mutex<Vec<PdfExportResult>>> = Arc::new(Mutex::new(Vec::new()));
    let results_out = results.clone();
    let ui_thread_slot: Arc<Mutex<Option<ThreadId>>> = Arc::new(Mutex::new(None));
    let ui_thread_out = ui_thread_slot.clone();

    platform::run_with_real_worker(move |cx, control| {
        *ui_thread_out.lock().unwrap() = Some(control.ui_thread());
        assert_eq!(thread::current().id(), control.ui_thread());

        yard_ui::init(cx);
        set_pdf_start_directory_resolver(cx, resolver);
        set_pdf_chooser(cx, Box::new(chooser));
        let ext = Extension::new(cx, "notes").unwrap();
        let open_task = cx.open_window(WindowOptions::default(), new_shell);
        let done_control = control.clone();
        cx.spawn(async move |cx| {
            let window = open_task.await.unwrap();
            let any_window = AnyWindowHandle::from(window);
            any_window
                .update(cx, |_, window, cx| {
                    ext.export_pdf(
                        sample_document("START-DIR-OFF-UI-THREAD"),
                        PrintOptions::default(),
                        PdfDestination::Choose,
                        window,
                        cx,
                        move |res, _| {
                            results_out.lock().unwrap().push(res);
                            done_control.finish();
                        },
                    );
                })
                .unwrap();
        })
        .detach();
    });

    let ui_thread = ui_thread_slot.lock().unwrap().expect("recorded UI thread");
    let threads = resolver_threads.lock().unwrap().clone();
    assert_eq!(
        threads.len(),
        1,
        "Choose must resolve the starting folder exactly once"
    );
    assert_ne!(
        threads[0], ui_thread,
        "starting folder lookup must run off the UI thread (got UI thread {ui_thread:?})"
    );

    let calls = chooser_calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].1, "Document.pdf");
    #[cfg(not(windows))]
    assert_eq!(
        calls[0].0, expected_dir,
        "resolved starting folder must be passed to the chooser"
    );
    assert_eq!(*results.lock().unwrap(), vec![PdfExportResult::Cancelled]);
}

#[test]
fn given_path_does_not_resolve_starting_folder() {
    let temp_dir = TempDir::new().unwrap();
    let target = temp_dir.path().join("given-no-start-dir.pdf");
    let (resolver, resolver_threads) =
        RecordingStartDirectoryResolver::new(Some(temp_dir.path().to_path_buf()));
    let options = PrintOptions::default();
    let doc = sample_document("GIVEN-NO-START-DIR");
    let expected_pages = layout(&doc, options).unwrap().page_count();
    let results: Arc<Mutex<Vec<PdfExportResult>>> = Arc::new(Mutex::new(Vec::new()));
    let results_out = results.clone();

    let target_in_app = target.clone();
    platform::run_with_real_worker(move |cx, control| {
        yard_ui::init(cx);
        set_pdf_start_directory_resolver(cx, resolver);
        let ext = Extension::new(cx, "notes").unwrap();
        let open_task = cx.open_window(WindowOptions::default(), new_shell);
        let done_control = control.clone();
        cx.spawn(async move |cx| {
            let window = open_task.await.unwrap();
            let any_window = AnyWindowHandle::from(window);
            any_window
                .update(cx, |_, window, cx| {
                    ext.export_pdf(
                        doc,
                        options,
                        PdfDestination::Path(target_in_app),
                        window,
                        cx,
                        move |res, _| {
                            results_out.lock().unwrap().push(res);
                            done_control.finish();
                        },
                    );
                })
                .unwrap();
        })
        .detach();
    });

    assert!(
        resolver_threads.lock().unwrap().is_empty(),
        "PdfDestination::Path must never resolve the starting folder"
    );
    assert_eq!(
        *results.lock().unwrap(),
        vec![PdfExportResult::Saved {
            pages: expected_pages,
        }]
    );
    assert!(target.exists());
}
