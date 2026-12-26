//! #58 / #172: watch registration failure, terminal refusal, and recovery logging
//! in a dedicated binary capturing both diagnostic logs and multi-thread tracing.
#[path = "support/file_watch.rs"]
#[allow(dead_code)]
mod support;

use gpui::TestAppContext;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fmt,
    rc::Rc,
    sync::{
        Arc, Mutex, Once,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use support::{
    FakeWatchBackend, ManualWatchClock, QUIET_WAIT, WAIT, assert_stays, present, wait_until,
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_shell::{self as shell, Extension, FileWatchEvent, FileWatchRefusal, RawWatchEvent};

type Batches = Rc<RefCell<Vec<Vec<FileWatchEvent>>>>;
type DiagnosticRecords = Vec<(log::Level, String)>;
type CaptureSnapshot = (
    BTreeMap<u64, SpanRecord>,
    Vec<EventRecord>,
    DiagnosticRecords,
);

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    parent: Option<u64>,
    name: &'static str,
    level: Level,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    span_stack: Vec<u64>,
    level: Level,
    message: String,
    fields: BTreeMap<String, String>,
}

#[derive(Default)]
struct Captured {
    spans: BTreeMap<u64, SpanRecord>,
    events: Vec<EventRecord>,
    diagnostics: DiagnosticRecords,
}

static INIT_TRACING: Once = Once::new();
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
            level: *metadata.level(),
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
    if log::set_logger(&Logger).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Logger;
impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_shell")
    }
    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
            let captured = guard.get_or_insert_with(Captured::default);
            captured
                .diagnostics
                .push((record.level(), record.args().to_string()));
        }
    }
    fn flush(&self) {}
}

fn install_capture() {
    INIT_TRACING.call_once(|| {
        tracing::subscriber::set_global_default(AllThreadsTrace).unwrap();
    });
    tracing::callsite::rebuild_interest_cache();
}

fn reset_capture() {
    let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(Captured::default());
}

fn take_capture() -> CaptureSnapshot {
    let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    let captured = guard.take().unwrap_or_default();
    (captured.spans, captured.events, captured.diagnostics)
}

fn event_in_span(event: &EventRecord, target_id: u64, spans: &BTreeMap<u64, SpanRecord>) -> bool {
    for &id in &event.span_stack {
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

fn init_app(app: &mut gpui::App) -> (Arc<FakeWatchBackend>, Arc<ManualWatchClock>, Extension) {
    yard_settings::init(app);
    yard_i18n::init(app);
    yard_ui::init(app);
    shell::init(app);
    let backend = Arc::new(FakeWatchBackend::new());
    let clock = Arc::new(ManualWatchClock::new());
    shell::set_file_watch_for_tests(app, backend.clone(), clock.clone());
    let ext = Extension::new(app, "notes").unwrap();
    (backend, clock, ext)
}

fn count_registration_warnings(events: &[EventRecord], diagnostics: &DiagnosticRecords) -> usize {
    let diag_warns = diagnostics
        .iter()
        .filter(|(level, text)| *level == log::Level::Warn && text.contains("registration failed"))
        .count();
    let trace_warns = events
        .iter()
        .filter(|event| event.level == Level::WARN && event.message.contains("registration failed"))
        .count();
    diag_warns + trace_warns
}

fn assert_no_errors(events: &[EventRecord], diagnostics: &DiagnosticRecords) {
    assert!(
        !diagnostics
            .iter()
            .any(|(level, _)| *level == log::Level::Error),
        "unexpected ERROR diagnostic logs: {diagnostics:?}"
    );
    assert!(
        !events.iter().any(|event| event.level == Level::ERROR),
        "unexpected ERROR tracing events: {events:?}"
    );
}

#[gpui::test]
async fn unwatchable_path_warns_once_and_recovers(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let _guard = TEST_LOCK.lock().await;
    install_capture();
    reset_capture();

    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(init_app);
    let root = std::env::temp_dir().join("yard-unwatchable-private-root");
    let file = root.join("private-document.note");
    let notify_error = "WatchStartFailed: private-document.note";
    backend.set_probe(&file, present(4, 1));
    backend.fail_watch_with_notify_error(&root, FileWatchRefusal::Unavailable, notify_error);
    let batches: Batches = Rc::new(RefCell::new(Vec::new()));
    let sink = batches.clone();
    let sub = app.update(|cx| {
        ext.watch_file(cx, file.clone(), move |events, _| {
            sink.borrow_mut().push(events.to_vec())
        })
        .unwrap()
    });
    backend.wait_for_watch_count(&root, 1, WAIT);
    assert!(!backend.is_watching(&root));
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().is_empty());

    // Recover on the first 5 s retry and deliver one live Rescan.
    backend.clear_watch_result(&root);
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(5));
    backend.wait_for_watch_count(&root, 2, WAIT);
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(batches.borrow()[0].as_slice(), &[FileWatchEvent::Rescan]);
    assert!(backend.is_watching(&root));

    drop(sub);
    app.quit();
    app.run_until_parked();
    backend.wait_for_worker_exit(WAIT);

    let (spans, events, diagnostics) = take_capture();
    let warnings = count_registration_warnings(&events, &diagnostics);
    assert_eq!(
        warnings, 1,
        "watch-start failure must WARN once: diagnostics={diagnostics:?}, events={events:?}"
    );
    assert_no_errors(&events, &diagnostics);
    let rendered = format!("{spans:?}\n{events:?}\n{diagnostics:?}");
    let full_path = file.display().to_string();
    for secret in [
        "yard-unwatchable-private-root",
        "private-document.note",
        "private-document",
        notify_error,
        full_path.as_str(),
    ] {
        assert!(
            !rendered.contains(secret),
            "logs leaked planted secret {secret:?}:\n{rendered}"
        );
    }
}

#[gpui::test]
async fn a_watch_that_cannot_run_ends_with_refused_not_rescan(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let _guard = TEST_LOCK.lock().await;
    install_capture();
    reset_capture();

    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(init_app);
    let root = std::env::temp_dir().join("yard-fatal-refusal-root");
    let file = root.join("fatal-refusal-doc.note");
    let notify_error = format!("planted fatal watch error for {}", file.display());
    backend.set_probe(&file, present(8, 1));
    backend.fail_watch_with_notify_error(
        &root,
        FileWatchRefusal::FolderLimitReached,
        notify_error.as_str(),
    );
    let batches: Batches = Rc::new(RefCell::new(Vec::new()));
    let sink = batches.clone();
    let sub = app.update(|cx| {
        ext.watch_file(cx, file.clone(), move |events, _| {
            sink.borrow_mut().push(events.to_vec())
        })
        .unwrap()
    });
    wait_until(&mut app, WAIT, || !batches.borrow().is_empty());
    assert_eq!(
        batches.borrow()[0].as_slice(),
        &[FileWatchEvent::Refused(
            FileWatchRefusal::FolderLimitReached
        )],
        "terminal registration failure must emit Refused(..), never Rescan"
    );
    assert!(!backend.is_watching(&root));

    // Confirm subscription truly ended: no further events arrive.
    backend.emit(RawWatchEvent::Changed(file.clone()));
    clock.advance(Duration::from_secs(60));
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().len() == 1);

    drop(sub);
    app.quit();
    app.run_until_parked();
    backend.wait_for_worker_exit(WAIT);

    let (spans, events, diagnostics) = take_capture();
    let watch_span = spans
        .values()
        .find(|span| span.name == "file-watch")
        .expect("expected file-watch span");
    assert_eq!(watch_span.level, Level::INFO);
    assert_eq!(
        watch_span.fields.get("extension").map(String::as_str),
        Some("notes")
    );
    assert_eq!(
        watch_span.fields.get("polling").map(String::as_str),
        Some("false")
    );
    assert!(
        events.iter().any(|event| {
            event.level == Level::INFO
                && event_in_span(event, watch_span.id, &spans)
                && event.fields.get("reason").map(String::as_str) == Some("folder-limit")
        }),
        "expected INFO refusal reason inside file-watch span: {events:?}"
    );
    let warnings = count_registration_warnings(&events, &diagnostics);
    assert_eq!(
        warnings, 1,
        "terminal refusal must WARN once: diagnostics={diagnostics:?}, events={events:?}"
    );
    assert_no_errors(&events, &diagnostics);
    let rendered = format!("{spans:?}\n{events:?}\n{diagnostics:?}");
    let full_path = file.display().to_string();
    for secret in [
        "yard-fatal-refusal-root",
        "fatal-refusal-doc.note",
        "fatal-refusal-doc",
        notify_error.as_str(),
        full_path.as_str(),
    ] {
        assert!(
            !rendered.contains(secret),
            "logs leaked planted secret {secret:?}:\n{rendered}"
        );
    }
}

#[gpui::test]
async fn recovery_warns_once_and_leaks_no_path(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let _guard = TEST_LOCK.lock().await;
    install_capture();
    reset_capture();

    let mut app = cx.new_app();
    let (backend, clock, ext) = app.update(init_app);
    let root = std::env::temp_dir().join("yard-recovery-private-root-8d4e");
    let file = root.join("recovery-private-doc-5a9c.note");
    let notify_error = format!("planted EAGAIN failure for {}", file.display());
    backend.set_probe(&file, present(12, 1));
    backend.fail_watch_with_notify_error(
        &root,
        FileWatchRefusal::Unavailable,
        notify_error.as_str(),
    );
    let batches: Batches = Rc::new(RefCell::new(Vec::new()));
    let sink = batches.clone();
    let sub = app.update(|cx| {
        ext.watch_file(cx, file.clone(), move |events, _| {
            sink.borrow_mut().push(events.to_vec())
        })
        .unwrap()
    });
    // Initial attempt (t = 0) and two retries (t = 5, t = 15) fail -> backoff_s: 5, 10, 20.
    backend.wait_for_watch_count(&root, 1, WAIT);
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(5));
    backend.wait_for_watch_count(&root, 2, WAIT);
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(10));
    backend.wait_for_watch_count(&root, 3, WAIT);
    assert_stays(&mut app, QUIET_WAIT, || batches.borrow().is_empty());

    // Fourth attempt (t = 35) succeeds and emits one Rescan.
    backend.clear_watch_result(&root);
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(20));
    backend.wait_for_watch_count(&root, 4, WAIT);
    wait_until(&mut app, WAIT, || batches.borrow().len() == 1);
    assert_eq!(batches.borrow()[0].as_slice(), &[FileWatchEvent::Rescan]);
    assert!(backend.is_watching(&root));

    drop(sub);
    app.quit();
    app.run_until_parked();
    backend.wait_for_worker_exit(WAIT);

    let (spans, events, diagnostics) = take_capture();
    let watch_span = spans
        .values()
        .find(|span| span.name == "file-watch")
        .expect("expected file-watch span");
    assert_eq!(watch_span.level, Level::INFO);
    assert_eq!(
        watch_span.fields.get("extension").map(String::as_str),
        Some("notes")
    );
    assert_eq!(
        watch_span.fields.get("polling").map(String::as_str),
        Some("false")
    );
    let warnings = count_registration_warnings(&events, &diagnostics);
    assert_eq!(
        warnings, 1,
        "repeated failed retries and recovery must WARN only once: diagnostics={diagnostics:?}, events={events:?}"
    );

    let retry_backoffs: Vec<&str> = events
        .iter()
        .filter(|event| {
            event.level == Level::DEBUG
                && event_in_span(event, watch_span.id, &spans)
                && event.message == "native watch retry scheduled"
        })
        .filter_map(|event| event.fields.get("backoff_s").map(String::as_str))
        .collect();
    assert_eq!(
        retry_backoffs,
        vec!["5", "10", "20"],
        "expected DEBUG retry lines with backoff_s [5, 10, 20] inside file-watch span: {events:?}"
    );

    let resumed_count = events
        .iter()
        .filter(|event| {
            event.level == Level::DEBUG
                && event_in_span(event, watch_span.id, &spans)
                && event.message == "native watch resumed"
        })
        .count();
    assert_eq!(
        resumed_count, 1,
        "expected one DEBUG 'native watch resumed' inside file-watch span: {events:?}"
    );

    assert_no_errors(&events, &diagnostics);
    let rendered = format!("{spans:?}\n{events:?}\n{diagnostics:?}");
    let full_path = file.display().to_string();
    for secret in [
        "yard-recovery-private-root-8d4e",
        "recovery-private-doc-5a9c.note",
        "recovery-private-doc-5a9c",
        notify_error.as_str(),
        full_path.as_str(),
    ] {
        assert!(
            !rendered.contains(secret),
            "logs leaked planted secret {secret:?}:\n{rendered}"
        );
    }
}
