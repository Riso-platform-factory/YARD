//! Lifecycle and diagnostic logging tests for the `yard_http` WebSocket client:
//! - `websocket-connection{caller, host}` lives from open until the connection ends, and
//!   closes cleanly on teardown;
//! - ends with a `DEBUG` line inside `websocket-connection` carrying `result` (`closed`,
//!   `peer-closed`, `failed`, `refused`, `cancelled`) and `close_code` when closed;
//! - messages, frames, pings, and pongs log at `TRACE` inside `websocket-connection` with
//!   direction (`send` / `recv`) and type (`text` / `binary` / `ping` / `pong` / `close`) only;
//! - no URL path, query, header, subprotocol, message text, binary payload, ping payload, or
//!   close reason appears in any log line, trace event, span, or formatted error;
//! - `tungstenite` and `tokio_tungstenite` targets are filtered like the HTTP stack.

#[path = "support/http_trace.rs"]
mod http_trace;
#[path = "support/websocket_peer.rs"]
#[allow(dead_code)]
mod peer_support;
#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;

use http_trace::{
    assert_absent_ci, field_value, filter_groups, filter_lines, filter_records, line_field,
    render_filtered, wait_for_groups_closed,
};
use peer_support::{
    ManualClock, OPCODE_BINARY, OPCODE_CLOSE, OPCODE_PING, OPCODE_PONG, block_on_timeout,
    encode_server_binary, encode_server_close, encode_server_ping, encode_server_text,
    poll_pinned_timeout, run_tcp_echo_peer, test_duplex, try_decode_client_frame,
};
use std::{
    io::{Read, Write},
    net::{Shutdown, TcpListener},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};
use support::{WsServer, write_101_response};
use yard_http::{
    HttpClient, LoopbackCapability, NetworkSettings, WebSocketError, WebSocketMessage,
    WebSocketOptions,
};
use yard_log_capture::{
    DiagnosticRecord, Trace, TraceGroup, TraceLine, capture_logs_on_all_threads,
};

const WAIT: Duration = Duration::from_secs(5);

const SECRET_PATH: &str = "secret-ws-client-path-01";
const SECRET_QUERY: &str = "tok=secret-ws-client-query-02";
const SECRET_AUTH: &str = "secret-ws-client-auth-03";
const SECRET_HDR_NAME: &str = "x-secret-ws-client-hdr";
const SECRET_HDR_VAL: &str = "secret-ws-client-hdr-val-04";
const SECRET_SUBPROTO: &str = "secret-ws-client-subproto-05";
const SECRET_CLIENT_TEXT: &str = "secret-client-text-payload-06";
const SECRET_SERVER_TEXT: &str = "secret-server-text-payload-07";
const SECRET_CLIENT_BIN: &[u8] = b"secret-client-bin-payload-08";
const SECRET_SERVER_BIN: &[u8] = b"secret-server-bin-payload-09";
const SECRET_PING_PAYLOAD: &[u8] = b"secret-ping-payload-10";
const SECRET_OWNER_CLOSE_REASON: &str = "secret-owner-close-reason-11";
const SECRET_PEER_CLOSE_REASON: &str = "secret-peer-close-reason-12";
const SECRET_REFUSED_PATH: &str = "secret-refused-path-13";
const SECRET_REFUSED_AUTH: &str = "secret-refused-auth-14";
const SECRET_FRAG_1: &[u8] = b"secret-frag-piece-15";
const SECRET_FRAG_2: &[u8] = b"secret-frag-piece-16";
const SECRET_FRAG_3: &[u8] = b"secret-frag-piece-17";
const SECRET_FRAG_4: &[u8] = b"secret-frag-piece-18";
const SECRET_FRAG_OVERSIZED: &[u8] = b"secret-frag-oversized-19";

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

fn assert_terminal_result(
    groups: &[TraceGroup],
    lines: &[TraceLine],
    expected_caller: &str,
    expected_host: &str,
    expected_result: &str,
    expected_close_code: Option<u16>,
) {
    let ws_spans: Vec<_> = groups
        .iter()
        .filter(|s| s.name == "websocket-connection")
        .collect();
    assert_eq!(
        ws_spans.len(),
        1,
        "expected exactly one `websocket-connection` span: {groups:#?}"
    );
    let ws_span = ws_spans[0];
    assert_eq!(ws_span.level, tracing::Level::INFO);
    assert_eq!(
        field_value(ws_span, "caller"),
        Some(expected_caller),
        "`websocket-connection` missing caller: {ws_span:?}"
    );
    assert_eq!(
        field_value(ws_span, "host"),
        Some(expected_host),
        "`websocket-connection` missing host: {ws_span:?}"
    );

    let span_events: Vec<_> = lines
        .iter()
        .filter(|e| e.target.starts_with("yard_http") && e.group == Some(ws_span.id))
        .collect();
    let terminal_debugs: Vec<_> = span_events
        .iter()
        .filter(|e| e.level == tracing::Level::DEBUG)
        .collect();
    assert_eq!(
        terminal_debugs.len(),
        1,
        "`websocket-connection` ({expected_result}) must emit exactly one terminal DEBUG line, got {}: {terminal_debugs:#?}",
        terminal_debugs.len()
    );
    let terminal_debug = terminal_debugs[0];
    assert_eq!(
        line_field(terminal_debug, "result"),
        Some(expected_result),
        "terminal DEBUG line missing `result={expected_result}`: {terminal_debug:#?}"
    );
    if let Some(code) = expected_close_code {
        assert_eq!(
            line_field(terminal_debug, "close_code"),
            Some(code.to_string().as_str()),
            "terminal DEBUG line missing `close_code={code}`: {terminal_debug:#?}"
        );
    }
}

fn assert_single_ws_limit_warn(
    diags: &[DiagnosticRecord],
    lines: &[TraceLine],
    groups: &[TraceGroup],
    expected_message: &str,
) {
    let ws_span = groups
        .iter()
        .find(|s| s.name == "websocket-connection")
        .expect("websocket-connection span");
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
        Some(ws_span.id),
        "diagnostic WARN must sit in websocket-connection span: {warns:#?}"
    );
    let other_notices: Vec<_> = lines
        .iter()
        .filter(|e| matches!(e.level, tracing::Level::INFO | tracing::Level::WARN))
        .collect();
    assert!(
        other_notices.is_empty(),
        "limit break must emit no other INFO or WARN notice: {other_notices:#?}"
    );
    assert!(diags.iter().all(|d| d.level != log::Level::Error));
    assert!(lines.iter().all(|e| e.level != tracing::Level::ERROR));
}

#[test]
fn websocket_client_group_results_trace_and_privacy() {
    let server = WsServer::start(|req, stream| {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        let key = req.header("sec-websocket-key").unwrap();
        match req.target.split('?').next().unwrap_or("") {
            path if path.starts_with("/owner-close") => {
                write_101_response(
                    stream,
                    key,
                    &[("Sec-WebSocket-Protocol", SECRET_SUBPROTO)],
                    &[],
                );
                let _ = stream.write_all(&encode_server_ping(SECRET_PING_PAYLOAD));
                let _ = stream.flush();
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut sent_data = false;
                loop {
                    while let Some(frame) = try_decode_client_frame(&mut buf) {
                        match frame.opcode {
                            OPCODE_PONG if !sent_data => {
                                sent_data = true;
                                let _ = stream.write_all(&encode_server_text(SECRET_SERVER_TEXT));
                                let _ = stream.write_all(&encode_server_binary(SECRET_SERVER_BIN));
                                let _ = stream.flush();
                            }
                            OPCODE_PING => {
                                let _ = stream
                                    .write_all(&peer_support::encode_server_pong(&frame.payload));
                                let _ = stream.flush();
                            }
                            OPCODE_CLOSE => {
                                let _ = stream.write_all(&encode_server_close(
                                    Some(1000),
                                    SECRET_PEER_CLOSE_REASON,
                                ));
                                let _ = stream.flush();
                                return;
                            }
                            _ => {}
                        }
                    }
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
            }
            "/peer-close" => {
                write_101_response(stream, key, &[], &[]);
                let _ =
                    stream.write_all(&encode_server_close(Some(1001), SECRET_PEER_CLOSE_REASON));
                let _ = stream.flush();
                let _ = run_tcp_echo_peer(stream, None);
            }
            "/abrupt-eof" => {
                write_101_response(stream, key, &[], &[]);
                let _ = stream.shutdown(Shutdown::Both);
            }
            "/over-limit" => {
                write_101_response(stream, key, &[], &[]);
                let huge = vec![b'Q'; 1024 * 1024 + 1];
                let _ = stream.write_all(&encode_server_binary(&huge));
                let _ = stream.flush();
            }
            "/owner-drop" => {
                write_101_response(stream, key, &[], &[]);
                let mut buf = [0u8; 64];
                while matches!(stream.read(&mut buf), Ok(n) if n > 0) {}
            }
            _ => {}
        }
    });

    let client = HttpClient::new("WsClientLogTest/1.0", &NetworkSettings::default())
        .unwrap()
        .for_caller("ws-log-ext");
    let cap = LoopbackCapability::new(server.addr).unwrap();
    let mut error_strings = Vec::new();
    let mut all_captured = Vec::new();

    // 1. `closed`: full exchange (text, binary, ping/pong, owner close with code 1000).
    capture_logs_on_all_threads(|trace| {
        {
            let mut conn = block_on_timeout(
                client.connect_websocket(
                    WebSocketOptions::new(format!(
                        "ws://{}/owner-close/{SECRET_PATH}?{SECRET_QUERY}",
                        server.addr
                    ))
                    .loopback(cap.clone())
                    .authorization(format!("Bearer {SECRET_AUTH}"))
                    .header(SECRET_HDR_NAME, SECRET_HDR_VAL)
                    .subprotocol(SECRET_SUBPROTO),
                ),
                WAIT,
            )
            .unwrap()
            .expect("owner-close connection must succeed");
            let mut rx = conn.take_receiver().unwrap();

            assert_eq!(
                block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
                WebSocketMessage::Text(SECRET_SERVER_TEXT.into())
            );
            assert_eq!(
                block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
                WebSocketMessage::Binary(SECRET_SERVER_BIN.to_vec())
            );
            block_on_timeout(conn.send_text(SECRET_CLIENT_TEXT), WAIT)
                .unwrap()
                .unwrap();
            block_on_timeout(conn.send_binary(SECRET_CLIENT_BIN.to_vec()), WAIT)
                .unwrap()
                .unwrap();
            block_on_timeout(conn.close(1000, SECRET_OWNER_CLOSE_REASON), WAIT)
                .unwrap()
                .unwrap();
        }
        wait_for_groups_closed(trace, &[("websocket-connection", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        assert_terminal_result(
            &spans,
            &events,
            "ws-log-ext",
            "127.0.0.1",
            "closed",
            Some(1000),
        );
        assert!(
            diags
                .iter()
                .all(|d| d.level != log::Level::Warn && d.level != log::Level::Error),
            "clean close must emit no diagnostic WARN/ERROR: {diags:#?}"
        );
        assert!(
            events
                .iter()
                .all(|e| e.level != tracing::Level::WARN && e.level != tracing::Level::ERROR),
            "clean close must emit no trace WARN/ERROR: {events:#?}"
        );

        let ws_span_id = spans
            .iter()
            .find(|s| s.name == "websocket-connection")
            .unwrap()
            .id;
        let trace_events: Vec<_> = events
            .iter()
            .filter(|e| {
                e.target.starts_with("yard_http")
                    && e.group == Some(ws_span_id)
                    && e.level == tracing::Level::TRACE
            })
            .collect();
        for (dir, kind) in [
            ("send", "text"),
            ("send", "binary"),
            ("send", "pong"),
            ("send", "close"),
            ("recv", "text"),
            ("recv", "binary"),
            ("recv", "ping"),
            ("recv", "close"),
        ] {
            assert!(
                trace_events.iter().any(|e| {
                    line_field(e, "direction") == Some(dir) && line_field(e, "kind") == Some(kind)
                }),
                "missing TRACE event for direction={dir} kind={kind}: {trace_events:#?}"
            );
        }
    });

    // 1b. Client-initiated keepalive Ping and matching Pong.
    capture_logs_on_all_threads(|trace| {
        {
            let (duplex, peer) = test_duplex();
            let clock = ManualClock::new();
            let conn = block_on_timeout(
                client.connect_websocket_with_stream_for_test(
                    WebSocketOptions::new(format!(
                        "wss://ping-trace.test/{SECRET_PATH}?{SECRET_QUERY}"
                    )),
                    duplex,
                    None,
                    Arc::new(clock.clone()),
                ),
                WAIT,
            )
            .unwrap()
            .expect("scripted ping-trace connect must succeed");
            assert!(clock.wait_for_sleep(Duration::from_secs(30), WAIT));
            clock.advance(Duration::from_secs(30));
            let ping = peer.recv_frame(WAIT);
            assert_eq!(ping.opcode, OPCODE_PING);
            peer.send_pong(&ping.payload);
            assert!(peer.wait_server_bytes_drained(WAIT));
            let mut close_fut = std::pin::pin!(conn.close(1000, SECRET_OWNER_CLOSE_REASON));
            let _ = poll_pinned_timeout(close_fut.as_mut(), Duration::from_millis(50));
            let close_frame = peer.recv_frame(WAIT);
            assert_eq!(close_frame.opcode, OPCODE_CLOSE);
            peer.send_close(Some(1000), SECRET_PEER_CLOSE_REASON);
            assert_eq!(poll_pinned_timeout(close_fut.as_mut(), WAIT), Some(Ok(())));
        }
        wait_for_groups_closed(trace, &[("websocket-connection", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        assert_terminal_result(
            &spans,
            &events,
            "ws-log-ext",
            "ping-trace.test",
            "closed",
            Some(1000),
        );
        let ping_span_id = spans
            .iter()
            .find(|s| s.name == "websocket-connection")
            .unwrap()
            .id;
        let ping_traces: Vec<_> = events
            .iter()
            .filter(|e| {
                e.target.starts_with("yard_http")
                    && e.group == Some(ping_span_id)
                    && e.level == tracing::Level::TRACE
            })
            .collect();
        for (dir, kind) in [("send", "ping"), ("recv", "pong")] {
            assert!(
                ping_traces.iter().any(|e| {
                    line_field(e, "direction") == Some(dir) && line_field(e, "kind") == Some(kind)
                }),
                "missing TRACE event for direction={dir} kind={kind}: {ping_traces:#?}"
            );
        }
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

    // 1c. Silent-peer close.
    capture_logs_on_all_threads(|trace| {
        {
            let (duplex, peer) = test_duplex();
            let clock = ManualClock::new();
            let conn = block_on_timeout(
                client.connect_websocket_with_stream_for_test(
                    WebSocketOptions::new(format!(
                        "wss://silent-close.test/{SECRET_PATH}?{SECRET_QUERY}"
                    )),
                    duplex,
                    None,
                    Arc::new(clock.clone()),
                ),
                WAIT,
            )
            .unwrap()
            .expect("scripted silent-close connect must succeed");

            let mut close_fut = std::pin::pin!(conn.close(1001, SECRET_OWNER_CLOSE_REASON));
            assert!(poll_pinned_timeout(close_fut.as_mut(), Duration::from_millis(50)).is_none());
            let close_frame = peer.recv_frame(WAIT);
            assert_eq!(close_frame.opcode, OPCODE_CLOSE);
            assert_eq!(
                close_frame.close_parts(),
                (Some(1001), SECRET_OWNER_CLOSE_REASON.into())
            );

            assert!(clock.wait_for_sleep(Duration::from_secs(2), WAIT));
            clock.advance(Duration::from_secs(2));
            assert_eq!(
                poll_pinned_timeout(close_fut.as_mut(), WAIT),
                Some(Ok(())),
                "silent-peer close at 2 s must return Ok(())"
            );
        }
        wait_for_groups_closed(trace, &[("websocket-connection", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        assert_terminal_result(
            &spans,
            &events,
            "ws-log-ext",
            "silent-close.test",
            "closed",
            Some(1001),
        );
        assert!(
            diags
                .iter()
                .all(|d| d.level != log::Level::Warn && d.level != log::Level::Error),
            "silent-peer close must emit no diagnostic WARN/ERROR: {diags:#?}"
        );
        assert!(
            events
                .iter()
                .all(|e| e.level != tracing::Level::WARN && e.level != tracing::Level::ERROR),
            "silent-peer close must emit no trace WARN/ERROR: {events:#?}"
        );
    });

    // 1d. Four-fragment binary message emits one TRACE per frame (1 binary + 3 continuation).
    capture_logs_on_all_threads(|trace| {
        let frag_msg_debug;
        {
            let (duplex, peer) = test_duplex();
            let clock = ManualClock::new();
            let mut conn = block_on_timeout(
                client.connect_websocket_with_stream_for_test(
                    WebSocketOptions::new(format!(
                        "wss://frag-trace.test/{SECRET_PATH}?{SECRET_QUERY}"
                    )),
                    duplex,
                    None,
                    Arc::new(clock.clone()),
                ),
                WAIT,
            )
            .unwrap()
            .expect("scripted frag-trace connect must succeed");
            let mut rx = conn.take_receiver().unwrap();

            peer.send_fragmented(
                OPCODE_BINARY,
                &[SECRET_FRAG_1, SECRET_FRAG_2, SECRET_FRAG_3, SECRET_FRAG_4],
            );
            let msg = block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap();
            let mut expected_bytes = Vec::new();
            for piece in [SECRET_FRAG_1, SECRET_FRAG_2, SECRET_FRAG_3, SECRET_FRAG_4] {
                expected_bytes.extend_from_slice(piece);
            }
            assert_eq!(msg, WebSocketMessage::Binary(expected_bytes));
            frag_msg_debug = format!("{msg:?}");

            let mut close_fut = std::pin::pin!(conn.close(1000, SECRET_OWNER_CLOSE_REASON));
            let _ = poll_pinned_timeout(close_fut.as_mut(), Duration::from_millis(50));
            assert_eq!(peer.recv_frame(WAIT).opcode, OPCODE_CLOSE);
            peer.send_close(Some(1000), SECRET_PEER_CLOSE_REASON);
            assert_eq!(poll_pinned_timeout(close_fut.as_mut(), WAIT), Some(Ok(())));
        }
        wait_for_groups_closed(trace, &[("websocket-connection", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        assert_terminal_result(
            &spans,
            &events,
            "ws-log-ext",
            "frag-trace.test",
            "closed",
            Some(1000),
        );
        let frag_span_id = spans
            .iter()
            .find(|s| s.name == "websocket-connection")
            .unwrap()
            .id;
        let frag_traces: Vec<_> = events
            .iter()
            .filter(|e| {
                e.target.starts_with("yard_http")
                    && e.group == Some(frag_span_id)
                    && e.level == tracing::Level::TRACE
            })
            .collect();
        for event in &frag_traces {
            assert_eq!(
                event.fields.len(),
                2,
                "TRACE frame event must carry only direction and kind fields: {event:#?}"
            );
            assert!(
                event.fields.contains_key("direction") && event.fields.contains_key("kind"),
                "TRACE frame event must carry direction and kind only: {event:#?}"
            );
        }
        let recv_data_traces: Vec<_> = frag_traces
            .iter()
            .filter(|e| {
                line_field(e, "direction") == Some("recv") && line_field(e, "kind") != Some("close")
            })
            .collect();
        assert_eq!(
            recv_data_traces.len(),
            4,
            "four-fragment message must emit exactly 4 recv TRACE events (one per frame): {recv_data_traces:#?}"
        );
        assert_eq!(
            line_field(recv_data_traces[0], "kind"),
            Some("binary"),
            "first fragment TRACE must be kind=binary: {recv_data_traces:#?}"
        );
        for (idx, event) in recv_data_traces[1..].iter().enumerate() {
            assert_eq!(
                line_field(event, "kind"),
                Some("continuation"),
                "continuation fragment {} TRACE must be kind=continuation: {event:#?}",
                idx + 1
            );
        }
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
        error_strings.push(frag_msg_debug);
    });

    // 2. `peer-closed`: peer closes with code 1001 and planted secret reason.
    capture_logs_on_all_threads(|trace| {
        {
            let mut conn = block_on_timeout(
                client.connect_websocket(
                    WebSocketOptions::new(server.ws_url("/peer-close")).loopback(cap.clone()),
                ),
                WAIT,
            )
            .unwrap()
            .expect("peer-close connection must succeed");
            let mut rx = conn.take_receiver().unwrap();
            assert_eq!(
                block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
                WebSocketMessage::Closed {
                    code: Some(1001),
                    reason: SECRET_PEER_CLOSE_REASON.into(),
                }
            );
            assert!(block_on_timeout(rx.recv(), WAIT).unwrap().is_none());
        }
        wait_for_groups_closed(trace, &[("websocket-connection", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        assert_terminal_result(
            &spans,
            &events,
            "ws-log-ext",
            "127.0.0.1",
            "peer-closed",
            Some(1001),
        );
        assert!(
            diags
                .iter()
                .all(|d| d.level != log::Level::Warn && d.level != log::Level::Error),
            "peer close must emit no diagnostic WARN/ERROR: {diags:#?}"
        );
        assert!(
            events
                .iter()
                .all(|e| e.level != tracing::Level::WARN && e.level != tracing::Level::ERROR),
            "peer close must emit no trace WARN/ERROR: {events:#?}"
        );
    });

    // 3a. `failed`: abrupt TCP disconnect.
    capture_logs_on_all_threads(|trace| {
        {
            let mut conn = block_on_timeout(
                client.connect_websocket(
                    WebSocketOptions::new(server.ws_url("/abrupt-eof")).loopback(cap.clone()),
                ),
                WAIT,
            )
            .unwrap()
            .expect("abrupt-eof connection must open");
            let mut rx = conn.take_receiver().unwrap();
            let err = block_on_timeout(rx.recv(), WAIT)
                .unwrap()
                .unwrap()
                .expect_err("abrupt EOF must surface as error");
            assert_eq!(err, WebSocketError::Transport);
            error_strings.push(format!("{err} | {err:?}"));
        }
        wait_for_groups_closed(trace, &[("websocket-connection", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        assert_terminal_result(&spans, &events, "ws-log-ext", "127.0.0.1", "failed", None);
        assert!(
            diags.iter().any(|d| d.level == log::Level::Warn),
            "abrupt transport failure must log a diagnostic WARN: {diags:#?}"
        );
        assert!(
            diags.iter().all(|d| d.level != log::Level::Error),
            "abrupt transport failure must never log diagnostic ERROR: {diags:#?}"
        );
        assert!(
            events.iter().all(|e| e.level != tracing::Level::ERROR),
            "abrupt transport failure must never log trace ERROR: {events:#?}"
        );
    });

    // 3b. `failed`: over-limit received frame (> 1 MiB).
    capture_logs_on_all_threads(|trace| {
        {
            let mut conn = block_on_timeout(
                client.connect_websocket(
                    WebSocketOptions::new(server.ws_url("/over-limit")).loopback(cap.clone()),
                ),
                WAIT,
            )
            .unwrap()
            .expect("over-limit connection must open");
            let mut rx = conn.take_receiver().unwrap();
            let err = block_on_timeout(rx.recv(), WAIT)
                .unwrap()
                .unwrap()
                .expect_err("over-limit frame must surface as error");
            assert_eq!(err, WebSocketError::MessageTooLarge);
            error_strings.push(format!("{err} | {err:?}"));
        }
        wait_for_groups_closed(trace, &[("websocket-connection", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        assert_terminal_result(&spans, &events, "ws-log-ext", "127.0.0.1", "failed", None);
        assert_single_ws_limit_warn(
            &diags,
            &events,
            &spans,
            "WebSocket message or frame exceeds the size limit",
        );
    });

    // 3c. `failed`: fragmented oversized WebSocket message.
    capture_logs_on_all_threads(|trace| {
        {
            let (duplex, peer) = test_duplex();
            let clock = ManualClock::new();
            let mut conn = block_on_timeout(
                client.connect_websocket_with_stream_for_test(
                    WebSocketOptions::new(format!(
                        "wss://frag-limit.test/{SECRET_PATH}?{SECRET_QUERY}"
                    )),
                    duplex,
                    None,
                    Arc::new(clock),
                ),
                WAIT,
            )
            .unwrap()
            .expect("scripted frag-limit connect must succeed");
            let mut rx = conn.take_receiver().unwrap();

            let mut part1 = vec![b'a'; 600 * 1024];
            part1[..SECRET_FRAG_OVERSIZED.len()].copy_from_slice(SECRET_FRAG_OVERSIZED);
            let part2 = vec![b'b'; 600 * 1024];
            peer.send_fragmented(OPCODE_BINARY, &[&part1, &part2]);
            let err = block_on_timeout(rx.recv(), WAIT)
                .unwrap()
                .unwrap()
                .expect_err("fragmented oversized message must surface as error");
            assert_eq!(err, WebSocketError::MessageTooLarge);
            error_strings.push(format!("{err} | {err:?}"));
        }
        wait_for_groups_closed(trace, &[("websocket-connection", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        assert_terminal_result(
            &spans,
            &events,
            "ws-log-ext",
            "frag-limit.test",
            "failed",
            None,
        );
        assert_single_ws_limit_warn(
            &diags,
            &events,
            &spans,
            "WebSocket message or frame exceeds the size limit",
        );
    });

    // 4. `refused`: disallowed `ws://` without capability.
    capture_logs_on_all_threads(|trace| {
        {
            let err = block_on_timeout(
                client.connect_websocket(
                    WebSocketOptions::new(format!("ws://{}/{SECRET_REFUSED_PATH}", server.addr))
                        .authorization(format!("Bearer {SECRET_REFUSED_AUTH}")),
                ),
                WAIT,
            )
            .unwrap()
            .err()
            .expect("ws:// without capability must be refused");
            assert_eq!(err, WebSocketError::DisallowedScheme);
            error_strings.push(format!("{err} | {err:?}"));
        }
        wait_for_groups_closed(trace, &[("websocket-connection", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        assert_terminal_result(&spans, &events, "ws-log-ext", "127.0.0.1", "refused", None);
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

    // 5a. `cancelled`: owner drops an open connection without calling close().
    capture_logs_on_all_threads(|trace| {
        {
            let conn = block_on_timeout(
                client.connect_websocket(
                    WebSocketOptions::new(server.ws_url("/owner-drop")).loopback(cap),
                ),
                WAIT,
            )
            .unwrap()
            .expect("owner-drop connection must open");
            drop(conn);
        }
        wait_for_groups_closed(trace, &[("websocket-connection", 1)], WAIT);
        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        assert_terminal_result(
            &spans,
            &events,
            "ws-log-ext",
            "127.0.0.1",
            "cancelled",
            None,
        );
        assert!(
            diags
                .iter()
                .all(|d| d.level != log::Level::Warn && d.level != log::Level::Error),
            "owner drop cancellation must emit no diagnostic WARN/ERROR: {diags:#?}"
        );
        assert!(
            events
                .iter()
                .all(|e| e.level != tracing::Level::WARN && e.level != tracing::Level::ERROR),
            "owner drop cancellation must emit no trace WARN/ERROR: {events:#?}"
        );
    });

    // 5b. `cancelled`: dropping the connect_websocket future before the server replies.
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
                client.connect_websocket(
                    WebSocketOptions::new(format!("ws://{silent_addr}/cancel-open"))
                        .loopback(LoopbackCapability::new(silent_addr).unwrap())
                )
            );
            let deadline = Instant::now() + WAIT;
            loop {
                assert!(
                    poll_pinned_timeout(fut.as_mut(), Duration::from_millis(20)).is_none(),
                    "silent open should remain pending until cancelled"
                );
                if accepted_rx.try_recv().is_ok() {
                    break;
                }
                assert!(Instant::now() < deadline, "timed out waiting for open");
            }
        }
        wait_for_groups_closed(trace, &[("websocket-connection", 1)], WAIT);
        let _ = done_tx.send(());
        silent_server.join().unwrap();

        let (spans, events, diags) = take_filtered(trace, &mut all_captured);
        assert_terminal_result(
            &spans,
            &events,
            "ws-log-ext",
            "127.0.0.1",
            "cancelled",
            None,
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

    // 6. Privacy sweep across every captured span, trace event, diagnostic line, message Debug,
    //    and error Debug/Display string.
    all_captured.extend(error_strings);

    let mut secret_bin_with_markers = SECRET_SERVER_BIN.to_vec();
    secret_bin_with_markers.extend_from_slice(&[213, 217, 221, 227]);
    let binary_dbg = format!("{:?}", WebSocketMessage::Binary(secret_bin_with_markers));
    for forbidden in ["213", "217", "221", "227", "d5", "d9"] {
        assert!(
            !binary_dbg.to_ascii_lowercase().contains(forbidden),
            "WebSocketMessage::Binary Debug leaked raw byte ({forbidden}): {binary_dbg}"
        );
    }
    all_captured.push(format!(
        "{:?}",
        WebSocketMessage::Text(SECRET_SERVER_TEXT.into())
    ));
    all_captured.push(binary_dbg);
    all_captured.push(format!(
        "{:?}",
        WebSocketMessage::Closed {
            code: Some(1001),
            reason: SECRET_PEER_CLOSE_REASON.into(),
        }
    ));
    all_captured.push(format!(
        "{:?}",
        WebSocketMessage::Closed {
            code: None,
            reason: SECRET_OWNER_CLOSE_REASON.into(),
        }
    ));
    for err in [
        WebSocketError::InvalidUrl,
        WebSocketError::UrlTooLong,
        WebSocketError::DisallowedScheme,
        WebSocketError::DisallowedHeader,
        WebSocketError::HeadersTooLarge,
        WebSocketError::BadStatus(500),
        WebSocketError::RedirectRefused(302),
        WebSocketError::InvalidHandshake,
        WebSocketError::Unavailable,
        WebSocketError::Timeout,
        WebSocketError::Proxy,
        WebSocketError::Tls,
        WebSocketError::Transport,
        WebSocketError::QueueFull,
        WebSocketError::MessageTooLarge,
        WebSocketError::InvalidLimit,
        WebSocketError::InvalidCloseCode,
        WebSocketError::CloseReasonTooLong,
        WebSocketError::Protocol,
        WebSocketError::Closed,
        WebSocketError::Cancelled,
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
            SECRET_SUBPROTO,
            SECRET_CLIENT_TEXT,
            SECRET_SERVER_TEXT,
            std::str::from_utf8(SECRET_CLIENT_BIN).unwrap(),
            std::str::from_utf8(SECRET_SERVER_BIN).unwrap(),
            std::str::from_utf8(SECRET_PING_PAYLOAD).unwrap(),
            SECRET_OWNER_CLOSE_REASON,
            SECRET_PEER_CLOSE_REASON,
            SECRET_REFUSED_PATH,
            SECRET_REFUSED_AUTH,
            std::str::from_utf8(SECRET_FRAG_1).unwrap(),
            std::str::from_utf8(SECRET_FRAG_2).unwrap(),
            std::str::from_utf8(SECRET_FRAG_3).unwrap(),
            std::str::from_utf8(SECRET_FRAG_4).unwrap(),
            std::str::from_utf8(SECRET_FRAG_OVERSIZED).unwrap(),
        ],
        "WebSocket client log or error leaked sensitive data",
    );
}
