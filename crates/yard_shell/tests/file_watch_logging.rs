//! Lifecycle trace, diagnostic log, and privacy tests for `documents` (#70) part C:
//! - `file-watch{extension, polling}` (`Level::INFO`) per subscription (both `polling = false`
//!   and `polling = true`);
//! - delivered batches logged at `Level::TRACE` inside that subscription's `file-watch` span
//!   with counts by kind (`changed`, `removed`, `renamed`, `rescan`, `folder_removed`);
//! - refusals (`InvalidPath`, `ExtensionLimitReached`, `FolderLimitReached`) logged at
//!   `Level::INFO` inside `file-watch{extension, polling}` with a fixed `reason` field
//!   (`"invalid-path"`, `"extension-limit"`, `"folder-limit"`) and zero `ERROR` lines;
//! - no planted path, root folder, parent folder, or file name appears in ANY tracing span,
//!   tracing event, diagnostic `log` record, or `Debug` output of `FileWatchSubscription` and
//!   `FileWatchEvent`;
//! - dedicated binary with a process-wide multi-thread subscriber/logger so worker-thread
//!   registration, batching, and polling logs are captured; runs 20 iterations.

#[path = "support/file_watch.rs"]
#[allow(dead_code)]
mod support;

use gpui::{App, TestAppContext};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fmt,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Mutex, Once,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use support::{FakeWatchBackend, ManualWatchClock, WAIT, present, wait_until};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_shell::{
    self as shell, Extension, FileWatchEvent, FileWatchProbe, FileWatchRefusal,
    FileWatchSubscription, RawWatchEvent,
};

const CANARY_ROOT: &str = "canary-watch-root-4b8d";
const CANARY_FOLDER: &str = "canary-watch-folder-9e1a";
const CANARY_FILE: &str = "canary-watched-doc-2c6f.note";
const CANARY_RENAMED: &str = "canary-renamed-doc-7d3e.note";
const CANARY_POLL_FOLDER: &str = "canary-poll-folder-8a2c";
const CANARY_POLL_FILE: &str = "canary-polled-doc-8f1c.note";
const CANARY_REL_DIR: &str = "canary-rel-watch-3e9a";
const CANARY_REL_FILE: &str = "canary-rel-watch-6b4d.note";
const CANARY_LIMIT_DIR: &str = "canary-limit-folder-1c8e";
const CANARY_LIMIT_FILE: &str = "canary-limit-file-0d2f.note";
const CANARY_GONE_DIR: &str = "canary-gone-folder-6f3a";
const CANARY_GONE_FILE: &str = "canary-gone-file-9a7b.note";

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
    level: Level,
    _target: String,
    _message: String,
    fields: BTreeMap<String, String>,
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
            level: *metadata.level(),
            _target: metadata.target().to_owned(),
            _message: message,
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

fn field_usize(event: &EventRecord, key: &str) -> Option<usize> {
    event.fields.get(key).and_then(|value| value.parse().ok())
}

fn abs_canary_path(parts: &[&str]) -> PathBuf {
    #[cfg(windows)]
    let mut path = PathBuf::from(r"C:\").join(CANARY_ROOT);
    #[cfg(not(windows))]
    let mut path = PathBuf::from("/").join(CANARY_ROOT);
    for part in parts {
        path.push(part);
    }
    path
}

fn init_shell_app(cx: &mut App) -> (Arc<FakeWatchBackend>, Arc<ManualWatchClock>) {
    yard_settings::init(cx);
    yard_i18n::init(cx);
    yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    yard_ui::init(cx);
    yard_ui::bind_text_input_keys(cx);
    shell::init(cx);
    shell::bind_default_keys(cx);
    let backend = Arc::new(FakeWatchBackend::new());
    let clock = Arc::new(ManualWatchClock::new());
    shell::set_file_watch_for_tests(cx, backend.clone(), clock.clone());
    (backend, clock)
}

fn assert_trace_batch_counts(
    spans: &BTreeMap<u64, SpanRecord>,
    events: &[EventRecord],
    watch_span_id: u64,
    expected: (usize, usize, usize, usize, usize),
) {
    let (changed, removed, renamed, rescan, folder_removed) = expected;
    let trace_batches: Vec<&EventRecord> = events
        .iter()
        .filter(|event| event.level == Level::TRACE && event_in_span(event, watch_span_id, spans))
        .collect();
    assert!(
        trace_batches.iter().any(|event| {
            field_usize(event, "changed") == Some(changed)
                && field_usize(event, "removed") == Some(removed)
                && field_usize(event, "renamed") == Some(renamed)
                && field_usize(event, "rescan") == Some(rescan)
                && field_usize(event, "folder_removed") == Some(folder_removed)
        }),
        "expected TRACE batch with counts (changed={changed}, removed={removed}, renamed={renamed}, \
         rescan={rescan}, folder_removed={folder_removed}) inside file-watch span {watch_span_id}; \
         got trace_batches={trace_batches:#?}, all_events={events:#?}"
    );
}

#[track_caller]
fn advance_batch_window(clock: &ManualWatchClock) {
    // The five-second native check may still be armed while the worker schedules this batch.
    let window = Duration::from_millis(100);
    clock.wait_for_polled_sleep_matching(WAIT, |duration| duration == window);
    clock.advance(window);
}

#[gpui::test(iterations = 20)]
async fn file_watch_groups_batch_counts_refusals_and_privacy(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let _guard = TEST_LOCK.lock().await;
    install_capture();

    let mut app = cx.new_app();
    let (backend, clock, notes, draw_ext, limit_exts) = app.update(|cx| {
        let (backend, clock) = init_shell_app(cx);
        let notes = Extension::new(cx, "notes").unwrap();
        let draw_ext = Extension::new(cx, "draw").unwrap();
        let limit_exts = [
            Extension::new(cx, "cap-1").unwrap(),
            Extension::new(cx, "cap-2").unwrap(),
            Extension::new(cx, "cap-3").unwrap(),
            Extension::new(cx, "cap-4").unwrap(),
            Extension::new(cx, "cap-5").unwrap(),
        ];
        (backend, clock, notes, draw_ext, limit_exts)
    });

    let folder = abs_canary_path(&[CANARY_FOLDER]);
    let watched_file = folder.join(CANARY_FILE);
    let renamed_file = folder.join(CANARY_RENAMED);
    let gone_folder = abs_canary_path(&[CANARY_GONE_DIR]);
    let gone_file = gone_folder.join(CANARY_GONE_FILE);
    let poll_folder = abs_canary_path(&[CANARY_POLL_FOLDER]);
    let poll_file = poll_folder.join(CANARY_POLL_FILE);
    let limit_file = abs_canary_path(&[CANARY_LIMIT_DIR, CANARY_LIMIT_FILE]);

    backend.set_probe(&watched_file, present(10, 1));
    backend.set_probe(&gone_file, present(10, 1));
    backend.set_probe(&poll_file, present(10, 1));

    let mut all_spans: Vec<SpanRecord> = Vec::new();
    let mut all_events: Vec<EventRecord> = Vec::new();
    let mut all_diagnostics: Vec<DiagnosticRecord> = Vec::new();
    let mut debug_outputs: Vec<String> = Vec::new();

    // 1. Native subscription: Changed, Removed, Renamed, Rescan batches logged at TRACE with counts.
    reset_capture();
    let native_batches: Rc<RefCell<Vec<Vec<FileWatchEvent>>>> = Rc::new(RefCell::new(Vec::new()));
    let native_sink = native_batches.clone();
    let native_sub = app.update(|cx| {
        notes
            .watch_file(cx, watched_file.clone(), move |events, _| {
                native_sink.borrow_mut().push(events.to_vec());
            })
            .unwrap()
    });
    backend.wait_for_watch_count(&folder, 1, WAIT);

    // Check redacted Debug on FileWatchSubscription.
    debug_outputs.push(format!("{native_sub:?}"));

    // Changed batch.
    backend.emit(RawWatchEvent::Changed(watched_file.clone()));
    advance_batch_window(&clock);
    wait_until(&mut app, WAIT, || native_batches.borrow().len() == 1);

    // Removed batch.
    backend.set_probe(&watched_file, FileWatchProbe::Missing);
    backend.emit(RawWatchEvent::Removed(watched_file.clone()));
    advance_batch_window(&clock);
    wait_until(&mut app, WAIT, || native_batches.borrow().len() == 2);

    // Renamed batch (also check redacted Debug on FileWatchEvent::Renamed).
    backend.set_probe(&renamed_file, present(10, 2));
    backend.emit(RawWatchEvent::Renamed {
        from: watched_file.clone(),
        to: renamed_file.clone(),
    });
    advance_batch_window(&clock);
    wait_until(&mut app, WAIT, || native_batches.borrow().len() == 3);
    debug_outputs.push(format!("{:?}", native_batches.borrow()[2]));

    // Rescan batch.
    backend.emit(RawWatchEvent::Rescan {
        folder: Some(folder.clone()),
    });
    advance_batch_window(&clock);
    wait_until(&mut app, WAIT, || native_batches.borrow().len() == 4);

    drop(native_sub);
    backend.wait_for_unwatch_count(&folder, 1, WAIT);

    let (spans, events, diagnostics) = take_capture();
    let watch_spans: Vec<&SpanRecord> = spans
        .values()
        .filter(|span| span.name == "file-watch")
        .collect();
    assert_eq!(
        watch_spans.len(),
        1,
        "expected 1 file-watch span for native subscription: {watch_spans:#?}"
    );
    let native_span = watch_spans[0];
    assert_eq!(native_span.level, Level::INFO);
    assert_eq!(
        native_span.fields.get("extension").map(String::as_str),
        Some("notes")
    );
    assert_eq!(
        native_span.fields.get("polling").map(String::as_str),
        Some("false")
    );
    assert_trace_batch_counts(&spans, &events, native_span.id, (1, 0, 0, 0, 0));
    assert_trace_batch_counts(&spans, &events, native_span.id, (0, 1, 0, 0, 0));
    assert_trace_batch_counts(&spans, &events, native_span.id, (0, 0, 1, 0, 0));
    assert_trace_batch_counts(&spans, &events, native_span.id, (0, 0, 0, 1, 0));

    all_spans.extend(spans.into_values());
    all_events.extend(events);
    all_diagnostics.extend(diagnostics);

    // 2. FolderRemoved batch logged at TRACE with folder_removed = 1.
    reset_capture();
    let gone_batches: Rc<RefCell<Vec<Vec<FileWatchEvent>>>> = Rc::new(RefCell::new(Vec::new()));
    let gone_sink = gone_batches.clone();
    let gone_sub = app.update(|cx| {
        notes
            .watch_file(cx, gone_file.clone(), move |events, _| {
                gone_sink.borrow_mut().push(events.to_vec());
            })
            .unwrap()
    });
    backend.wait_for_watch_count(&gone_folder, 1, WAIT);

    backend.set_probe(&gone_file, FileWatchProbe::FolderMissing);
    backend.emit(RawWatchEvent::Removed(gone_folder.clone()));
    advance_batch_window(&clock);
    wait_until(&mut app, WAIT, || gone_batches.borrow().len() == 1);
    assert_eq!(
        gone_batches.borrow()[0],
        vec![FileWatchEvent::FolderRemoved]
    );
    backend.wait_for_unwatch_count(&gone_folder, 1, WAIT);
    // FolderRemoved no longer ends the watch: recreating the folder resumes it with one Rescan.
    backend.set_probe(&gone_file, present(20, 2));
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(5));
    backend.wait_for_watch_count(&gone_folder, 2, WAIT);
    wait_until(&mut app, WAIT, || gone_batches.borrow().len() == 2);
    assert_eq!(gone_batches.borrow()[1], vec![FileWatchEvent::Rescan]);
    drop(gone_sub);

    let (spans, events, diagnostics) = take_capture();
    let gone_span = spans
        .values()
        .find(|span| span.name == "file-watch")
        .expect("expected file-watch span for folder-removed subscription");
    assert_eq!(gone_span.level, Level::INFO);
    assert_trace_batch_counts(&spans, &events, gone_span.id, (0, 0, 0, 0, 1));
    assert_trace_batch_counts(&spans, &events, gone_span.id, (0, 0, 0, 1, 0));
    all_spans.extend(spans.into_values());
    all_events.extend(events);
    all_diagnostics.extend(diagnostics);

    // 3. Polling subscription: `file-watch{extension = "draw", polling = true}` + TRACE batch.
    reset_capture();
    let poll_batches: Rc<RefCell<Vec<Vec<FileWatchEvent>>>> = Rc::new(RefCell::new(Vec::new()));
    let poll_sink = poll_batches.clone();
    let poll_sub = app.update(|cx| {
        draw_ext
            .watch_file_polling(cx, poll_file.clone(), move |events, _| {
                poll_sink.borrow_mut().push(events.to_vec());
            })
            .unwrap()
    });
    backend.wait_for_probe_count(&poll_file, 1, WAIT);
    let poll_interval = Duration::from_secs(1);
    clock.wait_for_polled_sleep_matching(WAIT, |duration| duration == poll_interval);

    backend.set_probe(&poll_file, present(99, 5));
    clock.advance(poll_interval);
    wait_until(&mut app, WAIT, || poll_batches.borrow().len() == 1);
    drop(poll_sub);

    let (spans, events, diagnostics) = take_capture();
    let poll_span = spans
        .values()
        .find(|span| span.name == "file-watch")
        .expect("expected file-watch span for polling subscription");
    assert_eq!(poll_span.level, Level::INFO);
    assert_eq!(
        poll_span.fields.get("extension").map(String::as_str),
        Some("draw")
    );
    assert_eq!(
        poll_span.fields.get("polling").map(String::as_str),
        Some("true")
    );
    assert_trace_batch_counts(&spans, &events, poll_span.id, (1, 0, 0, 0, 0));
    all_spans.extend(spans.into_values());
    all_events.extend(events);
    all_diagnostics.extend(diagnostics);

    // 4. Refusals: InvalidPath, ExtensionLimitReached (64), FolderLimitReached (256)
    //    must log INFO with a fixed `reason` inside `file-watch{extension, polling}`, never ERROR.
    reset_capture();
    let invalid_err = app.update(|cx| {
        notes
            .watch_file(
                cx,
                PathBuf::from(CANARY_REL_DIR).join(CANARY_REL_FILE),
                |_, _| {},
            )
            .unwrap_err()
    });
    assert_eq!(invalid_err, FileWatchRefusal::InvalidPath);
    debug_outputs.push(format!("{invalid_err:?} / {invalid_err}"));

    let (spans, events, diagnostics) = take_capture();
    assert_refusal_logged(&spans, &events, "notes", "false", "invalid-path");
    all_spans.extend(spans.into_values());
    all_events.extend(events);
    all_diagnostics.extend(diagnostics);

    // Fill 4 x 64 = 256 folders across limit_exts[0..4], and wait for all 256 folder
    // reservations to finish background identity resolution.
    let mut held: Vec<FileWatchSubscription> = Vec::with_capacity(256);
    app.update(|cx| {
        for (ext_idx, ext) in limit_exts[..4].iter().enumerate() {
            for slot in 0..64 {
                let path =
                    abs_canary_path(&[&format!("cap-folder-{ext_idx}-{slot}"), "entry.note"]);
                held.push(ext.watch_file(cx, path, |_, _| {}).unwrap());
            }
        }
    });
    let ready_deadline = std::time::Instant::now() + WAIT;
    loop {
        app.run_until_parked();
        if app.read(|cx| {
            held.iter()
                .all(|sub| shell::file_watch_ready_for_tests(cx, sub))
        }) {
            break;
        }
        assert!(
            std::time::Instant::now() < ready_deadline,
            "timed out waiting for 256 folder reservations to become ready"
        );
        std::thread::sleep(Duration::from_millis(2));
    }

    // Extension limit refusal on limit_exts[0].
    reset_capture();
    let ext_limit_err = app.update(|cx| {
        limit_exts[0]
            .watch_file(cx, limit_file.clone(), |_, _| {})
            .unwrap_err()
    });
    assert_eq!(ext_limit_err, FileWatchRefusal::ExtensionLimitReached);
    debug_outputs.push(format!("{ext_limit_err:?} / {ext_limit_err}"));
    let (spans, events, diagnostics) = take_capture();
    assert_refusal_logged(&spans, &events, "cap-1", "false", "extension-limit");
    all_spans.extend(spans.into_values());
    all_events.extend(events);
    all_diagnostics.extend(diagnostics);

    // Folder limit refusal on limit_exts[4] (polling = true to verify polling field on refusal too).
    reset_capture();
    let folder_limit_events: Rc<RefCell<Vec<Vec<FileWatchEvent>>>> =
        Rc::new(RefCell::new(Vec::new()));
    let folder_limit_sink = folder_limit_events.clone();
    let folder_limit_result = app.update(|cx| {
        limit_exts[4].watch_file_polling(cx, limit_file.clone(), move |events, _| {
            folder_limit_sink.borrow_mut().push(events.to_vec());
        })
    });
    match folder_limit_result {
        Err(err) => {
            assert_eq!(err, FileWatchRefusal::FolderLimitReached);
            debug_outputs.push(format!("{err:?} / {err}"));
        }
        Ok(sub) => {
            wait_until(&mut app, WAIT, || folder_limit_events.borrow().len() == 1);
            assert_eq!(
                folder_limit_events.borrow()[0],
                vec![FileWatchEvent::Refused(
                    FileWatchRefusal::FolderLimitReached
                )]
            );
            debug_outputs.push(format!("{:?}", folder_limit_events.borrow()[0]));
            drop(sub);
        }
    }
    let (spans, events, diagnostics) = take_capture();
    assert_refusal_logged(&spans, &events, "cap-5", "true", "folder-limit");
    all_spans.extend(spans.into_values());
    all_events.extend(events);
    all_diagnostics.extend(diagnostics);

    drop(held);

    // 5. No ERROR anywhere in lifecycle trace or diagnostic logs.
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

    // 6. Privacy: no planted path, folder name, or file name in any span, event,
    //    diagnostic log, or public Debug output.
    let rendered = format!("{all_spans:?}\n{all_events:?}\n{all_diagnostics:?}\n{debug_outputs:?}");
    let watched_str = watched_file.display().to_string();
    let renamed_str = renamed_file.display().to_string();
    let poll_str = poll_file.display().to_string();
    let limit_str = limit_file.display().to_string();
    let gone_str = gone_file.display().to_string();

    for secret in [
        CANARY_ROOT,
        CANARY_FOLDER,
        CANARY_FILE,
        CANARY_RENAMED,
        CANARY_POLL_FOLDER,
        CANARY_POLL_FILE,
        CANARY_REL_DIR,
        CANARY_REL_FILE,
        CANARY_LIMIT_DIR,
        CANARY_LIMIT_FILE,
        CANARY_GONE_DIR,
        CANARY_GONE_FILE,
        watched_str.as_str(),
        renamed_str.as_str(),
        poll_str.as_str(),
        limit_str.as_str(),
        gone_str.as_str(),
    ] {
        assert!(
            !rendered.contains(secret),
            "logs or Debug output leaked planted secret {secret:?}:\n{rendered}"
        );
    }

    app.quit();
    app.run_until_parked();
}

fn assert_refusal_logged(
    spans: &BTreeMap<u64, SpanRecord>,
    events: &[EventRecord],
    expected_ext: &str,
    expected_polling: &str,
    expected_reason: &str,
) {
    let refusal_spans: Vec<&SpanRecord> = spans
        .values()
        .filter(|span| span.name == "file-watch")
        .collect();
    assert_eq!(
        refusal_spans.len(),
        1,
        "expected 1 file-watch span for refusal {expected_reason:?}: {spans:#?}"
    );
    let span = refusal_spans[0];
    assert_eq!(span.level, Level::INFO);
    assert_eq!(
        span.fields.get("extension").map(String::as_str),
        Some(expected_ext)
    );
    assert_eq!(
        span.fields.get("polling").map(String::as_str),
        Some(expected_polling)
    );
    assert!(
        events.iter().any(|event| {
            event.level == Level::INFO
                && event_in_span(event, span.id, spans)
                && event.fields.get("reason").map(String::as_str) == Some(expected_reason)
        }),
        "expected INFO refusal with reason={expected_reason:?} inside file-watch: {events:#?}"
    );
}
