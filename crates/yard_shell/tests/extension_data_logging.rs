//! Lifecycle trace, diagnostic log, and privacy tests for `documents` (#70) part D:
//! - `extension-data-dir{extension}` (`Level::INFO`) opens once per `ext.data_dir(cx)` resolution
//!   (first creation, subsequent resolution of an existing folder, and every error case) and
//!   surrounds the off-UI-thread filesystem work;
//! - every error (`NotSet`, `NotADirectory`, `Symlink`, `Io`) emits a diagnostic `log::Level::Warn`
//!   inside that `extension-data-dir` span carrying its fixed reason (`"not-set"`,
//!   `"not-a-directory"`, `"symlink"`, `"io-error"`), and zero `ERROR` records anywhere in
//!   lifecycle tracing or diagnostic logs;
//! - no planted data home name, path, `ext-<name>` folder name, symlink target name, or system
//!   I/O error text appears in ANY tracing span, tracing event, diagnostic `log` record, or
//!   `DataDirError` `Debug`/`Display` output;
//! - dedicated binary with a process-wide multi-thread subscriber/logger so off-UI-thread work
//!   is captured; runs 20 iterations (`#[gpui::test(iterations = 20)]`).

use gpui::{App, TestAppContext};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fmt, fs, io,
    path::Path,
    sync::{
        Arc, Mutex, Once,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    thread,
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_shell::{self as shell, DataDirError, Extension};

const CANARY_DATA_HOME: &str = "canary-data-home-7c4e";
const CANARY_SYMLINK_TARGET: &str = "canary-symlink-escape-9a2f";
const CANARY_HOOK_IO_TEXT: &str = "canary-system-io-secret-5b8d";

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    parent: Option<u64>,
    name: &'static str,
    level: Level,
    _target: String,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    span_stack: Vec<u64>,
    thread_id: thread::ThreadId,
    level: Level,
    _target: String,
    message: String,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    span_stack: Vec<u64>,
    thread_id: thread::ThreadId,
    level: log::Level,
    _target: String,
    message: String,
}

#[derive(Default)]
struct Captured {
    spans: BTreeMap<u64, SpanRecord>,
    events: Vec<EventRecord>,
    diagnostics: Vec<DiagnosticRecord>,
}

static INIT_LOGGING: Once = Once::new();
static TEST_LOCK: futures::lock::Mutex<()> = futures::lock::Mutex::new(());
static NEXT_SPAN_ID: AtomicU64 = AtomicU64::new(1);
static CAPTURED: Mutex<Option<Captured>> = Mutex::new(None);

thread_local! {
    static ENTERED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

#[derive(Default)]
struct FieldVisitor(BTreeMap<String, String>);

impl Visit for FieldVisitor {
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        let formatted = format!("{value:?}");
        let trimmed = formatted
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(&formatted);
        self.0.insert(field.name().to_owned(), trimmed.to_owned());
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
        let parent = if let Some(parent) = attributes.parent() {
            Some(parent.into_u64())
        } else if attributes.is_contextual() {
            ENTERED.with(|stack| stack.borrow().last().copied())
        } else {
            None
        };
        let metadata = attributes.metadata();
        let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        let captured = guard.get_or_insert_with(Captured::default);
        captured.spans.insert(
            id,
            SpanRecord {
                id,
                parent,
                name: metadata.name(),
                level: *metadata.level(),
                _target: metadata.target().to_owned(),
                fields: visitor.0,
            },
        );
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
        let captured = guard.get_or_insert_with(Captured::default);
        captured.events.push(EventRecord {
            span_stack,
            thread_id: thread::current().id(),
            level: *metadata.level(),
            _target: metadata.target().to_owned(),
            message,
            fields: visitor.0,
        });
    }

    fn enter(&self, span: &Id) {
        ENTERED.with(|stack| stack.borrow_mut().push(span.into_u64()));
    }

    fn exit(&self, span: &Id) {
        ENTERED.with(|stack| {
            let mut stack = stack.borrow_mut();
            if let Some(pos) = stack.iter().rposition(|&id| id == span.into_u64()) {
                stack.remove(pos);
            }
        });
    }
}

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&AllThreadsDiagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct AllThreadsDiagnostics;

impl log::Log for AllThreadsDiagnostics {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        let span_stack = ENTERED.with(|stack| stack.borrow().clone());
        let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        let captured = guard.get_or_insert_with(Captured::default);
        captured.diagnostics.push(DiagnosticRecord {
            span_stack,
            thread_id: thread::current().id(),
            level: record.level(),
            _target: record.target().to_owned(),
            message: record.args().to_string(),
        });
    }

    fn flush(&self) {}
}

fn install_capture() {
    INIT_LOGGING.call_once(|| {
        tracing::subscriber::set_global_default(AllThreadsTrace).unwrap();
    });
    tracing::callsite::rebuild_interest_cache();
}

fn reset_capture() {
    let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(Captured::default());
}

fn take_capture() -> (
    BTreeMap<u64, SpanRecord>,
    Vec<EventRecord>,
    Vec<DiagnosticRecord>,
) {
    let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    let captured = guard.take().unwrap_or_default();
    (captured.spans, captured.events, captured.diagnostics)
}

fn stack_in_span(stack: &[u64], target_id: u64, spans: &BTreeMap<u64, SpanRecord>) -> bool {
    for &id in stack {
        let mut current = Some(id);
        while let Some(span_id) = current {
            if span_id == target_id {
                return true;
            }
            current = spans.get(&span_id).and_then(|span| span.parent);
        }
    }
    false
}

fn init_shell_base(cx: &mut App) {
    yard_settings::init(cx);
    yard_i18n::init(cx);
    yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    yard_ui::init(cx);
    shell::init(cx);
}

#[cfg(unix)]
fn create_dir_link(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn create_dir_link(target: &Path, link: &Path) {
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .expect("run cmd /C mklink /J");
    assert!(
        output.status.success(),
        "failed to create Windows directory junction: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

fn assert_single_data_dir_span(
    spans: &BTreeMap<u64, SpanRecord>,
    expected_ext: &str,
) -> SpanRecord {
    let matching: Vec<&SpanRecord> = spans
        .values()
        .filter(|span| span.name == "extension-data-dir")
        .collect();
    assert_eq!(
        matching.len(),
        1,
        "expected exactly 1 extension-data-dir span for {expected_ext:?}: {spans:#?}"
    );
    let span = matching[0];
    assert_eq!(span.level, Level::INFO);
    assert_eq!(
        span.fields.get("extension").map(String::as_str),
        Some(expected_ext),
        "extension-data-dir span must carry extension={expected_ext:?}: {span:#?}"
    );
    span.clone()
}

fn assert_no_warnings_or_errors(events: &[EventRecord], diagnostics: &[DiagnosticRecord]) {
    let trace_bad: Vec<_> = events
        .iter()
        .filter(|event| matches!(event.level, Level::WARN | Level::ERROR))
        .collect();
    assert!(
        trace_bad.is_empty(),
        "unexpected WARN/ERROR tracing events on success: {trace_bad:#?}"
    );
    let diag_bad: Vec<_> = diagnostics
        .iter()
        .filter(|record| matches!(record.level, log::Level::Warn | log::Level::Error))
        .collect();
    assert!(
        diag_bad.is_empty(),
        "unexpected WARN/ERROR diagnostic records on success: {diag_bad:#?}"
    );
}

fn assert_ready_debug_event(
    spans: &BTreeMap<u64, SpanRecord>,
    events: &[EventRecord],
    span: &SpanRecord,
    expected_result: &str,
    ui_thread: thread::ThreadId,
) {
    let other_result = if expected_result == "created" {
        "existing"
    } else {
        "created"
    };
    let matching: Vec<&EventRecord> = events
        .iter()
        .filter(|event| {
            event.level == Level::DEBUG
                && stack_in_span(&event.span_stack, span.id, spans)
                && (event.fields.get("result").map(String::as_str) == Some(expected_result)
                    || event.message.contains(expected_result))
        })
        .collect();
    assert_eq!(
        matching.len(),
        1,
        "expected exactly 1 DEBUG {expected_result:?} event inside extension-data-dir span \
         {span:#?}; events={events:#?}"
    );
    assert_ne!(
        matching[0].thread_id, ui_thread,
        "DEBUG {expected_result:?} event must be emitted on the worker thread: {matching:#?}"
    );
    assert!(
        !events.iter().any(|event| {
            event.level == Level::DEBUG
                && stack_in_span(&event.span_stack, span.id, spans)
                && (event.fields.get("result").map(String::as_str) == Some(other_result)
                    || event.message.contains(other_result))
        }),
        "unexpected DEBUG {other_result:?} event in {expected_result:?} resolution: {events:#?}"
    );
}

fn assert_warn_with_reason(
    spans: &BTreeMap<u64, SpanRecord>,
    events: &[EventRecord],
    diagnostics: &[DiagnosticRecord],
    expected_ext: &str,
    expected_reason: &str,
    ui_thread: thread::ThreadId,
) {
    let span = assert_single_data_dir_span(spans, expected_ext);
    let diag_warns: Vec<&DiagnosticRecord> = diagnostics
        .iter()
        .filter(|record| record.level == log::Level::Warn)
        .collect();
    assert_eq!(
        diag_warns.len(),
        1,
        "expected exactly 1 diagnostic WARN inside extension-data-dir span {span:#?}; \
         diagnostics={diagnostics:#?}, events={events:#?}"
    );
    assert!(
        stack_in_span(&diag_warns[0].span_stack, span.id, spans),
        "diagnostic WARN must stay inside extension-data-dir span {span:#?}: {diag_warns:#?}"
    );
    assert_ne!(
        diag_warns[0].thread_id, ui_thread,
        "diagnostic WARN must be emitted on the worker thread: {diag_warns:#?}"
    );
    assert!(
        diag_warns[0].message.contains(expected_reason),
        "expected diagnostic WARN with fixed reason {expected_reason:?}; got {diag_warns:#?}"
    );
    assert!(
        events
            .iter()
            .filter(|event| event.level == Level::WARN)
            .all(|event| stack_in_span(&event.span_stack, span.id, spans)),
        "any tracing WARN must stay inside extension-data-dir span {span:#?}: {events:#?}"
    );
    assert!(
        !events.iter().any(|event| {
            event.level == Level::DEBUG
                && stack_in_span(&event.span_stack, span.id, spans)
                && matches!(
                    event.fields.get("result").map(String::as_str),
                    Some("created" | "existing")
                )
        }),
        "failed resolution must not log created/existing DEBUG line: {events:#?}"
    );
}

#[gpui::test(iterations = 20)]
async fn extension_data_dir_groups_warnings_and_privacy(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let _guard = TEST_LOCK.lock().await;
    install_capture();

    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join(CANARY_DATA_HOME);
    let data_root = yard_paths::Paths::under(&home).data_dir().to_path_buf();
    let extensions_root = data_root.join("extensions");
    let symlink_target = temp.path().join(CANARY_SYMLINK_TARGET);
    fs::create_dir(&symlink_target).unwrap();

    let main_thread = thread::current().id();
    let app = cx.new_app();
    let executor = app.executor().clone();
    let hook_stacks = Arc::new(Mutex::new(Vec::new()));
    let denied_attempts = Arc::new(AtomicUsize::new(0));

    let mut all_spans: Vec<SpanRecord> = Vec::new();
    let mut all_events: Vec<EventRecord> = Vec::new();
    let mut all_diagnostics: Vec<DiagnosticRecord> = Vec::new();
    let mut debug_outputs: Vec<String> = Vec::new();

    // Start capturing before `set_data_dir` so even startup setup cannot leak the data home path.
    let (notes, draw, blocked, linked, denied) = app.update(|cx| {
        init_shell_base(cx);
        reset_capture();
        shell::set_data_dir(cx, data_root.clone());
        let hook_stacks = hook_stacks.clone();
        let executor = executor.clone();
        let denied_attempts = denied_attempts.clone();
        shell::set_data_dir_hook_for_tests(cx, move |target| {
            let on_ui = thread::current().id() == main_thread && executor.is_main_thread();
            let active = ENTERED.with(|stack| stack.borrow().clone());
            hook_stacks.lock().unwrap().push((on_ui, active));
            if target.file_name().and_then(|n| n.to_str()) == Some("ext-denied")
                && denied_attempts.fetch_add(1, Ordering::SeqCst) == 0
            {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    CANARY_HOOK_IO_TEXT,
                ));
            }
            Ok(())
        });
        (
            Extension::new(cx, "notes").unwrap(),
            Extension::new(cx, "draw").unwrap(),
            Extension::new(cx, "blocked").unwrap(),
            Extension::new(cx, "linked").unwrap(),
            Extension::new(cx, "denied").unwrap(),
        )
    });
    let (setup_spans, setup_events, setup_diagnostics) = take_capture();
    assert!(
        !data_root.exists(),
        "set_data_dir and Extension::new must not eagerly create <data>"
    );
    all_spans.extend(setup_spans.into_values());
    all_events.extend(setup_events);
    all_diagnostics.extend(setup_diagnostics);

    // 1. First creation (`notes`): one extension-data-dir{extension="notes"} span surrounding
    //    the off-UI-thread resolution, DEBUG `created`, no warnings or errors.
    reset_capture();
    hook_stacks.lock().unwrap().clear();
    let notes_dir = app.update(|cx| notes.data_dir(cx)).await.unwrap();
    assert_eq!(notes_dir, extensions_root.join("ext-notes"));
    let (spans, events, diagnostics) = take_capture();
    let notes_span = assert_single_data_dir_span(&spans, "notes");
    assert_ready_debug_event(&spans, &events, &notes_span, "created", main_thread);
    assert_no_warnings_or_errors(&events, &diagnostics);
    {
        let recorded = hook_stacks.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert!(
            !recorded[0].0,
            "extension-data-dir work must run off the UI thread"
        );
        assert!(
            stack_in_span(&recorded[0].1, notes_span.id, &spans),
            "off-UI-thread filesystem work must run inside extension-data-dir span {notes_span:#?}; \
             active stack on worker was {:?}",
            recorded[0].1
        );
    }
    all_spans.extend(spans.into_values());
    all_events.extend(events);
    all_diagnostics.extend(diagnostics);

    // 2. Second resolution of existing folder (`notes`) logs DEBUG `existing`, and first creation
    //    of `draw` logs DEBUG `created`.
    reset_capture();
    let notes_dir_again = app.update(|cx| notes.data_dir(cx)).await.unwrap();
    assert_eq!(notes_dir_again, notes_dir);
    let (spans, events, diagnostics) = take_capture();
    let notes_repeat_span = assert_single_data_dir_span(&spans, "notes");
    assert_ready_debug_event(&spans, &events, &notes_repeat_span, "existing", main_thread);
    assert_no_warnings_or_errors(&events, &diagnostics);
    all_spans.extend(spans.into_values());
    all_events.extend(events);
    all_diagnostics.extend(diagnostics);

    reset_capture();
    let draw_dir = app.update(|cx| draw.data_dir(cx)).await.unwrap();
    assert_eq!(draw_dir, extensions_root.join("ext-draw"));
    let (spans, events, diagnostics) = take_capture();
    let draw_span = assert_single_data_dir_span(&spans, "draw");
    assert_ready_debug_event(&spans, &events, &draw_span, "created", main_thread);
    assert_no_warnings_or_errors(&events, &diagnostics);
    all_spans.extend(spans.into_values());
    all_events.extend(events);
    all_diagnostics.extend(diagnostics);

    // 3. Regular file in the way -> NotADirectory, WARN with fixed reason "not-a-directory".
    fs::write(extensions_root.join("ext-blocked"), b"file-in-the-way").unwrap();
    reset_capture();
    let blocked_err = app.update(|cx| blocked.data_dir(cx)).await.unwrap_err();
    assert_eq!(blocked_err, DataDirError::NotADirectory);
    debug_outputs.push(format!("{blocked_err:?} / {blocked_err}"));
    let (spans, events, diagnostics) = take_capture();
    assert_warn_with_reason(
        &spans,
        &events,
        &diagnostics,
        "blocked",
        "not-a-directory",
        main_thread,
    );
    all_spans.extend(spans.into_values());
    all_events.extend(events);
    all_diagnostics.extend(diagnostics);

    // 4. Symlink / junction in the way -> Symlink, WARN with fixed reason "symlink".
    create_dir_link(&symlink_target, &extensions_root.join("ext-linked"));
    reset_capture();
    let linked_err = app.update(|cx| linked.data_dir(cx)).await.unwrap_err();
    assert_eq!(linked_err, DataDirError::Symlink);
    debug_outputs.push(format!("{linked_err:?} / {linked_err}"));
    let (spans, events, diagnostics) = take_capture();
    assert_warn_with_reason(
        &spans,
        &events,
        &diagnostics,
        "linked",
        "symlink",
        main_thread,
    );
    all_spans.extend(spans.into_values());
    all_events.extend(events);
    all_diagnostics.extend(diagnostics);

    // 5. I/O error (PermissionDenied with planted OS error text) -> WARN "io-error", then retry succeeds.
    reset_capture();
    let denied_err = app.update(|cx| denied.data_dir(cx)).await.unwrap_err();
    assert_eq!(
        denied_err,
        DataDirError::Io(io::ErrorKind::PermissionDenied)
    );
    debug_outputs.push(format!("{denied_err:?} / {denied_err}"));
    let (spans, events, diagnostics) = take_capture();
    assert_warn_with_reason(
        &spans,
        &events,
        &diagnostics,
        "denied",
        "io-error",
        main_thread,
    );
    all_spans.extend(spans.into_values());
    all_events.extend(events);
    all_diagnostics.extend(diagnostics);

    reset_capture();
    let denied_dir = app.update(|cx| denied.data_dir(cx)).await.unwrap();
    assert_eq!(denied_dir, extensions_root.join("ext-denied"));
    let (spans, events, diagnostics) = take_capture();
    let denied_ok_span = assert_single_data_dir_span(&spans, "denied");
    assert_ready_debug_event(&spans, &events, &denied_ok_span, "created", main_thread);
    assert_no_warnings_or_errors(&events, &diagnostics);
    all_spans.extend(spans.into_values());
    all_events.extend(events);
    all_diagnostics.extend(diagnostics);

    app.quit();
    app.run_until_parked();

    // 6. Unset data folder -> NotSet, WARN with fixed reason "not-set", no ERROR.
    let unset_app = cx.new_app();
    let unset = unset_app.update(|cx| {
        init_shell_base(cx);
        Extension::new(cx, "unset").unwrap()
    });
    reset_capture();
    let unset_err = unset_app.update(|cx| unset.data_dir(cx)).await.unwrap_err();
    assert_eq!(unset_err, DataDirError::NotSet);
    debug_outputs.push(format!("{unset_err:?} / {unset_err}"));
    let (spans, events, diagnostics) = take_capture();
    assert_warn_with_reason(
        &spans,
        &events,
        &diagnostics,
        "unset",
        "not-set",
        main_thread,
    );
    all_spans.extend(spans.into_values());
    all_events.extend(events);
    all_diagnostics.extend(diagnostics);

    unset_app.quit();
    unset_app.run_until_parked();

    // 7. Zero ERROR records anywhere in lifecycle trace or diagnostic logs.
    let trace_errors: Vec<_> = all_events
        .iter()
        .filter(|event| event.level == Level::ERROR)
        .collect();
    assert!(
        trace_errors.is_empty(),
        "unexpected ERROR trace events: {trace_errors:#?}"
    );
    let diag_errors: Vec<_> = all_diagnostics
        .iter()
        .filter(|record| record.level == log::Level::Error)
        .collect();
    assert!(
        diag_errors.is_empty(),
        "unexpected ERROR diagnostic logs: {diag_errors:#?}"
    );

    // 8. Privacy: no planted data home, path, folder name, symlink target, or system error text
    //    in any span, event, diagnostic log, or DataDirError Debug/Display output.
    let rendered = format!("{all_spans:?}\n{all_events:?}\n{all_diagnostics:?}\n{debug_outputs:?}");
    let home_str = home.display().to_string();
    let data_root_str = data_root.display().to_string();
    let extensions_root_str = extensions_root.display().to_string();
    let notes_dir_str = notes_dir.display().to_string();
    let symlink_target_str = symlink_target.display().to_string();

    for secret in [
        CANARY_DATA_HOME,
        CANARY_SYMLINK_TARGET,
        CANARY_HOOK_IO_TEXT,
        "ext-notes",
        "ext-draw",
        "ext-blocked",
        "ext-linked",
        "ext-denied",
        "ext-unset",
        home_str.as_str(),
        data_root_str.as_str(),
        extensions_root_str.as_str(),
        notes_dir_str.as_str(),
        symlink_target_str.as_str(),
    ] {
        assert!(
            !rendered.contains(secret),
            "logs or error output leaked planted secret {secret:?}:\n{rendered}"
        );
    }
}
