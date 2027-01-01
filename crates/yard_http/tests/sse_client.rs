//! Acceptance tests for `yard_http/streams` part C (SSE client):
//! - response rules: 200 + `text/event-stream` (including parameters), 204 clean end,
//!   other statuses and wrong/missing/duplicate content types refused with typed errors;
//! - URL, header, proxy, TLS, and loopback capability rules (including `Last-Event-ID`
//!   sent only through its dedicated option, and loopback capability reaching only its
//!   exact address and bypassing proxies);
//! - 90 s byte-idle timeout (comments count), configurable and disableable by owner;
//! - reconnect (off by default; when on: EOF, network error, timeout, 429, 5xx; retry
//!   clamped to 250 ms–60 s; jitter seam; exponential backoff up to 60 s and reset;
//!   `Last-Event-ID` propagation; stops on 204, TLS, wrong content type, refusals, and
//!   `close()`; already-received events delivered in order before reconnect; cancel
//!   during connect, read, and wait);
//! - one real loopback stream that ends, resumes with `Last-Event-ID`, and stops on 204.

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

use sse_support::{
    ChunkedBody, DeterministicJitter, ScriptedSseConnector, SseManualClock, SseServer,
    content_type_header, headers_with, write_204, write_sse_head,
};
use std::{
    future::Future,
    io::{self, Write},
    net::{SocketAddr, TcpListener},
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    task::{Context, Wake, Waker},
    thread,
    time::{Duration, Instant},
};
use support::{ConnectProxy, CountingListener, Socks5Proxy, block_on, write_http_response};
use tls_support::TlsWsServer;
use ws_peer::{block_on_timeout, poll_pinned_timeout};
use yard_http::{
    EventStreamError, EventStreamEvent, EventStreamOptions, HttpClient, LoopbackCapability,
    NetworkSettings,
    http_client::{AsyncBody, HttpClient as _, StatusCode},
};

const WAIT: Duration = Duration::from_secs(5);
const SHORT_WAIT: Duration = Duration::from_millis(60);

fn test_client() -> HttpClient {
    HttpClient::new("SseClientTest/1.0", &NetworkSettings::default())
        .unwrap()
        .for_caller("sse-client-test")
}

fn cap_for(addr: SocketAddr) -> LoopbackCapability {
    LoopbackCapability::new(addr).expect("loopback address with non-zero port must be accepted")
}

// ---------------------------------------------------------------------------
// Response rules
// ---------------------------------------------------------------------------

#[test]
fn response_accepts_200_event_stream_with_parameters_and_204_ends_cleanly() {
    let client = test_client();

    for ct in [
        "text/event-stream",
        "TEXT/EVENT-STREAM",
        "text/event-stream; charset=utf-8",
        "text/event-stream ; charset=\"UTF-8\"; version=1",
    ] {
        let connector = Arc::new(ScriptedSseConnector::new());
        connector.push_response(
            StatusCode::OK,
            content_type_header(ct),
            ChunkedBody::from_bytes(b"data: accepted\n\n".to_vec()),
        );
        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/ok"),
                connector,
            ),
            WAIT,
        )
        .unwrap()
        .unwrap_or_else(|err| panic!("Content-Type {ct:?} must be accepted, got {err:?}"));

        let ev = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("must yield event")
            .unwrap();
        assert_eq!(ev.data, "accepted");
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    }

    // 204 No Content ends the stream cleanly without requiring a Content-Type header.
    let connector = Arc::new(ScriptedSseConnector::new());
    connector.push_status(StatusCode::NO_CONTENT);
    let mut stream = block_on_timeout(
        client.open_event_stream_with_connector_for_test(
            EventStreamOptions::new("https://sse.test/empty").reconnect(true),
            Arc::clone(&connector),
        ),
        WAIT,
    )
    .unwrap()
    .expect("204 must open as an ended stream rather than an error");
    assert!(
        block_on_timeout(stream.next(), WAIT).unwrap().is_none(),
        "204 must yield None immediately"
    );
    assert_eq!(
        connector.request_count(),
        1,
        "204 must not trigger reconnect even when reconnect is enabled"
    );
}

#[test]
fn response_refuses_other_statuses_redirects_and_bad_content_types() {
    let client = test_client();

    // Redirects (3xx) are refused with RedirectRefused.
    for status in [
        StatusCode::MOVED_PERMANENTLY,
        StatusCode::FOUND,
        StatusCode::SEE_OTHER,
        StatusCode::TEMPORARY_REDIRECT,
        StatusCode::PERMANENT_REDIRECT,
    ] {
        let connector = Arc::new(ScriptedSseConnector::new());
        connector.push_status_with_headers(
            status,
            headers_with(&[("location", "https://sse.test/redirected")]),
        );
        let err = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/redir"),
                connector,
            ),
            WAIT,
        )
        .unwrap()
        .err()
        .unwrap_or_else(|| panic!("status {status} must be refused"));
        assert_eq!(err, EventStreamError::RedirectRefused(status.as_u16()));
    }

    // Other statuses (reconnect off) are refused with BadStatus.
    for status in [
        StatusCode::CREATED,
        StatusCode::ACCEPTED,
        StatusCode::BAD_REQUEST,
        StatusCode::UNAUTHORIZED,
        StatusCode::FORBIDDEN,
        StatusCode::NOT_FOUND,
        StatusCode::TOO_MANY_REQUESTS,
        StatusCode::INTERNAL_SERVER_ERROR,
        StatusCode::BAD_GATEWAY,
        StatusCode::SERVICE_UNAVAILABLE,
    ] {
        let connector = Arc::new(ScriptedSseConnector::new());
        connector.push_status_with_headers(status, content_type_header("text/event-stream"));
        let err = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/bad-status"),
                connector,
            ),
            WAIT,
        )
        .unwrap()
        .err()
        .unwrap_or_else(|| panic!("status {status} must be refused"));
        assert_eq!(err, EventStreamError::BadStatus(status.as_u16()));
    }

    // Missing, wrong, empty, or duplicate Content-Type on 200 -> InvalidContentType.
    let bad_headers = [
        headers_with(&[]),
        headers_with(&[("content-type", "")]),
        headers_with(&[("content-type", "text/plain")]),
        headers_with(&[("content-type", "application/json")]),
        headers_with(&[("content-type", "text/html; charset=utf-8")]),
        headers_with(&[("content-type", "text/event-stream-extra")]),
        headers_with(&[
            ("content-type", "text/event-stream"),
            ("content-type", "text/event-stream"),
        ]),
    ];
    for headers in bad_headers {
        let connector = Arc::new(ScriptedSseConnector::new());
        connector.push_response(
            StatusCode::OK,
            headers.clone(),
            ChunkedBody::from_bytes(b"data: rejected\n\n".to_vec()),
        );
        let err = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/bad-ct"),
                connector,
            ),
            WAIT,
        )
        .unwrap()
        .err()
        .unwrap_or_else(|| panic!("headers {headers:?} must fail Content-Type validation"));
        assert_eq!(err, EventStreamError::InvalidContentType);
    }
}

// ---------------------------------------------------------------------------
// URL, header, proxy, TLS, and loopback rules
// ---------------------------------------------------------------------------

#[test]
fn url_rules_match_websocket_and_allow_https_only_without_loopback() {
    let client = test_client();

    for url in [
        "http://example.test/events",
        "http://127.0.0.1:18080/events",
        "http://[::1]:18080/events",
        "http://localhost:18080/events",
        "ws://example.test/events",
        "wss://example.test/events",
        "ftp://example.test/events",
        "file://localhost/tmp/events",
        "data:text/event-stream,hello",
    ] {
        let err = block_on(client.open_event_stream(EventStreamOptions::new(url)))
            .err()
            .unwrap_or_else(|| panic!("expected DisallowedScheme for {url:?}"));
        assert_eq!(err, EventStreamError::DisallowedScheme, "url={url:?}");
    }

    for url in [
        "",
        "/relative/events",
        "not a url",
        "https://",
        "https:///no-host",
        "https://user:pass@example.test/events",
        "https://user@example.test/events",
        "https://:pass@example.test/events",
        "https://example.test/events#fragment",
        "https://example.test/events#",
        "https://example.test/events\r\nX-Injected: 1",
        "https://example.test/events\npath",
        "https://example.test/events\tpath",
        "https://example.test/events\0path",
        "https://example.test/events\x1fpath",
        "https://example.test/events\x7fpath",
    ] {
        let err = block_on(client.open_event_stream(EventStreamOptions::new(url)))
            .err()
            .unwrap_or_else(|| panic!("expected InvalidUrl for {url:?}"));
        assert_eq!(err, EventStreamError::InvalidUrl, "url={url:?}");
    }

    // Exact 8 KiB URL allowed; 8 KiB + 1 byte refused with UrlTooLong without hitting server.
    let server = SseServer::start(|_, _, stream| {
        write_sse_head(stream, "text/event-stream", &[]);
        let _ = stream.write_all(b"data: url-ok\n\n");
    });
    let cap = cap_for(server.addr);
    let prefix = format!("http://{}/", server.addr);
    let exact_8k = format!("{prefix}{}", "a".repeat(8 * 1024 - prefix.len()));
    assert_eq!(exact_8k.len(), 8 * 1024);
    let mut stream = block_on_timeout(
        client.open_event_stream(EventStreamOptions::new(exact_8k).loopback(cap.clone())),
        WAIT,
    )
    .unwrap()
    .expect("exact 8 KiB URL must be allowed");
    assert_eq!(
        block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .unwrap()
            .unwrap()
            .data,
        "url-ok"
    );
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);

    let over_8k = format!("{prefix}{}", "a".repeat(8 * 1024 + 1 - prefix.len()));
    assert_eq!(over_8k.len(), 8 * 1024 + 1);
    let err = block_on(client.open_event_stream(EventStreamOptions::new(over_8k).loopback(cap)))
        .expect_err("URL over 8 KiB must be refused");
    assert_eq!(err, EventStreamError::UrlTooLong);
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);
}

#[test]
fn malformed_urls_and_parser_normalized_userinfo_are_refused_before_route_or_connection() {
    let listener = CountingListener::start();
    let proxy = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    let proxied_client = HttpClient::new(
        "SseMalformedUrlProxy/1.0",
        &NetworkSettings {
            proxy: Some(format!("http://{}", proxy.addr)),
            ..Default::default()
        },
    )
    .unwrap();
    let invalid_route_client = HttpClient::new(
        "SseMalformedUrlInvalidRoute/1.0",
        &NetworkSettings {
            proxy: Some("not a proxy url".to_owned()),
            ..Default::default()
        },
    )
    .unwrap();
    let connector = Arc::new(ScriptedSseConnector::new());
    connector.push_ok_bytes(b"data: must-never-be-called\n\n".to_vec());
    let cap = cap_for(listener.addr);

    let malformed_https_and_loopback: Vec<(String, bool)> = vec![
        // Missing `//` after scheme with `://` later in path so raw `split_once("://")` misses userinfo.
        (
            "https:user:pass@example.test/events://placeholder".into(),
            false,
        ),
        ("https:user@host//x".into(), false),
        (
            "https:/user:pass@example.test/events://placeholder".into(),
            false,
        ),
        (
            "https:\\\\user:pass@example.test/events://placeholder".into(),
            false,
        ),
        (
            "https:user%3Apass@example.test/events://placeholder".into(),
            false,
        ),
        (
            "HTTPS:user:pass@example.test/events://placeholder".into(),
            false,
        ),
        // Scheme not followed directly by `//` (with or without `://` later in path).
        ("https:example.test/events".into(), false),
        ("https:/example.test/events".into(), false),
        ("https:/example.test/events://placeholder".into(), false),
        ("https:\\\\example.test/events://placeholder".into(), false),
        // Targeting the counting loopback listener directly (with and without loopback capability).
        (
            format!("https:user:pass@{}/events://placeholder", listener.addr),
            false,
        ),
        (
            format!("https:{}/events://placeholder", listener.addr),
            false,
        ),
        (
            format!("http:user:pass@{}/events://placeholder", listener.addr),
            true,
        ),
        (format!("http:{}/events://placeholder", listener.addr), true),
    ];

    for (url, with_cap) in &malformed_https_and_loopback {
        let make_opts = || {
            let opts = EventStreamOptions::new(url);
            if *with_cap {
                opts.loopback(cap.clone())
            } else {
                opts
            }
        };

        for (label, client) in [
            ("counting-proxy", &proxied_client),
            ("invalid-route", &invalid_route_client),
        ] {
            let err = block_on(client.open_event_stream(make_opts()))
                .err()
                .unwrap_or_else(|| {
                    panic!("open_event_stream ({label}) must refuse malformed URL {url:?}")
                });
            assert_eq!(
                err,
                EventStreamError::InvalidUrl,
                "open_event_stream ({label}) unexpected error for {url:?}"
            );
        }

        let fake_err = block_on(
            proxied_client
                .open_event_stream_with_connector_for_test(make_opts(), Arc::clone(&connector)),
        )
        .err()
        .unwrap_or_else(|| panic!("fake-connector open must refuse malformed URL {url:?}"));
        assert_eq!(
            fake_err,
            EventStreamError::InvalidUrl,
            "fake-connector unexpected error for {url:?}"
        );
    }

    // Disallowed-scheme malformed URLs (`wss:user@host//x`, etc.) are also refused before
    // any route, proxy, listener, or fake connector call.
    for url in [
        "wss:user@host//x",
        "wss:user:pass@example.test/ws://placeholder",
    ] {
        for client in [&proxied_client, &invalid_route_client] {
            let err = block_on(client.open_event_stream(EventStreamOptions::new(url)))
                .err()
                .unwrap_or_else(|| panic!("open_event_stream must refuse {url:?}"));
            assert!(
                matches!(
                    err,
                    EventStreamError::InvalidUrl | EventStreamError::DisallowedScheme
                ),
                "unexpected error for {url:?}: {err:?}"
            );
        }
        let fake_err = block_on(proxied_client.open_event_stream_with_connector_for_test(
            EventStreamOptions::new(url),
            Arc::clone(&connector),
        ))
        .err()
        .unwrap_or_else(|| panic!("fake-connector open must refuse {url:?}"));
        assert!(
            matches!(
                fake_err,
                EventStreamError::InvalidUrl | EventStreamError::DisallowedScheme
            ),
            "unexpected fake-connector error for {url:?}: {fake_err:?}"
        );
    }

    assert_eq!(
        listener.tcp_accepts.load(Ordering::SeqCst),
        0,
        "malformed SSE URLs must be refused before opening any connection to listener"
    );
    assert_eq!(
        proxy.tcp_accepts.load(Ordering::SeqCst),
        0,
        "malformed SSE URLs must be refused before opening any connection to proxy"
    );
    assert_eq!(
        proxy.connect_hits.load(Ordering::SeqCst),
        0,
        "malformed SSE URLs must be refused before sending CONNECT to proxy"
    );
    assert_eq!(
        connector.request_count(),
        0,
        "malformed SSE URLs must be refused before invoking the connector"
    );
}

#[test]
fn header_rules_last_event_id_option_only_and_16_kib_limit() {
    let client = test_client();
    let server = SseServer::start(|_, _, stream| {
        write_sse_head(stream, "text/event-stream", &[]);
        let _ = stream.write_all(b"data: headers-ok\n\n");
    });
    let cap = cap_for(server.addr);

    // 1. Authorization, custom headers, and `last_event_id(...)` are forwarded.
    let mut stream = block_on_timeout(
        client.open_event_stream(
            EventStreamOptions::new(server.http_url("/headers"))
                .loopback(cap.clone())
                .authorization("Bearer sse-token")
                .header("x-custom-a", "val-a")
                .last_event_id("resume-42"),
        ),
        WAIT,
    )
    .unwrap()
    .expect("valid headers and last_event_id must succeed");
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_some());
    let reqs = server.requests.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].method, "GET");
    assert_eq!(reqs[0].header("authorization"), Some("Bearer sse-token"));
    assert_eq!(reqs[0].header("x-custom-a"), Some("val-a"));
    assert_eq!(reqs[0].header("last-event-id"), Some("resume-42"));
    drop(reqs);

    // 2. Forbidden headers (including raw `Last-Event-ID` in any case) are refused without hitting server.
    for name in [
        "Host",
        "host",
        "Cookie",
        "Cookie2",
        "Proxy-Authorization",
        "Proxy-Authenticate",
        "Proxy-Connection",
        "Connection",
        "Keep-Alive",
        "TE",
        "Trailer",
        "Transfer-Encoding",
        "Upgrade",
        "Sec-WebSocket-Key",
        "Sec-WebSocket-Version",
        "Sec-WebSocket-Protocol",
        "Sec-WebSocket-Extensions",
        "Last-Event-ID",
        "last-event-id",
        "LAST-EVENT-ID",
    ] {
        let err = block_on(
            client.open_event_stream(
                EventStreamOptions::new(server.http_url("/forbidden"))
                    .loopback(cap.clone())
                    .header(name, "forbidden-val"),
            ),
        )
        .err()
        .unwrap_or_else(|| panic!("header {name:?} must be refused"));
        assert_eq!(
            err,
            EventStreamError::DisallowedHeader,
            "unexpected error for header {name:?}"
        );
    }

    // 3. Invalid `last_event_id` option (control chars / NUL) is refused.
    for bad_id in ["bad\r\nX-Inject: 1", "bad\nline", "bad\0nul"] {
        let err = block_on(
            client.open_event_stream(
                EventStreamOptions::new(server.http_url("/bad-id"))
                    .loopback(cap.clone())
                    .last_event_id(bad_id),
            ),
        )
        .err()
        .unwrap_or_else(|| panic!("last_event_id {bad_id:?} must be refused"));
        assert_eq!(
            err,
            EventStreamError::InvalidLastEventId,
            "unexpected error for last_event_id {bad_id:?}"
        );
    }

    // 4. Aggregate caller headers limit: exact 16 KiB allowed, 16 KiB + 1 byte refused.
    let name = "x-big";
    let exact_val = "v".repeat(16 * 1024 - name.len() - 4);
    let mut exact_stream = block_on_timeout(
        client.open_event_stream(
            EventStreamOptions::new(server.http_url("/exact-16k"))
                .loopback(cap.clone())
                .header(name, exact_val),
        ),
        WAIT,
    )
    .unwrap()
    .expect("exact 16 KiB headers must be allowed");
    assert!(
        block_on_timeout(exact_stream.next(), WAIT)
            .unwrap()
            .is_some()
    );

    let over_val = "v".repeat(16 * 1024 - name.len() - 3);
    let err = block_on(
        client.open_event_stream(
            EventStreamOptions::new(server.http_url("/over-16k"))
                .loopback(cap)
                .header(name, over_val),
        ),
    )
    .expect_err("headers over 16 KiB must be refused");
    assert_eq!(err, EventStreamError::HeadersTooLarge);
    assert_eq!(server.hits.load(Ordering::SeqCst), 2);

    // 5. Unavailable client returns Unavailable.
    let unavailable = HttpClient::unavailable();
    let err =
        block_on(unavailable.open_event_stream(EventStreamOptions::new("https://sse.test/x")))
            .expect_err("unavailable client must fail");
    assert_eq!(err, EventStreamError::Unavailable);
}

#[test]
fn loopback_capability_reaches_only_exact_address_and_bypasses_proxies() {
    let server_a = SseServer::start(|_, _, stream| {
        write_sse_head(stream, "text/event-stream", &[]);
        let _ = stream.write_all(b"data: from-a\n\n");
    });
    let server_b = SseServer::start(|_, _, stream| {
        write_sse_head(stream, "text/event-stream", &[]);
        let _ = stream.write_all(b"data: from-b\n\n");
    });

    let cap_a = cap_for(server_a.addr);
    let port_a = server_a.addr.port();

    // 1. Only exact IP:port is accepted; wrong port / hostname / other loopback IP refused.
    let client = test_client();
    let mut s = block_on_timeout(
        client.open_event_stream(
            EventStreamOptions::new(server_a.http_url("/ok")).loopback(cap_a.clone()),
        ),
        WAIT,
    )
    .unwrap()
    .expect("exact loopback address must succeed");
    assert_eq!(
        block_on_timeout(s.next(), WAIT)
            .unwrap()
            .unwrap()
            .unwrap()
            .data,
        "from-a"
    );

    for bad_url in [
        server_b.http_url("/wrong-port"),
        format!("http://localhost:{port_a}/hostname"),
        format!("http://[::1]:{port_a}/v6"),
        format!("http://127.0.0.2:{port_a}/other-ip"),
        format!("http://example.test:{port_a}/remote"),
    ] {
        let err = block_on(
            client.open_event_stream(EventStreamOptions::new(&bad_url).loopback(cap_a.clone())),
        )
        .err()
        .unwrap_or_else(|| {
            panic!(
                "{bad_url:?} must be refused by capability for {}",
                server_a.addr
            )
        });
        assert_eq!(err, EventStreamError::DisallowedScheme);
    }
    assert_eq!(server_b.hits.load(Ordering::SeqCst), 0);

    // 2. Loopback capability connects directly even when an HTTP or SOCKS5 proxy is configured.
    let http_proxy = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    let http_proxied_client = HttpClient::new(
        "SseLoopbackHttpProxy/1.0",
        &NetworkSettings {
            proxy: Some(format!("http://{}", http_proxy.addr)),
            ..Default::default()
        },
    )
    .unwrap();
    let mut s_http = block_on_timeout(
        http_proxied_client.open_event_stream(
            EventStreamOptions::new(server_a.http_url("/direct-over-http-proxy"))
                .loopback(cap_a.clone()),
        ),
        WAIT,
    )
    .unwrap()
    .expect("loopback capability must bypass configured HTTP proxy");
    assert!(block_on_timeout(s_http.next(), WAIT).unwrap().is_some());
    assert_eq!(http_proxy.tcp_accepts.load(Ordering::SeqCst), 0);

    let socks_proxy = Socks5Proxy::start_refusing();
    let socks_proxied_client = HttpClient::new(
        "SseLoopbackSocksProxy/1.0",
        &NetworkSettings {
            proxy: Some(format!("socks5://{}", socks_proxy.addr)),
            ..Default::default()
        },
    )
    .unwrap();
    let mut s_socks = block_on_timeout(
        socks_proxied_client.open_event_stream(
            EventStreamOptions::new(server_a.http_url("/direct-over-socks-proxy")).loopback(cap_a),
        ),
        WAIT,
    )
    .unwrap()
    .expect("loopback capability must bypass configured SOCKS5 proxy");
    assert!(block_on_timeout(s_socks.next(), WAIT).unwrap().is_some());
    assert_eq!(socks_proxy.tcp_accepts.load(Ordering::SeqCst), 0);
}

#[test]
fn proxy_and_tls_rules_classify_proxy_tls_and_timeout_without_direct_fallback() {
    let origin = TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], |_req, stream| {
        write_http_response(
            stream,
            "200 OK",
            &[("Content-Type", "text/event-stream")],
            b"",
        );
    });

    // 1. HTTP CONNECT tunnel -> untrusted TLS origin reports `Tls` (not `Proxy`).
    let connect_proxy = ConnectProxy::start_tunnel();
    let client = HttpClient::new(
        "SseConnectProxy/1.0",
        &NetworkSettings {
            proxy: Some(format!("http://{}", connect_proxy.addr)),
            ..Default::default()
        },
    )
    .unwrap();
    let err = block_on(client.open_event_stream(EventStreamOptions::new(origin.https_url("/tls"))))
        .expect_err("untrusted origin behind HTTP CONNECT must fail TLS");
    assert_eq!(err, EventStreamError::Tls);
    assert_eq!(connect_proxy.connect_hits.load(Ordering::SeqCst), 1);
    assert_eq!(origin.tcp_accepts.load(Ordering::SeqCst), 1);

    // 2. HTTP CONNECT tunnel -> silent origin reports `Timeout` (not `Proxy`).
    let silent_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let silent_addr = silent_listener.local_addr().unwrap();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let silent_thread = thread::spawn(move || {
        if let Ok((_stream, _)) = silent_listener.accept() {
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
        }
    });
    let timeout_err = block_on(
        client.open_event_stream(
            EventStreamOptions::new(format!("https://{silent_addr}/silent"))
                .with_open_timeout_for_test(Duration::from_millis(250)),
        ),
    )
    .expect_err("silent origin behind HTTP CONNECT must time out");
    let _ = release_tx.send(());
    silent_thread.join().unwrap();
    assert_eq!(timeout_err, EventStreamError::Timeout);

    // 3. Reconfigure to refusing HTTP proxy -> `Proxy`, zero direct fallback to origin.
    let refusing_http = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    client.reconfigure(&NetworkSettings {
        proxy: Some(format!("http://{}", refusing_http.addr)),
        ..Default::default()
    });
    let origin_before = origin.tcp_accepts.load(Ordering::SeqCst);
    let err =
        block_on(client.open_event_stream(EventStreamOptions::new(origin.https_url("/refused"))))
            .expect_err("refusing HTTP proxy must fail");
    assert_eq!(err, EventStreamError::Proxy);
    assert_eq!(refusing_http.connect_hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        origin.tcp_accepts.load(Ordering::SeqCst),
        origin_before,
        "must not fall back direct after proxy refusal"
    );

    // 4. Reconfigure to refusing SOCKS5 proxy -> `Proxy`, zero direct fallback.
    let refusing_socks = Socks5Proxy::start_refusing();
    client.reconfigure(&NetworkSettings {
        proxy: Some(format!("socks5://{}", refusing_socks.addr)),
        ..Default::default()
    });
    let err =
        block_on(client.open_event_stream(EventStreamOptions::new(origin.https_url("/socks-ref"))))
            .expect_err("refusing SOCKS5 proxy must fail");
    assert_eq!(err, EventStreamError::Proxy);
    assert_eq!(refusing_socks.connect_hits.load(Ordering::SeqCst), 1);
    assert_eq!(origin.tcp_accepts.load(Ordering::SeqCst), origin_before);

    // 5. Reconfigure to tunneling SOCKS5 proxy -> untrusted TLS origin reports `Tls`.
    let tunnel_socks = Socks5Proxy::start_tunnel();
    client.reconfigure(&NetworkSettings {
        proxy: Some(format!("socks5://{}", tunnel_socks.addr)),
        ..Default::default()
    });
    let err =
        block_on(client.open_event_stream(EventStreamOptions::new(origin.https_url("/socks-tls"))))
            .expect_err("untrusted origin behind SOCKS5 tunnel must fail TLS");
    assert_eq!(err, EventStreamError::Tls);
    assert_eq!(tunnel_socks.connect_hits.load(Ordering::SeqCst), 1);
    assert_eq!(origin.tcp_accepts.load(Ordering::SeqCst), origin_before + 1);
}

#[test]
fn socks5h_localhost_hostname_reaches_proxy_on_non_tokio_executor() {
    // 1. Cold `socks5h://localhost:<port>` polled on a plain `futures::executor` must not
    //    panic, must reach the refusing proxy, and must never fall back direct to origin.
    let refusing_socks = Socks5Proxy::start_localhost_refusing();
    let origin = CountingListener::start();
    let refusing_client = HttpClient::new(
        "SseSocks5hLocalhostRefuse/1.0",
        &NetworkSettings {
            proxy: Some(format!("socks5h://localhost:{}", refusing_socks.port())),
            ..Default::default()
        },
    )
    .unwrap();
    let err = futures::executor::block_on(refusing_client.open_event_stream(
        EventStreamOptions::new(format!("https://{}/via-socks5h-localhost", origin.addr)),
    ))
    .expect_err("refusing socks5h://localhost proxy must fail open_event_stream");
    assert_eq!(err, EventStreamError::Proxy);
    assert_eq!(refusing_socks.connect_hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        origin.tcp_accepts.load(Ordering::SeqCst),
        0,
        "refused socks5h://localhost proxy must never fall back direct to origin"
    );

    // 2. Cold `socks5h://localhost:<port>` tunneling to an untrusted TLS origin on a plain
    //    `futures::executor` reaches both proxy and origin and reports `Tls` (not `Proxy`).
    let tls_origin = TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], |_req, stream| {
        write_http_response(
            stream,
            "200 OK",
            &[("Content-Type", "text/event-stream")],
            b"",
        );
    });
    let tunnel_socks = Socks5Proxy::start_localhost_tunnel();
    let tunnel_client = HttpClient::new(
        "SseSocks5hLocalhostTunnel/1.0",
        &NetworkSettings {
            proxy: Some(format!("socks5h://localhost:{}", tunnel_socks.port())),
            ..Default::default()
        },
    )
    .unwrap();
    let tls_err = futures::executor::block_on(tunnel_client.open_event_stream(
        EventStreamOptions::new(tls_origin.https_url("/socks5h-tls")),
    ))
    .expect_err("untrusted origin behind socks5h://localhost tunnel must fail TLS");
    assert_eq!(tls_err, EventStreamError::Tls);
    assert_eq!(tunnel_socks.connect_hits.load(Ordering::SeqCst), 1);
    assert_eq!(tls_origin.tcp_accepts.load(Ordering::SeqCst), 1);
}

// ---------------------------------------------------------------------------
// Idle timeout (90 s default, comments count, configurable and disableable)
// ---------------------------------------------------------------------------

#[test]
fn idle_timeout_defaults_to_90s_resets_on_comments_and_can_be_changed_or_disabled() {
    let client = test_client();

    // 1. Default 90 s: alive at 89 s, reset by a comment heartbeat, ends at 90 s silence.
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let sender = connector.push_ok_scripted();
        let clock = SseManualClock::new();

        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/idle-default")
                    .with_clock_for_test(Arc::new(clock.clone())),
                connector,
            ),
            WAIT,
        )
        .unwrap()
        .expect("open must succeed");

        assert!(
            clock.wait_for_exact_sleep(Duration::from_secs(90), WAIT),
            "default idle timeout must arm a 90 s timer"
        );
        clock.advance(Duration::from_secs(89));
        let mut next_fut = Box::pin(stream.next());
        assert!(
            poll_pinned_timeout(next_fut.as_mut(), SHORT_WAIT).is_none(),
            "must not time out at 89 s"
        );
        assert!(!sender.is_dropped());

        // Comment bytes count as activity and reset the 90 s idle timer.
        sender.push(b": keep-alive\n");
        assert!(sender.wait_bytes_drained(WAIT));
        assert!(
            clock.wait_for_fresh_exact_sleep(Duration::from_secs(90), WAIT),
            "comment heartbeat must reset the 90 s idle timer"
        );

        clock.advance(Duration::from_secs(89));
        assert!(
            poll_pinned_timeout(next_fut.as_mut(), SHORT_WAIT).is_none(),
            "must stay alive 89 s after comment heartbeat"
        );

        sender.push(b"data: still-alive\n\n");
        let ev = poll_pinned_timeout(next_fut.as_mut(), WAIT)
            .expect("must deliver event after comment heartbeat")
            .unwrap()
            .unwrap();
        assert_eq!(ev.data, "still-alive");
        drop(next_fut);

        assert!(clock.wait_for_fresh_exact_sleep(Duration::from_secs(90), WAIT));
        clock.advance(Duration::from_secs(90));
        let err = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("idle timeout must surface as error")
            .expect_err("expected Timeout");
        assert_eq!(err, EventStreamError::Timeout);
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    }

    // 2. Owner can change the idle timeout (e.g., 15 s).
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let _sender = connector.push_ok_scripted();
        let clock = SseManualClock::new();

        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/idle-custom")
                    .idle_timeout(Some(Duration::from_secs(15)))
                    .with_clock_for_test(Arc::new(clock.clone())),
                connector,
            ),
            WAIT,
        )
        .unwrap()
        .expect("open must succeed");

        assert!(clock.wait_for_exact_sleep(Duration::from_secs(15), WAIT));
        clock.advance(Duration::from_secs(14));
        {
            let mut next_fut = std::pin::pin!(stream.next());
            assert!(poll_pinned_timeout(next_fut.as_mut(), SHORT_WAIT).is_none());
        }
        clock.advance(Duration::from_secs(1));
        let err = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("custom idle timeout must surface as error")
            .expect_err("expected Timeout");
        assert_eq!(err, EventStreamError::Timeout);
    }

    // 3. Owner can turn idle timeout off (`None`); stream lives past 90 s without bytes.
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let sender = connector.push_ok_scripted();
        let clock = SseManualClock::new();

        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/idle-off")
                    .idle_timeout(None)
                    .with_clock_for_test(Arc::new(clock.clone())),
                connector,
            ),
            WAIT,
        )
        .unwrap()
        .expect("open must succeed");

        assert!(sender.wait_polling(WAIT));
        clock.advance(Duration::from_secs(600));
        thread::sleep(SHORT_WAIT);
        assert!(!sender.is_dropped(), "idle_timeout(None) must not time out");

        sender.push(b"data: quiet-ok\n\n");
        let ev = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("must deliver event after 600 s silence")
            .unwrap();
        assert_eq!(ev.data, "quiet-ok");
    }
}

// ---------------------------------------------------------------------------
// Reconnect rules
// ---------------------------------------------------------------------------

#[test]
fn reconnect_is_off_by_default_for_eof_network_timeout_429_and_5xx() {
    let client = test_client();

    // 1. EOF -> clean None, 1 request only.
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        connector.push_ok_bytes(b"data: once\n\n".to_vec());
        connector.push_ok_bytes(b"data: must-not-connect\n\n".to_vec());
        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/no-recon-eof"),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            block_on_timeout(stream.next(), WAIT)
                .unwrap()
                .unwrap()
                .unwrap()
                .data,
            "once"
        );
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
        assert_eq!(connector.request_count(), 1);
    }

    // 2. Body read error -> Transport, 1 request only.
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        connector.push_ok_body(
            ChunkedBody::from_bytes(b"data: before-err\n\n".to_vec())
                .with_trailing_error(io::ErrorKind::ConnectionReset),
        );
        connector.push_ok_bytes(b"data: must-not-connect\n\n".to_vec());
        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/no-recon-io"),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            block_on_timeout(stream.next(), WAIT)
                .unwrap()
                .unwrap()
                .unwrap()
                .data,
            "before-err"
        );
        assert_eq!(
            block_on_timeout(stream.next(), WAIT).unwrap(),
            Some(Err(EventStreamError::Transport))
        );
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
        assert_eq!(connector.request_count(), 1);
    }

    // 3. 429 and 503 on open -> BadStatus, 1 request only.
    for status in [
        StatusCode::TOO_MANY_REQUESTS,
        StatusCode::SERVICE_UNAVAILABLE,
    ] {
        let connector = Arc::new(ScriptedSseConnector::new());
        connector.push_status(status);
        connector.push_ok_bytes(b"data: must-not-connect\n\n".to_vec());
        let err = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/no-recon-status"),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(err, EventStreamError::BadStatus(status.as_u16()));
        assert_eq!(connector.request_count(), 1);
    }
}

#[test]
fn reconnect_retries_eof_network_timeout_429_and_5xx_with_backoff_cap_jitter_and_reset() {
    let client = test_client();
    let connector = Arc::new(ScriptedSseConnector::new());
    let clock = SseManualClock::new();
    let jitter = DeterministicJitter::passthrough();

    // Attempt 1: healthy event, then EOF -> wait #1 = 3 s (default base).
    connector.push_ok_bytes(b"id: e1\ndata: healthy-1\n\n".to_vec());
    // Attempt 2: 429 -> wait #2 = 6 s.
    connector.push_status(StatusCode::TOO_MANY_REQUESTS);
    // Attempt 3: 503 -> wait #3 = 12 s.
    connector.push_status(StatusCode::SERVICE_UNAVAILABLE);
    // Attempt 4: 500 -> wait #4 = 24 s.
    connector.push_status(StatusCode::INTERNAL_SERVER_ERROR);
    // Attempt 5: connect network error -> wait #5 = 48 s.
    connector.push_error(EventStreamError::Transport);
    // Attempt 6: connect timeout -> wait #6 = 60 s (capped!).
    connector.push_error(EventStreamError::Timeout);
    // Attempt 7: 502 -> wait #7 = 60 s (stays capped!).
    connector.push_status(StatusCode::BAD_GATEWAY);
    // Attempt 8: healthy event, then body read error -> backoff resets -> wait #8 = 3 s!
    connector.push_ok_body(
        ChunkedBody::from_bytes(b"id: e8\ndata: recovered\n\n".to_vec())
            .with_trailing_error(io::ErrorKind::BrokenPipe),
    );
    // Attempt 9: scripted body that hits idle timeout -> wait #9 = 3 s (or 6 s if no event)!
    let body9 = connector.push_ok_scripted();
    // Attempt 10: delivers final event then 204 on attempt 11.
    connector.push_ok_bytes(b"id: e10\ndata: after-idle\n\n".to_vec());
    connector.push_status(StatusCode::NO_CONTENT);

    let mut stream = block_on_timeout(
        client.open_event_stream_with_connector_for_test(
            EventStreamOptions::new("https://sse.test/backoff")
                .reconnect(true)
                .with_clock_for_test(Arc::new(clock.clone()))
                .with_jitter_for_test(Arc::new(jitter.clone())),
            Arc::clone(&connector),
        ),
        WAIT,
    )
    .unwrap()
    .expect("open must succeed");

    let ev1 = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(ev1.data, "healthy-1");
    assert_eq!(ev1.id.as_deref(), Some("e1"));

    // Drive exponential backoff sequence: 3 s -> 6 s -> 12 s -> 24 s -> 48 s -> 60 s -> 60 s.
    for (idx, expected_secs) in [3u64, 6, 12, 24, 48, 60, 60].into_iter().enumerate() {
        let expected = Duration::from_secs(expected_secs);
        assert!(
            clock.wait_for_exact_sleep(expected, WAIT),
            "step {} expected backoff sleep of {:?}, active={:?}",
            idx + 1,
            expected,
            clock.active_sleeps()
        );
        clock.advance(expected);
        assert!(connector.wait_for_requests(idx + 2, WAIT));
    }

    // Attempt 8 recovered and delivered an event before body read error; backoff resets to 3 s!
    let ev8 = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(ev8.data, "recovered");
    assert_eq!(ev8.id.as_deref(), Some("e8"));

    assert!(
        clock.wait_for_exact_sleep(Duration::from_secs(3), WAIT),
        "backoff must reset to base 3 s after healthy event delivery, active={:?}",
        clock.active_sleeps()
    );
    clock.advance(Duration::from_secs(3));
    assert!(connector.wait_for_requests(9, WAIT));

    // Attempt 9 receives an event, then goes silent for 90 s -> idle timeout triggers reconnect!
    body9.push(b"id: e9\ndata: before-idle\n\n");
    let ev9 = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(ev9.data, "before-idle");
    assert!(clock.wait_for_fresh_exact_sleep(Duration::from_secs(90), WAIT));
    clock.advance(Duration::from_secs(90));

    assert!(
        clock.wait_for_exact_sleep(Duration::from_secs(3), WAIT),
        "idle timeout with reconnect on must wait base 3 s before attempt 10"
    );
    clock.advance(Duration::from_secs(3));
    assert!(connector.wait_for_requests(10, WAIT));

    let ev10 = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(ev10.data, "after-idle");

    assert!(clock.wait_for_exact_sleep(Duration::from_secs(3), WAIT));
    clock.advance(Duration::from_secs(3));
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());

    let reqs = connector.recorded_requests();
    assert_eq!(reqs.len(), 11);
    assert_eq!(reqs[0].last_event_id(), None);
    for req in &reqs[1..8] {
        assert_eq!(req.last_event_id(), Some("e1"));
    }
    assert_eq!(reqs[8].last_event_id(), Some("e8"));
    assert_eq!(reqs[9].last_event_id(), Some("e9"));
    assert_eq!(reqs[10].last_event_id(), Some("e10"));
    assert_eq!(
        jitter.seen_delays(),
        vec![
            Duration::from_secs(3),
            Duration::from_secs(6),
            Duration::from_secs(12),
            Duration::from_secs(24),
            Duration::from_secs(48),
            Duration::from_secs(60),
            Duration::from_secs(60),
            Duration::from_secs(3),
            Duration::from_secs(3),
            Duration::from_secs(3),
        ]
    );
}

#[test]
fn reconnect_retry_clamp_and_jitter_seam_respect_250ms_to_60s_bounds() {
    let client = test_client();

    // 1. Server `retry` clamping (0 -> 250 ms, 100 -> 250 ms, 1500 -> 1500 ms, 120000 -> 60 s).
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::passthrough();

        connector.push_ok_bytes(b"retry: 0\ndata: r0\n\n".to_vec());
        connector.push_ok_bytes(b"retry: 100\ndata: r100\n\n".to_vec());
        connector.push_ok_bytes(b"retry: 1500\ndata: r1500\n\n".to_vec());
        connector.push_ok_bytes(b"retry: 120000\ndata: r120s\n\n".to_vec());
        connector.push_status(StatusCode::NO_CONTENT);

        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/retry-clamp")
                    .reconnect(true)
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter.clone())),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .unwrap();

        for (expected_data, expected_wait) in [
            ("r0", Duration::from_millis(250)),
            ("r100", Duration::from_millis(250)),
            ("r1500", Duration::from_millis(1500)),
            ("r120s", Duration::from_secs(60)),
        ] {
            let ev = block_on_timeout(stream.next(), WAIT)
                .unwrap()
                .unwrap()
                .unwrap();
            assert_eq!(ev.data, expected_data);
            assert!(
                clock.wait_for_exact_sleep(expected_wait, WAIT),
                "expected clamped wait {expected_wait:?} after {expected_data}, active={:?}",
                clock.active_sleeps()
            );
            clock.advance(expected_wait);
        }
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
        assert_eq!(
            jitter.seen_delays(),
            vec![
                Duration::from_millis(250),
                Duration::from_millis(250),
                Duration::from_millis(1500),
                Duration::from_secs(60),
            ]
        );
    }

    // 2. Non-zero jitter offset is applied after the 60 s cap, so 60 s + 400 ms waits 60.4 s.
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::adding(Duration::from_millis(400));

        connector.push_ok_bytes(b"retry: 1000\ndata: j1\n\n".to_vec());
        connector.push_ok_bytes(b"retry: 60000\ndata: j2\n\n".to_vec());
        connector.push_status(StatusCode::NO_CONTENT);

        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/jitter")
                    .reconnect(true)
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter.clone())),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .unwrap();

        let ev1 = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(ev1.data, "j1");
        assert!(
            clock.wait_for_exact_sleep(Duration::from_millis(1400), WAIT),
            "jittered sleep must be 1000 ms + 400 ms = 1400 ms, active={:?}",
            clock.active_sleeps()
        );
        clock.advance(Duration::from_millis(1400));

        let ev2 = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(ev2.data, "j2");
        assert!(
            clock.wait_for_exact_sleep(Duration::from_millis(60_400), WAIT),
            "jittered sleep at the 60 s cap must be 60 s + 400 ms = 60.4 s, active={:?}",
            clock.active_sleeps()
        );
        clock.advance(Duration::from_millis(60_400));
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    }
}

#[test]
fn real_jitter_stays_between_250ms_and_72s_and_spreads_at_the_cap() {
    let client = test_client();

    // Base clamped low (0 ms -> 250 ms) stays in [250 ms, 300 ms].
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let clock = SseManualClock::new();
        for _ in 0..8 {
            connector.push_ok_bytes(b"retry: 0\ndata: low\n\n".to_vec());
        }
        connector.push_status(StatusCode::NO_CONTENT);

        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/real-jitter-low")
                    .reconnect(true)
                    .idle_timeout(None)
                    .with_clock_for_test(Arc::new(clock.clone())),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .unwrap();

        for _ in 0..8 {
            let ev = block_on_timeout(stream.next(), WAIT)
                .unwrap()
                .unwrap()
                .unwrap();
            assert_eq!(ev.data, "low");
            let mut sleep = None;
            poll_pinned_until(
                std::pin::pin!(std::future::pending::<()>()),
                || {
                    let sleeps = clock.active_sleeps();
                    sleep = sleeps.first().copied();
                    sleep.is_some()
                },
                WAIT,
                "real jitter low sleep",
            );
            let sleep = sleep.unwrap();
            assert!(
                (Duration::from_millis(250)..=Duration::from_millis(300)).contains(&sleep),
                "real jitter for 250 ms base must be in [250 ms, 300 ms], got {sleep:?}"
            );
            clock.advance(sleep);
        }
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    }

    // Base at/above the 60 s cap (120000 ms -> 60 s) stays in [60 s, 72 s] and spreads across draws.
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let clock = SseManualClock::new();
        let draws = 32;
        for _ in 0..draws {
            connector.push_ok_bytes(b"retry: 120000\ndata: cap\n\n".to_vec());
        }
        connector.push_status(StatusCode::NO_CONTENT);

        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/real-jitter-cap")
                    .reconnect(true)
                    .idle_timeout(None)
                    .with_clock_for_test(Arc::new(clock.clone())),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .unwrap();

        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..draws {
            let ev = block_on_timeout(stream.next(), WAIT)
                .unwrap()
                .unwrap()
                .unwrap();
            assert_eq!(ev.data, "cap");
            let mut sleep = None;
            poll_pinned_until(
                std::pin::pin!(std::future::pending::<()>()),
                || {
                    let sleeps = clock.active_sleeps();
                    sleep = sleeps.first().copied();
                    sleep.is_some()
                },
                WAIT,
                "real jitter cap sleep",
            );
            let sleep = sleep.unwrap();
            assert!(
                (Duration::from_secs(60)..=Duration::from_secs(72)).contains(&sleep),
                "real jitter for 60 s cap must be in [60 s, 72 s], got {sleep:?}"
            );
            seen.insert(sleep);
            clock.advance(sleep);
        }
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
        assert!(
            seen.len() > 1,
            "real jitter at the 60 s cap must spread draws over [60 s, 72 s], got {seen:?}"
        );
    }
}

#[test]
fn reconnect_retries_initial_5xx_and_429_and_tracks_last_event_id_including_reset() {
    let client = test_client();
    let connector = Arc::new(ScriptedSseConnector::new());
    let clock = SseManualClock::new();
    let jitter = DeterministicJitter::passthrough();

    // Initial open hits 503 then 429 before succeeding on attempt 3.
    connector.push_status(StatusCode::SERVICE_UNAVAILABLE);
    connector.push_status(StatusCode::TOO_MANY_REQUESTS);
    // Attempt 3 sends no `id:` -> initial `Last-Event-ID` ("init-id") persists to attempt 4.
    connector.push_ok_bytes(b"data: a3\n\n".to_vec());
    // Attempt 4 resets id to empty -> attempt 5 must omit `Last-Event-ID`.
    connector.push_ok_bytes(b"id:\ndata: a4\n\n".to_vec());
    // Attempt 5 ends cleanly with 204.
    connector.push_status(StatusCode::NO_CONTENT);

    let mut open_fut = std::pin::pin!(
        client.open_event_stream_with_connector_for_test(
            EventStreamOptions::new("https://sse.test/init-retry")
                .last_event_id("init-id")
                .reconnect(true)
                .with_clock_for_test(Arc::new(clock.clone()))
                .with_jitter_for_test(Arc::new(jitter)),
            Arc::clone(&connector),
        )
    );

    assert!(poll_pinned_timeout(open_fut.as_mut(), SHORT_WAIT).is_none());
    assert!(connector.wait_for_requests(1, WAIT));
    assert!(clock.wait_for_exact_sleep(Duration::from_secs(3), WAIT));
    clock.advance(Duration::from_secs(3));

    assert!(poll_pinned_timeout(open_fut.as_mut(), SHORT_WAIT).is_none());
    assert!(connector.wait_for_requests(2, WAIT));
    assert!(clock.wait_for_exact_sleep(Duration::from_secs(6), WAIT));
    clock.advance(Duration::from_secs(6));

    let mut stream = poll_pinned_timeout(open_fut.as_mut(), WAIT)
        .expect("open must resolve once attempt 3 returns 200")
        .expect("attempt 3 must succeed");

    let ev3 = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(ev3.data, "a3");
    assert_eq!(ev3.id.as_deref(), Some("init-id"));

    assert!(clock.wait_for_exact_sleep(Duration::from_secs(3), WAIT));
    clock.advance(Duration::from_secs(3));

    let ev4 = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(ev4.data, "a4");
    assert_eq!(ev4.id, None);

    assert!(clock.wait_for_exact_sleep(Duration::from_secs(3), WAIT));
    clock.advance(Duration::from_secs(3));
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());

    let reqs = connector.recorded_requests();
    assert_eq!(reqs.len(), 5);
    assert_eq!(reqs[0].last_event_id(), Some("init-id"));
    assert_eq!(reqs[1].last_event_id(), Some("init-id"));
    assert_eq!(reqs[2].last_event_id(), Some("init-id"));
    assert_eq!(reqs[3].last_event_id(), Some("init-id"));
    assert_eq!(
        reqs[4].last_event_id(),
        None,
        "empty `id:` reset must omit Last-Event-ID on subsequent reconnect"
    );
}

#[test]
fn reconnect_stops_on_204_tls_wrong_content_type_refusals_limits_and_close() {
    let client = test_client();

    // Terminal failure outcomes on attempt 2 must stop reconnect immediately with that error.
    type TerminalCase = (&'static str, fn(&ScriptedSseConnector), EventStreamError);
    let terminal_cases: [TerminalCase; 8] = [
        (
            "tls",
            |c| c.push_error(EventStreamError::Tls),
            EventStreamError::Tls,
        ),
        (
            "wrong-content-type",
            |c| {
                c.push_response(
                    StatusCode::OK,
                    content_type_header("application/json"),
                    ChunkedBody::from_bytes(Vec::new()),
                )
            },
            EventStreamError::InvalidContentType,
        ),
        (
            "400",
            |c| c.push_status(StatusCode::BAD_REQUEST),
            EventStreamError::BadStatus(400),
        ),
        (
            "401",
            |c| c.push_status(StatusCode::UNAUTHORIZED),
            EventStreamError::BadStatus(401),
        ),
        (
            "403",
            |c| c.push_status(StatusCode::FORBIDDEN),
            EventStreamError::BadStatus(403),
        ),
        (
            "404",
            |c| c.push_status(StatusCode::NOT_FOUND),
            EventStreamError::BadStatus(404),
        ),
        (
            "302-redirect",
            |c| {
                c.push_status_with_headers(
                    StatusCode::FOUND,
                    headers_with(&[("location", "https://sse.test/other")]),
                )
            },
            EventStreamError::RedirectRefused(302),
        ),
        (
            "line-too-long",
            |c| c.push_ok_bytes(format!(":{}\n\n", "z".repeat(256 * 1024 + 16)).into_bytes()),
            EventStreamError::LineTooLong,
        ),
    ];

    for (label, setup_attempt2, expected_err) in terminal_cases {
        let connector = Arc::new(ScriptedSseConnector::new());
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::passthrough();

        connector.push_ok_bytes(b"id: before-stop\ndata: first\n\n".to_vec());
        setup_attempt2(&connector);
        connector.push_ok_bytes(b"data: must-never-be-requested\n\n".to_vec());

        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new(format!("https://sse.test/stop-{label}"))
                    .reconnect(true)
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter)),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .unwrap();

        let ev = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(ev.data, "first");

        assert!(clock.wait_for_exact_sleep(Duration::from_secs(3), WAIT));
        clock.advance(Duration::from_secs(3));

        let err = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .unwrap_or_else(|| panic!("{label}: expected terminal error, got None"))
            .expect_err("expected terminal error");
        assert_eq!(err, expected_err, "case={label}");
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
        assert_eq!(
            connector.request_count(),
            2,
            "case={label}: must not issue attempt 3 after terminal refusal"
        );
    }

    // `close()` is idempotent and stops reconnect cleanly.
    let connector = Arc::new(ScriptedSseConnector::new());
    let sender = connector.push_ok_scripted();
    let clock = SseManualClock::new();
    let mut stream = block_on_timeout(
        client.open_event_stream_with_connector_for_test(
            EventStreamOptions::new("https://sse.test/stop-close")
                .reconnect(true)
                .with_clock_for_test(Arc::new(clock.clone())),
            Arc::clone(&connector),
        ),
        WAIT,
    )
    .unwrap()
    .unwrap();
    sender.push(b"data: before-close\n\n");
    assert_eq!(
        block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .unwrap()
            .unwrap()
            .data,
        "before-close"
    );
    stream.close();
    stream.close();
    assert!(sender.wait_dropped(WAIT));
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    clock.advance(Duration::from_secs(60));
    thread::sleep(SHORT_WAIT);
    assert_eq!(connector.request_count(), 1);
}

#[test]
fn events_already_received_are_delivered_in_order_before_reconnect_and_terminal_stop() {
    let client = test_client();

    // 1. Attempt 1 delivers 3 events and ends with EOF while the reader has not read yet;
    //    all 3 arrive in strict order before attempt 2's event, and attempt 2 sends Last-Event-ID: 3.
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let sender1 = connector.push_ok_scripted();
        connector.push_ok_bytes(b"id: 4\ndata: fourth\n\n".to_vec());
        connector.push_status(StatusCode::NO_CONTENT);
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::passthrough();

        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/order-reconnect")
                    .reconnect(true)
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter)),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .unwrap();

        sender1.push(b"id: 1\ndata: first\n\nid: 2\ndata: second\n\nid: 3\ndata: third\n\n");
        assert!(sender1.wait_bytes_drained(WAIT));
        sender1.close_eof();

        // Advance past reconnect delay BEFORE the caller reads any of events 1..=3.
        if clock.wait_for_exact_sleep(Duration::from_secs(3), Duration::from_millis(200)) {
            clock.advance(Duration::from_secs(3));
        }

        let mut received = Vec::new();
        for expected in ["first", "second", "third"] {
            let ev = block_on_timeout(stream.next(), WAIT)
                .unwrap()
                .expect("already-received event must be delivered")
                .unwrap();
            received.push(ev.data.clone());
            assert_eq!(ev.data, expected);
        }
        assert_eq!(received, vec!["first", "second", "third"]);

        // Now if the driver waited until the queue drained before reconnecting, advance the sleep.
        if clock.wait_for_exact_sleep(Duration::from_secs(3), Duration::from_millis(200)) {
            clock.advance(Duration::from_secs(3));
        }

        let ev4 = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("must deliver event 4 from attempt 2")
            .unwrap();
        assert_eq!(ev4.data, "fourth");
        assert_eq!(ev4.id.as_deref(), Some("4"));

        assert!(clock.wait_for_exact_sleep(Duration::from_secs(3), WAIT));
        clock.advance(Duration::from_secs(3));
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());

        let reqs = connector.recorded_requests();
        assert_eq!(reqs.len(), 3);
        assert_eq!(reqs[1].last_event_id(), Some("3"));
        assert_eq!(reqs[2].last_event_id(), Some("4"));
    }

    // 2. Attempt 1 delivers 2 events and fails with a read error; attempt 2 returns 404.
    //    Both already-received events must be delivered in order BEFORE Err(BadStatus(404)).
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let sender1 = connector.push_ok_scripted();
        connector.push_status(StatusCode::NOT_FOUND);
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::passthrough();

        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/order-before-err")
                    .reconnect(true)
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter)),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .unwrap();

        sender1.push(b"id: a\ndata: alpha\n\nid: b\ndata: beta\n\n");
        assert!(sender1.wait_bytes_drained(WAIT));
        sender1.fail(io::ErrorKind::ConnectionReset);

        if clock.wait_for_exact_sleep(Duration::from_secs(3), Duration::from_millis(200)) {
            clock.advance(Duration::from_secs(3));
        }

        assert_eq!(
            block_on_timeout(stream.next(), WAIT)
                .unwrap()
                .unwrap()
                .unwrap()
                .data,
            "alpha"
        );
        assert_eq!(
            block_on_timeout(stream.next(), WAIT)
                .unwrap()
                .unwrap()
                .unwrap()
                .data,
            "beta"
        );

        if clock.wait_for_exact_sleep(Duration::from_secs(3), Duration::from_millis(200)) {
            clock.advance(Duration::from_secs(3));
        }

        assert_eq!(
            block_on_timeout(stream.next(), WAIT).unwrap(),
            Some(Err(EventStreamError::BadStatus(404)))
        );
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    }
}

#[test]
fn cancel_during_connect_read_and_wait() {
    let client = test_client();

    // 1. Cancel during initial connect (dropping the `open_event_stream` future).
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let pending = connector.push_pending();
        let clock = SseManualClock::new();

        {
            let mut open_fut = std::pin::pin!(
                client.open_event_stream_with_connector_for_test(
                    EventStreamOptions::new("https://sse.test/cancel-connect-1")
                        .reconnect(true)
                        .with_clock_for_test(Arc::new(clock)),
                    Arc::clone(&connector),
                )
            );
            assert!(poll_pinned_timeout(open_fut.as_mut(), SHORT_WAIT).is_none());
            assert!(pending.wait_started(WAIT));
        }
        assert!(
            pending.wait_dropped(WAIT),
            "dropping open_event_stream future must drop in-flight connect"
        );
        assert_eq!(connector.request_count(), 1);
    }

    // 2. Cancel during reconnect connect (both `close()` and `drop(stream)`).
    for use_close in [true, false] {
        let connector = Arc::new(ScriptedSseConnector::new());
        connector.push_ok_bytes(b"data: attempt-1\n\n".to_vec());
        let pending2 = connector.push_pending();
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::passthrough();

        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/cancel-connect-2")
                    .reconnect(true)
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter)),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .unwrap();

        assert_eq!(
            block_on_timeout(stream.next(), WAIT)
                .unwrap()
                .unwrap()
                .unwrap()
                .data,
            "attempt-1"
        );
        assert!(clock.wait_for_exact_sleep(Duration::from_secs(3), WAIT));
        clock.advance(Duration::from_secs(3));
        assert!(pending2.wait_started(WAIT));

        if use_close {
            stream.close();
            assert!(
                pending2.wait_dropped(WAIT),
                "close() must drop in-flight reconnect connect"
            );
            assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
        } else {
            drop(stream);
            assert!(
                pending2.wait_dropped(WAIT),
                "drop(stream) must drop in-flight reconnect connect"
            );
        }
        assert_eq!(connector.request_count(), 2);
    }

    // 3. Cancel during active read (both `close()` and `drop(stream)`).
    for use_close in [true, false] {
        let connector = Arc::new(ScriptedSseConnector::new());
        let sender = connector.push_ok_scripted();
        let clock = SseManualClock::new();

        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/cancel-read")
                    .reconnect(true)
                    .with_clock_for_test(Arc::new(clock.clone())),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .unwrap();

        assert!(sender.wait_polling(WAIT));
        if use_close {
            stream.close();
            assert!(
                sender.wait_dropped(WAIT),
                "close() during active read must drop the body stream"
            );
            assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
        } else {
            drop(stream);
            assert!(
                sender.wait_dropped(WAIT),
                "drop(stream) during active read must drop the body stream"
            );
        }
        clock.advance(Duration::from_secs(60));
        thread::sleep(SHORT_WAIT);
        assert_eq!(connector.request_count(), 1);
    }

    // 4. Cancel during reconnect backoff wait (both `close()` and `drop(stream)`).
    for use_close in [true, false] {
        let connector = Arc::new(ScriptedSseConnector::new());
        connector.push_ok_bytes(b"data: before-wait\n\n".to_vec());
        connector.push_ok_bytes(b"data: must-not-run\n\n".to_vec());
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::passthrough();

        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/cancel-wait")
                    .reconnect(true)
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter)),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .unwrap();

        assert_eq!(
            block_on_timeout(stream.next(), WAIT)
                .unwrap()
                .unwrap()
                .unwrap()
                .data,
            "before-wait"
        );
        assert!(clock.wait_for_exact_sleep(Duration::from_secs(3), WAIT));

        if use_close {
            stream.close();
            clock.advance(Duration::from_secs(60));
            assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
        } else {
            drop(stream);
            clock.advance(Duration::from_secs(60));
            thread::sleep(SHORT_WAIT);
        }
        assert_eq!(
            connector.request_count(),
            1,
            "cancelling during reconnect wait must prevent attempt 2"
        );
    }
}

// ---------------------------------------------------------------------------
// Real loopback SSE stream that ends and resumes from Last-Event-ID
// ---------------------------------------------------------------------------

#[test]
fn real_loopback_stream_ends_resumes_from_last_id_and_stops_on_204() {
    let seen_last_ids = Arc::new(std::sync::Mutex::new(Vec::<Option<String>>::new()));
    let seen_last_ids_srv = Arc::clone(&seen_last_ids);
    let server_hits = Arc::new(AtomicUsize::new(0));
    let server_hits_srv = Arc::clone(&server_hits);

    let server = SseServer::start(move |attempt, req, stream| {
        server_hits_srv.fetch_add(1, Ordering::SeqCst);
        seen_last_ids_srv
            .lock()
            .unwrap()
            .push(req.header("last-event-id").map(str::to_owned));

        match attempt {
            1 => {
                write_sse_head(stream, "text/event-stream; charset=utf-8", &[]);
                let _ = stream.write_all(
                    b"retry: 250\n: comment heartbeat\nid: loop-1\nevent: greeting\ndata: hello\ndata: loopback\n\n",
                );
                let _ = stream.flush();
                // Closing the TCP connection triggers EOF -> client resumes.
            }
            2 => {
                write_sse_head(stream, "text/event-stream", &[]);
                let _ = stream.write_all(b"id: loop-2\ndata: resumed-payload\n\n");
                let _ = stream.flush();
            }
            _ => {
                write_204(stream);
            }
        }
    });

    let client = test_client();
    let cap = cap_for(server.addr);
    let mut stream = block_on_timeout(
        client.open_event_stream(
            EventStreamOptions::new(server.http_url("/events"))
                .loopback(cap)
                .reconnect(true),
        ),
        WAIT,
    )
    .expect("real loopback open_event_stream timed out")
    .expect("real loopback open_event_stream must succeed");

    let ev1 = block_on_timeout(stream.next(), WAIT)
        .expect("timed out reading first loopback event")
        .expect("must yield first event")
        .expect("first event must be Ok");
    assert_eq!(
        ev1,
        EventStreamEvent {
            event: "greeting".into(),
            data: "hello\nloopback".into(),
            id: Some("loop-1".into()),
        }
    );

    let ev2 = block_on_timeout(stream.next(), WAIT)
        .expect("timed out reading resumed loopback event")
        .expect("must yield resumed event")
        .expect("resumed event must be Ok");
    assert_eq!(
        ev2,
        EventStreamEvent {
            event: "message".into(),
            data: "resumed-payload".into(),
            id: Some("loop-2".into()),
        }
    );

    let end = block_on_timeout(stream.next(), WAIT).expect("timed out waiting for 204 clean end");
    assert!(end.is_none(), "attempt 3 HTTP 204 must end stream cleanly");

    assert_eq!(server_hits.load(Ordering::SeqCst), 3);
    assert_eq!(
        *seen_last_ids.lock().unwrap(),
        vec![None, Some("loop-1".into()), Some("loop-2".into())]
    );
}

#[test]
fn reconnect_refuses_over_budget_headers_when_last_event_id_arrives_or_grows() {
    let client = test_client();

    // 1. Caller headers near 16 KiB and no initial id; attempt 1 sends an event with a 4 KiB
    //    id and ends. Reconnect must refuse with `HeadersTooLarge` without calling the connector.
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::passthrough();
        let id_4k = "r".repeat(4 * 1024);

        connector.push_ok_bytes(format!("id: {id_4k}\ndata: before-over-budget\n\n").into_bytes());
        connector.push_ok_bytes(b"data: must-never-be-requested\n\n".to_vec());

        let pad_name = "x-pad";
        let pad_value = "v".repeat(16 * 1024 - 64 - pad_name.len() - 4);
        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/recon-budget-4k")
                    .header(pad_name, pad_value)
                    .reconnect(true)
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter)),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .expect("initial open within 16 KiB header budget must succeed");

        let ev = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("must yield event from attempt 1")
            .unwrap();
        assert_eq!(ev.data, "before-over-budget");
        assert_eq!(ev.id.as_deref(), Some(id_4k.as_str()));

        if clock.wait_for_exact_sleep(Duration::from_secs(3), Duration::from_millis(200)) {
            clock.advance(Duration::from_secs(3));
        }

        let err = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("over-budget reconnect must surface HeadersTooLarge")
            .expect_err("expected HeadersTooLarge");
        assert_eq!(err, EventStreamError::HeadersTooLarge);
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
        assert_eq!(
            connector.request_count(),
            1,
            "fake connector must receive no over-budget reconnect request"
        );
    }

    // 2. An id that starts short and grows across events:
    //    - initial `last_event_id("s1")` fits;
    //    - attempt 1 advances id to 50 bytes -> still fits -> attempt 2 succeeds with that id;
    //    - attempt 2 advances id to 200 bytes -> pushes total past 16 KiB -> attempt 3 is
    //      refused with `HeadersTooLarge` and never reaches the connector.
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::passthrough();
        let medium_id = "m".repeat(50);
        let large_id = "g".repeat(200);

        connector.push_ok_bytes(format!("id: {medium_id}\ndata: ev-1\n\n").into_bytes());
        connector.push_ok_bytes(
            format!("id: ok-2\ndata: ev-2\n\nid: {large_id}\ndata: ev-3\n\n").into_bytes(),
        );
        connector.push_ok_bytes(b"data: must-never-be-requested\n\n".to_vec());

        // Leave 100 bytes of headroom below 16 KiB: `"last-event-id"` (13) + 4 + id_len.
        // 50-byte id uses 67 bytes (fits); 200-byte id uses 217 bytes (exceeds 16 KiB).
        let pad_name = "x-pad";
        let pad_value = "v".repeat(16 * 1024 - 100 - pad_name.len() - 4);
        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/recon-budget-growing")
                    .header(pad_name, pad_value)
                    .last_event_id("s1")
                    .reconnect(true)
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter)),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .expect("initial open with short id must succeed");

        let ev1 = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(ev1.data, "ev-1");
        assert_eq!(ev1.id.as_deref(), Some(medium_id.as_str()));

        assert!(clock.wait_for_exact_sleep(Duration::from_secs(3), WAIT));
        clock.advance(Duration::from_secs(3));

        let ev2 = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(ev2.data, "ev-2");
        let ev3 = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(ev3.data, "ev-3");
        assert_eq!(ev3.id.as_deref(), Some(large_id.as_str()));

        if clock.wait_for_exact_sleep(Duration::from_secs(3), Duration::from_millis(200)) {
            clock.advance(Duration::from_secs(3));
        }

        let err = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("growing id pushing total past 16 KiB must surface HeadersTooLarge")
            .expect_err("expected HeadersTooLarge");
        assert_eq!(err, EventStreamError::HeadersTooLarge);
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());

        let reqs = connector.recorded_requests();
        assert_eq!(
            reqs.len(),
            2,
            "fake connector must see attempt 1 and in-budget attempt 2, never over-budget attempt 3"
        );
        assert_eq!(reqs[0].last_event_id(), Some("s1"));
        assert_eq!(reqs[1].last_event_id(), Some(medium_id.as_str()));
    }
}

fn poll_pinned_until<F: Future>(
    mut fut: Pin<&mut F>,
    mut condition: impl FnMut() -> bool,
    timeout: Duration,
    label: &str,
) {
    struct ThreadWaker(thread::Thread);

    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }

    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let deadline = Instant::now() + timeout;
    loop {
        if fut.as_mut().poll(&mut cx).is_ready() {
            panic!("{label}: future resolved unexpectedly before condition became true");
        }
        if condition() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{label}: timed out waiting for condition"
        );
        thread::park_timeout(Duration::from_millis(10));
    }
}

fn wait_for_counter(counter: &AtomicUsize, target: usize, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while counter.load(Ordering::SeqCst) < target {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(5));
    }
    true
}

#[test]
fn production_route_reconnect_uses_reconfigured_route_and_keeps_profiles_separate() {
    let socks_a = Socks5Proxy::start_localhost_tunnel();
    let proxy_b = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    let origin_reqs = Arc::new(AtomicUsize::new(0));
    let origin_reqs_srv = Arc::clone(&origin_reqs);
    let http_origin = SseServer::start(move |_, _, stream| {
        let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nok";
        origin_reqs_srv.fetch_add(1, Ordering::SeqCst);
        let _ = stream.write_all(reply);
        let _ = stream.flush();
        while support::read_http_request(stream).is_some() {
            origin_reqs_srv.fetch_add(1, Ordering::SeqCst);
            let _ = stream.write_all(reply);
            let _ = stream.flush();
        }
    });

    // Silent TCP origin so production-route `https://` SSE attempt 1 triggers a retryable
    // open timeout without needing a loopback capability or test CA.
    let silent_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let silent_addr = silent_listener.local_addr().unwrap();
    let silent_accepts = Arc::new(AtomicUsize::new(0));
    let silent_accepts_srv = Arc::clone(&silent_accepts);
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let silent_thread = thread::spawn(move || {
        let mut held = Vec::new();
        for _ in 0..2 {
            let Ok((stream, _)) = silent_listener.accept() else {
                break;
            };
            silent_accepts_srv.fetch_add(1, Ordering::SeqCst);
            held.push(stream);
        }
        let _ = release_rx.recv_timeout(Duration::from_secs(10));
        drop(held);
    });

    // 1. SSE uses its own non-pooling transport on `socks5h://localhost:<port>` -> ordinary HTTP
    //    requests do their own localhost SOCKS probe and keep their connection pool ->
    //    reconfiguring settings during reconnect backoff routes attempt 2 through `proxy_b`.
    {
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::passthrough();
        let client = HttpClient::new(
            "SseProdRouteWarmBySse/1.0",
            &NetworkSettings {
                proxy: Some(format!("socks5h://localhost:{}", socks_a.port())),
                ..Default::default()
            },
        )
        .unwrap();

        let mut open_fut = std::pin::pin!(
            client.open_event_stream(
                EventStreamOptions::new(format!("https://{silent_addr}/events-1"))
                    .reconnect(true)
                    .with_open_timeout_for_test(Duration::from_secs(5))
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter)),
            )
        );

        poll_pinned_until(
            open_fut.as_mut(),
            || silent_accepts.load(Ordering::SeqCst) >= 1,
            WAIT,
            "attempt 1 via socks_a",
        );
        // Cold socks5h://localhost open does 1 reachability probe + 1 SOCKS5 tunnel connect.
        assert!(wait_for_counter(&socks_a.tcp_accepts, 2, WAIT));
        assert_eq!(socks_a.tcp_accepts.load(Ordering::SeqCst), 2);
        assert_eq!(socks_a.connect_hits.load(Ordering::SeqCst), 1);

        // Trigger retryable open timeout so SSE enters its 3 s reconnect backoff wait.
        clock.advance(Duration::from_secs(5));
        poll_pinned_until(
            open_fut.as_mut(),
            || clock.active_sleeps().contains(&Duration::from_secs(3)),
            WAIT,
            "wait for 3 s reconnect sleep after attempt 1 timeout",
        );

        // An ordinary request on the same client does its own localhost SOCKS probe + connect
        // (SSE did not warm the finite-request client), and a second ordinary request reuses the
        // finite client's pooled connection.
        for expected_reqs in [1, 2] {
            let ordinary_resp = futures::executor::block_on(client.get(
                &http_origin.http_url("/finite-after-sse"),
                AsyncBody::empty(),
                true,
            ))
            .expect("ordinary HTTP request on shared SOCKS route must succeed");
            assert_eq!(ordinary_resp.status(), StatusCode::OK);
            let body = futures::executor::block_on(yard_http::read_limited(ordinary_resp, 64))
                .expect("read ordinary HTTP body");
            assert_eq!(body, b"ok");
            assert_eq!(origin_reqs.load(Ordering::SeqCst), expected_reqs);
        }
        assert_eq!(
            http_origin.hits.load(Ordering::SeqCst),
            1,
            "finite-request client must keep and reuse its pooled socket"
        );
        assert_eq!(socks_a.connect_hits.load(Ordering::SeqCst), 2);
        assert_eq!(
            socks_a.tcp_accepts.load(Ordering::SeqCst),
            4,
            "ordinary finite-request transport stays separate from SSE's non-pooling transport"
        );

        // Change proxy settings before attempt 2 fires.
        client.reconfigure(&NetworkSettings {
            proxy: Some(format!("http://{}", proxy_b.addr)),
            ..Default::default()
        });
        clock.advance(Duration::from_secs(3));

        let err = poll_pinned_timeout(open_fut.as_mut(), WAIT)
            .expect("attempt 2 must finish after advancing reconnect sleep")
            .expect_err("attempt 2 via refusing proxy_b must fail");
        assert_eq!(err, EventStreamError::Proxy);
        assert_eq!(
            proxy_b.connect_hits.load(Ordering::SeqCst),
            1,
            "attempt 2 must use the reconfigured proxy route"
        );
        assert_eq!(
            socks_a.tcp_accepts.load(Ordering::SeqCst),
            4,
            "attempt 2 must not use the old socks_a route after reconfigure"
        );
        assert_eq!(socks_a.connect_hits.load(Ordering::SeqCst), 2);
        assert_eq!(silent_accepts.load(Ordering::SeqCst), 1);
    }

    // 2. Ordinary HTTP request warms cold `socks5h://localhost:<port>` pooled route -> SSE
    //    attempt 1 does its own localhost SOCKS probe (does not reuse the finite-request client) ->
    //    ordinary HTTP still keeps its pool -> reconfigure switches attempt 2 to `proxy_b`.
    {
        let accepts_before = socks_a.tcp_accepts.load(Ordering::SeqCst);
        let connects_before = socks_a.connect_hits.load(Ordering::SeqCst);
        let origin_hits_before = http_origin.hits.load(Ordering::SeqCst);
        let origin_reqs_before = origin_reqs.load(Ordering::SeqCst);
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::passthrough();
        let client = HttpClient::new(
            "SseProdRouteWarmByHttp/1.0",
            &NetworkSettings {
                proxy: Some(format!("socks5h://localhost:{}", socks_a.port())),
                ..Default::default()
            },
        )
        .unwrap();

        let warm_resp = futures::executor::block_on(client.get(
            &http_origin.http_url("/warm-before-sse"),
            AsyncBody::empty(),
            true,
        ))
        .expect("ordinary HTTP request must warm pooled SOCKS route");
        assert_eq!(warm_resp.status(), StatusCode::OK);
        let body = futures::executor::block_on(yard_http::read_limited(warm_resp, 64))
            .expect("read warmed HTTP body");
        assert_eq!(body, b"ok");
        assert_eq!(origin_reqs.load(Ordering::SeqCst), origin_reqs_before + 1);
        assert!(wait_for_counter(
            &socks_a.tcp_accepts,
            accepts_before + 2,
            WAIT
        ));
        assert_eq!(
            socks_a.tcp_accepts.load(Ordering::SeqCst),
            accepts_before + 2
        );
        assert_eq!(
            socks_a.connect_hits.load(Ordering::SeqCst),
            connects_before + 1
        );

        let mut open_fut = std::pin::pin!(
            client.open_event_stream(
                EventStreamOptions::new(format!("https://{silent_addr}/events-2"))
                    .reconnect(true)
                    .with_open_timeout_for_test(Duration::from_secs(5))
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter)),
            )
        );

        poll_pinned_until(
            open_fut.as_mut(),
            || silent_accepts.load(Ordering::SeqCst) >= 2,
            WAIT,
            "attempt 1 via socks_a",
        );
        assert_eq!(
            socks_a.connect_hits.load(Ordering::SeqCst),
            connects_before + 2
        );
        assert_eq!(
            socks_a.tcp_accepts.load(Ordering::SeqCst),
            accepts_before + 4,
            "SSE uses its own non-pooling transport and does not reuse the finite-request client"
        );

        // A second ordinary HTTP request still reuses the finite client's pooled connection.
        let pooled_resp = futures::executor::block_on(client.get(
            &http_origin.http_url("/pooled-after-sse"),
            AsyncBody::empty(),
            true,
        ))
        .expect("second ordinary HTTP request must reuse finite client's pool");
        assert_eq!(pooled_resp.status(), StatusCode::OK);
        let body = futures::executor::block_on(yard_http::read_limited(pooled_resp, 64))
            .expect("read pooled HTTP body");
        assert_eq!(body, b"ok");
        assert_eq!(origin_reqs.load(Ordering::SeqCst), origin_reqs_before + 2);
        assert_eq!(
            http_origin.hits.load(Ordering::SeqCst),
            origin_hits_before + 1,
            "finite-request client must keep its pool after SSE opens on the same route"
        );
        assert_eq!(
            socks_a.connect_hits.load(Ordering::SeqCst),
            connects_before + 2
        );
        assert_eq!(
            socks_a.tcp_accepts.load(Ordering::SeqCst),
            accepts_before + 4
        );

        clock.advance(Duration::from_secs(5));
        poll_pinned_until(
            open_fut.as_mut(),
            || clock.active_sleeps().contains(&Duration::from_secs(3)),
            WAIT,
            "wait for 3 s reconnect sleep in subtest 2",
        );

        client.reconfigure(&NetworkSettings {
            proxy: Some(format!("http://{}", proxy_b.addr)),
            ..Default::default()
        });
        clock.advance(Duration::from_secs(3));

        let err = poll_pinned_timeout(open_fut.as_mut(), WAIT)
            .expect("attempt 2 must finish after advancing reconnect sleep")
            .expect_err("attempt 2 via refusing proxy_b must fail");
        assert_eq!(err, EventStreamError::Proxy);
        assert_eq!(proxy_b.connect_hits.load(Ordering::SeqCst), 2);
        assert_eq!(
            socks_a.tcp_accepts.load(Ordering::SeqCst),
            accepts_before + 4
        );
        assert_eq!(
            socks_a.connect_hits.load(Ordering::SeqCst),
            connects_before + 2
        );
    }

    let _ = release_tx.send(());
    silent_thread.join().unwrap();
}

#[test]
fn sse_leaves_no_pooled_sockets_on_keep_alive_204_and_finite_200_while_finite_http_reuses_pool() {
    use std::{io::Read, net::TcpStream, sync::atomic::AtomicBool, thread::JoinHandle};

    struct KeepAliveServer {
        addr: SocketAddr,
        stop: Arc<AtomicBool>,
        tcp_accepts: Arc<AtomicUsize>,
        http_requests: Arc<AtomicUsize>,
        eof_rx: mpsc::Receiver<(String, usize)>,
        handle: Option<JoinHandle<()>>,
    }

    impl KeepAliveServer {
        fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let tcp_accepts = Arc::new(AtomicUsize::new(0));
            let http_requests = Arc::new(AtomicUsize::new(0));
            let (eof_tx, eof_rx) = mpsc::channel();

            let stop_t = Arc::clone(&stop);
            let accepts_t = Arc::clone(&tcp_accepts);
            let reqs_t = Arc::clone(&http_requests);
            let handle = thread::spawn(move || {
                for incoming in listener.incoming() {
                    if stop_t.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(mut stream) = incoming else {
                        break;
                    };
                    if stop_t.load(Ordering::Relaxed) {
                        break;
                    }
                    accepts_t.fetch_add(1, Ordering::SeqCst);
                    let reqs_c = Arc::clone(&reqs_t);
                    let eof_c = eof_tx.clone();
                    thread::spawn(move || {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                        let mut first_target = String::new();
                        let mut count = 0usize;
                        while let Some(req) = support::read_http_request(&mut stream) {
                            if first_target.is_empty() {
                                first_target = req.target.clone();
                            }
                            count += 1;
                            reqs_c.fetch_add(1, Ordering::SeqCst);
                            match req.target.as_str() {
                                "/204" => {
                                    let _ = stream.write_all(
                                        b"HTTP/1.1 204 No Content\r\nConnection: keep-alive\r\n\r\n",
                                    );
                                    let _ = stream.flush();
                                }
                                "/finite-200" => {
                                    let body = b"id: ka-1\ndata: finite-keepalive\n\n";
                                    let head = format!(
                                        "HTTP/1.1 200 OK\r\n\
                                         Content-Type: text/event-stream\r\n\
                                         Content-Length: {}\r\n\
                                         Connection: keep-alive\r\n\r\n",
                                        body.len()
                                    );
                                    let _ = stream.write_all(head.as_bytes());
                                    let _ = stream.write_all(body);
                                    let _ = stream.flush();
                                }
                                "/reconnect" => {
                                    if req.header("last-event-id") == Some("ka-resume") {
                                        let _ = stream.write_all(
                                            b"HTTP/1.1 204 No Content\r\nConnection: keep-alive\r\n\r\n",
                                        );
                                        let _ = stream.flush();
                                    } else {
                                        let body =
                                            b"retry: 250\nid: ka-resume\ndata: first-keepalive\n\n";
                                        let head = format!(
                                            "HTTP/1.1 200 OK\r\n\
                                             Content-Type: text/event-stream\r\n\
                                             Content-Length: {}\r\n\
                                             Connection: keep-alive\r\n\r\n",
                                            body.len()
                                        );
                                        let _ = stream.write_all(head.as_bytes());
                                        let _ = stream.write_all(body);
                                        let _ = stream.flush();
                                    }
                                }
                                "/finite-http" => {
                                    let _ = stream.write_all(
                                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nok",
                                    );
                                    let _ = stream.flush();
                                }
                                _ => {
                                    let _ = stream.write_all(
                                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                                    );
                                    let _ = stream.flush();
                                    break;
                                }
                            }
                        }
                        // Confirm EOF rather than leaving unread bytes.
                        let mut probe = [0u8; 1];
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
                        let _ = stream.read(&mut probe);
                        if !first_target.is_empty() {
                            let _ = eof_c.send((first_target, count));
                        }
                    });
                }
            });

            Self {
                addr,
                stop,
                tcp_accepts,
                http_requests,
                eof_rx,
                handle: Some(handle),
            }
        }

        fn url(&self, path: &str) -> String {
            format!("http://{}{path}", self.addr)
        }

        fn cap(&self) -> LoopbackCapability {
            LoopbackCapability::new(self.addr).unwrap()
        }
    }

    impl Drop for KeepAliveServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            let _ = TcpStream::connect(self.addr);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    let sse_server = KeepAliveServer::start();
    let finite_server = KeepAliveServer::start();
    let client = test_client();

    // 1. SSE 204 with Connection: keep-alive -> socket closes (EOF) as soon as the stream ends,
    //    even while `client` (and the ended `EventStream`) stay alive.
    {
        let mut stream = block_on_timeout(
            client.open_event_stream(
                EventStreamOptions::new(sse_server.url("/204")).loopback(sse_server.cap()),
            ),
            WAIT,
        )
        .unwrap()
        .expect("204 SSE must succeed");
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
        let (path, reqs) = sse_server
            .eof_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("204 keep-alive SSE must close its socket (EOF) and leave no pooled leftover");
        assert_eq!(path, "/204");
        assert_eq!(reqs, 1);
    }

    // 2. SSE finite 200 with Content-Length and Connection: keep-alive -> socket closes (EOF)
    //    as soon as the stream ends, before dropping `stream` or `client`.
    {
        let mut stream = block_on_timeout(
            client.open_event_stream(
                EventStreamOptions::new(sse_server.url("/finite-200")).loopback(sse_server.cap()),
            ),
            WAIT,
        )
        .unwrap()
        .expect("finite 200 SSE must succeed");
        let event = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("finite 200 SSE must yield its event")
            .unwrap();
        assert_eq!(event.data, "finite-keepalive");
        assert_eq!(event.id.as_deref(), Some("ka-1"));
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
        let (path, reqs) = sse_server
            .eof_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("finite 200 keep-alive SSE must close its socket (EOF) when ended");
        assert_eq!(path, "/finite-200");
        assert_eq!(reqs, 1);
    }

    // 3. Reconnecting SSE across keep-alive finite 200 -> keep-alive 204 closes both sockets
    //    without pooling either one.
    {
        let mut stream = block_on_timeout(
            client.open_event_stream(
                EventStreamOptions::new(sse_server.url("/reconnect"))
                    .loopback(sse_server.cap())
                    .reconnect(true),
            ),
            WAIT,
        )
        .unwrap()
        .expect("reconnecting keep-alive SSE must succeed");
        let event = block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .expect("first reconnect event")
            .unwrap();
        assert_eq!(event.data, "first-keepalive");
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
        let mut closed = Vec::new();
        for _ in 0..2 {
            closed.push(
                sse_server
                    .eof_rx
                    .recv_timeout(Duration::from_secs(2))
                    .expect("each reconnect keep-alive SSE attempt must close its socket (EOF)"),
            );
        }
        assert_eq!(
            closed,
            vec![("/reconnect".to_owned(), 1), ("/reconnect".to_owned(), 1)]
        );
    }
    assert_eq!(sse_server.tcp_accepts.load(Ordering::SeqCst), 4);
    assert_eq!(sse_server.http_requests.load(Ordering::SeqCst), 4);

    // 4. Ordinary finite HTTP requests on the same `HttpClient` still reuse their connection pool.
    for _ in 0..2 {
        let response = block_on_timeout(
            client.get(&finite_server.url("/finite-http"), AsyncBody::empty(), true),
            WAIT,
        )
        .unwrap()
        .expect("ordinary finite HTTP GET must succeed");
        assert_eq!(response.status(), StatusCode::OK);
        let body = block_on_timeout(yard_http::read_limited(response, 64), WAIT)
            .unwrap()
            .expect("read finite HTTP body");
        assert_eq!(body, b"ok");
    }
    assert_eq!(finite_server.http_requests.load(Ordering::SeqCst), 2);
    assert_eq!(
        finite_server.tcp_accepts.load(Ordering::SeqCst),
        1,
        "ordinary finite HTTP requests must keep reusing their connection pool"
    );
}

#[test]
fn invalid_max_event_bytes_refused_before_connecting_and_16_mib_accepted() {
    let server = SseServer::start(|_, _, stream| {
        write_sse_head(stream, "text/event-stream", &[]);
        let _ = stream.write_all(b"data: max-ok\n\n");
    });
    let cap = cap_for(server.addr);
    let client = test_client();
    let connector = Arc::new(ScriptedSseConnector::new());

    for bad_limit in [0usize, 16 * 1024 * 1024 + 1] {
        let err = block_on_timeout(
            client.open_event_stream(
                EventStreamOptions::new(server.http_url("/bad-limit"))
                    .loopback(cap.clone())
                    .max_event_bytes(bad_limit),
            ),
            WAIT,
        )
        .unwrap()
        .expect_err("invalid max_event_bytes must be refused");
        assert_eq!(err, EventStreamError::InvalidLimit);

        let fake_err = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/bad-limit").max_event_bytes(bad_limit),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .expect_err("invalid max_event_bytes must be refused on scripted connector");
        assert_eq!(fake_err, EventStreamError::InvalidLimit);
    }

    assert_eq!(
        server.accepted.load(Ordering::SeqCst),
        0,
        "invalid SSE limit must make no TCP connection attempt"
    );
    assert_eq!(server.hits.load(Ordering::SeqCst), 0);
    assert_eq!(connector.request_count(), 0);

    // 16 MiB itself is accepted without sending 16 MiB.
    let mut stream = block_on_timeout(
        client.open_event_stream(
            EventStreamOptions::new(server.http_url("/max-limit"))
                .loopback(cap)
                .max_event_bytes(16 * 1024 * 1024),
        ),
        WAIT,
    )
    .unwrap()
    .expect("16 MiB max_event_bytes must be accepted");
    let event = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("expected event")
        .unwrap();
    assert_eq!(event.data, "max-ok");
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);
}

#[test]
fn reconnect_limit_resets_after_event_ends_with_last_outcome_and_reports_waited_delays() {
    let client = test_client();

    // 1. Failure after reaching limit in a row; an intervening event resets count and delay;
    //    on_reconnect fires before each sleep with the post-jitter duration, never on give-up.
    let connector = Arc::new(ScriptedSseConnector::new());
    let clock = SseManualClock::new();
    let jitter = DeterministicJitter::adding(Duration::from_millis(250));
    let reported = Arc::new(std::sync::Mutex::new(Vec::new()));
    let reported_cb = Arc::clone(&reported);
    let options = EventStreamOptions::new("https://sse.test/limit-reset")
        .reconnect(true)
        .reconnect_limit(2)
        .idle_timeout(None)
        .on_reconnect(move |delay| {
            reported_cb.lock().unwrap().push(delay);
        })
        .with_clock_for_test(Arc::new(clock.clone()))
        .with_jitter_for_test(Arc::new(jitter.clone()));
    let open_timeout = options.open_timeout();

    connector.push_ok_bytes(b"data: first\n\n".to_vec());
    connector.push_status(StatusCode::SERVICE_UNAVAILABLE);
    connector.push_ok_bytes(b"data: second\n\n".to_vec());
    connector.push_status(StatusCode::SERVICE_UNAVAILABLE);
    connector.push_status(StatusCode::BAD_GATEWAY);

    let mut stream = block_on_timeout(
        client.open_event_stream_with_connector_for_test(options, Arc::clone(&connector)),
        WAIT,
    )
    .unwrap()
    .expect("initial open must succeed");

    assert_eq!(
        block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .unwrap()
            .unwrap()
            .data,
        "first"
    );
    let d1 = Duration::from_millis(3250);
    let d2 = Duration::from_millis(6250);
    assert!(clock.wait_for_exact_sleep(d1, WAIT));
    assert_eq!(*reported.lock().unwrap(), vec![d1]);
    clock.advance(d1);
    assert!(clock.wait_for_fresh_exact_sleep(d2, WAIT));
    assert_eq!(*reported.lock().unwrap(), vec![d1, d2]);
    clock.advance(d2);

    assert_eq!(
        block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .unwrap()
            .unwrap()
            .data,
        "second"
    );
    assert!(clock.wait_for_fresh_exact_sleep(d1, WAIT));
    assert_eq!(*reported.lock().unwrap(), vec![d1, d2, d1]);
    clock.advance(d1);
    assert!(clock.wait_for_fresh_exact_sleep(d2, WAIT));
    assert_eq!(*reported.lock().unwrap(), vec![d1, d2, d1, d2]);
    clock.advance(d2);

    let err = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("must end with last failure")
        .expect_err("502 after limit must be returned as error");
    assert_eq!(err, EventStreamError::BadStatus(502));
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    assert_eq!(connector.request_count(), 5);
    assert_eq!(*reported.lock().unwrap(), vec![d1, d2, d1, d2]);
    assert_eq!(
        jitter.seen_delays(),
        vec![
            Duration::from_secs(3),
            Duration::from_secs(6),
            Duration::from_secs(3),
            Duration::from_secs(6),
        ]
    );
    let waited: Vec<Duration> = clock
        .recorded_sleeps()
        .into_iter()
        .filter(|d| *d != open_timeout)
        .collect();
    assert_eq!(waited, *reported.lock().unwrap());

    // 2. When the last attempt at the limit ends cleanly at EOF, the stream ends with None.
    let connector = Arc::new(ScriptedSseConnector::new());
    let clock = SseManualClock::new();
    let jitter = DeterministicJitter::adding(Duration::from_millis(250));
    let reported = Arc::new(std::sync::Mutex::new(Vec::new()));
    let reported_cb = Arc::clone(&reported);
    connector.push_ok_bytes(b"data: one\n\n".to_vec());
    connector.push_ok_bytes(Vec::new());

    let mut stream = block_on_timeout(
        client.open_event_stream_with_connector_for_test(
            EventStreamOptions::new("https://sse.test/limit-eof")
                .reconnect(true)
                .reconnect_limit(1)
                .idle_timeout(None)
                .on_reconnect(move |delay| {
                    reported_cb.lock().unwrap().push(delay);
                })
                .with_clock_for_test(Arc::new(clock.clone()))
                .with_jitter_for_test(Arc::new(jitter)),
            Arc::clone(&connector),
        ),
        WAIT,
    )
    .unwrap()
    .expect("initial open must succeed");

    assert_eq!(
        block_on_timeout(stream.next(), WAIT)
            .unwrap()
            .unwrap()
            .unwrap()
            .data,
        "one"
    );
    assert!(clock.wait_for_exact_sleep(d1, WAIT));
    assert_eq!(*reported.lock().unwrap(), vec![d1]);
    clock.advance(d1);
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
    assert_eq!(connector.request_count(), 2);
    assert_eq!(*reported.lock().unwrap(), vec![d1]);
}

#[test]
fn reconnect_limit_applies_during_initial_open_and_reports_each_delay_before_wait() {
    let client = test_client();
    let connector = Arc::new(ScriptedSseConnector::new());
    let clock = SseManualClock::new();
    let jitter = DeterministicJitter::adding(Duration::from_millis(500));
    let reported = Arc::new(std::sync::Mutex::new(Vec::new()));
    let reported_cb = Arc::clone(&reported);
    let options = EventStreamOptions::new("https://sse.test/limit-initial-503")
        .reconnect(true)
        .reconnect_limit(2)
        .idle_timeout(None)
        .on_reconnect(move |delay| {
            reported_cb.lock().unwrap().push(delay);
        })
        .with_clock_for_test(Arc::new(clock.clone()))
        .with_jitter_for_test(Arc::new(jitter.clone()));
    let open_timeout = options.open_timeout();

    for _ in 0..3 {
        connector.push_status(StatusCode::SERVICE_UNAVAILABLE);
    }

    let connector_bg = Arc::clone(&connector);
    let open_thread = thread::spawn(move || {
        block_on_timeout(
            client.open_event_stream_with_connector_for_test(options, connector_bg),
            WAIT,
        )
        .unwrap()
    });

    let d1 = Duration::from_millis(3500);
    let d2 = Duration::from_millis(6500);
    assert!(clock.wait_for_exact_sleep(d1, WAIT));
    assert_eq!(*reported.lock().unwrap(), vec![d1]);
    clock.advance(d1);

    assert!(clock.wait_for_fresh_exact_sleep(d2, WAIT));
    assert_eq!(*reported.lock().unwrap(), vec![d1, d2]);
    clock.advance(d2);

    let err = open_thread
        .join()
        .unwrap()
        .expect_err("initial 503 stream must fail after reconnect_limit(2)");
    assert_eq!(err, EventStreamError::BadStatus(503));
    assert_eq!(connector.request_count(), 3);
    assert_eq!(*reported.lock().unwrap(), vec![d1, d2]);
    assert_eq!(
        jitter.seen_delays(),
        vec![Duration::from_secs(3), Duration::from_secs(6)]
    );
    let waited: Vec<Duration> = clock
        .recorded_sleeps()
        .into_iter()
        .filter(|d| *d != open_timeout)
        .collect();
    assert_eq!(waited, *reported.lock().unwrap());
}

#[test]
fn reconnect_limit_zero_disabled_reconnect_and_close_suppress_reconnect_callbacks() {
    let client = test_client();

    // 1. reconnect_limit(0) with reconnect(true) never reconnects on initial 503 or EOF.
    for initial_503 in [true, false] {
        let connector = Arc::new(ScriptedSseConnector::new());
        let reported = Arc::new(std::sync::Mutex::new(Vec::new()));
        let reported_cb = Arc::clone(&reported);
        if initial_503 {
            connector.push_status(StatusCode::SERVICE_UNAVAILABLE);
        } else {
            connector.push_ok_bytes(b"data: once\n\n".to_vec());
        }
        let result = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/limit-zero")
                    .reconnect(true)
                    .reconnect_limit(0)
                    .on_reconnect(move |delay| {
                        reported_cb.lock().unwrap().push(delay);
                    }),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap();
        if initial_503 {
            assert_eq!(result.err(), Some(EventStreamError::BadStatus(503)));
        } else {
            let mut stream = result.expect("open must succeed");
            assert_eq!(
                block_on_timeout(stream.next(), WAIT)
                    .unwrap()
                    .unwrap()
                    .unwrap()
                    .data,
                "once"
            );
            assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
        }
        assert_eq!(connector.request_count(), 1);
        assert!(reported.lock().unwrap().is_empty());
    }

    // 2. Without reconnect(true), reconnect_limit does nothing.
    for initial_503 in [true, false] {
        let connector = Arc::new(ScriptedSseConnector::new());
        let reported = Arc::new(std::sync::Mutex::new(Vec::new()));
        let reported_cb = Arc::clone(&reported);
        if initial_503 {
            connector.push_status(StatusCode::SERVICE_UNAVAILABLE);
        } else {
            connector.push_ok_bytes(b"data: once\n\n".to_vec());
        }
        let result = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/limit-without-reconnect")
                    .reconnect_limit(3)
                    .on_reconnect(move |delay| {
                        reported_cb.lock().unwrap().push(delay);
                    }),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap();
        if initial_503 {
            assert_eq!(result.err(), Some(EventStreamError::BadStatus(503)));
        } else {
            let mut stream = result.expect("open must succeed");
            assert_eq!(
                block_on_timeout(stream.next(), WAIT)
                    .unwrap()
                    .unwrap()
                    .unwrap()
                    .data,
                "once"
            );
            assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
        }
        assert_eq!(connector.request_count(), 1);
        assert!(reported.lock().unwrap().is_empty());
    }

    // 3. Closing the stream suppresses any further on_reconnect callbacks.
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let clock = SseManualClock::new();
        let reported = Arc::new(std::sync::Mutex::new(Vec::new()));
        let reported_cb = Arc::clone(&reported);
        let sender = connector.push_ok_scripted();
        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/close-no-callback")
                    .reconnect(true)
                    .reconnect_limit(5)
                    .on_reconnect(move |delay| {
                        reported_cb.lock().unwrap().push(delay);
                    })
                    .with_clock_for_test(Arc::new(clock.clone())),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .unwrap();
        sender.push(b"data: ok\n\n");
        assert_eq!(
            block_on_timeout(stream.next(), WAIT)
                .unwrap()
                .unwrap()
                .unwrap()
                .data,
            "ok"
        );
        stream.close();
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
        clock.advance(Duration::from_secs(60));
        thread::sleep(SHORT_WAIT);
        assert_eq!(connector.request_count(), 1);
        assert!(reported.lock().unwrap().is_empty());
    }
    {
        let connector = Arc::new(ScriptedSseConnector::new());
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::passthrough();
        let reported = Arc::new(std::sync::Mutex::new(Vec::new()));
        let reported_cb = Arc::clone(&reported);
        connector.push_ok_bytes(b"data: one\n\n".to_vec());
        let mut stream = block_on_timeout(
            client.open_event_stream_with_connector_for_test(
                EventStreamOptions::new("https://sse.test/close-during-wait")
                    .reconnect(true)
                    .reconnect_limit(5)
                    .on_reconnect(move |delay| {
                        reported_cb.lock().unwrap().push(delay);
                    })
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter)),
                Arc::clone(&connector),
            ),
            WAIT,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            block_on_timeout(stream.next(), WAIT)
                .unwrap()
                .unwrap()
                .unwrap()
                .data,
            "one"
        );
        assert!(clock.wait_for_exact_sleep(Duration::from_secs(3), WAIT));
        assert_eq!(*reported.lock().unwrap(), vec![Duration::from_secs(3)]);
        stream.close();
        assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
        clock.advance(Duration::from_secs(60));
        thread::sleep(SHORT_WAIT);
        assert_eq!(connector.request_count(), 1);
        assert_eq!(*reported.lock().unwrap(), vec![Duration::from_secs(3)]);
    }
}
