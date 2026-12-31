//! A managed proxy (`ProxyUrl`) ignores every proxy exception from both
//! `network.no_proxy` and `NO_PROXY` / `no_proxy`, across HTTP, SSE, and WebSocket.
//!
//! Mutates `NO_PROXY` and `no_proxy`, so this test runs alone in its own binary.

#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;
#[path = "support/websocket_tls.rs"]
#[allow(dead_code)]
mod tls_support;

use std::sync::atomic::Ordering;
use support::{ConnectProxy, block_on, write_101_response, write_http_response};
use tls_support::TlsWsServer;
use yard_http::{
    EventStreamError, EventStreamOptions, HttpClient, NetworkSettings, WebSocketError,
    WebSocketOptions,
    http_client::{AsyncBody, HttpClient as _},
};

fn set_wildcard_no_proxy_env() {
    // SAFETY: this file holds one test, and it has started no thread yet.
    unsafe {
        for var in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ] {
            std::env::remove_var(var);
        }
        std::env::set_var("NO_PROXY", "*");
        std::env::set_var("no_proxy", "*");
    }
}

#[test]
fn managed_proxy_ignores_setting_and_env_no_proxy_for_http_sse_and_websocket() {
    set_wildcard_no_proxy_env();

    let origin = TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], |req, stream| {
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
    let proxy = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    let proxy_url = format!("http://{}", proxy.addr);

    let settings = NetworkSettings {
        proxy: Some(proxy_url.clone()),
        no_proxy: Some("*".to_owned()),
    };
    let client = HttpClient::new_with_managed_proxy("ManagedNoProxy/1.0", &settings, true).unwrap();

    // 1. Initial managed configuration: HTTP, SSE, and WebSocket all hit the refusing proxy.
    let http_err = block_on(client.get(&origin.https_url("/http1"), AsyncBody::empty(), true));
    assert!(http_err.is_err());
    let sse_err =
        block_on(client.open_event_stream(EventStreamOptions::new(origin.https_url("/s1"))))
            .expect_err("managed proxy must ignore NO_PROXY=* and network.no_proxy=* for SSE");
    assert_eq!(sse_err, EventStreamError::Proxy);
    let ws_err = block_on(client.upgrade_websocket(WebSocketOptions::new(origin.wss_url("/w1"))))
        .err()
        .expect("managed proxy must ignore NO_PROXY=* and network.no_proxy=* for WebSocket");
    assert_eq!(ws_err, WebSocketError::Proxy);
    assert_eq!(origin.tcp_accepts.load(Ordering::SeqCst), 0);
    assert!(proxy.connect_hits.load(Ordering::SeqCst) >= 3);

    // 2. Reconfiguring while still managed keeps ignoring both sources.
    let proxy_before = proxy.connect_hits.load(Ordering::SeqCst);
    client.reconfigure_with_managed_proxy(
        &NetworkSettings {
            proxy: Some(proxy_url.clone()),
            no_proxy: Some("127.0.0.1".to_owned()),
        },
        true,
    );
    assert!(block_on(client.get(&origin.https_url("/http2"), AsyncBody::empty(), true)).is_err());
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
    assert_eq!(origin.tcp_accepts.load(Ordering::SeqCst), 0);
    assert!(proxy.connect_hits.load(Ordering::SeqCst) >= proxy_before + 3);

    // 3. Reconfiguring the same settings as unmanaged applies the exceptions again.
    let proxy_before = proxy.tcp_accepts.load(Ordering::SeqCst);
    client.reconfigure_with_managed_proxy(
        &NetworkSettings {
            proxy: Some(proxy_url),
            no_proxy: Some("127.0.0.1".to_owned()),
        },
        false,
    );
    assert!(block_on(client.get(&origin.https_url("/http3"), AsyncBody::empty(), true)).is_err());
    assert_eq!(
        block_on(client.open_event_stream(EventStreamOptions::new(origin.https_url("/s3"))))
            .err()
            .unwrap(),
        EventStreamError::Tls
    );
    assert_eq!(
        block_on(client.upgrade_websocket(WebSocketOptions::new(origin.wss_url("/w3"))))
            .err()
            .unwrap(),
        WebSocketError::Tls
    );
    assert_eq!(proxy.tcp_accepts.load(Ordering::SeqCst), proxy_before);
    assert!(origin.tcp_accepts.load(Ordering::SeqCst) >= 3);
}
