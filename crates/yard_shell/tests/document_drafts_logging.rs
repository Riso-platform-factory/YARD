//! Lifecycle trace, diagnostic log, and privacy tests for C3 batch 6 (`c3-drafts`):
//! - groups `document-draft-write`, `document-draft-delete`, `document-drafts-recover`
//!   carry `extension` and count or byte size;
//! - an oversized draft (> 16 MiB) logs one `WARN` with the byte count and no `ERROR`;
//! - no key, title, path, or draft bytes appear in any trace group, trace line,
//!   diagnostic record, or `Debug` representation;
//! - dedicated binary run 20 iterations (`#[gpui::test(iterations = 20)]`), serialized
//!   under one shared capture lock so the `yard-data` worker thread is captured.

use gpui::{AnyWindowHandle, App, Task, TestAppContext, WindowHandle, WindowOptions, px, size};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fmt,
    path::Path,
    rc::Rc,
    sync::{
        Mutex, Once,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_shell::{
    self as shell, Extension, RecoveredDraft, SaveResult, Shell, TrackedDocument, rusqlite,
};

const DRAFTS_TABLE: &str = "yard.unsaved_drafts";
const MAX_DRAFT_BYTES: usize = 16 * 1024 * 1024;
const OVERSIZED_BYTES: usize = MAX_DRAFT_BYTES + 1;
const QUIET_DELAY: Duration = Duration::from_millis(500);
const WAIT_LIMIT: Duration = Duration::from_secs(30);
const DIAGNOSTIC_BRIDGE: &str = "diagnostic_bridge";

const CANARY_KEY: &str = "CANARY_DRAFT_KEY_9f3a";
const CANARY_USER: &str = "canary-draft-user-2b7f";
const CANARY_FOLDER: &str = "canary-draft-folder-1d5c";
const CANARY_FILE: &str = "CANARY_DRAFT_FILE_6a0e.md";
const CANARY_PATH_KEY: &str =
    "/Users/canary-draft-user-2b7f/canary-draft-folder-1d5c/CANARY_DRAFT_FILE_6a0e.md";
const CANARY_TITLE: &str = "CANARY_DRAFT_TITLE_7c21.note";
const CANARY_BYTES: &str = "CANARY_DRAFT_SECRET_PAYLOAD_4e8b";

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    name: &'static str,
    level: Level,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    span_stack: Vec<u64>,
    level: Level,
    target: String,
    #[allow(dead_code, reason = "Debug includes the message in the privacy check")]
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

static INIT_LOGGING: Once = Once::new();
static TEST_LOCK: Mutex<()> = Mutex::new(());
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
            target: metadata.target().to_owned(),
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
        let message = record.args().to_string();
        let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        let captured = guard.get_or_insert_with(Captured::default);
        captured.diagnostics.push(DiagnosticRecord {
            level: record.level(),
            target: record.target().to_owned(),
            message: message.clone(),
        });
        drop(guard);
        if !record.target().starts_with("yard_shell") {
            return;
        }
        match record.level() {
            log::Level::Error => tracing::error!(target: DIAGNOSTIC_BRIDGE, "{message}"),
            log::Level::Warn => tracing::warn!(target: DIAGNOSTIC_BRIDGE, "{message}"),
            log::Level::Info => tracing::info!(target: DIAGNOSTIC_BRIDGE, "{message}"),
            log::Level::Debug => tracing::debug!(target: DIAGNOSTIC_BRIDGE, "{message}"),
            log::Level::Trace => tracing::trace!(target: DIAGNOSTIC_BRIDGE, "{message}"),
        }
    }

    fn flush(&self) {}
}

fn with_capture<R>(f: impl FnOnce() -> R) -> R {
    INIT_LOGGING.call_once(|| {
        tracing::subscriber::set_global_default(AllThreadsTrace).unwrap();
        tracing::callsite::rebuild_interest_cache();
    });
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ENTERED.with(|stack| stack.borrow_mut().clear());
    *CAPTURED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Captured::default());
    f()
}

fn snapshot() -> Captured {
    let guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    let src = guard.as_ref().expect("capture active");
    Captured {
        spans: src.spans.clone(),
        events: src.events.clone(),
        diagnostics: src.diagnostics.clone(),
    }
}

fn init_app(cx: &mut App, data_file: std::path::PathBuf) {
    yard_settings::init(cx);
    yard_i18n::init(cx);
    yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    yard_ui::init(cx);
    shell::init(cx);
    shell::bind_default_keys(cx);
    shell::handle_quit(cx);
    shell::set_data_file(cx, data_file);
    shell::install_recent_documents_for_tests(cx);
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let window = {
        let open = cx.update(|app| app.open_window(WindowOptions::default(), shell::new_shell));
        let slot = Rc::new(RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(open.await);
            })
            .detach();
        });
        cx.run_until_parked();
        slot.borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            window.activate_window();
            window.refresh();
            window.draw(app).clear(app);
        })
        .unwrap();
    cx.run_until_parked();
    window
}

fn track_doc(
    ext: &Extension,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    title: &'static str,
) -> TrackedDocument {
    let ext = ext.clone();
    AnyWindowHandle::from(window)
        .update(cx, move |_, window, app| {
            ext.track_document(window, app, title, |_, _| Task::ready(SaveResult::Saved))
        })
        .unwrap()
}

fn draft_row_count(data_file: &Path) -> Option<i64> {
    let conn = rusqlite::Connection::open(data_file).ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(50));
    let exists = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [DRAFTS_TABLE],
            |row| row.get::<_, i64>(0),
        )
        .ok()?;
    if exists == 0 {
        return Some(0);
    }
    conn.query_row(
        &format!(r#"SELECT count(*) FROM "{DRAFTS_TABLE}""#),
        [],
        |row| row.get::<_, i64>(0),
    )
    .ok()
}

fn warnings_and_errors() -> String {
    let guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    let lines: Vec<_> = guard
        .as_ref()
        .into_iter()
        .flat_map(|captured| &captured.diagnostics)
        .filter(|record| matches!(record.level, log::Level::Warn | log::Level::Error))
        .map(|record| format!("[{}] {}: {}", record.level, record.target, record.message))
        .collect();
    if lines.is_empty() {
        "none".to_owned()
    } else {
        lines.join("\n")
    }
}

fn wait_for_row_count(app: &mut TestAppContext, data_file: &Path, expected: i64) {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        app.run_until_parked();
        if draft_row_count(data_file) == Some(expected) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out after {WAIT_LIMIT:?} waiting for {DRAFTS_TABLE} row count == {expected}, last={:?}\nlogs (warnings/errors):\n{}",
            draft_row_count(data_file),
            warnings_and_errors()
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn has_numeric_field(fields: &BTreeMap<String, String>, names: &[&str]) -> bool {
    names
        .iter()
        .any(|name| fields.get(*name).is_some_and(|v| v.parse::<u64>().is_ok()))
}

fn span_has_field(captured: &Captured, span: &SpanRecord, names: &[&str]) -> bool {
    has_numeric_field(&span.fields, names)
        || captured
            .events
            .iter()
            .filter(|e| e.span_stack.contains(&span.id))
            .any(|e| has_numeric_field(&e.fields, names))
}

fn assert_no_canaries(label: &str, text: &str) {
    for secret in [
        CANARY_KEY,
        CANARY_USER,
        CANARY_FOLDER,
        CANARY_FILE,
        CANARY_PATH_KEY,
        CANARY_TITLE,
        CANARY_BYTES,
    ] {
        assert!(
            !text.contains(secret),
            "{label} leaked planted secret {secret:?}:\n{text}"
        );
    }
}

#[gpui::test(iterations = 20)]
fn document_drafts_logging_groups_size_warn_and_privacy(cx: &mut TestAppContext) {
    with_capture(|| {
        cx.executor().allow_parking();
        let home = tempfile::tempdir().unwrap();
        let data_file = yard_paths::Paths::under(home.path()).data_file();

        // Run 1: write a valid draft with canary key/title/bytes, and a second draft that overflows 16 MiB.
        {
            let mut app = cx.new_app();
            let notes = app.update(|cx| {
                init_app(cx, data_file.clone());
                let ext = Extension::new(cx, "notes").unwrap();
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
                ext
            });
            let window = open_window(&mut app);

            let doc_kept = track_doc(&notes, window, &mut app, CANARY_TITLE);
            let doc_big = track_doc(&notes, window, &mut app, CANARY_TITLE);
            assert_no_canaries(
                "TrackedDocument Debug",
                &format!("{doc_kept:?} {doc_big:?}"),
            );

            let payload = CANARY_BYTES.as_bytes().to_vec();
            app.update(|cx| {
                doc_kept.keep_drafts(cx, CANARY_KEY, move |_| payload.clone());
                doc_big.keep_drafts(cx, CANARY_PATH_KEY, |_| vec![0x42u8; OVERSIZED_BYTES]);
                let _ = doc_kept.set_dirty(cx);
                let _ = doc_big.set_dirty(cx);
            });
            app.executor()
                .advance_clock(QUIET_DELAY + Duration::from_millis(50));
            wait_for_row_count(&mut app, &data_file, 1);
            // Wait for the oversized draft task to emit its WARN before tearing down Run 1.
            let warn_deadline = Instant::now() + WAIT_LIMIT;
            loop {
                app.run_until_parked();
                let has_warn = CAPTURED
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .is_some_and(|c| {
                        c.diagnostics.iter().any(|r| {
                            r.level == log::Level::Warn && r.target.starts_with("yard_shell")
                        })
                    });
                if has_warn {
                    break;
                }
                assert!(
                    Instant::now() < warn_deadline,
                    "timed out after {WAIT_LIMIT:?} waiting for oversized draft WARN\nlogs (warnings/errors):\n{}",
                    warnings_and_errors()
                );
                thread::sleep(Duration::from_millis(10));
            }

            app.quit();
            app.run_until_parked();
        }

        // Run 2: recover the kept draft, check Debug redaction, then discard it.
        {
            let mut app = cx.new_app();
            let calls = Rc::new(Cell::new(0usize));
            let drafts: Rc<RefCell<Vec<RecoveredDraft>>> = Rc::new(RefCell::new(Vec::new()));
            let calls_cb = calls.clone();
            let drafts_cb = drafts.clone();
            app.update(|cx| {
                init_app(cx, data_file.clone());
                let notes = Extension::new(cx, "notes").unwrap();
                notes.on_recovered_drafts(cx, move |incoming, _| {
                    calls_cb.set(calls_cb.get() + 1);
                    drafts_cb.borrow_mut().extend(incoming);
                });
                shell::extensions_loaded(cx);
                shell::files_ready(cx);
            });
            let deadline = Instant::now() + WAIT_LIMIT;
            loop {
                app.run_until_parked();
                if calls.get() > 0 {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "timed out after {WAIT_LIMIT:?} waiting for on_recovered_drafts ({} < 1)\nlogs (warnings/errors):\n{}",
                    calls.get(),
                    warnings_and_errors()
                );
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(calls.get(), 1);
            let recovered = drafts.borrow_mut().pop().expect("one recovered draft");
            assert_no_canaries("RecoveredDraft Debug", &format!("{recovered:?}"));

            app.update(|cx| recovered.discard(cx));
            wait_for_row_count(&mut app, &data_file, 0);

            app.quit();
            app.run_until_parked();
        }

        let captured = snapshot();

        // Zero ERRORs in both diagnostic log and lifecycle trace.
        let diag_errors: Vec<_> = captured
            .diagnostics
            .iter()
            .filter(|r| r.level == log::Level::Error)
            .collect();
        let trace_errors: Vec<_> = captured
            .events
            .iter()
            .filter(|e| e.level == Level::ERROR)
            .collect();
        assert!(
            diag_errors.is_empty() && trace_errors.is_empty(),
            "unexpected ERRORs: diag={diag_errors:#?}, trace={trace_errors:#?}"
        );

        // Required groups: document-draft-write, document-draft-delete, document-drafts-recover.
        let writes: Vec<_> = captured
            .spans
            .values()
            .filter(|s| s.name == "document-draft-write")
            .collect();
        let deletes: Vec<_> = captured
            .spans
            .values()
            .filter(|s| s.name == "document-draft-delete")
            .collect();
        let recovers: Vec<_> = captured
            .spans
            .values()
            .filter(|s| s.name == "document-drafts-recover")
            .collect();

        assert!(!writes.is_empty(), "expected document-draft-write span");
        assert!(!deletes.is_empty(), "expected document-draft-delete span");
        assert!(
            !recovers.is_empty(),
            "expected document-drafts-recover span"
        );

        for span in &writes {
            assert_eq!(span.level, Level::INFO, "{span:#?}");
            assert_eq!(
                span.fields.get("extension").map(String::as_str),
                Some("notes"),
                "document-draft-write must carry extension: {span:#?}"
            );
            assert!(
                span_has_field(&captured, span, &["bytes", "size", "len"]),
                "document-draft-write must carry byte size: {span:#?}"
            );
        }
        for span in &deletes {
            assert_eq!(span.level, Level::INFO, "{span:#?}");
            assert_eq!(
                span.fields.get("extension").map(String::as_str),
                Some("notes"),
                "document-draft-delete must carry extension: {span:#?}"
            );
        }
        for span in &recovers {
            assert_eq!(span.level, Level::INFO, "{span:#?}");
            assert_eq!(
                span.fields.get("extension").map(String::as_str),
                Some("notes"),
                "document-drafts-recover must carry extension: {span:#?}"
            );
            assert!(
                span_has_field(&captured, span, &["count"]),
                "document-drafts-recover must carry count: {span:#?}"
            );
        }

        // Oversized draft (> 16 MiB) must emit exactly one WARN with the byte count.
        let oversized_str = OVERSIZED_BYTES.to_string();
        let diag_warns: Vec<_> = captured
            .diagnostics
            .iter()
            .filter(|r| r.level == log::Level::Warn && r.target.starts_with("yard_shell"))
            .collect();
        assert_eq!(
            diag_warns.len(),
            1,
            "expected exactly one diagnostic WARN for oversized draft: {diag_warns:#?}"
        );
        assert!(
            diag_warns[0].message.contains(&oversized_str),
            "oversized WARN must include byte count {oversized_str}: {:?}",
            diag_warns[0]
        );
        let trace_warns: Vec<_> = captured
            .events
            .iter()
            .filter(|e| e.level == Level::WARN && e.target == DIAGNOSTIC_BRIDGE)
            .collect();
        assert_eq!(
            trace_warns.len(),
            1,
            "expected exactly one forwarded WARN in lifecycle trace: {trace_warns:#?}"
        );

        // No canary key, title, path, or draft bytes in any span, event, or diagnostic line.
        let rendered = format!(
            "{:?}\n{:?}\n{:?}",
            captured.spans, captured.events, captured.diagnostics
        );
        assert_no_canaries("logs", &rendered);
    });
}
