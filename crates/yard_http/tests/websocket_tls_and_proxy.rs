//! Acceptance and regression tests for `yard_http/streams` part A (TLS and proxy routing):
//! - `wss:` and `https:` WebSocket upgrades with a test trust root on `LoopbackCapability`
//!   (offering ALPN `http/1.1` only even when the server prefers `h2`);
//! - trust-root scoping (ignored for other loopback ports and never applied to plain HTTPS);
//! - refusal without a trusted root on the real platform verifier (still offering ALPN `http/1.1` only);
//! - loopback capability bypassing configured HTTP and SOCKS proxies;
//! - routing through loopback HTTP `CONNECT` and SOCKS5 proxies: tunnel + TLS failure (`Tls`),
//!   tunnel + silent origin (`Timeout`), refusing proxy (`Proxy`, no direct fallback);
//! - an already-upgraded TLS stream keeping its route after proxy reconfiguration.

#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;
#[path = "support/websocket_tls.rs"]
#[allow(dead_code)]
mod tls_support;

use std::{
    io::Write,
    net::{SocketAddr, TcpListener},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use support::{
    ConnectProxy, CountingListener, Socks5Proxy, block_on, encode_server_text_frame,
    read_exact_upgraded, write_101_response, write_http_response,
};
use tls_support::{TEST_ROOT_CA_DER, TlsWsServer};
use yard_http::{
    HttpClient, LoopbackCapability, NetworkSettings, WebSocketError, WebSocketOptions,
    http_client::{AsyncBody, HttpClient as _},
};

fn trusted_cap(addr: SocketAddr) -> LoopbackCapability {
    LoopbackCapability::new(addr)
        .expect("loopback address with non-zero port must be accepted")
        .trust_root_der(TEST_ROOT_CA_DER)
}

#[test]
fn wss_and_https_upgrade_succeed_with_test_root_and_preserve_first_frame() {
    let first_frame = encode_server_text_frame(b"tls-frame-ok");
    let frame_server = first_frame.clone();
    // Offer `h2` ahead of `http/1.1` to verify the WebSocket upgrade profile offers only `http/1.1`.
    let server = TlsWsServer::start_with_alpn(
        vec![b"h2".to_vec(), b"http/1.1".to_vec()],
        move |req, stream| {
            if req.target == "/plain" {
                write_http_response(stream, "200 OK", &[], b"plain-https-unexpected");
            } else {
                let key = req.header("sec-websocket-key").unwrap();
                write_101_response(stream, key, &[], &frame_server);
            }
        },
    );

    let client = HttpClient::new("WsTlsTest/1.0", &NetworkSettings::default()).unwrap();
    let cap = trusted_cap(server.addr);

    // `wss:` succeeds with the capability's scoped test trust root.
    let mut ws = block_on(
        client
            .upgrade_websocket(WebSocketOptions::new(server.wss_url("/wss")).loopback(cap.clone())),
    )
    .expect("wss:// upgrade must succeed with capability test trust root");
    let got = block_on(read_exact_upgraded(&mut ws, first_frame.len())).unwrap();
    assert_eq!(got, first_frame);
    drop(ws);

    // `https:` is also allowed by the URL contract and upgrades cleanly.
    let mut https_ws = block_on(client.upgrade_websocket(
        WebSocketOptions::new(server.https_url("/https-ws")).loopback(cap.clone()),
    ))
    .expect("https:// upgrade must succeed with capability test trust root");
    let got = block_on(read_exact_upgraded(&mut https_ws, first_frame.len())).unwrap();
    assert_eq!(got, first_frame);
    drop(https_ws);

    // The upgrade profile must offer ALPN `http/1.1` only (not empty, not `h2`).
    let offered = server.seen_offered_alpn.lock().unwrap();
    assert_eq!(offered.len(), 2);
    for protos in offered.iter() {
        assert_eq!(
            protos.as_slice(),
            &[b"http/1.1".to_vec()],
            "WebSocket upgrade profile must offer ALPN `http/1.1` only"
        );
    }
    drop(offered);

    let negotiated = server.seen_alpn.lock().unwrap();
    assert_eq!(negotiated.len(), 2);
    for proto in negotiated.iter() {
        assert_eq!(
            proto.as_deref(),
            Some(b"http/1.1".as_slice()),
            "WebSocket upgrade profile must negotiate exact ALPN `http/1.1`"
        );
    }
    drop(negotiated);

    // Trust root is ignored for a different loopback port (both without capability and with
    // the first server's capability).
    let other_server = TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], |req, stream| {
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(stream, key, &[], &[]);
    });

    let err_no_cap =
        block_on(client.upgrade_websocket(WebSocketOptions::new(other_server.wss_url("/other"))))
            .err()
            .expect("other loopback port without capability must fail TLS");
    assert_eq!(err_no_cap, WebSocketError::Tls);

    let err_wrong_cap = block_on(client.upgrade_websocket(
        WebSocketOptions::new(other_server.wss_url("/other-wrong-cap")).loopback(cap),
    ))
    .err()
    .expect("capability test trust root must be ignored for a different address");
    assert_eq!(err_wrong_cap, WebSocketError::Tls);
    assert_eq!(
        other_server.hits.load(Ordering::SeqCst),
        0,
        "HTTP upgrade must never reach a server whose certificate failed verification"
    );

    // A plain HTTPS request from the SAME client to the trusted fixture still fails TLS.
    let plain_res = block_on(client.get(&server.https_url("/plain"), AsyncBody::empty(), true));
    assert!(
        plain_res.is_err(),
        "plain HTTPS request from the same client to the fixture must still fail TLS"
    );
    assert_eq!(
        server.hits.load(Ordering::SeqCst),
        2,
        "plain HTTPS request must fail TLS before reaching the fixture handler"
    );
}

#[test]
fn wss_upgrade_is_refused_without_trusted_root() {
    let server =
        TlsWsServer::start_with_alpn(vec![b"h2".to_vec(), b"http/1.1".to_vec()], |req, stream| {
            let key = req.header("sec-websocket-key").unwrap();
            write_101_response(stream, key, &[], &[]);
        });

    // Ordinary client uses the platform verifier and rejects `TEST_ROOT_CA_DER`.
    let client = HttpClient::new("WsUntrustedTest/1.0", &NetworkSettings::default()).unwrap();
    let err = block_on(client.upgrade_websocket(WebSocketOptions::new(server.wss_url("/tls"))))
        .err()
        .expect("wss:// to untrusted loopback cert must be refused");
    assert_eq!(err, WebSocketError::Tls);
    assert_eq!(
        server.hits.load(Ordering::SeqCst),
        0,
        "HTTP upgrade request must not be sent after TLS verification fails"
    );

    // Even on the real production verifier path, ClientHello must offer ALPN `http/1.1` only.
    let offered = server.seen_offered_alpn.lock().unwrap();
    assert_eq!(
        offered.as_slice(),
        &[vec![b"http/1.1".to_vec()]],
        "production upgrade profile must offer ALPN `http/1.1` only"
    );
}

#[test]
fn loopback_capability_with_trust_root_bypasses_http_and_socks_proxies() {
    let first_frame = encode_server_text_frame(b"direct-tls-loopback");
    let frame_server = first_frame.clone();
    let server = TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], move |req, stream| {
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(stream, key, &[], &frame_server);
    });
    let cap = trusted_cap(server.addr);

    // 1. HTTP proxy configured -> capability still goes direct and proxy receives nothing.
    let http_proxy = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    let http_client = HttpClient::new(
        "WsTlsLoopbackHttpProxy/1.0",
        &NetworkSettings {
            proxy: Some(format!("http://{}", http_proxy.addr)),
            ..Default::default()
        },
    )
    .unwrap();
    let mut ws = block_on(http_client.upgrade_websocket(
        WebSocketOptions::new(server.wss_url("/direct-tls-http-proxy")).loopback(cap.clone()),
    ))
    .expect("wss:// with loopback capability must bypass configured HTTP proxy");
    let got = block_on(read_exact_upgraded(&mut ws, first_frame.len())).unwrap();
    assert_eq!(got, first_frame);
    drop(ws);
    assert_eq!(http_proxy.tcp_accepts.load(Ordering::SeqCst), 0);
    assert_eq!(http_proxy.connect_hits.load(Ordering::SeqCst), 0);
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);

    // 2. SOCKS5 proxy configured -> capability still goes direct and proxy receives nothing.
    let socks_proxy = Socks5Proxy::start_refusing();
    let socks_client = HttpClient::new(
        "WsTlsLoopbackSocksProxy/1.0",
        &NetworkSettings {
            proxy: Some(format!("socks5://{}", socks_proxy.addr)),
            ..Default::default()
        },
    )
    .unwrap();
    let mut ws = block_on(socks_client.upgrade_websocket(
        WebSocketOptions::new(server.wss_url("/direct-tls-socks-proxy")).loopback(cap),
    ))
    .expect("wss:// with loopback capability must bypass configured SOCKS5 proxy");
    let got = block_on(read_exact_upgraded(&mut ws, first_frame.len())).unwrap();
    assert_eq!(got, first_frame);
    drop(ws);
    assert_eq!(socks_proxy.tcp_accepts.load(Ordering::SeqCst), 0);
    assert_eq!(socks_proxy.connect_hits.load(Ordering::SeqCst), 0);
    assert_eq!(server.hits.load(Ordering::SeqCst), 2);
}

#[test]
fn wss_upgrade_routes_through_http_connect_proxy_with_no_direct_fallback() {
    let first_frame = encode_server_text_frame(b"direct-after-reconfigure");
    let frame_server = first_frame.clone();
    let origin = TlsWsServer::start_with_alpn(
        vec![b"h2".to_vec(), b"http/1.1".to_vec()],
        move |req, stream| {
            let key = req.header("sec-websocket-key").unwrap();
            write_101_response(stream, key, &[], &frame_server);
        },
    );

    let proxy = ConnectProxy::start_tunnel();
    let client = HttpClient::new(
        "WsConnectProxyTest/1.0",
        &NetworkSettings {
            proxy: Some(format!("http://{}", proxy.addr)),
            ..Default::default()
        },
    )
    .unwrap();

    // 1. Successful CONNECT tunnel followed by a TLS verification failure must report `Tls`,
    //    not `Proxy`.
    let err = block_on(client.upgrade_websocket(WebSocketOptions::new(origin.wss_url("/proxied"))))
        .err()
        .expect("untrusted origin behind HTTP CONNECT tunnel must fail TLS");
    assert_eq!(
        err,
        WebSocketError::Tls,
        "TLS failure after a successful HTTP CONNECT tunnel must be `Tls`, not `Proxy`"
    );
    assert_eq!(proxy.connect_hits.load(Ordering::SeqCst), 1);
    assert_eq!(origin.tcp_accepts.load(Ordering::SeqCst), 1);
    assert_eq!(origin.hits.load(Ordering::SeqCst), 0);
    let seen = proxy.seen_targets.lock().unwrap();
    assert!(
        seen.iter()
            .any(|line| line.starts_with("CONNECT ") && line.contains(&origin.addr.to_string())),
        "proxy must receive CONNECT targeting origin, got: {seen:?}"
    );
    drop(seen);
    let offered = origin.seen_offered_alpn.lock().unwrap();
    assert_eq!(offered.as_slice(), &[vec![b"http/1.1".to_vec()]]);
    drop(offered);

    // 2. Successful CONNECT tunnel to a silent origin must report `Timeout`, not `Proxy`.
    let silent_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let silent_addr = silent_listener.local_addr().unwrap();
    let silent_accepts = Arc::new(AtomicUsize::new(0));
    let silent_accepts_srv = Arc::clone(&silent_accepts);
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let silent_thread = thread::spawn(move || {
        if let Ok((_stream, _)) = silent_listener.accept() {
            silent_accepts_srv.fetch_add(1, Ordering::SeqCst);
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
        }
    });

    let started = Instant::now();
    let timeout_err = block_on(
        client.upgrade_websocket(
            WebSocketOptions::new(format!("wss://{silent_addr}/silent-via-connect"))
                .with_open_timeout_for_test(Duration::from_millis(250)),
        ),
    )
    .err()
    .expect("silent origin behind HTTP CONNECT tunnel must time out");
    let elapsed = started.elapsed();
    let _ = release_tx.send(());
    silent_thread.join().unwrap();

    assert_eq!(
        timeout_err,
        WebSocketError::Timeout,
        "silent origin after HTTP CONNECT tunnel must be `Timeout`, not `Proxy`"
    );
    assert_eq!(proxy.connect_hits.load(Ordering::SeqCst), 2);
    assert_eq!(silent_accepts.load(Ordering::SeqCst), 1);
    assert!(
        elapsed >= Duration::from_millis(200) && elapsed < Duration::from_secs(2),
        "tunnel timeout should expire near 250 ms, elapsed={elapsed:?}"
    );

    // 3. When the CONNECT proxy refuses, the upgrade fails with `Proxy` and no direct fallback.
    let refusing_proxy = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    origin.tcp_accepts.store(0, Ordering::SeqCst);
    client.reconfigure(&NetworkSettings {
        proxy: Some(format!("http://{}", refusing_proxy.addr)),
        ..Default::default()
    });

    let err = block_on(client.upgrade_websocket(WebSocketOptions::new(origin.wss_url("/blocked"))))
        .err()
        .expect("refusing HTTP CONNECT proxy must fail the upgrade");
    assert_eq!(err, WebSocketError::Proxy);
    assert!(refusing_proxy.connect_hits.load(Ordering::SeqCst) >= 1);
    assert_eq!(
        origin.tcp_accepts.load(Ordering::SeqCst),
        0,
        "refused HTTP CONNECT proxy must never fall back to a direct connection"
    );

    // 4. Invalid proxy setting fails closed without touching origin.
    client.reconfigure(&NetworkSettings {
        proxy: Some("not a proxy url".to_owned()),
        ..Default::default()
    });
    let err = block_on(client.upgrade_websocket(WebSocketOptions::new(origin.wss_url("/invalid"))))
        .err()
        .expect("invalid network.proxy must fail closed");
    assert!(
        matches!(err, WebSocketError::Proxy | WebSocketError::Transport),
        "invalid network.proxy must fail with Proxy or Transport, got: {err:?}"
    );
    assert_eq!(origin.tcp_accepts.load(Ordering::SeqCst), 0);

    // 5. Reconfiguring back to direct recovers with the capability's scoped trust root.
    client.reconfigure(&NetworkSettings {
        proxy: None,
        ..Default::default()
    });
    let mut direct = block_on(client.upgrade_websocket(
        WebSocketOptions::new(origin.wss_url("/direct")).loopback(trusted_cap(origin.addr)),
    ))
    .expect("reconfiguring proxy to None must allow direct wss:// upgrade");
    let got = block_on(read_exact_upgraded(&mut direct, first_frame.len())).unwrap();
    assert_eq!(got, first_frame);
    assert_eq!(origin.hits.load(Ordering::SeqCst), 1);
}

#[test]
fn wss_upgrade_routes_through_socks5_proxy_with_no_direct_fallback() {
    let origin = TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], |req, stream| {
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(stream, key, &[], &[]);
    });

    let socks = Socks5Proxy::start_tunnel();
    let client = HttpClient::new(
        "WsSocks5ProxyTest/1.0",
        &NetworkSettings {
            proxy: Some(format!("socks5://{}", socks.addr)),
            ..Default::default()
        },
    )
    .unwrap();

    // 1. SOCKS5 tunnel followed by TLS failure reports `Tls`, not `Proxy`.
    let err =
        block_on(client.upgrade_websocket(WebSocketOptions::new(origin.wss_url("/via-socks"))))
            .err()
            .expect("untrusted origin behind SOCKS5 tunnel must fail TLS");
    assert_eq!(err, WebSocketError::Tls);
    assert_eq!(socks.connect_hits.load(Ordering::SeqCst), 1);
    assert_eq!(origin.tcp_accepts.load(Ordering::SeqCst), 1);
    assert_eq!(origin.hits.load(Ordering::SeqCst), 0);

    // 2. SOCKS5 tunnel to a silent origin reports `Timeout`, not `Proxy`.
    let silent_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let silent_addr = silent_listener.local_addr().unwrap();
    let silent_accepts = Arc::new(AtomicUsize::new(0));
    let silent_accepts_srv = Arc::clone(&silent_accepts);
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let silent_thread = thread::spawn(move || {
        if let Ok((_stream, _)) = silent_listener.accept() {
            silent_accepts_srv.fetch_add(1, Ordering::SeqCst);
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
        }
    });

    let timeout_err = block_on(
        client.upgrade_websocket(
            WebSocketOptions::new(format!("wss://{silent_addr}/silent-via-socks"))
                .with_open_timeout_for_test(Duration::from_millis(250)),
        ),
    )
    .err()
    .expect("silent origin behind SOCKS5 tunnel must time out");
    let _ = release_tx.send(());
    silent_thread.join().unwrap();

    assert_eq!(timeout_err, WebSocketError::Timeout);
    assert_eq!(socks.connect_hits.load(Ordering::SeqCst), 2);
    assert_eq!(silent_accepts.load(Ordering::SeqCst), 1);

    // 3. When the SOCKS5 proxy refuses, the upgrade fails with `Proxy` and no direct fallback.
    let refusing_socks = Socks5Proxy::start_refusing();
    origin.tcp_accepts.store(0, Ordering::SeqCst);
    client.reconfigure(&NetworkSettings {
        proxy: Some(format!("socks5://{}", refusing_socks.addr)),
        ..Default::default()
    });

    let err =
        block_on(client.upgrade_websocket(WebSocketOptions::new(origin.wss_url("/socks-blocked"))))
            .err()
            .expect("refusing SOCKS5 proxy must fail the upgrade");
    assert_eq!(err, WebSocketError::Proxy);
    assert!(refusing_socks.connect_hits.load(Ordering::SeqCst) >= 1);
    assert_eq!(
        origin.tcp_accepts.load(Ordering::SeqCst),
        0,
        "refused SOCKS5 proxy must never fall back to a direct connection"
    );
}

#[test]
fn upgraded_tls_stream_keeps_reading_after_reconfigure_to_refusing_proxy() {
    let frame_before = encode_server_text_frame(b"tls-before-reconfigure");
    let frame_after = encode_server_text_frame(b"tls-after-reconfigure");
    let frame_before_srv = frame_before.clone();
    let frame_after_srv = frame_after.clone();
    let (send_second_tx, send_second_rx) = mpsc::channel::<()>();
    let send_second_rx = Arc::new(Mutex::new(send_second_rx));

    let server = TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], move |req, stream| {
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

    let client = HttpClient::new("WsTlsKeepRoute/1.0", &NetworkSettings::default()).unwrap();
    let mut upgraded = block_on(client.upgrade_websocket(
        WebSocketOptions::new(server.wss_url("/keep-tls-route")).loopback(trusted_cap(server.addr)),
    ))
    .expect("initial wss:// upgrade must succeed");

    let got_before = block_on(read_exact_upgraded(&mut upgraded, frame_before.len()))
        .expect("first TLS frame must arrive before reconfigure");
    assert_eq!(got_before, frame_before);

    let refusing_proxy = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    client.reconfigure(&NetworkSettings {
        proxy: Some(format!("http://{}", refusing_proxy.addr)),
        ..Default::default()
    });

    // A new non-loopback wss:// open must hit the new refusing proxy.
    let err =
        block_on(client.upgrade_websocket(WebSocketOptions::new(server.wss_url("/blocked-after"))))
            .err()
            .expect("new wss:// open without capability must hit the refusing proxy");
    assert_eq!(err, WebSocketError::Proxy);
    assert!(refusing_proxy.connect_hits.load(Ordering::SeqCst) >= 1);

    // The already-open TLS stream continues reading frames on its existing connection.
    send_second_tx.send(()).unwrap();
    let got_after = block_on(read_exact_upgraded(&mut upgraded, frame_after.len()))
        .expect("already-upgraded TLS stream must keep reading after proxy reconfigure");
    assert_eq!(got_after, frame_after);
}

#[test]
fn socks5h_localhost_hostname_reaches_proxy_on_non_tokio_executor() {
    // 1. Refusing `socks5h://localhost:<port>` on a plain `futures::executor` reaches the
    //    proxy for both `upgrade_websocket` and `connect_websocket` without panicking.
    let refusing_socks = Socks5Proxy::start_localhost_refusing();
    let origin = CountingListener::start();
    let proxy_url = format!("socks5h://localhost:{}", refusing_socks.port());

    let upgrade_client = HttpClient::new(
        "WsSocks5hLocalhostUpgrade/1.0",
        &NetworkSettings {
            proxy: Some(proxy_url.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    let upgrade_err = futures::executor::block_on(upgrade_client.upgrade_websocket(
        WebSocketOptions::new(format!("wss://{}/via-socks5h-localhost", origin.addr)),
    ))
    .err()
    .expect("refusing socks5h://localhost proxy must fail upgrade_websocket");
    assert_eq!(upgrade_err, WebSocketError::Proxy);
    assert_eq!(refusing_socks.connect_hits.load(Ordering::SeqCst), 1);

    let connect_client = HttpClient::new(
        "WsSocks5hLocalhostConnect/1.0",
        &NetworkSettings {
            proxy: Some(proxy_url),
            ..Default::default()
        },
    )
    .unwrap();
    let connect_err = futures::executor::block_on(connect_client.connect_websocket(
        WebSocketOptions::new(format!("wss://{}/via-socks5h-localhost", origin.addr)),
    ))
    .err()
    .expect("refusing socks5h://localhost proxy must fail connect_websocket");
    assert_eq!(connect_err, WebSocketError::Proxy);
    assert_eq!(refusing_socks.connect_hits.load(Ordering::SeqCst), 2);
    assert_eq!(
        origin.tcp_accepts.load(Ordering::SeqCst),
        0,
        "refused socks5h://localhost proxy must never fall back direct to origin"
    );

    // 2. Tunneling `socks5h://localhost:<port>` on `futures::executor` reaches origin and
    //    classifies untrusted TLS as `Tls` (not `Proxy`).
    let tls_origin = TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], |req, stream| {
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(stream, key, &[], &[]);
    });
    let tunnel_socks = Socks5Proxy::start_localhost_tunnel();
    let tunnel_client = HttpClient::new(
        "WsSocks5hLocalhostTunnel/1.0",
        &NetworkSettings {
            proxy: Some(format!("socks5h://localhost:{}", tunnel_socks.port())),
            ..Default::default()
        },
    )
    .unwrap();
    let tls_err = futures::executor::block_on(
        tunnel_client.connect_websocket(WebSocketOptions::new(tls_origin.wss_url("/socks5h-tls"))),
    )
    .err()
    .expect("untrusted origin behind socks5h://localhost tunnel must fail TLS");
    assert_eq!(tls_err, WebSocketError::Tls);
    assert_eq!(tunnel_socks.connect_hits.load(Ordering::SeqCst), 1);
    assert_eq!(tls_origin.tcp_accepts.load(Ordering::SeqCst), 1);
}
