//! Logging and privacy tests for `HttpClient::read_event_stream` and stream size limits:
//! - a response's `sse-stream` group has `caller`, no `host` value, no `sse-connect` child,
//!   and its terminal `DEBUG` `result` (`ended`, `closed`, `failed`, `refused`, `cancelled`);
//! - a failed body and a silent body each emit exactly one `WARN` in total, in `http-request`
//!   (never duplicated in `sse-stream`);
//! - an oversized line emits exactly one `WARN` in `sse-stream` with fixed text;
//! - invalid SSE/WebSocket limits emit `INFO` with fixed reason, no `WARN`, and `result=refused`;
//! - planted URL path, query, header, id, event name, data, comment, and POST body appear
//!   nowhere in any diagnostic record, trace event, span field, `Debug`, or `Display`.

#[path = "support/http_trace.rs"]
mod http_trace;
#[path = "support/sse.rs"]
#[allow(dead_code)]
mod sse_support;
#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;
#[path = "support/websocket_peer.rs"]
#[allow(dead_code)]
mod ws_peer;

use http_trace::{
    assert_absent_ci, field_value, line_field, render_filtered, wait_for_groups_closed,
};
use sse_support::{SseServer, async_body_from_tokio, scripted_body, sse_response, write_sse_head};
use std::{
    io::Write as _,
    sync::{Mutex, mpsc},
    time::Duration,
};
use ws_peer::block_on_timeout;
use yard_http::{
    BodyIdleTimeout, EventStreamError, EventStreamOptions, HttpClient, LoopbackCapability,
    NetworkSettings, StreamScope, WebSocketError, WebSocketOptions,
    http_client::{AsyncBody, HttpClient as _, Request, StatusCode},
};
use yard_log_capture::{DiagnosticRecord, TraceGroup, TraceLine, capture_logs_on_all_threads};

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

fn yard_records(trace: &yard_log_capture::Trace) -> Vec<DiagnosticRecord> {
    trace
        .records()
        .into_iter()
        .filter(|d| d.target.starts_with("yard_http"))
        .collect()
}

fn assert_no_errors(diags: &[DiagnosticRecord], lines: &[TraceLine]) {
    assert!(
        diags.iter().all(|d| d.level != log::Level::Error),
        "unexpected diagnostic ERROR: {diags:#?}"
    );
    assert!(
        lines.iter().all(|e| e.level != tracing::Level::ERROR),
        "unexpected trace ERROR: {lines:#?}"
    );
}

fn assert_response_sse_group(
    groups: &[TraceGroup],
    lines: &[TraceLine],
    expected_caller: &str,
    expected_result: &str,
) -> u64 {
    let stream_spans: Vec<_> = groups.iter().filter(|s| s.name == "sse-stream").collect();
    assert_eq!(
        stream_spans.len(),
        1,
        "expected exactly one `sse-stream` span: {groups:#?}"
    );
    let stream = stream_spans[0];
    assert_eq!(stream.level, tracing::Level::INFO);
    assert_eq!(
        field_value(stream, "caller"),
        Some(expected_caller),
        "`sse-stream` missing caller: {stream:?}"
    );
    assert!(
        field_value(stream, "host").is_none_or(str::is_empty),
        "response `sse-stream` must carry no host value: {stream:?}"
    );
    assert!(
        groups.iter().all(|s| s.name != "sse-connect"),
        "response `sse-stream` must have no `sse-connect` child: {groups:#?}"
    );

    let terminals: Vec<_> = lines
        .iter()
        .filter(|e| {
            e.target.starts_with("yard_http")
                && e.group == Some(stream.id)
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
        line_field(terminals[0], "result"),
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

    let mut all_lines = Vec::new();

    // 1. Ended POST response stream: caller set, no host, no sse-connect, trace recv/event, zero WARNs.
    capture_logs_on_all_threads(|trace| {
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
        wait_for_groups_closed(trace, &[("sse-stream", 1)], WAIT);
        let groups = trace.groups();
        let lines = trace.lines();
        let diags = yard_records(trace);
        all_lines.extend(render_filtered(&groups, &lines, &diags));
        assert_no_errors(&diags, &lines);
        assert!(
            diags.is_empty(),
            "successful POST SSE must emit no diagnostics: {diags:#?}"
        );
        let stream_id = assert_response_sse_group(&groups, &lines, "sse-resp-log-ext", "ended");
        let traces: Vec<_> = lines
            .iter()
            .filter(|e| e.group == Some(stream_id) && e.level == tracing::Level::TRACE)
            .collect();
        assert_eq!(traces.len(), 1, "expected one TRACE event: {traces:#?}");
        assert!(traces[0].message.is_empty());
        assert_eq!(line_field(traces[0], "direction"), Some("recv"));
        assert_eq!(line_field(traces[0], "kind"), Some("event"));
        assert_eq!(traces[0].fields.len(), 2);
    });

    // 2. Closed and cancelled response streams.
    capture_logs_on_all_threads(|trace| {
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
        wait_for_groups_closed(trace, &[("sse-stream", 1)], WAIT);
        let groups = trace.groups();
        let lines = trace.lines();
        let diags = yard_records(trace);
        all_lines.extend(render_filtered(&groups, &lines, &diags));
        assert_no_errors(&diags, &lines);
        assert!(diags.is_empty());
        assert_response_sse_group(&groups, &lines, "sse-resp-log-ext", "closed");
    });

    capture_logs_on_all_threads(|trace| {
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
        wait_for_groups_closed(trace, &[("sse-stream", 1)], WAIT);
        let groups = trace.groups();
        let lines = trace.lines();
        let diags = yard_records(trace);
        all_lines.extend(render_filtered(&groups, &lines, &diags));
        assert_no_errors(&diags, &lines);
        assert!(diags.is_empty());
        assert_response_sse_group(&groups, &lines, "sse-resp-log-ext", "cancelled");
    });

    // 3. Failed body: exactly one WARN in total, in `http-request` (not in `sse-stream`).
    capture_logs_on_all_threads(|trace| {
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
        wait_for_groups_closed(trace, &[("sse-stream", 1)], WAIT);
        let groups = trace.groups();
        let lines = trace.lines();
        let diags = yard_records(trace);
        all_lines.extend(render_filtered(&groups, &lines, &diags));
        assert_no_errors(&diags, &lines);
        assert_response_sse_group(&groups, &lines, "sse-resp-log-ext", "failed");
        let http_span = groups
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
        let trace_warns: Vec<_> = lines
            .iter()
            .filter(|e| e.level == tracing::Level::WARN)
            .collect();
        assert!(
            trace_warns.is_empty(),
            "failed body must not emit a duplicate trace WARN: {trace_warns:#?}"
        );
        assert_eq!(
            warns[0].group,
            Some(http_span.id),
            "failed body WARN must be inside `http-request`, not `sse-stream`: {warns:#?}"
        );
    });

    // 4. Silent body: exactly one WARN in total, in `http-request` (not in `sse-stream`).
    capture_logs_on_all_threads(|trace| {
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
        wait_for_groups_closed(trace, &[("sse-stream", 1)], WAIT);
        let groups = trace.groups();
        let lines = trace.lines();
        let diags = yard_records(trace);
        all_lines.extend(render_filtered(&groups, &lines, &diags));
        assert_no_errors(&diags, &lines);
        assert_response_sse_group(&groups, &lines, "sse-resp-log-ext", "failed");
        let http_span = groups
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
        let trace_warns: Vec<_> = lines
            .iter()
            .filter(|e| e.level == tracing::Level::WARN)
            .collect();
        assert!(
            trace_warns.is_empty(),
            "silent body must not emit a duplicate trace WARN: {trace_warns:#?}"
        );
        assert_eq!(
            warns[0].group,
            Some(http_span.id),
            "silent body WARN must be inside `http-request`, not `sse-stream`: {warns:#?}"
        );
    });

    // 5. Oversized line: exactly one WARN in `sse-stream`.
    capture_logs_on_all_threads(|trace| {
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
        wait_for_groups_closed(trace, &[("sse-stream", 1)], WAIT);
        let groups = trace.groups();
        let lines = trace.lines();
        let diags = yard_records(trace);
        all_lines.extend(render_filtered(&groups, &lines, &diags));
        assert_no_errors(&diags, &lines);
        let stream_id = assert_response_sse_group(&groups, &lines, "sse-resp-log-ext", "failed");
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
        let trace_warns: Vec<_> = lines
            .iter()
            .filter(|e| e.level == tracing::Level::WARN)
            .collect();
        assert!(
            trace_warns.is_empty(),
            "oversized line must not emit a duplicate trace WARN: {trace_warns:#?}"
        );
        assert_eq!(
            warns[0].group,
            Some(stream_id),
            "oversized line WARN must be inside `sse-stream`: {warns:#?}"
        );
    });

    // 6. Invalid SSE limits (response and GET): INFO refusal, no WARN, result=refused.
    for bad_limit in [0, MAX_LIMIT + 1] {
        capture_logs_on_all_threads(|trace| {
            let response = sse_response(
                StatusCode::OK,
                &[("content-type", "text/event-stream")],
                AsyncBody::empty(),
            );
            let err = client
                .read_event_stream(response, bad_limit)
                .expect_err("invalid response limit must be refused");
            assert_eq!(err, EventStreamError::InvalidLimit);
            wait_for_groups_closed(trace, &[("sse-stream", 1)], WAIT);
            let groups = trace.groups();
            let lines = trace.lines();
            let diags = yard_records(trace);
            all_lines.extend(render_filtered(&groups, &lines, &diags));
            assert_no_errors(&diags, &lines);
            assert!(
                diags.iter().all(|d| d.level != log::Level::Warn),
                "invalid limit ({bad_limit}) must emit no WARN: {diags:#?}"
            );
            let stream_id =
                assert_response_sse_group(&groups, &lines, "sse-resp-log-ext", "refused");
            assert!(
                lines.iter().any(|e| {
                    e.group == Some(stream_id)
                        && e.level == tracing::Level::INFO
                        && line_field(e, "reason") == Some("invalid SSE size limit")
                }),
                "expected INFO refusal with fixed reason for invalid limit {bad_limit}: {lines:#?}"
            );
        });

        capture_logs_on_all_threads(|trace| {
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
            wait_for_groups_closed(trace, &[("sse-stream", 1)], WAIT);
            let groups = trace.groups();
            let lines = trace.lines();
            let diags = yard_records(trace);
            all_lines.extend(render_filtered(&groups, &lines, &diags));
            assert_no_errors(&diags, &lines);
            assert!(
                diags.iter().all(|d| d.level != log::Level::Warn),
                "invalid GET limit ({bad_limit}) must emit no WARN: {diags:#?}"
            );
            let stream_spans: Vec<_> = groups.iter().filter(|s| s.name == "sse-stream").collect();
            assert_eq!(stream_spans.len(), 1);
            assert!(groups.iter().all(|s| s.name != "sse-connect"));
            assert!(lines.iter().any(|e| {
                e.group == Some(stream_spans[0].id)
                    && e.level == tracing::Level::INFO
                    && line_field(e, "reason") == Some("invalid SSE size limit")
            }));
            assert!(lines.iter().any(|e| {
                e.group == Some(stream_spans[0].id)
                    && e.level == tracing::Level::DEBUG
                    && line_field(e, "result") == Some("refused")
            }));
        });
    }

    // 7. Invalid WebSocket limits: INFO refusal, no WARN, result=refused.
    for bad_limit in [0, MAX_LIMIT + 1] {
        capture_logs_on_all_threads(|trace| {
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
            wait_for_groups_closed(trace, &[("websocket-connection", 1)], WAIT);
            let groups = trace.groups();
            let lines = trace.lines();
            let diags = yard_records(trace);
            all_lines.extend(render_filtered(&groups, &lines, &diags));
            assert_no_errors(&diags, &lines);
            assert!(
                diags.iter().all(|d| d.level != log::Level::Warn),
                "invalid WS limit ({bad_limit}) must emit no WARN: {diags:#?}"
            );
            let ws_spans: Vec<_> = groups
                .iter()
                .filter(|s| s.name == "websocket-connection")
                .collect();
            assert_eq!(ws_spans.len(), 1);
            assert!(lines.iter().any(|e| {
                e.group == Some(ws_spans[0].id)
                    && e.level == tracing::Level::INFO
                    && line_field(e, "reason") == Some("invalid WebSocket size limit")
            }));
            assert!(lines.iter().any(|e| {
                e.group == Some(ws_spans[0].id)
                    && e.level == tracing::Level::DEBUG
                    && line_field(e, "result") == Some("refused")
            }));
        });
    }

    // 8. Privacy sweep across all captured lines and error formatting.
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
    assert_absent_ci(
        &all_lines,
        &[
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
        ],
        "sensitive value leaked into logs",
    );
}
