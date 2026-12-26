//! Functional, seam, atomic-write, window-lifetime, headless, and `lopdf`
//! reopening tests for `yard_shell/printing` (#79 part B: PDF export through
//! the save dialog).
//!
//! # Dev-dependencies the coder must add to `crates/yard_shell/Cargo.toml`
//!
//! ```toml
//! [dev-dependencies]
//! lopdf = { version = "0.44", default-features = false }
//! ```
//!
//! (Already locked in `Cargo.lock` from part A.)
//!
//! # Assumed public API and test seams in `yard_shell`
//!
//! Implemented in `crates/yard_shell/src/printing.rs` and re-exported at
//! the crate root, plus a save-dialog variant in `yard_shell/file_dialog`
//! that does not log the chosen path or native error text:
//!
//! - `Extension::export_pdf(&self, document: yard_ui::print_layout::PrintDocument, options: yard_ui::print_layout::PrintOptions, destination: PdfDestination, window: &mut Window, cx: &mut App, done: impl FnOnce(PdfExportResult, &mut App) + 'static)`
//! - `PdfDestination` (`Clone`, `PartialEq`, `Eq`, redacted `Debug` that never
//!   prints the path):
//!   - `PdfDestination::Choose` — opens the save dialog suggesting
//!     `"Document.pdf"` and replaces any existing file the user approves.
//!   - `PdfDestination::Path(PathBuf)` — caller-owned path; created new and
//!     never overwritten (an existing file refuses with
//!     `PdfExportRefused::AlreadyExists`).
//! - `PdfExportResult` (`Clone`, `Copy`, `Debug`, `PartialEq`, `Eq`):
//!   - `PdfExportResult::Saved { pages: usize }`
//!   - `PdfExportResult::Cancelled`
//!   - `PdfExportResult::Unavailable`
//!   - `PdfExportResult::Refused(PdfExportRefused)`
//!   - `PdfExportResult::Failed(PdfExportFailure)`
//! - `PdfExportRefused` (`Clone`, `Copy`, `Debug`, `PartialEq`, `Eq`, `Display`,
//!   `std::error::Error`; privacy-safe `Display` containing no document text,
//!   file name, or path):
//!   - `PdfExportRefused::Layout(yard_ui::print_layout::Refused)`
//!   - `PdfExportRefused::AlreadyExists`
//!   - `PdfExportRefused::InvalidPath`
//! - `PdfExportFailure` (`Clone`, `Copy`, `Debug`, `PartialEq`, `Eq`, `Display`,
//!   `std::error::Error`; privacy-safe `Display` containing no file name, path,
//!   or native error text):
//!   - `PdfExportFailure::Dialog`
//!   - `PdfExportFailure::Write`
//!   - `PdfExportFailure::Move`
//!
//! # Hidden test seams (`#[doc(hidden)]`, re-exported from `yard_shell`)
//!
//! - Save-dialog chooser seam:
//!   - `PdfChooserOutcome::{Chosen(PathBuf), Approved { path, approval }, Cancelled, Unavailable, Failed}`
//!   - `pub trait PdfChooser: 'static { fn choose(&self, directory: &Path, suggested_name: &str, window: AnyWindowHandle, cx: &mut App) -> futures::channel::oneshot::Receiver<PdfChooserOutcome>; }`
//!   - `pub fn set_pdf_chooser(cx: &mut App, chooser: Box<dyn PdfChooser>)`
//!   - Default (when unset): opens the save dialog through `yard_shell/file_dialog`'s
//!     non-logging save variant (`cx.prompt_for_new_path(..., Some("Document.pdf"))`),
//!     making no native OS call in headless GPUI tests.
//! - Atomic file-writer seam:
//!   - `PdfWriteError::{AlreadyExists, Failed(PdfExportFailure)}`
//!   - `pub trait PdfWriter: Send + Sync + 'static {`
//!     `fn write_temp(&self, temp: &mut PdfTemporaryFile, bytes: &[u8]) -> Result<(), PdfExportFailure>;`
//!     `fn commit_temp(&self, temp: &PdfTemporaryFile, target: &Path, overwrite: bool) -> Result<(), PdfWriteError>;`
//!     `fn remove_temp(&self, temp: &PdfTemporaryFile) -> Result<(), PdfExportFailure>;`
//!     `}`
//!   - `pub fn default_pdf_writer() -> Arc<dyn PdfWriter>`
//!   - `pub fn set_pdf_writer(cx: &mut App, writer: Arc<dyn PdfWriter>)`
//!   - `yard_shell/printing` chooses a unique temporary path beside `target`
//!     (same parent directory, distinct name), writes the PDF through
//!     `write_temp`, moves it into place through `commit_temp`, and calls
//!     `remove_temp` whenever `write_temp` or `commit_temp` returns an error.
//! - Print-adapter seam (to verify export never touches printing):
//!   - `pub trait PrintAdapter: Send + Sync + 'static { fn print(&self, pdf_bytes: &[u8], window: AnyWindowHandle); }`
//!   - `pub fn set_print_adapter(cx: &mut App, adapter: Arc<dyn PrintAdapter>)`
//!
//! # Behavioral rules asserted
//!
//! - `done` is invoked **exactly once** for every call to `ext.export_pdf`.
//! - Part A layout refusals (`UnsupportedGlyph`, `UnsupportedScript`) refuse
//!   before opening the save dialog or writing any file.
//! - Closing the originating window before the save dialog answers cancels the
//!   pending export once with `PdfExportResult::Cancelled` and ignores any late
//!   dialog answer (writing nothing and never calling `done` a second time).
//! - Closing an unrelated window does not cancel another window's pending export.
//! - `ext.export_pdf` never touches the installed `PrintAdapter`.

use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, App, AppContext as _, TestAppContext, WindowHandle, WindowOptions, px, size,
};
use lopdf::{Document, Object, ObjectId};
use std::{
    cell::RefCell,
    collections::VecDeque,
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use tempfile::TempDir;
use yard_shell::{
    Extension, PdfChooser, PdfChooserOutcome, PdfDestination, PdfExportFailure, PdfExportRefused,
    PdfExportResult, PdfOverwriteApproval, PdfTemporaryFile, PdfWriteError, PdfWriter,
    PrintAdapter, Shell, default_pdf_writer, new_shell, set_pdf_chooser, set_pdf_writer,
    set_print_adapter,
};
use yard_ui::{
    RichText,
    print_layout::{Paper, PrintDocument, PrintOptions, Refused, layout},
};

const PT_TOLERANCE: f32 = 0.05;

#[derive(Clone, Debug)]
struct ChooseCall {
    #[allow(dead_code)]
    directory: PathBuf,
    suggested_name: String,
    window: AnyWindowHandle,
}

#[derive(Default)]
struct ChooserState {
    calls: Vec<ChooseCall>,
    immediate: VecDeque<PdfChooserOutcome>,
    manual: bool,
    pending: VecDeque<oneshot::Sender<PdfChooserOutcome>>,
}

#[derive(Clone, Default)]
struct RecordingChooser {
    state: Arc<Mutex<ChooserState>>,
}

impl RecordingChooser {
    fn new() -> Self {
        Self::default()
    }

    fn push_outcome(&self, outcome: PdfChooserOutcome) {
        self.state.lock().unwrap().immediate.push_back(outcome);
    }

    fn set_manual(&self, manual: bool) {
        self.state.lock().unwrap().manual = manual;
    }

    fn take_pending(&self) -> Option<oneshot::Sender<PdfChooserOutcome>> {
        self.state.lock().unwrap().pending.pop_front()
    }

    fn calls(&self) -> Vec<ChooseCall> {
        self.state.lock().unwrap().calls.clone()
    }

    fn clear_calls(&self) {
        self.state.lock().unwrap().calls.clear();
    }
}

impl PdfChooser for RecordingChooser {
    fn choose(
        &self,
        directory: &Path,
        suggested_name: &str,
        window: AnyWindowHandle,
        _cx: &mut App,
    ) -> oneshot::Receiver<PdfChooserOutcome> {
        let mut state = self.state.lock().unwrap();
        state.calls.push(ChooseCall {
            directory: directory.to_path_buf(),
            suggested_name: suggested_name.to_owned(),
            window,
        });
        let (tx, rx) = oneshot::channel();
        if state.manual {
            state.pending.push_back(tx);
        } else if let Some(outcome) = state.immediate.pop_front() {
            let _ = tx.send(outcome);
        } else {
            // Leaving `tx` dropped simulates a dialog dismissed without answering.
        }
        rx
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum WriterEvent {
    Write {
        temp_path: PathBuf,
        byte_len: usize,
    },
    Commit {
        temp_path: PathBuf,
        target: PathBuf,
        overwrite: bool,
        target_existed_before_commit: bool,
        target_bytes_before_commit: Option<Vec<u8>>,
        temp_existed_before_commit: bool,
    },
    Remove {
        temp_path: PathBuf,
    },
}

#[derive(Default)]
struct WriterState {
    events: Vec<WriterEvent>,
    fail_next_write: Option<PdfExportFailure>,
    write_partial_garbage_on_fail: bool,
    fail_next_commit: Option<PdfWriteError>,
    create_racing_file_on_write: Option<(PathBuf, Vec<u8>)>,
}

struct RecordingWriter {
    inner: Arc<dyn PdfWriter>,
    state: Arc<Mutex<WriterState>>,
}

impl RecordingWriter {
    fn wrapping_default() -> (Arc<Self>, Arc<Mutex<WriterState>>) {
        let state = Arc::new(Mutex::new(WriterState::default()));
        let writer = Arc::new(Self {
            inner: default_pdf_writer(),
            state: state.clone(),
        });
        (writer, state)
    }
}

impl PdfWriter for RecordingWriter {
    fn write_temp(
        &self,
        temp: &mut PdfTemporaryFile,
        bytes: &[u8],
    ) -> Result<(), PdfExportFailure> {
        let (fail, write_garbage, racing_file) = {
            let mut state = self.state.lock().unwrap();
            state.events.push(WriterEvent::Write {
                temp_path: temp.path().to_path_buf(),
                byte_len: bytes.len(),
            });
            (
                state.fail_next_write.take(),
                state.write_partial_garbage_on_fail,
                state.create_racing_file_on_write.take(),
            )
        };
        if let Some((path, content)) = racing_file {
            fs::write(&path, &content).expect("create concurrent file at target path");
        }
        if let Some(err) = fail {
            if write_garbage {
                temp.file()
                    .write_all(b"%PDF-1.7 PARTIAL GARBAGE")
                    .expect("write partial temp file");
            }
            return Err(err);
        }
        self.inner.write_temp(temp, bytes)
    }

    fn commit_temp(
        &self,
        temp: &PdfTemporaryFile,
        target: &Path,
        overwrite: bool,
    ) -> Result<(), PdfWriteError> {
        let target_existed_before_commit = target.exists();
        let target_bytes_before_commit = target_existed_before_commit
            .then(|| fs::read(target).ok())
            .flatten();
        let temp_existed_before_commit = temp.path().exists();

        let fail = {
            let mut state = self.state.lock().unwrap();
            state.events.push(WriterEvent::Commit {
                temp_path: temp.path().to_path_buf(),
                target: target.to_path_buf(),
                overwrite,
                target_existed_before_commit,
                target_bytes_before_commit,
                temp_existed_before_commit,
            });
            state.fail_next_commit.take()
        };
        if let Some(err) = fail {
            return Err(err);
        }
        self.inner.commit_temp(temp, target, overwrite)
    }

    fn remove_temp(&self, temp: &PdfTemporaryFile) -> Result<(), PdfExportFailure> {
        self.state.lock().unwrap().events.push(WriterEvent::Remove {
            temp_path: temp.path().to_path_buf(),
        });
        self.inner.remove_temp(temp)
    }
}

#[derive(Clone, Default)]
struct RecordingPrintAdapter {
    calls: Arc<AtomicUsize>,
}

impl RecordingPrintAdapter {
    fn new() -> Self {
        Self::default()
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl PrintAdapter for RecordingPrintAdapter {
    fn print(&self, _pdf_bytes: &[u8], _window: AnyWindowHandle) {
        self.calls.fetch_add(1, Ordering::SeqCst);
    }
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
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

fn setup_app(cx: &mut TestAppContext) -> (Extension, WindowHandle<Shell>) {
    cx.update(yard_ui::init);
    let ext = cx.update(|cx| Extension::new(cx, "notes").unwrap());
    let window = open_window(cx);
    (ext, window)
}

fn start_export(
    ext: &Extension,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    document: PrintDocument,
    options: PrintOptions,
    destination: PdfDestination,
) -> Rc<RefCell<Vec<PdfExportResult>>> {
    let results = Rc::new(RefCell::new(Vec::new()));
    let sink = results.clone();
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.export_pdf(document, options, destination, window, cx, move |res, _| {
                sink.borrow_mut().push(res);
            });
        })
        .unwrap();
    results
}

fn sample_document(marker: &str, extra_lines: usize) -> PrintDocument {
    let mut rich = RichText::new()
        .bold(marker)
        .text("\n")
        .text("Office waffle ")
        .italic("Tiếng Việt: Phở bò")
        .text(" ")
        .code("let ok = true;")
        .text("\n");
    for idx in 1..=extra_lines {
        rich = rich.text(format!("Line-{idx:04} of {marker}\n"));
    }
    PrintDocument::from_rich_text(&rich)
}

fn dir_entries(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .expect("read export directory")
        .map(|entry| entry.expect("dir entry").path())
        .collect();
    entries.sort();
    entries
}

fn approved_overwrite(path: &Path) -> PdfChooserOutcome {
    PdfChooserOutcome::Approved {
        path: path.to_path_buf(),
        approval: PdfOverwriteApproval::capture(path).expect("capture approved file identity"),
    }
}

fn assert_staging_dir_removed(temp_path: &Path, target: &Path) {
    let staging = temp_path
        .parent()
        .expect("temp file has a staging directory");
    assert_eq!(staging.parent(), target.parent());
    assert!(
        !staging.exists(),
        "temporary staging directory must be removed"
    );
}

fn pdf_number(obj: &Object) -> Option<f32> {
    match obj {
        Object::Real(v) => Some(*v),
        Object::Integer(v) => Some(*v as f32),
        _ => None,
    }
}

fn page_mediabox(doc: &Document, page_id: ObjectId) -> [f32; 4] {
    let mut current = doc.get_dictionary(page_id).expect("page dictionary");
    loop {
        if let Ok(box_obj) = current.get(b"MediaBox") {
            let array = doc
                .dereference(box_obj)
                .expect("MediaBox ref")
                .1
                .as_array()
                .expect("MediaBox array");
            assert_eq!(array.len(), 4);
            return [
                pdf_number(&array[0]).expect("x0"),
                pdf_number(&array[1]).expect("y0"),
                pdf_number(&array[2]).expect("x1"),
                pdf_number(&array[3]).expect("y1"),
            ];
        }
        let parent = current.get(b"Parent").expect("page Parent");
        current = doc
            .dereference(parent)
            .expect("Parent ref")
            .1
            .as_dict()
            .expect("Parent dict");
    }
}

fn reopen_and_assert_pdf(
    path: &Path,
    expected_pages: usize,
    paper: Paper,
    expected_snippets: &[&str],
) {
    let bytes = fs::read(path).expect("read exported PDF from disk");
    assert!(
        bytes.starts_with(b"%PDF-"),
        "exported file must start with %PDF- header"
    );
    let doc = Document::load_mem(&bytes).expect("exported PDF must reopen cleanly with lopdf");
    let pages: Vec<(u32, ObjectId)> = doc.get_pages().into_iter().collect();
    assert_eq!(
        pages.len(),
        expected_pages,
        "reopened PDF page count must match Saved {{ pages }}"
    );

    let (expected_w, expected_h) = paper.size_pt();
    let mut all_text = String::new();
    for (page_num, page_id) in pages {
        let [x0, y0, x1, y1] = page_mediabox(&doc, page_id);
        assert!((x0 - 0.0).abs() <= PT_TOLERANCE, "MediaBox x0={x0}");
        assert!((y0 - 0.0).abs() <= PT_TOLERANCE, "MediaBox y0={y0}");
        assert!(
            (x1 - expected_w).abs() <= PT_TOLERANCE,
            "MediaBox x1={x1}, expected {expected_w} for {paper:?}"
        );
        assert!(
            (y1 - expected_h).abs() <= PT_TOLERANCE,
            "MediaBox y1={y1}, expected {expected_h} for {paper:?}"
        );
        let text = doc
            .extract_text(&[page_num])
            .unwrap_or_else(|err| panic!("lopdf extract_text failed on page {page_num}: {err}"));
        all_text.push_str(&text);
        all_text.push('\n');
    }

    for snippet in expected_snippets {
        assert!(
            all_text.contains(snippet),
            "reopened PDF text must contain {snippet:?}, extracted:\n{all_text}"
        );
    }
}

#[gpui::test]
fn choose_suggests_document_pdf_writes_temp_beside_and_reopens_with_lopdf(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let chooser = RecordingChooser::new();
    let (writer, writer_state) = RecordingWriter::wrapping_default();
    let printer = RecordingPrintAdapter::new();

    cx.update(|cx| {
        set_pdf_chooser(cx, Box::new(chooser.clone()));
        set_pdf_writer(cx, writer.clone());
        set_print_adapter(cx, Arc::new(printer.clone()));
    });

    let temp_dir = TempDir::new().unwrap();
    let cases = [
        (
            "choose-a4.pdf",
            PrintOptions {
                paper: Paper::A4,
                page_numbers: false,
            },
            "MARKER-A4-EXPORT",
            60usize,
        ),
        (
            "choose-letter.pdf",
            PrintOptions {
                paper: Paper::Letter,
                page_numbers: true,
            },
            "MARKER-LETTER-EXPORT",
            60usize,
        ),
    ];

    for (file_name, options, marker, extra_lines) in cases {
        chooser.clear_calls();
        writer_state.lock().unwrap().events.clear();
        chooser.set_manual(true);

        let target = temp_dir.path().join(file_name);
        let doc = sample_document(marker, extra_lines);
        let expected_pages = layout(&doc, options).unwrap().page_count();
        assert!(
            expected_pages >= 2,
            "multi-page export test should span at least 2 pages"
        );

        let results = start_export(&ext, window, cx, doc, options, PdfDestination::Choose);
        cx.run_until_parked();

        assert!(
            results.borrow().is_empty(),
            "done must not run while the save dialog is still pending"
        );
        let calls = chooser.calls();
        assert_eq!(calls.len(), 1, "Choose must open the save dialog once");
        assert_eq!(
            calls[0].suggested_name, "Document.pdf",
            "Choose must suggest Document.pdf"
        );
        assert_eq!(
            calls[0].window,
            AnyWindowHandle::from(window),
            "Choose must pass the originating window"
        );
        assert!(
            writer_state.lock().unwrap().events.is_empty(),
            "nothing may be written before the user answers the save dialog"
        );

        let pending = chooser.take_pending().expect("save dialog must be pending");
        pending
            .send(PdfChooserOutcome::Chosen(target.clone()))
            .expect("chooser receiver is waiting");
        cx.run_until_parked();

        assert_eq!(
            *results.borrow(),
            vec![PdfExportResult::Saved {
                pages: expected_pages,
            }],
            "Choose must deliver Saved with the exact page count once"
        );

        // Verify temp-file-beside-and-move-into-place sequence.
        let events = writer_state.lock().unwrap().events.clone();
        assert_eq!(
            events.len(),
            3,
            "successful export must perform write, commit, and cleanup: {events:#?}"
        );
        let written_temp = match &events[0] {
            WriterEvent::Write {
                temp_path,
                byte_len,
            } => {
                assert_staging_dir_removed(temp_path, &target);
                assert_ne!(
                    temp_path, &target,
                    "temp file must have a distinct name from the target file"
                );
                assert!(*byte_len > 0, "written PDF bytes must be non-empty");
                temp_path.clone()
            }
            other => panic!("expected WriteTemp first, got {other:#?}"),
        };
        match &events[1] {
            WriterEvent::Commit {
                temp_path,
                target: committed_target,
                overwrite,
                temp_existed_before_commit,
                ..
            } => {
                assert_eq!(temp_path, &written_temp);
                assert_eq!(committed_target, &target);
                assert!(
                    !*overwrite,
                    "a new chooser selection must use a no-replace move"
                );
                assert!(
                    *temp_existed_before_commit,
                    "temp file must exist on disk before commit_temp moves it into place"
                );
            }
            other => panic!("expected CommitTemp second, got {other:#?}"),
        }
        assert_eq!(
            events[2],
            WriterEvent::Remove {
                temp_path: written_temp.clone()
            }
        );

        // Verify the reopened PDF has the expected pages, paper size, and text.
        reopen_and_assert_pdf(
            &target,
            expected_pages,
            options.paper,
            &[marker, "Tiếng Việt: Phở bò", "let ok = true;"],
        );

        // Running again leaves the result count at 1 and leaves no temp files.
        cx.run_until_parked();
        assert_eq!(results.borrow().len(), 1, "done must run exactly once");
        assert!(
            !written_temp.exists(),
            "temp file must not remain after commit"
        );
        assert_eq!(
            printer.calls(),
            0,
            "export_pdf must never touch the print adapter"
        );
    }

    assert_eq!(
        dir_entries(temp_dir.path()),
        vec![
            temp_dir.path().join("choose-a4.pdf"),
            temp_dir.path().join("choose-letter.pdf"),
        ],
        "no temporary files may be left behind in the target directory"
    );
}

#[gpui::test]
fn choose_approved_overwrite_replaces_existing_file_atomically(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let chooser = RecordingChooser::new();
    let (writer, writer_state) = RecordingWriter::wrapping_default();
    let printer = RecordingPrintAdapter::new();

    cx.update(|cx| {
        set_pdf_chooser(cx, Box::new(chooser.clone()));
        set_pdf_writer(cx, writer.clone());
        set_print_adapter(cx, Arc::new(printer.clone()));
    });

    let temp_dir = TempDir::new().unwrap();
    let target = temp_dir.path().join("existing.pdf");
    let old_bytes = b"OLD-FILE-SENTINEL-MUST-BE-REPLACED-ATOMICALLY";
    fs::write(&target, old_bytes).unwrap();

    chooser.push_outcome(approved_overwrite(&target));

    let options = PrintOptions::default();
    let doc = sample_document("NEW-OVERWRITTEN-PDF", 4);
    let expected_pages = layout(&doc, options).unwrap().page_count();

    let results = start_export(&ext, window, cx, doc, options, PdfDestination::Choose);
    cx.run_until_parked();

    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Saved {
            pages: expected_pages,
        }]
    );

    // Before commit_temp moved the temp file into place, the old target still
    // held its original bytes while the temp file already existed beside it.
    let events = writer_state.lock().unwrap().events.clone();
    assert_eq!(events.len(), 3, "{events:#?}");
    match &events[1] {
        WriterEvent::Commit {
            temp_path,
            target: committed_target,
            overwrite,
            target_existed_before_commit,
            target_bytes_before_commit,
            temp_existed_before_commit,
        } => {
            assert_eq!(committed_target, &target);
            assert_staging_dir_removed(temp_path, &target);
            assert_ne!(temp_path, &target);
            assert!(*overwrite);
            assert!(*target_existed_before_commit);
            assert_eq!(
                target_bytes_before_commit.as_deref(),
                Some(old_bytes.as_slice()),
                "old file must remain untouched until the temp file is moved into place"
            );
            assert!(*temp_existed_before_commit);
        }
        other => panic!("expected CommitTemp, got {other:#?}"),
    }

    reopen_and_assert_pdf(
        &target,
        expected_pages,
        options.paper,
        &["NEW-OVERWRITTEN-PDF"],
    );
    assert_eq!(
        dir_entries(temp_dir.path()),
        vec![target],
        "approved overwrite must leave only the target file and no temp files"
    );
    assert_eq!(printer.calls(), 0);
}

#[gpui::test]
fn given_path_creates_new_file_without_opening_dialog_and_reopens_with_lopdf(
    cx: &mut TestAppContext,
) {
    let (ext, window) = setup_app(cx);
    let chooser = RecordingChooser::new();
    let (writer, writer_state) = RecordingWriter::wrapping_default();
    let printer = RecordingPrintAdapter::new();

    cx.update(|cx| {
        set_pdf_chooser(cx, Box::new(chooser.clone()));
        set_pdf_writer(cx, writer.clone());
        set_print_adapter(cx, Arc::new(printer.clone()));
    });

    let temp_dir = TempDir::new().unwrap();
    let target = temp_dir.path().join("caller-owned.pdf");
    let options = PrintOptions {
        paper: Paper::Letter,
        page_numbers: true,
    };
    let doc = sample_document("GIVEN-PATH-REPORT", 55);
    let expected_pages = layout(&doc, options).unwrap().page_count();
    assert!(expected_pages >= 2);

    let results = start_export(
        &ext,
        window,
        cx,
        doc,
        options,
        PdfDestination::Path(target.clone()),
    );
    cx.run_until_parked();

    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Saved {
            pages: expected_pages,
        }]
    );
    assert!(
        chooser.calls().is_empty(),
        "a given path must never open the save dialog"
    );
    assert!(!cx.did_prompt_for_new_path());

    let events = writer_state.lock().unwrap().events.clone();
    assert_eq!(events.len(), 3, "{events:#?}");
    match &events[0] {
        WriterEvent::Write { temp_path, .. } => {
            assert_staging_dir_removed(temp_path, &target);
            assert_ne!(temp_path, &target);
        }
        other => panic!("expected WriteTemp, got {other:#?}"),
    }
    match &events[1] {
        WriterEvent::Commit {
            target: committed_target,
            overwrite,
            ..
        } => {
            assert_eq!(committed_target, &target);
            assert!(
                !*overwrite,
                "a given path must commit with overwrite=false (create new, never overwrite)"
            );
        }
        other => panic!("expected CommitTemp, got {other:#?}"),
    }

    reopen_and_assert_pdf(
        &target,
        expected_pages,
        options.paper,
        &["GIVEN-PATH-REPORT", "Tiếng Việt: Phở bò"],
    );
    assert_eq!(dir_entries(temp_dir.path()), vec![target]);
    assert_eq!(printer.calls(), 0);
}

#[gpui::test]
fn given_path_refuses_existing_file_directory_invalid_path_and_race_without_overwriting(
    cx: &mut TestAppContext,
) {
    let (ext, window) = setup_app(cx);
    let chooser = RecordingChooser::new();
    let (writer, writer_state) = RecordingWriter::wrapping_default();
    let printer = RecordingPrintAdapter::new();

    cx.update(|cx| {
        set_pdf_chooser(cx, Box::new(chooser.clone()));
        set_pdf_writer(cx, writer.clone());
        set_print_adapter(cx, Arc::new(printer.clone()));
    });

    let temp_dir = TempDir::new().unwrap();

    // 1. Existing file at given path is refused and never overwritten.
    let existing = temp_dir.path().join("already-there.pdf");
    let original_bytes = b"ORIGINAL-CONTENT-MUST-STAY-INTACT";
    fs::write(&existing, original_bytes).unwrap();

    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("SHOULD-NOT-OVERWRITE", 2),
        PrintOptions::default(),
        PdfDestination::Path(existing.clone()),
    );
    cx.run_until_parked();

    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Refused(PdfExportRefused::AlreadyExists)],
        "an existing file at a given path must refuse with AlreadyExists once"
    );
    assert_eq!(
        fs::read(&existing).unwrap(),
        original_bytes,
        "refused overwrite must leave the existing file byte-for-byte intact"
    );
    assert!(chooser.calls().is_empty());
    assert_eq!(
        dir_entries(temp_dir.path()),
        vec![existing.clone()],
        "no temp files may remain after refusing an existing path"
    );

    // 2. Existing directory at given path is refused.
    let subdir = temp_dir.path().join("existing-subdir");
    fs::create_dir(&subdir).unwrap();
    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("DIR-TARGET", 1),
        PrintOptions::default(),
        PdfDestination::Path(subdir.clone()),
    );
    cx.run_until_parked();
    assert_eq!(results.borrow().len(), 1);
    assert!(
        matches!(results.borrow()[0], PdfExportResult::Refused(_)),
        "passing an existing directory as a given path must refuse, got {:?}",
        results.borrow()[0]
    );
    assert!(subdir.is_dir());

    // 3. Empty path is refused as InvalidPath.
    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("EMPTY-PATH", 1),
        PrintOptions::default(),
        PdfDestination::Path(PathBuf::new()),
    );
    cx.run_until_parked();
    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Refused(PdfExportRefused::InvalidPath)]
    );

    // 4. Race condition: target does not exist when export starts, appears while
    //    the temp file is being written. Atomic commit with overwrite=false must
    //    refuse, clean up the temp file, and leave the racing file intact.
    writer_state.lock().unwrap().events.clear();
    let raced = temp_dir.path().join("raced-target.pdf");
    let raced_bytes = b"CONCURRENTLY-CREATED-FILE";
    writer_state.lock().unwrap().create_racing_file_on_write =
        Some((raced.clone(), raced_bytes.to_vec()));

    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("RACED-EXPORT", 2),
        PrintOptions::default(),
        PdfDestination::Path(raced.clone()),
    );
    cx.run_until_parked();

    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Refused(PdfExportRefused::AlreadyExists)],
        "a concurrent file appearing before commit must still refuse with AlreadyExists"
    );
    assert_eq!(
        fs::read(&raced).unwrap(),
        raced_bytes,
        "concurrently created file must not be overwritten"
    );
    let events = writer_state.lock().unwrap().events.clone();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, WriterEvent::Remove { .. })),
        "refused commit must remove its temporary file: {events:#?}"
    );
    assert_eq!(
        dir_entries(temp_dir.path()),
        vec![existing, subdir, raced],
        "no temp files may remain after a raced AlreadyExists refusal"
    );
    assert_eq!(printer.calls(), 0);
}

#[gpui::test]
fn cancel_gives_cancelled_once_and_writes_nothing(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let chooser = RecordingChooser::new();
    let (writer, writer_state) = RecordingWriter::wrapping_default();
    let printer = RecordingPrintAdapter::new();

    cx.update(|cx| {
        set_pdf_chooser(cx, Box::new(chooser.clone()));
        set_pdf_writer(cx, writer.clone());
        set_print_adapter(cx, Arc::new(printer.clone()));
    });

    // 1. Explicit Cancelled outcome from the save dialog.
    chooser.push_outcome(PdfChooserOutcome::Cancelled);
    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("CANCELLED-DOC", 2),
        PrintOptions::default(),
        PdfDestination::Choose,
    );
    cx.run_until_parked();

    assert_eq!(*results.borrow(), vec![PdfExportResult::Cancelled]);
    assert!(
        writer_state.lock().unwrap().events.is_empty(),
        "cancelling must write nothing"
    );
    assert_eq!(chooser.calls().len(), 1);
    assert_eq!(chooser.calls()[0].suggested_name, "Document.pdf");

    // 2. Dialog sender dropped without answering also delivers Cancelled once.
    chooser.clear_calls();
    chooser.set_manual(true);
    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("DROPPED-DIALOG-DOC", 2),
        PrintOptions::default(),
        PdfDestination::Choose,
    );
    cx.run_until_parked();
    assert!(results.borrow().is_empty());

    let pending = chooser.take_pending().expect("pending dialog");
    drop(pending);
    cx.run_until_parked();

    assert_eq!(*results.borrow(), vec![PdfExportResult::Cancelled]);
    assert!(writer_state.lock().unwrap().events.is_empty());
    assert_eq!(printer.calls(), 0);
}

#[gpui::test]
fn unavailable_chooser_gives_unavailable_once_and_writes_nothing(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let chooser = RecordingChooser::new();
    let (writer, writer_state) = RecordingWriter::wrapping_default();
    let printer = RecordingPrintAdapter::new();

    cx.update(|cx| {
        set_pdf_chooser(cx, Box::new(chooser.clone()));
        set_pdf_writer(cx, writer.clone());
        set_print_adapter(cx, Arc::new(printer.clone()));
    });

    chooser.push_outcome(PdfChooserOutcome::Unavailable);
    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("UNAVAILABLE-DIALOG", 2),
        PrintOptions::default(),
        PdfDestination::Choose,
    );
    cx.run_until_parked();

    assert_eq!(*results.borrow(), vec![PdfExportResult::Unavailable]);
    assert!(writer_state.lock().unwrap().events.is_empty());
    assert_eq!(printer.calls(), 0);

    cx.run_until_parked();
    assert_eq!(results.borrow().len(), 1, "done must run exactly once");
}

#[gpui::test]
fn part_a_layout_refusals_deliver_refused_once_without_dialog_or_write(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let chooser = RecordingChooser::new();
    let (writer, writer_state) = RecordingWriter::wrapping_default();
    let printer = RecordingPrintAdapter::new();

    cx.update(|cx| {
        set_pdf_chooser(cx, Box::new(chooser.clone()));
        set_pdf_writer(cx, writer.clone());
        set_print_adapter(cx, Arc::new(printer.clone()));
    });

    let temp_dir = TempDir::new().unwrap();
    let refusal_cases = [
        ("Secret emoji 🚀 payload", Refused::UnsupportedGlyph),
        ("Default emoji ❌ payload", Refused::UnsupportedGlyph),
        ("Secret CJK 漢字 payload", Refused::UnsupportedGlyph),
        ("Secret RTL مرحبا payload", Refused::UnsupportedScript),
    ];

    for (idx, (bad_text, expected_refused)) in refusal_cases.into_iter().enumerate() {
        let doc = PrintDocument::from_rich_text(&RichText::new().text(bad_text));

        // Choose: must refuse BEFORE opening the save dialog.
        let choose_results = start_export(
            &ext,
            window,
            cx,
            doc.clone(),
            PrintOptions::default(),
            PdfDestination::Choose,
        );
        cx.run_until_parked();
        assert_eq!(
            *choose_results.borrow(),
            vec![PdfExportResult::Refused(PdfExportRefused::Layout(
                expected_refused
            ))],
            "Choose with {bad_text:?} must refuse with {expected_refused:?} once"
        );
        assert!(
            chooser.calls().is_empty(),
            "layout refusal must happen before opening the save dialog"
        );

        // Path: must refuse without touching the filesystem.
        let target = temp_dir.path().join(format!("refused-{idx}.pdf"));
        let path_results = start_export(
            &ext,
            window,
            cx,
            doc,
            PrintOptions::default(),
            PdfDestination::Path(target.clone()),
        );
        cx.run_until_parked();
        assert_eq!(
            *path_results.borrow(),
            vec![PdfExportResult::Refused(PdfExportRefused::Layout(
                expected_refused
            ))]
        );
        assert!(
            !target.exists(),
            "refused export must not create target file"
        );

        let display = PdfExportRefused::Layout(expected_refused).to_string();
        assert!(!display.is_empty(), "refusal Display must be non-empty");
        assert!(
            !display.contains(bad_text),
            "refusal Display must never leak document text: {display:?}"
        );
    }

    assert!(writer_state.lock().unwrap().events.is_empty());
    assert!(dir_entries(temp_dir.path()).is_empty());
    assert_eq!(printer.calls(), 0);
}

#[gpui::test]
fn failed_dialog_write_and_move_leave_old_file_untouched_and_no_temp_files_behind(
    cx: &mut TestAppContext,
) {
    let (ext, window) = setup_app(cx);
    let chooser = RecordingChooser::new();
    let (writer, writer_state) = RecordingWriter::wrapping_default();
    let printer = RecordingPrintAdapter::new();

    cx.update(|cx| {
        set_pdf_chooser(cx, Box::new(chooser.clone()));
        set_pdf_writer(cx, writer.clone());
        set_print_adapter(cx, Arc::new(printer.clone()));
    });

    let temp_dir = TempDir::new().unwrap();

    // 1. Save dialog failure delivers Failed(Dialog) once and writes nothing.
    chooser.push_outcome(PdfChooserOutcome::Failed);
    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("DIALOG-FAILURE", 2),
        PrintOptions::default(),
        PdfDestination::Choose,
    );
    cx.run_until_parked();
    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Failed(PdfExportFailure::Dialog)]
    );
    assert!(writer_state.lock().unwrap().events.is_empty());

    // 2. Write failure during approved overwrite (with partial garbage written to
    //    temp file) leaves the old file intact and cleans up the temp file.
    let existing = temp_dir.path().join("precious.pdf");
    let original_bytes = b"PRECIOUS-EXISTING-PDF-BYTES-DO-NOT-CORRUPT";
    fs::write(&existing, original_bytes).unwrap();

    chooser.push_outcome(approved_overwrite(&existing));
    {
        let mut state = writer_state.lock().unwrap();
        state.events.clear();
        state.fail_next_write = Some(PdfExportFailure::Write);
        state.write_partial_garbage_on_fail = true;
    }

    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("FAIL-AT-WRITE", 2),
        PrintOptions::default(),
        PdfDestination::Choose,
    );
    cx.run_until_parked();

    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Failed(PdfExportFailure::Write)]
    );
    assert_eq!(
        fs::read(&existing).unwrap(),
        original_bytes,
        "failed temp write must leave the existing file completely untouched"
    );
    let events = writer_state.lock().unwrap().events.clone();
    assert_eq!(
        events.len(),
        2,
        "failed write_temp must invoke remove_temp and skip commit_temp: {events:#?}"
    );
    let temp_from_write = match &events[0] {
        WriterEvent::Write { temp_path, .. } => {
            assert_staging_dir_removed(temp_path, &existing);
            assert_ne!(temp_path, &existing);
            temp_path.clone()
        }
        other => panic!("expected WriteTemp, got {other:#?}"),
    };
    assert_eq!(
        events[1],
        WriterEvent::Remove {
            temp_path: temp_from_write.clone(),
        },
        "failed write_temp must remove the exact temp file it started writing"
    );
    assert!(!temp_from_write.exists());
    assert_eq!(
        dir_entries(temp_dir.path()),
        vec![existing.clone()],
        "no temp file may remain after a failed write"
    );

    // 3. Move/commit failure after write_temp succeeded leaves the old file intact
    //    and removes the temp file beside it.
    chooser.push_outcome(approved_overwrite(&existing));
    {
        let mut state = writer_state.lock().unwrap();
        state.events.clear();
        state.write_partial_garbage_on_fail = false;
        state.fail_next_commit = Some(PdfWriteError::Failed(PdfExportFailure::Move));
    }

    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("FAIL-AT-MOVE", 2),
        PrintOptions::default(),
        PdfDestination::Choose,
    );
    cx.run_until_parked();

    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Failed(PdfExportFailure::Move)]
    );
    assert_eq!(
        fs::read(&existing).unwrap(),
        original_bytes,
        "failed move into place must leave the existing file untouched"
    );
    let events = writer_state.lock().unwrap().events.clone();
    assert_eq!(
        events.len(),
        3,
        "failed commit_temp must run write_temp -> commit_temp -> remove_temp: {events:#?}"
    );
    let temp_from_move = match &events[0] {
        WriterEvent::Write { temp_path, .. } => temp_path.clone(),
        other => panic!("expected WriteTemp, got {other:#?}"),
    };
    assert_eq!(
        events[2],
        WriterEvent::Remove {
            temp_path: temp_from_move.clone(),
        }
    );
    assert!(!temp_from_move.exists());
    assert_eq!(
        dir_entries(temp_dir.path()),
        vec![existing.clone()],
        "no temp file may remain after a failed move"
    );

    // 4. Failed write on a new given path leaves no target file and no temp file.
    let new_target = temp_dir.path().join("never-created.pdf");
    {
        let mut state = writer_state.lock().unwrap();
        state.events.clear();
        state.fail_next_commit = Some(PdfWriteError::Failed(PdfExportFailure::Move));
    }
    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("FAIL-NEW-PATH", 2),
        PrintOptions::default(),
        PdfDestination::Path(new_target.clone()),
    );
    cx.run_until_parked();
    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Failed(PdfExportFailure::Move)]
    );
    assert!(!new_target.exists());
    assert_eq!(dir_entries(temp_dir.path()), vec![existing]);

    // 5. Real filesystem failure (missing parent directory) via default writer.
    let missing_parent_target = temp_dir
        .path()
        .join("no-such-folder")
        .join("cannot-create.pdf");
    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("MISSING-PARENT", 2),
        PrintOptions::default(),
        PdfDestination::Path(missing_parent_target.clone()),
    );
    cx.run_until_parked();
    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Failed(PdfExportFailure::Write)]
    );
    assert!(!missing_parent_target.exists());

    for failure in [
        PdfExportFailure::Dialog,
        PdfExportFailure::Write,
        PdfExportFailure::Move,
    ] {
        let display = failure.to_string();
        assert!(!display.is_empty(), "failure Display must be non-empty");
        assert!(!display.contains("precious.pdf"));
        assert!(!display.contains("no-such-folder"));
    }
    assert_eq!(printer.calls(), 0);
}

#[gpui::test]
fn closing_window_before_dialog_answers_cancels_once_and_ignores_late_answer(
    cx: &mut TestAppContext,
) {
    let (ext, window_a) = setup_app(cx);
    let chooser = RecordingChooser::new();
    let (writer, writer_state) = RecordingWriter::wrapping_default();
    let printer = RecordingPrintAdapter::new();

    cx.update(|cx| {
        set_pdf_chooser(cx, Box::new(chooser.clone()));
        set_pdf_writer(cx, writer.clone());
        set_print_adapter(cx, Arc::new(printer.clone()));
    });

    let temp_dir = TempDir::new().unwrap();

    // 1. Close window_a while its save dialog is pending, then deliver a late Chosen(path).
    chooser.set_manual(true);
    let target = temp_dir.path().join("late-answer.pdf");
    let results = start_export(
        &ext,
        window_a,
        cx,
        sample_document("CLOSED-WINDOW-NEW", 2),
        PrintOptions::default(),
        PdfDestination::Choose,
    );
    cx.run_until_parked();
    assert!(results.borrow().is_empty());
    let late_sender = chooser.take_pending().expect("pending dialog for window_a");

    AnyWindowHandle::from(window_a)
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Cancelled],
        "closing the window before the dialog answers must deliver Cancelled once"
    );

    // Late dialog answer must NOT write the file and must NOT call done again.
    let _ = late_sender.send(PdfChooserOutcome::Chosen(target.clone()));
    cx.run_until_parked();

    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Cancelled],
        "late dialog answer after window close must never invoke done a second time"
    );
    assert!(
        writer_state.lock().unwrap().events.is_empty(),
        "late dialog answer after window close must not write anything"
    );
    assert!(!target.exists());

    // 2. Late Chosen(existing_file) after window close must leave existing file untouched.
    let window_b = open_window(cx);
    let existing = temp_dir.path().join("protected-existing.pdf");
    let original_bytes = b"PROTECTED-WHEN-WINDOW-CLOSES";
    fs::write(&existing, original_bytes).unwrap();

    let results_b = start_export(
        &ext,
        window_b,
        cx,
        sample_document("CLOSED-WINDOW-EXISTING", 2),
        PrintOptions::default(),
        PdfDestination::Choose,
    );
    cx.run_until_parked();
    let late_sender_b = chooser.take_pending().expect("pending dialog for window_b");

    AnyWindowHandle::from(window_b)
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(*results_b.borrow(), vec![PdfExportResult::Cancelled]);

    let _ = late_sender_b.send(PdfChooserOutcome::Chosen(existing.clone()));
    cx.run_until_parked();
    assert_eq!(*results_b.borrow(), vec![PdfExportResult::Cancelled]);
    assert_eq!(fs::read(&existing).unwrap(), original_bytes);
    assert!(writer_state.lock().unwrap().events.is_empty());

    // 3. Closing an unrelated window must NOT cancel another window's pending export.
    let window_keep = open_window(cx);
    let window_other = open_window(cx);
    let kept_target = temp_dir.path().join("kept-window.pdf");
    let options = PrintOptions::default();
    let doc = sample_document("KEPT-WINDOW-SAVES", 2);
    let expected_pages = layout(&doc, options).unwrap().page_count();

    let kept_results = start_export(&ext, window_keep, cx, doc, options, PdfDestination::Choose);
    cx.run_until_parked();
    let kept_sender = chooser
        .take_pending()
        .expect("pending dialog for window_keep");

    AnyWindowHandle::from(window_other)
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(
        kept_results.borrow().is_empty(),
        "closing an unrelated window must not cancel window_keep's export"
    );

    kept_sender
        .send(PdfChooserOutcome::Chosen(kept_target.clone()))
        .expect("window_keep dialog still waiting");
    cx.run_until_parked();
    assert_eq!(
        *kept_results.borrow(),
        vec![PdfExportResult::Saved {
            pages: expected_pages,
        }]
    );
    reopen_and_assert_pdf(
        &kept_target,
        expected_pages,
        options.paper,
        &["KEPT-WINDOW-SAVES"],
    );
    assert_eq!(printer.calls(), 0);
}

#[gpui::test]
fn default_chooser_and_writer_run_headlessly_without_native_calls_and_reopen_with_lopdf(
    cx: &mut TestAppContext,
) {
    // Deliberately installs NO custom chooser and NO custom writer, verifying
    // that the default path uses GPUI's headless simulated save dialog and the
    // real atomic filesystem writer without making any native OS call.
    let (ext, window) = setup_app(cx);
    let printer = RecordingPrintAdapter::new();
    cx.update(|cx| {
        set_print_adapter(cx, Arc::new(printer.clone()));
    });

    let temp_dir = TempDir::new().unwrap();

    // 1. Default Choose -> GPUI's simulated save dialog -> writes new PDF.
    let chosen_target = temp_dir.path().join("headless-chosen.pdf");
    let options = PrintOptions::default();
    let doc = sample_document("HEADLESS-DEFAULT-CHOOSE", 4);
    let expected_pages = layout(&doc, options).unwrap().page_count();

    assert!(!cx.did_prompt_for_new_path());
    let results = start_export(&ext, window, cx, doc, options, PdfDestination::Choose);
    cx.run_until_parked();
    assert!(
        cx.did_prompt_for_new_path(),
        "default Choose must route through GPUI's headless save dialog (no native call)"
    );
    assert!(
        results.borrow().is_empty(),
        "done must not run while the simulated save dialog is pending"
    );

    let answer = chosen_target.clone();
    cx.simulate_new_path_selection(move |_| Some(answer));
    cx.run_until_parked();

    assert!(!cx.did_prompt_for_new_path());
    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Saved {
            pages: expected_pages,
        }]
    );
    reopen_and_assert_pdf(
        &chosen_target,
        expected_pages,
        options.paper,
        &["HEADLESS-DEFAULT-CHOOSE", "Tiếng Việt: Phở bò"],
    );

    // 2. Default Choose approved overwrite replaces the existing PDF cleanly.
    let overwrite_doc = sample_document("HEADLESS-OVERWRITE-V2", 55);
    let overwrite_pages = layout(&overwrite_doc, options).unwrap().page_count();
    assert!(overwrite_pages >= 2);
    let results = start_export(
        &ext,
        window,
        cx,
        overwrite_doc,
        options,
        PdfDestination::Choose,
    );
    cx.run_until_parked();
    assert!(cx.did_prompt_for_new_path());
    let answer = chosen_target.clone();
    cx.simulate_new_path_selection(move |_| Some(answer));
    cx.run_until_parked();
    assert!(
        results.borrow().is_empty(),
        "overwrite waits for shell confirmation"
    );
    let (_, detail) = cx.pending_prompt().expect("pending overwrite confirmation");
    assert_eq!(detail, chosen_target.display().to_string());
    cx.simulate_prompt_answer("Replace");
    cx.run_until_parked();

    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Saved {
            pages: overwrite_pages,
        }]
    );
    reopen_and_assert_pdf(
        &chosen_target,
        overwrite_pages,
        options.paper,
        &["HEADLESS-OVERWRITE-V2"],
    );

    // 3. Default Choose cancelled via simulated save dialog delivers Cancelled once.
    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("HEADLESS-CANCELLED", 2),
        options,
        PdfDestination::Choose,
    );
    cx.run_until_parked();
    assert!(cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(|_| None);
    cx.run_until_parked();
    assert_eq!(*results.borrow(), vec![PdfExportResult::Cancelled]);

    // 4. Default Path creates a new file without prompting and refuses on repeat.
    let given_target = temp_dir.path().join("headless-given.pdf");
    let given_doc = sample_document("HEADLESS-DEFAULT-GIVEN", 3);
    let given_pages = layout(&given_doc, options).unwrap().page_count();
    let results = start_export(
        &ext,
        window,
        cx,
        given_doc.clone(),
        options,
        PdfDestination::Path(given_target.clone()),
    );
    assert!(!cx.did_prompt_for_new_path());
    cx.run_until_parked();
    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Saved { pages: given_pages }]
    );
    reopen_and_assert_pdf(
        &given_target,
        given_pages,
        options.paper,
        &["HEADLESS-DEFAULT-GIVEN"],
    );

    let repeat_results = start_export(
        &ext,
        window,
        cx,
        given_doc,
        options,
        PdfDestination::Path(given_target.clone()),
    );
    cx.run_until_parked();
    assert_eq!(
        *repeat_results.borrow(),
        vec![PdfExportResult::Refused(PdfExportRefused::AlreadyExists)]
    );

    assert_eq!(
        dir_entries(temp_dir.path()),
        vec![chosen_target, given_target],
        "headless default writer must leave no temporary files behind"
    );
    assert_eq!(printer.calls(), 0);
}

#[gpui::test]
fn immediate_refusal_inside_entity_update_delivers_once_without_panicking(cx: &mut TestAppContext) {
    struct ExporterView {
        results: Vec<PdfExportResult>,
    }

    impl ExporterView {
        fn export_emoji(
            &mut self,
            ext: &Extension,
            window: &mut gpui::Window,
            cx: &mut gpui::Context<Self>,
        ) {
            let this = cx.weak_entity();
            let doc = PrintDocument::from_rich_text(&RichText::new().text("Denied 🚀"));
            ext.export_pdf(
                doc,
                PrintOptions::default(),
                PdfDestination::Choose,
                window,
                cx,
                move |res, cx| {
                    this.update(cx, |view, _| view.results.push(res))
                        .expect("holder entity still alive");
                },
            );
        }
    }

    let (ext, window) = setup_app(cx);
    let holder = cx.new(|_| ExporterView {
        results: Vec::new(),
    });

    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            holder.update(cx, |view, cx| {
                view.export_emoji(&ext, window, cx);
            });
        })
        .unwrap();

    assert!(!cx.did_prompt_for_new_path());
    cx.run_until_parked();
    assert!(!cx.did_prompt_for_new_path());
    let results = holder.read_with(cx, |view, _| view.results.clone());
    assert_eq!(
        results,
        vec![PdfExportResult::Refused(PdfExportRefused::Layout(
            Refused::UnsupportedGlyph
        ))]
    );
}
