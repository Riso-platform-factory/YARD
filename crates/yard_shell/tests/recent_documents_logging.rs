//! Lifecycle trace and diagnostic log tests for recent documents:
//! - `recent-record{extension}` (`Level::INFO`) with the list's size after recording
//!   (`count` or `size` field on the span or a `DEBUG` event inside it), and `INFO` refusal
//!   without `ERROR` for relative or unclaimed paths;
//! - `recent-open{result}` (`Level::INFO`) for all four outcomes:
//!   `opened`, `missing`, `unavailable`, `hidden`, each with a `DEBUG` step inside the span;
//! - `recent-clear` (`Level::INFO`) with a `DEBUG` step inside the span;
//! - no planted path, root folder, parent folder, or file name appears in ANY tracing span,
//!   tracing event, or diagnostic `log` record on any thread.

use gpui::{TestAppContext, WindowHandle, WindowOptions, px, size};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tracing::Level;
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine, group_and_descendants};
use yard_shell::{self as shell, Extension, RecentFileCheck, Shell};

yard_log_capture::install_before_main!();

const CANARY_ROOT: &str = "canary-recent-root-7f3a";
const CANARY_PARENT: &str = "canary-recent-parent-9c12";
const CANARY_OPENED: &str = "canary-opened-doc-1a2b.note";
const CANARY_MISSING: &str = "canary-missing-doc-3c4d.note";
const CANARY_UNAVAILABLE: &str = "canary-unavail-doc-5e6f.note";
const CANARY_HIDDEN: &str = "canary-hidden-doc-7a8b.sketch";
const CANARY_RELATIVE_DIR: &str = "canary-rel-dir-9b0c";
const CANARY_RELATIVE_FILE: &str = "canary-rel-doc-1d2e.note";
const CANARY_UNCLAIMED: &str = "canary-unclaimed-doc-3f4a.nope";

fn field<'a>(
    fields: &'a std::collections::BTreeMap<String, String>,
    name: &str,
) -> Option<&'a str> {
    fields.get(name).map(|v| v.trim_matches('"'))
}

struct CaptureCursor {
    groups: usize,
    lines: usize,
    records: usize,
}

impl CaptureCursor {
    fn new(trace: &Trace) -> Self {
        Self {
            groups: trace.groups().len(),
            lines: trace.lines().len(),
            records: trace.records().len(),
        }
    }

    fn take(&mut self, trace: &Trace) -> (Vec<TraceGroup>, Vec<TraceLine>, Vec<DiagnosticRecord>) {
        let all_groups = trace.groups();
        let all_lines = trace.lines();
        let all_records = trace.records();
        let groups = all_groups[self.groups..].to_vec();
        let lines = all_lines[self.lines..].to_vec();
        let records = all_records[self.records..].to_vec();
        self.groups = all_groups.len();
        self.lines = all_lines.len();
        self.records = all_records.len();
        (groups, lines, records)
    }
}

fn events_in(trace: &Trace, events: &[TraceLine], span_id: u64) -> Vec<TraceLine> {
    let ids = group_and_descendants(&trace.groups(), span_id);
    events
        .iter()
        .filter(|event| event.group.is_some_and(|id| ids.contains(&id)))
        .cloned()
        .collect()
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

fn recorded_list_size(trace: &Trace, span: &TraceGroup, events: &[TraceLine]) -> Option<usize> {
    for key in ["count", "size"] {
        if let Some(value) = field(&span.fields, key).and_then(|v| v.parse::<usize>().ok()) {
            return Some(value);
        }
    }
    events_in(trace, events, span.id)
        .into_iter()
        .filter(|event| event.level == Level::DEBUG)
        .find_map(|event| {
            ["count", "size"]
                .into_iter()
                .find_map(|key| field(&event.fields, key).and_then(|v| v.parse::<usize>().ok()))
        })
}

#[gpui::test(iterations = 20)]
fn recent_documents_groups_levels_and_privacy(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    macro_rules! await_recent {
        ($app:expr) => {{
            let mut task = $app.read(shell::recent_documents);
            let mut result = None;
            for _ in 0..10_000 {
                $app.run_until_parked();
                if let Some(value) = futures::FutureExt::now_or_never(&mut task) {
                    result = Some(value);
                    break;
                }
                std::thread::yield_now();
            }
            result.expect("recent_documents completed")
        }};
    }
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let home = tempfile::tempdir().unwrap();
        let data_file = yard_paths::Paths::under(home.path()).data_file();
        let docs_root = tempfile::tempdir().unwrap();
        let base = docs_root.path().join(CANARY_ROOT).join(CANARY_PARENT);
        let opened_path = write_file(&base.join(CANARY_OPENED));
        let missing_path = write_file(&base.join(CANARY_MISSING));
        let unavailable_path = write_file(&base.join(CANARY_UNAVAILABLE));
        let hidden_path = write_file(&base.join(CANARY_HIDDEN));
        let unclaimed_path = write_file(&base.join(CANARY_UNCLAIMED));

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

            let mut cursor = CaptureCursor::new(trace);

            // 1. Record 4 valid documents one by one so each recent-record observes its exact list size.
            for (ext, path, expected_ext, expected_size) in [
                (&notes, &opened_path, "notes", 1usize),
                (&notes, &missing_path, "notes", 2usize),
                (&notes, &unavailable_path, "notes", 3usize),
                (&draw_ext, &hidden_path, "draw", 4usize),
            ] {
                app.update(|cx| ext.record_recent_document(cx, path.clone()));
                let entries = await_recent!(app);
                assert_eq!(entries.len(), expected_size);
                let (spans, events, _diagnostics) = cursor.take(trace);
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
                assert_eq!(field(&span.fields, "extension"), Some(expected_ext));
                assert_eq!(
                    recorded_list_size(trace, span, &events),
                    Some(expected_size),
                    "recent-record must log list size {expected_size}: span={span:#?}, events={events:#?}"
                );
            }

            // 2. Refused records (relative path and unclaimed extension): INFO refusal, no ERROR.
            app.update(|cx| {
                notes.record_recent_document(
                    cx,
                    PathBuf::from(CANARY_RELATIVE_DIR).join(CANARY_RELATIVE_FILE),
                );
                notes.record_recent_document(cx, unclaimed_path.clone());
            });
            let entries = await_recent!(app);
            assert_eq!(entries.len(), 4);
            let (spans, events, _diagnostics) = cursor.take(trace);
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
                assert_eq!(field(&span.fields, "extension"), Some("notes"));
                assert!(
                    events_in(trace, &events, span.id)
                        .iter()
                        .any(|event| event.level == Level::INFO),
                    "expected INFO refusal inside recent-record: {events:#?}"
                );
            }

            // 3. Open available -> recent-open{result = "opened"}.
            let opened_id = entries.iter().find(|e| e.path == opened_path).unwrap().id;
            let missing_id = entries.iter().find(|e| e.path == missing_path).unwrap().id;
            let unavailable_id = entries
                .iter()
                .find(|e| e.path == unavailable_path)
                .unwrap()
                .id;

            let _ = cursor.take(trace);
            app.update(|cx| shell::open_recent_document(cx, opened_id));
            app.run_until_parked();
            let _ = await_recent!(app);
            let (spans, events, _diagnostics) = cursor.take(trace);
            assert_recent_open(trace, &spans, &events, "opened");

            // 4. Delete missing file and open -> recent-open{result = "missing"}.
            fs::remove_file(&missing_path).unwrap();
            let _ = cursor.take(trace);
            app.update(|cx| shell::open_recent_document(cx, missing_id));
            app.run_until_parked();
            let _ = await_recent!(app);
            let (spans, events, _diagnostics) = cursor.take(trace);
            assert_recent_open(trace, &spans, &events, "missing");

            // 5. Open unavailable file -> recent-open{result = "unavailable"}.
            let _ = cursor.take(trace);
            app.update(|cx| shell::open_recent_document(cx, unavailable_id));
            app.run_until_parked();
            let _ = await_recent!(app);
            let (spans, events, _diagnostics) = cursor.take(trace);
            assert_recent_open(trace, &spans, &events, "unavailable");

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

            let entries = await_recent!(restart);
            let hidden_id = entries.iter().find(|e| e.path == hidden_path).unwrap().id;

            let mut cursor = CaptureCursor::new(trace);
            restart.update(|cx| shell::open_recent_document(cx, hidden_id));
            restart.run_until_parked();
            let _ = await_recent!(restart);
            let (spans, events, _diagnostics) = cursor.take(trace);
            assert_recent_open(trace, &spans, &events, "hidden");

            let _ = cursor.take(trace);
            restart.update(shell::clear_recent_documents);
            let after_clear = await_recent!(restart);
            assert!(after_clear.is_empty());
            let (spans, events, _diagnostics) = cursor.take(trace);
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
                events_in(trace, &events, clear_spans[0].id)
                    .iter()
                    .any(|event| event.level == Level::DEBUG),
                "expected DEBUG event inside recent-clear: {events:#?}"
            );

            restart.quit();
            restart.run_until_parked();
        }

        // No ERROR anywhere in lifecycle trace or diagnostic logs.
        let trace_errors: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|event| event.level == Level::ERROR)
            .collect();
        assert!(
            trace_errors.is_empty(),
            "unexpected ERROR trace events: {trace_errors:#?}"
        );
        let diag_errors: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.level == log::Level::Error)
            .collect();
        assert!(
            diag_errors.is_empty(),
            "unexpected ERROR diagnostic logs: {diag_errors:#?}"
        );

        // Privacy: no planted path, folder name, or file name in ANY span, event, or diagnostic log.
        let docs_root_str = docs_root.path().display().to_string();
        let base_str = base.display().to_string();
        trace.assert_absent(
            &[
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
            ],
            "logs leaked planted secret",
        );
    });
}

fn assert_recent_open(
    trace: &Trace,
    spans: &[TraceGroup],
    events: &[TraceLine],
    expected_result: &str,
) {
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
    let in_span = events_in(trace, events, span.id);
    let final_event = in_span
        .last()
        .expect("expected an event inside recent-open");
    assert_eq!(final_event.level, Level::DEBUG);
    assert_eq!(
        field(&final_event.fields, "result"),
        Some(expected_result),
        "recent-open must end with result={expected_result:?}: {final_event:#?}"
    );
}

#[gpui::test]
fn failed_database_lookup_logs_unavailable_not_missing_and_keeps_entry(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    yard_log_capture::capture_logs_on_all_threads(|trace| {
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
            let mut task = app.read(shell::recent_documents);
            let mut entries = None;
            for _ in 0..10_000 {
                app.run_until_parked();
                if let Some(value) = futures::FutureExt::now_or_never(&mut task) {
                    entries = Some(value);
                    break;
                }
                std::thread::yield_now();
            }
            let entries = entries.expect("recent_documents completed");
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

        let mut cursor = CaptureCursor::new(trace);
        app.update(|cx| shell::open_recent_document(cx, id));
        app.run_until_parked();
        let (spans, events, diagnostics) = cursor.take(trace);

        assert_recent_open(trace, &spans, &events, "unavailable");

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

        let docs_root_str = docs_root.path().display().to_string();
        let base_str = base.display().to_string();
        trace.assert_absent(
            &[
                CANARY_ROOT,
                CANARY_PARENT,
                CANARY_UNAVAILABLE,
                docs_root_str.as_str(),
                base_str.as_str(),
            ],
            "logs leaked planted secret",
        );

        locker.execute_batch("ROLLBACK;").unwrap();
        drop(locker);

        let mut task = app.read(shell::recent_documents);
        let mut remaining = None;
        for _ in 0..10_000 {
            app.run_until_parked();
            if let Some(value) = futures::FutureExt::now_or_never(&mut task) {
                remaining = Some(value);
                break;
            }
            std::thread::yield_now();
        }
        let remaining = remaining.expect("recent_documents completed");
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
    });
}

#[gpui::test(iterations = 20)]
fn dialog_search_and_selection_never_log_query_name_or_path(cx: &mut TestAppContext) {
    const DIALOG_ROOT: &str = "canary-dialog-root-4e1f";
    const DIALOG_PARENT: &str = "canary-dialog-parent-8b2a";
    const DIALOG_FILE: &str = "BànQuét-canary-5d3c.note";
    const DIALOG_OTHER: &str = "canary-dialog-other-2f9a.note";
    const DIALOG_QUERY: &str = "BànQuét_4e1f";
    const DIALOG_NOMATCH_QUERY: &str = "BànQuét_nomatch_9a7d";

    cx.executor().allow_parking();
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let home = tempfile::tempdir().unwrap();
        let data_file = yard_paths::Paths::under(home.path()).data_file();
        let docs_root = tempfile::tempdir().unwrap();
        let base = docs_root.path().join(DIALOG_ROOT).join(DIALOG_PARENT);
        let doc_path = write_file(&base.join(DIALOG_FILE));
        let other_path = write_file(&base.join(DIALOG_OTHER));

        let mut app = cx.new_app();
        let notes = app.update(|cx| {
            init_shell_app(cx, data_file);
            let notes = Extension::new(cx, "notes").unwrap();
            notes.on_open_files(cx, &["note"], |_, _| {});
            shell::extensions_loaded(cx);
            shell::files_ready(cx);
            notes
        });
        let window = open_window(&mut app);

        app.update(|cx| {
            notes.record_recent_document(cx, doc_path.clone());
            notes.record_recent_document(cx, other_path.clone());
        });
        let mut task = app.read(shell::recent_documents);
        let mut entries = None;
        for _ in 0..10_000 {
            app.run_until_parked();
            if let Some(value) = futures::FutureExt::now_or_never(&mut task) {
                entries = Some(value);
                break;
            }
            std::thread::yield_now();
        }
        assert_eq!(entries.expect("recent_documents completed").len(), 2);

        window
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(shell::OpenRecent), cx);
            })
            .unwrap();
        app.run_until_parked();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        visual.simulate_accessibility_activation();
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        app.run_until_parked();

        // Filter with a query containing both accented name and folder fragment,
        // then with a non-matching query, then navigate and open.
        visual.simulate_input(DIALOG_QUERY);
        app.run_until_parked();
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });

        let select_all = if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        };
        visual.simulate_keystrokes(select_all);
        visual.simulate_keystrokes("backspace");
        visual.simulate_input(DIALOG_NOMATCH_QUERY);
        app.run_until_parked();
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });

        visual.simulate_keystrokes(select_all);
        visual.simulate_keystrokes("backspace");
        visual.simulate_input(DIALOG_QUERY);
        app.run_until_parked();
        visual.simulate_keystrokes("down");
        visual.simulate_keystrokes("up");
        visual.simulate_keystrokes("enter");
        app.run_until_parked();

        let trace_errors: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|event| event.level == Level::ERROR)
            .collect();
        assert!(
            trace_errors.is_empty(),
            "unexpected ERROR trace events during dialog search: {trace_errors:#?}"
        );
        let diag_errors: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.level == log::Level::Error)
            .collect();
        assert!(
            diag_errors.is_empty(),
            "unexpected ERROR diagnostic logs during dialog search: {diag_errors:#?}"
        );

        let lower_query = DIALOG_QUERY.to_lowercase();
        let folded_query = yard_i18n::search_key(DIALOG_QUERY);
        let lower_nomatch = DIALOG_NOMATCH_QUERY.to_lowercase();
        let folded_nomatch = yard_i18n::search_key(DIALOG_NOMATCH_QUERY);
        let docs_root_str = docs_root.path().display().to_string();
        let base_str = base.display().to_string();
        let doc_path_str = doc_path.display().to_string();
        let other_path_str = other_path.display().to_string();

        trace.assert_absent(
            &[
                DIALOG_QUERY,
                lower_query.as_str(),
                folded_query.as_str(),
                DIALOG_NOMATCH_QUERY,
                lower_nomatch.as_str(),
                folded_nomatch.as_str(),
                DIALOG_ROOT,
                DIALOG_PARENT,
                DIALOG_FILE,
                DIALOG_OTHER,
                docs_root_str.as_str(),
                base_str.as_str(),
                doc_path_str.as_str(),
                other_path_str.as_str(),
            ],
            "dialog logs leaked planted query, name, or path",
        );

        app.quit();
        app.run_until_parked();
    });
}
