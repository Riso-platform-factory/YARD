//! Proxy exception rules (`network.no_proxy`) for SSE and WebSocket streams:
//! - loopback is not an exception by itself;
//! - excepted hosts bypass the configured proxy and reach the origin directly;
//! - `reconfigure` applies changed exceptions to subsequent stream opens;
//! - invalid `network.proxy` fails closed even for excepted hosts;
//! - excepted hosts skip SOCKS proxy DNS lookups.

#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;
#[path = "support/websocket_tls.rs"]
#[allow(dead_code)]
mod tls_support;

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use support::{ConnectProxy, WsServer, block_on, write_101_response, write_http_response};
use tls_support::TlsWsServer;
use yard_http::{
    EventStreamError, EventStreamOptions, HttpClient, LoopbackCapability, NetworkSettings,
    WebSocketError, WebSocketOptions,
};

fn tls_origin() -> TlsWsServer {
    TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], |req, stream| {
        if let Some(key) = req.header("sec-websocket-key") {
            write_101_response(stream, key, &[], &[]);
        } else {
            write_http_response(
                stream,
                "200 OK",
                &[("Content-Type", "text/event-stream")],
                b"data: ok\n\n",
            );
        }
    })
}

fn client_with(proxy: &str, no_proxy: Option<&str>) -> HttpClient {
    HttpClient::new(
        "StreamProxyExceptions/1.0",
        &NetworkSettings {
            proxy: Some(proxy.to_owned()),
            no_proxy: no_proxy.map(str::to_owned),
        },
    )
    .unwrap()
}

#[test]
fn sse_and_websocket_honor_network_no_proxy_and_fail_closed() {
    let origin = tls_origin();
    let proxy = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    let proxy_url = format!("http://{}", proxy.addr);

    // Loopback is not an exception by itself.
    let client = client_with(&proxy_url, None);
    let sse_err =
        block_on(client.open_event_stream(EventStreamOptions::new(origin.https_url("/s1"))))
            .expect_err("SSE with refusing proxy and no exceptions must fail");
    assert_eq!(sse_err, EventStreamError::Proxy);
    let ws_err = block_on(client.upgrade_websocket(WebSocketOptions::new(origin.wss_url("/w1"))))
        .err()
        .expect("WebSocket with refusing proxy and no exceptions must fail");
    assert_eq!(ws_err, WebSocketError::Proxy);
    assert_eq!(origin.tcp_accepts.load(Ordering::SeqCst), 0);
    assert!(proxy.connect_hits.load(Ordering::SeqCst) >= 2);

    // Each matching form bypasses the proxy and reaches the untrusted TLS origin (`Tls`).
    for no_proxy in ["127.0.0.1", "127.0.0.0/8", "*"] {
        let proxy_before = proxy.tcp_accepts.load(Ordering::SeqCst);
        let origin_before = origin.tcp_accepts.load(Ordering::SeqCst);
        client.reconfigure(&NetworkSettings {
            proxy: Some(proxy_url.clone()),
            no_proxy: Some(no_proxy.to_owned()),
        });
        let sse_err =
            block_on(client.open_event_stream(EventStreamOptions::new(origin.https_url("/s"))))
                .expect_err("direct untrusted TLS SSE must fail TLS");
        assert_eq!(sse_err, EventStreamError::Tls, "no_proxy={no_proxy:?}");
        let ws_err =
            block_on(client.upgrade_websocket(WebSocketOptions::new(origin.wss_url("/w"))))
                .err()
                .expect("direct untrusted TLS WebSocket must fail TLS");
        assert_eq!(ws_err, WebSocketError::Tls, "no_proxy={no_proxy:?}");
        assert_eq!(proxy.tcp_accepts.load(Ordering::SeqCst), proxy_before);
        assert!(origin.tcp_accepts.load(Ordering::SeqCst) >= origin_before + 2);
    }

    // Removing the exception routes both streams through the proxy again.
    let origin_before = origin.tcp_accepts.load(Ordering::SeqCst);
    let proxy_before = proxy.connect_hits.load(Ordering::SeqCst);
    client.reconfigure(&NetworkSettings {
        proxy: Some(proxy_url),
        no_proxy: None,
    });
    assert_eq!(
        block_on(client.open_event_stream(EventStreamOptions::new(origin.https_url("/s2"))))
            .err()
            .unwrap(),
        EventStreamError::Proxy
    );
    assert_eq!(
        block_on(client.upgrade_websocket(WebSocketOptions::new(origin.wss_url("/w2"))))
            .err()
            .unwrap(),
        WebSocketError::Proxy
    );
    assert_eq!(origin.tcp_accepts.load(Ordering::SeqCst), origin_before);
    assert!(proxy.connect_hits.load(Ordering::SeqCst) >= proxy_before + 2);

    // Invalid `network.proxy` fails closed even when `no_proxy` is `*` or names the host.
    let origin_before = origin.tcp_accepts.load(Ordering::SeqCst);
    for no_proxy in ["*", "127.0.0.1"] {
        client.reconfigure(&NetworkSettings {
            proxy: Some("not a url".to_owned()),
            no_proxy: Some(no_proxy.to_owned()),
        });
        assert_eq!(
            block_on(client.open_event_stream(EventStreamOptions::new(origin.https_url("/s3"))))
                .expect_err("invalid network.proxy must refuse SSE without loopback capability"),
            EventStreamError::Proxy,
            "no_proxy={no_proxy:?}"
        );
        assert_eq!(
            block_on(client.upgrade_websocket(WebSocketOptions::new(origin.wss_url("/w3"))))
                .err()
                .expect("invalid network.proxy must refuse WebSocket without loopback capability"),
            WebSocketError::Proxy,
            "no_proxy={no_proxy:?}"
        );
    }
    assert_eq!(origin.tcp_accepts.load(Ordering::SeqCst), origin_before);

    // With the loopback capability, both streams connect directly even when `network.proxy` is invalid.
    let plain = WsServer::start(|req, stream| {
        if let Some(key) = req.header("sec-websocket-key") {
            write_101_response(stream, key, &[], &[]);
        } else {
            write_http_response(
                stream,
                "200 OK",
                &[("Content-Type", "text/event-stream")],
                b"data: ok\n\n",
            );
        }
    });
    let cap = LoopbackCapability::new(plain.addr).unwrap();
    client.reconfigure(&NetworkSettings {
        proxy: Some("not a url".to_owned()),
        no_proxy: None,
    });
    let sse = block_on(client.open_event_stream(
        EventStreamOptions::new(plain.http_url("/s-cap")).loopback(cap.clone()),
    ))
    .expect("SSE with loopback capability must connect directly despite invalid network.proxy");
    drop(sse);
    let ws = block_on(
        client.upgrade_websocket(WebSocketOptions::new(plain.ws_url("/w-cap")).loopback(cap)),
    )
    .expect(
        "WebSocket with loopback capability must connect directly despite invalid network.proxy",
    );
    drop(ws);
    assert!(plain.hits.load(Ordering::SeqCst) >= 2);
}

#[test]
fn sse_and_websocket_skip_socks_dns_lookup_for_excepted_host() {
    let origin = tls_origin();
    let lookups = Arc::new(AtomicUsize::new(0));
    let lookups_hook = Arc::clone(&lookups);
    let client = client_with("socks5://no-such-host.invalid:1080", Some("127.0.0.1"))
        .with_socks_lookup_for_test(Arc::new(move |_, _| {
            lookups_hook.fetch_add(1, Ordering::SeqCst);
            Err(io::Error::new(io::ErrorKind::NotFound, "no such host"))
        }));

    let sse_direct = block_on(
        client.open_event_stream(EventStreamOptions::new(origin.https_url("/sse-direct"))),
    )
    .expect_err("direct untrusted TLS SSE must fail TLS");
    assert_eq!(sse_direct, EventStreamError::Tls);
    let ws_direct =
        block_on(client.upgrade_websocket(WebSocketOptions::new(origin.wss_url("/ws-direct"))))
            .err()
            .expect("direct untrusted TLS WebSocket must fail TLS");
    assert_eq!(ws_direct, WebSocketError::Tls);
    assert_eq!(
        lookups.load(Ordering::SeqCst),
        0,
        "excepted hosts must not resolve SOCKS proxy host name"
    );
    assert!(origin.tcp_accepts.load(Ordering::SeqCst) >= 2);

    let sse_proxied = block_on(client.open_event_stream(EventStreamOptions::new(
        "https://non-excepted.invalid/events",
    )))
    .expect_err("non-excepted SSE must fail on unresolvable SOCKS proxy");
    assert_eq!(sse_proxied, EventStreamError::Proxy);
    let after_sse = lookups.load(Ordering::SeqCst);
    assert!(after_sse >= 1, "non-excepted SSE must look up SOCKS host");

    let ws_proxied =
        block_on(client.upgrade_websocket(WebSocketOptions::new("wss://non-excepted.invalid/ws")))
            .err()
            .expect("non-excepted WebSocket must fail on unresolvable SOCKS proxy");
    assert_eq!(ws_proxied, WebSocketError::Proxy);
    assert!(
        lookups.load(Ordering::SeqCst) > after_sse,
        "non-excepted WebSocket must look up SOCKS host"
    );
}
