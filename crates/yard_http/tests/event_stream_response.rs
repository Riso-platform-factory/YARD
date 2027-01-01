//! Tests for `HttpClient::read_event_stream` (no log capture):
//! - POST with a body answered with split SSE bytes produces the same events as GET;
//!   the server sees exactly one request and no second connection after every way out
//!   (EOF, error, `close()`, drop);
//! - status 204 gives an ended stream; wrong, missing, or repeated content type, 401,
//!   500, and redirects are refused with the same errors as GET and drop the body;
//! - a failed body yields `Transport`; a silent body yields `Timeout` by the request's
//!   `BodyIdleTimeout`, and is not cut off when `BodyIdleTimeout(None)` is set;
//! - backpressure bounds bytes read when the reader stalls; `close()` and drop release
//!   the body;
//! - an unavailable client yields `Unavailable`; a cancelled `StreamScope` yields
//!   `Cancelled`; cancelling a live stream's scope ends it and drops the body.

#[path = "support/sse.rs"]
#[allow(dead_code)]
mod sse_support;
#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;
#[path = "support/websocket_peer.rs"]
#[allow(dead_code)]
mod ws_peer;

use sse_support::{
    ChunkedBody, ScriptedSseConnector, SseServer, async_body_from_tokio, headers_with,
    scripted_body, sse_response, write_204, write_sse_head,
};
use std::{
    io::{self, Write},
    sync::{Arc, Mutex, atomic::Ordering, mpsc},
    thread,
    time::Duration,
};
use ws_peer::block_on_timeout;
use yard_http::{
    BodyIdleTimeout, EventStream, EventStreamError, EventStreamEvent, EventStreamOptions,
    HttpClient, LoopbackCapability, NetworkSettings, StreamScope,
    http_client::{AsyncBody, HttpClient as _, Request, StatusCode},
};

const WAIT: Duration = Duration::from_secs(5);
const SHORT_WAIT: Duration = Duration::from_millis(60);
const DEFAULT_EVENT_LIMIT: usize = 256 * 1024;
const MAX_LIMIT: usize = 16 * 1024 * 1024;

fn test_client() -> HttpClient {
    HttpClient::new("EventStreamResponseTest/1.0", &NetworkSettings::default())
        .unwrap()
        .for_caller("sse-response-test")
}

fn post_sse(
    client: &HttpClient,
    url: &str,
    body: &str,
    idle: Option<BodyIdleTimeout>,
) -> yard_http::http_client::Response<AsyncBody> {
    let mut request = Request::builder()
        .method("POST")
        .uri(url)
        .header("content-type", "text/plain")
        .body(AsyncBody::from(body.to_owned()))
        .unwrap();
    if let Some(idle) = idle {
        request.extensions_mut().insert(idle);
    }
    block_on_timeout(client.send(request), WAIT)
        .expect("POST request timed out")
        .expect("POST request must succeed")
}

fn collect_ok(stream: &mut EventStream) -> Vec<EventStreamEvent> {
    let mut events = Vec::new();
    while let Some(item) = block_on_timeout(stream.next(), WAIT).expect("next() timed out") {
        events.push(item.expect("expected Ok(EventStreamEvent)"));
    }
    events
}

fn split_sse_payload() -> Vec<Vec<u8>> {
    vec![
        b"\xef\xbb".to_vec(),
        b"\xbf: heartbeat\r".to_vec(),
        b"\nretry: 100\r\n".to_vec(),
        b"id: ev-1\n".to_vec(),
        b"event: delta\n".to_vec(),
        b"data: first ".to_vec(),
        b"part\n\n".to_vec(),
        b"data: line one\r".to_vec(),
        b"\ndata: line two\n".to_vec(),
        b"id: ev-2\n\n".to_vec(),
        b"id:\ndata: final".to_vec(),
        b" event\n\n".to_vec(),
    ]
}

fn expected_split_events() -> Vec<EventStreamEvent> {
    vec![
        EventStreamEvent {
            event: "delta".into(),
            data: "first part".into(),
            id: Some("ev-1".into()),
        },
        EventStreamEvent {
            event: "message".into(),
            data: "line one\nline two".into(),
            id: Some("ev-2".into()),
        },
        EventStreamEvent {
            event: "message".into(),
            data: "final event".into(),
            id: None,
        },
    ]
}

fn write_chunked(stream: &mut impl Write, chunk: &[u8]) {
    let _ = write!(stream, "{:x}\r\n", chunk.len());
    let _ = stream.write_all(chunk);
    let _ = stream.write_all(b"\r\n");
    let _ = stream.flush();
}

#[test]
fn post_with_body_matches_get_events_and_never_sends_second_request() {
    let client = test_client();
    let expected = expected_split_events();
    let chunks = split_sse_payload();

    // Baseline: GET over the same split SSE bytes.
    let get_server = {
        let chunks = chunks.clone();
        SseServer::start(move |_, _, stream| {
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
            );
            for chunk in &chunks {
                write_chunked(stream, chunk);
            }
            let _ = stream.write_all(b"0\r\n\r\n");
            let _ = stream.flush();
        })
    };
    let get_cap = LoopbackCapability::new(get_server.addr).unwrap();
    let mut get_stream = block_on_timeout(
        client.open_event_stream(
            EventStreamOptions::new(get_server.http_url("/get")).loopback(get_cap),
        ),
        WAIT,
    )
    .unwrap()
    .expect("GET event stream opens");
    assert_eq!(collect_ok(&mut get_stream), expected);

    // 1. Server EOF.
    let seen_bodies = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let eof_server = {
        let chunks = chunks.clone();
        let seen_bodies = Arc::clone(&seen_bodies);
        SseServer::start_with_body(move |_, req, body, stream| {
            seen_bodies
                .lock()
                .unwrap()
                .push((req.method, String::from_utf8(body).unwrap()));
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
            );
            for chunk in &chunks {
                write_chunked(stream, chunk);
            }
            let _ = stream.write_all(b"0\r\n\r\n");
            let _ = stream.flush();
        })
    };
    let response = post_sse(
        &client,
        &eof_server.http_url("/post-eof"),
        "prompt=hello-eof",
        None,
    );
    let mut stream = client
        .read_event_stream(response, DEFAULT_EVENT_LIMIT)
        .expect("read_event_stream accepts POST 200 SSE");
    assert_eq!(collect_ok(&mut stream), expected);
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    thread::sleep(SHORT_WAIT);
    assert_eq!(eof_server.hits.load(Ordering::SeqCst), 1);
    assert_eq!(eof_server.accepted.load(Ordering::SeqCst), 1);
    assert_eq!(
        seen_bodies.lock().unwrap().as_slice(),
        &[("POST".to_owned(), "prompt=hello-eof".to_owned())]
    );

    // 2. Terminal stream error (oversized event).
    let (err_done_tx, err_done_rx) = mpsc::channel();
    let err_server = SseServer::start_with_body(move |_, req, body, stream| {
        assert_eq!(req.method, "POST");
        assert_eq!(body, b"prompt=hello-err");
        write_sse_head(stream, "text/event-stream", &[]);
        let _ = stream.write_all(b"retry: 100\ndata: before-error\n\n");
        let over = format!("data:{}\n\n", "x".repeat(DEFAULT_EVENT_LIMIT + 1));
        let _ = stream.write_all(over.as_bytes());
        let _ = stream.flush();
        let _ = err_done_tx.send(());
    });
    let response = post_sse(
        &client,
        &err_server.http_url("/post-err"),
        "prompt=hello-err",
        None,
    );
    let mut stream = client
        .read_event_stream(response, DEFAULT_EVENT_LIMIT)
        .expect("open POST error stream");
    let first = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("first event")
        .unwrap();
    assert_eq!(first.data, "before-error");
    let err = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("error item")
        .expect_err("expected EventTooLarge");
    assert_eq!(err, EventStreamError::EventTooLarge);
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    err_done_rx.recv_timeout(WAIT).unwrap();
    thread::sleep(SHORT_WAIT);
    assert_eq!(err_server.hits.load(Ordering::SeqCst), 1);
    assert_eq!(err_server.accepted.load(Ordering::SeqCst), 1);

    // 3. Explicit close().
    let (close_release_tx, close_release_rx) = mpsc::channel();
    let close_release_rx = Mutex::new(close_release_rx);
    let close_server = SseServer::start_with_body(move |_, req, body, stream| {
        assert_eq!(req.method, "POST");
        assert_eq!(body, b"prompt=hello-close");
        write_sse_head(stream, "text/event-stream", &[]);
        let _ = stream.write_all(b"retry: 100\ndata: first\n\n");
        let _ = stream.flush();
        let _ = close_release_rx.lock().unwrap().recv_timeout(WAIT);
    });
    let response = post_sse(
        &client,
        &close_server.http_url("/post-close"),
        "prompt=hello-close",
        None,
    );
    let mut stream = client
        .read_event_stream(response, DEFAULT_EVENT_LIMIT)
        .expect("open POST close stream");
    let first = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("first event")
        .unwrap();
    assert_eq!(first.data, "first");
    stream.close();
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    let _ = close_release_tx.send(());
    thread::sleep(SHORT_WAIT);
    assert_eq!(close_server.hits.load(Ordering::SeqCst), 1);
    assert_eq!(close_server.accepted.load(Ordering::SeqCst), 1);

    // 4. Drop.
    let (drop_release_tx, drop_release_rx) = mpsc::channel();
    let drop_release_rx = Mutex::new(drop_release_rx);
    let drop_server = SseServer::start_with_body(move |_, req, body, stream| {
        assert_eq!(req.method, "POST");
        assert_eq!(body, b"prompt=hello-drop");
        write_sse_head(stream, "text/event-stream", &[]);
        let _ = stream.write_all(b"retry: 100\ndata: first\n\n");
        let _ = stream.flush();
        let _ = drop_release_rx.lock().unwrap().recv_timeout(WAIT);
    });
    let response = post_sse(
        &client,
        &drop_server.http_url("/post-drop"),
        "prompt=hello-drop",
        None,
    );
    let mut stream = client
        .read_event_stream(response, DEFAULT_EVENT_LIMIT)
        .expect("open POST drop stream");
    let first = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("first event")
        .unwrap();
    assert_eq!(first.data, "first");
    drop(stream);
    let _ = drop_release_tx.send(());
    thread::sleep(SHORT_WAIT);
    assert_eq!(drop_server.hits.load(Ordering::SeqCst), 1);
    assert_eq!(drop_server.accepted.load(Ordering::SeqCst), 1);

    // 5. Status 204 over POST returns an ended stream with no second request.
    let no_content_server = SseServer::start_with_body(move |_, req, body, stream| {
        assert_eq!(req.method, "POST");
        assert_eq!(body, b"prompt=empty");
        write_204(stream);
    });
    let response = post_sse(
        &client,
        &no_content_server.http_url("/post-204"),
        "prompt=empty",
        None,
    );
    let mut stream = client
        .read_event_stream(response, DEFAULT_EVENT_LIMIT)
        .expect("204 returns an ended stream");
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    assert_eq!(no_content_server.hits.load(Ordering::SeqCst), 1);
    assert_eq!(no_content_server.accepted.load(Ordering::SeqCst), 1);
}

#[test]
fn status_and_content_type_rules_match_get_and_drop_body_on_refusal() {
    let client = test_client();

    // 204 gives an ended stream and drops the body immediately.
    let (body, sender) = scripted_body();
    let response = sse_response(StatusCode::NO_CONTENT, &[], async_body_from_tokio(body));
    let mut stream = client
        .read_event_stream(response, DEFAULT_EVENT_LIMIT)
        .expect("204 must give an ended stream");
    assert!(
        sender.wait_dropped(WAIT),
        "204 response body must be dropped"
    );
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());

    // Valid content-type variations are accepted.
    for ct in [
        "text/event-stream",
        "TEXT/EVENT-STREAM",
        "text/event-stream; charset=utf-8",
    ] {
        let response = sse_response(
            StatusCode::OK,
            &[("content-type", ct)],
            async_body_from_tokio(ChunkedBody::from_bytes(b"data: ok\n\n".to_vec())),
        );
        let mut stream = client
            .read_event_stream(response, DEFAULT_EVENT_LIMIT)
            .unwrap_or_else(|err| panic!("content-type {ct:?} must be accepted: {err}"));
        let events = collect_ok(&mut stream);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "ok");
    }

    // Refusals match GET errors exactly and drop the body immediately.
    type RefusalCase = (
        &'static str,
        StatusCode,
        &'static [(&'static str, &'static str)],
        EventStreamError,
    );
    let cases: &[RefusalCase] = &[
        (
            "wrong-content-type",
            StatusCode::OK,
            &[("content-type", "application/json")],
            EventStreamError::InvalidContentType,
        ),
        (
            "missing-content-type",
            StatusCode::OK,
            &[],
            EventStreamError::InvalidContentType,
        ),
        (
            "repeated-content-type",
            StatusCode::OK,
            &[
                ("content-type", "text/event-stream"),
                ("content-type", "text/event-stream"),
            ],
            EventStreamError::InvalidContentType,
        ),
        (
            "status-401",
            StatusCode::UNAUTHORIZED,
            &[("content-type", "text/event-stream")],
            EventStreamError::BadStatus(401),
        ),
        (
            "status-500",
            StatusCode::INTERNAL_SERVER_ERROR,
            &[("content-type", "text/event-stream")],
            EventStreamError::BadStatus(500),
        ),
        (
            "status-302",
            StatusCode::FOUND,
            &[("location", "https://sse.test/other")],
            EventStreamError::RedirectRefused(302),
        ),
    ];

    for (label, status, headers, expected) in cases {
        // Compare against GET via the scripted connector.
        let connector = Arc::new(ScriptedSseConnector::new());
        connector.push_response(
            *status,
            headers_with(headers),
            ChunkedBody::from_bytes(Vec::new()),
        );
        let get_err = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/refusal"),
                connector,
            ),
            WAIT,
        )
        .unwrap()
        .expect_err("GET must refuse");
        assert_eq!(get_err, *expected, "GET mismatch for {label}");

        // Now verify read_event_stream returns the exact same error and drops the body.
        let (body, sender) = scripted_body();
        let response = sse_response(*status, headers, async_body_from_tokio(body));
        let post_err = client
            .read_event_stream(response, DEFAULT_EVENT_LIMIT)
            .expect_err("read_event_stream must refuse");
        assert_eq!(post_err, get_err, "response mismatch for {label}");
        assert!(
            sender.is_dropped(),
            "refused response body must be dropped immediately for {label}"
        );
    }

    // Invalid limits are refused immediately and drop the body.
    for bad_limit in [0, MAX_LIMIT + 1] {
        let (body, sender) = scripted_body();
        let response = sse_response(
            StatusCode::OK,
            &[("content-type", "text/event-stream")],
            async_body_from_tokio(body),
        );
        let err = client
            .read_event_stream(response, bad_limit)
            .expect_err("invalid limit must be refused");
        assert_eq!(err, EventStreamError::InvalidLimit);
        assert!(
            sender.is_dropped(),
            "body must be dropped when limit {bad_limit} is refused"
        );
    }
}

#[test]
fn failed_and_silent_bodies_follow_request_body_idle_timeout() {
    let client = test_client();

    // 1. Scripted body error surfaces as Transport.
    let (body, sender) = scripted_body();
    let response = sse_response(
        StatusCode::OK,
        &[("content-type", "text/event-stream")],
        async_body_from_tokio(body),
    );
    let mut stream = client
        .read_event_stream(response, DEFAULT_EVENT_LIMIT)
        .expect("open scripted failing stream");
    sender.push(b"data: before-fail\n\n");
    let first = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("first event")
        .unwrap();
    assert_eq!(first.data, "before-fail");
    sender.fail(io::ErrorKind::BrokenPipe);
    let err = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("error item")
        .expect_err("expected Transport");
    assert_eq!(err, EventStreamError::Transport);
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    assert!(sender.wait_dropped(WAIT));

    // 2. Real loopback malformed chunked response surfaces as Transport.
    let broken_server = SseServer::start(|_, _, stream| {
        let _ = stream.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\nNOT-HEX\r\n",
        );
        let _ = stream.flush();
    });
    let response = post_sse(&client, &broken_server.http_url("/broken"), "x", None);
    let mut stream = client
        .read_event_stream(response, DEFAULT_EVENT_LIMIT)
        .expect("open broken chunked stream");
    let err = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("error item")
        .expect_err("expected Transport");
    assert_eq!(err, EventStreamError::Transport);
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());

    // 3. Silent body with short BodyIdleTimeout surfaces as Timeout.
    let (silent_tx, silent_rx) = mpsc::channel();
    let silent_rx = Mutex::new(silent_rx);
    let silent_server = SseServer::start_with_body(move |_, _, _, stream| {
        write_sse_head(stream, "text/event-stream", &[]);
        let _ = stream.write_all(b"data: half\n\n");
        let _ = stream.flush();
        let _ = silent_rx.lock().unwrap().recv_timeout(WAIT);
    });
    let response = post_sse(
        &client,
        &silent_server.http_url("/silent"),
        "wait",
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
        .expect("timeout item")
        .expect_err("expected Timeout");
    assert_eq!(err, EventStreamError::Timeout);
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    let _ = silent_tx.send(());

    // 4. Silent body with BodyIdleTimeout(None) is not cut off.
    let (go_tx, go_rx) = mpsc::channel();
    let go_rx = Mutex::new(go_rx);
    let quiet_server = SseServer::start_with_body(move |_, _, _, stream| {
        write_sse_head(stream, "text/event-stream", &[]);
        let _ = stream.write_all(b"data: before-quiet\n\n");
        let _ = stream.flush();
        if go_rx.lock().unwrap().recv_timeout(WAIT).is_ok() {
            let _ = stream.write_all(b"data: after-quiet\n\n");
            let _ = stream.flush();
        }
    });
    let response = post_sse(
        &client,
        &quiet_server.http_url("/quiet"),
        "wait-none",
        Some(BodyIdleTimeout(None)),
    );
    let mut stream = client
        .read_event_stream(response, DEFAULT_EVENT_LIMIT)
        .expect("open quiet stream");
    let first = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("first event")
        .unwrap();
    assert_eq!(first.data, "before-quiet");
    // Stay silent longer than the short idle timeout above before releasing event 2.
    thread::sleep(Duration::from_millis(250));
    go_tx.send(()).unwrap();
    let second = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("second event after silence")
        .unwrap();
    assert_eq!(second.data, "after-quiet");
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
}

#[test]
fn backpressure_bounds_reads_and_close_or_drop_releases_body() {
    let client = test_client();

    // 1. Reader that never reads: only a bounded number of bytes is taken from the body.
    let (body, sender) = scripted_body();
    let response = sse_response(
        StatusCode::OK,
        &[("content-type", "text/event-stream")],
        async_body_from_tokio(body),
    );
    let mut stream = client
        .read_event_stream(response, DEFAULT_EVENT_LIMIT)
        .expect("open backpressure stream");

    for i in 0..16 {
        sender.push(format!("data: ev-{i}\n\n").as_bytes());
    }
    assert!(sender.wait_bytes_drained(WAIT));

    // Push far more than one 8 KiB read buffer of extra events while reader stays stalled.
    let mut extra = Vec::new();
    for i in 16..1016 {
        extra.extend_from_slice(format!("data: extra-event-payload-{i:04}\n\n").as_bytes());
    }
    sender.push(&extra);
    thread::sleep(SHORT_WAIT);
    let unread = sender.unread_bytes();
    assert!(
        unread > 0 && sender.bytes_read() < 16 * 16 + extra.len(),
        "stalled reader must leave extra bytes unread; bytes_read={}, unread={unread}",
        sender.bytes_read()
    );

    // Draining one event releases backpressure.
    let first = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("first event")
        .unwrap();
    assert_eq!(first.data, "ev-0");

    // close() discards queued events, drops the body, and ends the stream.
    stream.close();
    assert!(
        sender.wait_dropped(WAIT),
        "close() must release the response body"
    );
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());

    // 2. Dropping EventStream releases the body.
    let (body, sender) = scripted_body();
    let response = sse_response(
        StatusCode::OK,
        &[("content-type", "text/event-stream")],
        async_body_from_tokio(body),
    );
    let stream = client
        .read_event_stream(response, DEFAULT_EVENT_LIMIT)
        .expect("open drop stream");
    assert!(sender.wait_polling(WAIT));
    drop(stream);
    assert!(
        sender.wait_dropped(WAIT),
        "dropping EventStream must release the response body"
    );
}

#[test]
fn unavailable_client_and_stream_scope_cancellation() {
    // 1. Unavailable client refuses with Unavailable and drops the body.
    let unavailable = HttpClient::unavailable();
    let (body, sender) = scripted_body();
    let response = sse_response(
        StatusCode::OK,
        &[("content-type", "text/event-stream")],
        async_body_from_tokio(body),
    );
    let err = unavailable
        .read_event_stream(response, DEFAULT_EVENT_LIMIT)
        .expect_err("unavailable client must refuse");
    assert_eq!(err, EventStreamError::Unavailable);
    assert!(sender.is_dropped());

    // 2. Client whose StreamScope was already cancelled refuses with Cancelled and drops body.
    let cancelled_scope = StreamScope::default();
    block_on_timeout(cancelled_scope.cancel(), WAIT).expect("cancel empty scope");
    let cancelled_client = test_client().with_stream_scope(cancelled_scope);
    let (body, sender) = scripted_body();
    let response = sse_response(
        StatusCode::OK,
        &[("content-type", "text/event-stream")],
        async_body_from_tokio(body),
    );
    let err = cancelled_client
        .read_event_stream(response, DEFAULT_EVENT_LIMIT)
        .expect_err("cancelled scope must refuse");
    assert_eq!(err, EventStreamError::Cancelled);
    assert!(sender.is_dropped());

    // 3. Cancelling the StreamScope of a live stream ends it and drops the body.
    let live_scope = StreamScope::default();
    let scoped_client = test_client().with_stream_scope(live_scope.clone());
    let (body, sender) = scripted_body();
    let response = sse_response(
        StatusCode::OK,
        &[("content-type", "text/event-stream")],
        async_body_from_tokio(body),
    );
    let mut stream = scoped_client
        .read_event_stream(response, DEFAULT_EVENT_LIMIT)
        .expect("live scoped stream must open");
    sender.push(b"data: before-cancel\n\n");
    let ev = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("first event")
        .unwrap();
    assert_eq!(ev.data, "before-cancel");
    assert!(sender.wait_polling(WAIT));

    block_on_timeout(live_scope.cancel(), WAIT).expect("cancel live scope");
    assert!(
        sender.wait_dropped(WAIT),
        "cancelling live scope must drop the response body"
    );
    assert!(
        block_on_timeout(stream.next(), WAIT).unwrap().is_none(),
        "cancelling live scope must end the stream"
    );
}
