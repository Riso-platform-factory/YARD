//! Every test in this binary shares `LOCK`, installs one process-wide diagnostic
//! logger, and runs under a scoped tracing subscriber so no thread can race on
//! tracing's callsite interest cache while testing every row of the
//! `c6-file-dialogs` contract table for both `choose_paths` and `choose_new_path`.

#[path = "support/printing_platform.rs"]
mod platform;

use gpui::PathPromptOptions;
use std::{
    collections::BTreeMap,
    fmt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use yard_shell::{Extension, FileDialogError};

const NO_PORTAL: &str =
    "Couldn't open file picker due to missing xdg-desktop-portal implementation.";
const DBUS_SERVICE_UNKNOWN: &str = "ZBus Error: org.freedesktop.DBus.Error.ServiceUnknown: The name org.freedesktop.portal.Desktop was not provided by any .service files";
const DBUS_NAME_HAS_NO_OWNER: &str = "ZBus Error: org.freedesktop.DBus.Error.NameHasNoOwner: Could not get owner of name 'org.freedesktop.portal.Desktop': no such name";
const DBUS_UNKNOWN_METHOD: &str =
    "ZBus Error: org.freedesktop.DBus.Error.UnknownMethod: No such method 'OpenFile'";
const DBUS_ACCESS_DENIED: &str =
    "ZBus Error: org.freedesktop.DBus.Error.AccessDenied: Rejected send message";
const CALLBACK_TARGET: &str = "file_dialogs_contract_callback";
const WARN_UNAVAILABLE: &str = "could not show file dialog: unavailable";
const ERROR_FAILED: &str = "could not show file dialog: failed";

static LOCK: Mutex<()> = Mutex::new(());
static DIAGNOSTICS: Mutex<Vec<(log::Level, String)>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            DIAGNOSTICS
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push((record.level(), record.args().to_string()));
        }
    }

    fn flush(&self) {}
}

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    level: tracing::Level,
    name: String,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    level: tracing::Level,
    target: String,
    span_stack: Vec<u64>,
    message: String,
    fields: BTreeMap<String, String>,
}

#[derive(Default)]
struct Captured {
    spans: BTreeMap<u64, SpanRecord>,
    entered: Vec<u64>,
    events: Vec<EventRecord>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

#[derive(Default)]
struct FieldMap(BTreeMap<String, String>);

impl tracing::field::Visit for FieldMap {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn fmt::Debug) {
        self.0.insert(
            field.name().to_string(),
            format!("{value:?}").trim_matches('"').to_string(),
        );
    }
}

impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = FieldMap::default();
        attributes.record(&mut fields);
        let mut captured = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let id = captured.spans.len() as u64 + 1;
        captured.spans.insert(
            id,
            SpanRecord {
                id,
                level: *attributes.metadata().level(),
                name: attributes.metadata().name().to_string(),
                fields: fields.0,
            },
        );
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, id: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = FieldMap::default();
        values.record(&mut fields);
        let mut captured = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(span) = captured.spans.get_mut(&id.into_u64()) {
            span.fields.extend(fields.0);
        }
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let target = event.metadata().target();
        if !(target.starts_with("yard_shell") || target == CALLBACK_TARGET)
            || *event.metadata().level() == tracing::Level::TRACE
        {
            return;
        }
        let mut fields = FieldMap::default();
        event.record(&mut fields);
        let message = fields.0.get("message").cloned().unwrap_or_default();
        let mut captured = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let span_stack = captured.entered.clone();
        captured.events.push(EventRecord {
            level: *event.metadata().level(),
            target: target.to_string(),
            span_stack,
            message,
            fields: fields.0,
        });
    }

    fn enter(&self, id: &tracing::span::Id) {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .entered
            .push(id.into_u64());
    }

    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(
            self.0
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .entered
                .pop(),
            Some(id.into_u64())
        );
    }
}

#[derive(Debug)]
struct WrappedError {
    label: &'static str,
    source: Box<dyn std::error::Error + Send + Sync>,
}

impl WrappedError {
    fn new(label: &'static str, source: impl std::error::Error + Send + Sync + 'static) -> Self {
        Self {
            label,
            source: Box::new(source),
        }
    }
}

impl fmt::Display for WrappedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label)
    }
}

impl std::error::Error for WrappedError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}

struct RunOutcome<T> {
    received: Vec<Result<Option<T>, FileDialogError>>,
    sync_inside_call: bool,
    ran_on_main_thread: bool,
    open_calls: usize,
    trace: Trace,
    diagnostics: Vec<(log::Level, String)>,
}

impl<T> RunOutcome<T> {
    fn file_dialog_span(&self) -> SpanRecord {
        let captured = self
            .trace
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let spans: Vec<SpanRecord> = captured
            .spans
            .values()
            .filter(|span| span.name == "file-dialog")
            .cloned()
            .collect();
        assert_eq!(spans.len(), 1, "expected one file-dialog span: {spans:#?}");
        assert_eq!(spans[0].level, tracing::Level::INFO);
        spans[0].clone()
    }

    fn events_in_file_dialog(&self, span_id: u64) -> Vec<EventRecord> {
        let captured = self
            .trace
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        assert!(captured.entered.is_empty(), "every span exited cleanly");
        captured
            .events
            .iter()
            .filter(|event| event.span_stack.contains(&span_id))
            .cloned()
            .collect()
    }

    fn assert_callback_contract(&self, expected_kind: &str) -> Vec<EventRecord> {
        assert!(
            !self.sync_inside_call,
            "callback must run later, not inside the call"
        );
        assert!(
            self.ran_on_main_thread,
            "callback must run on the main thread"
        );
        assert_eq!(self.received.len(), 1, "callback must run exactly once");
        let span = self.file_dialog_span();
        assert_eq!(
            span.fields.get("kind").map(String::as_str),
            Some(expected_kind)
        );
        let events = self.events_in_file_dialog(span.id);
        assert!(
            events.iter().any(|event| event.target == CALLBACK_TARGET),
            "callback must run inside the file-dialog group: {events:#?}"
        );
        events
    }

    fn assert_no_leaks(&self, needles: &[&str]) {
        let captured = self
            .trace
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for needle in needles {
            assert!(
                self.diagnostics
                    .iter()
                    .all(|(_, message)| !message.contains(needle)),
                "diagnostic log leaked {needle:?}: {:#?}",
                self.diagnostics
            );
            assert!(
                captured
                    .spans
                    .values()
                    .all(|span| span.fields.values().all(|value| !value.contains(needle))),
                "trace span leaked {needle:?}: {:#?}",
                captured.spans
            );
            assert!(
                captured.events.iter().all(|event| {
                    !event.message.contains(needle)
                        && event.fields.values().all(|value| !value.contains(needle))
                }),
                "trace event leaked {needle:?}: {:#?}",
                captured.events
            );
        }
    }

    fn assert_single_diagnostic(&self, level: log::Level, expected_message: &str) {
        let matching: Vec<_> = self
            .diagnostics
            .iter()
            .filter(|(lvl, msg)| *lvl == level && msg == expected_message)
            .collect();
        assert_eq!(
            matching.len(),
            1,
            "expected exactly one {level} {expected_message:?} diagnostic line, got: {:#?}",
            self.diagnostics
        );
        let unexpected: Vec<_> = self
            .diagnostics
            .iter()
            .filter(|(lvl, _)| matches!(lvl, log::Level::Warn | log::Level::Error))
            .collect();
        assert_eq!(
            unexpected.len(),
            1,
            "expected only one WARN/ERROR diagnostic line, got: {:#?}",
            self.diagnostics
        );
    }

    fn assert_no_warn_or_error_diagnostics(&self) {
        let unexpected: Vec<_> = self
            .diagnostics
            .iter()
            .filter(|(lvl, _)| matches!(lvl, log::Level::Warn | log::Level::Error))
            .collect();
        assert!(
            unexpected.is_empty(),
            "expected no WARN or ERROR diagnostic lines, got: {unexpected:#?}"
        );
    }
}

fn run_open_case(
    options: PathPromptOptions,
    setup: impl FnOnce(&platform::RealWorkerControl) + 'static,
) -> RunOutcome<Vec<PathBuf>> {
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clear();
    let trace = Trace::default();
    let received = Arc::new(Mutex::new(Vec::new()));
    let sync_inside_call = Arc::new(AtomicBool::new(false));
    let ran_on_main_thread = Arc::new(AtomicBool::new(false));
    let open_calls = Arc::new(Mutex::new(0usize));

    let received_cb = received.clone();
    let sync_cb = sync_inside_call.clone();
    let main_cb = ran_on_main_thread.clone();
    let calls_out = open_calls.clone();
    let in_call = Arc::new(AtomicBool::new(false));
    let in_call_cb = in_call.clone();

    tracing::subscriber::with_default(trace.clone(), || {
        platform::run_with_real_worker(move |cx, control| {
            let ext = Extension::new(cx, "tour").unwrap();
            let ui_thread = control.ui_thread();
            setup(&control);
            cx.spawn(async move |cx| {
                cx.update(|cx| {
                    let done_control = control.clone();
                    in_call.store(true, Ordering::SeqCst);
                    ext.choose_paths(options, cx, move |result, _| {
                        if in_call_cb.load(Ordering::SeqCst) {
                            sync_cb.store(true, Ordering::SeqCst);
                        }
                        if std::thread::current().id() == ui_thread {
                            main_cb.store(true, Ordering::SeqCst);
                        }
                        tracing::debug!(target: CALLBACK_TARGET, "open callback ran");
                        received_cb.lock().unwrap().push(result);
                        *calls_out.lock().unwrap() = done_control.open_dialog_calls();
                        done_control.finish();
                    });
                    in_call.store(false, Ordering::SeqCst);
                });
            })
            .detach();
        });
    });

    RunOutcome {
        received: received.lock().unwrap().clone(),
        sync_inside_call: sync_inside_call.load(Ordering::SeqCst),
        ran_on_main_thread: ran_on_main_thread.load(Ordering::SeqCst),
        open_calls: *open_calls.lock().unwrap(),
        trace,
        diagnostics: DIAGNOSTICS.lock().unwrap().clone(),
    }
}

fn run_save_case(
    directory: &'static str,
    suggested_name: Option<&'static str>,
    setup: impl FnOnce(&platform::RealWorkerControl) + 'static,
) -> RunOutcome<PathBuf> {
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clear();
    let trace = Trace::default();
    let received = Arc::new(Mutex::new(Vec::new()));
    let sync_inside_call = Arc::new(AtomicBool::new(false));
    let ran_on_main_thread = Arc::new(AtomicBool::new(false));

    let received_cb = received.clone();
    let sync_cb = sync_inside_call.clone();
    let main_cb = ran_on_main_thread.clone();
    let in_call = Arc::new(AtomicBool::new(false));
    let in_call_cb = in_call.clone();

    tracing::subscriber::with_default(trace.clone(), || {
        platform::run_with_real_worker(move |cx, control| {
            let ext = Extension::new(cx, "tour").unwrap();
            let ui_thread = control.ui_thread();
            setup(&control);
            cx.spawn(async move |cx| {
                cx.update(|cx| {
                    let done_control = control.clone();
                    in_call.store(true, Ordering::SeqCst);
                    ext.choose_new_path(
                        Path::new(directory),
                        suggested_name,
                        cx,
                        move |result, _| {
                            if in_call_cb.load(Ordering::SeqCst) {
                                sync_cb.store(true, Ordering::SeqCst);
                            }
                            if std::thread::current().id() == ui_thread {
                                main_cb.store(true, Ordering::SeqCst);
                            }
                            tracing::debug!(target: CALLBACK_TARGET, "save callback ran");
                            received_cb.lock().unwrap().push(result);
                            done_control.finish();
                        },
                    );
                    in_call.store(false, Ordering::SeqCst);
                });
            })
            .detach();
        });
    });

    RunOutcome {
        received: received.lock().unwrap().clone(),
        sync_inside_call: sync_inside_call.load(Ordering::SeqCst),
        ran_on_main_thread: ran_on_main_thread.load(Ordering::SeqCst),
        open_calls: 0,
        trace,
        diagnostics: DIAGNOSTICS.lock().unwrap().clone(),
    }
}

fn file_options() -> PathPromptOptions {
    PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: None,
    }
}

fn assert_trace_line_once(events: &[EventRecord], level: tracing::Level, substring: &str) {
    let matches: Vec<_> = events
        .iter()
        .filter(|event| {
            event.target.starts_with("yard_shell")
                && event.level == level
                && event.message.contains(substring)
        })
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "expected one {level} line containing {substring:?} in {events:#?}"
    );
}

#[test]
fn choose_paths_chosen_and_empty_follow_contract() {
    let _guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let chosen = PathBuf::from("/tmp/yard-private-open-chosen/secret.txt");
    let answer = chosen.clone();
    let outcome = run_open_case(file_options(), move |control| {
        control.push_open_dialog_result(Ok(Some(vec![answer])));
    });
    let events = outcome.assert_callback_contract("open");
    assert_eq!(outcome.received, vec![Ok(Some(vec![chosen]))]);
    assert_trace_line_once(&events, tracing::Level::DEBUG, "chosen");
    outcome.assert_no_warn_or_error_diagnostics();
    outcome.assert_no_leaks(&["yard-private-open-chosen", "secret.txt"]);

    let empty = run_open_case(file_options(), |control| {
        control.push_open_dialog_result(Ok(Some(Vec::new())));
    });
    let events = empty.assert_callback_contract("open");
    assert_eq!(empty.received, vec![Ok(Some(Vec::new()))]);
    assert_trace_line_once(&events, tracing::Level::DEBUG, "chosen");
    empty.assert_no_warn_or_error_diagnostics();
}

#[test]
fn choose_paths_cancelled_follows_contract() {
    let _guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let outcome = run_open_case(file_options(), |control| {
        control.push_open_dialog_result(Ok(None));
    });
    let events = outcome.assert_callback_contract("open");
    assert_eq!(outcome.received, vec![Ok(None)]);
    assert_trace_line_once(&events, tracing::Level::INFO, "cancelled");
    outcome.assert_no_warn_or_error_diagnostics();
}

#[test]
fn choose_paths_no_answer_follows_contract() {
    let _guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let outcome = run_open_case(file_options(), |control| {
        control.drop_next_open_dialog();
    });
    let events = outcome.assert_callback_contract("open");
    assert_eq!(outcome.received, vec![Ok(None)]);
    assert_trace_line_once(&events, tracing::Level::INFO, "no answer");
    outcome.assert_no_warn_or_error_diagnostics();
}

#[test]
fn choose_paths_portal_unavailable_direct_and_wrapped_return_unavailable() {
    let _guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let direct = run_open_case(file_options(), |control| {
        control.push_open_dialog_result(Err(std::io::Error::other(NO_PORTAL).into()));
    });
    direct.assert_callback_contract("open");
    direct.assert_single_diagnostic(log::Level::Warn, WARN_UNAVAILABLE);
    direct.assert_no_leaks(&["Couldn't open file picker"]);
    assert_eq!(direct.received, vec![Err(FileDialogError::Unavailable)]);

    let wrapped = run_open_case(file_options(), |control| {
        let error = WrappedError::new(
            "outer-wrap /tmp/yard-private-open-wrap/doc.txt",
            WrappedError::new("middle-wrap", std::io::Error::other(NO_PORTAL)),
        );
        control.push_open_dialog_result(Err(error.into()));
    });
    wrapped.assert_callback_contract("open");
    wrapped.assert_single_diagnostic(log::Level::Warn, WARN_UNAVAILABLE);
    wrapped.assert_no_leaks(&[
        "outer-wrap",
        "middle-wrap",
        "yard-private-open-wrap",
        "doc.txt",
        "Couldn't open file picker",
    ]);
    assert_eq!(wrapped.received, vec![Err(FileDialogError::Unavailable)]);
}

#[test]
fn choose_paths_resemblance_and_other_errors_return_failed() {
    let _guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    for near_miss in [
        "Prefix: Couldn't open file picker due to missing xdg-desktop-portal implementation.",
        "Couldn't open file picker due to missing xdg-desktop-portal implementation",
        "Couldn't open file picker due to missing xdg-desktop-portal implementation. extra",
    ] {
        let outcome = run_open_case(file_options(), move |control| {
            control.push_open_dialog_result(Err(std::io::Error::other(near_miss).into()));
        });
        outcome.assert_callback_contract("open");
        outcome.assert_single_diagnostic(log::Level::Error, ERROR_FAILED);
        outcome.assert_no_leaks(&[near_miss, "Couldn't open file picker"]);
        assert_eq!(
            outcome.received,
            vec![Err(FileDialogError::Failed)],
            "near-miss portal text must be Failed: {near_miss:?}"
        );
    }

    let other = run_open_case(file_options(), |control| {
        control.push_open_dialog_result(Err(std::io::Error::other(
            "raw-open-err-17: /tmp/yard-private-open-17/private.txt",
        )
        .into()));
    });
    other.assert_callback_contract("open");
    other.assert_single_diagnostic(log::Level::Error, ERROR_FAILED);
    other.assert_no_leaks(&["raw-open-err-17", "yard-private-open-17", "private.txt"]);
    assert_eq!(other.received, vec![Err(FileDialogError::Failed)]);
}

#[test]
fn choose_paths_refused_returns_failed_without_showing_dialog() {
    let _guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let options = PathPromptOptions {
        files: false,
        directories: false,
        multiple: false,
        prompt: None,
    };
    let outcome = run_open_case(options, |_| {});
    let events = outcome.assert_callback_contract("open");
    assert_eq!(outcome.open_calls, 0, "refused call must not open a dialog");
    assert_trace_line_once(&events, tracing::Level::INFO, "refused");
    assert!(
        !events.iter().any(|event| event.message.contains("shown")),
        "refused call must not log shown: {events:#?}"
    );
    outcome.assert_no_warn_or_error_diagnostics();
    assert_eq!(outcome.received, vec![Err(FileDialogError::Failed)]);
}

#[test]
fn choose_new_path_chosen_cancelled_and_no_answer_follow_contract() {
    let _guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let chosen = PathBuf::from("/tmp/yard-private-save-chosen/report.pdf");
    let answer = chosen.clone();
    let outcome = run_save_case(
        "/tmp/yard-private-save-chosen",
        Some("report.pdf"),
        move |control| {
            control.push_save_dialog_result(Ok(Some(answer)));
        },
    );
    let events = outcome.assert_callback_contract("save");
    assert_eq!(outcome.received, vec![Ok(Some(chosen))]);
    assert_trace_line_once(&events, tracing::Level::DEBUG, "chosen");
    outcome.assert_no_warn_or_error_diagnostics();
    outcome.assert_no_leaks(&["yard-private-save-chosen", "report.pdf"]);

    let cancelled = run_save_case("/tmp/yard-private-save-cancel", None, |control| {
        control.push_save_dialog_result(Ok(None));
    });
    let events = cancelled.assert_callback_contract("save");
    assert_eq!(cancelled.received, vec![Ok(None)]);
    assert_trace_line_once(&events, tracing::Level::INFO, "cancelled");
    cancelled.assert_no_warn_or_error_diagnostics();
    cancelled.assert_no_leaks(&["yard-private-save-cancel"]);

    let no_answer = run_save_case("/tmp/yard-private-save-drop", None, |control| {
        control.drop_next_save_dialog();
    });
    let events = no_answer.assert_callback_contract("save");
    assert_eq!(no_answer.received, vec![Ok(None)]);
    assert_trace_line_once(&events, tracing::Level::INFO, "no answer");
    no_answer.assert_no_warn_or_error_diagnostics();
    no_answer.assert_no_leaks(&["yard-private-save-drop"]);
}

#[test]
fn choose_new_path_portal_unavailable_direct_and_wrapped_return_unavailable() {
    let _guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let direct = run_save_case("/tmp/yard-private-save-portal", Some("a.txt"), |control| {
        control.push_save_dialog_result(Err(std::io::Error::other(NO_PORTAL).into()));
    });
    direct.assert_callback_contract("save");
    direct.assert_single_diagnostic(log::Level::Warn, WARN_UNAVAILABLE);
    direct.assert_no_leaks(&[
        "yard-private-save-portal",
        "a.txt",
        "Couldn't open file picker",
    ]);
    assert_eq!(direct.received, vec![Err(FileDialogError::Unavailable)]);

    let wrapped = run_save_case("/tmp/yard-private-save-wrap", Some("b.txt"), |control| {
        let error = WrappedError::new(
            "save-outer-wrap /tmp/yard-private-save-wrap/b.txt",
            WrappedError::new("save-middle-wrap", std::io::Error::other(NO_PORTAL)),
        );
        control.push_save_dialog_result(Err(error.into()));
    });
    wrapped.assert_callback_contract("save");
    wrapped.assert_single_diagnostic(log::Level::Warn, WARN_UNAVAILABLE);
    wrapped.assert_no_leaks(&[
        "save-outer-wrap",
        "save-middle-wrap",
        "yard-private-save-wrap",
        "b.txt",
        "Couldn't open file picker",
    ]);
    assert_eq!(wrapped.received, vec![Err(FileDialogError::Unavailable)]);
}

#[test]
fn choose_new_path_resemblance_and_other_errors_return_failed() {
    let _guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    for near_miss in [
        "Prefix: Couldn't open file picker due to missing xdg-desktop-portal implementation.",
        "Couldn't open file picker due to missing xdg-desktop-portal implementation",
        "Couldn't open file picker due to missing xdg-desktop-portal implementation. extra",
    ] {
        let outcome = run_save_case(
            "/tmp/yard-private-save-near",
            Some("n.txt"),
            move |control| {
                control.push_save_dialog_result(Err(std::io::Error::other(near_miss).into()));
            },
        );
        outcome.assert_callback_contract("save");
        outcome.assert_single_diagnostic(log::Level::Error, ERROR_FAILED);
        outcome.assert_no_leaks(&[near_miss, "yard-private-save-near", "n.txt"]);
        assert_eq!(
            outcome.received,
            vec![Err(FileDialogError::Failed)],
            "near-miss portal text must be Failed: {near_miss:?}"
        );
    }

    let other = run_save_case("/tmp/yard-private-save-19", Some("secret.txt"), |control| {
        control.push_save_dialog_result(Err(std::io::Error::other(
            "raw-save-err-19: /tmp/yard-private-save-19/secret.txt",
        )
        .into()));
    });
    other.assert_callback_contract("save");
    other.assert_single_diagnostic(log::Level::Error, ERROR_FAILED);
    other.assert_no_leaks(&["raw-save-err-19", "yard-private-save-19", "secret.txt"]);
    assert_eq!(other.received, vec![Err(FileDialogError::Failed)]);
}

#[test]
fn choose_paths_dbus_missing_portal_errors_direct_and_wrapped_return_unavailable() {
    let _guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    for (name, text) in [
        ("service-unknown", DBUS_SERVICE_UNKNOWN),
        ("name-has-no-owner", DBUS_NAME_HAS_NO_OWNER),
    ] {
        let direct = run_open_case(file_options(), move |control| {
            control.push_open_dialog_result(Err(std::io::Error::other(text).into()));
        });
        direct.assert_callback_contract("open");
        direct.assert_single_diagnostic(log::Level::Warn, WARN_UNAVAILABLE);
        direct.assert_no_leaks(&[text, "org.freedesktop.DBus.Error", "ZBus Error"]);
        assert_eq!(
            direct.received,
            vec![Err(FileDialogError::Unavailable)],
            "direct open D-Bus error ({name}) must be Unavailable"
        );

        let wrapped = run_open_case(file_options(), move |control| {
            let error = WrappedError::new(
                "open-dbus-outer /tmp/yard-private-open-dbus/doc.txt",
                WrappedError::new("open-dbus-middle", std::io::Error::other(text)),
            );
            control.push_open_dialog_result(Err(error.into()));
        });
        wrapped.assert_callback_contract("open");
        wrapped.assert_single_diagnostic(log::Level::Warn, WARN_UNAVAILABLE);
        wrapped.assert_no_leaks(&[
            "open-dbus-outer",
            "open-dbus-middle",
            "yard-private-open-dbus",
            "doc.txt",
            text,
            "org.freedesktop.DBus.Error",
            "ZBus Error",
        ]);
        assert_eq!(
            wrapped.received,
            vec![Err(FileDialogError::Unavailable)],
            "wrapped open D-Bus error ({name}) must be Unavailable"
        );
    }
}

#[test]
fn choose_paths_other_dbus_errors_return_failed() {
    let _guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    for (name, text) in [
        ("unknown-method", DBUS_UNKNOWN_METHOD),
        ("access-denied", DBUS_ACCESS_DENIED),
    ] {
        let outcome = run_open_case(file_options(), move |control| {
            control.push_open_dialog_result(Err(std::io::Error::other(text).into()));
        });
        outcome.assert_callback_contract("open");
        outcome.assert_single_diagnostic(log::Level::Error, ERROR_FAILED);
        outcome.assert_no_leaks(&[text, "org.freedesktop.DBus.Error", "ZBus Error"]);
        assert_eq!(
            outcome.received,
            vec![Err(FileDialogError::Failed)],
            "other open D-Bus error ({name}) must be Failed"
        );
    }
}

#[test]
fn choose_new_path_dbus_missing_portal_errors_direct_and_wrapped_return_unavailable() {
    let _guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    for (name, text) in [
        ("service-unknown", DBUS_SERVICE_UNKNOWN),
        ("name-has-no-owner", DBUS_NAME_HAS_NO_OWNER),
    ] {
        let direct = run_save_case(
            "/tmp/yard-private-save-dbus",
            Some("a.txt"),
            move |control| {
                control.push_save_dialog_result(Err(std::io::Error::other(text).into()));
            },
        );
        direct.assert_callback_contract("save");
        direct.assert_single_diagnostic(log::Level::Warn, WARN_UNAVAILABLE);
        direct.assert_no_leaks(&[
            "yard-private-save-dbus",
            "a.txt",
            text,
            "org.freedesktop.DBus.Error",
            "ZBus Error",
        ]);
        assert_eq!(
            direct.received,
            vec![Err(FileDialogError::Unavailable)],
            "direct save D-Bus error ({name}) must be Unavailable"
        );

        let wrapped = run_save_case(
            "/tmp/yard-private-save-dbus-wrap",
            Some("b.txt"),
            move |control| {
                let error = WrappedError::new(
                    "save-dbus-outer /tmp/yard-private-save-dbus-wrap/b.txt",
                    WrappedError::new("save-dbus-middle", std::io::Error::other(text)),
                );
                control.push_save_dialog_result(Err(error.into()));
            },
        );
        wrapped.assert_callback_contract("save");
        wrapped.assert_single_diagnostic(log::Level::Warn, WARN_UNAVAILABLE);
        wrapped.assert_no_leaks(&[
            "save-dbus-outer",
            "save-dbus-middle",
            "yard-private-save-dbus-wrap",
            "b.txt",
            text,
            "org.freedesktop.DBus.Error",
            "ZBus Error",
        ]);
        assert_eq!(
            wrapped.received,
            vec![Err(FileDialogError::Unavailable)],
            "wrapped save D-Bus error ({name}) must be Unavailable"
        );
    }
}

#[test]
fn choose_new_path_other_dbus_errors_return_failed() {
    let _guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    for (name, text) in [
        ("unknown-method", DBUS_UNKNOWN_METHOD),
        ("access-denied", DBUS_ACCESS_DENIED),
    ] {
        let outcome = run_save_case(
            "/tmp/yard-private-save-dbus-other",
            Some("c.txt"),
            move |control| {
                control.push_save_dialog_result(Err(std::io::Error::other(text).into()));
            },
        );
        outcome.assert_callback_contract("save");
        outcome.assert_single_diagnostic(log::Level::Error, ERROR_FAILED);
        outcome.assert_no_leaks(&[
            "yard-private-save-dbus-other",
            "c.txt",
            text,
            "org.freedesktop.DBus.Error",
            "ZBus Error",
        ]);
        assert_eq!(
            outcome.received,
            vec![Err(FileDialogError::Failed)],
            "other save D-Bus error ({name}) must be Failed"
        );
    }
}
