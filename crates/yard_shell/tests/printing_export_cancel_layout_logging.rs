//! Lifecycle trace, diagnostic log, and privacy test for YARD#45:
//! cancelling a PDF export while it lays out a long document logs
//! `export finished` with `result=cancelled` once, emits no `WARN`/`ERROR`,
//! and never leaks the destination path, folder name, file name, staging
//! directory name, or document text.
//!
//! Alone in this binary: installs one process-wide all-thread tracing
//! subscriber and `log` diagnostic logger serialized behind `TEST_LOCK`, so no
//! other test can race on `print-layout` entry or callsite interest caching
//! across repeated runs (20/20).

#[path = "support/export_quit_platform.rs"]
mod platform;

use platform::{
    CANCEL_AND_QUIT, EXPORT_JOB_TITLE, Gate, HookWriter, ManualChooser, dir_entries,
    has_staging_dir, init_production_shell, long_document, next_prompt_with_timeout,
    open_shell_window, run_app, start_export, wait_with_timeout, yield_foreground,
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fmt, fs,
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
    PdfChooserOutcome, PdfDestination, PdfExportResult, Quit, set_pdf_chooser, set_pdf_writer,
};
use yard_ui::print_layout::PrintOptions;

const PROMPT_TIMEOUT: Duration = Duration::from_millis(500);
const LAYOUT_ENTER_TIMEOUT: Duration = Duration::from_secs(5);
const LONG_PARAGRAPHS: usize = 200;

const CANARY_FOLDER: &str = "canary-layout-cancel-vault-9c4d";
const CANARY_FILE: &str = "canary-layout-cancel-report-7e2a.pdf";
const CANARY_STEM: &str = "canary-layout-cancel-report-7e2a";
const CANARY_BODY: &str = "canarylayoutcancelbody5f8b";

const STATIC_CANARIES: &[&str] = &[
    ".yard-pdf-",
    CANARY_FOLDER,
    CANARY_FILE,
    CANARY_STEM,
    CANARY_BODY,
    EXPORT_JOB_TITLE,
];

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

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    level: log::Level,
    target: String,
    message: String,
}

#[derive(Default)]
struct Captured {
    spans: BTreeMap<u64, SpanRecord>,
    events: Vec<EventRecord>,
    diagnostics: Vec<DiagnosticRecord>,
}

static TEST_LOCK: Mutex<()> = Mutex::new(());
static INIT_LOGGING: Once = Once::new();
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

struct AllThreadsTrace;

impl Subscriber for AllThreadsTrace {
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

struct AllThreadsDiagnostics;

impl log::Log for AllThreadsDiagnostics {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(captured) = guard.as_mut() {
            captured.diagnostics.push(DiagnosticRecord {
                level: record.level(),
                target: record.target().to_owned(),
                message: record.args().to_string(),
            });
        }
    }

    fn flush(&self) {}
}

struct CaptureResult {
    spans: Vec<SpanRecord>,
    events: Vec<EventRecord>,
    diagnostics: Vec<DiagnosticRecord>,
}

impl CaptureResult {
    fn groups(&self, name: &str) -> Vec<&SpanRecord> {
        self.spans
            .iter()
            .filter(|span| span.target.starts_with("yard_shell") && span.name == name)
            .collect()
    }

    fn events_in(&self, span: &SpanRecord) -> Vec<&EventRecord> {
        self.events
            .iter()
            .filter(|event| event.span_stack.contains(&span.id))
            .collect()
    }

    fn assert_no_warns_or_errors(&self) {
        let bad_events: Vec<_> = self
            .events
            .iter()
            .filter(|event| {
                event.target.starts_with("yard_")
                    && matches!(event.level, Level::WARN | Level::ERROR)
            })
            .collect();
        assert!(
            bad_events.is_empty(),
            "unexpected WARN/ERROR tracing events: {bad_events:#?}"
        );
        let bad_diagnostics: Vec<_> = self
            .diagnostics
            .iter()
            .filter(|record| {
                record.target.starts_with("yard_")
                    && matches!(record.level, log::Level::Warn | log::Level::Error)
            })
            .collect();
        assert!(
            bad_diagnostics.is_empty(),
            "unexpected WARN/ERROR diagnostic records: {bad_diagnostics:#?}"
        );
    }

    fn assert_privacy(&self, extra_canaries: &[String]) {
        let mut canaries: Vec<&str> = STATIC_CANARIES.to_vec();
        for extra in extra_canaries {
            if !extra.is_empty() {
                canaries.push(extra.as_str());
            }
        }
        for span in &self.spans {
            let rendered = format!("{span:?}");
            for canary in &canaries {
                assert!(
                    !rendered.contains(canary),
                    "tracing span leaked {canary:?}: {rendered}"
                );
            }
        }
        for event in &self.events {
            let rendered = format!("{event:?}");
            for canary in &canaries {
                assert!(
                    !rendered.contains(canary),
                    "tracing event leaked {canary:?}: {rendered}"
                );
            }
        }
        for record in &self.diagnostics {
            let rendered = format!("{:?} {} {}", record.level, record.target, record.message);
            for canary in &canaries {
                assert!(
                    !rendered.contains(canary),
                    "diagnostic log leaked {canary:?}: {rendered}"
                );
            }
        }
    }
}

fn capture_all_threads<R>(run: impl FnOnce() -> R) -> (R, CaptureResult) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    INIT_LOGGING.call_once(|| {
        tracing::subscriber::set_global_default(AllThreadsTrace).unwrap();
        log::set_logger(&AllThreadsDiagnostics).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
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
        diagnostics: captured.diagnostics,
    };
    (output, result)
}

#[test]
fn cancelled_export_during_layout_logs_export_finished_once_without_errors_or_paths() {
    let temp_dir = TempDir::new().unwrap();
    let canary_dir = temp_dir.path().join(CANARY_FOLDER);
    fs::create_dir_all(&canary_dir).unwrap();
    let target = canary_dir.join(CANARY_FILE);
    let extra_canaries = vec![
        canary_dir.to_string_lossy().into_owned(),
        target.to_string_lossy().into_owned(),
    ];

    let (writer, writer_state) = HookWriter::new();
    let (gate, arrived, release) = Gate::new();
    let results_at_quit = Arc::new(Mutex::new(Vec::new()));
    let r_quit = results_at_quit.clone();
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
                        long_document(CANARY_BODY, LONG_PARAGRAPHS),
                        PrintOptions::default(),
                        PdfDestination::Path(target_in_app),
                    )
                });
                let results_for_quit = results.clone();
                control.on_platform_quit(move || {
                    *r_quit.lock().unwrap() = results_for_quit.lock().unwrap().clone();
                });

                cx.spawn(async move |cx| {
                    wait_with_timeout(arrived, cx, LAYOUT_ENTER_TIMEOUT)
                        .await
                        .expect("export entered print-layout on background worker");
                    cx.update(|cx| yard_shell::dispatch_action(cx, &Quit));
                    let prompt = next_prompt_with_timeout(&mut prompts, cx, PROMPT_TIMEOUT)
                        .await
                        .expect("quit prompt for Cancel during layout");
                    prompt.answer_label(CANCEL_AND_QUIT);
                    yield_foreground(cx, 4).await;
                    release.release();
                })
                .detach();
            })
            .detach();
        })
    });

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
    assert!(!has_staging_dir(&canary_dir));
    assert!(dir_entries(&canary_dir).is_empty());

    // Layout must have entered print-layout and stopped before finishing.
    let layout_spans: Vec<_> = capture
        .spans
        .iter()
        .filter(|span| span.target.contains("print_layout") && span.name == "print-layout")
        .collect();
    assert_eq!(layout_spans.len(), 1, "{layout_spans:#?}");
    let completed_pages: Vec<_> = capture
        .events_in(layout_spans[0])
        .into_iter()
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
    assert!(
        capture
            .spans
            .iter()
            .all(|span| !(span.target.contains("print_layout") && span.name == "pdf-encode")),
        "write_pdf must never run after layout stops on cancel"
    );

    // `export finished` must be logged exactly once with result=cancelled and pages=0.
    let all_export_finished: Vec<_> = capture
        .events
        .iter()
        .filter(|event| event.message == "export finished")
        .collect();
    assert_eq!(
        all_export_finished.len(),
        1,
        "cancelled export must log `export finished` exactly once: {all_export_finished:#?}"
    );
    let export_spans = capture.groups("pdf-export");
    assert_eq!(export_spans.len(), 1, "{export_spans:#?}");
    assert_eq!(export_spans[0].level, Level::INFO);
    let in_export_finished: Vec<_> = capture
        .events_in(export_spans[0])
        .into_iter()
        .filter(|event| event.message == "export finished")
        .collect();
    assert_eq!(in_export_finished.len(), 1, "{in_export_finished:#?}");
    assert_eq!(in_export_finished[0].level, Level::DEBUG);
    assert_eq!(
        in_export_finished[0]
            .fields
            .get("result")
            .map(String::as_str),
        Some("cancelled"),
        "{in_export_finished:#?}"
    );
    assert_eq!(
        in_export_finished[0]
            .fields
            .get("pages")
            .map(String::as_str),
        Some("0"),
        "{in_export_finished:#?}"
    );

    // Background job lifecycle groups and quit check outcome.
    let submits = capture.groups("job-submit");
    assert_eq!(submits.len(), 1, "{submits:#?}");
    assert_eq!(
        submits[0].fields.get("result").map(String::as_str),
        Some("queued"),
        "{submits:#?}"
    );
    let runs = capture.groups("job-run");
    assert_eq!(runs.len(), 1, "{runs:#?}");
    let run_results: Vec<_> = capture
        .events_in(runs[0])
        .into_iter()
        .filter(|event| event.fields.contains_key("result"))
        .collect();
    assert_eq!(run_results.len(), 1, "{run_results:#?}");
    assert_eq!(run_results[0].level, Level::DEBUG);
    assert_eq!(
        run_results[0].fields.get("result").map(String::as_str),
        Some("cancelled"),
        "{run_results:#?}"
    );
    let job_id = runs[0].fields.get("job").expect("job-run job id");

    let cancels = capture.groups("job-cancel");
    assert_eq!(cancels.len(), 1, "{cancels:#?}");
    assert_eq!(cancels[0].level, Level::INFO);
    assert_eq!(cancels[0].fields.get("job"), Some(job_id));
    assert_eq!(
        cancels[0].fields.get("state").map(String::as_str),
        Some("running")
    );

    let checks = capture.groups("job-quit-check");
    assert_eq!(checks.len(), 1, "{checks:#?}");
    assert_eq!(
        checks[0].fields.get("answer").map(String::as_str),
        Some("cancel-jobs-and-quit")
    );
    let outcomes: Vec<_> = capture
        .events_in(checks[0])
        .into_iter()
        .filter(|event| event.fields.contains_key("outcome"))
        .collect();
    assert_eq!(outcomes.len(), 1, "{outcomes:#?}");
    assert_eq!(outcomes[0].level, Level::DEBUG);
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

    capture.assert_no_warns_or_errors();
    capture.assert_privacy(&extra_canaries);
}

#[test]
fn choose_owner_close_before_dialog_logs_cancelled_without_jobs_errors_or_canaries() {
    let temp_dir = TempDir::new().unwrap();
    let canary_dir = temp_dir.path().join(CANARY_FOLDER);
    fs::create_dir_all(&canary_dir).unwrap();
    let target = canary_dir.join(CANARY_FILE);
    let extra_canaries = vec![
        canary_dir.to_string_lossy().into_owned(),
        target.to_string_lossy().into_owned(),
    ];

    let chooser = ManualChooser::new(false);
    chooser.push(PdfChooserOutcome::Chosen(target.clone()));
    let chooser_in_app = chooser.clone();
    let (writer, writer_state) = HookWriter::new();
    let (gate, arrived, release) = Gate::new();
    let gate_for_app = gate.clone();
    let results_out = Arc::new(Mutex::new(Vec::new()));
    let r_out = results_out.clone();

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
                let _keeper = __open_2.await;

                control.register_gate(gate_for_app);
                let (results, done_rx) = cx.update(|cx| {
                    start_export(
                        &ext,
                        owner,
                        cx,
                        long_document(CANARY_BODY, LONG_PARAGRAPHS),
                        PrintOptions::default(),
                        PdfDestination::Choose,
                    )
                });

                cx.spawn(async move |cx| {
                    wait_with_timeout(arrived, cx, LAYOUT_ENTER_TIMEOUT)
                        .await
                        .expect("Choose preflight entered print-layout");
                    assert!(!control.simulate_close(owner.into()));
                    yield_foreground(cx, 6).await;
                    release.release();
                    let delivered = wait_with_timeout(done_rx, cx, LAYOUT_ENTER_TIMEOUT)
                        .await
                        .expect("Choose export cancelled on owner window close");
                    assert_eq!(delivered, PdfExportResult::Cancelled);
                    yield_foreground(cx, 4).await;
                    *r_out.lock().unwrap() = results.lock().unwrap().clone();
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
    {
        let state = writer_state.lock().unwrap();
        assert_eq!(state.write_calls.load(Ordering::SeqCst), 0);
        assert_eq!(state.commit_calls.load(Ordering::SeqCst), 0);
    }
    assert!(!target.exists());
    assert!(!has_staging_dir(&canary_dir));
    assert!(dir_entries(&canary_dir).is_empty());

    let layout_spans: Vec<_> = capture
        .spans
        .iter()
        .filter(|span| span.target.contains("print_layout") && span.name == "print-layout")
        .collect();
    assert_eq!(layout_spans.len(), 1, "{layout_spans:#?}");
    assert!(
        capture
            .events_in(layout_spans[0])
            .iter()
            .any(|event| event.message == "layout stopped"),
        "Choose preflight cancel must emit `layout stopped`"
    );
    assert!(
        capture
            .spans
            .iter()
            .all(|span| !(span.target.contains("print_layout") && span.name == "pdf-encode"))
    );

    let export_spans = capture.groups("pdf-export");
    assert_eq!(export_spans.len(), 1, "{export_spans:#?}");
    assert_eq!(export_spans[0].level, Level::INFO);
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
    assert_eq!(finished[0].level, Level::DEBUG);
    assert_eq!(
        finished[0].fields.get("result").map(String::as_str),
        Some("cancelled")
    );
    assert_eq!(
        finished[0].fields.get("pages").map(String::as_str),
        Some("0")
    );

    // No background job may be submitted or run before the save dialog opens.
    assert!(capture.groups("job-submit").is_empty());
    assert!(capture.groups("job-run").is_empty());

    capture.assert_no_warns_or_errors();
    capture.assert_privacy(&extra_canaries);
}
