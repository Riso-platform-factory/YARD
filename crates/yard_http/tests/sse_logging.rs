//! Lifecycle and diagnostic logging tests for the `yard_http` SSE client (part C):
//! - `sse-stream{caller, host}` lives from open until the subscription ends and closes cleanly;
//! - each attempt opens a child `sse-connect{attempt}` span under `sse-stream` that closes
//!   when the attempt finishes;
//! - `sse-stream` ends with a single terminal `DEBUG` line carrying `result` (`ended`,
//!   `closed`, `failed`, `refused`, `cancelled`);
//! - received SSE events log at `TRACE` with only `direction` (`recv`) and `kind` (`event`);
//! - no URL path or query, header, event id, event name, data, or comment appears in any
//!   log line, trace event, span, `Debug` of public types, or formatted error;
//! - refused TLS certificates produce exactly one sanitized diagnostic `WARN` and no `ERROR`.
//!
//! Installs a process-wide `log` logger and `tracing` subscriber so worker threads are
//! captured; alone in its binary, designed to be run 20 times in a row.

#[path = "support/sse.rs"]
#[allow(dead_code)]
mod sse_support;
#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;
#[path = "support/websocket_tls.rs"]
#[allow(dead_code)]
mod tls_support;
#[path = "support/websocket_peer.rs"]
#[allow(dead_code)]
mod ws_peer;

use sse_support::{SseServer, write_204, write_sse_head};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
    net::TcpListener,
    sync::{Condvar, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use support::write_http_response;
use tls_support::TlsWsServer;
use ws_peer::{block_on_timeout, poll_pinned_timeout};
use yard_http::{
    EventStreamError, EventStreamEvent, EventStreamOptions, HttpClient, LoopbackCapability,
    NetworkSettings,
};

const BRIDGED_LOG_TARGET: &str = "yard_http_sse_test_bridged_log";
const WAIT: Duration = Duration::from_secs(5);

const SECRET_PATH: &str = "secret-sse-path-01";
const SECRET_QUERY: &str = "tok=secret-sse-query-02";
const SECRET_AUTH: &str = "secret-sse-auth-03";
const SECRET_HDR_NAME: &str = "x-secret-sse-hdr";
const SECRET_HDR_VAL: &str = "secret-sse-hdr-val-04";
const SECRET_INIT_ID: &str = "secret-sse-init-id-05";
const SECRET_EVENT_ID_1: &str = "secret-sse-event-id-06";
const SECRET_EVENT_ID_2: &str = "secret-sse-event-id-07";
const SECRET_EVENT_NAME_1: &str = "secret-sse-event-name-08";
const SECRET_EVENT_NAME_2: &str = "secret-sse-event-name-09";
const SECRET_DATA_1: &str = "secret-sse-data-payload-10";
const SECRET_DATA_2: &str = "secret-sse-data-payload-11";
const SECRET_COMMENT: &str = "secret-sse-comment-text-12";
const SECRET_REFUSED_PATH: &str = "secret-sse-refused-path-13";
const SECRET_REFUSED_AUTH: &str = "secret-sse-refused-auth-14";
const SECRET_REFUSED_ID: &str = "secret-sse-refused-id-15";
const SECRET_OVERLONG_EVENT_DATA: &str = "secret-sse-overlong-event-16";
const SECRET_SERVER_OVERLONG_ID: &str = "secret-sse-server-overlong-id-17";
const SECRET_CALLER_OVERLONG_ID: &str = "secret-sse-caller-overlong-id-18";

// Mirrors `yard_log::diagnostic_log` production filtering (HTTP stack + TLS verifier).
fn is_tls_verifier(target: &str) -> bool {
    let name = target.split_once("::").map_or(target, |(name, _)| name);
    matches!(name, "rustls_platform_verifier" | "rustls_native_certs")
}

fn is_http_stack(target: &str) -> bool {
    let name = target.split_once("::").map_or(target, |(name, _)| name);
    matches!(
        name,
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

fn stack_message(error: bool) -> &'static str {
    if error {
        "HTTP stack error"
    } else {
        "HTTP stack warning"
    }
}

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    parent_id: Option<u64>,
    name: &'static str,
    level: tracing::Level,
    fields: String,
}

#[derive(Clone, Debug)]
struct EventRecord {
    target: String,
    span_id: Option<u64>,
    level: tracing::Level,
    field_names: Vec<&'static str>,
    fields: String,
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    level: log::Level,
    message: String,
}

struct Captured {
    spans_by_id: BTreeMap<u64, SpanRecord>,
    yard_span_ids: Vec<u64>,
    closed_span_ids: BTreeSet<u64>,
    events: Vec<EventRecord>,
    diagnostics: Vec<DiagnosticRecord>,
    all_lines: Vec<String>,
}

static CAPTURED: (Mutex<Captured>, Condvar) = (
    Mutex::new(Captured {
        spans_by_id: BTreeMap::new(),
        yard_span_ids: Vec::new(),
        closed_span_ids: BTreeSet::new(),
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
struct Fields {
    rendered: String,
    names: Vec<&'static str>,
}

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write;
        self.names.push(field.name());
        let rendered = format!("{value:?}").replace('"', "");
        write!(self.rendered, " {}={rendered}", field.name()).unwrap();
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        !is_tls_verifier(metadata.target())
            && !(metadata.level() > log::Level::Warn && is_http_stack(metadata.target()))
    }

    fn log(&self, record: &log::Record<'_>) {
        let target = record.target();
        if is_tls_verifier(target) {
            return;
        }
        let message = if is_http_stack(target) {
            if record.level() > log::Level::Warn {
                return;
            }
            stack_message(record.level() == log::Level::Error).to_owned()
        } else {
            record.args().to_string()
        };
        let line = format!("log {} {}: {message}", record.level(), target);
        {
            let mut captured = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
            captured.diagnostics.push(DiagnosticRecord {
                level: record.level(),
                message: message.clone(),
            });
            captured.all_lines.push(line);
            CAPTURED.1.notify_all();
        }
        match record.level() {
            log::Level::Error => tracing::error!(target: BRIDGED_LOG_TARGET, "{message}"),
            log::Level::Warn => tracing::warn!(target: BRIDGED_LOG_TARGET, "{message}"),
            log::Level::Info => tracing::info!(target: BRIDGED_LOG_TARGET, "{message}"),
            log::Level::Debug => tracing::debug!(target: BRIDGED_LOG_TARGET, "{message}"),
            log::Level::Trace => tracing::trace!(target: BRIDGED_LOG_TARGET, "{message}"),
        }
    }

    fn flush(&self) {}
}

struct Trace;

impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::always()
    }

    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        !is_tls_verifier(metadata.target())
            && (*metadata.level() <= tracing::Level::WARN || !is_http_stack(metadata.target()))
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let target = attributes.metadata().target();
        let level = *attributes.metadata().level();
        let keep =
            !is_tls_verifier(target) && (level <= tracing::Level::WARN || !is_http_stack(target));
        let mut fields = Fields::default();
        if keep && !is_http_stack(target) {
            attributes.record(&mut fields);
        }
        let parent_id = if let Some(parent) = attributes.parent() {
            Some(parent.into_u64())
        } else if attributes.is_contextual() {
            ENTERED.with(|stack| stack.borrow().last().copied())
        } else {
            None
        };
        let mut captured = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
        let id = captured.spans_by_id.len() as u64 + 1;
        let record = SpanRecord {
            id,
            parent_id,
            name: attributes.metadata().name(),
            level,
            fields: fields.rendered.clone(),
        };
        if target.starts_with("yard_http") {
            captured.yard_span_ids.push(id);
        }
        if keep {
            let line = if is_http_stack(target) {
                format!(
                    "span {level} {target}: {}",
                    stack_message(level == tracing::Level::ERROR)
                )
            } else {
                format!("span {level} {}{}", record.name, record.fields)
            };
            captured.all_lines.push(line);
        }
        captured.spans_by_id.insert(id, record);
        CAPTURED.1.notify_all();
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, id: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        let mut captured = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(span) = captured.spans_by_id.get_mut(&id.into_u64()) {
            span.fields.push_str(&fields.rendered);
        }
        if !fields.rendered.is_empty() {
            captured
                .all_lines
                .push(format!("record{}", fields.rendered));
        }
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let target = event.metadata().target();
        let level = *event.metadata().level();
        if is_tls_verifier(target) {
            return;
        }
        let (fields, field_names) = if is_http_stack(target) {
            if level > tracing::Level::WARN {
                return;
            }
            (
                format!(" message={}", stack_message(level == tracing::Level::ERROR)),
                vec!["message"],
            )
        } else {
            let mut collected = Fields::default();
            event.record(&mut collected);
            (collected.rendered, collected.names)
        };
        let active = ENTERED.with(|stack| stack.borrow().last().copied());
        let mut captured = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
        let line = format!("event {level} {target}:{fields}");
        captured.all_lines.push(line);
        captured.events.push(EventRecord {
            target: target.to_owned(),
            span_id: active,
            level,
            field_names,
            fields,
        });
        CAPTURED.1.notify_all();
    }

    fn enter(&self, id: &tracing::span::Id) {
        ENTERED.with(|stack| stack.borrow_mut().push(id.into_u64()));
    }

    fn exit(&self, _: &tracing::span::Id) {
        ENTERED.with(|stack| stack.borrow_mut().pop());
    }

    fn try_close(&self, id: tracing::span::Id) -> bool {
        let mut captured = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
        captured.closed_span_ids.insert(id.into_u64());
        CAPTURED.1.notify_all();
        true
    }
}

fn wait_for_sse_spans_closed(expected_streams: usize, expected_connects: usize, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    let mut captured = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
    let done = |c: &Captured| {
        let stream_ids: Vec<u64> = c
            .yard_span_ids
            .iter()
            .copied()
            .filter(|id| {
                c.spans_by_id
                    .get(id)
                    .is_some_and(|s| s.name == "sse-stream")
            })
            .collect();
        let connect_ids: Vec<u64> = c
            .yard_span_ids
            .iter()
            .copied()
            .filter(|id| {
                c.spans_by_id
                    .get(id)
                    .is_some_and(|s| s.name == "sse-connect")
            })
            .collect();
        stream_ids.len() >= expected_streams
            && connect_ids.len() >= expected_connects
            && stream_ids.iter().all(|id| c.closed_span_ids.contains(id))
            && connect_ids.iter().all(|id| c.closed_span_ids.contains(id))
    };
    while !done(&captured) {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            panic!(
                "timed out waiting for {expected_streams} `sse-stream` and {expected_connects} `sse-connect` spans to close; spans={:?}, closed={:?}",
                captured.yard_span_ids, captured.closed_span_ids
            );
        };
        let (guard, result) = CAPTURED
            .1
            .wait_timeout(captured, remaining)
            .unwrap_or_else(|e| e.into_inner());
        captured = guard;
        if result.timed_out() && !done(&captured) {
            panic!(
                "timed out waiting for {expected_streams} `sse-stream` and {expected_connects} `sse-connect` spans to close; spans={:?}, closed={:?}",
                captured.yard_span_ids, captured.closed_span_ids
            );
        }
    }
}

fn take_step() -> (Vec<SpanRecord>, Vec<EventRecord>, Vec<DiagnosticRecord>) {
    let mut captured = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
    let ids = std::mem::take(&mut captured.yard_span_ids);
    let spans = ids
        .into_iter()
        .filter_map(|id| captured.spans_by_id.get(&id).cloned())
        .collect();
    let events = std::mem::take(&mut captured.events);
    let diagnostics = std::mem::take(&mut captured.diagnostics);
    (spans, events, diagnostics)
}

fn assert_sse_group(
    spans: &[SpanRecord],
    events: &[EventRecord],
    expected_caller: &str,
    expected_host: &str,
    expected_attempts: u32,
    expected_result: &str,
) -> (u64, Vec<u64>) {
    let stream_spans: Vec<_> = spans.iter().filter(|s| s.name == "sse-stream").collect();
    assert_eq!(
        stream_spans.len(),
        1,
        "expected exactly one `sse-stream` span: {spans:#?}"
    );
    let stream_span = stream_spans[0];
    assert_eq!(stream_span.level, tracing::Level::INFO);
    assert!(
        stream_span
            .fields
            .contains(&format!("caller={expected_caller}"))
            && stream_span
                .fields
                .contains(&format!("host={expected_host}")),
        "`sse-stream` missing caller or host: {stream_span:?}"
    );

    let connect_spans: Vec<_> = spans.iter().filter(|s| s.name == "sse-connect").collect();
    assert_eq!(
        connect_spans.len(),
        expected_attempts as usize,
        "expected {expected_attempts} `sse-connect` child spans: {spans:#?}"
    );
    let mut connect_ids = Vec::with_capacity(connect_spans.len());
    for (idx, span) in connect_spans.iter().enumerate() {
        let expected_attempt = idx + 1;
        assert_eq!(span.level, tracing::Level::INFO);
        assert_eq!(
            span.parent_id,
            Some(stream_span.id),
            "`sse-connect` attempt {expected_attempt} must be a direct child of `sse-stream`: {span:?}"
        );
        assert!(
            span.fields.contains(&format!("attempt={expected_attempt}")),
            "`sse-connect` missing `attempt={expected_attempt}`: {span:?}"
        );
        connect_ids.push(span.id);
    }

    let terminal_debugs: Vec<_> = events
        .iter()
        .filter(|e| {
            e.target.starts_with("yard_http")
                && e.span_id == Some(stream_span.id)
                && e.level == tracing::Level::DEBUG
                && e.fields.contains("result=")
        })
        .collect();
    assert_eq!(
        terminal_debugs.len(),
        1,
        "`sse-stream` ({expected_result}) must emit exactly one terminal DEBUG line with `result`: {terminal_debugs:#?}"
    );
    assert!(
        terminal_debugs[0]
            .fields
            .contains(&format!("result={expected_result}")),
        "terminal DEBUG line missing `result={expected_result}`: {:#?}",
        terminal_debugs[0]
    );

    (stream_span.id, connect_ids)
}

#[test]
fn sse_stream_groups_attempts_traces_and_privacy() {
    log::set_logger(&Diagnostics).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    tracing::subscriber::set_global_default(Trace).unwrap();

    let server = SseServer::start(|_attempt, req, stream| {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        let path = req.target.split('?').next().unwrap_or("");
        match path {
            p if p.starts_with("/resume-and-end") => match req.header("last-event-id") {
                Some(id) if id == SECRET_INIT_ID => {
                    write_sse_head(stream, "text/event-stream; charset=utf-8", &[]);
                    let body = format!(
                        "retry: 250\n: {SECRET_COMMENT}\nevent: {SECRET_EVENT_NAME_1}\nid: {SECRET_EVENT_ID_1}\ndata: {SECRET_DATA_1}\n\n"
                    );
                    let _ = stream.write_all(body.as_bytes());
                    let _ = stream.flush();
                }
                Some(id) if id == SECRET_EVENT_ID_1 => {
                    write_sse_head(stream, "text/event-stream", &[]);
                    let body = format!(
                        "event: {SECRET_EVENT_NAME_2}\nid: {SECRET_EVENT_ID_2}\ndata: {SECRET_DATA_2}\n\n"
                    );
                    let _ = stream.write_all(body.as_bytes());
                    let _ = stream.flush();
                }
                _ => {
                    write_204(stream);
                }
            },
            "/owner-close" => {
                write_sse_head(stream, "text/event-stream", &[]);
                let body = format!(
                    "event: {SECRET_EVENT_NAME_1}\nid: {SECRET_EVENT_ID_1}\ndata: {SECRET_DATA_1}\n\n"
                );
                let _ = stream.write_all(body.as_bytes());
                let _ = stream.flush();
                let mut buf = [0u8; 64];
                while matches!(stream.read(&mut buf), Ok(n) if n > 0) {}
            }
            "/truncated-chunked" => {
                // Invalid chunked encoding triggers a real body read transport error.
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\nNOT-HEX\r\n",
                );
                let _ = stream.flush();
            }
            "/over-limit" => {
                write_sse_head(stream, "text/event-stream", &[]);
                let huge = format!(":{}\n\n", "q".repeat(256 * 1024 + 16));
                let _ = stream.write_all(huge.as_bytes());
                let _ = stream.flush();
            }
            "/over-limit-event" => {
                write_sse_head(stream, "text/event-stream", &[]);
                let mut payload = String::new();
                let line = format!(
                    "data:{SECRET_OVERLONG_EVENT_DATA}{}\n",
                    "e".repeat(16 * 1024 - SECRET_OVERLONG_EVENT_DATA.len())
                );
                // 17 * 16 KiB > 256 KiB event limit while every line stays under 64 KiB.
                for _ in 0..17 {
                    payload.push_str(&line);
                }
                payload.push('\n');
                let _ = stream.write_all(payload.as_bytes());
                let _ = stream.flush();
            }
            "/over-limit-id" => {
                write_sse_head(stream, "text/event-stream", &[]);
                let id = format!(
                    "{SECRET_SERVER_OVERLONG_ID}{}",
                    "i".repeat(4 * 1024 + 1 - SECRET_SERVER_OVERLONG_ID.len())
                );
                let body = format!("id:{id}\ndata:after-id\n\n");
                let _ = stream.write_all(body.as_bytes());
                let _ = stream.flush();
            }
            "/wrong-ct" => {
                write_http_response(
                    stream,
                    "200 OK",
                    &[("Content-Type", "application/json")],
                    b"{}",
                );
            }
            "/owner-drop" => {
                write_sse_head(stream, "text/event-stream", &[]);
                let mut buf = [0u8; 64];
                while matches!(stream.read(&mut buf), Ok(n) if n > 0) {}
            }
            _ => {
                write_204(stream);
            }
        }
    });

    let client = HttpClient::new("SseLogTest/1.0", &NetworkSettings::default())
        .unwrap()
        .for_caller("sse-log-ext");
    let cap = LoopbackCapability::new(server.addr).unwrap();
    let mut formatted_public_types = Vec::new();

    // 1. `ended`: 3-attempt reconnect stream (event 1 -> EOF -> event 2 -> EOF -> 204),
    //    with planted secrets in URL path, query, headers, Last-Event-ID, event name, id,
    //    data, and comment.
    take_step();
    {
        let mut stream = block_on_timeout(
            client.open_event_stream(
                EventStreamOptions::new(format!(
                    "http://{}/resume-and-end/{SECRET_PATH}?{SECRET_QUERY}",
                    server.addr
                ))
                .loopback(cap.clone())
                .authorization(format!("Bearer {SECRET_AUTH}"))
                .header(SECRET_HDR_NAME, SECRET_HDR_VAL)
                .last_event_id(SECRET_INIT_ID)
                .reconnect(true),
            ),
            WAIT,
        )
        .unwrap()
        .expect("reconnect logging stream must open");

        let ev1 = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("must yield event 1")
            .unwrap();
        assert_eq!(ev1.event, SECRET_EVENT_NAME_1);
        assert_eq!(ev1.data, SECRET_DATA_1);
        assert_eq!(ev1.id.as_deref(), Some(SECRET_EVENT_ID_1));
        formatted_public_types.push(format!("{ev1:?}"));

        let ev2 = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("must yield event 2")
            .unwrap();
        assert_eq!(ev2.event, SECRET_EVENT_NAME_2);
        assert_eq!(ev2.data, SECRET_DATA_2);
        assert_eq!(ev2.id.as_deref(), Some(SECRET_EVENT_ID_2));
        formatted_public_types.push(format!("{ev2:?}"));

        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    }
    wait_for_sse_spans_closed(1, 3, WAIT);
    let (spans, events, diags) = take_step();
    let (stream_span_id, connect_ids) =
        assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 3, "ended");
    assert!(
        diags
            .iter()
            .all(|d| d.level != log::Level::Warn && d.level != log::Level::Error),
        "clean reconnect + 204 must emit no diagnostic WARN/ERROR: {diags:#?}"
    );
    assert!(
        events
            .iter()
            .all(|e| e.level != tracing::Level::WARN && e.level != tracing::Level::ERROR),
        "clean reconnect + 204 must emit no trace WARN/ERROR: {events:#?}"
    );

    let trace_events: Vec<_> = events
        .iter()
        .filter(|e| {
            e.target.starts_with("yard_http")
                && e.level == tracing::Level::TRACE
                && (e.span_id == Some(stream_span_id)
                    || e.span_id.is_some_and(|id| connect_ids.contains(&id)))
        })
        .collect();
    let recv_events: Vec<_> = trace_events
        .iter()
        .filter(|e| e.fields.contains("direction=recv") && e.fields.contains("kind=event"))
        .collect();
    assert_eq!(
        recv_events.len(),
        2,
        "two received SSE events must emit exactly 2 TRACE lines with direction=recv kind=event: {trace_events:#?}"
    );
    for event in &trace_events {
        assert_eq!(
            event.field_names.len(),
            2,
            "SSE TRACE event must carry only direction and kind fields: {event:#?}"
        );
        assert!(
            event.field_names.contains(&"direction") && event.field_names.contains(&"kind"),
            "SSE TRACE event must carry direction and kind only: {event:#?}"
        );
    }

    // 2. `closed`: owner calls `close()` after receiving an event.
    take_step();
    {
        let mut stream = block_on_timeout(
            client.open_event_stream(
                EventStreamOptions::new(server.http_url("/owner-close")).loopback(cap.clone()),
            ),
            WAIT,
        )
        .unwrap()
        .expect("owner-close stream must open");
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_some());
        stream.close();
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    }
    wait_for_sse_spans_closed(1, 1, WAIT);
    let (spans, events, diags) = take_step();
    assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 1, "closed");
    assert!(
        diags
            .iter()
            .all(|d| d.level != log::Level::Warn && d.level != log::Level::Error)
    );
    assert!(
        events
            .iter()
            .all(|e| e.level != tracing::Level::WARN && e.level != tracing::Level::ERROR)
    );

    // 3a. `failed`: body read transport failure -> sanitized WARN, zero ERROR.
    take_step();
    {
        let mut stream = block_on_timeout(
            client.open_event_stream(
                EventStreamOptions::new(server.http_url("/truncated-chunked"))
                    .loopback(cap.clone()),
            ),
            WAIT,
        )
        .unwrap()
        .expect("truncated-chunked stream must open");
        let err = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("body error must surface")
            .expect_err("expected Transport");
        assert_eq!(err, EventStreamError::Transport);
        formatted_public_types.push(format!("{err} | {err:?}"));
    }
    wait_for_sse_spans_closed(1, 1, WAIT);
    let (spans, events, diags) = take_step();
    assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 1, "failed");
    assert!(
        diags.iter().any(|d| d.level == log::Level::Warn),
        "transport failure must emit a sanitized diagnostic WARN: {diags:#?}"
    );
    assert!(diags.iter().all(|d| d.level != log::Level::Error));
    assert!(events.iter().all(|e| e.level != tracing::Level::ERROR));

    // Helper: every server limit break must produce exactly one diagnostic WARN across all
    // retained targets with its fixed message, one corresponding bridged trace WARN, no other
    // trace INFO/WARN notice, and zero ERRORs.
    let assert_single_limit_warn = |diags: &[DiagnosticRecord],
                                    events: &[EventRecord],
                                    stream_span_id: u64,
                                    expected_message: &str| {
        let warns: Vec<_> = diags
            .iter()
            .filter(|d| d.level == log::Level::Warn)
            .collect();
        assert_eq!(
            warns.len(),
            1,
            "expected exactly one diagnostic WARN across all retained targets for {expected_message:?}: {diags:#?}"
        );
        assert_eq!(
            warns[0].message, expected_message,
            "diagnostic WARN message mismatch: {warns:#?}"
        );
        let bridged_warns: Vec<_> = events
            .iter()
            .filter(|e| e.target == BRIDGED_LOG_TARGET && e.level == tracing::Level::WARN)
            .collect();
        assert_eq!(
            bridged_warns.len(),
            1,
            "expected exactly one bridged trace WARN for {expected_message:?}: {events:#?}"
        );
        assert_eq!(
            bridged_warns[0].span_id,
            Some(stream_span_id),
            "bridged trace WARN must sit in the sse-stream span: {bridged_warns:#?}"
        );
        assert!(
            bridged_warns[0]
                .fields
                .contains(&format!("message={expected_message}")),
            "bridged trace WARN must carry the fixed message {expected_message:?}: {bridged_warns:#?}"
        );
        let other_notices: Vec<_> = events
            .iter()
            .filter(|e| {
                matches!(e.level, tracing::Level::INFO | tracing::Level::WARN)
                    && !(e.target == BRIDGED_LOG_TARGET && e.level == tracing::Level::WARN)
            })
            .collect();
        assert!(
            other_notices.is_empty(),
            "limit break must emit no other INFO or WARN notice: {other_notices:#?}"
        );
        assert!(
            diags.iter().all(|d| d.level != log::Level::Error),
            "limit break must never emit diagnostic ERROR: {diags:#?}"
        );
        assert!(
            events.iter().all(|e| e.level != tracing::Level::ERROR),
            "limit break must never emit trace ERROR: {events:#?}"
        );
    };

    // 3b. `failed`: over-limit SSE line (> 256 KiB + 16 bytes) -> exactly one WARN with fixed reason.
    take_step();
    {
        let mut stream = block_on_timeout(
            client.open_event_stream(
                EventStreamOptions::new(server.http_url("/over-limit")).loopback(cap.clone()),
            ),
            WAIT,
        )
        .unwrap()
        .expect("over-limit stream must open");
        let err = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("over-limit line must surface")
            .expect_err("expected LineTooLong");
        assert_eq!(err, EventStreamError::LineTooLong);
        formatted_public_types.push(format!("{err} | {err:?}"));
    }
    wait_for_sse_spans_closed(1, 1, WAIT);
    let (spans, events, diags) = take_step();
    let (stream_span_id, _) =
        assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 1, "failed");
    assert_single_limit_warn(
        &diags,
        &events,
        stream_span_id,
        "SSE line exceeds the size limit",
    );

    // 3b2. `failed`: over-limit SSE event (> 256 KiB) -> exactly one WARN with fixed reason.
    take_step();
    {
        let mut stream = block_on_timeout(
            client.open_event_stream(
                EventStreamOptions::new(server.http_url("/over-limit-event")).loopback(cap.clone()),
            ),
            WAIT,
        )
        .unwrap()
        .expect("over-limit-event stream must open");
        let err = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("over-limit event must surface")
            .expect_err("expected EventTooLarge");
        assert_eq!(err, EventStreamError::EventTooLarge);
        formatted_public_types.push(format!("{err} | {err:?}"));
    }
    wait_for_sse_spans_closed(1, 1, WAIT);
    let (spans, events, diags) = take_step();
    let (stream_span_id, _) =
        assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 1, "failed");
    assert_single_limit_warn(
        &diags,
        &events,
        stream_span_id,
        "SSE event exceeds the size limit",
    );

    // 3b3. `failed`: over-limit SSE id (> 4 KiB) from server -> exactly one WARN with fixed reason.
    take_step();
    {
        let mut stream = block_on_timeout(
            client.open_event_stream(
                EventStreamOptions::new(server.http_url("/over-limit-id")).loopback(cap.clone()),
            ),
            WAIT,
        )
        .unwrap()
        .expect("over-limit-id stream must open");
        let err = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("over-limit id must surface")
            .expect_err("expected IdTooLong");
        assert_eq!(err, EventStreamError::IdTooLong);
        formatted_public_types.push(format!("{err} | {err:?}"));
    }
    wait_for_sse_spans_closed(1, 1, WAIT);
    let (spans, events, diags) = take_step();
    let (stream_span_id, _) =
        assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 1, "failed");
    assert_single_limit_warn(
        &diags,
        &events,
        stream_span_id,
        "SSE ID exceeds the size limit",
    );

    // 3c. `failed`: untrusted TLS certificate -> exactly one sanitized WARN and zero ERROR.
    let tls_server = TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], |_req, stream| {
        write_http_response(
            stream,
            "200 OK",
            &[("Content-Type", "text/event-stream")],
            b"",
        );
    });
    take_step();
    {
        let err = block_on_timeout(
            client.open_event_stream(EventStreamOptions::new(tls_server.https_url("/untrusted"))),
            WAIT,
        )
        .unwrap()
        .expect_err("untrusted TLS cert must fail");
        assert_eq!(err, EventStreamError::Tls);
        formatted_public_types.push(format!("{err} | {err:?}"));
    }
    wait_for_sse_spans_closed(1, 1, WAIT);
    let (spans, events, diags) = take_step();
    assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 1, "failed");
    let warn_count = diags.iter().filter(|d| d.level == log::Level::Warn).count();
    assert_eq!(
        warn_count, 1,
        "refused TLS certificate must emit exactly one sanitized diagnostic WARN, got {warn_count}: {diags:#?}"
    );
    assert!(diags.iter().all(|d| d.level != log::Level::Error));
    assert!(events.iter().all(|e| e.level != tracing::Level::ERROR));

    // 4a. `refused`: disallowed `http://` without capability -> INFO refusal, 0 `sse-connect` spans.
    take_step();
    {
        let err = block_on_timeout(
            client.open_event_stream(
                EventStreamOptions::new(format!("http://{}/{SECRET_REFUSED_PATH}", server.addr))
                    .authorization(format!("Bearer {SECRET_REFUSED_AUTH}"))
                    .last_event_id(SECRET_REFUSED_ID),
            ),
            WAIT,
        )
        .unwrap()
        .expect_err("http:// without capability must be refused");
        assert_eq!(err, EventStreamError::DisallowedScheme);
        formatted_public_types.push(format!("{err} | {err:?}"));
    }
    wait_for_sse_spans_closed(1, 0, WAIT);
    let (spans, events, diags) = take_step();
    assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 0, "refused");
    assert!(
        events.iter().any(|e| {
            e.target.starts_with("yard_http")
                && e.level == tracing::Level::INFO
                && !e.fields.trim().is_empty()
        }),
        "refused open must log an INFO event with a fixed reason: {events:#?}"
    );
    assert!(
        diags
            .iter()
            .all(|d| d.level != log::Level::Warn && d.level != log::Level::Error)
    );
    assert!(
        events
            .iter()
            .all(|e| e.level != tracing::Level::WARN && e.level != tracing::Level::ERROR)
    );

    // 4b. `refused`: wrong Content-Type -> INFO refusal, 1 `sse-connect` span.
    take_step();
    {
        let err = block_on_timeout(
            client.open_event_stream(
                EventStreamOptions::new(server.http_url("/wrong-ct")).loopback(cap.clone()),
            ),
            WAIT,
        )
        .unwrap()
        .expect_err("wrong Content-Type must be refused");
        assert_eq!(err, EventStreamError::InvalidContentType);
        formatted_public_types.push(format!("{err} | {err:?}"));
    }
    wait_for_sse_spans_closed(1, 1, WAIT);
    let (spans, events, diags) = take_step();
    assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 1, "refused");
    assert!(
        diags
            .iter()
            .all(|d| d.level != log::Level::Warn && d.level != log::Level::Error)
    );
    assert!(
        events
            .iter()
            .all(|e| e.level != tracing::Level::WARN && e.level != tracing::Level::ERROR)
    );

    // 4c. `refused`: caller-supplied `last_event_id` over 4 KiB -> exactly one INFO refusal,
    //     no WARN, no ERROR, 0 `sse-connect` spans, and no leaked secret.
    take_step();
    {
        let caller_overlong_id = format!(
            "{SECRET_CALLER_OVERLONG_ID}{}",
            "c".repeat(4 * 1024 + 1 - SECRET_CALLER_OVERLONG_ID.len())
        );
        let err = block_on_timeout(
            client.open_event_stream(
                EventStreamOptions::new(server.http_url("/resume-and-end"))
                    .loopback(cap.clone())
                    .last_event_id(caller_overlong_id),
            ),
            WAIT,
        )
        .unwrap()
        .expect_err("caller last_event_id over 4 KiB must be refused");
        assert_eq!(err, EventStreamError::IdTooLong);
        formatted_public_types.push(format!("{err} | {err:?}"));
    }
    wait_for_sse_spans_closed(1, 0, WAIT);
    let (spans, events, diags) = take_step();
    let (refused_id_span, _) =
        assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 0, "refused");
    let info_refusals: Vec<_> = events
        .iter()
        .filter(|e| e.span_id == Some(refused_id_span) && e.level == tracing::Level::INFO)
        .collect();
    assert_eq!(
        info_refusals.len(),
        1,
        "over-long caller last_event_id must log exactly one INFO refusal: {events:#?}"
    );
    assert!(
        info_refusals[0]
            .fields
            .contains("reason=SSE ID exceeds the size limit"),
        "over-long caller last_event_id INFO must carry fixed reason: {info_refusals:#?}"
    );
    assert!(
        diags
            .iter()
            .all(|d| d.level != log::Level::Warn && d.level != log::Level::Error),
        "over-long caller last_event_id must emit no diagnostic WARN/ERROR: {diags:#?}"
    );
    assert!(
        events
            .iter()
            .all(|e| e.level != tracing::Level::WARN && e.level != tracing::Level::ERROR),
        "over-long caller last_event_id must emit no trace WARN/ERROR: {events:#?}"
    );

    // 5a. `cancelled`: owner drops an open stream without calling `close()`.
    take_step();
    {
        let stream = block_on_timeout(
            client.open_event_stream(
                EventStreamOptions::new(server.http_url("/owner-drop")).loopback(cap),
            ),
            WAIT,
        )
        .unwrap()
        .expect("owner-drop stream must open");
        drop(stream);
    }
    wait_for_sse_spans_closed(1, 1, WAIT);
    let (spans, events, diags) = take_step();
    assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 1, "cancelled");
    assert!(
        diags
            .iter()
            .all(|d| d.level != log::Level::Warn && d.level != log::Level::Error)
    );
    assert!(
        events
            .iter()
            .all(|e| e.level != tracing::Level::WARN && e.level != tracing::Level::ERROR)
    );

    // 5b. `cancelled`: dropping the pending `open_event_stream` future before headers arrive.
    let silent_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let silent_addr = silent_listener.local_addr().unwrap();
    let (accepted_tx, accepted_rx) = mpsc::channel::<()>();
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let silent_server = thread::spawn(move || {
        if let Ok((mut stream, _)) = silent_listener.accept() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let _ = support::read_http_request(&mut stream);
            let _ = accepted_tx.send(());
            let _ = done_rx.recv_timeout(Duration::from_secs(5));
        }
    });

    take_step();
    {
        let mut fut = std::pin::pin!(
            client.open_event_stream(
                EventStreamOptions::new(format!("http://{silent_addr}/cancel-open"))
                    .loopback(LoopbackCapability::new(silent_addr).unwrap())
            )
        );
        let deadline = Instant::now() + WAIT;
        loop {
            assert!(
                poll_pinned_timeout(fut.as_mut(), Duration::from_millis(20)).is_none(),
                "silent open must stay pending until cancelled"
            );
            if accepted_rx.try_recv().is_ok() {
                break;
            }
            assert!(Instant::now() < deadline, "timed out waiting for open");
        }
    }
    wait_for_sse_spans_closed(1, 1, WAIT);
    let _ = done_tx.send(());
    silent_server.join().unwrap();

    let (spans, events, diags) = take_step();
    assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 1, "cancelled");
    assert!(
        diags
            .iter()
            .all(|d| d.level != log::Level::Warn && d.level != log::Level::Error)
    );
    assert!(
        events
            .iter()
            .all(|e| e.level != tracing::Level::WARN && e.level != tracing::Level::ERROR)
    );

    // 6. Privacy sweep across every captured log/trace/span line and Debug/Display of public types.
    let mut all_captured = CAPTURED
        .0
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .all_lines
        .clone();
    all_captured.extend(formatted_public_types);

    all_captured.push(format!(
        "{:?}",
        EventStreamEvent {
            event: SECRET_EVENT_NAME_1.into(),
            data: SECRET_DATA_1.into(),
            id: Some(SECRET_EVENT_ID_1.into()),
        }
    ));
    all_captured.push(format!(
        "{:?}",
        EventStreamEvent {
            event: SECRET_EVENT_NAME_2.into(),
            data: SECRET_DATA_2.into(),
            id: None,
        }
    ));

    for err in [
        EventStreamError::InvalidUrl,
        EventStreamError::UrlTooLong,
        EventStreamError::DisallowedScheme,
        EventStreamError::DisallowedHeader,
        EventStreamError::HeadersTooLarge,
        EventStreamError::InvalidLastEventId,
        EventStreamError::BadStatus(503),
        EventStreamError::RedirectRefused(302),
        EventStreamError::InvalidContentType,
        EventStreamError::Unavailable,
        EventStreamError::Timeout,
        EventStreamError::Proxy,
        EventStreamError::Tls,
        EventStreamError::Transport,
        EventStreamError::LineTooLong,
        EventStreamError::EventTooLarge,
        EventStreamError::IdTooLong,
        EventStreamError::InvalidLimit,
        EventStreamError::Cancelled,
    ] {
        all_captured.push(format!("{err} | {err:?}"));
    }

    let lowered: Vec<String> = all_captured
        .iter()
        .map(|entry| entry.to_ascii_lowercase())
        .collect();

    for needle in [
        SECRET_PATH,
        SECRET_QUERY,
        SECRET_AUTH,
        SECRET_HDR_NAME,
        SECRET_HDR_VAL,
        SECRET_INIT_ID,
        SECRET_EVENT_ID_1,
        SECRET_EVENT_ID_2,
        SECRET_EVENT_NAME_1,
        SECRET_EVENT_NAME_2,
        SECRET_DATA_1,
        SECRET_DATA_2,
        SECRET_COMMENT,
        SECRET_REFUSED_PATH,
        SECRET_REFUSED_AUTH,
        SECRET_REFUSED_ID,
        SECRET_OVERLONG_EVENT_DATA,
        SECRET_SERVER_OVERLONG_ID,
        SECRET_CALLER_OVERLONG_ID,
    ] {
        let needle_lower = needle.to_ascii_lowercase();
        assert!(
            lowered.iter().all(|entry| !entry.contains(&needle_lower)),
            "SSE log, trace, or Debug leaked sensitive data ({needle}): {all_captured:#?}"
        );
    }
}
