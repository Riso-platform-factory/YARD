//! Lifecycle trace, diagnostic log, and privacy tests for `documents` (#70) part B:
//! - `document-close-check{documents}` (`Level::INFO`) surrounds the live check
//!   (opened before the prompt is answered, with no terminal outcome until the close or quit
//!   commits or is vetoed) and ends with a `Level::DEBUG` line carrying `answer`
//!   (`"save-all"`, `"discard-all"`, `"cancel"`) and `outcome` (`"saved"`, `"discarded"`,
//!   `"cancelled"`, `"kept-open"`), finalized exactly once per check.
//! - Discard All followed by a refusing extension guard or by Cancel on a later window during
//!   Quit finalizes `document-close-check` as `outcome = "kept-open"` (never `"discarded"`),
//!   and a retry that closes or commits Quit ends `outcome = "discarded"`.
//! - `document-save` (`Level::INFO`, nested under `document-close-check`) surrounds each live
//!   save requested by Save All and ends with a `Level::DEBUG` line carrying `result`
//!   (`"saved"`, `"failed"`, `"cancelled"`). A failed save emits one fixed-reason diagnostic
//!   `WARN` forwarded as one lifecycle `WARN` inside `document-save`, with no `ERROR` and no
//!   document title.
//! - No `document-close-check` or `document-save` span opens when closing a window with no
//!   dirty documents.
//! - No planted document title, path, or path component appears in any trace group, trace
//!   line, diagnostic log record, or `Debug` output of `TrackedDocument`.
//! - Dedicated binary run 20 iterations (`#[gpui::test(iterations = 20)]`), serialized under
//!   one shared capture lock.

use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, App, Task, TestAppContext, VisualTestContext, WindowHandle, WindowOptions, px,
    size,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fmt,
    rc::Rc,
    sync::{
        Mutex, Once,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, ThreadId},
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_shell::{
    CloseDecision, Extension, Quit, SaveResult, Shell, TrackedDocument, bind_default_keys,
    dispatch_action, handle_quit, new_shell,
};

const SAVE_ALL: &str = "Save All";
const DISCARD_ALL: &str = "Discard All";
const CANCEL: &str = "Cancel";
const FAILED_SAVE_WARNING: &str = "document save failed: save-failed";
const DIAGNOSTIC_BRIDGE: &str = "diagnostic_bridge";

const CANARY_TITLE_A: &str = "CANARY_UNSAVED_ALPHA_9f3a.note";
const CANARY_USER: &str = "canary-private-user-7c21";
const CANARY_FOLDER: &str = "canary-secret-folder-4e8b";
const CANARY_FILE_B: &str = "CANARY_UNSAVED_BETA_1d5c.md";
const CANARY_PATH_TITLE_B: &str =
    "/Users/canary-private-user-7c21/canary-secret-folder-4e8b/CANARY_UNSAVED_BETA_1d5c.md";
const CANARY_RENAMED: &str = "CANARY_SAVE_AS_RENAMED_6a0e.txt";
const CANARY_DISCARD: &str = "CANARY_DISCARD_DOC_2b7f.note";
const CANARY_QUIT_A: &str = "CANARY_QUIT_DISCARD_A_5c9d.md";
const CANARY_QUIT_B: &str = "CANARY_QUIT_CANCEL_B_8e1a.md";

#[derive(Clone, Debug)]
struct TraceGroup {
    id: u64,
    parent: Option<u64>,
    name: String,
    level: Level,
    target: String,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct TraceLine {
    group: Option<u64>,
    level: Level,
    target: String,
    message: String,
    fields: BTreeMap<String, String>,
    forwarded: bool,
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    level: log::Level,
    target: String,
    message: String,
}

#[derive(Default)]
struct Recorded {
    owner: Option<ThreadId>,
    groups: Vec<TraceGroup>,
    lines: Vec<TraceLine>,
    diagnostics: Vec<DiagnosticRecord>,
}

impl Recorded {
    fn owns_current_thread(&self) -> bool {
        self.owner == Some(thread::current().id())
    }

    fn group_index(&self, id: u64) -> Option<usize> {
        self.groups.binary_search_by_key(&id, |group| group.id).ok()
    }
}

struct Trace;

impl Trace {
    fn groups(&self) -> Vec<TraceGroup> {
        let guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .as_ref()
            .map(|recorded| recorded.groups.clone())
            .unwrap_or_default()
    }

    fn lines(&self) -> Vec<TraceLine> {
        let guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .as_ref()
            .map(|recorded| recorded.lines.clone())
            .unwrap_or_default()
    }

    fn records(&self) -> Vec<DiagnosticRecord> {
        let guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .as_ref()
            .map(|recorded| recorded.diagnostics.clone())
            .unwrap_or_default()
    }

    fn lines_in(&self, group: &TraceGroup) -> Vec<TraceLine> {
        self.lines()
            .into_iter()
            .filter(|line| line.group == Some(group.id))
            .collect()
    }

    fn assert_no_errors(&self) {
        let trace_errors: Vec<_> = self
            .lines()
            .into_iter()
            .filter(|line| line.level == Level::ERROR)
            .collect();
        let diag_errors: Vec<_> = self
            .records()
            .into_iter()
            .filter(|record| record.level == log::Level::Error)
            .collect();
        assert!(
            trace_errors.is_empty() && diag_errors.is_empty(),
            "unexpected errors: trace={trace_errors:#?}, diagnostics={diag_errors:#?}"
        );
    }
}

static INIT_LOGGING: Once = Once::new();
static CAPTURE_LOCK: Mutex<()> = Mutex::new(());
static ACTIVE: AtomicBool = AtomicBool::new(false);
static NEXT_GROUP_ID: AtomicU64 = AtomicU64::new(1);
static CAPTURED: Mutex<Option<Recorded>> = Mutex::new(None);

thread_local! {
    static ENTERED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

#[derive(Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.record_str(field, &format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }
}

struct TracingBridge;

impl Subscriber for TracingBridge {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        ACTIVE.load(Ordering::Acquire)
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let id = NEXT_GROUP_ID.fetch_add(1, Ordering::Relaxed);
        if !ACTIVE.load(Ordering::Acquire) {
            return Id::from_u64(id);
        }
        let metadata = attributes.metadata();
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(recorded) = guard
            .as_mut()
            .filter(|recorded| recorded.owns_current_thread())
        {
            let parent = if let Some(explicit) = attributes.parent() {
                let raw = explicit.into_u64();
                recorded.group_index(raw).map(|_| raw)
            } else if attributes.is_contextual() {
                ENTERED.with(|stack| stack.borrow().last().copied())
            } else {
                None
            };
            recorded.groups.push(TraceGroup {
                id,
                parent,
                name: metadata.name().to_owned(),
                level: *metadata.level(),
                target: metadata.target().to_owned(),
                fields: fields.0,
            });
        }
        Id::from_u64(id)
    }

    fn record(&self, span: &Id, values: &Record<'_>) {
        if !ACTIVE.load(Ordering::Acquire) {
            return;
        }
        let mut fields = Fields::default();
        values.record(&mut fields);
        let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(recorded) = guard
            .as_mut()
            .filter(|recorded| recorded.owns_current_thread())
            && let Some(index) = recorded.group_index(span.into_u64())
        {
            recorded.groups[index].fields.extend(fields.0);
        }
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        if !ACTIVE.load(Ordering::Acquire) {
            return;
        }
        let metadata = event.metadata();
        let mut fields = Fields::default();
        event.record(&mut fields);
        let message = fields.0.remove("message").unwrap_or_default();
        let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(recorded) = guard
            .as_mut()
            .filter(|recorded| recorded.owns_current_thread())
        {
            let group = if let Some(explicit) = event.parent() {
                let raw = explicit.into_u64();
                recorded.group_index(raw).map(|_| raw)
            } else if event.is_contextual() {
                ENTERED.with(|stack| stack.borrow().last().copied())
            } else {
                None
            };
            recorded.lines.push(TraceLine {
                group,
                level: *metadata.level(),
                target: metadata.target().to_owned(),
                message,
                fields: fields.0,
                forwarded: metadata.target() == DIAGNOSTIC_BRIDGE,
            });
        }
    }

    fn enter(&self, span: &Id) {
        if !ACTIVE.load(Ordering::Acquire) {
            return;
        }
        let raw = span.into_u64();
        let known = {
            let guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
            guard.as_ref().is_some_and(|recorded| {
                recorded.owns_current_thread() && recorded.group_index(raw).is_some()
            })
        };
        if known {
            ENTERED.with(|stack| stack.borrow_mut().push(raw));
        }
    }

    fn exit(&self, span: &Id) {
        let raw = span.into_u64();
        ENTERED.with(|stack| {
            let mut stack = stack.borrow_mut();
            if let Some(pos) = stack.iter().rposition(|&id| id == raw) {
                stack.remove(pos);
            }
        });
    }
}

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&BridgingDiagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct BridgingDiagnostics;

impl log::Log for BridgingDiagnostics {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        ACTIVE.load(Ordering::Acquire)
    }

    fn log(&self, record: &log::Record<'_>) {
        if !ACTIVE.load(Ordering::Acquire) {
            return;
        }
        let message = record.args().to_string();
        let captured = {
            let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(recorded) = guard
                .as_mut()
                .filter(|recorded| recorded.owns_current_thread())
            {
                recorded.diagnostics.push(DiagnosticRecord {
                    level: record.level(),
                    target: record.target().to_owned(),
                    message: message.clone(),
                });
                true
            } else {
                false
            }
        };
        if !captured {
            return;
        }
        // Mirrors `yard_log::diagnostic_log::Logger::write`, which forwards each
        // diagnostic record into the active lifecycle trace via `tracing_log::format_trace`.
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

struct CaptureScope;

impl Drop for CaptureScope {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release);
        ENTERED.with(|stack| stack.borrow_mut().clear());
        *CAPTURED.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

fn capture_with_forwarding<R>(f: impl FnOnce(&Trace) -> R) -> R {
    INIT_LOGGING.call_once(|| {
        tracing::subscriber::set_global_default(TracingBridge).unwrap();
        tracing::callsite::rebuild_interest_cache();
    });
    let _lock = CAPTURE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ENTERED.with(|stack| stack.borrow_mut().clear());
    *CAPTURED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Recorded {
        owner: Some(thread::current().id()),
        ..Recorded::default()
    });
    ACTIVE.store(true, Ordering::Release);
    let _scope = CaptureScope;
    f(&Trace)
}

fn setup(cx: &TestAppContext) -> (Extension, Extension) {
    cx.update(|app| {
        yard_settings::init(app);
        yard_i18n::init(app);
        yard_i18n::set_system_locale_for_tests(app, Some("en"));
        yard_ui::init(app);
        bind_default_keys(app);
        handle_quit(app);
        (
            Extension::new(app, "alpha").unwrap(),
            Extension::new(app, "beta").unwrap(),
        )
    })
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let window = {
        let __yard_open = cx.update(|app| app.open_window(WindowOptions::default(), new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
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

fn activate(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
}

fn request_close(window: WindowHandle<Shell>, cx: &TestAppContext) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert!(!visual.simulate_close());
    visual.run_until_parked();
}

fn dispatch_quit(cx: &TestAppContext) {
    cx.update(|app| dispatch_action(app, &Quit));
    cx.run_until_parked();
}

fn answer_prompt(cx: &TestAppContext, label: &str) {
    cx.simulate_prompt_answer(label);
    cx.run_until_parked();
}

fn track_doc(
    ext: &Extension,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    title: &'static str,
    save: impl Fn(&mut gpui::Window, &mut App) -> Task<SaveResult> + 'static,
) -> TrackedDocument {
    let ext = ext.clone();
    AnyWindowHandle::from(window)
        .update(cx, move |_, window, app| {
            ext.track_document(window, app, title, save)
        })
        .unwrap()
}

fn checks(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "document-close-check")
        .collect()
}

fn saves(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "document-save")
        .collect()
}

fn is_descendant(groups: &[TraceGroup], child_id: u64, ancestor_id: u64) -> bool {
    let mut current = groups
        .iter()
        .find(|group| group.id == child_id)
        .and_then(|group| group.parent);
    while let Some(parent_id) = current {
        if parent_id == ancestor_id {
            return true;
        }
        current = groups
            .iter()
            .find(|group| group.id == parent_id)
            .and_then(|group| group.parent);
    }
    false
}

fn assert_check_finished(
    trace: &Trace,
    group: &TraceGroup,
    documents: &str,
    answer: &str,
    outcome: &str,
) {
    assert_eq!(group.level, Level::INFO, "{group:#?}");
    assert!(
        group.target.starts_with("yard_shell"),
        "document-close-check must originate from yard_shell: {group:#?}"
    );
    assert_eq!(
        group.fields.get("documents").map(String::as_str),
        Some(documents),
        "{group:#?}"
    );
    assert!(
        !group.fields.contains_key("answer"),
        "answer belongs on the terminal debug line, not the span: {group:#?}"
    );
    let lines = trace.lines_in(group);
    let terminal = lines
        .last()
        .expect("document-close-check must end with a debug outcome line");
    assert_eq!(terminal.level, Level::DEBUG, "{terminal:#?}");
    assert_eq!(
        terminal.fields.get("answer").map(String::as_str),
        Some(answer),
        "{terminal:#?}"
    );
    assert_eq!(
        terminal.fields.get("outcome").map(String::as_str),
        Some(outcome),
        "{lines:#?}"
    );
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.fields.contains_key("outcome"))
            .count(),
        1,
        "document-close-check must emit exactly one terminal outcome: {lines:#?}"
    );
}

fn save_result(trace: &Trace, group: &TraceGroup) -> Option<String> {
    trace
        .lines_in(group)
        .into_iter()
        .rfind(|line| line.level == Level::DEBUG && line.fields.contains_key("result"))
        .and_then(|line| line.fields.get("result").cloned())
}

fn assert_no_canary_leaks(trace: &Trace) {
    let rendered = format!(
        "{:?}\n{:?}\n{:?}",
        trace.groups(),
        trace.lines(),
        trace.records()
    );
    for secret in [
        CANARY_TITLE_A,
        CANARY_USER,
        CANARY_FOLDER,
        CANARY_FILE_B,
        CANARY_PATH_TITLE_B,
        CANARY_RENAMED,
        CANARY_DISCARD,
        CANARY_QUIT_A,
        CANARY_QUIT_B,
    ] {
        assert!(
            !rendered.contains(secret),
            "logs leaked planted title/path {secret:?}:\n{rendered}"
        );
    }
}

#[gpui::test(iterations = 20)]
fn unsaved_documents_close_check_save_logging_and_privacy(cx: &mut TestAppContext) {
    capture_with_forwarding(|trace| {
        let (alpha, beta) = setup(cx);
        let clean_win = open_window(cx);
        let win_main = open_window(cx);
        let win_discard = open_window(cx);

        let pending_a: Rc<RefCell<Option<oneshot::Sender<SaveResult>>>> =
            Rc::new(RefCell::new(None));
        let pending_b: Rc<RefCell<Option<oneshot::Sender<SaveResult>>>> =
            Rc::new(RefCell::new(None));
        let pending_a_cb = pending_a.clone();
        let pending_b_cb = pending_b.clone();

        let doc_clean = track_doc(&alpha, clean_win, cx, CANARY_TITLE_A, |_, _| {
            Task::ready(SaveResult::Saved)
        });
        let doc_a = track_doc(&alpha, win_main, cx, CANARY_TITLE_A, move |_, cx| {
            let (tx, rx) = oneshot::channel();
            *pending_a_cb.borrow_mut() = Some(tx);
            cx.spawn(async move |_| rx.await.unwrap_or(SaveResult::Failed))
        });
        let doc_b = track_doc(&beta, win_main, cx, CANARY_PATH_TITLE_B, move |_, cx| {
            let (tx, rx) = oneshot::channel();
            *pending_b_cb.borrow_mut() = Some(tx);
            cx.spawn(async move |_| rx.await.unwrap_or(SaveResult::Failed))
        });
        let doc_discard = track_doc(&alpha, win_discard, cx, CANARY_DISCARD, |_, _| {
            Task::ready(SaveResult::Saved)
        });

        // Redacted Debug on TrackedDocument must never reveal titles or paths.
        let debug_repr = format!("{doc_clean:?} {doc_a:?} {doc_b:?} {doc_discard:?}");
        for secret in [
            CANARY_TITLE_A,
            CANARY_USER,
            CANARY_FOLDER,
            CANARY_FILE_B,
            CANARY_PATH_TITLE_B,
            CANARY_DISCARD,
        ] {
            assert!(
                !debug_repr.contains(secret),
                "TrackedDocument Debug leaked {secret:?}: {debug_repr}"
            );
        }

        // 0. Closing a window with only a clean document opens no documents check or save spans.
        request_close(clean_win, cx);
        assert!(checks(trace).is_empty(), "{:#?}", checks(trace));
        assert!(saves(trace).is_empty(), "{:#?}", saves(trace));

        cx.update(|app| {
            let _ = doc_a.set_dirty(app);
            let _ = doc_b.set_dirty(app);
            let _ = doc_discard.set_dirty(app);
        });
        cx.run_until_parked();

        // 1. Cancel: group opens before answer with documents=2 and no outcome yet, then ends cancelled.
        request_close(win_main, cx);
        assert!(cx.has_pending_prompt());
        let running = checks(trace);
        assert_eq!(running.len(), 1, "{running:#?}");
        assert_eq!(running[0].level, Level::INFO);
        assert_eq!(
            running[0].fields.get("documents").map(String::as_str),
            Some("2")
        );
        assert!(
            trace
                .lines_in(&running[0])
                .iter()
                .all(|line| !line.fields.contains_key("outcome")),
            "document-close-check must not log an outcome before the prompt is answered"
        );

        answer_prompt(cx, CANCEL);
        let ended = checks(trace);
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0].id, running[0].id);
        assert_check_finished(trace, &ended[0], "2", "cancel", "cancelled");
        assert!(saves(trace).is_empty());

        // 2. Save All with partial failure: doc_a Saved, doc_b Failed -> outcome=kept-open.
        request_close(win_main, cx);
        answer_prompt(cx, SAVE_ALL);

        let all_checks = checks(trace);
        assert_eq!(all_checks.len(), 2, "{all_checks:#?}");
        let check2_id = all_checks[1].id;
        assert!(
            trace
                .lines_in(&all_checks[1])
                .iter()
                .all(|line| !line.fields.contains_key("outcome")),
            "document-close-check must stay open while saves are pending"
        );
        let in_flight_saves = saves(trace);
        assert!(
            !in_flight_saves.is_empty(),
            "document-save must open while the save task runs"
        );
        assert!(
            in_flight_saves
                .iter()
                .all(|save| save.level == Level::INFO && save_result(trace, save).is_none()),
            "pending document-save must not log a terminal result yet: {in_flight_saves:#?}"
        );

        // Complete whichever save(s) started first (compatible with sequential or concurrent saves).
        if let Some(tx_a) = pending_a.borrow_mut().take() {
            tx_a.send(SaveResult::Saved).unwrap();
            cx.run_until_parked();
        }
        if let Some(tx_b) = pending_b.borrow_mut().take() {
            let mid_saves = saves(trace);
            assert!(
                mid_saves
                    .iter()
                    .any(|save| save_result(trace, save).is_none()),
                "second save must still be open without a result while pending"
            );
            tx_b.send(SaveResult::Failed).unwrap();
            cx.run_until_parked();
        }
        if let Some(tx_a) = pending_a.borrow_mut().take() {
            tx_a.send(SaveResult::Saved).unwrap();
            cx.run_until_parked();
        }

        let check2 = &checks(trace)[1];
        assert_check_finished(trace, check2, "2", "save-all", "kept-open");
        let saves_after_2 = saves(trace);
        assert_eq!(saves_after_2.len(), 2, "{saves_after_2:#?}");
        let all_groups = trace.groups();
        for save in &saves_after_2 {
            assert_eq!(save.level, Level::INFO);
            assert!(
                is_descendant(&all_groups, save.id, check2_id),
                "document-save must run inside document-close-check: {all_groups:#?}"
            );
        }
        let mut results: Vec<_> = saves_after_2
            .iter()
            .map(|save| {
                save_result(trace, save)
                    .expect("finished document-save must log a debug result line")
            })
            .collect();
        results.sort();
        assert_eq!(results, vec!["failed", "saved"]);

        // Failed save must emit exactly one fixed-text diagnostic WARN and one forwarded
        // lifecycle WARN inside the failed `document-save` span (no title, no ERROR).
        let failed_save = saves_after_2
            .iter()
            .find(|save| save_result(trace, save).as_deref() == Some("failed"))
            .expect("expected a failed document-save span");
        let diag_warns: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.level == log::Level::Warn)
            .collect();
        assert_eq!(
            diag_warns.len(),
            1,
            "failed save must emit exactly one diagnostic WARN: {diag_warns:#?}"
        );
        assert_eq!(
            diag_warns[0].message, FAILED_SAVE_WARNING,
            "diagnostic WARN must carry the fixed save-failed text: {diag_warns:#?}"
        );
        assert!(
            diag_warns[0].target.starts_with("yard_shell"),
            "diagnostic WARN must originate from yard_shell: {diag_warns:#?}"
        );

        let failed_save_warns: Vec<_> = trace
            .lines_in(failed_save)
            .into_iter()
            .filter(|line| line.level == Level::WARN)
            .collect();
        assert_eq!(
            failed_save_warns.len(),
            1,
            "failed document-save must contain exactly one lifecycle WARN: {failed_save_warns:#?}"
        );
        assert!(
            failed_save_warns[0].forwarded && failed_save_warns[0].target == DIAGNOSTIC_BRIDGE,
            "lifecycle WARN must be forwarded from the diagnostic log (not a second tracing::warn!): {failed_save_warns:#?}"
        );
        assert_eq!(
            failed_save_warns[0].message, FAILED_SAVE_WARNING,
            "forwarded lifecycle WARN must match the fixed diagnostic text: {failed_save_warns:#?}"
        );
        let all_trace_warns: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.level == Level::WARN)
            .collect();
        assert_eq!(
            all_trace_warns.len(),
            1,
            "failed save must produce only the single forwarded lifecycle WARN: {all_trace_warns:#?}"
        );

        // 3. Save All where the remaining dirty doc_b returns SaveResult::Cancelled -> kept-open.
        request_close(win_main, cx);
        answer_prompt(cx, SAVE_ALL);
        pending_b
            .borrow_mut()
            .take()
            .unwrap()
            .send(SaveResult::Cancelled)
            .unwrap();
        cx.run_until_parked();

        let check3 = &checks(trace)[2];
        assert_check_finished(trace, check3, "1", "save-all", "kept-open");
        let save3 = saves(trace).pop().unwrap();
        assert!(is_descendant(&trace.groups(), save3.id, check3.id));
        assert_eq!(save_result(trace, &save3).as_deref(), Some("cancelled"));

        // 4. Save All where doc_b is edited & renamed during save -> save="saved", outcome="kept-open".
        request_close(win_main, cx);
        answer_prompt(cx, SAVE_ALL);
        cx.update(|app| {
            doc_b.set_title(app, CANARY_RENAMED);
            let _ = doc_b.set_dirty(app);
        });
        cx.run_until_parked();
        pending_b
            .borrow_mut()
            .take()
            .unwrap()
            .send(SaveResult::Saved)
            .unwrap();
        cx.run_until_parked();

        let check4 = &checks(trace)[3];
        assert_check_finished(trace, check4, "1", "save-all", "kept-open");
        let save4 = saves(trace).pop().unwrap();
        assert!(is_descendant(&trace.groups(), save4.id, check4.id));
        assert_eq!(save_result(trace, &save4).as_deref(), Some("saved"));

        // 5. Save All succeeding cleanly -> save="saved", outcome="saved", window closes.
        request_close(win_main, cx);
        answer_prompt(cx, SAVE_ALL);
        // GPUI's test platform retains the active window after removal unless it is blurred.
        VisualTestContext::from_window(win_main.into(), cx).deactivate_window();
        pending_b
            .borrow_mut()
            .take()
            .unwrap()
            .send(SaveResult::Saved)
            .unwrap();
        cx.run_until_parked();

        let check5 = &checks(trace)[4];
        assert_check_finished(trace, check5, "1", "save-all", "saved");
        let save5 = saves(trace).pop().unwrap();
        assert!(is_descendant(&trace.groups(), save5.id, check5.id));
        assert_eq!(save_result(trace, &save5).as_deref(), Some("saved"));

        // 6. Discard All on win_discard -> answer="discard-all", outcome="discarded", no save span.
        let saves_before_discard = saves(trace).len();
        request_close(win_discard, cx);
        answer_prompt(cx, DISCARD_ALL);

        let check6 = &checks(trace)[5];
        assert_check_finished(trace, check6, "1", "discard-all", "discarded");
        assert_eq!(saves(trace).len(), saves_before_discard);

        // Still exactly one diagnostic WARN and one forwarded lifecycle WARN across the full run.
        assert_eq!(
            trace
                .records()
                .iter()
                .filter(|record| record.level == log::Level::Warn)
                .count(),
            1
        );
        assert_eq!(
            trace
                .lines()
                .iter()
                .filter(|line| line.level == Level::WARN)
                .count(),
            1
        );

        // No ERROR anywhere in lifecycle trace or diagnostic logs.
        trace.assert_no_errors();

        // Privacy: no planted title, path, folder, or filename anywhere in trace or diagnostic logs.
        assert_no_canary_leaks(trace);
    });
}

#[gpui::test(iterations = 20)]
fn discard_all_finalizes_kept_open_on_veto_and_discarded_on_commit_retry(cx: &mut TestAppContext) {
    capture_with_forwarding(|trace| {
        let (alpha, beta) = setup(cx);
        let refuse_close = Rc::new(Cell::new(true));
        let refuse_cb = refuse_close.clone();
        cx.update(|app| {
            beta.on_close_request(app, move |_, _, _| {
                if refuse_cb.get() {
                    CloseDecision::Cancel
                } else {
                    CloseDecision::Allow
                }
            });
        });

        let win_close = open_window(cx);
        let win_quit_a = open_window(cx);
        let win_quit_b = open_window(cx);

        let doc_close = track_doc(&alpha, win_close, cx, CANARY_DISCARD, |_, _| {
            panic!("Discard All must not invoke save");
        });
        let doc_quit_a = track_doc(&alpha, win_quit_a, cx, CANARY_QUIT_A, |_, _| {
            panic!("Discard All must not invoke save");
        });
        let doc_quit_b = track_doc(&beta, win_quit_b, cx, CANARY_QUIT_B, |_, _| {
            panic!("Discard All must not invoke save");
        });
        cx.update(|app| {
            let _ = doc_close.set_dirty(app);
            let _ = doc_quit_a.set_dirty(app);
            let _ = doc_quit_b.set_dirty(app);
        });
        cx.run_until_parked();

        // A. CloseWindow: Discard All followed by a refusing extension guard -> outcome="kept-open".
        request_close(win_close, cx);
        answer_prompt(cx, DISCARD_ALL);

        assert_eq!(cx.read(|app| app.windows().len()), 3);
        assert!(cx.read(|app| doc_close.is_dirty(app)));
        let after_refused_close = checks(trace);
        assert_eq!(after_refused_close.len(), 1, "{after_refused_close:#?}");
        assert_check_finished(
            trace,
            &after_refused_close[0],
            "1",
            "discard-all",
            "kept-open",
        );

        // Retry CloseWindow with the guard allowing -> outcome="discarded", window closes.
        refuse_close.set(false);
        request_close(win_close, cx);
        VisualTestContext::from_window(win_close.into(), cx).deactivate_window();
        answer_prompt(cx, DISCARD_ALL);

        assert_eq!(cx.read(|app| app.windows().len()), 2);
        let after_closed = checks(trace);
        assert_eq!(after_closed.len(), 2, "{after_closed:#?}");
        // Earlier refused check remains finalized exactly once as kept-open.
        assert_check_finished(trace, &after_closed[0], "1", "discard-all", "kept-open");
        assert_check_finished(trace, &after_closed[1], "1", "discard-all", "discarded");

        // B. Multi-window Quit: Discard All on win_quit_a, then Cancel on win_quit_b ->
        // win_quit_a must NOT finalize as discarded while win_quit_b is pending, and must
        // finalize as kept-open when win_quit_b cancels Quit.
        activate(win_quit_a, cx);
        dispatch_quit(cx);
        assert!(cx.has_pending_prompt());
        answer_prompt(cx, DISCARD_ALL);

        // Prompt is now pending on win_quit_b; win_quit_a's check must still have no outcome.
        assert!(cx.has_pending_prompt());
        let mid_quit_checks = checks(trace);
        assert_eq!(mid_quit_checks.len(), 4, "{mid_quit_checks:#?}");
        assert!(
            trace
                .lines_in(&mid_quit_checks[2])
                .iter()
                .all(|line| !line.fields.contains_key("outcome")),
            "Discard All during Quit must wait for commit/veto before logging outcome: {:#?}",
            trace.lines_in(&mid_quit_checks[2])
        );
        assert!(
            trace
                .lines_in(&mid_quit_checks[3])
                .iter()
                .all(|line| !line.fields.contains_key("outcome")),
            "pending second window check must have no outcome yet"
        );

        answer_prompt(cx, CANCEL);
        assert!(!cx.has_pending_prompt());
        assert!(cx.read(|app| doc_quit_a.is_dirty(app)));
        assert!(cx.read(|app| doc_quit_b.is_dirty(app)));

        let after_cancelled_quit = checks(trace);
        assert_eq!(after_cancelled_quit.len(), 4, "{after_cancelled_quit:#?}");
        assert_check_finished(
            trace,
            &after_cancelled_quit[2],
            "1",
            "discard-all",
            "kept-open",
        );
        assert_check_finished(trace, &after_cancelled_quit[3], "1", "cancel", "cancelled");

        // Retry Quit with Discard All on both windows -> commits and finalizes both as discarded.
        activate(win_quit_a, cx);
        dispatch_quit(cx);
        answer_prompt(cx, DISCARD_ALL);

        let mid_retry_checks = checks(trace);
        assert_eq!(mid_retry_checks.len(), 6, "{mid_retry_checks:#?}");
        assert!(
            trace
                .lines_in(&mid_retry_checks[4])
                .iter()
                .all(|line| !line.fields.contains_key("outcome")),
            "retry Discard All must not finalize before Quit commits"
        );

        answer_prompt(cx, DISCARD_ALL);
        assert!(!cx.has_pending_prompt());

        let final_checks = checks(trace);
        assert_eq!(final_checks.len(), 6, "{final_checks:#?}");
        assert_check_finished(trace, &final_checks[0], "1", "discard-all", "kept-open");
        assert_check_finished(trace, &final_checks[1], "1", "discard-all", "discarded");
        assert_check_finished(trace, &final_checks[2], "1", "discard-all", "kept-open");
        assert_check_finished(trace, &final_checks[3], "1", "cancel", "cancelled");
        assert_check_finished(trace, &final_checks[4], "1", "discard-all", "discarded");
        assert_check_finished(trace, &final_checks[5], "1", "discard-all", "discarded");
        assert!(saves(trace).is_empty());

        trace.assert_no_errors();
        assert_no_canary_leaks(trace);
    });
}
