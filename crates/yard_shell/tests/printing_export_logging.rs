//! Lifecycle trace, diagnostic log, and privacy tests for `yard_shell/printing`
//! (#79 part B: PDF export through the save dialog) and `yard_shell/file_dialog`'s
//! non-path-logging save variant.
//!
//! Alone in this binary: uses `yard_test::capture_logs_on_all_threads`, the
//! repository's lifecycle trace and diagnostic log capture, so no other test
//! can race on tracing's callsite interest cache or the process-wide logger.
//! Designed to pass 20/20 runs.
//!
//! # Logging contract (`docs/src/development/printing.md`)
//!
//! - Group `pdf-export{destination}` (`tracing::Level::INFO`, target
//!   `yard_shell::...`):
//!   - `destination`: `"chosen"` for `PdfDestination::Choose` or `"given"` for
//!     `PdfDestination::Path(_)`.
//!   - Carries only `destination` — never `pages`, a file name, or a path
//!     (a group's fields are fixed when it opens, before the pages are known).
//!   - Ends with a `tracing::Level::DEBUG` line inside `pdf-export` carrying
//!     `result` in `{"saved", "cancelled", "unavailable", "refused", "failed"}`
//!     and numeric `pages` (`usize`; laid-out page count on success, `0` on
//!     layout refusal).
//! - Nested `yard_ui::print_layout` spans/events exist and remain at `TRACE`
//!   only with only the allowed numeric count fields (`span_count`,
//!   `page_count`, `refusal_count`, `byte_count`).
//! - `yard_shell/file_dialog`'s save variant used by `export_pdf` never logs
//!   the chosen path, folder name, file name, or raw native error text.
//! - Zero `WARN` or `ERROR` lines for `Saved`, `Cancelled`, `Unavailable`, or
//!   `Refused`.
//! - Privacy: no document text, link label/URL, refused text, folder name, file
//!   name, or path appears in any tracing span, tracing event (at any level),
//!   diagnostic log record, or `Debug`/`Display` of `PdfDestination`,
//!   `PdfExportRefused`, or `PdfExportFailure`.

#[path = "support/all_threads_lock.rs"]
mod all_threads_lock;

use futures::channel::oneshot;
use gpui::{AnyWindowHandle, App, TestAppContext, WindowHandle, WindowOptions, px, size};
use std::{
    cell::RefCell,
    collections::VecDeque,
    fs,
    path::Path,
    rc::Rc,
    sync::{Arc, Mutex},
};
use tempfile::TempDir;
use tracing::Level;
use yard_shell::{
    Extension, PdfChooser, PdfChooserOutcome, PdfDestination, PdfExportFailure, PdfExportRefused,
    PdfExportResult, PdfTemporaryFile, PdfWriteError, PdfWriter, Shell, default_pdf_writer,
    new_shell, set_pdf_chooser, set_pdf_writer,
};
use yard_test::{Trace, TraceGroup, TraceLine, capture_logs_on_all_threads};
use yard_ui::{
    RichText,
    print_layout::{Paper, PrintDocument, PrintOptions, Refused, layout},
};

yard_test::install_before_main!();

const CANARY_FOLDER: &str = "canary-export-vault-7f3a";
const CANARY_FILE_CHOSEN: &str = "canary-quarterly-ledger-9b2c.pdf";
const CANARY_FILE_GIVEN: &str = "canary-board-memo-4d8e.pdf";
const CANARY_FILE_EXISTING: &str = "canary-existing-secret-6a1f.pdf";
const CANARY_FILE_FAIL: &str = "canary-failed-export-3c9d.pdf";
const CANARY_FILE_CLEANUP: &str = "canary-cleanup-fail-5e1b.pdf";

const CANARY_BODY: &str = "exportcanarybody11a1";
const CANARY_BOLD: &str = "exportcanarybold22b2";
const CANARY_ITALIC: &str = "exportcanaryital33c3";
const CANARY_CODE: &str = "exportcanarycode44d4";
const CANARY_LINK_LABEL: &str = "exportcanarylabel55e5";
const CANARY_LINK_HOST: &str = "exportcanaryhost66f6.invalid";
const CANARY_LINK_TOKEN: &str = "exportcanarytok77g7";
const CANARY_LINK_URL: &str =
    "https://exportcanaryhost66f6.invalid/private/report?token=exportcanarytok77g7";
const CANARY_VIETNAMESE: &str = "Tiếng Việt mật mã 88h8";
const CANARY_EMOJI_TEXT: &str = "exportcanaryemoji91x1";
const CANARY_RTL_TEXT: &str = "exportcanaryrtl92y2";

const STATIC_CANARIES: &[&str] = &[
    ".yard-pdf-",
    CANARY_FOLDER,
    CANARY_FILE_CHOSEN,
    CANARY_FILE_GIVEN,
    CANARY_FILE_EXISTING,
    CANARY_FILE_FAIL,
    CANARY_FILE_CLEANUP,
    "canary-quarterly-ledger-9b2c",
    "canary-board-memo-4d8e",
    "canary-existing-secret-6a1f",
    "canary-failed-export-3c9d",
    "canary-cleanup-fail-5e1b",
    CANARY_BODY,
    CANARY_BOLD,
    CANARY_ITALIC,
    CANARY_CODE,
    CANARY_LINK_LABEL,
    CANARY_LINK_HOST,
    CANARY_LINK_TOKEN,
    CANARY_LINK_URL,
    CANARY_VIETNAMESE,
    CANARY_EMOJI_TEXT,
    CANARY_RTL_TEXT,
    "🚀",
    "مرحبا",
];

const ALLOWED_PRINT_LAYOUT_NUMERIC_FIELDS: &[&str] =
    &["span_count", "page_count", "refusal_count", "byte_count"];

#[derive(Default)]
struct ScriptedChooser {
    outcomes: Arc<Mutex<VecDeque<PdfChooserOutcome>>>,
    manual: Arc<Mutex<bool>>,
    pending: Arc<Mutex<VecDeque<oneshot::Sender<PdfChooserOutcome>>>>,
}

impl ScriptedChooser {
    fn new() -> Self {
        Self::default()
    }

    fn push(&self, outcome: PdfChooserOutcome) {
        self.outcomes.lock().unwrap().push_back(outcome);
    }

    fn set_manual(&self, manual: bool) {
        *self.manual.lock().unwrap() = manual;
    }

    fn take_pending(&self) -> Option<oneshot::Sender<PdfChooserOutcome>> {
        self.pending.lock().unwrap().pop_front()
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
        if *self.manual.lock().unwrap() {
            self.pending.lock().unwrap().push_back(tx);
        } else if let Some(outcome) = self.outcomes.lock().unwrap().pop_front() {
            let _ = tx.send(outcome);
        }
        rx
    }
}

struct FailingWriter {
    inner: Arc<dyn PdfWriter>,
    fail_write: Arc<Mutex<Option<PdfExportFailure>>>,
    fail_commit: Arc<Mutex<Option<PdfWriteError>>>,
    fail_remove: Arc<Mutex<bool>>,
}

impl FailingWriter {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: default_pdf_writer(),
            fail_write: Arc::new(Mutex::new(None)),
            fail_commit: Arc::new(Mutex::new(None)),
            fail_remove: Arc::new(Mutex::new(false)),
        })
    }

    fn fail_next_write(&self, failure: PdfExportFailure) {
        *self.fail_write.lock().unwrap() = Some(failure);
    }

    fn fail_next_commit(&self, err: PdfWriteError) {
        *self.fail_commit.lock().unwrap() = Some(err);
    }

    fn set_fail_remove(&self, fail: bool) {
        *self.fail_remove.lock().unwrap() = fail;
    }
}

impl PdfWriter for FailingWriter {
    fn write_temp(
        &self,
        temp: &mut PdfTemporaryFile,
        bytes: &[u8],
    ) -> Result<(), PdfExportFailure> {
        if let Some(err) = self.fail_write.lock().unwrap().take() {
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
        if let Some(err) = self.fail_commit.lock().unwrap().take() {
            return Err(err);
        }
        self.inner.commit_temp(temp, target, overwrite)
    }

    fn remove_temp(&self, temp: &PdfTemporaryFile) -> Result<(), PdfExportFailure> {
        if *self.fail_remove.lock().unwrap() {
            let _ = self.inner.remove_temp(temp);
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

fn canary_document(extra_lines: usize) -> PrintDocument {
    let mut rich = RichText::new()
        .text(format!("{CANARY_BODY} "))
        .bold(format!("{CANARY_BOLD} "))
        .italic(format!("{CANARY_ITALIC} "))
        .code(format!("{CANARY_CODE} "))
        .link(CANARY_LINK_LABEL, CANARY_LINK_URL)
        .text(format!("\n{CANARY_VIETNAMESE}\n"));
    for idx in 1..=extra_lines {
        rich = rich.text(format!("{CANARY_BODY}-row-{idx:04}\n"));
    }
    PrintDocument::from_rich_text(&rich)
}

fn pdf_export_groups(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.target.starts_with("yard_shell") && group.name == "pdf-export")
        .collect()
}

fn assert_pdf_export_group(
    trace: &Trace,
    group: &TraceGroup,
    expected_destination: &str,
    expected_pages: Option<usize>,
    expected_result: &str,
) {
    assert_eq!(
        group.level,
        Level::INFO,
        "pdf-export must be an INFO span: {group:#?}"
    );
    assert_eq!(
        group.fields.get("destination").map(String::as_str),
        Some(expected_destination),
        "pdf-export must record destination={expected_destination:?}: {group:#?}"
    );
    assert!(
        !group.fields.contains_key("pages"),
        "pdf-export group must NOT carry a `pages` field (pages belongs on the DEBUG result line): {group:#?}"
    );
    assert_eq!(
        group.fields.len(),
        1,
        "pdf-export group must carry only `destination`: {group:#?}"
    );

    let lines = trace.lines_in(group);
    let shell_debug_results: Vec<&TraceLine> = lines
        .iter()
        .filter(|line| {
            line.target.starts_with("yard_shell")
                && line.level == Level::DEBUG
                && line.fields.contains_key("result")
        })
        .collect();
    assert_eq!(
        shell_debug_results.len(),
        1,
        "pdf-export must emit exactly one DEBUG result line, got {shell_debug_results:#?} in {lines:#?}"
    );
    let result_line = shell_debug_results[0];
    assert_eq!(
        result_line.fields.get("result").map(String::as_str),
        Some(expected_result),
        "pdf-export DEBUG result mismatch: {result_line:#?}"
    );
    let pages_str = result_line.fields.get("pages").unwrap_or_else(|| {
        panic!("pdf-export DEBUG result line must carry `pages`: {result_line:#?}")
    });
    let recorded_pages: usize = pages_str.parse().unwrap_or_else(|err| {
        panic!("`pages` on result line must be numeric ({err}): {result_line:#?}")
    });
    if let Some(pages) = expected_pages {
        assert_eq!(
            recorded_pages, pages,
            "pdf-export DEBUG result line `pages` mismatch: {result_line:#?}"
        );
    }

    // Every yard_shell DEBUG/INFO/WARN/ERROR line in this group must appear at or
    // before the terminal DEBUG result line.
    let result_pos = lines
        .iter()
        .position(|line| std::ptr::eq(line, result_line))
        .unwrap();
    let trailing_shell_events: Vec<&TraceLine> = lines[result_pos + 1..]
        .iter()
        .filter(|line| line.target.starts_with("yard_shell") && line.level != Level::TRACE)
        .collect();
    assert!(
        trailing_shell_events.is_empty(),
        "pdf-export DEBUG result must end the group, found trailing lines: {trailing_shell_events:#?}"
    );
}

fn assert_print_layout_lines_are_trace_only_with_allowed_counts(
    trace: &Trace,
    expected_layouts: usize,
    expected_encodes: usize,
) {
    let groups = trace.groups();
    let lines = trace.lines();

    let mut layout_spans = 0usize;
    let mut encode_spans = 0usize;
    for group in &groups {
        if group.target.contains("print_layout") {
            assert_eq!(
                group.level,
                Level::TRACE,
                "print_layout span must be TRACE only: {group:#?}"
            );
            for (key, value) in &group.fields {
                assert!(
                    ALLOWED_PRINT_LAYOUT_NUMERIC_FIELDS.contains(&key.as_str())
                        && value.parse::<u128>().is_ok(),
                    "print_layout span contains disallowed field {key:?}={value:?}: {group:#?}"
                );
            }
            if group.name == "print-layout" {
                layout_spans += 1;
            } else if group.name == "pdf-encode" {
                encode_spans += 1;
            }
        }
    }

    let mut layout_events = 0usize;
    let mut encode_events = 0usize;
    for line in &lines {
        if line.target.contains("print_layout") {
            assert_eq!(
                line.level,
                Level::TRACE,
                "print_layout event must be TRACE only: {line:#?}"
            );
            for (key, value) in &line.fields {
                assert!(
                    ALLOWED_PRINT_LAYOUT_NUMERIC_FIELDS.contains(&key.as_str())
                        && value.parse::<u128>().is_ok(),
                    "print_layout event contains disallowed field {key:?}={value:?}: {line:#?}"
                );
            }
            if line.fields.contains_key("page_count") && line.fields.contains_key("byte_count") {
                encode_events += 1;
            } else if line.fields.contains_key("page_count")
                || line.fields.contains_key("refusal_count")
            {
                layout_events += 1;
            }
        }
    }

    assert_eq!(
        layout_spans, expected_layouts,
        "expected {expected_layouts} print-layout TRACE spans, got {layout_spans}: {groups:#?}"
    );
    assert_eq!(
        layout_events, expected_layouts,
        "expected {expected_layouts} layout TRACE events, got {layout_events}: {lines:#?}"
    );
    assert_eq!(
        encode_spans, expected_encodes,
        "expected {expected_encodes} pdf-encode TRACE spans, got {encode_spans}: {groups:#?}"
    );
    assert_eq!(
        encode_events, expected_encodes,
        "expected {expected_encodes} encoder TRACE events, got {encode_events}: {lines:#?}"
    );
}

fn assert_no_warns_or_errors(trace: &Trace) {
    let bad_lines: Vec<TraceLine> = trace
        .lines()
        .into_iter()
        .filter(|line| {
            line.target.starts_with("yard_") && matches!(line.level, Level::WARN | Level::ERROR)
        })
        .collect();
    assert!(
        bad_lines.is_empty(),
        "expected no WARN or ERROR tracing lines, got: {bad_lines:#?}"
    );
    let bad_records: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_")
                && matches!(record.level, log::Level::Warn | log::Level::Error)
        })
        .collect();
    assert!(
        bad_records.is_empty(),
        "expected no WARN or ERROR diagnostic records, got: {bad_records:#?}"
    );
}

fn assert_privacy(trace: &Trace, extra_canaries: &[String]) {
    let mut canaries: Vec<&str> = STATIC_CANARIES.to_vec();
    for extra in extra_canaries {
        if !extra.is_empty() {
            canaries.push(extra.as_str());
        }
    }

    for group in trace.groups() {
        let rendered = format!("{group:?}");
        for canary in &canaries {
            assert!(
                !rendered.contains(canary),
                "tracing group leaked planted canary {canary:?}: {rendered}"
            );
        }
    }
    for line in trace.lines() {
        let rendered = format!("{line:?}");
        for canary in &canaries {
            assert!(
                !rendered.contains(canary),
                "tracing line leaked planted canary {canary:?}: {rendered}"
            );
        }
    }
    for record in trace.records() {
        let rendered = format!("{:?} {} {}", record.level, record.target, record.message);
        for canary in &canaries {
            assert!(
                !rendered.contains(canary),
                "diagnostic log leaked planted canary {canary:?}: {rendered}"
            );
        }
    }
}

#[gpui::test]
fn pdf_export_default_save_dialog_and_given_path_logging_and_privacy(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let (ext, window) = setup_app(cx);
        let temp_dir = TempDir::new().unwrap();
        let canary_dir = temp_dir.path().join(CANARY_FOLDER);
        fs::create_dir_all(&canary_dir).unwrap();

        let chosen_path = canary_dir.join(CANARY_FILE_CHOSEN);
        let given_path = canary_dir.join(CANARY_FILE_GIVEN);
        let existing_path = canary_dir.join(CANARY_FILE_EXISTING);
        fs::write(&existing_path, b"EXISTING-SECRET").unwrap();

        // Redacted Debug on PdfDestination::Path must never print the folder or file name.
        let debug_dest = format!("{:?}", PdfDestination::Path(given_path.clone()));
        assert!(
            !debug_dest.contains(CANARY_FOLDER) && !debug_dest.contains(CANARY_FILE_GIVEN),
            "PdfDestination Debug must redact paths: {debug_dest:?}"
        );

        let single_doc = canary_document(2);
        let single_options = PrintOptions {
            paper: Paper::A4,
            page_numbers: false,
        };
        let single_pages = layout(&single_doc, single_options).unwrap().page_count();

        let multi_doc = canary_document(60);
        let multi_options = PrintOptions {
            paper: Paper::Letter,
            page_numbers: true,
        };
        let multi_pages = layout(&multi_doc, multi_options).unwrap().page_count();
        assert!(multi_pages >= 2);

        let emoji_doc =
            PrintDocument::from_rich_text(&RichText::new().text(format!("{CANARY_EMOJI_TEXT} 🚀")));
        let rtl_doc = PrintDocument::from_rich_text(
            &RichText::new().text(format!("{CANARY_RTL_TEXT} مرحبا")),
        );

        capture_logs_on_all_threads(|trace| {
            // 1. Choose -> Saved via the REAL default file_dialog save variant.
            let r1 = start_export(
                &ext,
                window,
                cx,
                single_doc.clone(),
                single_options,
                PdfDestination::Choose,
            );
            cx.run_until_parked();
            assert!(cx.did_prompt_for_new_path());
            let answer = chosen_path.clone();
            cx.simulate_new_path_selection(move |_| Some(answer));
            cx.run_until_parked();
            assert_eq!(
                *r1.borrow(),
                vec![PdfExportResult::Saved {
                    pages: single_pages,
                }]
            );

            // 2. Choose -> Cancelled via the REAL default file_dialog save variant.
            let r2 = start_export(
                &ext,
                window,
                cx,
                single_doc.clone(),
                single_options,
                PdfDestination::Choose,
            );
            cx.run_until_parked();
            assert!(cx.did_prompt_for_new_path());
            cx.simulate_new_path_selection(|_| None);
            cx.run_until_parked();
            assert_eq!(*r2.borrow(), vec![PdfExportResult::Cancelled]);

            // 3. Given path -> Saved (multi-page).
            let r3 = start_export(
                &ext,
                window,
                cx,
                multi_doc,
                multi_options,
                PdfDestination::Path(given_path.clone()),
            );
            cx.run_until_parked();
            assert_eq!(
                *r3.borrow(),
                vec![PdfExportResult::Saved { pages: multi_pages }]
            );

            // 4. Given path -> Refused(AlreadyExists).
            let r4 = start_export(
                &ext,
                window,
                cx,
                single_doc,
                single_options,
                PdfDestination::Path(existing_path.clone()),
            );
            cx.run_until_parked();
            assert_eq!(
                *r4.borrow(),
                vec![PdfExportResult::Refused(PdfExportRefused::AlreadyExists)]
            );

            // 5. Choose -> Refused(Layout(UnsupportedGlyph)).
            let r5 = start_export(
                &ext,
                window,
                cx,
                emoji_doc,
                single_options,
                PdfDestination::Choose,
            );
            cx.run_until_parked();
            assert_eq!(
                *r5.borrow(),
                vec![PdfExportResult::Refused(PdfExportRefused::Layout(
                    Refused::UnsupportedGlyph
                ))]
            );

            // 6. Given path -> Refused(Layout(UnsupportedScript)).
            let r6 = start_export(
                &ext,
                window,
                cx,
                rtl_doc,
                single_options,
                PdfDestination::Path(canary_dir.join("canary-rtl-unused.pdf")),
            );
            cx.run_until_parked();
            assert_eq!(
                *r6.borrow(),
                vec![PdfExportResult::Refused(PdfExportRefused::Layout(
                    Refused::UnsupportedScript
                ))]
            );

            let groups = pdf_export_groups(trace);
            assert_eq!(groups.len(), 6, "expected 6 pdf-export groups: {groups:#?}");
            assert_pdf_export_group(trace, &groups[0], "chosen", Some(single_pages), "saved");
            assert_pdf_export_group(trace, &groups[1], "chosen", None, "cancelled");
            assert_pdf_export_group(trace, &groups[2], "given", Some(multi_pages), "saved");
            assert_pdf_export_group(trace, &groups[3], "given", None, "refused");
            assert_pdf_export_group(trace, &groups[4], "chosen", Some(0), "refused");
            assert_pdf_export_group(trace, &groups[5], "given", Some(0), "refused");

            // All 6 exports ran layout; only the 2 saved exports encoded a PDF.
            assert_print_layout_lines_are_trace_only_with_allowed_counts(trace, 6, 2);
            assert_no_warns_or_errors(trace);

            let extra_canaries = vec![
                canary_dir.to_string_lossy().into_owned(),
                chosen_path.to_string_lossy().into_owned(),
                given_path.to_string_lossy().into_owned(),
                existing_path.to_string_lossy().into_owned(),
                "canary-rtl-unused.pdf".to_owned(),
            ];
            assert_privacy(trace, &extra_canaries);
        });
    });
}

#[gpui::test]
fn pdf_export_unavailable_closed_window_and_failures_log_result_without_leaking_paths(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let (ext, window) = setup_app(cx);
        let chooser = Arc::new(ScriptedChooser::new());
        let writer = FailingWriter::new();

        cx.update(|cx| {
            set_pdf_chooser(cx, Box::new(ChooserHandle(chooser.clone())));
            set_pdf_writer(cx, writer.clone());
        });

        let temp_dir = TempDir::new().unwrap();
        let canary_dir = temp_dir.path().join(CANARY_FOLDER);
        fs::create_dir_all(&canary_dir).unwrap();
        let fail_path = canary_dir.join(CANARY_FILE_FAIL);
        let cleanup_path = canary_dir.join(CANARY_FILE_CLEANUP);
        let doc = canary_document(2);
        let options = PrintOptions::default();

        // 1. Unavailable and closed-window cancellation must emit no WARN or ERROR.
        capture_logs_on_all_threads(|trace| {
            chooser.push(PdfChooserOutcome::Unavailable);
            let r_unavail = start_export(
                &ext,
                window,
                cx,
                doc.clone(),
                options,
                PdfDestination::Choose,
            );
            cx.run_until_parked();
            assert_eq!(*r_unavail.borrow(), vec![PdfExportResult::Unavailable]);

            let closing_window = open_window(cx);
            chooser.set_manual(true);
            let r_closed = start_export(
                &ext,
                closing_window,
                cx,
                doc.clone(),
                options,
                PdfDestination::Choose,
            );
            cx.run_until_parked();
            let late_tx = chooser.take_pending().expect("pending dialog");

            AnyWindowHandle::from(closing_window)
                .update(cx, |_, win, _| win.remove_window())
                .unwrap();
            cx.run_until_parked();
            assert_eq!(*r_closed.borrow(), vec![PdfExportResult::Cancelled]);

            let _ = late_tx.send(PdfChooserOutcome::Chosen(fail_path.clone()));
            cx.run_until_parked();
            assert_eq!(*r_closed.borrow(), vec![PdfExportResult::Cancelled]);
            chooser.set_manual(false);

            let quiet_groups = pdf_export_groups(trace);
            assert_eq!(quiet_groups.len(), 2, "{quiet_groups:#?}");
            assert_pdf_export_group(trace, &quiet_groups[0], "chosen", None, "unavailable");
            assert_pdf_export_group(trace, &quiet_groups[1], "chosen", None, "cancelled");
            assert_print_layout_lines_are_trace_only_with_allowed_counts(trace, 2, 0);
            assert_no_warns_or_errors(trace);
            assert_privacy(
                trace,
                &[
                    canary_dir.to_string_lossy().into_owned(),
                    fail_path.to_string_lossy().into_owned(),
                ],
            );
        });

        // 2. Dialog, write, move, and cleanup failures log DEBUG result="failed"
        //    with `pages` on the result line, no `pages` on the group, and never
        //    leak the planted folder name, file name, or document text.
        capture_logs_on_all_threads(|trace| {
            chooser.push(PdfChooserOutcome::Failed);
            let r_dialog = start_export(
                &ext,
                window,
                cx,
                doc.clone(),
                options,
                PdfDestination::Choose,
            );
            cx.run_until_parked();
            assert_eq!(
                *r_dialog.borrow(),
                vec![PdfExportResult::Failed(PdfExportFailure::Dialog)]
            );

            chooser.push(PdfChooserOutcome::Chosen(fail_path.clone()));
            writer.fail_next_write(PdfExportFailure::Write);
            let r_write = start_export(
                &ext,
                window,
                cx,
                doc.clone(),
                options,
                PdfDestination::Choose,
            );
            cx.run_until_parked();
            assert_eq!(
                *r_write.borrow(),
                vec![PdfExportResult::Failed(PdfExportFailure::Write)]
            );

            writer.fail_next_commit(PdfWriteError::Failed(PdfExportFailure::Move));
            let r_move = start_export(
                &ext,
                window,
                cx,
                doc.clone(),
                options,
                PdfDestination::Path(fail_path.clone()),
            );
            cx.run_until_parked();
            assert_eq!(
                *r_move.borrow(),
                vec![PdfExportResult::Failed(PdfExportFailure::Move)]
            );

            writer.set_fail_remove(true);
            let r_cleanup = start_export(
                &ext,
                window,
                cx,
                doc,
                options,
                PdfDestination::Path(cleanup_path.clone()),
            );
            cx.run_until_parked();
            writer.set_fail_remove(false);
            assert_eq!(
                *r_cleanup.borrow(),
                vec![PdfExportResult::Failed(PdfExportFailure::Cleanup)]
            );

            let fail_groups = pdf_export_groups(trace);
            assert_eq!(fail_groups.len(), 4, "{fail_groups:#?}");
            assert_pdf_export_group(trace, &fail_groups[0], "chosen", None, "failed");
            assert_pdf_export_group(trace, &fail_groups[1], "chosen", None, "failed");
            assert_pdf_export_group(trace, &fail_groups[2], "given", None, "failed");
            assert_pdf_export_group(trace, &fail_groups[3], "given", None, "failed");
            // All 4 ran layout; write, move, and cleanup encoded a PDF (dialog failed before encode).
            assert_print_layout_lines_are_trace_only_with_allowed_counts(trace, 4, 3);
            assert_privacy(
                trace,
                &[
                    canary_dir.to_string_lossy().into_owned(),
                    fail_path.to_string_lossy().into_owned(),
                    cleanup_path.to_string_lossy().into_owned(),
                ],
            );
        });
    });
}

struct ChooserHandle(Arc<ScriptedChooser>);

impl PdfChooser for ChooserHandle {
    fn choose(
        &self,
        directory: &Path,
        suggested_name: &str,
        window: AnyWindowHandle,
        cx: &mut App,
    ) -> oneshot::Receiver<PdfChooserOutcome> {
        self.0.choose(directory, suggested_name, window, cx)
    }
}
