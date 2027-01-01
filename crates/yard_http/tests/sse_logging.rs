//! Lifecycle and diagnostic logging tests for the `yard_http` SSE client:
//! - `sse-stream{caller, host}` lives from open until the subscription ends and closes cleanly;
//! - each attempt opens a child `sse-connect{attempt}` span under `sse-stream` that closes
//!   when the attempt finishes;
//! - `sse-stream` ends with a single terminal `DEBUG` line carrying `result` (`ended`,
//!   `closed`, `failed`, `refused`, `cancelled`);
//! - received SSE events log at `TRACE` with only `direction` (`recv`) and `kind` (`event`);
//! - no URL path or query, header, event id, event name, data, or comment appears in any
//!   log line, trace event, span, `Debug` of public types, or formatted error;
//! - refused TLS certificates produce exactly one sanitized diagnostic `WARN` and no `ERROR`.

#[path = "support/http_trace.rs"]
mod http_trace;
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

use http_trace::{
    assert_absent_ci, field_value, filter_groups, filter_lines, filter_records, line_field,
    render_filtered, wait_for_groups_closed,
};
use sse_support::{SseServer, write_204, write_sse_head};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::mpsc,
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
use yard_log_capture::{
    DiagnosticRecord, Trace, TraceGroup, TraceLine, capture_logs_on_all_threads,
};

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

fn take_filtered(
    trace: &Trace,
    all_captured: &mut Vec<String>,
) -> (Vec<TraceGroup>, Vec<TraceLine>, Vec<DiagnosticRecord>) {
    let groups = filter_groups(trace.groups(), true);
    let lines = filter_lines(trace.lines(), true);
    let diags = filter_records(trace.records(), true);
    all_captured.extend(render_filtered(&groups, &lines, &diags));
    (groups, lines, diags)
}

fn assert_sse_group(
    groups: &[TraceGroup],
    lines: &[TraceLine],
    expected_caller: &str,
    expected_host: &str,
    expected_attempts: u32,
    expected_result: &str,
) -> (u64, Vec<u64>) {
    let stream_spans: Vec<_> = groups.iter().filter(|s| s.name == "sse-stream").collect();
    assert_eq!(
        stream_spans.len(),
        1,
        "expected exactly one `sse-stream` span: {groups:#?}"
    );
    let stream_span = stream_spans[0];
    assert_eq!(stream_span.level, tracing::Level::INFO);
    assert_eq!(
        field_value(stream_span, "caller"),
        Some(expected_caller),
        "`sse-stream` missing caller: {stream_span:?}"
    );
    assert_eq!(
        field_value(stream_span, "host"),
        Some(expected_host),
        "`sse-stream` missing host: {stream_span:?}"
    );

    let connect_spans: Vec<_> = groups.iter().filter(|s| s.name == "sse-connect").collect();
    assert_eq!(
        connect_spans.len(),
        expected_attempts as usize,
        "expected {expected_attempts} `sse-connect` child spans: {groups:#?}"
    );
    let mut connect_ids = Vec::with_capacity(connect_spans.len());
    for (idx, span) in connect_spans.iter().enumerate() {
        let expected_attempt = (idx + 1).to_string();
        assert_eq!(span.level, tracing::Level::INFO);
        assert_eq!(
            span.parent,
            Some(stream_span.id),
            "`sse-connect` attempt {expected_attempt} must be a direct child of `sse-stream`: {span:?}"
        );
        assert_eq!(
            field_value(span, "attempt"),
            Some(expected_attempt.as_str()),
            "`sse-connect` missing `attempt={expected_attempt}`: {span:?}"
        );
        connect_ids.push(span.id);
    }

    let terminal_debugs: Vec<_> = lines
        .iter()
        .filter(|e| {
            e.target.starts_with("yard_http")
                && e.group == Some(stream_span.id)
                && e.level == tracing::Level::DEBUG
                && e.fields.contains_key("result")
        })
        .collect();
    assert_eq!(
        terminal_debugs.len(),
        1,
        "`sse-stream` ({expected_result}) must emit exactly one terminal DEBUG line with `result`: {terminal_debugs:#?}"
    );
    assert_eq!(
        line_field(terminal_debugs[0], "result"),
        Some(expected_result),
        "terminal DEBUG line missing `result={expected_result}`: {:#?}",
        terminal_debugs[0]
    );

    (stream_span.id, connect_ids)
}

fn assert_single_limit_warn(
    diags: &[DiagnosticRecord],
    lines: &[TraceLine],
    stream_span_id: u64,
    expected_message: &str,
) {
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
    assert_eq!(
        warns[0].group,
        Some(stream_span_id),
        "diagnostic WARN must sit in the sse-stream span: {warns:#?}"
    );
    let other_notices: Vec<_> = lines
        .iter()
        .filter(|e| matches!(e.level, tracing::Level::INFO | tracing::Level::WARN))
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
        lines.iter().all(|e| e.level != tracing::Level::ERROR),
        "limit break must never emit trace ERROR: {lines:#?}"
    );
}

#[test]
fn sse_stream_groups_attempts_traces_and_privacy() {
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
    let mut all_captured = Vec::new();

    // 1. `ended`: 3-attempt reconnect stream (event 1 -> EOF -> event 2 -> EOF -> 204).
    capture_logs_on_all_threads(|trace| {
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
        wait_for_groups_closed(trace, &[("sse-stream", 1), ("sse-connect", 3)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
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
                    && (e.group == Some(stream_span_id)
                        || e.group.is_some_and(|id| connect_ids.contains(&id)))
            })
            .collect();
        let recv_events: Vec<_> = trace_events
            .iter()
            .filter(|e| {
                line_field(e, "direction") == Some("recv") && line_field(e, "kind") == Some("event")
            })
            .collect();
        assert_eq!(
            recv_events.len(),
            2,
            "two received SSE events must emit exactly 2 TRACE lines with direction=recv kind=event: {trace_events:#?}"
        );
        for event in &trace_events {
            assert_eq!(
                event.fields.len(),
                2,
                "SSE TRACE event must carry only direction and kind fields: {event:#?}"
            );
            assert!(
                event.fields.contains_key("direction") && event.fields.contains_key("kind"),
                "SSE TRACE event must carry direction and kind only: {event:#?}"
            );
        }
    });

    // 2. `closed`: owner calls `close()` after receiving an event.
    capture_logs_on_all_threads(|trace| {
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
        wait_for_groups_closed(trace, &[("sse-stream", 1), ("sse-connect", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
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
    });

    // 3a. `failed`: body read transport failure -> sanitized WARN, zero ERROR.
    capture_logs_on_all_threads(|trace| {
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
        wait_for_groups_closed(trace, &[("sse-stream", 1), ("sse-connect", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 1, "failed");
        assert!(
            diags.iter().any(|d| d.level == log::Level::Warn),
            "transport failure must emit a sanitized diagnostic WARN: {diags:#?}"
        );
        assert!(diags.iter().all(|d| d.level != log::Level::Error));
        assert!(events.iter().all(|e| e.level != tracing::Level::ERROR));
    });

    // 3b. `failed`: over-limit SSE line.
    capture_logs_on_all_threads(|trace| {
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
        wait_for_groups_closed(trace, &[("sse-stream", 1), ("sse-connect", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        let (stream_span_id, _) =
            assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 1, "failed");
        assert_single_limit_warn(
            &diags,
            &events,
            stream_span_id,
            "SSE line exceeds the size limit",
        );
    });

    // 3b2. `failed`: over-limit SSE event.
    capture_logs_on_all_threads(|trace| {
        {
            let mut stream = block_on_timeout(
                client.open_event_stream(
                    EventStreamOptions::new(server.http_url("/over-limit-event"))
                        .loopback(cap.clone()),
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
        wait_for_groups_closed(trace, &[("sse-stream", 1), ("sse-connect", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        let (stream_span_id, _) =
            assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 1, "failed");
        assert_single_limit_warn(
            &diags,
            &events,
            stream_span_id,
            "SSE event exceeds the size limit",
        );
    });

    // 3b3. `failed`: over-limit SSE id from server.
    capture_logs_on_all_threads(|trace| {
        {
            let mut stream = block_on_timeout(
                client.open_event_stream(
                    EventStreamOptions::new(server.http_url("/over-limit-id"))
                        .loopback(cap.clone()),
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
        wait_for_groups_closed(trace, &[("sse-stream", 1), ("sse-connect", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        let (stream_span_id, _) =
            assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 1, "failed");
        assert_single_limit_warn(
            &diags,
            &events,
            stream_span_id,
            "SSE ID exceeds the size limit",
        );
    });

    // 3c. `failed`: untrusted TLS certificate -> exactly one sanitized WARN and zero ERROR.
    let tls_server = TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], |_req, stream| {
        write_http_response(
            stream,
            "200 OK",
            &[("Content-Type", "text/event-stream")],
            b"",
        );
    });
    capture_logs_on_all_threads(|trace| {
        {
            let err = block_on_timeout(
                client
                    .open_event_stream(EventStreamOptions::new(tls_server.https_url("/untrusted"))),
                WAIT,
            )
            .unwrap()
            .expect_err("untrusted TLS cert must fail");
            assert_eq!(err, EventStreamError::Tls);
            formatted_public_types.push(format!("{err} | {err:?}"));
        }
        wait_for_groups_closed(trace, &[("sse-stream", 1), ("sse-connect", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 1, "failed");
        let warn_count = diags.iter().filter(|d| d.level == log::Level::Warn).count();
        assert_eq!(
            warn_count, 1,
            "refused TLS certificate must emit exactly one sanitized diagnostic WARN, got {warn_count}: {diags:#?}"
        );
        assert!(diags.iter().all(|d| d.level != log::Level::Error));
        assert!(events.iter().all(|e| e.level != tracing::Level::ERROR));
    });

    // 4a. `refused`: disallowed `http://` without capability -> INFO refusal, 0 `sse-connect` spans.
    capture_logs_on_all_threads(|trace| {
        {
            let err = block_on_timeout(
                client.open_event_stream(
                    EventStreamOptions::new(format!(
                        "http://{}/{SECRET_REFUSED_PATH}",
                        server.addr
                    ))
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
        wait_for_groups_closed(trace, &[("sse-stream", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 0, "refused");
        assert!(
            events.iter().any(|e| {
                e.target.starts_with("yard_http")
                    && e.level == tracing::Level::INFO
                    && (!e.fields.is_empty() || !e.message.is_empty())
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
    });

    // 4b. `refused`: wrong Content-Type -> INFO refusal, 1 `sse-connect` span.
    capture_logs_on_all_threads(|trace| {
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
        wait_for_groups_closed(trace, &[("sse-stream", 1), ("sse-connect", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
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
    });

    // 4c. `refused`: caller-supplied `last_event_id` over 4 KiB -> exactly one INFO refusal.
    capture_logs_on_all_threads(|trace| {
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
        wait_for_groups_closed(trace, &[("sse-stream", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        let (refused_id_span, _) =
            assert_sse_group(&spans, &events, "sse-log-ext", "127.0.0.1", 0, "refused");
        let info_refusals: Vec<_> = events
            .iter()
            .filter(|e| e.group == Some(refused_id_span) && e.level == tracing::Level::INFO)
            .collect();
        assert_eq!(
            info_refusals.len(),
            1,
            "over-long caller last_event_id must log exactly one INFO refusal: {events:#?}"
        );
        assert_eq!(
            line_field(info_refusals[0], "reason"),
            Some("SSE ID exceeds the size limit"),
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
    });

    // 5a. `cancelled`: owner drops an open stream without calling `close()`.
    capture_logs_on_all_threads(|trace| {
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
        wait_for_groups_closed(trace, &[("sse-stream", 1), ("sse-connect", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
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
    });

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

    capture_logs_on_all_threads(|trace| {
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
        wait_for_groups_closed(trace, &[("sse-stream", 1), ("sse-connect", 1)], WAIT);
        let _ = done_tx.send(());
        silent_server.join().unwrap();

        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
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
    });

    // 6. Privacy sweep across every captured log/trace/span line and Debug/Display of public types.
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

    assert_absent_ci(
        &all_captured,
        &[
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
        ],
        "SSE log, trace, or Debug leaked sensitive data",
    );
}
