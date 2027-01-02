//! Lifecycle trace, diagnostic log, and privacy tests for unsaved drafts:
//! - groups `document-draft-write`, `document-draft-delete`, `document-drafts-recover`
//!   carry `extension` and count or byte size;
//! - an oversized draft (> 16 MiB) logs one `WARN` with the byte count and no `ERROR`;
//! - no key, title, path, or draft bytes appear in any trace group, trace line,
//!   diagnostic record, or `Debug` representation.

use gpui::{AnyWindowHandle, App, Task, TestAppContext, WindowHandle, WindowOptions, px, size};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    path::Path,
    rc::Rc,
    thread,
    time::{Duration, Instant},
};
use tracing::Level;
use yard_log_capture::{DiagnosticRecord, TraceGroup, TraceLine};
use yard_shell::{
    self as shell, Extension, RecoveredDraft, SaveResult, Shell, TrackedDocument, rusqlite,
};

yard_log_capture::install_before_main!();

const DRAFTS_TABLE: &str = "yard.unsaved_drafts";
const MAX_DRAFT_BYTES: usize = 16 * 1024 * 1024;
const OVERSIZED_BYTES: usize = MAX_DRAFT_BYTES + 1;
const QUIET_DELAY: Duration = Duration::from_millis(500);
const WAIT_LIMIT: Duration = Duration::from_secs(30);

const CANARY_KEY: &str = "CANARY_DRAFT_KEY_9f3a";
const CANARY_USER: &str = "canary-draft-user-2b7f";
const CANARY_FOLDER: &str = "canary-draft-folder-1d5c";
const CANARY_FILE: &str = "CANARY_DRAFT_FILE_6a0e.md";
const CANARY_PATH_KEY: &str =
    "/Users/canary-draft-user-2b7f/canary-draft-folder-1d5c/CANARY_DRAFT_FILE_6a0e.md";
const CANARY_TITLE: &str = "CANARY_DRAFT_TITLE_7c21.note";
const CANARY_BYTES: &str = "CANARY_DRAFT_SECRET_PAYLOAD_4e8b";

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

fn warnings_and_errors(trace: &yard_log_capture::Trace) -> String {
    let lines: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|record| matches!(record.level, log::Level::Warn | log::Level::Error))
        .map(|record| format!("[{}] {}: {}", record.level, record.target, record.message))
        .collect();
    if lines.is_empty() {
        "none".to_owned()
    } else {
        lines.join("\n")
    }
}

fn wait_for_row_count(
    trace: &yard_log_capture::Trace,
    app: &mut TestAppContext,
    data_file: &Path,
    expected: i64,
) {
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
            warnings_and_errors(trace)
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn has_numeric_field(fields: &BTreeMap<String, String>, names: &[&str]) -> bool {
    names
        .iter()
        .any(|name| fields.get(*name).is_some_and(|v| v.parse::<u64>().is_ok()))
}

fn span_has_field(events: &[TraceLine], span: &TraceGroup, names: &[&str]) -> bool {
    has_numeric_field(&span.fields, names)
        || events
            .iter()
            .filter(|e| e.group == Some(span.id))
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
    let (spans, events, diagnostics): (Vec<TraceGroup>, Vec<TraceLine>, Vec<DiagnosticRecord>) =
        yard_log_capture::capture_logs_on_all_threads(|trace| {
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
                wait_for_row_count(trace, &mut app, &data_file, 1);
                // Wait for the oversized draft task to emit its WARN before tearing down Run 1.
                let warn_deadline = Instant::now() + WAIT_LIMIT;
                loop {
                    app.run_until_parked();
                    let has_warn = trace
                        .records()
                        .iter()
                        .any(|r| r.level == log::Level::Warn && r.target.starts_with("yard_shell"));
                    if has_warn {
                        break;
                    }
                    assert!(
                        Instant::now() < warn_deadline,
                        "timed out after {WAIT_LIMIT:?} waiting for oversized draft WARN\nlogs (warnings/errors):\n{}",
                        warnings_and_errors(trace)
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
                    app.executor().advance_clock(Duration::from_millis(50));
                    app.run_until_parked();
                    if calls.get() > 0 {
                        break;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "timed out after {WAIT_LIMIT:?} waiting for on_recovered_drafts ({} < 1)\nlogs (warnings/errors):\n{}",
                        calls.get(),
                        warnings_and_errors(trace)
                    );
                    thread::sleep(Duration::from_millis(10));
                }
                assert_eq!(calls.get(), 1);
                let recovered = drafts.borrow_mut().pop().expect("one recovered draft");
                assert_no_canaries("RecoveredDraft Debug", &format!("{recovered:?}"));

                app.update(|cx| recovered.discard(cx));
                wait_for_row_count(trace, &mut app, &data_file, 0);

                app.quit();
                app.run_until_parked();
            }

            (trace.groups(), trace.lines(), trace.records())
        });

    // Zero ERRORs in both diagnostic log and lifecycle trace.
    let diag_errors: Vec<_> = diagnostics
        .iter()
        .filter(|r| r.level == log::Level::Error)
        .collect();
    let trace_errors: Vec<_> = events.iter().filter(|e| e.level == Level::ERROR).collect();
    assert!(
        diag_errors.is_empty() && trace_errors.is_empty(),
        "unexpected ERRORs: diag={diag_errors:#?}, trace={trace_errors:#?}"
    );

    // Required groups: document-draft-write, document-draft-delete, document-drafts-recover.
    let writes: Vec<_> = spans
        .iter()
        .filter(|s| s.name == "document-draft-write")
        .collect();
    let deletes: Vec<_> = spans
        .iter()
        .filter(|s| s.name == "document-draft-delete")
        .collect();
    let recovers: Vec<_> = spans
        .iter()
        .filter(|s| s.name == "document-drafts-recover")
        .collect();

    assert!(!writes.is_empty(), "expected document-draft-write span");
    assert!(!deletes.is_empty(), "expected document-draft-delete span");
    assert!(
        !recovers.is_empty(),
        "expected document-drafts-recover span"
    );

    for span in &writes {
        assert!(span.entered, "document-draft-write must be entered");
        assert_eq!(span.level, Level::INFO, "{span:#?}");
        assert_eq!(
            span.fields.get("extension").map(String::as_str),
            Some("notes"),
            "document-draft-write must carry extension: {span:#?}"
        );
        assert!(
            span_has_field(&events, span, &["bytes", "size", "len"]),
            "document-draft-write must carry byte size: {span:#?}"
        );
    }
    for span in &deletes {
        assert!(span.entered, "document-draft-delete must be entered");
        assert_eq!(span.level, Level::INFO, "{span:#?}");
        assert_eq!(
            span.fields.get("extension").map(String::as_str),
            Some("notes"),
            "document-draft-delete must carry extension: {span:#?}"
        );
    }
    for span in &recovers {
        assert!(span.entered, "document-drafts-recover must be entered");
        assert_eq!(span.level, Level::INFO, "{span:#?}");
        assert_eq!(
            span.fields.get("extension").map(String::as_str),
            Some("notes"),
            "document-drafts-recover must carry extension: {span:#?}"
        );
        assert!(
            span_has_field(&events, span, &["count"]),
            "document-drafts-recover must carry count: {span:#?}"
        );
    }

    // Oversized draft (> 16 MiB) must emit exactly one WARN with the byte count.
    let oversized_str = OVERSIZED_BYTES.to_string();
    let diag_warns: Vec<_> = diagnostics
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
    let trace_warns: Vec<_> = events
        .iter()
        .filter(|e| e.level == Level::WARN && e.target.starts_with("yard_shell"))
        .collect();
    assert_eq!(
        trace_warns.len(),
        0,
        "oversized draft WARN should not duplicate in tracing: {trace_warns:#?}"
    );

    // No canary key, title, path, or draft bytes in any span, event, or diagnostic line.
    let rendered = format!("{spans:?}\n{events:?}\n{diagnostics:?}");
    assert_no_canaries("logs", &rendered);
}
