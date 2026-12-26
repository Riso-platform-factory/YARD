//! Lifecycle trace and diagnostic log tests for `documents` (#70) part A:
//! - `recent-record{extension}` (`Level::INFO`) with the list's size after recording
//!   (`count` or `size` field on the span or a `DEBUG` event inside it), and `INFO` refusal
//!   without `ERROR` for relative or unclaimed paths;
//! - `recent-open{result}` (`Level::INFO`) for all four outcomes:
//!   `opened`, `missing`, `unavailable`, `hidden`, each with a `DEBUG` step inside the span;
//! - `recent-clear` (`Level::INFO`) with a `DEBUG` step inside the span;
//! - no planted path, root folder, parent folder, or file name appears in ANY tracing span,
//!   tracing event, or diagnostic `log` record on any thread;
//! - dedicated binary with a process-wide multi-thread subscriber/logger so the `yard-data`
//!   worker thread and off-UI-thread availability checks are captured; runs 20 iterations.

use gpui::{TestAppContext, WindowHandle, WindowOptions, px, size};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fmt, fs,
    path::{Path, PathBuf},
    sync::{
        Mutex, Once,
        atomic::{AtomicU64, Ordering},
    },
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_shell::{self as shell, Extension, RecentFileCheck, Shell};

const CANARY_ROOT: &str = "canary-recent-root-7f3a";
const CANARY_PARENT: &str = "canary-recent-parent-9c12";
const CANARY_OPENED: &str = "canary-opened-doc-1a2b.note";
const CANARY_MISSING: &str = "canary-missing-doc-3c4d.note";
const CANARY_UNAVAILABLE: &str = "canary-unavail-doc-5e6f.note";
const CANARY_HIDDEN: &str = "canary-hidden-doc-7a8b.sketch";
const CANARY_RELATIVE_DIR: &str = "canary-rel-dir-9b0c";
const CANARY_RELATIVE_FILE: &str = "canary-rel-doc-1d2e.note";
const CANARY_UNCLAIMED: &str = "canary-unclaimed-doc-3f4a.nope";

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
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
        let metadata = attributes.metadata();
        let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        let captured = guard.get_or_insert_with(Captured::default);
        captured.spans.insert(
            id,
            SpanRecord {
                id,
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

fn take_capture() -> (Vec<SpanRecord>, Vec<EventRecord>, Vec<DiagnosticRecord>) {
    let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    let captured = guard.take().unwrap_or_default();
    let spans = captured.spans.into_values().collect();
    (spans, captured.events, captured.diagnostics)
}

fn write_file(path: &Path) -> PathBuf {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, b"canary document").unwrap();
    path.to_path_buf()
}

fn lock_database_exclusively(data_file: &Path) -> shell::rusqlite::Connection {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let locker = shell::rusqlite::Connection::open(data_file).unwrap();
    locker
        .busy_timeout(std::time::Duration::from_millis(100))
        .unwrap();
    loop {
        // Leaving WAL mode does not honor SQLite's busy_timeout if the previous app's
        // `yard-data` thread has not finished closing its WAL connection yet.
        let problem = match locker.query_row("PRAGMA journal_mode = DELETE", [], |row| {
            row.get::<_, String>(0)
        }) {
            Ok(mode) if mode.eq_ignore_ascii_case("delete") => {
                match locker.execute_batch("BEGIN EXCLUSIVE;") {
                    Ok(()) => return locker,
                    Err(error)
                        if matches!(
                            error.sqlite_error_code(),
                            Some(
                                shell::rusqlite::ErrorCode::DatabaseBusy
                                    | shell::rusqlite::ErrorCode::DatabaseLocked
                            )
                        ) =>
                    {
                        error.to_string()
                    }
                    Err(error) => {
                        panic!("unexpected SQLite error acquiring exclusive lock: {error}")
                    }
                }
            }
            Ok(mode) => format!("journal_mode stayed {mode:?}"),
            Err(error)
                if matches!(
                    error.sqlite_error_code(),
                    Some(
                        shell::rusqlite::ErrorCode::DatabaseBusy
                            | shell::rusqlite::ErrorCode::DatabaseLocked
                    )
                ) =>
            {
                error.to_string()
            }
            Err(error) => panic!("unexpected SQLite error leaving WAL mode: {error}"),
        };

        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting to exclusively lock {}: {problem}",
            data_file.display()
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn init_shell_app(cx: &mut gpui::App, data_file: PathBuf) {
    yard_settings::init(cx);
    yard_i18n::init(cx);
    yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    yard_ui::init(cx);
    yard_ui::bind_text_input_keys(cx);
    shell::init(cx);
    shell::install_recent_documents_for_tests(cx);
    shell::bind_default_keys(cx);
    shell::set_data_file(cx, data_file);
}

fn open_window(app: &mut TestAppContext) -> WindowHandle<Shell> {
    let window = {
        let __yard_open =
            app.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        app.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        app.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    app.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.activate_window();
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    app.run_until_parked();
    window
}

fn recorded_list_size(span: &SpanRecord, events: &[EventRecord]) -> Option<usize> {
    for key in ["count", "size"] {
        if let Some(value) = span.fields.get(key).and_then(|v| v.parse::<usize>().ok()) {
            return Some(value);
        }
    }
    events
        .iter()
        .filter(|event| event.span_stack.contains(&span.id) && event.level == Level::DEBUG)
        .find_map(|event| {
            ["count", "size"]
                .into_iter()
                .find_map(|key| event.fields.get(key).and_then(|v| v.parse::<usize>().ok()))
        })
}

#[gpui::test(iterations = 20)]
async fn recent_documents_groups_levels_and_privacy(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let _guard = TEST_LOCK.lock().await;
    install_capture();

    let home = tempfile::tempdir().unwrap();
    let data_file = yard_paths::Paths::under(home.path()).data_file();
    let docs_root = tempfile::tempdir().unwrap();
    let base = docs_root.path().join(CANARY_ROOT).join(CANARY_PARENT);
    let opened_path = write_file(&base.join(CANARY_OPENED));
    let missing_path = write_file(&base.join(CANARY_MISSING));
    let unavailable_path = write_file(&base.join(CANARY_UNAVAILABLE));
    let hidden_path = write_file(&base.join(CANARY_HIDDEN));
    let unclaimed_path = write_file(&base.join(CANARY_UNCLAIMED));

    let mut all_spans = Vec::new();
    let mut all_events = Vec::new();
    let mut all_diagnostics = Vec::new();

    // Run 1: record, refused record, open (opened / missing / unavailable).
    {
        let mut app = cx.new_app();
        let unavailable_target = unavailable_path.clone();
        let (notes, draw_ext) = app.update(|cx| {
            init_shell_app(cx, data_file.clone());
            shell::set_recent_file_checker(cx, move |path| {
                let unavailable_target = unavailable_target.clone();
                Box::pin(async move {
                    if path == unavailable_target {
                        RecentFileCheck::Unavailable
                    } else if path.exists() {
                        RecentFileCheck::Available
                    } else {
                        RecentFileCheck::Missing
                    }
                })
            });
            let notes = Extension::new(cx, "notes").unwrap();
            notes.on_open_files(cx, &["note"], |_, _| {});
            let draw_ext = Extension::new(cx, "draw").unwrap();
            draw_ext.on_open_files(cx, &["sketch"], |_, _| {});
            shell::extensions_loaded(cx);
            shell::files_ready(cx);
            (notes, draw_ext)
        });
        let _window = open_window(&mut app);

        reset_capture();

        // 1. Record 4 valid documents one by one so each recent-record observes its exact list size.
        for (ext, path, expected_ext, expected_size) in [
            (&notes, &opened_path, "notes", 1usize),
            (&notes, &missing_path, "notes", 2usize),
            (&notes, &unavailable_path, "notes", 3usize),
            (&draw_ext, &hidden_path, "draw", 4usize),
        ] {
            app.update(|cx| ext.record_recent_document(cx, path.clone()));
            let entries = app.read(shell::recent_documents).await;
            assert_eq!(entries.len(), expected_size);
            let (spans, events, diagnostics) = take_capture();
            let record_spans: Vec<_> = spans
                .iter()
                .filter(|span| span.name == "recent-record")
                .collect();
            assert_eq!(
                record_spans.len(),
                1,
                "expected 1 recent-record: {spans:#?}"
            );
            let span = record_spans[0];
            assert_eq!(span.level, Level::INFO);
            assert_eq!(
                span.fields.get("extension").map(String::as_str),
                Some(expected_ext)
            );
            assert_eq!(
                recorded_list_size(span, &events),
                Some(expected_size),
                "recent-record must log list size {expected_size}: span={span:#?}, events={events:#?}"
            );
            all_spans.extend(spans);
            all_events.extend(events);
            all_diagnostics.extend(diagnostics);
            reset_capture();
        }

        // 2. Refused records (relative path and unclaimed extension): INFO refusal, no ERROR.
        app.update(|cx| {
            notes.record_recent_document(
                cx,
                PathBuf::from(CANARY_RELATIVE_DIR).join(CANARY_RELATIVE_FILE),
            );
            notes.record_recent_document(cx, unclaimed_path.clone());
        });
        let entries = app.read(shell::recent_documents).await;
        assert_eq!(entries.len(), 4);
        let (spans, events, diagnostics) = take_capture();
        let refusal_spans: Vec<_> = spans
            .iter()
            .filter(|span| span.name == "recent-record")
            .collect();
        assert_eq!(
            refusal_spans.len(),
            2,
            "expected 2 refused recent-record spans: {spans:#?}"
        );
        for span in refusal_spans {
            assert_eq!(span.level, Level::INFO);
            assert_eq!(
                span.fields.get("extension").map(String::as_str),
                Some("notes")
            );
            assert!(
                events
                    .iter()
                    .any(|event| event.span_stack.contains(&span.id) && event.level == Level::INFO),
                "expected INFO refusal inside recent-record: {events:#?}"
            );
        }
        all_spans.extend(spans);
        all_events.extend(events);
        all_diagnostics.extend(diagnostics);

        // 3. Open available -> recent-open{result = "opened"}.
        let opened_id = entries.iter().find(|e| e.path == opened_path).unwrap().id;
        let missing_id = entries.iter().find(|e| e.path == missing_path).unwrap().id;
        let unavailable_id = entries
            .iter()
            .find(|e| e.path == unavailable_path)
            .unwrap()
            .id;

        reset_capture();
        app.update(|cx| shell::open_recent_document(cx, opened_id));
        app.run_until_parked();
        let _ = app.read(shell::recent_documents).await;
        let (spans, events, diagnostics) = take_capture();
        assert_recent_open(&spans, &events, "opened");
        all_spans.extend(spans);
        all_events.extend(events);
        all_diagnostics.extend(diagnostics);

        // 4. Delete missing file and open -> recent-open{result = "missing"}.
        fs::remove_file(&missing_path).unwrap();
        reset_capture();
        app.update(|cx| shell::open_recent_document(cx, missing_id));
        app.run_until_parked();
        let _ = app.read(shell::recent_documents).await;
        let (spans, events, diagnostics) = take_capture();
        assert_recent_open(&spans, &events, "missing");
        all_spans.extend(spans);
        all_events.extend(events);
        all_diagnostics.extend(diagnostics);

        // 5. Open unavailable file -> recent-open{result = "unavailable"}.
        reset_capture();
        app.update(|cx| shell::open_recent_document(cx, unavailable_id));
        app.run_until_parked();
        let _ = app.read(shell::recent_documents).await;
        let (spans, events, diagnostics) = take_capture();
        assert_recent_open(&spans, &events, "unavailable");
        all_spans.extend(spans);
        all_events.extend(events);
        all_diagnostics.extend(diagnostics);

        app.quit();
        app.run_until_parked();
    }

    // Run 2: restart with `draw` disabled -> open hidden (`result = "hidden"`), then clear (`recent-clear`).
    {
        let mut restart = cx.new_app();
        restart.update(|cx| {
            init_shell_app(cx, data_file);
            shell::set_extensions_off(cx, true);
            let notes = Extension::new(cx, "notes").unwrap();
            notes.on_open_files(cx, &["note"], |_, _| {});
            let _disabled_draw = Extension::new_for_startup(cx, "draw", false);
            shell::extensions_loaded(cx);
            shell::files_ready(cx);
        });
        let _window = open_window(&mut restart);

        let entries = restart.read(shell::recent_documents).await;
        let hidden_id = entries.iter().find(|e| e.path == hidden_path).unwrap().id;

        reset_capture();
        restart.update(|cx| shell::open_recent_document(cx, hidden_id));
        restart.run_until_parked();
        let _ = restart.read(shell::recent_documents).await;
        let (spans, events, diagnostics) = take_capture();
        assert_recent_open(&spans, &events, "hidden");
        all_spans.extend(spans);
        all_events.extend(events);
        all_diagnostics.extend(diagnostics);

        reset_capture();
        restart.update(shell::clear_recent_documents);
        let after_clear = restart.read(shell::recent_documents).await;
        assert!(after_clear.is_empty());
        let (spans, events, diagnostics) = take_capture();
        let clear_spans: Vec<_> = spans
            .iter()
            .filter(|span| span.name == "recent-clear")
            .collect();
        assert_eq!(
            clear_spans.len(),
            1,
            "expected 1 recent-clear span: {spans:#?}"
        );
        assert_eq!(clear_spans[0].level, Level::INFO);
        assert!(
            events.iter().any(|event| {
                event.span_stack.contains(&clear_spans[0].id) && event.level == Level::DEBUG
            }),
            "expected DEBUG event inside recent-clear: {events:#?}"
        );
        all_spans.extend(spans);
        all_events.extend(events);
        all_diagnostics.extend(diagnostics);

        restart.quit();
        restart.run_until_parked();
    }

    // No ERROR anywhere in lifecycle trace or diagnostic logs.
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

    // Privacy: no planted path, folder name, or file name in ANY span, event, or diagnostic log.
    let rendered = format!("{all_spans:?}\n{all_events:?}\n{all_diagnostics:?}");
    let docs_root_str = docs_root.path().display().to_string();
    let base_str = base.display().to_string();
    for secret in [
        CANARY_ROOT,
        CANARY_PARENT,
        CANARY_OPENED,
        CANARY_MISSING,
        CANARY_UNAVAILABLE,
        CANARY_HIDDEN,
        CANARY_RELATIVE_DIR,
        CANARY_RELATIVE_FILE,
        CANARY_UNCLAIMED,
        docs_root_str.as_str(),
        base_str.as_str(),
    ] {
        assert!(
            !rendered.contains(secret),
            "logs leaked planted secret {secret:?}:\n{rendered}"
        );
    }
}

fn assert_recent_open(spans: &[SpanRecord], events: &[EventRecord], expected_result: &str) {
    let open_spans: Vec<_> = spans
        .iter()
        .filter(|span| span.name == "recent-open")
        .collect();
    assert_eq!(
        open_spans.len(),
        1,
        "expected 1 recent-open span for result={expected_result:?}: {spans:#?}"
    );
    let span = open_spans[0];
    assert_eq!(span.level, Level::INFO);
    let final_event = events
        .iter()
        .rfind(|event| event.span_stack.contains(&span.id))
        .expect("expected an event inside recent-open");
    assert_eq!(final_event.level, Level::DEBUG);
    assert_eq!(
        final_event.fields.get("result").map(String::as_str),
        Some(expected_result),
        "recent-open must end with result={expected_result:?}: {final_event:#?}"
    );
}

#[gpui::test]
async fn failed_database_lookup_logs_unavailable_not_missing_and_keeps_entry(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let _guard = TEST_LOCK.lock().await;
    install_capture();

    let home = tempfile::tempdir().unwrap();
    let data_file = yard_paths::Paths::under(home.path()).data_file();
    let docs_root = tempfile::tempdir().unwrap();
    let base = docs_root.path().join(CANARY_ROOT).join(CANARY_PARENT);
    let doc_path = write_file(&base.join(CANARY_UNAVAILABLE));

    let id = {
        let app = cx.new_app();
        let notes = app.update(|cx| {
            init_shell_app(cx, data_file.clone());
            let notes = Extension::new(cx, "notes").unwrap();
            notes.on_open_files(cx, &["note"], |_, _| {});
            shell::extensions_loaded(cx);
            shell::files_ready(cx);
            notes
        });
        app.update(|cx| notes.record_recent_document(cx, doc_path.clone()));
        let entries = app.read(shell::recent_documents).await;
        assert_eq!(entries.len(), 1);
        let id = entries[0].id;
        app.quit();
        app.run_until_parked();
        id
    };

    let locker = lock_database_exclusively(&data_file);

    let mut app = cx.new_app();
    app.update(|cx| {
        init_shell_app(cx, data_file);
        let notes = Extension::new(cx, "notes").unwrap();
        notes.on_open_files(cx, &["note"], |_, _| {});
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
    });
    let _window = open_window(&mut app);

    reset_capture();
    app.update(|cx| shell::open_recent_document(cx, id));
    app.run_until_parked();
    let (spans, events, diagnostics) = take_capture();

    assert_recent_open(&spans, &events, "unavailable");

    let trace_errors: Vec<_> = events
        .iter()
        .filter(|event| event.level == Level::ERROR)
        .collect();
    assert!(
        trace_errors.is_empty(),
        "unexpected ERROR trace events on busy database lookup: {trace_errors:#?}"
    );
    let diag_errors: Vec<_> = diagnostics
        .iter()
        .filter(|record| record.level == log::Level::Error)
        .collect();
    assert!(
        diag_errors.is_empty(),
        "unexpected ERROR diagnostic logs on busy database lookup: {diag_errors:#?}"
    );

    let rendered = format!("{spans:?}\n{events:?}\n{diagnostics:?}");
    let docs_root_str = docs_root.path().display().to_string();
    let base_str = base.display().to_string();
    for secret in [
        CANARY_ROOT,
        CANARY_PARENT,
        CANARY_UNAVAILABLE,
        docs_root_str.as_str(),
        base_str.as_str(),
    ] {
        assert!(
            !rendered.contains(secret),
            "logs leaked planted secret {secret:?}:\n{rendered}"
        );
    }

    locker.execute_batch("ROLLBACK;").unwrap();
    drop(locker);

    let remaining = app.read(shell::recent_documents).await;
    assert_eq!(
        remaining
            .iter()
            .map(|entry| (entry.id, entry.path.clone()))
            .collect::<Vec<_>>(),
        vec![(id, doc_path)],
        "failed database lookup must keep the entry"
    );

    app.quit();
    app.run_until_parked();
}
