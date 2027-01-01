//! Watch registration failure, terminal refusal, and recovery logging.
#[path = "support/file_watch.rs"]
#[allow(dead_code)]
mod support;

use gpui::TestAppContext;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc, sync::Arc, time::Duration};
use support::{
    FakeWatchBackend, ManualWatchClock, QUIET_WAIT, WAIT, assert_stays, present, wait_until,
};
use tracing::Level;
use yard_log_capture::{DiagnosticRecord, TraceGroup, TraceLine};
use yard_shell::{self as shell, Extension, FileWatchEvent, FileWatchRefusal, RawWatchEvent};

yard_log_capture::install_before_main!();

type Batches = Rc<RefCell<Vec<Vec<FileWatchEvent>>>>;
type CaptureSnapshot = (
    BTreeMap<u64, TraceGroup>,
    Vec<TraceLine>,
    Vec<DiagnosticRecord>,
);

fn snapshot(trace: &yard_log_capture::Trace) -> CaptureSnapshot {
    let spans = trace.groups().into_iter().map(|g| (g.id, g)).collect();
    let events = trace.lines();
    let diagnostics = trace
        .records()
        .into_iter()
        .filter(|r| r.target.starts_with("yard_shell"))
        .collect();
    (spans, events, diagnostics)
}

fn event_in_span(event: &TraceLine, target_id: u64, spans: &BTreeMap<u64, TraceGroup>) -> bool {
    let mut current = event.group;
    while let Some(span_id) = current {
        if span_id == target_id {
            return true;
        }
        current = spans.get(&span_id).and_then(|span| span.parent);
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

fn count_registration_warnings(events: &[TraceLine], diagnostics: &[DiagnosticRecord]) -> usize {
    let diag_warns = diagnostics
        .iter()
        .filter(|r| r.level == log::Level::Warn && r.message.contains("registration failed"))
        .count();
    let trace_warns = events
        .iter()
        .filter(|event| event.level == Level::WARN && event.message.contains("registration failed"))
        .count();
    diag_warns + trace_warns
}

fn assert_no_errors(events: &[TraceLine], diagnostics: &[DiagnosticRecord]) {
    assert!(
        !diagnostics.iter().any(|r| r.level == log::Level::Error),
        "unexpected ERROR diagnostic logs: {diagnostics:?}"
    );
    assert!(
        !events.iter().any(|event| event.level == Level::ERROR),
        "unexpected ERROR tracing events: {events:?}"
    );
}

#[gpui::test]
fn unwatchable_path_warns_once_and_recovers(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    let (root, file, notify_error, (spans, events, diagnostics)) =
        yard_log_capture::capture_logs_on_all_threads(|trace| {
            let mut app = cx.new_app();
            let (backend, clock, ext) = app.update(init_app);
            let root = std::env::temp_dir().join("yard-unwatchable-private-root");
            let file = root.join("private-document.note");
            let notify_error = "WatchStartFailed: private-document.note";
            backend.set_probe(&file, present(4, 1));
            backend.fail_watch_with_notify_error(
                &root,
                FileWatchRefusal::Unavailable,
                notify_error,
            );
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

            (root, file, notify_error, snapshot(trace))
        });
    let _ = root;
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
fn a_watch_that_cannot_run_ends_with_refused_not_rescan(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    let (file, notify_error, (spans, events, diagnostics)) =
        yard_log_capture::capture_logs_on_all_threads(|trace| {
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

            (file, notify_error, snapshot(trace))
        });
    let watch_span = spans
        .values()
        .find(|span| span.name == "file-watch")
        .expect("expected file-watch span");
    assert!(watch_span.entered, "file-watch span must be entered");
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
fn recovery_warns_once_and_leaks_no_path(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    let (file, notify_error, (spans, events, diagnostics)) =
        yard_log_capture::capture_logs_on_all_threads(|trace| {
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

            (file, notify_error, snapshot(trace))
        });
    let watch_span = spans
        .values()
        .find(|span| span.name == "file-watch")
        .expect("expected file-watch span");
    assert!(watch_span.entered, "file-watch span must be entered");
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
