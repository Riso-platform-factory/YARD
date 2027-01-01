//! Acceptance tests for `yard_http/streams` part B (the WebSocket client):
//! text and binary both ways, owner and peer close (including code/reason validation,
//! 2 s close timeout, and closing with a full send queue), 30 s idle ping and 10 s
//! matching-pong liveness (plus late/wrong pong and quiet healthy connections),
//! 1 MiB message/frame limits (single and fragmented), 16-message / 2 MiB queues
//! each way (`QueueFull`, 10 s stalled reader, 10 s stalled write), owner drop,
//! cancel racing close, no reconnect / no resend, typed errors on broken connections,
//! and one real loopback echo.
//!
//! Assumed `yard_http` part B public API and test seams:
//! - `HttpClient::connect_websocket(&self, options: WebSocketOptions) -> Future<Output = Result<WebSocketConnection, WebSocketError>>`
//! - `HttpClient::connect_websocket_with_stream_for_test<S>(&self, options: WebSocketOptions, stream: S, subprotocol: Option<String>, clock: Arc<dyn WebSocketClock>) -> Future<Output = Result<WebSocketConnection, WebSocketError>>`
//! - `WebSocketClock` (`#[doc(hidden)]`): `fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send>>`
//! - `WebSocketConnection`: `subprotocol(&self) -> Option<&str>`, `send_text(&self, impl Into<String>) -> impl Future<Output = Result<(), WebSocketError>> + Send + 'static`, `send_binary(&self, impl Into<Vec<u8>>) -> impl Future<Output = Result<(), WebSocketError>> + Send + 'static`, `close(&self, code: u16, reason: impl Into<String>) -> impl Future<Output = Result<(), WebSocketError>> + Send + 'static`, `take_receiver(&mut self) -> Option<WebSocketReceiver>`
//! - `WebSocketReceiver`: `recv(&mut self) -> Future<Output = Option<Result<WebSocketMessage, WebSocketError>>>`
//! - `WebSocketMessage`: `Text(String)`, `Binary(Vec<u8>)`, `Closed { code: Option<u16>, reason: String }`
//! - New `WebSocketError` variants: `InvalidCloseCode`, `CloseReasonTooLong`, `MessageTooLarge`, `QueueFull`, `Closed`, `Cancelled`, `Protocol`

#[path = "support/websocket_peer.rs"]
#[allow(dead_code)]
mod peer_support;
#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;

use peer_support::{
    ManualClock, OPCODE_BINARY, OPCODE_CLOSE, OPCODE_CONTINUATION, OPCODE_PING, OPCODE_PONG,
    OPCODE_TEXT, ScriptedPeer, block_on_timeout, encode_server_binary, encode_server_frame,
    encode_server_frame_header, encode_server_frame_with_rsv, encode_server_text,
    poll_pinned_timeout, run_tcp_echo_peer, test_duplex,
};
use std::{
    future::Future,
    io::{self, Read, Write},
    net::Shutdown,
    pin::Pin,
    sync::{Arc, Mutex, atomic::Ordering},
    thread,
    time::Duration,
};
use support::{WsServer, write_101_response};
use yard_http::{
    HttpClient, LoopbackCapability, NetworkSettings, WebSocketConnection, WebSocketError,
    WebSocketMessage, WebSocketOptions, WebSocketReceiver,
};

const ONE_MIB: usize = 1024 * 1024;
const WAIT: Duration = Duration::from_secs(5);
const SHORT_WAIT: Duration = Duration::from_millis(60);

type PendingSend = Pin<Box<dyn Future<Output = Result<(), WebSocketError>>>>;

fn test_client() -> HttpClient {
    HttpClient::new("WsClientTest/1.0", &NetworkSettings::default())
        .unwrap()
        .for_caller("ws-client-test")
}

fn connect_scripted() -> (
    WebSocketConnection,
    WebSocketReceiver,
    ScriptedPeer,
    ManualClock,
) {
    let client = test_client();
    let (duplex, peer) = test_duplex();
    let clock = ManualClock::new();
    let mut conn = block_on_timeout(
        client.connect_websocket_with_stream_for_test(
            WebSocketOptions::new("wss://scripted.test/ws"),
            duplex,
            Some("chat.v1".to_owned()),
            Arc::new(clock.clone()),
        ),
        WAIT,
    )
    .expect("connect_websocket_with_stream_for_test timed out")
    .expect("scripted connect must succeed");
    let rx = conn
        .take_receiver()
        .expect("first take_receiver must return Some");
    assert!(
        conn.take_receiver().is_none(),
        "second take_receiver must return None (single receiver)"
    );
    (conn, rx, peer, clock)
}

fn drain_to_error(rx: &mut WebSocketReceiver) -> WebSocketError {
    loop {
        match block_on_timeout(rx.recv(), WAIT).expect("timed out draining receiver for error") {
            Some(Ok(_)) => continue,
            Some(Err(err)) => {
                assert!(
                    block_on_timeout(rx.recv(), WAIT)
                        .expect("receiver must end after terminal error")
                        .is_none(),
                    "receiver must yield None after terminal error"
                );
                return err;
            }
            None => panic!("receiver ended with None instead of a typed WebSocketError"),
        }
    }
}

#[test]
fn loopback_echo_text_binary_and_owner_close() {
    let first_frame = peer_support::encode_server_text("coalesced-welcome");
    let first_frame_server = first_frame.clone();
    let peer_close = Arc::new(Mutex::new(None::<(Option<u16>, String)>));
    let peer_close_server = Arc::clone(&peer_close);

    let server = WsServer::start(move |req, stream| {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(
            stream,
            key,
            &[("Sec-WebSocket-Protocol", "echo.v1")],
            &first_frame_server,
        );
        let closed = run_tcp_echo_peer(stream, Some((1000, "echo-bye")));
        *peer_close_server.lock().unwrap() = closed;
    });

    let client = test_client();
    let cap = LoopbackCapability::new(server.addr).unwrap();
    let mut conn = block_on_timeout(
        client.connect_websocket(
            WebSocketOptions::new(server.ws_url("/echo"))
                .loopback(cap)
                .subprotocol("echo.v1"),
        ),
        WAIT,
    )
    .expect("loopback connect_websocket timed out")
    .expect("loopback connect_websocket must succeed");
    assert_eq!(conn.subprotocol(), Some("echo.v1"));

    let mut rx = conn.take_receiver().expect("receiver must be available");

    // First frame coalesced with the 101 response must arrive first.
    let welcome = block_on_timeout(rx.recv(), WAIT)
        .expect("timed out reading coalesced frame")
        .expect("stream must yield coalesced frame")
        .expect("coalesced frame must be Ok");
    assert_eq!(welcome, WebSocketMessage::Text("coalesced-welcome".into()));

    // Text round-trip over real loopback TCP.
    block_on_timeout(conn.send_text("hello loopback 🚀"), WAIT)
        .expect("send_text timed out")
        .expect("send_text must succeed");
    let echoed_text = block_on_timeout(rx.recv(), WAIT)
        .expect("timed out receiving echoed text")
        .expect("stream must yield echoed text")
        .expect("echoed text must be Ok");
    assert_eq!(
        echoed_text,
        WebSocketMessage::Text("hello loopback 🚀".into())
    );

    // Binary round-trip (arbitrary non-UTF-8 bytes) over real loopback TCP.
    let bin = vec![0x00, 0xff, 0xfe, 0x80, 0x10, 0x42, 0x00];
    block_on_timeout(conn.send_binary(bin.clone()), WAIT)
        .expect("send_binary timed out")
        .expect("send_binary must succeed");
    let echoed_bin = block_on_timeout(rx.recv(), WAIT)
        .expect("timed out receiving echoed binary")
        .expect("stream must yield echoed binary")
        .expect("echoed binary must be Ok");
    assert_eq!(echoed_bin, WebSocketMessage::Binary(bin));

    // Owner close completes cleanly and delivers the code/reason to the loopback peer.
    block_on_timeout(conn.close(1000, "client-done"), WAIT)
        .expect("close timed out")
        .expect("owner close must succeed");

    // Receiver ends cleanly (optionally delivering peer's close reply as last event, then None).
    match block_on_timeout(rx.recv(), WAIT).expect("receiver must end after close") {
        None => {}
        Some(Ok(WebSocketMessage::Closed { code, reason })) => {
            assert_eq!(code, Some(1000));
            assert_eq!(reason, "echo-bye");
            assert!(
                block_on_timeout(rx.recv(), WAIT)
                    .expect("receiver must end after Closed event")
                    .is_none()
            );
        }
        other => panic!("unexpected receiver event after owner close: {other:?}"),
    }

    assert_eq!(server.hits.load(Ordering::SeqCst), 1);
    drop(server);
    assert_eq!(
        *peer_close.lock().unwrap(),
        Some((Some(1000), "client-done".to_owned()))
    );
}

#[test]
fn no_reconnect_and_no_resend_after_abrupt_disconnect() {
    let server = WsServer::start(|req, stream| {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(stream, key, &[], &[]);
        // Read one message from the client, echo it, then abruptly tear down TCP without Close.
        let mut buf = Vec::new();
        let mut chunk = [0u8; 512];
        loop {
            if let Some(frame) = peer_support::try_decode_client_frame(&mut buf) {
                assert_eq!(frame.opcode, OPCODE_TEXT);
                let _ = stream.write_all(&peer_support::encode_server_frame(
                    true,
                    OPCODE_TEXT,
                    &frame.payload,
                ));
                let _ = stream.flush();
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
    });

    let client = test_client();
    let cap = LoopbackCapability::new(server.addr).unwrap();
    let mut conn = block_on_timeout(
        client.connect_websocket(WebSocketOptions::new(server.ws_url("/once")).loopback(cap)),
        WAIT,
    )
    .expect("connect timed out")
    .expect("connect must succeed");
    let mut rx = conn.take_receiver().unwrap();

    block_on_timeout(conn.send_text("only-once"), WAIT)
        .expect("send timed out")
        .expect("first send must succeed");
    assert_eq!(
        block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
        WebSocketMessage::Text("only-once".into())
    );

    // Abrupt EOF without a Close frame surfaces as a typed transport error, then None.
    let err = drain_to_error(&mut rx);
    assert_eq!(err, WebSocketError::Transport);

    // Waiting and attempting another send must NOT reconnect or resend.
    thread::sleep(Duration::from_millis(150));
    assert_eq!(
        server.hits.load(Ordering::SeqCst),
        1,
        "client must never reconnect automatically"
    );

    let send_err = block_on_timeout(conn.send_text("must-not-resend"), WAIT)
        .expect("send after break must not hang")
        .expect_err("send after abrupt disconnect must fail");
    assert!(
        matches!(send_err, WebSocketError::Closed | WebSocketError::Transport),
        "unexpected error sending on broken connection: {send_err:?}"
    );
    thread::sleep(Duration::from_millis(100));
    assert_eq!(
        server.hits.load(Ordering::SeqCst),
        1,
        "sending on a broken connection must never trigger a reconnect"
    );
}

#[test]
fn scripted_peer_text_and_binary_both_ways() {
    let (conn, mut rx, peer, _clock) = connect_scripted();
    assert_eq!(conn.subprotocol(), Some("chat.v1"));

    // Client -> peer: empty text, UTF-8 text, empty binary, arbitrary binary.
    block_on_timeout(conn.send_text(""), WAIT).unwrap().unwrap();
    let f1 = peer.recv_frame(WAIT);
    assert!(f1.fin && f1.masked && f1.opcode == OPCODE_TEXT && f1.payload.is_empty());

    block_on_timeout(conn.send_text("café 日本語"), WAIT)
        .unwrap()
        .unwrap();
    let f2 = peer.recv_frame(WAIT);
    assert!(f2.fin && f2.masked && f2.opcode == OPCODE_TEXT);
    assert_eq!(f2.as_text(), "café 日本語");

    block_on_timeout(conn.send_binary(Vec::<u8>::new()), WAIT)
        .unwrap()
        .unwrap();
    let f3 = peer.recv_frame(WAIT);
    assert!(f3.fin && f3.masked && f3.opcode == OPCODE_BINARY && f3.payload.is_empty());

    let raw_bytes = vec![0x00, 0x01, 0x7f, 0x80, 0xfe, 0xff];
    block_on_timeout(conn.send_binary(raw_bytes.clone()), WAIT)
        .unwrap()
        .unwrap();
    let f4 = peer.recv_frame(WAIT);
    assert!(f4.fin && f4.masked && f4.opcode == OPCODE_BINARY);
    assert_eq!(f4.payload, raw_bytes);

    // Peer -> client: empty text, UTF-8 text, empty binary, arbitrary binary.
    peer.send_text("");
    peer.send_text("reply naïve");
    peer.send_binary(&[]);
    peer.send_binary(&[0xde, 0xad, 0xbe, 0xef]);

    assert_eq!(
        block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
        WebSocketMessage::Text(String::new())
    );
    assert_eq!(
        block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
        WebSocketMessage::Text("reply naïve".into())
    );
    assert_eq!(
        block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
        WebSocketMessage::Binary(Vec::new())
    );
    assert_eq!(
        block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
        WebSocketMessage::Binary(vec![0xde, 0xad, 0xbe, 0xef])
    );
}

#[test]
fn owner_close_completes_within_2s_and_gives_up_on_silent_peer() {
    // 1. Peer replies promptly to owner's Close frame -> `close()` returns Ok(()).
    {
        let (conn, _rx, peer, _clock) = connect_scripted();
        let mut close_fut = std::pin::pin!(conn.close(1000, "graceful-exit"));
        assert!(
            poll_pinned_timeout(close_fut.as_mut(), SHORT_WAIT).is_none(),
            "close should wait for peer close reply before completing"
        );

        let frame = peer.recv_frame(WAIT);
        assert!(frame.fin && frame.masked && frame.opcode == OPCODE_CLOSE);
        assert_eq!(frame.close_parts(), (Some(1000), "graceful-exit".into()));

        peer.send_close(Some(1000), "peer-ack");
        let res = poll_pinned_timeout(close_fut.as_mut(), WAIT)
            .expect("close must complete once peer echoes Close");
        assert_eq!(res, Ok(()));
        assert!(
            peer.wait_client_closed(WAIT),
            "transport must be closed after close handshake completes"
        );
    }

    // 2. Peer never replies to owner's Close frame -> waits up to 2 s, then gives up and closes.
    {
        let (conn, _rx, peer, clock) = connect_scripted();
        let mut close_fut = std::pin::pin!(conn.close(1001, "going-away"));
        assert!(poll_pinned_timeout(close_fut.as_mut(), SHORT_WAIT).is_none());

        let frame = peer.recv_frame(WAIT);
        assert_eq!(frame.opcode, OPCODE_CLOSE);
        assert_eq!(frame.close_parts(), (Some(1001), "going-away".into()));

        assert!(
            clock.wait_for_sleep(Duration::from_secs(2), WAIT),
            "close handshake must arm a 2-second deadline"
        );
        clock.advance(Duration::from_secs(1));
        assert!(
            poll_pinned_timeout(close_fut.as_mut(), SHORT_WAIT).is_none(),
            "close must not give up at 1 s before the 2 s deadline"
        );

        clock.advance(Duration::from_secs(1));
        let res = poll_pinned_timeout(close_fut.as_mut(), WAIT)
            .expect("close must give up once the 2 s deadline expires");
        assert_eq!(
            res,
            Ok(()),
            "silent peer close giving up at 2 s must return Ok(())"
        );
        assert!(
            peer.wait_client_closed(WAIT),
            "transport must be torn down when close gives up at 2 s"
        );
    }
}

#[test]
fn peer_close_delivers_code_and_reason_as_last_event() {
    // 1. Peer closes with code + reason after a data message.
    {
        let (conn, mut rx, peer, _clock) = connect_scripted();
        peer.send_text("final-data");
        peer.send_close(Some(1001), "server-restarting");

        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
            WebSocketMessage::Text("final-data".into())
        );
        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
            WebSocketMessage::Closed {
                code: Some(1001),
                reason: "server-restarting".into(),
            }
        );
        assert!(
            block_on_timeout(rx.recv(), WAIT).unwrap().is_none(),
            "receiver must end with None after peer Closed event"
        );

        // Client replies with a Close frame per RFC 6455 and tears down the transport.
        let reply = peer.recv_frame(WAIT);
        assert!(reply.fin && reply.masked && reply.opcode == OPCODE_CLOSE);
        assert!(peer.wait_client_closed(WAIT));

        // Subsequent send on a peer-closed connection fails with `Closed`.
        let err = block_on_timeout(conn.send_text("after-peer-close"), WAIT)
            .expect("send after peer close must not hang")
            .expect_err("send after peer close must fail");
        assert_eq!(err, WebSocketError::Closed);
    }

    // 2. Peer closes with an empty Close frame (no status code).
    {
        let (_conn, mut rx, peer, _clock) = connect_scripted();
        peer.send_close(None, "");
        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
            WebSocketMessage::Closed {
                code: None,
                reason: String::new(),
            }
        );
        assert!(block_on_timeout(rx.recv(), WAIT).unwrap().is_none());
    }
}

#[test]
fn invalid_close_code_and_overlong_reason_are_refused_without_closing() {
    let (conn, mut rx, peer, _clock) = connect_scripted();

    // Invalid, reserved, and synthetic RFC 6455 codes must be refused.
    for bad_code in [0u16, 999, 1004, 1005, 1006, 1015, 1016, 2999, 5000] {
        let err = block_on_timeout(conn.close(bad_code, "nope"), WAIT)
            .expect("invalid close must return immediately")
            .err()
            .unwrap_or_else(|| panic!("close code {bad_code} must be refused"));
        assert_eq!(
            err,
            WebSocketError::InvalidCloseCode,
            "unexpected error for bad close code {bad_code}"
        );
    }

    // Reason > 123 UTF-8 bytes (both ASCII and multi-byte UTF-8) must be refused.
    let ascii_124 = "a".repeat(124);
    assert_eq!(
        block_on_timeout(conn.close(1000, ascii_124), WAIT).unwrap(),
        Err(WebSocketError::CloseReasonTooLong)
    );
    let utf8_124_bytes = "é".repeat(62); // 62 chars, 124 bytes
    assert_eq!(utf8_124_bytes.len(), 124);
    assert_eq!(
        block_on_timeout(conn.close(1000, utf8_124_bytes), WAIT).unwrap(),
        Err(WebSocketError::CloseReasonTooLong)
    );

    // None of those refusals may send a Close frame or terminate the connection.
    assert!(
        peer.try_recv_frame().is_none(),
        "refused close must not emit any frame on the wire"
    );
    assert!(!peer.is_client_closed());

    // Connection is still healthy and usable.
    block_on_timeout(conn.send_text("still-alive"), WAIT)
        .unwrap()
        .unwrap();
    assert_eq!(peer.recv_frame(WAIT).as_text(), "still-alive");
    peer.send_text("pong-still-alive");
    assert_eq!(
        block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
        WebSocketMessage::Text("pong-still-alive".into())
    );

    // Exact 123-byte UTF-8 reason with a valid private-use code (4000) succeeds.
    let exact_123 = format!("{}a", "é".repeat(61)); // 122 + 1 = 123 bytes
    assert_eq!(exact_123.len(), 123);
    let mut close_fut = std::pin::pin!(conn.close(4000, exact_123.clone()));
    assert!(poll_pinned_timeout(close_fut.as_mut(), SHORT_WAIT).is_none());
    let close_frame = peer.recv_frame(WAIT);
    assert_eq!(close_frame.opcode, OPCODE_CLOSE);
    assert_eq!(close_frame.close_parts(), (Some(4000), exact_123));
    peer.send_close(Some(4000), "ok");
    assert_eq!(poll_pinned_timeout(close_fut.as_mut(), WAIT), Some(Ok(())));
}

#[test]
fn close_succeeds_even_with_full_send_queue() {
    // 1. Send queue full (16 messages, writes paused); close() is accepted (never QueueFull)
    //    and completes when writes resume and peer replies Close.
    {
        let (conn, _rx, peer, _clock) = connect_scripted();
        peer.pause_writes();

        let mut pending_sends = Vec::new();
        for i in 0..16 {
            let mut fut = Box::pin(conn.send_text(format!("queued-{i}")));
            assert!(
                poll_pinned_timeout(fut.as_mut(), Duration::from_millis(10)).is_none(),
                "queued send {i} should stay pending while writes are paused"
            );
            if i == 0 {
                assert!(
                    peer.wait_write_stalled(WAIT),
                    "first send must reach the stalled socket"
                );
            }
            pending_sends.push(fut);
        }
        assert_eq!(
            block_on_timeout(conn.send_text("overflow-17"), WAIT).unwrap(),
            Err(WebSocketError::QueueFull)
        );

        let mut close_fut = std::pin::pin!(conn.close(1000, "full-queue-close"));
        // Polling close must NOT return QueueFull.
        let early = poll_pinned_timeout(close_fut.as_mut(), SHORT_WAIT);
        assert_ne!(
            early,
            Some(Err(WebSocketError::QueueFull)),
            "close with a full send queue must never fail with QueueFull"
        );

        peer.resume_writes();
        // Drain frames until we observe the Close frame, then reply Close.
        let close_frame = loop {
            let frame = peer.recv_frame(WAIT);
            if frame.opcode == OPCODE_CLOSE {
                break frame;
            }
        };
        assert_eq!(
            close_frame.close_parts(),
            (Some(1000), "full-queue-close".into())
        );
        peer.send_close(Some(1000), "ack");

        assert_eq!(poll_pinned_timeout(close_fut.as_mut(), WAIT), Some(Ok(())));
        drop(pending_sends);
    }

    // 2. Send queue full AND writes remain permanently stalled: close() is accepted and
    //    gives up at the 2 s close timeout (not the 10 s stalled-write timeout).
    {
        let (conn, _rx, peer, clock) = connect_scripted();
        peer.pause_writes();

        let mut pending_sends = Vec::new();
        for i in 0..16 {
            let mut fut = Box::pin(conn.send_text(format!("stuck-{i}")));
            assert!(poll_pinned_timeout(fut.as_mut(), Duration::from_millis(10)).is_none());
            if i == 0 {
                assert!(peer.wait_write_stalled(WAIT));
            }
            pending_sends.push(fut);
        }
        assert_eq!(
            block_on_timeout(conn.send_text("overflow"), WAIT).unwrap(),
            Err(WebSocketError::QueueFull)
        );

        let mut close_fut = std::pin::pin!(conn.close(1000, "stalled-full-close"));
        assert!(poll_pinned_timeout(close_fut.as_mut(), SHORT_WAIT).is_none());

        assert!(
            clock.wait_for_sleep(Duration::from_secs(2), WAIT),
            "close with full stalled queue must arm the 2 s close timer"
        );
        clock.advance(Duration::from_secs(2));
        let res = poll_pinned_timeout(close_fut.as_mut(), WAIT)
            .expect("close with full stalled queue must give up at 2 s");
        assert_eq!(
            res,
            Ok(()),
            "stalled full-queue close giving up at 2 s must return Ok(())"
        );
        assert!(peer.wait_client_closed(WAIT));

        // Queued sends that could not be written must fail cleanly rather than hanging.
        for mut fut in pending_sends {
            let send_res = poll_pinned_timeout(fut.as_mut(), WAIT)
                .expect("queued send must resolve once connection closes");
            assert!(
                send_res.is_err(),
                "unwritten queued send must return an error after close gives up"
            );
        }
    }
}

// The peer can see the Ping before the driver arms the Pong timer. Receiving the
// text also proves that any preceding Pong from the peer has been processed.
fn wait_for_peer_input(peer: &ScriptedPeer, rx: &mut WebSocketReceiver) {
    peer.send_text("peer-input-barrier");
    assert_eq!(
        block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
        WebSocketMessage::Text("peer-input-barrier".into())
    );
}

#[test]
fn idle_ping_after_30s_and_matching_pong_keeps_quiet_connection_alive() {
    let (conn, mut rx, peer, clock) = connect_scripted();

    // 1. Quiet connection across 5 consecutive 30 s idle intervals (150+ virtual seconds).
    let mut ping_tokens = Vec::new();
    for cycle in 0..5 {
        assert!(
            clock.wait_for_sleep(Duration::from_secs(30), WAIT),
            "cycle {cycle}: driver must arm 30 s idle ping timer"
        );
        clock.advance(Duration::from_secs(29));
        assert!(
            peer.recv_frame_opt(SHORT_WAIT).is_none(),
            "cycle {cycle}: must not send Ping before 30 s"
        );

        clock.advance(Duration::from_secs(1));
        let ping = peer.recv_frame(WAIT);
        assert!(
            ping.fin && ping.masked && ping.opcode == OPCODE_PING,
            "cycle {cycle}: expected masked Ping frame at 30 s, got {ping:?}"
        );
        assert!(
            !ping.payload.is_empty(),
            "cycle {cycle}: Ping token must not be empty"
        );
        assert!(
            !ping_tokens.contains(&ping.payload),
            "cycle {cycle}: Ping token must be fresh across cycles"
        );
        ping_tokens.push(ping.payload.clone());

        // Wait 5 s (within the 10 s Pong deadline), then reply with the exact Ping payload.
        wait_for_peer_input(&peer, &mut rx);
        assert!(
            clock.wait_for_sleep(Duration::from_secs(10), WAIT),
            "cycle {cycle}: driver must arm 10 s pong deadline after Ping"
        );
        clock.advance(Duration::from_secs(5));
        peer.send_pong(&ping.payload);
        assert!(clock.wait_for_fresh_sleep(Duration::from_secs(30), WAIT));
        assert!(!peer.is_client_closed());
    }
    let sequential_tokens: Vec<Vec<u8>> = (1u64..=5).map(|n| n.to_be_bytes().to_vec()).collect();
    assert_ne!(
        ping_tokens, sequential_tokens,
        "Ping tokens must be unpredictable, not a predictable 1..=5 counter"
    );

    // 2. Inbound data resets the 30 s idle timer.
    assert!(clock.wait_for_fresh_sleep(Duration::from_secs(30), WAIT));
    clock.advance(Duration::from_secs(25));
    peer.send_text("keep-me-fresh");
    assert_eq!(
        block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
        WebSocketMessage::Text("keep-me-fresh".into())
    );
    assert!(
        clock.wait_for_fresh_sleep(Duration::from_secs(30), WAIT),
        "inbound text must reset the 30 s idle timer to now + 30 s"
    );
    clock.advance(Duration::from_secs(25));
    assert!(
        peer.recv_frame_opt(SHORT_WAIT).is_none(),
        "inbound text must reset the 30 s idle timer (no Ping after 25 s)"
    );
    clock.advance(Duration::from_secs(5));
    let ping = peer.recv_frame(WAIT);
    assert_eq!(ping.opcode, OPCODE_PING);
    peer.send_pong(&ping.payload);

    // 3. Peer-initiated Ping gets an automatic matching Pong without surfacing on `rx`.
    peer.send_ping(b"peer-hb-99");
    let pong = peer.recv_frame(WAIT);
    assert!(pong.fin && pong.masked && pong.opcode == OPCODE_PONG);
    assert_eq!(pong.payload, b"peer-hb-99");

    // Connection is still open and exchanges data after all quiet cycles.
    block_on_timeout(conn.send_text("after-quiet"), WAIT)
        .unwrap()
        .unwrap();
    assert_eq!(peer.recv_frame(WAIT).as_text(), "after-quiet");
    peer.send_text("still-healthy");
    assert_eq!(
        block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
        WebSocketMessage::Text("still-healthy".into())
    );
}

#[test]
fn late_pong_ends_connection_after_10s() {
    let (conn, mut rx, peer, clock) = connect_scripted();

    assert!(clock.wait_for_sleep(Duration::from_secs(30), WAIT));
    clock.advance(Duration::from_secs(30));
    let ping = peer.recv_frame(WAIT);
    assert_eq!(ping.opcode, OPCODE_PING);
    wait_for_peer_input(&peer, &mut rx);

    // At 9 s the connection is still open; once the 10 s deadline expires, a matching Pong
    // sent after the deadline cannot recover the connection.
    assert!(clock.wait_for_sleep(Duration::from_secs(10), WAIT));
    clock.advance(Duration::from_secs(9));
    thread::sleep(SHORT_WAIT);
    assert!(
        !peer.is_client_closed(),
        "connection must stay open at 9 s before the 10 s pong deadline"
    );

    clock.advance(Duration::from_secs(1));
    peer.send_pong(&ping.payload);
    assert!(
        peer.wait_client_closed(WAIT),
        "connection must close after 10 s even when a late matching Pong arrives"
    );
    assert_eq!(drain_to_error(&mut rx), WebSocketError::Timeout);
    assert!(
        block_on_timeout(conn.send_text("after-late-pong"), WAIT)
            .unwrap()
            .is_err(),
        "connection must stay dead after a late Pong"
    );
}

#[test]
fn wrong_pong_does_not_keep_connection_alive() {
    // 1. A wrong Pong is ignored per RFC 6455: the connection stays up until the original 10 s
    //    pong deadline and then fails with Timeout (never immediate Protocol).
    {
        let (_conn, mut rx, peer, clock) = connect_scripted();

        assert!(clock.wait_for_sleep(Duration::from_secs(30), WAIT));
        clock.advance(Duration::from_secs(30));
        let ping = peer.recv_frame(WAIT);
        assert_eq!(ping.opcode, OPCODE_PING);
        wait_for_peer_input(&peer, &mut rx);
        assert!(
            clock.wait_for_sleep(Duration::from_secs(10), WAIT),
            "driver must arm 10 s pong deadline after sending Ping"
        );

        let mut wrong_payload = ping.payload.clone();
        if let Some(first) = wrong_payload.first_mut() {
            *first ^= 0xff;
        } else {
            wrong_payload.extend_from_slice(b"wrong");
        }
        assert_ne!(wrong_payload, ping.payload);

        clock.advance(Duration::from_secs(4));
        peer.send_pong(&wrong_payload);
        wait_for_peer_input(&peer, &mut rx);
        assert!(
            !peer.is_client_closed(),
            "wrong Pong must be ignored rather than closing immediately"
        );

        // 9 s after Ping (5 s after wrong Pong): still open under the original 10 s deadline.
        clock.advance(Duration::from_secs(5));
        thread::sleep(SHORT_WAIT);
        assert!(
            !peer.is_client_closed(),
            "connection must stay up at 9 s until the original 10 s pong deadline"
        );

        // 10 s after Ping (only 6 s after wrong Pong): original deadline expires with Timeout.
        clock.advance(Duration::from_secs(1));
        assert!(
            peer.wait_client_closed(WAIT),
            "connection must close at the original 10 s deadline after a wrong Pong"
        );
        assert_eq!(drain_to_error(&mut rx), WebSocketError::Timeout);
    }

    // 2. A real matching Pong arriving after a wrong Pong (and before the 10 s deadline)
    //    keeps the connection open.
    {
        let (conn, mut rx, peer, clock) = connect_scripted();

        assert!(clock.wait_for_sleep(Duration::from_secs(30), WAIT));
        clock.advance(Duration::from_secs(30));
        let ping = peer.recv_frame(WAIT);
        assert_eq!(ping.opcode, OPCODE_PING);
        wait_for_peer_input(&peer, &mut rx);
        assert!(clock.wait_for_sleep(Duration::from_secs(10), WAIT));

        let mut wrong_payload = ping.payload.clone();
        wrong_payload[0] ^= 0xff;
        clock.advance(Duration::from_secs(4));
        peer.send_pong(&wrong_payload);
        assert!(peer.wait_server_bytes_drained(WAIT));

        clock.advance(Duration::from_secs(3));
        peer.send_pong(&ping.payload);
        // Delivery of the following text proves the driver processed the matching Pong.
        wait_for_peer_input(&peer, &mut rx);

        // Advancing past the original 10 s deadline must leave the connection open.
        clock.advance(Duration::from_secs(5));
        thread::sleep(SHORT_WAIT);
        assert!(
            !peer.is_client_closed(),
            "real matching Pong before deadline must keep connection open"
        );
        block_on_timeout(conn.send_text("alive-after-real-pong"), WAIT)
            .unwrap()
            .unwrap();
        assert_eq!(peer.recv_frame(WAIT).as_text(), "alive-after-real-pong");
        peer.send_text("peer-alive");
        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
            WebSocketMessage::Text("peer-alive".into())
        );
    }
}

#[test]
fn sent_message_limit_1_mib_exact_allowed_and_over_refused() {
    let (conn, mut rx, peer, _clock) = connect_scripted();

    // Exact 1 MiB text and binary are allowed.
    let text_1m = "t".repeat(ONE_MIB);
    block_on_timeout(conn.send_text(text_1m.clone()), WAIT)
        .unwrap()
        .expect("exact 1 MiB text must be allowed");
    let tf = peer.recv_frame(WAIT);
    assert_eq!(tf.opcode, OPCODE_TEXT);
    assert_eq!(tf.payload.len(), ONE_MIB);
    assert_eq!(tf.as_text(), text_1m);

    let bin_1m = vec![0xab; ONE_MIB];
    block_on_timeout(conn.send_binary(bin_1m.clone()), WAIT)
        .unwrap()
        .expect("exact 1 MiB binary must be allowed");
    let bf = peer.recv_frame(WAIT);
    assert_eq!(bf.opcode, OPCODE_BINARY);
    assert_eq!(bf.payload, bin_1m);

    // 1 MiB + 1 byte text and binary are refused with MessageTooLarge without closing.
    let text_over = "x".repeat(ONE_MIB + 1);
    assert_eq!(
        block_on_timeout(conn.send_text(text_over), WAIT).unwrap(),
        Err(WebSocketError::MessageTooLarge)
    );
    let bin_over = vec![0xcd; ONE_MIB + 1];
    assert_eq!(
        block_on_timeout(conn.send_binary(bin_over), WAIT).unwrap(),
        Err(WebSocketError::MessageTooLarge)
    );

    assert!(
        peer.try_recv_frame().is_none(),
        "over-limit outgoing messages must never be written to the wire"
    );
    assert!(!peer.is_client_closed());

    // Connection remains usable after refusing over-limit sends.
    block_on_timeout(conn.send_text("ok-after-limit"), WAIT)
        .unwrap()
        .unwrap();
    assert_eq!(peer.recv_frame(WAIT).as_text(), "ok-after-limit");
    peer.send_text("peer-ok");
    assert_eq!(
        block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
        WebSocketMessage::Text("peer-ok".into())
    );
}

#[test]
fn received_message_and_frame_limits_1_mib_single_and_fragmented() {
    // 1. Exact 1 MiB single text, single binary, and fragmented (4 x 256 KiB) all succeed.
    {
        let (_conn, mut rx, peer, _clock) = connect_scripted();
        let text_1m = "a".repeat(ONE_MIB);
        peer.send_text(&text_1m);
        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
            WebSocketMessage::Text(text_1m)
        );

        let bin_1m = vec![0x5a; ONE_MIB];
        peer.send_binary(&bin_1m);
        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
            WebSocketMessage::Binary(bin_1m)
        );

        let quarter = vec![0x77; ONE_MIB / 4];
        peer.send_fragmented(OPCODE_BINARY, &[&quarter, &quarter, &quarter, &quarter]);
        let reassembled = block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap();
        assert_eq!(reassembled, WebSocketMessage::Binary(vec![0x77; ONE_MIB]));
    }

    // 2. Single received frame of 1 MiB + 1 byte ends the connection with MessageTooLarge.
    {
        let (_conn, mut rx, peer, _clock) = connect_scripted();
        let over_bin = vec![0x11; ONE_MIB + 1];
        peer.send_binary(&over_bin);
        assert_eq!(drain_to_error(&mut rx), WebSocketError::MessageTooLarge);
        assert!(peer.wait_client_closed(WAIT));
    }

    // 3. Fragmented message where every frame is <= 1 MiB (512 KiB + 512 KiB + 1 byte)
    //    but total message exceeds 1 MiB ends the connection with MessageTooLarge.
    {
        let (_conn, mut rx, peer, _clock) = connect_scripted();
        let half = vec![b'z'; ONE_MIB / 2];
        peer.send_fragmented(OPCODE_TEXT, &[&half, &half, b"!"]);
        assert_eq!(drain_to_error(&mut rx), WebSocketError::MessageTooLarge);
        assert!(peer.wait_client_closed(WAIT));
    }

    // 4. Fragmented message where a single continuation frame exceeds 1 MiB ends with MessageTooLarge.
    {
        let (_conn, mut rx, peer, _clock) = connect_scripted();
        let over_cont = vec![0x22; ONE_MIB + 1];
        let mut raw = encode_server_frame(false, OPCODE_BINARY, b"head");
        raw.extend_from_slice(&encode_server_frame(
            true,
            peer_support::OPCODE_CONTINUATION,
            &over_cont,
        ));
        peer.send_raw(&raw);
        assert_eq!(drain_to_error(&mut rx), WebSocketError::MessageTooLarge);
        assert!(peer.wait_client_closed(WAIT));
    }
}

#[test]
fn outbound_queue_bounds_16_messages_and_2_mib_return_queue_full() {
    // 1. 16 queued messages allowed; 17th returns QueueFull; resuming flushes all 16 in order.
    {
        let (conn, _rx, peer, _clock) = connect_scripted();
        peer.pause_writes();

        let mut futs: Vec<PendingSend> = Vec::new();
        for i in 0..16 {
            let mut fut = Box::pin(conn.send_text(format!("m-{i}")));
            assert!(
                poll_pinned_timeout(fut.as_mut(), Duration::from_millis(10)).is_none(),
                "message {i} must stay pending while writes are paused"
            );
            if i == 0 {
                assert!(peer.wait_write_stalled(WAIT));
            }
            futs.push(fut);
        }

        // 17th send must be refused immediately with QueueFull.
        assert_eq!(
            block_on_timeout(conn.send_text("m-16-overflow"), WAIT).unwrap(),
            Err(WebSocketError::QueueFull)
        );

        peer.resume_writes();
        for (i, mut fut) in futs.into_iter().enumerate() {
            assert_eq!(
                poll_pinned_timeout(fut.as_mut(), WAIT),
                Some(Ok(())),
                "queued message {i} must complete once writes resume"
            );
            let frame = peer.recv_frame(WAIT);
            assert_eq!(frame.as_text(), format!("m-{i}"));
        }
    }

    // 2. 2 MiB outbound byte bound (two 1 MiB messages = 2 MiB, count = 2 < 16);
    //    3rd 1-byte message must return QueueFull.
    {
        let (conn, _rx, peer, _clock) = connect_scripted();
        peer.pause_writes();

        let payload_a = vec![0x1a; ONE_MIB];
        let payload_b = vec![0x2b; ONE_MIB];

        let mut fut1 = std::pin::pin!(conn.send_binary(payload_a.clone()));
        assert!(poll_pinned_timeout(fut1.as_mut(), Duration::from_millis(10)).is_none());
        assert!(peer.wait_write_stalled(WAIT));

        let mut fut2 = std::pin::pin!(conn.send_binary(payload_b.clone()));
        assert!(poll_pinned_timeout(fut2.as_mut(), Duration::from_millis(10)).is_none());

        assert_eq!(
            block_on_timeout(conn.send_binary(vec![0xff]), WAIT).unwrap(),
            Err(WebSocketError::QueueFull),
            "3rd send pushing outbound queue past 2 MiB must fail with QueueFull"
        );

        peer.resume_writes();
        assert_eq!(poll_pinned_timeout(fut1.as_mut(), WAIT), Some(Ok(())));
        assert_eq!(poll_pinned_timeout(fut2.as_mut(), WAIT), Some(Ok(())));
        assert_eq!(peer.recv_frame(WAIT).payload, payload_a);
        assert_eq!(peer.recv_frame(WAIT).payload, payload_b);
    }
}

#[test]
fn stalled_reader_ends_connection_after_10s_at_16_messages_and_2_mib() {
    // 1. 16-message inbound queue full + 17th message, reader does not read -> 17th stays unread
    //    in the duplex and connection ends at 10 s.
    {
        let (_conn, mut rx, peer, clock) = connect_scripted();
        for i in 0..16 {
            peer.send_text(&format!("in-{i}"));
        }
        assert!(peer.wait_server_bytes_drained(WAIT));
        assert!(
            clock.wait_for_sleep(Duration::from_secs(10), WAIT),
            "full 16-message inbound queue must arm the 10 s stalled-reader timer"
        );
        let msg17 = encode_server_text("in-16");
        peer.send_raw(&msg17);
        thread::sleep(SHORT_WAIT);
        assert_eq!(
            peer.unread_server_bytes(),
            msg17.len(),
            "17th message bytes must remain unread in the duplex while 16-message queue is full"
        );

        clock.advance(Duration::from_secs(9));
        thread::sleep(SHORT_WAIT);
        assert!(
            !peer.is_client_closed(),
            "stalled reader must not close before 10 s"
        );
        assert_eq!(peer.unread_server_bytes(), msg17.len());

        clock.advance(Duration::from_secs(1));
        assert!(
            peer.wait_client_closed(WAIT),
            "stalled reader must end connection at 10 s"
        );
        assert_eq!(drain_to_error(&mut rx), WebSocketError::Timeout);
    }

    // 2. 2 MiB inbound byte bound (two 1 MiB messages + 3rd message) -> 3rd stays unread and
    //    connection ends at 10 s.
    {
        let (_conn, mut rx, peer, clock) = connect_scripted();
        let one_mib = vec![0x33; ONE_MIB];
        peer.send_binary(&one_mib);
        peer.send_binary(&one_mib);
        assert!(peer.wait_server_bytes_drained(WAIT));
        assert!(
            clock.wait_for_sleep(Duration::from_secs(10), WAIT),
            "full 2 MiB inbound queue must arm the 10 s stalled-reader timer"
        );
        let third = encode_server_binary(&[0x44; 64]);
        peer.send_raw(&third);
        thread::sleep(SHORT_WAIT);
        assert_eq!(
            peer.unread_server_bytes(),
            third.len(),
            "3rd message bytes must remain unread in the duplex while 2 MiB queue is full"
        );

        clock.advance(Duration::from_secs(9));
        thread::sleep(SHORT_WAIT);
        assert!(!peer.is_client_closed());
        assert_eq!(peer.unread_server_bytes(), third.len());

        clock.advance(Duration::from_secs(1));
        assert!(peer.wait_client_closed(WAIT));
        assert_eq!(drain_to_error(&mut rx), WebSocketError::Timeout);
    }

    // 3. Recovery: reading before 10 s clears the stall, pulls the 17th message from the duplex,
    //    and delivers all 17 messages intact.
    {
        let (_conn, mut rx, peer, clock) = connect_scripted();
        for i in 0..16 {
            peer.send_text(&format!("ok-{i}"));
        }
        assert!(peer.wait_server_bytes_drained(WAIT));
        assert!(clock.wait_for_sleep(Duration::from_secs(10), WAIT));

        let msg17 = encode_server_text("ok-16");
        peer.send_raw(&msg17);
        clock.advance(Duration::from_secs(5));
        thread::sleep(SHORT_WAIT);
        assert_eq!(
            peer.unread_server_bytes(),
            msg17.len(),
            "17th message must stay unread until the reader drains"
        );

        for i in 0..17 {
            let msg = block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap();
            assert_eq!(msg, WebSocketMessage::Text(format!("ok-{i}")));
            if i == 0 {
                assert!(
                    peer.wait_server_bytes_drained(WAIT),
                    "17th message must be read from the duplex once the reader frees a slot"
                );
            }
        }

        // Advancing another 10 s with an empty queue must NOT terminate the connection.
        clock.advance(Duration::from_secs(10));
        thread::sleep(SHORT_WAIT);
        assert!(!peer.is_client_closed());
    }
}

#[test]
fn stalled_write_ends_connection_after_10s() {
    let (conn, mut rx, peer, clock) = connect_scripted();
    peer.pause_writes();

    let mut send_fut = std::pin::pin!(conn.send_text("stalled-write-payload"));
    assert!(poll_pinned_timeout(send_fut.as_mut(), SHORT_WAIT).is_none());
    assert!(peer.wait_write_stalled(WAIT));
    assert!(
        clock.wait_for_sleep(Duration::from_secs(10), WAIT),
        "stalled write must arm the 10 s write timeout"
    );

    clock.advance(Duration::from_secs(9));
    assert!(
        poll_pinned_timeout(send_fut.as_mut(), SHORT_WAIT).is_none(),
        "stalled write must not time out before 10 s"
    );
    assert!(!peer.is_client_closed());

    clock.advance(Duration::from_secs(1));
    let err = poll_pinned_timeout(send_fut.as_mut(), WAIT)
        .expect("stalled write must fail at 10 s")
        .expect_err("stalled write must return Err");
    assert_eq!(err, WebSocketError::Timeout);
    assert!(peer.wait_client_closed(WAIT));
    assert_eq!(drain_to_error(&mut rx), WebSocketError::Timeout);
}

#[test]
fn owner_drop_ends_open_connection_and_stalled_send() {
    // 1. Dropping an open connection closes the transport and ends the receiver promptly.
    {
        let (conn, mut rx, peer, _clock) = connect_scripted();
        block_on_timeout(conn.send_text("before-drop"), WAIT)
            .unwrap()
            .unwrap();
        assert_eq!(peer.recv_frame(WAIT).as_text(), "before-drop");

        drop(conn);
        assert!(
            peer.wait_client_closed(WAIT),
            "dropping WebSocketConnection must close the underlying transport"
        );

        let end =
            block_on_timeout(rx.recv(), WAIT).expect("receiver must not hang after owner drop");
        match end {
            None => {}
            Some(Err(WebSocketError::Cancelled | WebSocketError::Closed)) => {
                assert!(block_on_timeout(rx.recv(), WAIT).unwrap().is_none());
            }
            other => panic!("unexpected receiver result after owner drop: {other:?}"),
        }
    }

    // 2. Dropping the owner while a send is stalled ends the send promptly and closes transport.
    {
        let (conn, _rx, peer, _clock) = connect_scripted();
        peer.pause_writes();

        let mut send_fut = std::pin::pin!(conn.send_text("stalled-on-drop"));
        assert!(poll_pinned_timeout(send_fut.as_mut(), SHORT_WAIT).is_none());
        assert!(peer.wait_write_stalled(WAIT));

        drop(conn);
        assert!(peer.wait_client_closed(WAIT));
        let err = poll_pinned_timeout(send_fut.as_mut(), WAIT)
            .expect("in-flight send must resolve promptly on owner drop")
            .expect_err("in-flight send must return an error on owner drop");
        assert!(
            matches!(err, WebSocketError::Cancelled | WebSocketError::Closed),
            "unexpected error for send interrupted by owner drop: {err:?}"
        );
    }
}

#[test]
fn cancel_racing_close_and_idempotent_close() {
    // 1. Owner drop racing an in-flight close() waiting for a silent peer.
    {
        let (conn, _rx, peer, _clock) = connect_scripted();
        let mut close_fut = std::pin::pin!(conn.close(1000, "race-owner-drop"));
        assert!(poll_pinned_timeout(close_fut.as_mut(), SHORT_WAIT).is_none());
        let frame = peer.recv_frame(WAIT);
        assert_eq!(frame.opcode, OPCODE_CLOSE);

        // Drop the owner while close() is awaiting the peer's Close reply.
        drop(conn);
        let res = poll_pinned_timeout(close_fut.as_mut(), WAIT)
            .expect("in-flight close() must resolve promptly when owner drops");
        assert_eq!(
            res,
            Err(WebSocketError::Cancelled),
            "owner drop while close() awaits a silent peer must return Cancelled"
        );
        assert!(peer.wait_client_closed(WAIT));
    }

    // 2. Dropping the close() future itself while in flight, then dropping owner.
    {
        let (conn, _rx, peer, _clock) = connect_scripted();
        {
            let mut close_fut = std::pin::pin!(conn.close(1000, "drop-close-fut"));
            assert!(poll_pinned_timeout(close_fut.as_mut(), SHORT_WAIT).is_none());
            let frame = peer.recv_frame(WAIT);
            assert_eq!(frame.opcode, OPCODE_CLOSE);
        }
        drop(conn);
        assert!(peer.wait_client_closed(WAIT));
        assert!(
            peer.try_recv_frame().is_none(),
            "dropping close future + owner must not emit a duplicate Close frame"
        );
    }

    // 3. Concurrent close() calls are idempotent and emit only one Close frame.
    {
        let (conn, _rx, peer, _clock) = connect_scripted();
        let mut c1 = std::pin::pin!(conn.close(1000, "first"));
        let mut c2 = std::pin::pin!(conn.close(1001, "second"));
        assert!(poll_pinned_timeout(c1.as_mut(), SHORT_WAIT).is_none());
        let _ = poll_pinned_timeout(c2.as_mut(), SHORT_WAIT);

        let frame = peer.recv_frame(WAIT);
        assert_eq!(frame.opcode, OPCODE_CLOSE);
        assert_eq!(frame.close_parts(), (Some(1000), "first".into()));

        peer.send_close(Some(1000), "ack");
        assert_eq!(poll_pinned_timeout(c1.as_mut(), WAIT), Some(Ok(())));
        let r2 = poll_pinned_timeout(c2.as_mut(), WAIT)
            .expect("second concurrent close must also resolve");
        assert!(
            matches!(r2, Ok(()) | Err(WebSocketError::Closed)),
            "unexpected second close result: {r2:?}"
        );
        assert!(peer.wait_client_closed(WAIT));
        assert!(
            peer.try_recv_frame().is_none(),
            "concurrent close calls must emit at most one Close frame"
        );
    }
}

#[test]
fn broken_connection_reports_typed_errors() {
    // 1. Abrupt EOF without a Close frame -> Transport.
    {
        let (_conn, mut rx, peer, _clock) = connect_scripted();
        peer.close_write();
        assert_eq!(drain_to_error(&mut rx), WebSocketError::Transport);
    }

    // 2. Socket read I/O error -> Transport.
    {
        let (_conn, mut rx, peer, _clock) = connect_scripted();
        peer.fail_reads(io::ErrorKind::ConnectionReset);
        assert_eq!(drain_to_error(&mut rx), WebSocketError::Transport);
    }

    // 3. Invalid UTF-8 bytes inside a Text frame -> Protocol.
    {
        let (_conn, mut rx, peer, _clock) = connect_scripted();
        peer.send_raw(&encode_server_frame(true, OPCODE_TEXT, &[0xff, 0xfe, 0xfd]));
        assert_eq!(drain_to_error(&mut rx), WebSocketError::Protocol);
        assert!(peer.wait_client_closed(WAIT));
    }

    // 4. Non-zero RSV bits without a negotiated extension -> Protocol.
    {
        let (_conn, mut rx, peer, _clock) = connect_scripted();
        peer.send_raw(&encode_server_frame_with_rsv(
            true,
            0b100,
            OPCODE_TEXT,
            b"bad-rsv",
        ));
        assert_eq!(drain_to_error(&mut rx), WebSocketError::Protocol);
        assert!(peer.wait_client_closed(WAIT));
    }
}

#[test]
fn backpressure_leaves_next_message_unread_in_duplex_until_reader_drains() {
    // 1. Count bound (16 messages): 17th message stays unread in the duplex until reader drains.
    {
        let (_conn, mut rx, peer, clock) = connect_scripted();
        for i in 0..16 {
            peer.send_text(&format!("bp-{i}"));
        }
        assert!(peer.wait_server_bytes_drained(WAIT));
        assert!(
            clock.wait_for_sleep(Duration::from_secs(10), WAIT),
            "full 16-message queue must arm stalled-reader timer"
        );

        let msg17 = encode_server_text("bp-16-deferred");
        peer.send_raw(&msg17);
        thread::sleep(SHORT_WAIT);
        assert_eq!(
            peer.unread_server_bytes(),
            msg17.len(),
            "17th message bytes must not be read from the socket while queue is full"
        );

        // Drain the first queued message; only then may the driver read and queue the 17th.
        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
            WebSocketMessage::Text("bp-0".into())
        );
        assert!(
            peer.wait_server_bytes_drained(WAIT),
            "17th message must be read once the reader drains a slot"
        );
        for i in 1..16 {
            assert_eq!(
                block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
                WebSocketMessage::Text(format!("bp-{i}"))
            );
        }
        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
            WebSocketMessage::Text("bp-16-deferred".into())
        );
    }

    // 2. Byte bound (2 MiB): 3rd message stays unread in the duplex until reader drains.
    {
        let (_conn, mut rx, peer, clock) = connect_scripted();
        let one_mib_a = vec![0x61; ONE_MIB];
        let one_mib_b = vec![0x62; ONE_MIB];
        peer.send_binary(&one_mib_a);
        peer.send_binary(&one_mib_b);
        assert!(peer.wait_server_bytes_drained(WAIT));
        assert!(
            clock.wait_for_sleep(Duration::from_secs(10), WAIT),
            "full 2 MiB queue must arm stalled-reader timer"
        );

        let third_payload = vec![0x63; 4096];
        let third_raw = encode_server_binary(&third_payload);
        peer.send_raw(&third_raw);
        thread::sleep(SHORT_WAIT);
        assert_eq!(
            peer.unread_server_bytes(),
            third_raw.len(),
            "3rd message bytes must stay unread in the duplex while 2 MiB queue is full"
        );

        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
            WebSocketMessage::Binary(one_mib_a)
        );
        assert!(
            peer.wait_server_bytes_drained(WAIT),
            "3rd message must be read once the reader frees byte budget"
        );
        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
            WebSocketMessage::Binary(one_mib_b)
        );
        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
            WebSocketMessage::Binary(third_payload)
        );
    }
}

#[test]
fn fragmented_message_over_1_mib_rejected_on_continuation_header_alone() {
    // 1. 1 MiB non-final binary frame followed by ONLY a continuation header promising 1 MiB.
    {
        let (_conn, mut rx, peer, _clock) = connect_scripted();
        let first = vec![0xaa; ONE_MIB];
        peer.send_raw(&encode_server_frame(false, OPCODE_BINARY, &first));
        assert!(peer.wait_server_bytes_drained(WAIT));

        let header_only = encode_server_frame_header(true, OPCODE_CONTINUATION, ONE_MIB as u64);
        peer.send_raw(&header_only);

        assert_eq!(drain_to_error(&mut rx), WebSocketError::MessageTooLarge);
        assert!(peer.wait_client_closed(WAIT));
    }

    // 2. 600 KiB non-final text frame followed by ONLY a continuation header promising 512 KiB
    //    (each frame <= 1 MiB, aggregate 1112 KiB > 1 MiB, zero continuation body bytes sent).
    {
        let (_conn, mut rx, peer, _clock) = connect_scripted();
        let first = vec![b'q'; 600 * 1024];
        peer.send_raw(&encode_server_frame(false, OPCODE_TEXT, &first));
        assert!(peer.wait_server_bytes_drained(WAIT));

        let header_only =
            encode_server_frame_header(true, OPCODE_CONTINUATION, (512 * 1024) as u64);
        peer.send_raw(&header_only);

        assert_eq!(drain_to_error(&mut rx), WebSocketError::MessageTooLarge);
        assert!(peer.wait_client_closed(WAIT));
    }

    // 3. 1 MiB non-final binary frame followed by ONLY a continuation header promising 1 byte.
    {
        let (_conn, mut rx, peer, _clock) = connect_scripted();
        let first = vec![0xbb; ONE_MIB];
        peer.send_raw(&encode_server_frame(false, OPCODE_BINARY, &first));
        assert!(peer.wait_server_bytes_drained(WAIT));

        let header_only = encode_server_frame_header(true, OPCODE_CONTINUATION, 1);
        peer.send_raw(&header_only);

        assert_eq!(drain_to_error(&mut rx), WebSocketError::MessageTooLarge);
        assert!(peer.wait_client_closed(WAIT));
    }
}

#[test]
fn invalid_peer_close_codes_are_protocol_errors_in_both_directions() {
    for bad_code in [999u16, 1004, 1005, 1006, 1015, 2999, 5000] {
        // 1. Peer closes first with an invalid close code -> Protocol error, never Closed.
        {
            let (_conn, mut rx, peer, _clock) = connect_scripted();
            peer.send_close(Some(bad_code), "invalid-peer-first");

            let item = block_on_timeout(rx.recv(), WAIT)
                .unwrap_or_else(|_| panic!("timed out waiting for error on peer close {bad_code}"))
                .unwrap_or_else(|| {
                    panic!("receiver ended with None for invalid peer close {bad_code}")
                });
            assert_eq!(
                item,
                Err(WebSocketError::Protocol),
                "peer-initiated invalid close code {bad_code} must be Protocol, never Closed"
            );
            assert!(
                block_on_timeout(rx.recv(), WAIT).unwrap().is_none(),
                "receiver must end after Protocol error for peer close {bad_code}"
            );
            assert!(peer.wait_client_closed(WAIT));
        }

        // 2. Owner closes first, peer replies with an invalid close code -> Protocol error on
        //    both close() and receiver, never Closed.
        {
            let (conn, mut rx, peer, _clock) = connect_scripted();
            let mut close_fut = std::pin::pin!(conn.close(1000, "owner-first"));
            assert!(poll_pinned_timeout(close_fut.as_mut(), SHORT_WAIT).is_none());
            let frame = peer.recv_frame(WAIT);
            assert_eq!(frame.opcode, OPCODE_CLOSE);

            peer.send_close(Some(bad_code), "invalid-peer-reply");

            let close_res = poll_pinned_timeout(close_fut.as_mut(), WAIT)
                .unwrap_or_else(|| panic!("close() timed out on invalid peer reply {bad_code}"));
            assert_eq!(
                close_res,
                Err(WebSocketError::Protocol),
                "invalid peer close reply {bad_code} must fail close() with Protocol"
            );

            let item = block_on_timeout(rx.recv(), WAIT)
                .unwrap_or_else(|_| panic!("rx timed out on invalid peer reply {bad_code}"))
                .unwrap_or_else(|| {
                    panic!("receiver ended with None for invalid peer reply {bad_code}")
                });
            assert_eq!(
                item,
                Err(WebSocketError::Protocol),
                "invalid peer close reply {bad_code} must yield Protocol on receiver, never Closed"
            );
            assert!(block_on_timeout(rx.recv(), WAIT).unwrap().is_none());
            assert!(peer.wait_client_closed(WAIT));
        }
    }
}

#[test]
fn valid_peer_close_delivered_even_when_reply_write_fails_or_blocks() {
    // 1. Reply write fails immediately (BrokenPipe) -> receiver still gets Closed { code, reason }.
    {
        let (_conn, mut rx, peer, _clock) = connect_scripted();
        peer.fail_writes(io::ErrorKind::BrokenPipe);
        peer.send_text("last-before-broken-reply");
        peer.send_close(Some(1001), "peer-going-away");

        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
            WebSocketMessage::Text("last-before-broken-reply".into())
        );
        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap(),
            Some(Ok(WebSocketMessage::Closed {
                code: Some(1001),
                reason: "peer-going-away".into(),
            })),
            "valid peer Close must be delivered even when the reply write fails immediately"
        );
        assert!(block_on_timeout(rx.recv(), WAIT).unwrap().is_none());
        assert!(peer.wait_client_closed(WAIT));
    }

    // 2. Reply write stays blocked through the 2 s close deadline -> receiver still gets
    //    Closed { code, reason } as its last event, not Timeout.
    {
        let (_conn, mut rx, peer, clock) = connect_scripted();
        peer.pause_writes();
        peer.send_text("last-before-stalled-reply");
        peer.send_close(Some(1000), "peer-normal-blocked-reply");

        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
            WebSocketMessage::Text("last-before-stalled-reply".into())
        );
        assert!(
            peer.wait_write_stalled(WAIT),
            "close reply write must stall while writes are paused"
        );
        assert!(
            clock.wait_for_sleep(Duration::from_secs(2), WAIT),
            "peer close with blocked reply must arm the 2 s close deadline"
        );

        clock.advance(Duration::from_secs(1));
        thread::sleep(SHORT_WAIT);
        assert!(
            !peer.is_client_closed(),
            "blocked peer-close reply must wait for the 2 s close deadline"
        );

        clock.advance(Duration::from_secs(1));
        assert!(peer.wait_client_closed(WAIT));
        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap(),
            Some(Ok(WebSocketMessage::Closed {
                code: Some(1000),
                reason: "peer-normal-blocked-reply".into(),
            })),
            "valid peer Close must still be the last event after reply write hits close deadline"
        );
        assert!(block_on_timeout(rx.recv(), WAIT).unwrap().is_none());
    }
}

#[test]
fn paused_ping_write_ignores_early_matching_pong_until_written() {
    // 1. Early Pong matching the paused Ping's token does NOT satisfy the Ping; once the Ping
    //    is written, the 10 s Pong deadline still expires if no post-write Pong arrives.
    {
        let (_conn, mut rx, peer, clock) = connect_scripted();
        peer.pause_writes();

        assert!(clock.wait_for_sleep(Duration::from_secs(30), WAIT));
        clock.advance(Duration::from_secs(30));

        let stalled_ping = peer.wait_stalled_frame(WAIT);
        assert!(stalled_ping.fin && stalled_ping.masked && stalled_ping.opcode == OPCODE_PING);
        assert!(!stalled_ping.payload.is_empty());

        // Peer sends a Pong with the exact token while the Ping write is still paused.
        peer.send_pong(&stalled_ping.payload);
        wait_for_peer_input(&peer, &mut rx);
        // Advance 1 s while the write is still paused so the old 10 s write-stall timer has
        // deadline 40 s while the post-write 10 s Pong timer gets a fresh deadline at 41 s.
        clock.advance(Duration::from_secs(1));
        thread::sleep(SHORT_WAIT);
        assert!(!peer.is_client_closed());

        // Now let the Ping finish writing onto the wire.
        peer.resume_writes();
        let ping = peer.recv_frame(WAIT);
        assert_eq!(ping.opcode, OPCODE_PING);
        assert_eq!(ping.payload, stalled_ping.payload);

        assert!(
            clock.wait_for_fresh_sleep(Duration::from_secs(10), WAIT),
            "driver must arm a fresh 10 s Pong deadline after the Ping is written"
        );
        clock.advance(Duration::from_secs(9));
        thread::sleep(SHORT_WAIT);
        assert!(!peer.is_client_closed());

        clock.advance(Duration::from_secs(1));
        assert!(
            peer.wait_client_closed(WAIT),
            "early Pong sent before Ping was written must not prevent Pong timeout"
        );
        assert_eq!(drain_to_error(&mut rx), WebSocketError::Timeout);
    }

    // 2. After an ignored early Pong, a real matching Pong sent AFTER the Ping reaches the wire
    //    keeps the connection open.
    {
        let (conn, mut rx, peer, clock) = connect_scripted();
        peer.pause_writes();

        assert!(clock.wait_for_sleep(Duration::from_secs(30), WAIT));
        clock.advance(Duration::from_secs(30));
        let stalled_ping = peer.wait_stalled_frame(WAIT);
        assert_eq!(stalled_ping.opcode, OPCODE_PING);

        peer.send_pong(&stalled_ping.payload);
        wait_for_peer_input(&peer, &mut rx);
        clock.advance(Duration::from_secs(1));

        peer.resume_writes();
        let ping = peer.recv_frame(WAIT);
        assert_eq!(ping.opcode, OPCODE_PING);
        assert_eq!(ping.payload, stalled_ping.payload);
        assert!(clock.wait_for_fresh_sleep(Duration::from_secs(10), WAIT));

        clock.advance(Duration::from_secs(5));
        peer.send_pong(&ping.payload);
        wait_for_peer_input(&peer, &mut rx);

        clock.advance(Duration::from_secs(10));
        thread::sleep(SHORT_WAIT);
        assert!(
            !peer.is_client_closed(),
            "matching Pong after Ping was written must keep connection open"
        );
        block_on_timeout(conn.send_text("post-write-pong-ok"), WAIT)
            .unwrap()
            .unwrap();
        assert_eq!(peer.recv_frame(WAIT).as_text(), "post-write-pong-ok");
        peer.send_text("still-up");
        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
            WebSocketMessage::Text("still-up".into())
        );
    }
}

#[test]
fn close_deadline_counts_from_close_call_when_driver_is_busy() {
    let (conn, mut rx, peer, clock) = connect_scripted();

    // Deterministically hold the driver task inside `TestDuplex::poll_read` so it cannot
    // observe `conn.close()` until we release the gate 1 virtual second later.
    let gate = peer.arm_read_gate();
    peer.send_text("busy-driver-payload");
    assert!(
        peer.wait_read_gate_entered(WAIT),
        "driver must enter the read gate"
    );

    // At t = 0 s (while driver is busy), start close() and poll it once.
    let mut close_fut = std::pin::pin!(conn.close(1000, "busy-close"));
    assert!(poll_pinned_timeout(close_fut.as_mut(), Duration::from_millis(20)).is_none());

    // Advance the clock 1 s while the driver still has not seen the close request.
    clock.advance(Duration::from_secs(1));
    drop(gate);

    // Driver finishes reading the inbound text, sees the close request at t = 1 s, and sends Close.
    let frame = peer.recv_frame(WAIT);
    assert_eq!(frame.opcode, OPCODE_CLOSE);
    assert_eq!(frame.close_parts(), (Some(1000), "busy-close".into()));

    assert!(
        clock.wait_for_polled_sleep_within(Duration::from_secs(2), WAIT),
        "driver must poll the close deadline timer"
    );

    // At t = 1.9 s from the close() call (0.9 s after driver saw it): still waiting.
    clock.advance(Duration::from_millis(900));
    assert!(
        poll_pinned_timeout(close_fut.as_mut(), SHORT_WAIT).is_none(),
        "close must not time out at 1.9 s from the close() call"
    );
    assert!(!peer.is_client_closed());

    // At t = 2.0 s from the close() call (only 1.0 s after driver saw it): deadline expires!
    clock.advance(Duration::from_millis(100));
    let res = poll_pinned_timeout(close_fut.as_mut(), WAIT)
        .expect("close must complete at 2 s from the close() call, not 2 s after driver sees it");
    assert_eq!(res, Ok(()));
    assert!(peer.wait_client_closed(WAIT));

    assert_eq!(
        block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
        WebSocketMessage::Text("busy-driver-payload".into())
    );
    assert!(block_on_timeout(rx.recv(), WAIT).unwrap().is_none());
}

#[test]
fn message_and_error_debug_omit_content_bytes_and_reason() {
    let secret_text = "secret-debug-text-content-alpha";
    let secret_bin_ascii = b"secret-debug-bin-beta";
    // Distinctive byte values (213, 217, 221, 227) cannot collide with the payload length (25).
    let mut secret_bin = secret_bin_ascii.to_vec();
    secret_bin.extend_from_slice(&[213, 217, 221, 227]);
    let secret_reason = "secret-debug-close-reason-gamma";

    let text_dbg = format!("{:?}", WebSocketMessage::Text(secret_text.into()));
    let bin_dbg = format!("{:?}", WebSocketMessage::Binary(secret_bin.clone()));
    let closed_with_code_dbg = format!(
        "{:?}",
        WebSocketMessage::Closed {
            code: Some(1001),
            reason: secret_reason.into(),
        }
    );
    let closed_no_code_dbg = format!(
        "{:?}",
        WebSocketMessage::Closed {
            code: None,
            reason: secret_reason.into(),
        }
    );

    assert!(
        !text_dbg.contains(secret_text) && !text_dbg.contains("alpha"),
        "Text Debug leaked message content: {text_dbg}"
    );
    for forbidden in [
        "secret-debug-bin-beta",
        "beta",
        "213",
        "217",
        "221",
        "227",
        "d5",
        "d9",
    ] {
        assert!(
            !bin_dbg.to_ascii_lowercase().contains(forbidden),
            "Binary Debug leaked payload bytes ({forbidden}): {bin_dbg}"
        );
    }
    assert!(
        !closed_with_code_dbg.contains(secret_reason) && !closed_with_code_dbg.contains("gamma"),
        "Closed (with code) Debug leaked close reason: {closed_with_code_dbg}"
    );
    assert!(
        !closed_no_code_dbg.contains(secret_reason) && !closed_no_code_dbg.contains("gamma"),
        "Closed (no code) Debug leaked close reason: {closed_no_code_dbg}"
    );

    // Also format real messages received over a connection.
    {
        let (_conn, mut rx, peer, _clock) = connect_scripted();
        peer.send_text(secret_text);
        peer.send_binary(&secret_bin);
        peer.send_close(Some(1000), secret_reason);

        let rx_text = block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap();
        let rx_bin = block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap();
        let rx_closed = block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap();
        let combined = format!("{rx_text:?} | {rx_bin:?} | {rx_closed:?}").to_ascii_lowercase();
        for forbidden in [
            secret_text,
            "secret-debug-bin-beta",
            secret_reason,
            "213",
            "217",
            "221",
            "227",
        ] {
            assert!(
                !combined.contains(forbidden),
                "received WebSocketMessage Debug leaked ({forbidden}): {combined}"
            );
        }
    }

    // Exhaustive check of every WebSocketError variant's Debug and Display output.
    let all_errors = [
        WebSocketError::InvalidUrl,
        WebSocketError::UrlTooLong,
        WebSocketError::DisallowedScheme,
        WebSocketError::DisallowedHeader,
        WebSocketError::HeadersTooLarge,
        WebSocketError::BadStatus(418),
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
    ];
    for error in all_errors {
        // Exhaustive match keeps this test in sync if a new variant is added.
        match error {
            WebSocketError::InvalidUrl
            | WebSocketError::UrlTooLong
            | WebSocketError::DisallowedScheme
            | WebSocketError::DisallowedHeader
            | WebSocketError::HeadersTooLarge
            | WebSocketError::BadStatus(_)
            | WebSocketError::RedirectRefused(_)
            | WebSocketError::InvalidHandshake
            | WebSocketError::Unavailable
            | WebSocketError::Timeout
            | WebSocketError::Proxy
            | WebSocketError::Tls
            | WebSocketError::Transport
            | WebSocketError::QueueFull
            | WebSocketError::MessageTooLarge
            | WebSocketError::InvalidLimit
            | WebSocketError::InvalidCloseCode
            | WebSocketError::CloseReasonTooLong
            | WebSocketError::Protocol
            | WebSocketError::Closed
            | WebSocketError::Cancelled => (),
        };
        let rendered = format!("{error:?} | {error}").to_ascii_lowercase();
        for forbidden in [secret_text, "secret-debug-bin-beta", secret_reason] {
            assert!(
                !rendered.contains(forbidden),
                "WebSocketError formatting leaked ({forbidden}): {rendered}"
            );
        }
    }

    // Real errors produced by operations carrying planted secrets must not leak them.
    {
        let (conn, mut rx, peer, _clock) = connect_scripted();
        let bad_close_err = block_on_timeout(conn.close(1005, secret_reason), WAIT)
            .unwrap()
            .unwrap_err();
        let long_reason = format!("{secret_reason}-{}", "z".repeat(120));
        let long_reason_err = block_on_timeout(conn.close(1000, long_reason), WAIT)
            .unwrap()
            .unwrap_err();
        let big_text = format!("{secret_text}{}", "a".repeat(ONE_MIB));
        let big_text_err = block_on_timeout(conn.send_text(big_text), WAIT)
            .unwrap()
            .unwrap_err();
        peer.send_close(Some(1005), secret_reason);
        let proto_err = drain_to_error(&mut rx);

        for err in [bad_close_err, long_reason_err, big_text_err, proto_err] {
            let rendered = format!("{err:?} | {err}").to_ascii_lowercase();
            for forbidden in [secret_text, secret_reason] {
                assert!(
                    !rendered.contains(forbidden),
                    "real WebSocketError formatting leaked ({forbidden}): {rendered}"
                );
            }
        }
    }
}

#[test]
fn raised_max_message_bytes_sent_received_fragmented_and_isolated() {
    let client = test_client();
    let raised = 2 * ONE_MIB;
    let small = 1024;
    let max_limit = 16 * ONE_MIB;

    let connect_with_limit = |limit: usize| {
        let (duplex, peer) = test_duplex();
        let clock = ManualClock::new();
        let mut conn = block_on_timeout(
            client.connect_websocket_with_stream_for_test(
                WebSocketOptions::new("wss://scripted.test/ws-limit").max_message_bytes(limit),
                duplex,
                None,
                Arc::new(clock),
            ),
            WAIT,
        )
        .unwrap()
        .expect("scripted connect with valid limit must succeed");
        let rx = conn.take_receiver().unwrap();
        (conn, rx, peer)
    };

    // 1. Sent: exact raised limit allowed, +1 refused without closing.
    {
        let (conn, _rx, peer) = connect_with_limit(raised);
        let exact = vec![0x51; raised];
        block_on_timeout(conn.send_binary(exact.clone()), WAIT)
            .unwrap()
            .expect("exact raised binary send must be allowed");
        assert_eq!(peer.recv_frame(WAIT).payload, exact);

        assert_eq!(
            block_on_timeout(conn.send_binary(vec![0x52; raised + 1]), WAIT).unwrap(),
            Err(WebSocketError::MessageTooLarge)
        );
        assert!(peer.try_recv_frame().is_none());
        assert!(!peer.is_client_closed());
    }

    // 2. Received: exact raised single frame allowed; exact raised fragmented message whose
    //    last frame is empty must arrive; +1 fails with MessageTooLarge.
    {
        let (_conn, mut rx, peer) = connect_with_limit(raised);
        let exact = vec![0x61; raised];
        peer.send_binary(&exact);
        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
            WebSocketMessage::Binary(exact)
        );

        let part_a = vec![0x71; ONE_MIB];
        let part_b = vec![0x72; ONE_MIB];
        peer.send_fragmented(OPCODE_BINARY, &[&part_a, &part_b, &[]]);
        let mut expected = Vec::with_capacity(raised);
        expected.extend_from_slice(&part_a);
        expected.extend_from_slice(&part_b);
        assert_eq!(
            block_on_timeout(rx.recv(), WAIT).unwrap().unwrap().unwrap(),
            WebSocketMessage::Binary(expected)
        );

        peer.send_binary(&vec![0x73; raised + 1]);
        assert_eq!(drain_to_error(&mut rx), WebSocketError::MessageTooLarge);
        assert!(peer.wait_client_closed(WAIT));
    }

    // 3. Invalid limits (0 and 16 MiB + 1) are refused before connecting; 16 MiB is accepted.
    {
        let accepts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let accepts_server = Arc::clone(&accepts);
        let server = WsServer::start(move |req, stream| {
            accepts_server.fetch_add(1, Ordering::SeqCst);
            let key = req.header("sec-websocket-key").unwrap();
            write_101_response(stream, key, &[], &[]);
            let mut buf = [0u8; 64];
            let _ = stream.read(&mut buf);
        });
        let cap = LoopbackCapability::new(server.addr).unwrap();

        for bad_limit in [0usize, max_limit + 1] {
            let err = block_on_timeout(
                client.connect_websocket(
                    WebSocketOptions::new(server.ws_url("/bad-limit"))
                        .loopback(cap.clone())
                        .max_message_bytes(bad_limit),
                ),
                WAIT,
            )
            .unwrap()
            .err();
            assert_eq!(err, Some(WebSocketError::InvalidLimit));

            let (duplex, _peer) = test_duplex();
            let err = block_on_timeout(
                client.connect_websocket_with_stream_for_test(
                    WebSocketOptions::new("wss://scripted.test/bad-limit")
                        .max_message_bytes(bad_limit),
                    duplex,
                    None,
                    Arc::new(ManualClock::new()),
                ),
                WAIT,
            )
            .unwrap()
            .err();
            assert_eq!(err, Some(WebSocketError::InvalidLimit));
        }
        assert_eq!(
            accepts.load(Ordering::SeqCst),
            0,
            "invalid WebSocket limit must make no connection attempt"
        );

        let conn_max = block_on_timeout(
            client.connect_websocket(
                WebSocketOptions::new(server.ws_url("/max-limit"))
                    .loopback(cap)
                    .max_message_bytes(max_limit),
            ),
            WAIT,
        )
        .unwrap()
        .expect("16 MiB max_message_bytes must be accepted");
        assert_eq!(accepts.load(Ordering::SeqCst), 1);
        drop(conn_max);
    }

    // 4. Two connections with different limits do not affect each other.
    {
        let (small_conn, mut small_rx, small_peer) = connect_with_limit(small);
        let (big_conn, mut big_rx, big_peer) = connect_with_limit(raised);

        let medium = vec![0x88; small + 1];
        assert_eq!(
            block_on_timeout(small_conn.send_binary(medium.clone()), WAIT).unwrap(),
            Err(WebSocketError::MessageTooLarge)
        );
        block_on_timeout(big_conn.send_binary(medium.clone()), WAIT)
            .unwrap()
            .expect("big connection send must succeed");
        assert_eq!(big_peer.recv_frame(WAIT).payload, medium);

        big_peer.send_binary(&medium);
        assert_eq!(
            block_on_timeout(big_rx.recv(), WAIT)
                .unwrap()
                .unwrap()
                .unwrap(),
            WebSocketMessage::Binary(medium.clone())
        );
        small_peer.send_binary(&medium);
        assert_eq!(
            drain_to_error(&mut small_rx),
            WebSocketError::MessageTooLarge
        );

        let full = vec![0x99; raised];
        big_peer.send_binary(&full);
        assert_eq!(
            block_on_timeout(big_rx.recv(), WAIT)
                .unwrap()
                .unwrap()
                .unwrap(),
            WebSocketMessage::Binary(full)
        );
    }
}
