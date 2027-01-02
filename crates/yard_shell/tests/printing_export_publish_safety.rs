//! Export publication protects files, approvals, and cleanup across races.
//!
//! Covers:
//! 1. A chosen name free at approval and created by another process before the
//!    move is not overwritten (`Failed(Move)`), leaving the other file intact.
//! 2. An approved overwrite of an existing file still works (and rejects a file
//!    replaced by a different inode between approval and commit).
//! 3. A path changed by the system after approval (the macOS suffix-stripping
//!    case, simulated through the chooser seam returning a different path) is
//!    not overwritten.
//! 4. Replacing the temporary entry with a symlink between creation and writing
//!    does not truncate the symlink's target and does not publish the symlink.
//! 5. A cleanup failure after a successful move reports `Failed(Cleanup)` and
//!    leaves no second copy behind.
//! 6. Window close vs publish with a real two-thread `Barrier`: close first
//!    cancels and leaves no file; publish claimed first saves cleanly.
//! 7. The default chooser's missing-portal error maps to `Unavailable` (while
//!    unrelated dialog errors map to `Failed(Dialog)`).

#[path = "support/printing_platform.rs"]
mod platform;

use futures::channel::oneshot;
use gpui::{AnyWindowHandle, App, TestAppContext, WindowHandle, WindowOptions, px, size};
use lopdf::{Document, ObjectId};
use std::{
    cell::RefCell,
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Barrier, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use tempfile::TempDir;
use yard_shell::{
    Extension, PdfChooser, PdfChooserOutcome, PdfDestination, PdfExportFailure, PdfExportResult,
    PdfOverwriteApproval, PdfTemporaryFile, PdfWriteError, PdfWriter, Shell, default_pdf_writer,
    new_shell, set_pdf_chooser, set_pdf_writer,
};
use yard_ui::{
    RichText,
    print_layout::{Paper, PrintDocument, PrintOptions, layout},
};

const NO_PORTAL_MESSAGE: &str =
    "Couldn't open file picker due to missing xdg-desktop-portal implementation.";

#[derive(Clone, Default)]
struct ScriptedChooser {
    outcomes: Arc<Mutex<VecDeque<PdfChooserOutcome>>>,
}

impl ScriptedChooser {
    fn new() -> Self {
        Self::default()
    }

    fn push(&self, outcome: PdfChooserOutcome) {
        self.outcomes.lock().unwrap().push_back(outcome);
    }
}

impl PdfChooser for ScriptedChooser {
    fn choose(
        &self,
        _directory: &Path,
        _suggested_name: &str,
        _window: AnyWindowHandle,
        _cx: &mut App,
    ) -> oneshot::Receiver<PdfChooserOutcome> {
        let (tx, rx) = oneshot::channel();
        if let Some(outcome) = self.outcomes.lock().unwrap().pop_front() {
            assert!(tx.send(outcome).is_ok(), "new chooser receiver is waiting");
        }
        rx
    }
}

struct BarrierGate {
    arrived: Mutex<Option<oneshot::Sender<()>>>,
    release: Arc<Barrier>,
}

impl BarrierGate {
    fn new() -> (Arc<Self>, oneshot::Receiver<()>, Arc<Barrier>) {
        let (tx, rx) = oneshot::channel();
        let release = Arc::new(Barrier::new(2));
        let gate = Arc::new(Self {
            arrived: Mutex::new(Some(tx)),
            release: release.clone(),
        });
        (gate, rx, release)
    }

    fn wait(&self) {
        if let Some(tx) = self.arrived.lock().unwrap().take() {
            tx.send(()).expect("arrival receiver is waiting");
        }
        self.release.wait();
    }
}

#[derive(Default)]
struct HookWriterState {
    create_on_write: Option<(PathBuf, Vec<u8>)>,
    replace_on_write: Option<(PathBuf, Vec<u8>)>,
    #[cfg(unix)]
    symlink_temp_to_on_write: Option<PathBuf>,
    fail_remove: bool,
    write_gate_after: Option<Arc<BarrierGate>>,
    commit_gate_before: Option<Arc<BarrierGate>>,
    write_calls: AtomicUsize,
    commit_calls: AtomicUsize,
    remove_calls: AtomicUsize,
}

struct HookWriter {
    inner: Arc<dyn PdfWriter>,
    state: Arc<Mutex<HookWriterState>>,
}

impl HookWriter {
    fn new() -> (Arc<Self>, Arc<Mutex<HookWriterState>>) {
        let state = Arc::new(Mutex::new(HookWriterState::default()));
        let writer = Arc::new(Self {
            inner: default_pdf_writer(),
            state: state.clone(),
        });
        (writer, state)
    }
}

impl PdfWriter for HookWriter {
    fn write_temp(
        &self,
        temp: &mut PdfTemporaryFile,
        bytes: &[u8],
    ) -> Result<(), PdfExportFailure> {
        let (create, replace, write_gate_after) = {
            let mut state = self.state.lock().unwrap();
            state.write_calls.fetch_add(1, Ordering::SeqCst);
            #[cfg(unix)]
            let symlink_target = state.symlink_temp_to_on_write.take();
            #[cfg(unix)]
            if let Some(victim) = symlink_target {
                let temp_path = temp.path().to_path_buf();
                fs::remove_file(&temp_path).expect("unlink staging entry before symlink swap");
                std::os::unix::fs::symlink(&victim, &temp_path)
                    .expect("replace staging entry with symlink to victim");
            }
            (
                state.create_on_write.take(),
                state.replace_on_write.take(),
                state.write_gate_after.take(),
            )
        };
        if let Some((path, content)) = create {
            fs::write(&path, &content).expect("create concurrent file at target");
        }
        if let Some((path, content)) = replace {
            fs::remove_file(&path).expect("unlink approved target");
            fs::write(&path, &content).expect("create replacement file at target");
        }
        let result = self.inner.write_temp(temp, bytes);
        if let Some(gate) = write_gate_after {
            gate.wait();
        }
        result
    }

    fn commit_temp(
        &self,
        temp: &PdfTemporaryFile,
        target: &Path,
        overwrite: bool,
    ) -> Result<(), PdfWriteError> {
        let gate = {
            let mut state = self.state.lock().unwrap();
            state.commit_calls.fetch_add(1, Ordering::SeqCst);
            state.commit_gate_before.take()
        };
        if let Some(gate) = gate {
            gate.wait();
        }
        self.inner.commit_temp(temp, target, overwrite)
    }

    fn remove_temp(&self, temp: &PdfTemporaryFile) -> Result<(), PdfExportFailure> {
        let fail_remove = {
            let state = self.state.lock().unwrap();
            state.remove_calls.fetch_add(1, Ordering::SeqCst);
            state.fail_remove
        };
        if fail_remove {
            // Simulate a cleanup failure reported by the writer seam without
            // leaving a second copy of the PDF behind.
            // The injected failure is returned even if the temporary file is already gone.
            self.inner.remove_temp(temp).ok();
            return Err(PdfExportFailure::Cleanup);
        }
        self.inner.remove_temp(temp)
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

fn sample_document(marker: &str) -> PrintDocument {
    let rich = RichText::new()
        .bold(marker)
        .text("\nRegression fixture text for PDF export.\n");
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

fn assert_reopens_with_lopdf(path: &Path, expected_pages: usize, expected_marker: &str) {
    let bytes = fs::read(path).expect("read exported PDF");
    assert!(bytes.starts_with(b"%PDF-"), "missing PDF header");
    let doc = Document::load_mem(&bytes).expect("reopen exported PDF with lopdf");
    let pages: Vec<(u32, ObjectId)> = doc.get_pages().into_iter().collect();
    assert_eq!(pages.len(), expected_pages);
    let mut text = String::new();
    for (page_num, _) in pages {
        text.push_str(&doc.extract_text(&[page_num]).expect("extract PDF text"));
    }
    assert!(
        text.contains(expected_marker),
        "PDF text must contain {expected_marker:?}, got:\n{text}"
    );
}

#[gpui::test]
fn chosen_free_name_created_before_move_fails_without_overwriting(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let chooser = ScriptedChooser::new();
    let (writer, writer_state) = HookWriter::new();
    cx.update(|cx| {
        set_pdf_chooser(cx, Box::new(chooser.clone()));
        set_pdf_writer(cx, writer.clone());
    });

    let temp_dir = TempDir::new().unwrap();

    // 1. Target is free when approved, then another process creates it while
    //    the export is writing the temporary PDF before the move.
    let raced_target = temp_dir.path().join("free-at-approval.pdf");
    let intruder_bytes = b"CREATED-BY-ANOTHER-PROCESS-BEFORE-MOVE";
    chooser.push(PdfChooserOutcome::Chosen(raced_target.clone()));
    writer_state.lock().unwrap().create_on_write =
        Some((raced_target.clone(), intruder_bytes.to_vec()));

    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("SHOULD-NOT-OVERWRITE-RACED"),
        PrintOptions::default(),
        PdfDestination::Choose,
    );
    cx.run_until_parked();

    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Failed(PdfExportFailure::Move)],
        "a chosen name created concurrently before the move must fail instead of overwriting"
    );
    assert_eq!(
        fs::read(&raced_target).unwrap(),
        intruder_bytes,
        "the other process's file must remain byte-for-byte intact"
    );
    assert_eq!(
        dir_entries(temp_dir.path()),
        vec![raced_target.clone()],
        "no temporary files or staging directories may remain after a move conflict"
    );

    // 2. Target appeared before writing even started (Chosen with no approval).
    let early_target = temp_dir.path().join("appeared-before-write.pdf");
    let early_bytes = b"APPEARED-RIGHT-AFTER-APPROVAL";
    fs::write(&early_target, early_bytes).unwrap();
    chooser.push(PdfChooserOutcome::Chosen(early_target.clone()));

    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("SHOULD-NOT-OVERWRITE-EARLY"),
        PrintOptions::default(),
        PdfDestination::Choose,
    );
    cx.run_until_parked();

    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Failed(PdfExportFailure::Move)],
        "a chosen path without overwrite approval must fail if a file already exists"
    );
    assert_eq!(fs::read(&early_target).unwrap(), early_bytes);
    assert_eq!(
        dir_entries(temp_dir.path()),
        vec![early_target, raced_target]
    );
}

#[gpui::test]
fn approved_overwrite_of_existing_file_succeeds_and_rejects_replaced_file(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let chooser = ScriptedChooser::new();
    let (writer, writer_state) = HookWriter::new();
    cx.update(|cx| {
        set_pdf_chooser(cx, Box::new(chooser.clone()));
        set_pdf_writer(cx, writer.clone());
    });

    let temp_dir = TempDir::new().unwrap();
    let options = PrintOptions {
        paper: Paper::A4,
        page_numbers: false,
    };

    // 1. Approved overwrite of an existing file still works.
    let approved_target = temp_dir.path().join("approved-existing.pdf");
    fs::write(&approved_target, b"OLD-APPROVED-FILE").unwrap();
    let approval = PdfOverwriteApproval::capture(&approved_target).expect("capture approval");
    chooser.push(PdfChooserOutcome::Approved {
        path: approved_target.clone(),
        approval,
    });

    let doc = sample_document("APPROVED-OVERWRITE-SUCCEEDS");
    let expected_pages = layout(&doc, options).unwrap().page_count();
    let results = start_export(&ext, window, cx, doc, options, PdfDestination::Choose);
    cx.run_until_parked();

    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Saved {
            pages: expected_pages,
        }],
        "an approved overwrite of the exact existing file must succeed"
    );
    assert_reopens_with_lopdf(
        &approved_target,
        expected_pages,
        "APPROVED-OVERWRITE-SUCCEEDS",
    );
    assert_eq!(
        dir_entries(temp_dir.path()),
        vec![approved_target.clone()],
        "no staging artifacts may remain after approved overwrite"
    );

    // 2. If the approved file is replaced by a different file before commit,
    //    the export must fail and keep the new file intact.
    let swapped_target = temp_dir.path().join("swapped-after-approval.pdf");
    fs::write(&swapped_target, b"ORIGINAL-AT-APPROVAL").unwrap();
    let approval = PdfOverwriteApproval::capture(&swapped_target).expect("capture approval");
    let replacement_bytes = b"DIFFERENT-FILE-CREATED-AFTER-APPROVAL";
    chooser.push(PdfChooserOutcome::Approved {
        path: swapped_target.clone(),
        approval,
    });
    writer_state.lock().unwrap().replace_on_write =
        Some((swapped_target.clone(), replacement_bytes.to_vec()));

    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("SHOULD-NOT-REPLACE-SWAPPED"),
        options,
        PdfDestination::Choose,
    );
    cx.run_until_parked();

    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Failed(PdfExportFailure::Move)],
        "an overwrite approval must not overwrite a different file that replaced the approved one"
    );
    assert_eq!(
        fs::read(&swapped_target).unwrap(),
        replacement_bytes,
        "the replacement file must stay intact"
    );
    assert_eq!(
        dir_entries(temp_dir.path()),
        vec![approved_target, swapped_target]
    );
}

#[gpui::test]
fn system_changed_path_after_approval_is_not_overwritten(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let chooser = ScriptedChooser::new();
    cx.update(|cx| {
        set_pdf_chooser(cx, Box::new(chooser.clone()));
    });

    let temp_dir = TempDir::new().unwrap();
    let report_pdf = temp_dir.path().join("report.pdf");
    let report_pdf_bytes = b"PREEXISTING-REPORT-PDF-NEVER-APPROVED";
    fs::write(&report_pdf, report_pdf_bytes).unwrap();

    // Case A: User selected free `report.pdf.p`; system (macOS suffix strip)
    // returned `report.pdf` without overwrite approval for `report.pdf`.
    chooser.push(PdfChooserOutcome::Chosen(report_pdf.clone()));
    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("SUFFIX-STRIP-FREE-CASE"),
        PrintOptions::default(),
        PdfDestination::Choose,
    );
    cx.run_until_parked();

    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Failed(PdfExportFailure::Move)],
        "a system-changed path colliding with an existing file must fail"
    );
    assert_eq!(
        fs::read(&report_pdf).unwrap(),
        report_pdf_bytes,
        "pre-existing report.pdf must not be overwritten"
    );

    // Case B: User approved overwriting existing `report.pdf.p`, then the
    // system changed the returned path to `report.pdf`.
    let report_pdf_p = temp_dir.path().join("report.pdf.p");
    let report_pdf_p_bytes = b"APPROVED-THREE-PART-FILE";
    fs::write(&report_pdf_p, report_pdf_p_bytes).unwrap();
    let approval_for_p = PdfOverwriteApproval::capture(&report_pdf_p).expect("capture approval");

    chooser.push(PdfChooserOutcome::Approved {
        path: report_pdf.clone(),
        approval: approval_for_p,
    });
    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("SUFFIX-STRIP-APPROVED-OTHER-PATH"),
        PrintOptions::default(),
        PdfDestination::Choose,
    );
    cx.run_until_parked();

    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Failed(PdfExportFailure::Move)],
        "approval for report.pdf.p must never authorize overwriting report.pdf"
    );
    assert_eq!(
        fs::read(&report_pdf).unwrap(),
        report_pdf_bytes,
        "report.pdf must remain byte-for-byte intact"
    );
    assert_eq!(
        fs::read(&report_pdf_p).unwrap(),
        report_pdf_p_bytes,
        "report.pdf.p must also remain intact"
    );
    assert_eq!(
        dir_entries(temp_dir.path()),
        vec![report_pdf, report_pdf_p],
        "no temp files or staging dirs may remain"
    );
}

#[cfg(unix)]
#[gpui::test]
fn temp_entry_replaced_by_symlink_between_creation_and_write_does_not_truncate_target(
    cx: &mut TestAppContext,
) {
    let (ext, window) = setup_app(cx);
    let (writer, writer_state) = HookWriter::new();
    cx.update(|cx| {
        set_pdf_writer(cx, writer.clone());
    });

    let export_dir = TempDir::new().unwrap();
    let victim_dir = TempDir::new().unwrap();
    let victim = victim_dir.path().join("victim.txt");
    let victim_bytes = b"VICTIM-FILE-MUST-NEVER-BE-TRUNCATED-OR-OVERWRITTEN";
    fs::write(&victim, victim_bytes).unwrap();

    writer_state.lock().unwrap().symlink_temp_to_on_write = Some(victim.clone());

    let target = export_dir.path().join("symlink-attack.pdf");
    let results = start_export(
        &ext,
        window,
        cx,
        sample_document("SYMLINK-ATTACK-EXPORT"),
        PrintOptions::default(),
        PdfDestination::Path(target.clone()),
    );
    cx.run_until_parked();

    assert_eq!(
        fs::read(&victim).unwrap(),
        victim_bytes,
        "writing through the exclusive temp handle must never truncate or modify a symlink target"
    );
    assert_eq!(
        *results.borrow(),
        vec![PdfExportResult::Failed(PdfExportFailure::Move)],
        "publishing a substituted symlink staging entry must fail"
    );
    assert!(
        fs::symlink_metadata(&target).is_err(),
        "substituted symlink must never be published at the target path"
    );
    assert!(
        dir_entries(export_dir.path()).is_empty(),
        "staging directory and swapped symlink must be cleaned up"
    );
}

#[gpui::test]
fn cleanup_failure_after_successful_move_reports_cleanup_and_leaves_no_second_copy(
    cx: &mut TestAppContext,
) {
    let (ext, window) = setup_app(cx);
    let (writer, writer_state) = HookWriter::new();
    writer_state.lock().unwrap().fail_remove = true;
    cx.update(|cx| {
        set_pdf_writer(cx, writer.clone());
    });

    let temp_dir = TempDir::new().unwrap();
    let target = temp_dir.path().join("cleanup-failure.pdf");
    let options = PrintOptions::default();
    let doc = sample_document("CLEANUP-FAILURE-AFTER-MOVE");
    let expected_pages = layout(&doc, options).unwrap().page_count();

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
        vec![PdfExportResult::Failed(PdfExportFailure::Cleanup)],
        "a cleanup failure after a successful move must be reported as Failed(Cleanup)"
    );
    assert!(
        writer_state
            .lock()
            .unwrap()
            .commit_calls
            .load(Ordering::SeqCst)
            == 1,
        "move must have executed once"
    );
    assert!(
        writer_state
            .lock()
            .unwrap()
            .remove_calls
            .load(Ordering::SeqCst)
            >= 1,
        "remove_temp must have been invoked after commit_temp"
    );
    assert_reopens_with_lopdf(&target, expected_pages, "CLEANUP-FAILURE-AFTER-MOVE");
    assert_eq!(
        dir_entries(temp_dir.path()),
        vec![target],
        "no second copy or leftover staging artifact may remain beside the published PDF"
    );
    let display = PdfExportFailure::Cleanup.to_string();
    assert!(!display.is_empty());
    assert!(!display.contains("cleanup-failure.pdf"));
}

#[test]
fn window_close_vs_publish_barrier_close_first_cancels_and_leaves_no_file() {
    let temp_dir = TempDir::new().unwrap();
    let target = temp_dir.path().join("barrier-close-first.pdf");
    let results: Arc<Mutex<Vec<PdfExportResult>>> = Arc::new(Mutex::new(Vec::new()));
    let results_out = results.clone();

    let (writer, writer_state) = HookWriter::new();
    let (gate, arrived_rx, release_barrier) = BarrierGate::new();
    writer_state.lock().unwrap().write_gate_after = Some(gate);

    let target_in_app = target.clone();
    platform::run_with_real_worker(move |cx, control| {
        // Match production startup: keep pumping export results after the last
        // window closes, including on Linux.
        cx.set_quit_mode(gpui::QuitMode::Explicit);
        yard_ui::init(cx);
        set_pdf_writer(cx, writer);
        let ext = Extension::new(cx, "notes").unwrap();
        let open_task = cx.open_window(WindowOptions::default(), new_shell);
        let done_control = control.clone();
        cx.spawn(async move |cx| {
            let window = open_task.await.unwrap();
            let any_window = AnyWindowHandle::from(window);
            any_window
                .update(cx, |_, window, cx| {
                    ext.export_pdf(
                        sample_document("BARRIER-CLOSE-FIRST"),
                        PrintOptions::default(),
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

            // Wait on the UI thread until the worker has finished write_temp and is
            // parked right before claiming publication, then close the window and
            // cross the two-thread barrier together.
            arrived_rx.await.expect("worker reached write_temp barrier");
            cx.update(|cx| {
                any_window
                    .update(cx, |_, window, _| window.remove_window())
                    .expect("close originating window");
            });
            release_barrier.wait();
        })
        .detach();
    });

    assert_eq!(
        *results.lock().unwrap(),
        vec![PdfExportResult::Cancelled],
        "closing the window before publication is claimed must yield Cancelled"
    );
    assert_eq!(
        writer_state
            .lock()
            .unwrap()
            .commit_calls
            .load(Ordering::SeqCst),
        0,
        "commit_temp must never run when the window closed before publication was claimed"
    );
    assert!(
        !target.exists(),
        "no destination file may be created when close wins the barrier race"
    );
    assert!(
        dir_entries(temp_dir.path()).is_empty(),
        "staging files must be removed when close wins the barrier race"
    );
}

#[test]
fn window_close_vs_publish_barrier_publish_claimed_first_saves() {
    let temp_dir = TempDir::new().unwrap();
    let target = temp_dir.path().join("barrier-publish-first.pdf");
    let options = PrintOptions::default();
    let doc = sample_document("BARRIER-PUBLISH-FIRST");
    let expected_pages = layout(&doc, options).unwrap().page_count();
    let results: Arc<Mutex<Vec<PdfExportResult>>> = Arc::new(Mutex::new(Vec::new()));
    let results_out = results.clone();

    let (writer, writer_state) = HookWriter::new();
    let (gate, arrived_rx, release_barrier) = BarrierGate::new();
    writer_state.lock().unwrap().commit_gate_before = Some(gate);

    let target_in_app = target.clone();
    platform::run_with_real_worker(move |cx, control| {
        // Match production startup: keep pumping export results after the last
        // window closes, including on Linux.
        cx.set_quit_mode(gpui::QuitMode::Explicit);
        yard_ui::init(cx);
        set_pdf_writer(cx, writer);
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

            // Wait on the UI thread until the worker has claimed publication and
            // entered commit_temp, then close the window and release the barrier.
            arrived_rx
                .await
                .expect("worker reached commit_temp barrier");
            cx.update(|cx| {
                any_window
                    .update(cx, |_, window, _| window.remove_window())
                    .expect("close originating window");
            });
            release_barrier.wait();
        })
        .detach();
    });

    assert_eq!(
        *results.lock().unwrap(),
        vec![PdfExportResult::Saved {
            pages: expected_pages,
        }],
        "claiming publication before the window closes must complete and report Saved"
    );
    assert_eq!(
        writer_state
            .lock()
            .unwrap()
            .commit_calls
            .load(Ordering::SeqCst),
        1
    );
    assert_reopens_with_lopdf(&target, expected_pages, "BARRIER-PUBLISH-FIRST");
    assert_eq!(dir_entries(temp_dir.path()), vec![target]);
}

#[test]
fn default_chooser_missing_portal_error_maps_to_unavailable() {
    #[derive(Debug)]
    struct WrappedError(std::io::Error);

    impl std::fmt::Display for WrappedError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("save dialog could not open")
        }
    }

    impl std::error::Error for WrappedError {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            Some(&self.0)
        }
    }

    const DBUS_SERVICE_UNKNOWN: &str = "ZBus Error: org.freedesktop.DBus.Error.ServiceUnknown: The name org.freedesktop.portal.Desktop was not provided by any .service files";

    type SaveDialogFactory = fn() -> gpui::Result<Option<PathBuf>>;
    let cases: [(&str, SaveDialogFactory, PdfExportResult); 4] = [
        (
            "PORTAL-DIRECT",
            || Err(std::io::Error::other(NO_PORTAL_MESSAGE).into()),
            PdfExportResult::Unavailable,
        ),
        (
            "PORTAL-CHAIN",
            || Err(WrappedError(std::io::Error::other(NO_PORTAL_MESSAGE)).into()),
            PdfExportResult::Unavailable,
        ),
        (
            "PORTAL-SERVICE-UNKNOWN",
            || Err(std::io::Error::other(DBUS_SERVICE_UNKNOWN).into()),
            PdfExportResult::Unavailable,
        ),
        (
            "DIALOG-GENERIC",
            || Err(std::io::Error::other("DBus transport error: private-native-detail").into()),
            PdfExportResult::Failed(PdfExportFailure::Dialog),
        ),
    ];

    for (marker, make_result, expected) in cases {
        let results: Arc<Mutex<Vec<PdfExportResult>>> = Arc::new(Mutex::new(Vec::new()));
        let results_out = results.clone();
        let (writer, writer_state) = HookWriter::new();

        platform::run_with_real_worker(move |cx, control| {
            yard_ui::init(cx);
            // Install NO custom PdfChooser so export_pdf exercises the real
            // production default chooser (`Extension::choose_new_path_private`).
            set_pdf_writer(cx, writer);
            let ext = Extension::new(cx, "notes").unwrap();
            let open_task = cx.open_window(WindowOptions::default(), new_shell);
            control.push_save_dialog_result(make_result());
            let done_control = control.clone();
            cx.spawn(async move |cx| {
                let window = open_task.await.unwrap();
                let any_window = AnyWindowHandle::from(window);
                any_window
                    .update(cx, |_, window, cx| {
                        ext.export_pdf(
                            sample_document(marker),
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

        assert_eq!(
            *results.lock().unwrap(),
            vec![expected],
            "default chooser mapping mismatch for {marker}"
        );
        assert_eq!(
            writer_state
                .lock()
                .unwrap()
                .write_calls
                .load(Ordering::SeqCst),
            0,
            "dialog unavailability or failure must never write anything ({marker})"
        );
    }
}
