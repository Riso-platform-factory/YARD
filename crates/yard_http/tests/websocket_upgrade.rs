//! Acceptance tests for `yard_http/streams` part A (WebSocket upgrade):
//! URL validation, loopback capability, header rules, real loopback HTTP/1.1 upgrade
//! preserving the first coalesced frame, handshake verification, refused redirects,
//! open deadline, cancellation by drop, and plain HTTP compatibility.

#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;

use std::{
    future::Future,
    io::{ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener},
    sync::{Arc, Mutex, atomic::Ordering, mpsc},
    task::{Context, Poll, Wake, Waker},
    thread,
    time::{Duration, Instant},
};
use support::{
    ConnectProxy, CountingListener, ParsedRequest, Socks5Proxy, WsServer, block_on,
    encode_server_text_frame, read_exact_upgraded, read_http_request, write_101_response,
    write_http_response, ws_accept_key,
};
use yard_http::{
    HttpClient, LoopbackCapability, NetworkSettings, WebSocketError, WebSocketOptions,
    http_client::{AsyncBody, HttpClient as _, StatusCode},
    read_limited,
};

fn loopback_client() -> HttpClient {
    HttpClient::new("WsUpgradeTest/1.0", &NetworkSettings::default()).unwrap()
}

fn cap_for(addr: SocketAddr) -> LoopbackCapability {
    LoopbackCapability::new(addr).expect("loopback address with non-zero port must be accepted")
}

#[test]
fn rfc6455_accept_key_helper_matches_spec_vector() {
    assert_eq!(
        ws_accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
        "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
    );
}

#[test]
fn url_disallows_non_secure_and_unknown_schemes() {
    let client = loopback_client();
    for url in [
        "ftp://example.test/ws",
        "file://localhost/tmp/ws",
        "data:text/plain,hello",
        "javascript:alert(1)",
        "ws://example.test/ws",
        "http://example.test/ws",
        "ws://127.0.0.1:18080/ws",
        "http://127.0.0.1:18080/ws",
        "ws://[::1]:18080/ws",
        "http://localhost:18080/ws",
    ] {
        let err = block_on(client.upgrade_websocket(WebSocketOptions::new(url)))
            .err()
            .unwrap_or_else(|| panic!("expected scheme refusal for {url:?}"));
        assert_eq!(
            err,
            WebSocketError::DisallowedScheme,
            "unexpected error for {url:?}"
        );
    }
}

#[test]
fn url_requires_host_and_rejects_credentials_fragment_and_control_chars() {
    let client = loopback_client();
    for url in [
        "",
        "/relative/ws",
        "not a url",
        "wss://",
        "wss:///no-host",
        "https:///no-host",
        "wss://user:pass@example.test/ws",
        "wss://user@example.test/ws",
        "wss://:pass@example.test/ws",
        "https://user:pass@example.test/ws",
        "wss://example.test/ws#fragment",
        "wss://example.test/ws#",
        "https://example.test/ws#frag",
        "wss://example.test/ws\r\nX-Injected: 1",
        "wss://example.test/ws\npath",
        "wss://example.test/ws\tpath",
        "wss://example.test/ws\0path",
        "wss://example.test/ws\x1fpath",
        "wss://example.test/ws\x7fpath",
    ] {
        let err = block_on(client.upgrade_websocket(WebSocketOptions::new(url)))
            .err()
            .unwrap_or_else(|| panic!("expected URL refusal for {url:?}"));
        assert_eq!(
            err,
            WebSocketError::InvalidUrl,
            "unexpected error for {url:?}"
        );
    }
}

#[test]
fn malformed_urls_and_parser_normalized_userinfo_are_refused_before_route_or_connection() {
    let listener = CountingListener::start();
    let proxy = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    let proxied_client = HttpClient::new(
        "WsMalformedUrlProxy/1.0",
        &NetworkSettings {
            proxy: Some(format!("http://{}", proxy.addr)),
            ..Default::default()
        },
    )
    .unwrap();
    let invalid_route_client = HttpClient::new(
        "WsMalformedUrlInvalidRoute/1.0",
        &NetworkSettings {
            proxy: Some("not a proxy url".to_owned()),
            ..Default::default()
        },
    )
    .unwrap();
    let cap = cap_for(listener.addr);

    let malformed: Vec<(String, bool)> = vec![
        // Missing `//` after scheme with `://` later in path so a raw `split_once("://")` misses userinfo.
        (
            "https:user:pass@example.test/events://placeholder".into(),
            false,
        ),
        ("wss:user@host//x".into(), false),
        ("wss:user:pass@example.test/ws://placeholder".into(), false),
        ("wss:/user:pass@example.test/ws://placeholder".into(), false),
        (
            "wss:\\\\user:pass@example.test/ws://placeholder".into(),
            false,
        ),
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
        ("WSS:user:pass@example.test/ws://placeholder".into(), false),
        (
            "HTTPS:user:pass@example.test/events://placeholder".into(),
            false,
        ),
        // Scheme not followed directly by `//` (with or without `://` later in path).
        ("wss:example.test/ws".into(), false),
        ("wss:/example.test/ws".into(), false),
        ("wss:/example.test/ws://placeholder".into(), false),
        ("wss:\\\\example.test/ws://placeholder".into(), false),
        ("https:example.test/events".into(), false),
        ("https:/example.test/events".into(), false),
        ("https:/example.test/events://placeholder".into(), false),
        ("https:\\\\example.test/events://placeholder".into(), false),
        // Targeting the counting loopback listener directly (with and without loopback capability).
        (
            format!("wss:user:pass@{}/ws://placeholder", listener.addr),
            false,
        ),
        (
            format!("https:user:pass@{}/events://placeholder", listener.addr),
            false,
        ),
        (format!("wss:{}/ws://placeholder", listener.addr), false),
        (
            format!("https:{}/events://placeholder", listener.addr),
            false,
        ),
        (
            format!("ws:user:pass@{}/ws://placeholder", listener.addr),
            true,
        ),
        (format!("ws:{}/ws://placeholder", listener.addr), true),
        (
            format!("http:user:pass@{}/events://placeholder", listener.addr),
            true,
        ),
        (format!("http:{}/events://placeholder", listener.addr), true),
    ];

    for (url, with_cap) in &malformed {
        for (client_label, client) in [
            ("counting-proxy", &proxied_client),
            ("invalid-route", &invalid_route_client),
        ] {
            let make_opts = || {
                let opts = WebSocketOptions::new(url);
                if *with_cap {
                    opts.loopback(cap.clone())
                } else {
                    opts
                }
            };

            let upgrade_err = block_on(client.upgrade_websocket(make_opts()))
                .err()
                .unwrap_or_else(|| {
                    panic!("upgrade_websocket ({client_label}) must refuse malformed URL {url:?}")
                });
            assert_eq!(
                upgrade_err,
                WebSocketError::InvalidUrl,
                "upgrade_websocket ({client_label}) unexpected error for {url:?}"
            );

            let connect_err = block_on(client.connect_websocket(make_opts()))
                .err()
                .unwrap_or_else(|| {
                    panic!("connect_websocket ({client_label}) must refuse malformed URL {url:?}")
                });
            assert_eq!(
                connect_err,
                WebSocketError::InvalidUrl,
                "connect_websocket ({client_label}) unexpected error for {url:?}"
            );
        }
    }

    assert_eq!(
        listener.tcp_accepts.load(Ordering::SeqCst),
        0,
        "malformed WebSocket URLs must be refused before opening any connection to listener"
    );
    assert_eq!(
        proxy.tcp_accepts.load(Ordering::SeqCst),
        0,
        "malformed WebSocket URLs must be refused before opening any connection to proxy"
    );
    assert_eq!(
        proxy.connect_hits.load(Ordering::SeqCst),
        0,
        "malformed WebSocket URLs must be refused before sending CONNECT to proxy"
    );
}

#[test]
fn url_length_limit_allows_8_kib_and_refuses_over_8_kib() {
    let server = WsServer::start(|req, stream| {
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(stream, key, &[], &[]);
    });
    let client = loopback_client();
    let cap = cap_for(server.addr);

    // Exact 8 KiB (8192 bytes) URL must pass validation and upgrade cleanly.
    let prefix = format!("ws://{}/", server.addr);
    let exact_8k = format!("{prefix}{}", "a".repeat(8 * 1024 - prefix.len()));
    assert_eq!(exact_8k.len(), 8 * 1024);
    let upgraded =
        block_on(client.upgrade_websocket(WebSocketOptions::new(exact_8k).loopback(cap.clone())))
            .expect("exact 8 KiB URL must be allowed");
    drop(upgraded);
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);

    // 8 KiB + 1 byte must be refused without touching the server.
    let over_8k_loopback = format!("{prefix}{}", "a".repeat(8 * 1024 + 1 - prefix.len()));
    assert_eq!(over_8k_loopback.len(), 8 * 1024 + 1);
    let err =
        block_on(client.upgrade_websocket(WebSocketOptions::new(over_8k_loopback).loopback(cap)))
            .err()
            .expect("URL over 8 KiB must be refused");
    assert_eq!(err, WebSocketError::UrlTooLong);
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);

    let wss_prefix = "wss://example.test/";
    let over_8k_wss = format!(
        "{wss_prefix}{}",
        "b".repeat(8 * 1024 + 1 - wss_prefix.len())
    );
    assert_eq!(over_8k_wss.len(), 8 * 1024 + 1);
    let err = block_on(client.upgrade_websocket(WebSocketOptions::new(over_8k_wss)))
        .err()
        .expect("wss URL over 8 KiB must be refused");
    assert_eq!(err, WebSocketError::UrlTooLong);
}

#[test]
fn loopback_capability_rejects_non_loopback_and_zero_port() {
    assert!(LoopbackCapability::new("192.0.2.1:8080".parse().unwrap()).is_none());
    assert!(LoopbackCapability::new("0.0.0.0:8080".parse().unwrap()).is_none());
    assert!(LoopbackCapability::new("127.0.0.1:0".parse().unwrap()).is_none());
    assert!(LoopbackCapability::new("[::1]:0".parse().unwrap()).is_none());

    let v4: SocketAddr = "127.0.0.1:18080".parse().unwrap();
    let v6: SocketAddr = "[::1]:18080".parse().unwrap();
    assert_eq!(LoopbackCapability::new(v4).unwrap().addr(), v4);
    assert_eq!(LoopbackCapability::new(v6).unwrap().addr(), v6);
}

#[test]
fn loopback_capability_allows_only_exact_address_and_port() {
    let server_a = WsServer::start(|req, stream| {
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(stream, key, &[], &[]);
    });
    let server_b = WsServer::start(|req, stream| {
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(stream, key, &[], &[]);
    });

    let client = loopback_client();
    let cap_a = cap_for(server_a.addr);

    // Exact match with `ws:` and `http:` succeeds.
    assert!(
        block_on(client.upgrade_websocket(
            WebSocketOptions::new(server_a.ws_url("/ws")).loopback(cap_a.clone())
        ))
        .is_ok()
    );
    assert!(
        block_on(client.upgrade_websocket(
            WebSocketOptions::new(server_a.http_url("/http-ws")).loopback(cap_a.clone())
        ))
        .is_ok()
    );
    assert_eq!(server_a.hits.load(Ordering::SeqCst), 2);

    // Wrong port or different host/IP must be refused and never touch server B.
    let port_a = server_a.addr.port();
    for bad_url in [
        server_b.ws_url("/wrong-port"),
        server_b.http_url("/wrong-port"),
        format!("ws://localhost:{port_a}/hostname"),
        format!("http://localhost:{port_a}/hostname"),
        format!("ws://[::1]:{port_a}/v6"),
        format!("ws://127.0.0.2:{port_a}/other-loopback"),
        format!("ws://example.test:{port_a}/remote"),
    ] {
        let err = block_on(
            client.upgrade_websocket(WebSocketOptions::new(&bad_url).loopback(cap_a.clone())),
        )
        .err()
        .unwrap_or_else(|| panic!("expected refusal for {bad_url:?}"));
        assert_eq!(
            err,
            WebSocketError::DisallowedScheme,
            "unexpected error for {bad_url:?}"
        );
    }
    assert_eq!(
        server_b.hits.load(Ordering::SeqCst),
        0,
        "wrong-port server must never be contacted"
    );

    // URL rules (credentials, fragment, control chars) still apply with a matching capability.
    for bad_url in [
        format!("ws://user:pass@{}/creds", server_a.addr),
        format!("ws://{}/frag#section", server_a.addr),
        format!("ws://{}/ctrl\r\n", server_a.addr),
    ] {
        let err = block_on(
            client.upgrade_websocket(WebSocketOptions::new(&bad_url).loopback(cap_a.clone())),
        )
        .err()
        .unwrap_or_else(|| panic!("expected URL refusal for {bad_url:?}"));
        assert_eq!(
            err,
            WebSocketError::InvalidUrl,
            "unexpected error for {bad_url:?}"
        );
    }
    assert_eq!(server_a.hits.load(Ordering::SeqCst), 2);
}

#[test]
fn headers_allow_authorization_custom_headers_and_subprotocols_up_to_16_kib() {
    let seen = Arc::new(Mutex::new(Vec::<ParsedRequest>::new()));
    let seen_server = Arc::clone(&seen);
    let server = WsServer::start(move |req, stream| {
        let key = req.header("sec-websocket-key").unwrap().to_owned();
        seen_server.lock().unwrap().push(req);
        write_101_response(stream, &key, &[("Sec-WebSocket-Protocol", "chat.v2")], &[]);
    });

    let client = loopback_client();
    let cap = cap_for(server.addr);

    let upgraded1 = block_on(
        client.upgrade_websocket(
            WebSocketOptions::new(server.ws_url("/chat?room=42"))
                .loopback(cap.clone())
                .authorization("Bearer token-123")
                .header("X-App-Client", "notes")
                .header("X-Custom-Extra", "hello")
                .subprotocol("chat.v1")
                .subprotocol("chat.v2"),
        ),
    )
    .expect("valid authorization, custom headers, and subprotocols must succeed");
    assert_eq!(upgraded1.subprotocol(), Some("chat.v2"));
    drop(upgraded1);

    // Second connection with large (~15 KiB) combined headers within 16 KiB limit.
    let big_value = "v".repeat(7 * 1024);
    let upgraded2 = block_on(
        client.upgrade_websocket(
            WebSocketOptions::new(server.ws_url("/large-ok"))
                .loopback(cap)
                .authorization("Bearer token-456")
                .header("X-Pad-One", big_value.clone())
                .header("X-Pad-Two", big_value)
                .subprotocol("chat.v2"),
        ),
    )
    .expect("headers within 16 KiB total must be allowed");
    assert_eq!(upgraded2.subprotocol(), Some("chat.v2"));
    drop(upgraded2);

    let reqs = seen.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    let first = &reqs[0];
    assert_eq!(first.method, "GET");
    assert_eq!(first.target, "/chat?room=42");
    assert_eq!(first.version, "HTTP/1.1");
    assert_eq!(first.header("user-agent"), Some("WsUpgradeTest/1.0"));
    assert_eq!(first.header("authorization"), Some("Bearer token-123"));
    assert_eq!(first.header("x-app-client"), Some("notes"));
    assert_eq!(first.header("x-custom-extra"), Some("hello"));
    assert_eq!(first.header("sec-websocket-version"), Some("13"));
    assert!(
        first
            .header("upgrade")
            .is_some_and(|v| v.eq_ignore_ascii_case("websocket")),
        "missing Upgrade: websocket header: {first:?}"
    );
    assert!(
        first.header("connection").is_some_and(|v| {
            v.split(',')
                .any(|tok| tok.trim().eq_ignore_ascii_case("upgrade"))
        }),
        "missing Connection: upgrade header: {first:?}"
    );
    let offered_protocols: Vec<String> = first
        .headers_named("sec-websocket-protocol")
        .into_iter()
        .flat_map(|v| v.split(',').map(|p| p.trim().to_owned()))
        .collect();
    assert_eq!(offered_protocols, vec!["chat.v1", "chat.v2"]);

    let key1 = first.header("sec-websocket-key").expect("missing key 1");
    let key2 = reqs[1].header("sec-websocket-key").expect("missing key 2");
    assert_eq!(key1.len(), 24, "Sec-WebSocket-Key must be 24-char base64");
    assert_eq!(key2.len(), 24, "Sec-WebSocket-Key must be 24-char base64");
    assert_ne!(key1, key2, "each upgrade attempt must generate a fresh key");
}

#[test]
fn headers_over_16_kib_are_refused() {
    let server = WsServer::start(|req, stream| {
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(stream, key, &[], &[]);
    });
    let client = loopback_client();
    let cap = cap_for(server.addr);

    // Single header exceeding 16 KiB.
    let err = block_on(
        client.upgrade_websocket(
            WebSocketOptions::new(server.ws_url("/too-big-single"))
                .loopback(cap.clone())
                .header("X-Huge", "x".repeat(16 * 1024 + 1)),
        ),
    )
    .err()
    .expect("single header over 16 KiB must be refused");
    assert_eq!(err, WebSocketError::HeadersTooLarge);

    // Combined Authorization + custom headers + subprotocols exceeding 16 KiB.
    let err = block_on(
        client.upgrade_websocket(
            WebSocketOptions::new(server.ws_url("/too-big-combined"))
                .loopback(cap)
                .authorization(format!("Bearer {}", "a".repeat(6 * 1024)))
                .header("X-Part-A", "b".repeat(6 * 1024))
                .header("X-Part-B", "c".repeat(4 * 1024))
                .subprotocol("p".repeat(1024)),
        ),
    )
    .err()
    .expect("combined headers + subprotocols over 16 KiB must be refused");
    assert_eq!(err, WebSocketError::HeadersTooLarge);
    assert_eq!(
        server.hits.load(Ordering::SeqCst),
        0,
        "over-limit headers must be rejected before connecting"
    );
}

#[test]
fn forbidden_and_invalid_headers_are_refused() {
    let server = WsServer::start(|req, stream| {
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(stream, key, &[], &[]);
    });
    let client = loopback_client();
    let cap = cap_for(server.addr);

    let forbidden = [
        ("Host", "evil.example"),
        ("host", "evil.example"),
        ("Cookie", "session=abc"),
        ("cookie", "session=abc"),
        ("Cookie2", "$Version=1"),
        ("Proxy-Authorization", "Basic dXNlcjpwYXNz"),
        ("proxy-authorization", "Basic dXNlcjpwYXNz"),
        // Hop-by-hop headers (RFC 9110 §7.6.1)
        ("Connection", "keep-alive"),
        ("Keep-Alive", "timeout=5"),
        ("Proxy-Authenticate", "Basic"),
        ("Proxy-Connection", "keep-alive"),
        ("TE", "trailers"),
        ("Trailer", "Expires"),
        ("Transfer-Encoding", "chunked"),
        ("Upgrade", "websocket"),
        // WebSocket handshake headers (RFC 6455)
        ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ=="),
        ("Sec-WebSocket-Version", "13"),
        ("Sec-WebSocket-Extensions", "permessage-deflate"),
        ("Sec-WebSocket-Accept", "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="),
        ("Sec-WebSocket-Protocol", "chat.v1"),
        // Malformed / control chars
        ("X-Bad\r\nName", "val"),
        ("X-Bad-Val", "line1\r\nX-Injected: 1"),
        ("", "empty-name"),
    ];

    for (name, value) in forbidden {
        let err = block_on(
            client.upgrade_websocket(
                WebSocketOptions::new(server.ws_url("/ws"))
                    .loopback(cap.clone())
                    .header(name, value),
            ),
        )
        .err()
        .unwrap_or_else(|| panic!("expected refusal for header {name:?}: {value:?}"));
        assert_eq!(
            err,
            WebSocketError::DisallowedHeader,
            "unexpected error for header {name:?}"
        );
    }

    assert_eq!(
        server.hits.load(Ordering::SeqCst),
        0,
        "forbidden headers must be refused before opening any socket"
    );
}

#[test]
fn loopback_http1_upgrade_preserves_first_frame_sent_with_101() {
    let first_frame = encode_server_text_frame(b"first-frame-with-101");
    let frame_server = first_frame.clone();
    let server = WsServer::start(move |req, stream| {
        let key = req.header("sec-websocket-key").unwrap();
        let accept = ws_accept_key(key);
        // Send mixed-case Upgrade, multi-token Connection, selected subprotocol,
        // AND the first WebSocket frame in ONE single TCP write.
        let mut payload = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: WebSocket\r\nConnection: keep-alive, Upgrade\r\nSec-WebSocket-Accept: {accept}\r\nSec-WebSocket-Protocol: chat.v2\r\n\r\n"
        )
        .into_bytes();
        payload.extend_from_slice(&frame_server);
        let _ = stream.write_all(&payload);
        let _ = stream.flush();
    });

    let client = loopback_client();
    let mut upgraded = block_on(
        client.upgrade_websocket(
            WebSocketOptions::new(server.ws_url("/coalesced"))
                .loopback(cap_for(server.addr))
                .subprotocol("chat.v1")
                .subprotocol("chat.v2"),
        ),
    )
    .expect("HTTP/1.1 101 upgrade with coalesced frame must succeed");
    assert_eq!(upgraded.subprotocol(), Some("chat.v2"));

    let received = block_on(read_exact_upgraded(&mut upgraded, first_frame.len()))
        .expect("first frame bytes sent with 101 must not be lost");
    assert_eq!(received, first_frame);
}

#[test]
fn upgrade_refuses_bad_status_codes() {
    let server = WsServer::start(|req, stream| match req.target.as_str() {
        "/200" => write_http_response(stream, "200 OK", &[], b"not-ws"),
        "/401" => write_http_response(stream, "401 Unauthorized", &[], b""),
        "/404" => write_http_response(stream, "404 Not Found", &[], b""),
        "/426" => write_http_response(stream, "426 Upgrade Required", &[], b""),
        "/500" => write_http_response(stream, "500 Internal Server Error", &[], b""),
        _ => write_http_response(stream, "400 Bad Request", &[], b""),
    });
    let client = loopback_client();
    let cap = cap_for(server.addr);

    for (path, expected_code) in [
        ("/200", 200),
        ("/401", 401),
        ("/404", 404),
        ("/426", 426),
        ("/500", 500),
    ] {
        let err =
            block_on(client.upgrade_websocket(
                WebSocketOptions::new(server.ws_url(path)).loopback(cap.clone()),
            ))
            .err()
            .unwrap_or_else(|| panic!("status {expected_code} must be refused"));
        assert_eq!(err, WebSocketError::BadStatus(expected_code));
    }
}

#[test]
fn upgrade_refuses_redirects_and_never_follows() {
    let target = WsServer::start(|req, stream| {
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(stream, key, &[], &[]);
    });
    let target_ws = target.ws_url("/final");
    let target_http = target.http_url("/final");

    let redirector = WsServer::start(move |req, stream| match req.target.as_str() {
        "/301" => write_http_response(
            stream,
            "301 Moved Permanently",
            &[("Location", target_ws.as_str())],
            b"",
        ),
        "/302" => write_http_response(
            stream,
            "302 Found",
            &[("Location", target_http.as_str())],
            b"",
        ),
        "/307" => write_http_response(
            stream,
            "307 Temporary Redirect",
            &[("Location", "/relative-target")],
            b"",
        ),
        "/308" => write_http_response(
            stream,
            "308 Permanent Redirect",
            &[("Location", target_ws.as_str())],
            b"",
        ),
        _ => write_http_response(stream, "200 OK", &[], b"unexpected-follow"),
    });

    let client = loopback_client();
    let cap = cap_for(redirector.addr);
    for (path, code) in [("/301", 301), ("/302", 302), ("/307", 307), ("/308", 308)] {
        let err = block_on(client.upgrade_websocket(
            WebSocketOptions::new(redirector.ws_url(path)).loopback(cap.clone()),
        ))
        .err()
        .unwrap_or_else(|| panic!("redirect {code} must be refused"));
        assert_eq!(err, WebSocketError::RedirectRefused(code));
    }
    assert_eq!(
        target.hits.load(Ordering::SeqCst),
        0,
        "redirect target must never be contacted"
    );
    assert_eq!(
        redirector.hits.load(Ordering::SeqCst),
        4,
        "relative redirect must not cause a second request to redirector"
    );
}

#[test]
fn upgrade_refuses_invalid_handshake_responses() {
    let server = WsServer::start(|req, stream| {
        let key = req.header("sec-websocket-key").unwrap();
        let accept = ws_accept_key(key);
        let raw = match req.target.as_str() {
            "/missing-accept" => {
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n"
                    .to_owned()
            }
            "/wrong-accept" => {
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: AAAAAAAAAAAAAAAAAAAAAAAAAAAA\r\n\r\n"
                    .to_owned()
            }
            "/dup-accept" => format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            ),
            "/missing-upgrade" => format!(
                "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            ),
            "/wrong-upgrade" => format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: h2c\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            ),
            "/extra-upgrade-token" => format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket, h2c\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            ),
            "/repeated-upgrade" => format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            ),
            "/repeated-upgrade-mixed" => format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nUpgrade: h2c\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            ),
            "/missing-connection" => format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            ),
            "/wrong-connection" => format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: keep-alive\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            ),
            "/unsolicited-extension" => format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\nSec-WebSocket-Extensions: permessage-deflate\r\n\r\n"
            ),
            "/unsolicited-subprotocol" => format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\nSec-WebSocket-Protocol: chat.v1\r\n\r\n"
            ),
            "/mismatched-subprotocol" => format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\nSec-WebSocket-Protocol: other.v1\r\n\r\n"
            ),
            "/duplicate-subprotocol" => format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\nSec-WebSocket-Protocol: chat.v1\r\nSec-WebSocket-Protocol: chat.v2\r\n\r\n"
            ),
            _ => unreachable!("unexpected test path {}", req.target),
        };
        let _ = stream.write_all(raw.as_bytes());
        let _ = stream.flush();
    });

    let client = loopback_client();
    let cap = cap_for(server.addr);

    for path in [
        "/missing-accept",
        "/wrong-accept",
        "/dup-accept",
        "/missing-upgrade",
        "/wrong-upgrade",
        "/extra-upgrade-token",
        "/repeated-upgrade",
        "/repeated-upgrade-mixed",
        "/missing-connection",
        "/wrong-connection",
        "/unsolicited-extension",
        "/unsolicited-subprotocol",
    ] {
        let err =
            block_on(client.upgrade_websocket(
                WebSocketOptions::new(server.ws_url(path)).loopback(cap.clone()),
            ))
            .err()
            .unwrap_or_else(|| panic!("handshake defect {path} must be refused"));
        assert_eq!(
            err,
            WebSocketError::InvalidHandshake,
            "unexpected error for {path}"
        );
    }

    for path in ["/mismatched-subprotocol", "/duplicate-subprotocol"] {
        let err = block_on(
            client.upgrade_websocket(
                WebSocketOptions::new(server.ws_url(path))
                    .loopback(cap.clone())
                    .subprotocol("chat.v1")
                    .subprotocol("chat.v2"),
            ),
        )
        .err()
        .unwrap_or_else(|| panic!("subprotocol defect {path} must be refused"));
        assert_eq!(
            err,
            WebSocketError::InvalidHandshake,
            "unexpected error for {path}"
        );
    }
}

#[test]
fn open_deadline_defaults_to_10_seconds_and_times_out_silent_server() {
    assert_eq!(
        WebSocketOptions::new("wss://example.test/ws").open_timeout(),
        Duration::from_secs(10),
        "default WebSocket open deadline must be 10 seconds"
    );

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let server = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let _ = read_http_request(&mut stream);
            // Hold the socket open without replying until the test ends.
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
        }
    });

    let client = loopback_client();
    let options = WebSocketOptions::new(format!("ws://{addr}/silent"))
        .loopback(cap_for(addr))
        .with_open_timeout_for_test(Duration::from_millis(200));

    let started = Instant::now();
    let err = block_on(client.upgrade_websocket(options))
        .err()
        .expect("silent server must time out at the open deadline");
    let elapsed = started.elapsed();

    let _ = release_tx.send(());
    server.join().unwrap();

    assert_eq!(err, WebSocketError::Timeout);
    assert!(
        elapsed >= Duration::from_millis(150) && elapsed < Duration::from_secs(2),
        "open deadline test should expire near 200 ms, elapsed={elapsed:?}"
    );
}

#[test]
fn dropping_upgrade_future_cancels_open_and_closes_socket() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (connected_tx, connected_rx) = mpsc::channel::<()>();
    let (closed_tx, closed_rx) = mpsc::channel::<bool>();

    let server = thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            let _ = closed_tx.send(false);
            return;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        if read_http_request(&mut stream).is_none() {
            let _ = closed_tx.send(false);
            return;
        }
        let _ = connected_tx.send(());

        let mut buf = [0u8; 64];
        let closed = loop {
            match stream.read(&mut buf) {
                Ok(0) => break true,
                Ok(_) => continue,
                Err(err)
                    if matches!(
                        err.kind(),
                        ErrorKind::ConnectionReset
                            | ErrorKind::ConnectionAborted
                            | ErrorKind::BrokenPipe
                            | ErrorKind::UnexpectedEof
                    ) =>
                {
                    break true;
                }
                Err(_) => break false,
            }
        };
        let _ = closed_tx.send(closed);
    });

    struct ThreadWaker(thread::Thread);
    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }

    let client = loopback_client();
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    {
        let mut fut = std::pin::pin!(client.upgrade_websocket(
            WebSocketOptions::new(format!("ws://{addr}/cancel")).loopback(cap_for(addr))
        ));
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match fut.as_mut().poll(&mut cx) {
                Poll::Ready(res) => {
                    panic!(
                        "upgrade completed unexpectedly before cancellation: {:?}",
                        res.err()
                    );
                }
                Poll::Pending => {}
            }
            if connected_rx.try_recv().is_ok() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for upgrade request to reach loopback server"
            );
            thread::park_timeout(Duration::from_millis(20));
        }
        // Dropping `fut` must cancel the upgrade and close the client socket.
    }

    let saw_close = closed_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("timed out waiting for server to observe socket close");
    assert!(
        saw_close,
        "dropping the upgrade future must close the underlying connection"
    );
    server.join().unwrap();
}

#[test]
fn plain_http_requests_through_same_client_are_unchanged() {
    let first_frame = encode_server_text_frame(b"ws-ok");
    let frame_server = first_frame.clone();
    let server = WsServer::start(move |req, stream| match req.target.as_str() {
        "/plain" => write_http_response(stream, "200 OK", &[], b"plain-http-body"),
        "/bounce" => write_http_response(stream, "302 Found", &[("Location", "/plain")], b""),
        "/ws" => {
            let key = req.header("sec-websocket-key").unwrap();
            write_101_response(stream, key, &[], &frame_server);
        }
        _ => write_http_response(stream, "404 Not Found", &[], b""),
    });

    let client = loopback_client();

    // 1. Plain HTTP GET before any WebSocket upgrade.
    let before =
        block_on(client.get(&server.http_url("/plain"), AsyncBody::empty(), true)).unwrap();
    assert_eq!(before.status(), StatusCode::OK);
    assert_eq!(
        block_on(read_limited(before, 1024)).unwrap(),
        b"plain-http-body"
    );

    // 2. WebSocket upgrade through the exact same client.
    let mut upgraded = block_on(client.upgrade_websocket(
        WebSocketOptions::new(server.ws_url("/ws")).loopback(cap_for(server.addr)),
    ))
    .expect("WebSocket upgrade must succeed on shared client");
    let got = block_on(read_exact_upgraded(&mut upgraded, first_frame.len())).unwrap();
    assert_eq!(got, first_frame);
    drop(upgraded);

    // 3. Plain HTTP GET with redirects STILL follows redirects after the WebSocket profile ran.
    let after =
        block_on(client.get(&server.http_url("/bounce"), AsyncBody::empty(), true)).unwrap();
    assert_eq!(after.status(), StatusCode::OK);
    assert_eq!(
        block_on(read_limited(after, 1024)).unwrap(),
        b"plain-http-body"
    );
}

#[test]
fn unavailable_client_refuses_websocket_upgrade() {
    let client = HttpClient::unavailable();
    let err = block_on(client.upgrade_websocket(WebSocketOptions::new("wss://example.test/ws")))
        .err()
        .expect("unavailable client must refuse WebSocket upgrade");
    assert_eq!(err, WebSocketError::Unavailable);
}

#[test]
fn loopback_capability_bypasses_configured_http_and_socks_proxies() {
    let first_frame = encode_server_text_frame(b"direct-loopback-only");
    let frame_server = first_frame.clone();
    let server = WsServer::start(move |req, stream| {
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(stream, key, &[], &frame_server);
    });
    let cap = cap_for(server.addr);

    // 1. With an HTTP proxy configured, loopback capability connects directly and proxy receives nothing.
    let http_proxy = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    let http_proxied_client = HttpClient::new(
        "WsLoopbackHttpProxyTest/1.0",
        &NetworkSettings {
            proxy: Some(format!("http://{}", http_proxy.addr)),
            ..Default::default()
        },
    )
    .unwrap();
    let mut upgraded = block_on(http_proxied_client.upgrade_websocket(
        WebSocketOptions::new(server.ws_url("/direct-over-http-proxy")).loopback(cap.clone()),
    ))
    .expect("loopback capability must bypass configured HTTP proxy");
    let got = block_on(read_exact_upgraded(&mut upgraded, first_frame.len())).unwrap();
    assert_eq!(got, first_frame);
    drop(upgraded);
    assert_eq!(
        http_proxy.tcp_accepts.load(Ordering::SeqCst),
        0,
        "HTTP proxy must receive no TCP connection for a loopback capability upgrade"
    );
    assert_eq!(
        http_proxy.connect_hits.load(Ordering::SeqCst),
        0,
        "HTTP proxy must receive no request for a loopback capability upgrade"
    );
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);

    // 2. With a SOCKS5 proxy configured, loopback capability connects directly and proxy receives nothing.
    let socks_proxy = Socks5Proxy::start_refusing();
    let socks_proxied_client = HttpClient::new(
        "WsLoopbackSocksProxyTest/1.0",
        &NetworkSettings {
            proxy: Some(format!("socks5://{}", socks_proxy.addr)),
            ..Default::default()
        },
    )
    .unwrap();
    let mut upgraded = block_on(socks_proxied_client.upgrade_websocket(
        WebSocketOptions::new(server.ws_url("/direct-over-socks-proxy")).loopback(cap),
    ))
    .expect("loopback capability must bypass configured SOCKS5 proxy");
    let got = block_on(read_exact_upgraded(&mut upgraded, first_frame.len())).unwrap();
    assert_eq!(got, first_frame);
    drop(upgraded);
    assert_eq!(
        socks_proxy.tcp_accepts.load(Ordering::SeqCst),
        0,
        "SOCKS5 proxy must receive no TCP connection for a loopback capability upgrade"
    );
    assert_eq!(
        socks_proxy.connect_hits.load(Ordering::SeqCst),
        0,
        "SOCKS5 proxy must receive no request for a loopback capability upgrade"
    );
    assert_eq!(server.hits.load(Ordering::SeqCst), 2);
}

#[test]
fn upgraded_stream_keeps_reading_after_reconfigure_to_refusing_proxy() {
    let frame_before = encode_server_text_frame(b"before-reconfigure");
    let frame_after = encode_server_text_frame(b"after-reconfigure");
    let frame_before_srv = frame_before.clone();
    let frame_after_srv = frame_after.clone();
    let (send_second_tx, send_second_rx) = mpsc::channel::<()>();
    let send_second_rx = Arc::new(Mutex::new(send_second_rx));

    let server = WsServer::start(move |req, stream| {
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(stream, key, &[], &frame_before_srv);
        if send_second_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .is_ok()
        {
            let _ = stream.write_all(&frame_after_srv);
            let _ = stream.flush();
        }
    });

    let client = loopback_client();
    let mut upgraded = block_on(client.upgrade_websocket(
        WebSocketOptions::new(server.ws_url("/keep-route")).loopback(cap_for(server.addr)),
    ))
    .expect("initial upgrade must succeed");

    let got_before = block_on(read_exact_upgraded(&mut upgraded, frame_before.len()))
        .expect("first frame must arrive before reconfigure");
    assert_eq!(got_before, frame_before);

    // Reconfigure the client to a proxy that refuses every new connection.
    let refusing_proxy = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    client.reconfigure(&NetworkSettings {
        proxy: Some(format!("http://{}", refusing_proxy.addr)),
        ..Default::default()
    });

    // Confirm a new non-loopback open actually hits the refusing proxy.
    let unused = TcpListener::bind("127.0.0.1:0").unwrap();
    let other_addr = unused.local_addr().unwrap();
    drop(unused);
    let err = block_on(client.upgrade_websocket(WebSocketOptions::new(format!(
        "wss://{other_addr}/blocked-after-reconfigure"
    ))))
    .err()
    .expect("new non-loopback open after reconfigure must be refused by proxy");
    assert_eq!(err, WebSocketError::Proxy);
    assert!(refusing_proxy.connect_hits.load(Ordering::SeqCst) >= 1);

    // The already-open upgraded stream must keep reading on its existing route.
    send_second_tx.send(()).unwrap();
    let got_after = block_on(read_exact_upgraded(&mut upgraded, frame_after.len()))
        .expect("already-upgraded stream must keep reading after client proxy reconfigure");
    assert_eq!(got_after, frame_after);
}
