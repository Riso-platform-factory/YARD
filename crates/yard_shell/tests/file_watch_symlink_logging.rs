//! Privacy logging test for symlink file watches (YARD #172 item 4).
//! Dedicated binary with a process-wide multi-thread subscriber/logger; runs 20 iterations.

#![cfg(unix)]

#[path = "support/file_watch.rs"]
#[allow(dead_code)]
mod support;

use gpui::TestAppContext;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fmt, fs,
    os::unix::fs::symlink,
    rc::Rc,
    sync::{
        Mutex, Once,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use support::wait_until;
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_shell::{self as shell, Extension, FileWatchEvent};

const CANARY_LINK_DIR: &str = "canary-sym-link-dir-4e2a";
const CANARY_LINK_FILE: &str = "canary-sym-link-file-7b9c.note";
const CANARY_TARGET_DIR: &str = "canary-sym-target-dir-1f8d";
const CANARY_TARGET_FILE: &str = "canary-sym-target-file-3a6e.note";
const CANARY_RETARGET_DIR: &str = "canary-sym-retarget-dir-8c5b";
const CANARY_RETARGET_FILE: &str = "canary-sym-retarget-file-2d4f.note";

#[derive(Clone, Debug)]
struct SpanRecord {
    _id: u64,
    _parent: Option<u64>,
    name: &'static str,
    level: Level,
    _fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    _span_stack: Vec<u64>,
    level: Level,
    _message: String,
    _fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    level: log::Level,
    _target: String,
    _message: String,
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

// Production yard_log::is_suppressed_dependency drops notify in both logs.
fn from_notify(target: &str) -> bool {
    target.split("::").next() == Some("notify")
}

struct AllThreadsTrace;

impl Subscriber for AllThreadsTrace {
    fn register_callsite(&self, metadata: &'static Metadata<'static>) -> Interest {
        if self.enabled(metadata) {
            Interest::always()
        } else {
            Interest::never()
        }
    }

    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        !from_notify(metadata.target())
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
                _id: id,
                _parent: parent,
                name: metadata.name(),
                level: *metadata.level(),
                _fields: visitor.0,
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
            record._fields.extend(visitor.0);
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
            _span_stack: span_stack,
            level: *metadata.level(),
            _message: message,
            _fields: visitor.0,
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
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        !from_notify(metadata.target())
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        let captured = guard.get_or_insert_with(Captured::default);
        captured.diagnostics.push(DiagnosticRecord {
            level: record.level(),
            _target: record.target().to_owned(),
            _message: record.args().to_string(),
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

#[gpui::test(iterations = 20)]
async fn symlink_watch_leaks_no_link_or_target_paths_in_logs(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let _guard = TEST_LOCK.lock().await;
    install_capture();
    reset_capture();

    let temp = tempfile::tempdir().unwrap();
    let link_dir = temp.path().join(CANARY_LINK_DIR);
    let target_dir = temp.path().join(CANARY_TARGET_DIR);
    let retarget_dir = temp.path().join(CANARY_RETARGET_DIR);
    fs::create_dir(&link_dir).unwrap();
    fs::create_dir(&target_dir).unwrap();
    fs::create_dir(&retarget_dir).unwrap();

    let target = target_dir.join(CANARY_TARGET_FILE);
    let retarget = retarget_dir.join(CANARY_RETARGET_FILE);
    let link = link_dir.join(CANARY_LINK_FILE);
    fs::write(&target, b"initial").unwrap();
    fs::write(&retarget, b"retarget").unwrap();
    symlink(&target, &link).unwrap();

    let mut app = cx.new_app();
    let ext = app.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        shell::init(cx);
        Extension::new(cx, "notes").unwrap()
    });

    let batches: Rc<RefCell<Vec<Vec<FileWatchEvent>>>> = Rc::new(RefCell::new(Vec::new()));
    let sink = batches.clone();
    let sub = app.update(|cx| {
        ext.watch_file(cx, link.clone(), move |events, _| {
            sink.borrow_mut().push(events.to_vec());
        })
        .unwrap()
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(12);
    while !app.read(|cx| shell::file_watch_ready_for_tests(cx, &sub)) {
        app.run_until_parked();
        assert!(
            std::time::Instant::now() < deadline,
            "watch did not become ready"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let debug_sub = format!("{sub:?}");
    let baseline = batches.borrow().len();

    fs::write(&target, b"updated-target").unwrap();
    wait_until(&mut app, Duration::from_secs(2), || {
        batches.borrow()[baseline..]
            .iter()
            .any(|events| events.contains(&FileWatchEvent::Changed))
    });

    let tmp_link = link_dir.join(".tmp-link");
    symlink(&retarget, &tmp_link).unwrap();
    fs::rename(&tmp_link, &link).unwrap();
    let after_retarget = batches.borrow().len();
    wait_until(&mut app, Duration::from_secs(2), || {
        batches.borrow().len() > after_retarget
    });
    let settled = batches.borrow().len();

    fs::write(&retarget, b"updated-retarget").unwrap();
    wait_until(&mut app, Duration::from_secs(2), || {
        batches.borrow()[settled..]
            .iter()
            .any(|events| events.contains(&FileWatchEvent::Changed))
    });

    let debug_events = format!("{:?}", batches.borrow());
    drop(sub);
    let stop_deadline = std::time::Instant::now() + Duration::from_secs(5);
    while app.read(shell::file_watch_worker_running_for_tests) {
        app.run_until_parked();
        assert!(
            std::time::Instant::now() < stop_deadline,
            "file-watch worker did not stop"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    app.quit();
    app.run_until_parked();

    let (spans, events, diagnostics) = take_capture();
    assert!(
        spans
            .values()
            .any(|span| span.name == "file-watch" && span.level == Level::INFO),
        "expected INFO file-watch span: {spans:#?}"
    );
    assert!(
        !events.iter().any(|event| event.level == Level::ERROR),
        "unexpected ERROR trace events: {events:#?}"
    );
    assert!(
        !diagnostics
            .iter()
            .any(|record| record.level == log::Level::Error),
        "unexpected ERROR diagnostic logs: {diagnostics:#?}"
    );

    let rendered = format!("{spans:?}\n{events:?}\n{diagnostics:?}\n{debug_sub}\n{debug_events}");
    let link_str = link.display().to_string();
    let target_str = target.display().to_string();
    let retarget_str = retarget.display().to_string();
    for secret in [
        CANARY_LINK_DIR,
        CANARY_LINK_FILE,
        CANARY_TARGET_DIR,
        CANARY_TARGET_FILE,
        CANARY_RETARGET_DIR,
        CANARY_RETARGET_FILE,
        link_str.as_str(),
        target_str.as_str(),
        retarget_str.as_str(),
    ] {
        assert!(
            !rendered.contains(secret),
            "logs or Debug output leaked planted symlink secret {secret:?}:\n{rendered}"
        );
    }
}
