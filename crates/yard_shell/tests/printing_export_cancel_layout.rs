//! Acceptance tests for YARD#45: cancelling a PDF export while it lays out a
//! long document stops layout before it would have finished, leaves no
//! destination file or staging folder, ends the job as cancelled, and quits
//! cleanly on **Cancel Jobs and Quit** without `job-quit-check` timing out.
//!
//! Alone in this binary: installs one process-wide all-thread tracing
//! subscriber serialized behind `TEST_LOCK` so the `print-layout` entry gate
//! and `job-quit-check` / `export finished` observations are 100% deterministic
//! and never race on tracing's callsite interest cache.

#[path = "support/export_quit_platform.rs"]
mod platform;

use gpui::{AnyWindowHandle, PromptLevel};
use platform::{
    CANCEL_AND_QUIT, EXPORT_JOB_TITLE, Gate, HookWriter, JOBS_PROMPT_TITLE, KEEP_OPEN,
    ManualChooser, WAIT_AND_QUIT, dir_entries, has_staging_dir, init_production_shell,
    long_document, next_prompt_with_timeout, open_shell_window, run_app, sample_document,
    start_export, wait_with_timeout, yield_foreground,
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fmt,
    sync::{
        Arc, Mutex, Once,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tempfile::TempDir;
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_shell::{
    JobSnapshot, JobState, LastWindowPolicy, PdfChooserOutcome, PdfDestination, PdfExportResult,
    Quit, background_jobs_snapshot, set_last_window_policy, set_pdf_chooser, set_pdf_writer,
};
use yard_ui::{
    RichText,
    print_layout::{PrintDocument, PrintOptions},
};

const PROMPT_TIMEOUT: Duration = Duration::from_millis(500);
const LAYOUT_ENTER_TIMEOUT: Duration = Duration::from_secs(5);
const LONG_PARAGRAPHS: usize = 200;

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    name: String,
    target: String,
    level: Level,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    span_stack: Vec<u64>,
    level: Level,
    target: String,
    message: String,
    fields: BTreeMap<String, String>,
}

#[derive(Default)]
struct Captured {
    spans: BTreeMap<u64, SpanRecord>,
    events: Vec<EventRecord>,
}

static TEST_LOCK: Mutex<()> = Mutex::new(());
static INIT_TRACING: Once = Once::new();
static NEXT_SPAN_ID: AtomicU64 = AtomicU64::new(1);
static CAPTURED: Mutex<Option<Captured>> = Mutex::new(None);
static LAYOUT_ENTER_GATE: Mutex<Option<Arc<Gate>>> = Mutex::new(None);

thread_local! {
    static ENTERED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

struct ClearLayoutGate;

impl Drop for ClearLayoutGate {
    fn drop(&mut self) {
        if let Some(gate) = LAYOUT_ENTER_GATE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            gate.release();
        }
    }
}

fn arm_layout_enter_gate(gate: Arc<Gate>) -> ClearLayoutGate {
    *LAYOUT_ENTER_GATE.lock().unwrap_or_else(|e| e.into_inner()) = Some(gate);
    ClearLayoutGate
}

#[derive(Default)]
struct FieldVisitor(BTreeMap<String, String>);

impl Visit for FieldVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.record_str(field, &format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }
}

struct LayoutGateTrace;

impl Subscriber for LayoutGateTrace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::always()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let id = NEXT_SPAN_ID.fetch_add(1, Ordering::Relaxed);
        let mut visitor = FieldVisitor::default();
        attributes.record(&mut visitor);
        let metadata = attributes.metadata();
        let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(captured) = guard.as_mut() {
            captured.spans.insert(
                id,
                SpanRecord {
                    id,
                    name: metadata.name().to_owned(),
                    target: metadata.target().to_owned(),
                    level: *metadata.level(),
                    fields: visitor.0,
                },
            );
        }
        Id::from_u64(id)
    }

    fn record(&self, span: &Id, values: &Record<'_>) {
        let mut visitor = FieldVisitor::default();
        values.record(&mut visitor);
        let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(captured) = guard.as_mut()
            && let Some(record) = captured.spans.get_mut(&span.into_u64())
        {
            record.fields.extend(visitor.0);
        }
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);
        let message = visitor.0.remove("message").unwrap_or_default();
        let span_stack = if let Some(parent) = event.parent() {
            vec![parent.into_u64()]
        } else if event.is_contextual() {
            ENTERED.with(|stack| stack.borrow().clone())
        } else {
            Vec::new()
        };
        let metadata = event.metadata();
        let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(captured) = guard.as_mut() {
            captured.events.push(EventRecord {
                span_stack,
                level: *metadata.level(),
                target: metadata.target().to_owned(),
                message,
                fields: visitor.0,
            });
        }
    }

    fn enter(&self, span: &Id) {
        let id = span.into_u64();
        ENTERED.with(|stack| stack.borrow_mut().push(id));
        let is_print_layout = {
            let guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .as_ref()
                .and_then(|captured| captured.spans.get(&id))
                .is_some_and(|record| record.name == "print-layout")
        };
        if is_print_layout {
            let gate = LAYOUT_ENTER_GATE
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            if let Some(gate) = gate {
                gate.wait();
            }
        }
    }

    fn exit(&self, span: &Id) {
        let id = span.into_u64();
        ENTERED.with(|stack| {
            let mut stack = stack.borrow_mut();
            if let Some(pos) = stack.iter().rposition(|entry| *entry == id) {
                stack.remove(pos);
            }
        });
    }
}

struct CaptureResult {
    spans: Vec<SpanRecord>,
    events: Vec<EventRecord>,
}

impl CaptureResult {
    fn shell_groups(&self, name: &str) -> Vec<&SpanRecord> {
        self.spans
            .iter()
            .filter(|span| span.target.starts_with("yard_shell") && span.name == name)
            .collect()
    }

    fn layout_groups(&self, name: &str) -> Vec<&SpanRecord> {
        self.spans
            .iter()
            .filter(|span| span.target.contains("print_layout") && span.name == name)
            .collect()
    }

    fn events_in(&self, span: &SpanRecord) -> Vec<&EventRecord> {
        self.events
            .iter()
            .filter(|event| event.span_stack.contains(&span.id))
            .collect()
    }
}

fn capture_all_threads<R>(run: impl FnOnce() -> R) -> (R, CaptureResult) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    INIT_TRACING.call_once(|| {
        tracing::subscriber::set_global_default(LayoutGateTrace).unwrap();
    });
    *CAPTURED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Captured::default());
    let output = run();
    let captured = CAPTURED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .unwrap_or_default();
    let result = CaptureResult {
        spans: captured.spans.into_values().collect(),
        events: captured.events,
    };
    (output, result)
}

/// Builds a multi-page document whose first `valid_paragraphs` paragraphs are
/// normal wrapping Latin text and whose final paragraph contains a CJK glyph
/// (`漢字`) missing from the bundled fonts. Pre-layout validation accepts it;
/// layout refuses it as `UnsupportedGlyph` only if it reaches the final paragraph.
fn long_document_with_tail_missing_glyph(marker: &str, valid_paragraphs: usize) -> PrintDocument {
    let mut rich = RichText::new().bold(marker);
    for idx in 1..=valid_paragraphs {
        rich = rich.text(format!(
            "\n{marker} paragraph {idx:04}: cooperative cancellation stops long PDF layout between paragraphs without waiting for the entire document to paginate."
        ));
    }
    rich = rich.text(format!("\n{marker} tail paragraph missing glyph 漢字"));
    PrintDocument::from_rich_text(&rich)
}

fn active_jobs(snapshots: &[JobSnapshot]) -> Vec<JobSnapshot> {
    snapshots
        .iter()
        .filter(|job| {
            matches!(
                job.state,
                JobState::Queued | JobState::Running | JobState::Cancelling
            )
        })
        .cloned()
        .collect()
}

fn export_jobs(snapshots: &[JobSnapshot]) -> Vec<JobSnapshot> {
    snapshots
        .iter()
        .filter(|job| job.title.as_ref() == EXPORT_JOB_TITLE)
        .cloned()
        .collect()
}

fn assert_jobs_prompt(prompt: &platform::PendingPrompt, expected_count: usize) {
    assert_eq!(prompt.level, PromptLevel::Warning);
    assert_eq!(prompt.message, JOBS_PROMPT_TITLE);
    assert_eq!(
        prompt.labels(),
        vec![
            KEEP_OPEN.to_owned(),
            CANCEL_AND_QUIT.to_owned(),
            WAIT_AND_QUIT.to_owned(),
        ]
    );
    assert!(
        prompt.answers[0].is_cancel(),
        "Keep Open must carry the cancel role"
    );
    let detail = prompt.detail.as_deref().unwrap_or("");
    let count = expected_count.to_string();
    assert!(
        detail.split_whitespace().any(|word| word == count),
        "jobs prompt detail should mention {expected_count} job(s), got: {detail:?}"
    );
}

fn assert_layout_stopped_before_finishing(capture: &CaptureResult) {
    let layout_spans = capture.layout_groups("print-layout");
    assert_eq!(
        layout_spans.len(),
        1,
        "export must have entered print-layout once before stopping: {layout_spans:#?}"
    );
    let layout_events = capture.events_in(layout_spans[0]);
    assert!(
        layout_events
            .iter()
            .any(|event| event.message == "layout stopped"),
        "cancelled layout must emit `layout stopped` inside print-layout: {layout_events:#?}"
    );
    let refused_events: Vec<_> = layout_events
        .iter()
        .filter(|event| {
            event.message == "layout refused" || event.fields.contains_key("refusal_count")
        })
        .collect();
    assert!(
        refused_events.is_empty(),
        "cancelled layout must stop rather than refusing a later paragraph: {refused_events:#?}"
    );
    let completed_pages: Vec<_> = layout_events
        .iter()
        .filter(|event| {
            event.message == "pages laid out"
                || event
                    .fields
                    .get("page_count")
                    .and_then(|v| v.parse::<usize>().ok())
                    .is_some_and(|count| count > 0)
        })
        .collect();
    assert!(
        completed_pages.is_empty(),
        "layout must stop when cancelled rather than laying out all pages: {completed_pages:#?}"
    );

    let encode_spans = capture.layout_groups("pdf-encode");
    assert!(
        encode_spans.is_empty(),
        "write_pdf must never run after layout stops on cancel: {encode_spans:#?}"
    );

    let export_spans = capture.shell_groups("pdf-export");
    assert_eq!(
        export_spans.len(),
        1,
        "expected one pdf-export group: {export_spans:#?}"
    );
    assert_eq!(export_spans[0].level, Level::INFO, "{export_spans:#?}");
    let finished: Vec<_> = capture
        .events_in(export_spans[0])
        .into_iter()
        .filter(|event| {
            event.target.starts_with("yard_shell") && event.message == "export finished"
        })
        .collect();
    assert_eq!(
        finished.len(),
        1,
        "expected one `export finished` event: {finished:#?}"
    );
    assert_eq!(finished[0].level, Level::DEBUG);
    assert_eq!(
        finished[0].fields.get("result").map(String::as_str),
        Some("cancelled"),
        "{finished:#?}"
    );
    assert_eq!(
        finished[0].fields.get("pages").map(String::as_str),
        Some("0"),
        "cancelled export that stopped during layout must record pages=0: {finished:#?}"
    );

    let quit_checks = capture.shell_groups("job-quit-check");
    assert_eq!(
        quit_checks.len(),
        1,
        "expected one job-quit-check group: {quit_checks:#?}"
    );
    assert_eq!(
        quit_checks[0].fields.get("answer").map(String::as_str),
        Some("cancel-jobs-and-quit"),
        "{quit_checks:#?}"
    );
    let outcomes: Vec<_> = capture
        .events_in(quit_checks[0])
        .into_iter()
        .filter(|event| event.fields.contains_key("outcome"))
        .collect();
    assert_eq!(outcomes.len(), 1, "{outcomes:#?}");
    assert_ne!(
        outcomes[0].fields.get("outcome").map(String::as_str),
        Some("timed-out"),
        "cancelling during layout must quit without job-quit-check outcome=timed-out: {outcomes:#?}"
    );
    assert_eq!(
        outcomes[0].fields.get("outcome").map(String::as_str),
        Some("quit"),
        "{outcomes:#?}"
    );
}

#[test]
fn quit_cancel_during_layout_stops_before_finishing_and_quits_without_timeout() {
    let temp_dir = TempDir::new().unwrap();
    let target = temp_dir.path().join("cancel-during-layout.pdf");
    let (writer, writer_state) = HookWriter::new();
    let (gate, arrived, release) = Gate::new();

    let results_at_quit = Arc::new(Mutex::new(Vec::new()));
    let jobs_at_quit = Arc::new(Mutex::new(Vec::new()));
    let running_during_layout = Arc::new(Mutex::new(false));
    let cancelling_during_layout = Arc::new(Mutex::new(false));

    let r_quit = results_at_quit.clone();
    let j_quit = jobs_at_quit.clone();
    let r_during = running_during_layout.clone();
    let c_during = cancelling_during_layout.clone();
    let target_in_app = target.clone();
    let gate_for_app = gate.clone();

    let (control, capture) = capture_all_threads(|| {
        let _clear_gate = arm_layout_enter_gate(gate);
        run_app(move |cx, control| {
            let ext = init_production_shell(cx);
            set_pdf_writer(cx, writer);
            let __open_1 = open_shell_window(cx);
            cx.spawn(async move |cx| {
                let window = __open_1.await;

                let mut prompts = control.take_prompt_receiver();

                control.register_gate(gate_for_app);

                let (results, _done_rx) = cx.update(|cx| {
                    start_export(
                        &ext,
                        window,
                        cx,
                        long_document("CANCEL-DURING-LAYOUT", LONG_PARAGRAPHS),
                        PrintOptions::default(),
                        PdfDestination::Path(target_in_app),
                    )
                });

                let results_for_quit_hook = results.clone();
                control.on_platform_quit(move || {
                    *r_quit.lock().unwrap() = results_for_quit_hook.lock().unwrap().clone();
                });
                cx.update(|cx| {
                    cx.on_app_quit(move |cx| {
                        *j_quit.lock().unwrap() = background_jobs_snapshot(cx);
                        std::future::ready(())
                    })
                    .detach();
                });

                cx.spawn(async move |cx| {
                    wait_with_timeout(arrived, cx, LAYOUT_ENTER_TIMEOUT)
                        .await
                        .expect("export entered print-layout on background worker");

                    let snap = cx.update(|cx| background_jobs_snapshot(cx));
                    *r_during.lock().unwrap() = active_jobs(&snap).iter().any(|job| {
                        job.title.as_ref() == EXPORT_JOB_TITLE && job.state == JobState::Running
                    });

                    cx.update(|cx| yard_shell::dispatch_action(cx, &Quit));
                    let prompt = next_prompt_with_timeout(&mut prompts, cx, PROMPT_TIMEOUT)
                        .await
                        .expect("quitting during layout must ask the jobs prompt");
                    assert_jobs_prompt(&prompt, 1);

                    prompt.answer_label(CANCEL_AND_QUIT);
                    yield_foreground(cx, 4).await;
                    assert_eq!(
                        control.quit_calls(),
                        0,
                        "Cancel Jobs and Quit must wait until the export stops"
                    );
                    let snap = cx.update(|cx| background_jobs_snapshot(cx));
                    *c_during.lock().unwrap() = active_jobs(&snap).iter().any(|job| {
                        job.title.as_ref() == EXPORT_JOB_TITLE && job.state == JobState::Cancelling
                    });

                    release.release();
                })
                .detach();
            })
            .detach();
        })
    });

    assert_eq!(control.recorded_prompts().len(), 1);
    assert!(
        *running_during_layout.lock().unwrap(),
        "export job must be Running while inside print-layout"
    );
    assert!(
        *cancelling_during_layout.lock().unwrap(),
        "export job must enter Cancelling after Cancel Jobs and Quit"
    );
    assert_eq!(
        control.quit_calls(),
        1,
        "app must quit once cancelled layout stops"
    );
    assert_eq!(
        *results_at_quit.lock().unwrap(),
        vec![PdfExportResult::Cancelled],
        "Cancelled must be delivered before the app quits"
    );
    {
        let state = writer_state.lock().unwrap();
        assert_eq!(
            state.write_calls.load(Ordering::SeqCst),
            0,
            "write_temp must never run when cancelled during layout"
        );
        assert_eq!(
            state.commit_calls.load(Ordering::SeqCst),
            0,
            "commit_temp must never run when cancelled during layout"
        );
    }
    assert!(!target.exists(), "no destination file may exist on cancel");
    assert!(
        !has_staging_dir(temp_dir.path()),
        "no .yard-pdf- staging folder may exist when cancelled during layout"
    );
    assert!(
        dir_entries(temp_dir.path()).is_empty(),
        "export directory must remain empty"
    );

    let quit_jobs = jobs_at_quit.lock().unwrap();
    assert!(active_jobs(&quit_jobs).is_empty());
    let finished = export_jobs(&quit_jobs);
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].state, JobState::Cancelled);

    assert_layout_stopped_before_finishing(&capture);
}

#[test]
fn last_window_close_cancel_during_layout_stops_before_finishing() {
    let temp_dir = TempDir::new().unwrap();
    let target = temp_dir.path().join("last-window-cancel-during-layout.pdf");
    let (writer, writer_state) = HookWriter::new();
    let (gate, arrived, release) = Gate::new();

    let results_at_quit = Arc::new(Mutex::new(Vec::new()));
    let jobs_at_quit = Arc::new(Mutex::new(Vec::new()));

    let r_quit = results_at_quit.clone();
    let j_quit = jobs_at_quit.clone();
    let target_in_app = target.clone();
    let gate_for_app = gate.clone();

    let (control, capture) = capture_all_threads(|| {
        let _clear_gate = arm_layout_enter_gate(gate);
        run_app(move |cx, control| {
            let ext = init_production_shell(cx);
            set_last_window_policy(cx, LastWindowPolicy::Quit);
            set_pdf_writer(cx, writer);
            let __open_1 = open_shell_window(cx);
            cx.spawn(async move |cx| {
                let window = __open_1.await;

                let mut prompts = control.take_prompt_receiver();

                control.register_gate(gate_for_app);

                let (results, _done_rx) = cx.update(|cx| {
                    start_export(
                        &ext,
                        window,
                        cx,
                        long_document("LAST-WINDOW-CANCEL-LAYOUT", LONG_PARAGRAPHS),
                        PrintOptions::default(),
                        PdfDestination::Path(target_in_app),
                    )
                });

                let results_for_quit_hook = results.clone();
                control.on_platform_quit(move || {
                    *r_quit.lock().unwrap() = results_for_quit_hook.lock().unwrap().clone();
                });
                cx.update(|cx| {
                    cx.on_app_quit(move |cx| {
                        *j_quit.lock().unwrap() = background_jobs_snapshot(cx);
                        std::future::ready(())
                    })
                    .detach();
                });

                cx.spawn(async move |cx| {
                    wait_with_timeout(arrived, cx, LAYOUT_ENTER_TIMEOUT)
                        .await
                        .expect("export entered print-layout on background worker");

                    assert!(!control.simulate_close(window.into()));
                    let prompt = next_prompt_with_timeout(&mut prompts, cx, PROMPT_TIMEOUT)
                        .await
                        .expect("closing last window during layout must ask the jobs prompt");
                    assert_jobs_prompt(&prompt, 1);

                    prompt.answer_label(CANCEL_AND_QUIT);
                    yield_foreground(cx, 4).await;
                    assert_eq!(control.quit_calls(), 0);

                    release.release();
                })
                .detach();
            })
            .detach();
        })
    });

    assert_eq!(control.recorded_prompts().len(), 1);
    assert_eq!(control.quit_calls(), 1);
    assert_eq!(
        *results_at_quit.lock().unwrap(),
        vec![PdfExportResult::Cancelled]
    );
    {
        let state = writer_state.lock().unwrap();
        assert_eq!(state.write_calls.load(Ordering::SeqCst), 0);
        assert_eq!(state.commit_calls.load(Ordering::SeqCst), 0);
    }
    assert!(!target.exists());
    assert!(!has_staging_dir(temp_dir.path()));
    assert!(dir_entries(temp_dir.path()).is_empty());

    let quit_jobs = jobs_at_quit.lock().unwrap();
    assert!(active_jobs(&quit_jobs).is_empty());
    let finished = export_jobs(&quit_jobs);
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].state, JobState::Cancelled);

    assert_layout_stopped_before_finishing(&capture);
}

#[test]
fn choose_owner_window_close_before_dialog_opens_cancels_without_job_or_file() {
    // Case A: Owner window closes while Choose preflight layout is running,
    // before the save dialog opens.
    {
        let temp_dir = TempDir::new().unwrap();
        let target = temp_dir.path().join("choose-preflight-closed.pdf");
        let chooser = ManualChooser::new(false);
        chooser.push(PdfChooserOutcome::Chosen(target.clone()));
        let chooser_in_app = chooser.clone();
        let (writer, writer_state) = HookWriter::new();
        let (gate, arrived, release) = Gate::new();
        let gate_for_app = gate.clone();

        let results_out = Arc::new(Mutex::new(Vec::new()));
        let jobs_during_preflight = Arc::new(Mutex::new(Vec::new()));
        let jobs_after = Arc::new(Mutex::new(Vec::new()));
        let remaining_windows = Arc::new(Mutex::new(Vec::new()));
        let keeper_handle = Arc::new(Mutex::new(None));

        let r_out = results_out.clone();
        let j_during = jobs_during_preflight.clone();
        let j_after = jobs_after.clone();
        let rem_win = remaining_windows.clone();
        let k_handle = keeper_handle.clone();
        let chooser_for_task = chooser.clone();

        let (control, capture) = capture_all_threads(|| {
            let _clear_gate = arm_layout_enter_gate(gate);
            run_app(move |cx, control| {
                let ext = init_production_shell(cx);
                set_pdf_chooser(cx, Box::new(chooser_in_app));
                set_pdf_writer(cx, writer);
                let __open_1 = open_shell_window(cx);
                let __open_2 = open_shell_window(cx);
                cx.spawn(async move |cx| {
                    let owner = __open_1.await;
                    let keeper = __open_2.await;

                    *k_handle.lock().unwrap() = Some(AnyWindowHandle::from(keeper));

                    control.register_gate(gate_for_app);
                    let (results, done_rx) = cx.update(|cx| {
                        start_export(
                            &ext,
                            owner,
                            cx,
                            long_document_with_tail_missing_glyph(
                                "CHOOSE-PREFLIGHT",
                                LONG_PARAGRAPHS,
                            ),
                            PrintOptions::default(),
                            PdfDestination::Choose,
                        )
                    });

                    cx.spawn(async move |cx| {
                        wait_with_timeout(arrived, cx, LAYOUT_ENTER_TIMEOUT)
                            .await
                            .expect("Choose preflight entered print-layout");

                        assert_eq!(
                            chooser_for_task.calls(),
                            0,
                            "save dialog must not have opened during preflight layout"
                        );
                        *j_during.lock().unwrap() = cx.update(|cx| background_jobs_snapshot(cx));

                        assert!(
                            !control.simulate_close(owner.into()),
                            "YARD owns the owner window close"
                        );
                        yield_foreground(cx, 6).await;
                        *rem_win.lock().unwrap() = cx.update(|cx| cx.windows());

                        release.release();
                        let delivered = wait_with_timeout(done_rx, cx, LAYOUT_ENTER_TIMEOUT)
                            .await
                            .expect("Choose export must settle Cancelled when owner window closes");
                        assert_eq!(delivered, PdfExportResult::Cancelled);
                        yield_foreground(cx, 4).await;

                        *r_out.lock().unwrap() = results.lock().unwrap().clone();
                        *j_after.lock().unwrap() = cx.update(|cx| background_jobs_snapshot(cx));
                        control.finish();
                    })
                    .detach();
                })
                .detach();
            })
        });

        assert!(
            control.recorded_prompts().is_empty(),
            "closing Choose owner window before dialog opens must show no prompt: {:?}",
            control.recorded_prompts()
        );
        assert_eq!(control.quit_calls(), 0);
        assert_eq!(
            *remaining_windows.lock().unwrap(),
            vec![keeper_handle.lock().unwrap().unwrap()],
            "only the keeper window should remain after closing the owner window"
        );
        assert_eq!(
            chooser.calls(),
            0,
            "save dialog must never open after the owner window closed during preflight"
        );
        assert_eq!(
            *results_out.lock().unwrap(),
            vec![PdfExportResult::Cancelled]
        );
        assert!(
            jobs_during_preflight.lock().unwrap().is_empty(),
            "Choose preflight before dialog must count no background job (saw {} job(s))",
            jobs_during_preflight.lock().unwrap().len()
        );
        assert!(
            jobs_after.lock().unwrap().is_empty(),
            "cancelled Choose export before dialog must leave no background job (saw {} job(s))",
            jobs_after.lock().unwrap().len()
        );
        {
            let state = writer_state.lock().unwrap();
            assert_eq!(state.write_calls.load(Ordering::SeqCst), 0);
            assert_eq!(state.commit_calls.load(Ordering::SeqCst), 0);
        }
        assert!(!target.exists());
        assert!(!has_staging_dir(temp_dir.path()));
        assert!(dir_entries(temp_dir.path()).is_empty());

        let layout_spans = capture.layout_groups("print-layout");
        assert_eq!(layout_spans.len(), 1, "{layout_spans:#?}");
        let layout_events = capture.events_in(layout_spans[0]);
        assert!(
            layout_events
                .iter()
                .any(|event| event.message == "layout stopped"),
            "preflight layout must stop on owner close: {layout_events:#?}"
        );
        assert!(
            layout_events
                .iter()
                .all(|event| event.message != "pages laid out" && event.message != "layout refused"),
            "preflight layout must neither complete nor refuse after owner close: {layout_events:#?}"
        );
        assert!(capture.layout_groups("pdf-encode").is_empty());
        assert!(
            capture.shell_groups("job-submit").is_empty(),
            "Choose preflight must never submit a background job"
        );
        assert!(
            capture.shell_groups("job-run").is_empty(),
            "Choose preflight must never run a background job"
        );

        let export_spans = capture.shell_groups("pdf-export");
        assert_eq!(export_spans.len(), 1, "{export_spans:#?}");
        assert_eq!(
            export_spans[0]
                .fields
                .get("destination")
                .map(String::as_str),
            Some("chosen"),
            "{export_spans:#?}"
        );
        let finished: Vec<_> = capture
            .events_in(export_spans[0])
            .into_iter()
            .filter(|event| event.message == "export finished")
            .collect();
        assert_eq!(finished.len(), 1, "{finished:#?}");
        assert_eq!(
            finished[0].fields.get("result").map(String::as_str),
            Some("cancelled")
        );
        assert_eq!(
            finished[0].fields.get("pages").map(String::as_str),
            Some("0")
        );
    }

    // Case B: Owner window closes immediately after export_pdf(Choose) starts,
    // before preflight or the save dialog even runs.
    {
        let temp_dir = TempDir::new().unwrap();
        let target = temp_dir.path().join("choose-immediate-closed.pdf");
        let chooser = ManualChooser::new(false);
        chooser.push(PdfChooserOutcome::Chosen(target.clone()));
        let chooser_in_app = chooser.clone();
        let (writer, writer_state) = HookWriter::new();

        let results_out = Arc::new(Mutex::new(Vec::new()));
        let jobs_after = Arc::new(Mutex::new(Vec::new()));
        let r_out = results_out.clone();
        let j_after = jobs_after.clone();

        let (control, capture) = capture_all_threads(|| {
            run_app(move |cx, control| {
                let ext = init_production_shell(cx);
                set_pdf_chooser(cx, Box::new(chooser_in_app));
                set_pdf_writer(cx, writer);
                let __open_1 = open_shell_window(cx);
                let __open_2 = open_shell_window(cx);
                cx.spawn(async move |cx| {
                    let owner = __open_1.await;
                    let _keeper = __open_2.await;

                    let (results, done_rx) = cx.update(|cx| {
                        start_export(
                            &ext,
                            owner,
                            cx,
                            sample_document("CHOOSE-IMMEDIATE-CLOSE"),
                            PrintOptions::default(),
                            PdfDestination::Choose,
                        )
                    });
                    AnyWindowHandle::from(owner)
                        .update(cx, |_, window, _| window.remove_window())
                        .unwrap();

                    cx.spawn(async move |cx| {
                        let delivered = wait_with_timeout(done_rx, cx, LAYOUT_ENTER_TIMEOUT)
                            .await
                            .expect(
                                "Choose export must settle Cancelled when owner closes at once",
                            );
                        assert_eq!(delivered, PdfExportResult::Cancelled);
                        yield_foreground(cx, 4).await;
                        *r_out.lock().unwrap() = results.lock().unwrap().clone();
                        *j_after.lock().unwrap() = cx.update(|cx| background_jobs_snapshot(cx));
                        control.finish();
                    })
                    .detach();
                })
                .detach();
            })
        });

        assert!(control.recorded_prompts().is_empty());
        assert_eq!(control.quit_calls(), 0);
        assert_eq!(chooser.calls(), 0);
        assert_eq!(
            *results_out.lock().unwrap(),
            vec![PdfExportResult::Cancelled]
        );
        assert!(jobs_after.lock().unwrap().is_empty());
        {
            let state = writer_state.lock().unwrap();
            assert_eq!(state.write_calls.load(Ordering::SeqCst), 0);
            assert_eq!(state.commit_calls.load(Ordering::SeqCst), 0);
        }
        assert!(!target.exists());
        assert!(!has_staging_dir(temp_dir.path()));
        assert!(dir_entries(temp_dir.path()).is_empty());
        assert!(capture.shell_groups("job-submit").is_empty());
        assert!(capture.shell_groups("job-run").is_empty());
        assert!(capture.layout_groups("pdf-encode").is_empty());
        let export_spans = capture.shell_groups("pdf-export");
        assert_eq!(export_spans.len(), 1, "{export_spans:#?}");
        assert_eq!(
            export_spans[0]
                .fields
                .get("destination")
                .map(String::as_str),
            Some("chosen")
        );
        let finished: Vec<_> = capture
            .events_in(export_spans[0])
            .into_iter()
            .filter(|event| event.message == "export finished")
            .collect();
        assert_eq!(finished.len(), 1, "{finished:#?}");
        assert_eq!(
            finished[0].fields.get("result").map(String::as_str),
            Some("cancelled")
        );
        assert_eq!(
            finished[0].fields.get("pages").map(String::as_str),
            Some("0")
        );
    }
}
