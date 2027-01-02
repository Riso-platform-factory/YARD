//! Worker-thread lifecycle trace and diagnostic log tests for `websocket` (#69) part D:
//! - closing window A ends only A's `websocket-connection` and `sse-stream` spans with
//!   `DEBUG` `result = cancelled` while window B's and the application's stay open;
//! - cancelling a background job ends its WebSocket and SSE spans with `result = cancelled`;
//! - standing connections let `yard_shell::Quit` commit without a `job-quit-check`;
//! - committed quit (`app.quit()`) ends every active connection and every SSE stream waiting to
//!   reconnect with `DEBUG` `result = cancelled`, with zero `ERROR` records (including no
//!   `"Timed out waiting for app_will_quit"`);
//! - proxy settings reload with credentials logs sanitized `WARN` on failure with no leaked
//!   credentials;
//! - no planted URL path, query, header, auth token, proxy credential, message payload, close
//!   reason, SSE id, event name, or event data appears in any span, event, or log line.
//!
//! Installs a process-wide `tracing` subscriber and `log` logger so Tokio worker threads are
//! captured; alone in its binary, designed to be run 20 times in a row.

#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;

use futures::{
    channel::oneshot,
    future::{Either, select},
};
use gpui::{AnyWindowHandle, TestAppContext, WindowHandle};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    sync::{
        Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use support::{
    CountingRefusingProxy, SsePushServer, SseReconnectWaitServer, WAIT, WsEchoServer, with_timeout,
};
use yard_shell::{
    Extension, JobResult, JobSpec, Quit, Shell, install_background_jobs_status,
    yard_http::{
        EventStreamError, EventStreamOptions, HttpClient, NetworkSettings, WebSocketError,
        WebSocketMessage, WebSocketOptions,
    },
};

const SECRET_WS_PATH: &str = "secret-lifetime-ws-path-01";
const SECRET_SSE_PATH: &str = "secret-lifetime-sse-path-02";
const SECRET_QUERY: &str = "tok=secret-lifetime-query-03";
const SECRET_AUTH: &str = "secret-lifetime-auth-04";
const SECRET_HDR_NAME: &str = "x-secret-lifetime-hdr";
const SECRET_HDR_VAL: &str = "secret-lifetime-hdr-val-05";
const SECRET_PROXY_USER: &str = "secret-lifetime-proxy-user-06";
const SECRET_PROXY_PASS: &str = "secret-lifetime-proxy-pass-07";
const SECRET_WS_TEXT: &str = "secret-lifetime-ws-text-08";
const SECRET_WS_CLOSE_REASON: &str = "secret-lifetime-close-reason-09";
const SECRET_SSE_ID: &str = "secret-lifetime-sse-id-10";
const SECRET_SSE_EVENT: &str = "secret-lifetime-sse-event-11";
const SECRET_SSE_DATA: &str = "secret-lifetime-sse-data-12";
const SECRET_HYPER_TRACE: &str = "secret-lifetime-hyper-trace-13";
const SECRET_HYPER_LOG: &str = "secret-lifetime-hyper-log-14";
const SECRET_HYPER_INFO: &str = "secret-lifetime-hyper-info-15";
const SECRET_VERIFIER: &str = "secret-lifetime-verifier-16";

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    name: &'static str,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    span_id: Option<u64>,
    level: tracing::Level,
    target: String,
    message: String,
    fields: BTreeMap<String, String>,
    bridged: bool,
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    level: log::Level,
    target: String,
    message: String,
}

struct Captured {
    spans: BTreeMap<u64, SpanRecord>,
    ignored_spans: BTreeSet<u64>,
    http_stack_spans: BTreeSet<u64>,
    closed_spans: BTreeSet<u64>,
    events: Vec<EventRecord>,
    diagnostics: Vec<DiagnosticRecord>,
    all_lines: Vec<String>,
}

static NEXT_SPAN_ID: AtomicU64 = AtomicU64::new(1);

static CAPTURED: (Mutex<Captured>, Condvar) = (
    Mutex::new(Captured {
        spans: BTreeMap::new(),
        ignored_spans: BTreeSet::new(),
        http_stack_spans: BTreeSet::new(),
        closed_spans: BTreeSet::new(),
        events: Vec::new(),
        diagnostics: Vec::new(),
        all_lines: Vec::new(),
    }),
    Condvar::new(),
);

thread_local! {
    static ENTERED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

#[derive(Default)]
struct FieldMap(BTreeMap<String, String>);

impl tracing::field::Visit for FieldMap {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let rendered = format!("{value:?}").trim_matches('"').to_owned();
        self.0.insert(field.name().to_owned(), rendered);
    }
}

struct WorkerTrace;

// Match the production yard_log filter when recording without its logger.
fn is_http_stack(target: &str) -> bool {
    matches!(
        target.split("::").next().unwrap_or_default(),
        "reqwest"
            | "zed_reqwest"
            | "hyper"
            | "hyper_util"
            | "hyper_rustls"
            | "h2"
            | "rustls"
            | "tungstenite"
            | "tokio_tungstenite"
    )
}

fn is_tls_verifier(target: &str) -> bool {
    matches!(
        target.split("::").next().unwrap_or_default(),
        "rustls_platform_verifier" | "rustls_native_certs"
    )
}

fn http_stack_message(error: bool) -> &'static str {
    if error {
        "HTTP stack error"
    } else {
        "HTTP stack warning"
    }
}

fn map_log_level(level: log::Level) -> tracing::Level {
    match level {
        log::Level::Error => tracing::Level::ERROR,
        log::Level::Warn => tracing::Level::WARN,
        log::Level::Info => tracing::Level::INFO,
        log::Level::Debug => tracing::Level::DEBUG,
        log::Level::Trace => tracing::Level::TRACE,
    }
}

impl tracing::Subscriber for WorkerTrace {
    fn register_callsite(
        &self,
        metadata: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        if self.enabled(metadata) {
            tracing::subscriber::Interest::always()
        } else {
            tracing::subscriber::Interest::never()
        }
    }

    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        !is_tls_verifier(metadata.target())
            && (*metadata.level() <= tracing::Level::WARN || !is_http_stack(metadata.target()))
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let id = NEXT_SPAN_ID.fetch_add(1, Ordering::Relaxed);
        let meta = attributes.metadata();
        let target = meta.target();
        let level = *meta.level();
        let http_stack = is_http_stack(target);
        if is_tls_verifier(target) || (http_stack && level > tracing::Level::WARN) {
            let mut captured = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
            captured.ignored_spans.insert(id);
            return tracing::span::Id::from_u64(id);
        }
        let (name, fields) = if http_stack {
            // Mirrors `LifecycleLayer::on_new_span`: suppress raw HTTP-stack span fields.
            (
                http_stack_message(level == tracing::Level::ERROR),
                BTreeMap::new(),
            )
        } else {
            let mut fields = FieldMap::default();
            attributes.record(&mut fields);
            (meta.name(), fields.0)
        };
        let line = format!("SPAN {target} {name} {fields:?}");
        let mut captured = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
        if http_stack {
            captured.http_stack_spans.insert(id);
        }
        captured.spans.insert(id, SpanRecord { id, name, fields });
        captured.all_lines.push(line);
        CAPTURED.1.notify_all();
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, id: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let raw_id = id.into_u64();
        let mut captured = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
        if captured.ignored_spans.contains(&raw_id) || captured.http_stack_spans.contains(&raw_id) {
            return;
        }
        let mut fields = FieldMap::default();
        values.record(&mut fields);
        captured
            .all_lines
            .push(format!("RECORD {raw_id} {:?}", fields.0));
        if let Some(span) = captured.spans.get_mut(&raw_id) {
            span.fields.extend(fields.0);
        }
        CAPTURED.1.notify_all();
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let meta = event.metadata();
        let target = meta.target();
        let level = *meta.level();
        if is_tls_verifier(target) {
            return;
        }
        let http_stack = is_http_stack(target);
        if http_stack && level > tracing::Level::WARN {
            return;
        }
        let span_id = event.parent().map(|id| id.into_u64()).or_else(|| {
            if event.is_contextual() {
                ENTERED.with(|stack| stack.borrow().last().copied())
            } else {
                None
            }
        });
        let (message, fields, extra_diag) = if http_stack {
            // Mirrors `LifecycleLayer::on_event`: replace message, suppress fields, and emit
            // one sanitized diagnostic record for direct HTTP-stack tracing WARN/ERROR events.
            let error = level == tracing::Level::ERROR;
            let fixed = http_stack_message(error).to_owned();
            let diag_level = if error {
                log::Level::Error
            } else {
                log::Level::Warn
            };
            (
                fixed.clone(),
                BTreeMap::new(),
                Some(DiagnosticRecord {
                    level: diag_level,
                    target: target.to_owned(),
                    message: fixed,
                }),
            )
        } else {
            let mut fields = FieldMap::default();
            event.record(&mut fields);
            let message = fields.0.remove("message").unwrap_or_default();
            (message, fields.0, None)
        };
        let line = format!("EVENT {level:?} {target} {message} {fields:?}");
        let mut captured = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(diag) = extra_diag {
            captured.all_lines.push(format!(
                "LOG {:?} {} {}",
                diag.level, diag.target, diag.message
            ));
            captured.diagnostics.push(diag);
        }
        captured.events.push(EventRecord {
            span_id,
            level,
            target: target.to_owned(),
            message,
            fields,
            bridged: false,
        });
        captured.all_lines.push(line);
        CAPTURED.1.notify_all();
    }

    fn enter(&self, span: &tracing::span::Id) {
        ENTERED.with(|stack| stack.borrow_mut().push(span.into_u64()));
    }

    fn exit(&self, span: &tracing::span::Id) {
        ENTERED.with(|stack| {
            let mut stack = stack.borrow_mut();
            if let Some(pos) = stack.iter().rposition(|&id| id == span.into_u64()) {
                stack.remove(pos);
            }
        });
    }

    fn try_close(&self, id: tracing::span::Id) -> bool {
        let raw_id = id.into_u64();
        let mut captured = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
        if !captured.ignored_spans.contains(&raw_id) {
            captured.closed_spans.insert(raw_id);
            CAPTURED.1.notify_all();
        }
        true
    }
}

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&WorkerDiagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct WorkerDiagnostics;

impl log::Log for WorkerDiagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        !is_tls_verifier(metadata.target())
            && (metadata.level() <= log::Level::Warn || !is_http_stack(metadata.target()))
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let message = if is_http_stack(record.target()) {
            http_stack_message(record.level() == log::Level::Error).to_owned()
        } else {
            record.args().to_string()
        };
        let span_id = ENTERED.with(|stack| stack.borrow().last().copied());
        let trace_level = map_log_level(record.level());
        let log_line = format!("LOG {:?} {} {message}", record.level(), record.target());
        let trace_line = format!("EVENT {:?} {} {message} {{}}", trace_level, record.target());
        let mut captured = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
        captured.diagnostics.push(DiagnosticRecord {
            level: record.level(),
            target: record.target().to_owned(),
            message: message.clone(),
        });
        // Mirrors `yard_log::diagnostic_log::Logger::write` bridging `log` records into tracing.
        captured.events.push(EventRecord {
            span_id,
            level: trace_level,
            target: record.target().to_owned(),
            message,
            fields: BTreeMap::new(),
            bridged: true,
        });
        captured.all_lines.push(log_line);
        captured.all_lines.push(trace_line);
        CAPTURED.1.notify_all();
    }

    fn flush(&self) {}
}

fn wait_for_closed_spans(name: &str, caller: &str, expected: usize, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    let mut guard = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let count = guard
            .spans
            .values()
            .filter(|span| {
                span.name == name
                    && span.fields.get("caller").map(String::as_str) == Some(caller)
                    && guard.closed_spans.contains(&span.id)
            })
            .count();
        if count >= expected {
            return;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for {expected} closed {name} span(s) for caller={caller}; saw {count}"
        );
        let (next, _) = CAPTURED.1.wait_timeout(guard, remaining).unwrap();
        guard = next;
    }
}

fn closed_span_results(name: &str, caller: &str) -> Vec<String> {
    let guard = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
    let mut results = Vec::new();
    for span in guard.spans.values() {
        if span.name != name
            || span.fields.get("caller").map(String::as_str) != Some(caller)
            || !guard.closed_spans.contains(&span.id)
        {
            continue;
        }
        assert_eq!(
            span.fields.get("host").map(String::as_str),
            Some("127.0.0.1"),
            "unexpected host on {span:?}"
        );
        let terminal = guard
            .events
            .iter()
            .rev()
            .find(|event| {
                event.span_id == Some(span.id)
                    && event.level == tracing::Level::DEBUG
                    && event.fields.contains_key("result")
            })
            .unwrap_or_else(|| {
                panic!("missing terminal DEBUG result line in closed {name} span {span:?}")
            });
        results.push(terminal.fields["result"].clone());
    }
    results
}

fn count_closed_spans(name: &str, caller: &str) -> usize {
    let guard = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .spans
        .values()
        .filter(|span| {
            span.name == name
                && span.fields.get("caller").map(String::as_str) == Some(caller)
                && guard.closed_spans.contains(&span.id)
        })
        .count()
}

fn open_window(cx: &TestAppContext) -> WindowHandle<Shell> {
    let window = {
        let __yard_open =
            cx.update(|app| app.open_window(Default::default(), yard_shell::new_shell));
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
    cx.run_until_parked();
    window
}

#[gpui::test]
async fn lifetime_logging_records_results_and_redacts_secrets(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    tracing::subscriber::set_global_default(WorkerTrace).unwrap();

    let ws_server = WsEchoServer::start();
    let sse_server = SsePushServer::start();
    let reconnect_server = SseReconnectWaitServer::start(SECRET_SSE_ID, SECRET_SSE_DATA);
    let proxy = CountingRefusingProxy::start();

    let dir = tempfile::tempdir().unwrap();
    let settings_path = dir.path().join("settings.json");
    fs::write(&settings_path, r#"{"network": {"proxy": null}}"#).unwrap();

    // 0a. Capture parity check: verify this capture mirrors production `yard_log` sanitization
    //     of direct HTTP-stack `tracing` warnings and its `log`-to-`tracing` bridge.
    {
        let span = tracing::info_span!("capture-parity-probe");
        let _entered = span.enter();
        tracing::warn!(
            target: "hyper::proto::h1",
            raw_field = SECRET_HYPER_TRACE,
            "raw hyper trace {SECRET_HYPER_TRACE}"
        );
        tracing::info!(
            target: "hyper::proto::h1",
            secret = SECRET_HYPER_INFO,
            "ignored hyper info {SECRET_HYPER_INFO}"
        );
        log::warn!(
            target: "hyper::client::pool",
            "raw hyper log {SECRET_HYPER_LOG}"
        );
        log::warn!(
            target: "rustls_platform_verifier::verify",
            "ignored verifier {SECRET_VERIFIER}"
        );
    }
    {
        let guard = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
        let probe_span = guard
            .spans
            .values()
            .find(|s| s.name == "capture-parity-probe")
            .expect("parity probe span");
        let hyper_trace_events: Vec<_> = guard
            .events
            .iter()
            .filter(|e| e.target == "hyper::proto::h1")
            .collect();
        assert_eq!(hyper_trace_events.len(), 1, "{hyper_trace_events:#?}");
        assert_eq!(hyper_trace_events[0].level, tracing::Level::WARN);
        assert_eq!(hyper_trace_events[0].message, "HTTP stack warning");
        assert!(hyper_trace_events[0].fields.is_empty());
        assert_eq!(hyper_trace_events[0].span_id, Some(probe_span.id));

        let hyper_trace_diags: Vec<_> = guard
            .diagnostics
            .iter()
            .filter(|d| d.target == "hyper::proto::h1")
            .collect();
        assert_eq!(hyper_trace_diags.len(), 1, "{hyper_trace_diags:#?}");
        assert_eq!(hyper_trace_diags[0].level, log::Level::Warn);
        assert_eq!(hyper_trace_diags[0].message, "HTTP stack warning");

        let hyper_log_diags: Vec<_> = guard
            .diagnostics
            .iter()
            .filter(|d| d.target == "hyper::client::pool")
            .collect();
        assert_eq!(hyper_log_diags.len(), 1, "{hyper_log_diags:#?}");
        assert_eq!(hyper_log_diags[0].message, "HTTP stack warning");

        let hyper_log_bridged: Vec<_> = guard
            .events
            .iter()
            .filter(|e| e.target == "hyper::client::pool" && e.bridged)
            .collect();
        assert_eq!(hyper_log_bridged.len(), 1, "{hyper_log_bridged:#?}");
        assert_eq!(hyper_log_bridged[0].level, tracing::Level::WARN);
        assert_eq!(hyper_log_bridged[0].message, "HTTP stack warning");
        assert_eq!(hyper_log_bridged[0].span_id, Some(probe_span.id));

        assert!(
            guard
                .diagnostics
                .iter()
                .all(|d| !d.target.starts_with("rustls_platform_verifier")),
            "TLS verifier logs must be dropped"
        );
    }

    // 0b. Without `install_http_streams`, `http_client_for_window` installs nothing and each
    //     open is refused as `Unavailable` with one diagnostic WARN and one bridged trace WARN.
    {
        let mut uninstalled_app = cx.new_app();
        let ext_uninstalled = uninstalled_app.update(|cx| {
            yard_settings::init(cx);
            yard_i18n::init(cx);
            yard_ui::init(cx);
            let shared =
                HttpClient::new("WsUninstalledLog/1.0", &NetworkSettings::default()).unwrap();
            yard_shell::set_http_client(cx, shared);
            Extension::new(cx, "uninstalled-owner").unwrap()
        });
        let win = open_window(&uninstalled_app);
        let http_win = win
            .update(&mut uninstalled_app, |_, window, cx| {
                ext_uninstalled.http_client_for_window(window, cx)
            })
            .unwrap();

        let diag_before_ws = CAPTURED
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .diagnostics
            .len();
        assert_eq!(
            with_timeout(
                http_win.connect_websocket(
                    WebSocketOptions::new(ws_server.ws_url("/uninstalled"))
                        .loopback(ws_server.cap()),
                ),
                WAIT,
            )
            .await
            .unwrap()
            .err(),
            Some(WebSocketError::Unavailable)
        );
        wait_for_closed_spans("websocket-connection", "uninstalled-owner", 1, WAIT);
        assert_eq!(
            closed_span_results("websocket-connection", "uninstalled-owner"),
            ["refused"]
        );
        {
            let guard = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
            let ws_span = guard
                .spans
                .values()
                .find(|s| {
                    s.name == "websocket-connection"
                        && s.fields.get("caller").map(String::as_str) == Some("uninstalled-owner")
                })
                .unwrap();
            let ws_warns: Vec<_> = guard.diagnostics[diag_before_ws..]
                .iter()
                .filter(|d| d.level == log::Level::Warn)
                .collect();
            assert_eq!(
                ws_warns.len(),
                1,
                "uninstalled WS open must emit exactly one diagnostic WARN: {ws_warns:#?}"
            );
            assert_eq!(ws_warns[0].message, "HTTP client unavailable");
            let ws_bridged: Vec<_> = guard
                .events
                .iter()
                .filter(|e| {
                    e.span_id == Some(ws_span.id) && e.level == tracing::Level::WARN && e.bridged
                })
                .collect();
            assert_eq!(
                ws_bridged.len(),
                1,
                "expected one bridged trace WARN: {ws_bridged:#?}"
            );
        }

        let diag_before_sse = CAPTURED
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .diagnostics
            .len();
        assert_eq!(
            with_timeout(
                http_win.open_event_stream(
                    EventStreamOptions::new(sse_server.http_url("/uninstalled"))
                        .loopback(sse_server.cap()),
                ),
                WAIT,
            )
            .await
            .unwrap()
            .err(),
            Some(EventStreamError::Unavailable)
        );
        wait_for_closed_spans("sse-stream", "uninstalled-owner", 1, WAIT);
        assert_eq!(
            closed_span_results("sse-stream", "uninstalled-owner"),
            ["refused"]
        );
        {
            let guard = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
            let sse_span = guard
                .spans
                .values()
                .find(|s| {
                    s.name == "sse-stream"
                        && s.fields.get("caller").map(String::as_str) == Some("uninstalled-owner")
                })
                .unwrap();
            let sse_warns: Vec<_> = guard.diagnostics[diag_before_sse..]
                .iter()
                .filter(|d| d.level == log::Level::Warn)
                .collect();
            assert_eq!(
                sse_warns.len(),
                1,
                "uninstalled SSE open must emit exactly one diagnostic WARN: {sse_warns:#?}"
            );
            assert_eq!(sse_warns[0].message, "HTTP client unavailable");
            let sse_bridged: Vec<_> = guard
                .events
                .iter()
                .filter(|e| {
                    e.span_id == Some(sse_span.id) && e.level == tracing::Level::WARN && e.bridged
                })
                .collect();
            assert_eq!(
                sse_bridged.len(),
                1,
                "expected one bridged trace WARN: {sse_bridged:#?}"
            );
        }

        uninstalled_app.quit();
        uninstalled_app.run_until_parked();
    }

    let mut app = cx.new_app();
    let settings_for_load = settings_path.clone();
    let (ext_a, ext_b, ext_app, ext_job, _sub) = app.update(move |cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_for_load);
        yard_settings::register::<NetworkSettings>(cx);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::handle_quit(cx);
        install_background_jobs_status(cx);
        let shared = HttpClient::new(
            "WsLifetimeLogTest/1.0",
            yard_settings::get::<NetworkSettings>(cx),
        )
        .unwrap();
        yard_shell::set_http_client(cx, shared.clone());
        yard_shell::install_http_streams(cx);
        let sub = yard_settings::observe::<NetworkSettings>(cx, move |cx| {
            shared.reconfigure(yard_settings::get::<NetworkSettings>(cx));
        });
        yard_settings::watch(cx);
        (
            Extension::new(cx, "win-a").unwrap(),
            Extension::new(cx, "win-b").unwrap(),
            Extension::new(cx, "app-owner").unwrap(),
            Extension::new(cx, "job-owner").unwrap(),
            sub,
        )
    });

    let win_a = open_window(&app);
    let win_b = open_window(&app);

    let http_a = win_a
        .update(&mut app, |_, window, cx| {
            ext_a.http_client_for_window(window, cx)
        })
        .unwrap();
    let http_b = win_b
        .update(&mut app, |_, window, cx| {
            ext_b.http_client_for_window(window, cx)
        })
        .unwrap();
    let http_app = app.read(|cx| ext_app.http_client(cx));
    let http_job = app.read(|cx| ext_job.http_client(cx));

    let ws_opts = |cap| {
        WebSocketOptions::new(ws_server.ws_url(&format!("/{SECRET_WS_PATH}?{SECRET_QUERY}")))
            .loopback(cap)
            .authorization(format!("Bearer {SECRET_AUTH}"))
            .header(SECRET_HDR_NAME, SECRET_HDR_VAL)
    };
    let sse_opts = |url: String, cap| {
        EventStreamOptions::new(url)
            .loopback(cap)
            .authorization(format!("Bearer {SECRET_AUTH}"))
            .header(SECRET_HDR_NAME, SECRET_HDR_VAL)
    };

    // 1. Open Window A, Window B, and App connections (including an App SSE waiting to reconnect).
    let mut ws_a = with_timeout(http_a.connect_websocket(ws_opts(ws_server.cap())), WAIT)
        .await
        .unwrap()
        .unwrap();
    let mut rx_a = ws_a.take_receiver().unwrap();
    let mut sse_a = with_timeout(
        http_a.open_event_stream(sse_opts(
            sse_server.http_url(&format!("/{SECRET_SSE_PATH}?{SECRET_QUERY}")),
            sse_server.cap(),
        )),
        WAIT,
    )
    .await
    .unwrap()
    .unwrap();

    let mut ws_b = with_timeout(http_b.connect_websocket(ws_opts(ws_server.cap())), WAIT)
        .await
        .unwrap()
        .unwrap();
    let rx_b = ws_b.take_receiver().unwrap();
    let mut sse_b = with_timeout(
        http_b.open_event_stream(sse_opts(
            sse_server.http_url(&format!("/{SECRET_SSE_PATH}?{SECRET_QUERY}")),
            sse_server.cap(),
        )),
        WAIT,
    )
    .await
    .unwrap()
    .unwrap();

    let mut ws_app = with_timeout(http_app.connect_websocket(ws_opts(ws_server.cap())), WAIT)
        .await
        .unwrap()
        .unwrap();
    let rx_app = ws_app.take_receiver().unwrap();
    let mut sse_app = with_timeout(
        http_app.open_event_stream(sse_opts(
            sse_server.http_url(&format!("/{SECRET_SSE_PATH}?{SECRET_QUERY}")),
            sse_server.cap(),
        )),
        WAIT,
    )
    .await
    .unwrap()
    .unwrap();

    let mut sse_waiting = with_timeout(
        http_app.open_event_stream(
            sse_opts(
                reconnect_server.http_url(&format!("/{SECRET_SSE_PATH}?{SECRET_QUERY}")),
                reconnect_server.cap(),
            )
            .reconnect(true),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .unwrap();

    // Send secret WS text and secret SSE event across active connections.
    with_timeout(ws_a.send_text(SECRET_WS_TEXT), WAIT)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        with_timeout(rx_a.recv(), WAIT)
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        WebSocketMessage::Text(SECRET_WS_TEXT.to_owned())
    );
    let sse_payload =
        format!("id: {SECRET_SSE_ID}\nevent: {SECRET_SSE_EVENT}\ndata: {SECRET_SSE_DATA}\n\n");
    assert!(
        sse_server.wait_active(3, WAIT),
        "expected 3 active SSE connections before broadcast, got {}",
        sse_server.active()
    );
    sse_server.broadcast(sse_payload.as_bytes());
    for sse in [&mut sse_a, &mut sse_b, &mut sse_app] {
        let ev = with_timeout(sse.next(), WAIT)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(ev.data, SECRET_SSE_DATA);
    }
    let waiting_first = with_timeout(sse_waiting.next(), WAIT)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(waiting_first.data, SECRET_SSE_DATA);

    // Also exercise an explicit close with a secret close reason on a short-lived app WS.
    {
        let short_ws = with_timeout(http_app.connect_websocket(ws_opts(ws_server.cap())), WAIT)
            .await
            .unwrap()
            .unwrap();
        with_timeout(short_ws.close(1000, SECRET_WS_CLOSE_REASON), WAIT)
            .await
            .unwrap()
            .unwrap();
    }
    wait_for_closed_spans("websocket-connection", "app-owner", 1, WAIT);
    assert_eq!(
        closed_span_results("websocket-connection", "app-owner"),
        ["closed"]
    );

    // 2. Close window A: only `win-a`'s spans close with `result = cancelled`.
    AnyWindowHandle::from(win_a)
        .update(&mut app, |_, window, _| window.remove_window())
        .unwrap();
    app.run_until_parked();

    wait_for_closed_spans("websocket-connection", "win-a", 1, WAIT);
    wait_for_closed_spans("sse-stream", "win-a", 1, WAIT);
    assert_eq!(
        closed_span_results("websocket-connection", "win-a"),
        ["cancelled"]
    );
    assert_eq!(closed_span_results("sse-stream", "win-a"), ["cancelled"]);
    assert_eq!(count_closed_spans("websocket-connection", "win-b"), 0);
    assert_eq!(count_closed_spans("sse-stream", "win-b"), 0);
    assert_eq!(count_closed_spans("sse-stream", "app-owner"), 0);

    // 3. Background job cancels its WebSocket and SSE streams -> `result = cancelled`.
    let (ready_tx, ready_rx) = oneshot::channel();
    let job_ws_opts = ws_opts(ws_server.cap());
    let job_sse_opts = sse_opts(
        sse_server.http_url(&format!("/{SECRET_SSE_PATH}?{SECRET_QUERY}")),
        sse_server.cap(),
    );
    let job = app.update(|cx| {
        ext_job
            .start_job(
                cx,
                JobSpec::new("ws-log-job", "Log job"),
                move |job| async move {
                    let ws = http_job.connect_websocket(job_ws_opts).await.unwrap();
                    let mut sse = http_job.open_event_stream(job_sse_opts).await.unwrap();
                    let _ = ready_tx.send(());
                    let token = job.cancellation_token();
                    let was_cancelled = matches!(
                        select(
                            std::pin::pin!(token.cancelled()),
                            std::pin::pin!(sse.next()),
                        )
                        .await,
                        Either::Left(_)
                    );
                    if was_cancelled {
                        drop((ws, sse));
                        JobResult::Cancelled
                    } else {
                        JobResult::Ok(())
                    }
                },
            )
            .unwrap()
    });
    with_timeout(ready_rx, WAIT).await.unwrap().unwrap();
    job.cancel();
    assert!(matches!(
        with_timeout(job.result(), WAIT).await.unwrap(),
        JobResult::Cancelled
    ));
    wait_for_closed_spans("websocket-connection", "job-owner", 1, WAIT);
    wait_for_closed_spans("sse-stream", "job-owner", 1, WAIT);
    assert_eq!(
        closed_span_results("websocket-connection", "job-owner"),
        ["cancelled"]
    );
    assert_eq!(
        closed_span_results("sse-stream", "job-owner"),
        ["cancelled"]
    );

    // 4. Reload proxy settings with embedded credentials; next open fails with sanitized WARN.
    let cred_proxy = proxy.url_with_credentials(SECRET_PROXY_USER, SECRET_PROXY_PASS);
    fs::write(
        &settings_path,
        format!(r#"{{"network": {{"proxy": "{cred_proxy}"}}}}"#),
    )
    .unwrap();
    app.executor().advance_clock(Duration::from_secs(1));
    app.run_until_parked();

    let ws_proxy_err = with_timeout(
        http_app.connect_websocket(
            WebSocketOptions::new(ws_server.wss_url(&format!("/{SECRET_WS_PATH}?{SECRET_QUERY}")))
                .authorization(format!("Bearer {SECRET_AUTH}")),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .err()
    .expect("refusing proxy must fail WS open");
    assert_eq!(ws_proxy_err, WebSocketError::Proxy);

    let sse_proxy_err = with_timeout(
        http_app.open_event_stream(
            EventStreamOptions::new(
                sse_server.https_url(&format!("/{SECRET_SSE_PATH}?{SECRET_QUERY}")),
            )
            .authorization(format!("Bearer {SECRET_AUTH}")),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .expect_err("refusing proxy must fail SSE open");
    assert_eq!(sse_proxy_err, EventStreamError::Proxy);
    wait_for_closed_spans("websocket-connection", "app-owner", 2, WAIT);
    wait_for_closed_spans("sse-stream", "app-owner", 1, WAIT);

    // 5. Standing connections allow `yard_shell::Quit` to commit without a `job-quit-check`.
    app.update(|cx| yard_shell::dispatch_action(cx, &Quit));
    app.run_until_parked();
    assert!(!app.has_pending_prompt());
    {
        let guard = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            guard
                .spans
                .values()
                .all(|span| span.name != "job-quit-check"),
            "standing connections must not open a job-quit-check span"
        );
        let app_quit_committed = guard
            .spans
            .values()
            .filter(|span| span.name == "app-quit")
            .any(|span| {
                guard.events.iter().any(|event| {
                    event.span_id == Some(span.id)
                        && event.level == tracing::Level::DEBUG
                        && event.message == "quitting"
                })
            });
        assert!(
            app_quit_committed,
            "yard_shell::Quit must commit immediately with standing connections open"
        );
    }

    // 6. Committed quit ends Window B's active WS+SSE, App's active WS+SSE, and App's waiting SSE
    //    within GPUI's shutdown window, with `result = cancelled` and zero ERRORs.
    app.quit();

    wait_for_closed_spans("websocket-connection", "win-b", 1, Duration::from_secs(2));
    wait_for_closed_spans("sse-stream", "win-b", 1, Duration::from_secs(2));
    wait_for_closed_spans(
        "websocket-connection",
        "app-owner",
        3,
        Duration::from_secs(2),
    );
    wait_for_closed_spans("sse-stream", "app-owner", 3, Duration::from_secs(2));

    assert_eq!(
        closed_span_results("websocket-connection", "win-b"),
        ["cancelled"]
    );
    assert_eq!(closed_span_results("sse-stream", "win-b"), ["cancelled"]);
    // Spans are iterated in creation order: ws_app (cancelled), short_ws (closed), proxy attempt (failed).
    assert_eq!(
        closed_span_results("websocket-connection", "app-owner"),
        ["cancelled", "closed", "failed"]
    );
    // Spans are iterated in creation order: sse_app (cancelled), sse_waiting (cancelled), proxy attempt (failed).
    assert_eq!(
        closed_span_results("sse-stream", "app-owner"),
        ["cancelled", "cancelled", "failed"]
    );

    // Keep handles alive until after span checks so teardown is proved to come from window close / quit.
    drop((
        ws_a,
        rx_a,
        sse_a,
        ws_b,
        rx_b,
        sse_b,
        ws_app,
        rx_app,
        sse_app,
        sse_waiting,
        _sub,
    ));

    // 7. Zero ERRORs anywhere (leaving out only GPUI's quit-timeout line, which GPUI logs
    //    when the machine is slow; websocket_lifetime.rs checks the time), and zero leaked
    //    secrets across every captured span, event, and diagnostic line.
    let is_gpui_quit_timeout = |target: &str, message: &str| {
        target.starts_with("gpui") && message == "timed out waiting on app_will_quit"
    };
    let guard = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
    let log_errors: Vec<_> = guard
        .diagnostics
        .iter()
        .filter(|d| d.level == log::Level::Error && !is_gpui_quit_timeout(&d.target, &d.message))
        .collect();
    assert!(
        log_errors.is_empty(),
        "unexpected log errors: {log_errors:#?}"
    );
    let trace_errors: Vec<_> = guard
        .events
        .iter()
        .filter(|e| {
            e.level == tracing::Level::ERROR
                && !(e.bridged && is_gpui_quit_timeout(&e.target, &e.message))
        })
        .collect();
    assert!(
        trace_errors.is_empty(),
        "unexpected trace errors: {trace_errors:#?}"
    );
    let proxy_warns = guard
        .diagnostics
        .iter()
        .filter(|d| d.level == log::Level::Warn && d.target.starts_with("yard_http"))
        .count();
    assert!(
        proxy_warns >= 2,
        "expected sanitized yard_http WARN for proxy failures, saw {proxy_warns}"
    );

    let secrets = [
        SECRET_WS_PATH,
        SECRET_SSE_PATH,
        SECRET_QUERY,
        SECRET_AUTH,
        SECRET_HDR_NAME,
        SECRET_HDR_VAL,
        SECRET_PROXY_USER,
        SECRET_PROXY_PASS,
        SECRET_WS_TEXT,
        SECRET_WS_CLOSE_REASON,
        SECRET_SSE_ID,
        SECRET_SSE_EVENT,
        SECRET_SSE_DATA,
        SECRET_HYPER_TRACE,
        SECRET_HYPER_LOG,
        SECRET_HYPER_INFO,
        SECRET_VERIFIER,
    ];
    for line in &guard.all_lines {
        for secret in secrets {
            assert!(
                !line.contains(secret),
                "secret {secret:?} leaked into captured output: {line}"
            );
        }
    }
}
