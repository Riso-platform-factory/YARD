//! `NO_PROXY` in the environment is treated by `upgrade_websocket` exactly as the
//! ordinary `HttpClient` treats it for the same `NetworkSettings`:
//! - explicit unmanaged `network.proxy` honors `NO_PROXY` for both;
//! - automatic mode (`network.proxy = None`) honors `NO_PROXY` for both HTTP and SOCKS
//!   environment proxies, and routes through them when `NO_PROXY` does not exclude the host.
//!
//! Mutates proxy environment variables, so this test runs alone in its own binary.

#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;
#[path = "support/websocket_tls.rs"]
#[allow(dead_code)]
mod tls_support;

use std::sync::atomic::Ordering;
use support::{ConnectProxy, Socks5Proxy, block_on, write_101_response};
use tls_support::TlsWsServer;
use yard_http::{
    HttpClient, NetworkSettings, WebSocketError, WebSocketOptions,
    http_client::{AsyncBody, HttpClient as _},
};

fn clear_proxy_env() {
    // SAFETY: this file holds one test; called only when no request is in flight.
    unsafe {
        for var in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "NO_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
            "no_proxy",
        ] {
            std::env::remove_var(var);
        }
    }
}

#[test]
fn no_proxy_matches_ordinary_http_client_for_same_settings() {
    clear_proxy_env();

    let origin = TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], |req, stream| {
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(stream, key, &[], &[]);
    });

    // 1. Explicit unmanaged `network.proxy` with `NO_PROXY=127.0.0.1,localhost`:
    //    BOTH ordinary `HttpClient` and `upgrade_websocket` honor `NO_PROXY` and reach origin directly.
    let explicit_proxy = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    // SAFETY: single test in this binary; no request is in flight.
    unsafe {
        std::env::set_var("NO_PROXY", "127.0.0.1,localhost");
        std::env::set_var("no_proxy", "127.0.0.1,localhost");
    }
    let explicit_settings = NetworkSettings {
        proxy: Some(format!("http://{}", explicit_proxy.addr)),
        ..Default::default()
    };
    let explicit_client = HttpClient::new("WsNoProxyExplicit/1.0", &explicit_settings).unwrap();

    let http_err = block_on(explicit_client.get(
        &origin.https_url("/explicit-http"),
        AsyncBody::empty(),
        true,
    ));
    assert!(http_err.is_err());
    let http_proxy_hits = explicit_proxy.tcp_accepts.load(Ordering::SeqCst);
    let http_origin_accepts = origin.tcp_accepts.load(Ordering::SeqCst);
    assert_eq!(
        http_proxy_hits, 0,
        "ordinary HttpClient with explicit unmanaged proxy must honor NO_PROXY"
    );
    assert!(
        http_origin_accepts >= 1,
        "ordinary HttpClient with explicit unmanaged proxy and matching NO_PROXY must reach origin directly"
    );

    let ws_err = block_on(
        explicit_client.upgrade_websocket(WebSocketOptions::new(origin.wss_url("/explicit-ws"))),
    )
    .err()
    .expect("direct untrusted origin after explicit proxy NO_PROXY bypass must fail TLS");
    assert_eq!(ws_err, WebSocketError::Tls);
    let ws_proxy_hits = explicit_proxy.tcp_accepts.load(Ordering::SeqCst) - http_proxy_hits;
    let ws_origin_accepts = origin.tcp_accepts.load(Ordering::SeqCst) - http_origin_accepts;
    assert_eq!(
        ws_proxy_hits, 0,
        "upgrade_websocket must match ordinary HttpClient for explicit unmanaged proxy + NO_PROXY"
    );
    assert!(ws_origin_accepts >= 1);

    // 2. Automatic mode (`network.proxy = None`) with `HTTPS_PROXY=http://...` and `NO_PROXY=127.0.0.1`:
    //    BOTH ordinary `HttpClient` and `upgrade_websocket` bypass the proxy and reach origin directly.
    clear_proxy_env();
    let env_http_proxy = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    // SAFETY: single test in this binary; no request is in flight.
    unsafe {
        std::env::set_var("HTTPS_PROXY", format!("http://{}", env_http_proxy.addr));
        std::env::set_var("NO_PROXY", "127.0.0.1");
    }
    let auto_bypass_client =
        HttpClient::new("WsNoProxyAutoBypass/1.0", &NetworkSettings::default()).unwrap();

    let origin_before = origin.tcp_accepts.load(Ordering::SeqCst);
    let http_bypass_res = block_on(auto_bypass_client.get(
        &origin.https_url("/auto-http-bypass"),
        AsyncBody::empty(),
        true,
    ));
    assert!(http_bypass_res.is_err());
    let http_hit_proxy = env_http_proxy.tcp_accepts.load(Ordering::SeqCst) > 0;
    let http_hit_origin = origin.tcp_accepts.load(Ordering::SeqCst) > origin_before;
    assert!(
        !http_hit_proxy && http_hit_origin,
        "ordinary HttpClient must honor NO_PROXY for HTTPS_PROXY"
    );

    let origin_before_ws = origin.tcp_accepts.load(Ordering::SeqCst);
    let proxy_before_ws = env_http_proxy.tcp_accepts.load(Ordering::SeqCst);
    let ws_bypass_err = block_on(
        auto_bypass_client
            .upgrade_websocket(WebSocketOptions::new(origin.wss_url("/auto-ws-bypass"))),
    )
    .err()
    .expect("direct untrusted origin after NO_PROXY bypass must fail TLS");
    let ws_hit_proxy = env_http_proxy.tcp_accepts.load(Ordering::SeqCst) > proxy_before_ws;
    let ws_hit_origin = origin.tcp_accepts.load(Ordering::SeqCst) > origin_before_ws;
    assert_eq!(ws_hit_proxy, http_hit_proxy);
    assert_eq!(ws_hit_origin, http_hit_origin);
    assert_eq!(
        ws_bypass_err,
        WebSocketError::Tls,
        "bypassed direct connection to untrusted origin must report Tls"
    );

    // 3. Automatic mode with `HTTPS_PROXY=http://...` and NO `NO_PROXY`:
    //    BOTH ordinary `HttpClient` and `upgrade_websocket` route through `HTTPS_PROXY`.
    clear_proxy_env();
    // SAFETY: single test in this binary; no request is in flight.
    unsafe {
        std::env::set_var("HTTPS_PROXY", format!("http://{}", env_http_proxy.addr));
    }
    let auto_proxied_client =
        HttpClient::new("WsNoProxyAutoProxied/1.0", &NetworkSettings::default()).unwrap();

    let origin_before = origin.tcp_accepts.load(Ordering::SeqCst);
    let proxy_before = env_http_proxy.connect_hits.load(Ordering::SeqCst);
    let http_proxied_res = block_on(auto_proxied_client.get(
        &origin.https_url("/auto-http-proxied"),
        AsyncBody::empty(),
        true,
    ));
    assert!(http_proxied_res.is_err());
    let http_hit_proxy = env_http_proxy.connect_hits.load(Ordering::SeqCst) > proxy_before;
    let http_hit_origin = origin.tcp_accepts.load(Ordering::SeqCst) > origin_before;
    assert!(
        http_hit_proxy && !http_hit_origin,
        "ordinary HttpClient without NO_PROXY must route through HTTPS_PROXY"
    );

    let origin_before_ws = origin.tcp_accepts.load(Ordering::SeqCst);
    let proxy_before_ws = env_http_proxy.connect_hits.load(Ordering::SeqCst);
    let ws_proxied_err = block_on(
        auto_proxied_client
            .upgrade_websocket(WebSocketOptions::new(origin.wss_url("/auto-ws-proxied"))),
    )
    .err()
    .expect("refusing HTTPS_PROXY without NO_PROXY must fail upgrade");
    let ws_hit_proxy = env_http_proxy.connect_hits.load(Ordering::SeqCst) > proxy_before_ws;
    let ws_hit_origin = origin.tcp_accepts.load(Ordering::SeqCst) > origin_before_ws;
    assert_eq!(ws_hit_proxy, http_hit_proxy);
    assert_eq!(ws_hit_origin, http_hit_origin);
    assert_eq!(ws_proxied_err, WebSocketError::Proxy);

    // 4. Automatic mode with `ALL_PROXY=socks5://...` and `NO_PROXY=127.0.0.1`:
    //    BOTH ordinary `HttpClient` and `upgrade_websocket` bypass SOCKS and hit origin directly.
    clear_proxy_env();
    let env_socks_proxy = Socks5Proxy::start_refusing();
    // SAFETY: single test in this binary; no request is in flight.
    unsafe {
        std::env::set_var("ALL_PROXY", format!("socks5://{}", env_socks_proxy.addr));
        std::env::set_var("NO_PROXY", "127.0.0.1");
    }
    let socks_bypass_client =
        HttpClient::new("WsNoProxySocksBypass/1.0", &NetworkSettings::default()).unwrap();

    let origin_before = origin.tcp_accepts.load(Ordering::SeqCst);
    let http_socks_bypass = block_on(socks_bypass_client.get(
        &origin.https_url("/socks-http-bypass"),
        AsyncBody::empty(),
        true,
    ));
    assert!(http_socks_bypass.is_err());
    let http_hit_socks = env_socks_proxy.tcp_accepts.load(Ordering::SeqCst) > 0;
    let http_hit_origin = origin.tcp_accepts.load(Ordering::SeqCst) > origin_before;
    assert!(
        !http_hit_socks && http_hit_origin,
        "ordinary HttpClient must honor NO_PROXY for ALL_PROXY SOCKS"
    );

    let origin_before_ws = origin.tcp_accepts.load(Ordering::SeqCst);
    let socks_before_ws = env_socks_proxy.tcp_accepts.load(Ordering::SeqCst);
    let ws_socks_bypass_err = block_on(
        socks_bypass_client
            .upgrade_websocket(WebSocketOptions::new(origin.wss_url("/socks-ws-bypass"))),
    )
    .err()
    .expect("direct untrusted origin after SOCKS NO_PROXY bypass must fail TLS");
    let ws_hit_socks = env_socks_proxy.tcp_accepts.load(Ordering::SeqCst) > socks_before_ws;
    let ws_hit_origin = origin.tcp_accepts.load(Ordering::SeqCst) > origin_before_ws;
    assert_eq!(ws_hit_socks, http_hit_socks);
    assert_eq!(ws_hit_origin, http_hit_origin);
    assert_eq!(ws_socks_bypass_err, WebSocketError::Tls);

    // 5. Automatic mode with `ALL_PROXY=socks5://...` and NO `NO_PROXY`:
    //    BOTH ordinary `HttpClient` and `upgrade_websocket` route through the SOCKS proxy.
    clear_proxy_env();
    // SAFETY: single test in this binary; no request is in flight.
    unsafe {
        std::env::set_var("ALL_PROXY", format!("socks5://{}", env_socks_proxy.addr));
    }
    let socks_proxied_client =
        HttpClient::new("WsNoProxySocksProxied/1.0", &NetworkSettings::default()).unwrap();

    let origin_before = origin.tcp_accepts.load(Ordering::SeqCst);
    let socks_before = env_socks_proxy.connect_hits.load(Ordering::SeqCst);
    let http_socks_proxied = block_on(socks_proxied_client.get(
        &origin.https_url("/socks-http-proxied"),
        AsyncBody::empty(),
        true,
    ));
    assert!(http_socks_proxied.is_err());
    let http_hit_socks = env_socks_proxy.connect_hits.load(Ordering::SeqCst) > socks_before;
    let http_hit_origin = origin.tcp_accepts.load(Ordering::SeqCst) > origin_before;
    assert!(
        http_hit_socks && !http_hit_origin,
        "ordinary HttpClient without NO_PROXY must route through ALL_PROXY SOCKS"
    );

    let origin_before_ws = origin.tcp_accepts.load(Ordering::SeqCst);
    let socks_before_ws = env_socks_proxy.connect_hits.load(Ordering::SeqCst);
    let ws_socks_proxied_err = block_on(
        socks_proxied_client
            .upgrade_websocket(WebSocketOptions::new(origin.wss_url("/socks-ws-proxied"))),
    )
    .err()
    .expect("refusing ALL_PROXY SOCKS without NO_PROXY must fail upgrade");
    let ws_hit_socks = env_socks_proxy.connect_hits.load(Ordering::SeqCst) > socks_before_ws;
    let ws_hit_origin = origin.tcp_accepts.load(Ordering::SeqCst) > origin_before_ws;
    assert_eq!(ws_hit_socks, http_hit_socks);
    assert_eq!(ws_hit_origin, http_hit_origin);
    assert_eq!(ws_socks_proxied_err, WebSocketError::Proxy);
}
