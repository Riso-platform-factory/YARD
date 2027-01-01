//! Logging and privacy tests for `HttpClient::read_event_stream` and stream size limits:
//! - a response's `sse-stream` group has `caller`, no `host` value, no `sse-connect` child,
//!   and its terminal `DEBUG` `result` (`ended`, `closed`, `failed`, `refused`, `cancelled`);
//! - a failed body and a silent body each emit exactly one `WARN` in total, in `http-request`
//!   (never duplicated in `sse-stream`);
//! - an oversized line emits exactly one `WARN` in `sse-stream` with fixed text;
//! - invalid SSE/WebSocket limits emit `INFO` with fixed reason, no `WARN`, and `result=refused`;
//! - planted URL path, query, header, id, event name, data, comment, and POST body appear
//!   nowhere in any diagnostic record, trace event, span field, `Debug`, or `Display`.
//!
//! Installs a process-wide `log` logger and `tracing` subscriber before `main` via
//! `#[ctor::ctor(unsafe)]` so worker threads are captured; alone in its binary.

#[path = "support/sse.rs"]
#[allow(dead_code)]
mod sse_support;
#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;
#[path = "support/websocket_peer.rs"]
#[allow(dead_code)]
mod ws_peer;

use sse_support::{SseServer, async_body_from_tokio, scripted_body, sse_response, write_sse_head};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    io::Write as _,
    sync::{Condvar, Mutex, mpsc},
    time::{Duration, Instant},
};
use ws_peer::block_on_timeout;
use yard_http::{
    BodyIdleTimeout, EventStreamError, EventStreamOptions, HttpClient, LoopbackCapability,
    NetworkSettings, StreamScope, WebSocketError, WebSocketOptions,
    http_client::{AsyncBody, HttpClient as _, Request, StatusCode},
};

const WAIT: Duration = Duration::from_secs(5);
const DEFAULT_EVENT_LIMIT: usize = 256 * 1024;
const MAX_LIMIT: usize = 16 * 1024 * 1024;

const SECRET_PATH: &str = "secret-resp-path-01";
const SECRET_QUERY: &str = "tok=secret-resp-query-02";
const SECRET_HDR_NAME: &str = "x-secret-resp-hdr";
const SECRET_HDR_VAL: &str = "secret-resp-hdr-val-03";
const SECRET_POST_BODY: &str = "secret-resp-post-body-04";
const SECRET_ID: &str = "secret-resp-event-id-05";
const SECRET_EVENT_NAME: &str = "secret-resp-event-name-06";
const SECRET_DATA: &str = "secret-resp-event-data-07";
const SECRET_COMMENT: &str = "secret-resp-comment-08";
const SECRET_OVERLONG_LINE: &str = "secret-resp-overlong-line-09";
const SECRET_WS_PATH: &str = "secret-ws-limit-path-10";

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    name: &'static str,
    level: tracing::Level,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    target: String,
    span_id: Option<u64>,
    level: tracing::Level,
    message: String,
    fields: BTreeMap<String, String>,
    bridged: bool,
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
struct FieldMap(BTreeMap<String, String>);

impl tracing::field::Visit for FieldMap {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(
            field.name().to_owned(),
            format!("{value:?}").trim_matches('"').to_owned(),
        );
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_http")
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let message = record.args().to_string();
        let span_id = ENTERED.with(|stack| stack.borrow().last().copied());
        let trace_level = match record.level() {
            log::Level::Error => tracing::Level::ERROR,
            log::Level::Warn => tracing::Level::WARN,
            log::Level::Info => tracing::Level::INFO,
            log::Level::Debug => tracing::Level::DEBUG,
            log::Level::Trace => tracing::Level::TRACE,
        };
        let (lock, cvar) = &CAPTURED;
        let mut c = lock.lock().unwrap_or_else(|e| e.into_inner());
        c.diagnostics.push(DiagnosticRecord {
            level: record.level(),
            message: message.clone(),
        });
        c.events.push(EventRecord {
            target: record.target().to_owned(),
            span_id,
            level: trace_level,
            message: message.clone(),
            fields: BTreeMap::new(),
            bridged: true,
        });
        c.all_lines.push(format!(
            "LOG {:?} {} {message}",
            record.level(),
            record.target()
        ));
        cvar.notify_all();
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

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = FieldMap::default();
        attributes.record(&mut fields);
        let (lock, cvar) = &CAPTURED;
        let mut c = lock.lock().unwrap_or_else(|e| e.into_inner());
        let id = c.spans_by_id.len() as u64 + 1;
        let meta = attributes.metadata();
        let line = format!("SPAN {} {} {:?}", meta.target(), meta.name(), fields.0);
        c.spans_by_id.insert(
            id,
            SpanRecord {
                id,
                name: meta.name(),
                level: *meta.level(),
                fields: fields.0,
            },
        );
        if meta.target().starts_with("yard_http") {
            c.yard_span_ids.push(id);
        }
        c.all_lines.push(line);
        cvar.notify_all();
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, id: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = FieldMap::default();
        values.record(&mut fields);
        let (lock, _) = &CAPTURED;
        let mut c = lock.lock().unwrap_or_else(|e| e.into_inner());
        c.all_lines
            .push(format!("RECORD {} {:?}", id.into_u64(), fields.0));
        if let Some(span) = c.spans_by_id.get_mut(&id.into_u64()) {
            span.fields.extend(fields.0);
        }
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = FieldMap::default();
        event.record(&mut fields);
        let message = fields.0.remove("message").unwrap_or_default();
        let span_id = event.parent().map(|p| p.into_u64()).or_else(|| {
            if event.is_contextual() {
                ENTERED.with(|stack| stack.borrow().last().copied())
            } else {
                None
            }
        });
        let meta = event.metadata();
        let line = format!(
            "EVENT {:?} {} {} {:?}",
            meta.level(),
            meta.target(),
            message,
            fields.0
        );
        let (lock, cvar) = &CAPTURED;
        let mut c = lock.lock().unwrap_or_else(|e| e.into_inner());
        c.events.push(EventRecord {
            target: meta.target().to_owned(),
            span_id,
            level: *meta.level(),
            message,
            fields: fields.0,
            bridged: false,
        });
        c.all_lines.push(line);
        cvar.notify_all();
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
        let (lock, cvar) = &CAPTURED;
        let mut c = lock.lock().unwrap_or_else(|e| e.into_inner());
        c.closed_span_ids.insert(id.into_u64());
        cvar.notify_all();
        true
    }
}

#[ctor::ctor(unsafe)]
fn install_capture() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
    let _ = tracing::subscriber::set_global_default(Trace);
}

fn take_step() -> (Vec<SpanRecord>, Vec<EventRecord>, Vec<DiagnosticRecord>) {
    let mut c = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
    let ids = std::mem::take(&mut c.yard_span_ids);
    let spans = ids
        .into_iter()
        .filter_map(|id| c.spans_by_id.get(&id).cloned())
        .collect();
    let events = std::mem::take(&mut c.events);
    let diagnostics = std::mem::take(&mut c.diagnostics);
    (spans, events, diagnostics)
}

fn wait_for_spans_closed(name: &'static str, expected: usize, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    let mut c = CAPTURED.0.lock().unwrap_or_else(|e| e.into_inner());
    let done = |c: &Captured| {
        let matching: Vec<_> = c
            .yard_span_ids
            .iter()
            .filter(|id| c.spans_by_id.get(id).is_some_and(|s| s.name == name))
            .collect();
        matching.len() >= expected && matching.iter().all(|id| c.closed_span_ids.contains(id))
    };
    while !done(&c) {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            panic!("timed out waiting for {expected} `{name}` span(s) to close");
        };
        let (guard, result) = CAPTURED
            .1
            .wait_timeout(c, remaining)
            .unwrap_or_else(|e| e.into_inner());
        c = guard;
        if result.timed_out() && !done(&c) {
            panic!("timed out waiting for {expected} `{name}` span(s) to close");
        }
    }
}

fn assert_no_errors(diags: &[DiagnosticRecord], events: &[EventRecord]) {
    assert!(
        diags.iter().all(|d| d.level != log::Level::Error),
        "unexpected diagnostic ERROR: {diags:#?}"
    );
    assert!(
        events.iter().all(|e| e.level != tracing::Level::ERROR),
        "unexpected trace ERROR: {events:#?}"
    );
}

fn assert_response_sse_group(
    spans: &[SpanRecord],
    events: &[EventRecord],
    expected_caller: &str,
    expected_result: &str,
) -> u64 {
    let stream_spans: Vec<_> = spans.iter().filter(|s| s.name == "sse-stream").collect();
    assert_eq!(
        stream_spans.len(),
        1,
        "expected exactly one `sse-stream` span: {spans:#?}"
    );
    let stream = stream_spans[0];
    assert_eq!(stream.level, tracing::Level::INFO);
    assert_eq!(
        stream.fields.get("caller").map(String::as_str),
        Some(expected_caller),
        "`sse-stream` missing caller: {stream:?}"
    );
    assert!(
        stream.fields.get("host").is_none_or(String::is_empty),
        "response `sse-stream` must carry no host value: {stream:?}"
    );
    assert!(
        spans.iter().all(|s| s.name != "sse-connect"),
        "response `sse-stream` must have no `sse-connect` child: {spans:#?}"
    );

    let terminals: Vec<_> = events
        .iter()
        .filter(|e| {
            e.target.starts_with("yard_http")
                && e.span_id == Some(stream.id)
                && e.level == tracing::Level::DEBUG
                && e.fields.contains_key("result")
        })
        .collect();
    assert_eq!(
        terminals.len(),
        1,
        "expected one terminal DEBUG result in `sse-stream`: {terminals:#?}"
    );
    assert_eq!(
        terminals[0].fields.get("result").map(String::as_str),
        Some(expected_result),
        "unexpected terminal result: {:#?}",
        terminals[0]
    );
    stream.id
}

fn post(
    client: &HttpClient,
    url: &str,
    idle: Option<BodyIdleTimeout>,
) -> yard_http::http_client::Response<AsyncBody> {
    let mut request = Request::builder()
        .method("POST")
        .uri(url)
        .header(SECRET_HDR_NAME, SECRET_HDR_VAL)
        .body(AsyncBody::from(SECRET_POST_BODY.to_owned()))
        .unwrap();
    if let Some(idle) = idle {
        request.extensions_mut().insert(idle);
    }
    block_on_timeout(client.send(request), WAIT)
        .expect("POST timed out")
        .expect("POST succeeded")
}

#[test]
fn read_event_stream_and_invalid_limit_logging_and_privacy() {
    let client = HttpClient::new("ResponseSseLogTest/1.0", &NetworkSettings::default())
        .unwrap()
        .for_caller("sse-resp-log-ext");

    let (silent_tx, silent_rx) = mpsc::channel();
    let silent_rx = Mutex::new(silent_rx);
    let server = SseServer::start_with_body(move |_, req, _, stream| {
        let path = req.target.split('?').next().unwrap_or(&req.target);
        match path {
            p if p.ends_with("/ok") => {
                write_sse_head(stream, "text/event-stream", &[]);
                let body = format!(
                    ": {SECRET_COMMENT}\nevent: {SECRET_EVENT_NAME}\nid: {SECRET_ID}\ndata: {SECRET_DATA}\n\n"
                );
                let _ = stream.write_all(body.as_bytes());
                let _ = stream.flush();
            }
            p if p.ends_with("/broken") => {
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\nNOT-HEX\r\n",
                );
                let _ = stream.flush();
            }
            p if p.ends_with("/silent") => {
                write_sse_head(stream, "text/event-stream", &[]);
                let _ = stream.write_all(b"data: half\n\n");
                let _ = stream.flush();
                let _ = silent_rx.lock().unwrap().recv_timeout(WAIT);
            }
            p if p.ends_with("/overlong-line") => {
                write_sse_head(stream, "text/event-stream", &[]);
                let line = format!(
                    ":{SECRET_OVERLONG_LINE}{}\n\n",
                    "x".repeat(DEFAULT_EVENT_LIMIT + 16 - SECRET_OVERLONG_LINE.len())
                );
                let _ = stream.write_all(line.as_bytes());
                let _ = stream.flush();
            }
            other => panic!("unexpected path: {other}"),
        }
    });

    // 1. Ended POST response stream: caller set, no host, no sse-connect, trace recv/event, zero WARNs.
    take_step();
    {
        let url = format!("{}/{SECRET_PATH}/ok?{SECRET_QUERY}", server.http_url(""));
        let response = post(&client, &url, None);
        let mut stream = client
            .read_event_stream(response, DEFAULT_EVENT_LIMIT)
            .expect("POST SSE opens");
        let ev = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("event")
            .unwrap();
        assert_eq!(ev.data, SECRET_DATA);
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    }
    wait_for_spans_closed("sse-stream", 1, WAIT);
    let (spans, events, diags) = take_step();
    assert_no_errors(&diags, &events);
    assert!(
        diags.is_empty(),
        "successful POST SSE must emit no diagnostics: {diags:#?}"
    );
    let stream_id = assert_response_sse_group(&spans, &events, "sse-resp-log-ext", "ended");
    let traces: Vec<_> = events
        .iter()
        .filter(|e| e.span_id == Some(stream_id) && e.level == tracing::Level::TRACE)
        .collect();
    assert_eq!(traces.len(), 1, "expected one TRACE event: {traces:#?}");
    assert!(traces[0].message.is_empty());
    assert_eq!(
        traces[0].fields.get("direction").map(String::as_str),
        Some("recv")
    );
    assert_eq!(
        traces[0].fields.get("kind").map(String::as_str),
        Some("event")
    );
    assert_eq!(traces[0].fields.len(), 2);

    // 2. Closed and cancelled response streams.
    take_step();
    {
        let (body, sender) = scripted_body();
        let response = sse_response(
            StatusCode::OK,
            &[("content-type", "text/event-stream")],
            async_body_from_tokio(body),
        );
        let stream = client
            .read_event_stream(response, DEFAULT_EVENT_LIMIT)
            .expect("open closeable stream");
        assert!(sender.wait_polling(WAIT));
        stream.close();
        assert!(sender.wait_dropped(WAIT));
    }
    wait_for_spans_closed("sse-stream", 1, WAIT);
    let (spans, events, diags) = take_step();
    assert_no_errors(&diags, &events);
    assert!(diags.is_empty());
    assert_response_sse_group(&spans, &events, "sse-resp-log-ext", "closed");

    take_step();
    {
        let scope = StreamScope::default();
        let scoped = client.clone().with_stream_scope(scope.clone());
        let (body, sender) = scripted_body();
        let response = sse_response(
            StatusCode::OK,
            &[("content-type", "text/event-stream")],
            async_body_from_tokio(body),
        );
        let mut stream = scoped
            .read_event_stream(response, DEFAULT_EVENT_LIMIT)
            .expect("open cancellable stream");
        assert!(sender.wait_polling(WAIT));
        block_on_timeout(scope.cancel(), WAIT).expect("cancel scope");
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    }
    wait_for_spans_closed("sse-stream", 1, WAIT);
    let (spans, events, diags) = take_step();
    assert_no_errors(&diags, &events);
    assert!(diags.is_empty());
    assert_response_sse_group(&spans, &events, "sse-resp-log-ext", "cancelled");

    // 3. Failed body: exactly one WARN in total, in `http-request` (not in `sse-stream`).
    take_step();
    {
        let url = format!(
            "{}/{SECRET_PATH}/broken?{SECRET_QUERY}",
            server.http_url("")
        );
        let response = post(&client, &url, None);
        let mut stream = client
            .read_event_stream(response, DEFAULT_EVENT_LIMIT)
            .expect("open broken stream");
        let err = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("error item")
            .expect_err("expected Transport");
        assert_eq!(err, EventStreamError::Transport);
    }
    wait_for_spans_closed("sse-stream", 1, WAIT);
    let (spans, events, diags) = take_step();
    assert_no_errors(&diags, &events);
    assert_response_sse_group(&spans, &events, "sse-resp-log-ext", "failed");
    let http_span = spans
        .iter()
        .find(|s| s.name == "http-request")
        .expect("expected `http-request` span for broken body");
    let warns: Vec<_> = diags
        .iter()
        .filter(|d| d.level == log::Level::Warn)
        .collect();
    assert_eq!(
        warns.len(),
        1,
        "failed body must emit exactly one WARN in total: {diags:#?}"
    );
    let bridged_warns: Vec<_> = events
        .iter()
        .filter(|e| e.level == tracing::Level::WARN && e.bridged)
        .collect();
    assert_eq!(
        bridged_warns.len(),
        1,
        "failed body must emit exactly one bridged trace WARN: {events:#?}"
    );
    assert_eq!(
        bridged_warns[0].span_id,
        Some(http_span.id),
        "failed body WARN must be inside `http-request`, not `sse-stream`: {bridged_warns:#?}"
    );

    // 4. Silent body: exactly one WARN in total, in `http-request` (not in `sse-stream`).
    take_step();
    {
        let url = format!(
            "{}/{SECRET_PATH}/silent?{SECRET_QUERY}",
            server.http_url("")
        );
        let response = post(
            &client,
            &url,
            Some(BodyIdleTimeout(Some(Duration::from_millis(120)))),
        );
        let mut stream = client
            .read_event_stream(response, DEFAULT_EVENT_LIMIT)
            .expect("open silent stream");
        let first = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("first event")
            .unwrap();
        assert_eq!(first.data, "half");
        let err = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("timeout error")
            .expect_err("expected Timeout");
        assert_eq!(err, EventStreamError::Timeout);
    }
    let _ = silent_tx.send(());
    wait_for_spans_closed("sse-stream", 1, WAIT);
    let (spans, events, diags) = take_step();
    assert_no_errors(&diags, &events);
    assert_response_sse_group(&spans, &events, "sse-resp-log-ext", "failed");
    let http_span = spans
        .iter()
        .find(|s| s.name == "http-request")
        .expect("expected `http-request` span for silent body");
    let warns: Vec<_> = diags
        .iter()
        .filter(|d| d.level == log::Level::Warn)
        .collect();
    assert_eq!(
        warns.len(),
        1,
        "silent body must emit exactly one WARN in total: {diags:#?}"
    );
    let bridged_warns: Vec<_> = events
        .iter()
        .filter(|e| e.level == tracing::Level::WARN && e.bridged)
        .collect();
    assert_eq!(
        bridged_warns.len(),
        1,
        "silent body must emit exactly one bridged trace WARN: {events:#?}"
    );
    assert_eq!(
        bridged_warns[0].span_id,
        Some(http_span.id),
        "silent body WARN must be inside `http-request`, not `sse-stream`: {bridged_warns:#?}"
    );

    // 5. Oversized line: exactly one WARN in `sse-stream`.
    take_step();
    {
        let url = format!(
            "{}/{SECRET_PATH}/overlong-line?{SECRET_QUERY}",
            server.http_url("")
        );
        let response = post(&client, &url, None);
        let mut stream = client
            .read_event_stream(response, DEFAULT_EVENT_LIMIT)
            .expect("open overlong-line stream");
        let err = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("error item")
            .expect_err("expected LineTooLong");
        assert_eq!(err, EventStreamError::LineTooLong);
    }
    wait_for_spans_closed("sse-stream", 1, WAIT);
    let (spans, events, diags) = take_step();
    assert_no_errors(&diags, &events);
    let stream_id = assert_response_sse_group(&spans, &events, "sse-resp-log-ext", "failed");
    let warns: Vec<_> = diags
        .iter()
        .filter(|d| d.level == log::Level::Warn)
        .collect();
    assert_eq!(
        warns.len(),
        1,
        "oversized line must emit exactly one WARN: {diags:#?}"
    );
    assert_eq!(warns[0].message, "SSE line exceeds the size limit");
    let bridged_warns: Vec<_> = events
        .iter()
        .filter(|e| e.level == tracing::Level::WARN && e.bridged)
        .collect();
    assert_eq!(bridged_warns.len(), 1);
    assert_eq!(
        bridged_warns[0].span_id,
        Some(stream_id),
        "oversized line WARN must be inside `sse-stream`: {bridged_warns:#?}"
    );

    // 6. Invalid SSE limits (response and GET): INFO refusal, no WARN, result=refused.
    for bad_limit in [0, MAX_LIMIT + 1] {
        take_step();
        let response = sse_response(
            StatusCode::OK,
            &[("content-type", "text/event-stream")],
            AsyncBody::empty(),
        );
        let err = client
            .read_event_stream(response, bad_limit)
            .expect_err("invalid response limit must be refused");
        assert_eq!(err, EventStreamError::InvalidLimit);
        wait_for_spans_closed("sse-stream", 1, WAIT);
        let (spans, events, diags) = take_step();
        assert_no_errors(&diags, &events);
        assert!(
            diags.iter().all(|d| d.level != log::Level::Warn),
            "invalid limit ({bad_limit}) must emit no WARN: {diags:#?}"
        );
        let stream_id = assert_response_sse_group(&spans, &events, "sse-resp-log-ext", "refused");
        assert!(
            events.iter().any(|e| {
                e.span_id == Some(stream_id)
                    && e.level == tracing::Level::INFO
                    && e.fields.get("reason").map(String::as_str) == Some("invalid SSE size limit")
            }),
            "expected INFO refusal with fixed reason for invalid limit {bad_limit}: {events:#?}"
        );

        take_step();
        let cap = LoopbackCapability::new(server.addr).unwrap();
        let err = block_on_timeout(
            client.open_event_stream(
                EventStreamOptions::new(format!(
                    "{}/{SECRET_PATH}/ok?{SECRET_QUERY}",
                    server.http_url("")
                ))
                .loopback(cap)
                .max_event_bytes(bad_limit),
            ),
            WAIT,
        )
        .unwrap()
        .expect_err("invalid GET limit must be refused");
        assert_eq!(err, EventStreamError::InvalidLimit);
        wait_for_spans_closed("sse-stream", 1, WAIT);
        let (spans, events, diags) = take_step();
        assert_no_errors(&diags, &events);
        assert!(
            diags.iter().all(|d| d.level != log::Level::Warn),
            "invalid GET limit ({bad_limit}) must emit no WARN: {diags:#?}"
        );
        let stream_spans: Vec<_> = spans.iter().filter(|s| s.name == "sse-stream").collect();
        assert_eq!(stream_spans.len(), 1);
        assert!(spans.iter().all(|s| s.name != "sse-connect"));
        assert!(events.iter().any(|e| {
            e.span_id == Some(stream_spans[0].id)
                && e.level == tracing::Level::INFO
                && e.fields.get("reason").map(String::as_str) == Some("invalid SSE size limit")
        }));
        assert!(events.iter().any(|e| {
            e.span_id == Some(stream_spans[0].id)
                && e.level == tracing::Level::DEBUG
                && e.fields.get("result").map(String::as_str) == Some("refused")
        }));
    }

    // 7. Invalid WebSocket limits: INFO refusal, no WARN, result=refused.
    for bad_limit in [0, MAX_LIMIT + 1] {
        take_step();
        let err = block_on_timeout(
            client.connect_websocket(
                WebSocketOptions::new(format!("wss://ws.test/{SECRET_WS_PATH}?{SECRET_QUERY}"))
                    .max_message_bytes(bad_limit),
            ),
            WAIT,
        )
        .unwrap()
        .err()
        .expect("invalid WS limit must be refused");
        assert_eq!(err, WebSocketError::InvalidLimit);
        wait_for_spans_closed("websocket-connection", 1, WAIT);
        let (spans, events, diags) = take_step();
        assert_no_errors(&diags, &events);
        assert!(
            diags.iter().all(|d| d.level != log::Level::Warn),
            "invalid WS limit ({bad_limit}) must emit no WARN: {diags:#?}"
        );
        let ws_spans: Vec<_> = spans
            .iter()
            .filter(|s| s.name == "websocket-connection")
            .collect();
        assert_eq!(ws_spans.len(), 1);
        assert!(events.iter().any(|e| {
            e.span_id == Some(ws_spans[0].id)
                && e.level == tracing::Level::INFO
                && e.fields.get("reason").map(String::as_str)
                    == Some("invalid WebSocket size limit")
        }));
        assert!(events.iter().any(|e| {
            e.span_id == Some(ws_spans[0].id)
                && e.level == tracing::Level::DEBUG
                && e.fields.get("result").map(String::as_str) == Some("refused")
        }));
    }

    // 8. Privacy sweep across all captured lines and error formatting.
    let mut all_lines = CAPTURED
        .0
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .all_lines
        .clone();
    all_lines.push(format!(
        "{} | {:?}",
        EventStreamError::InvalidLimit,
        EventStreamError::InvalidLimit
    ));
    all_lines.push(format!(
        "{} | {:?}",
        WebSocketError::InvalidLimit,
        WebSocketError::InvalidLimit
    ));
    let lowered: Vec<String> = all_lines.iter().map(|s| s.to_ascii_lowercase()).collect();
    for needle in [
        SECRET_PATH,
        SECRET_QUERY,
        SECRET_HDR_NAME,
        SECRET_HDR_VAL,
        SECRET_POST_BODY,
        SECRET_ID,
        SECRET_EVENT_NAME,
        SECRET_DATA,
        SECRET_COMMENT,
        SECRET_OVERLONG_LINE,
        SECRET_WS_PATH,
    ] {
        let needle_lower = needle.to_ascii_lowercase();
        assert!(
            lowered.iter().all(|line| !line.contains(&needle_lower)),
            "sensitive value {needle:?} leaked into logs: {all_lines:#?}"
        );
    }
}
