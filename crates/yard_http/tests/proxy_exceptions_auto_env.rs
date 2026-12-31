//! `network.no_proxy` and `NO_PROXY` / `no_proxy` apply together (union) for both
//! an explicit unmanaged `network.proxy` and automatic mode (environment / system).
//!
//! Mutates proxy environment variables, so this test runs alone in its own binary.

#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;
#[path = "support/websocket_tls.rs"]
#[allow(dead_code)]
mod tls_support;

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use support::{ConnectProxy, block_on, write_101_response, write_http_response};
use tls_support::TlsWsServer;
use yard_http::{
    EventStreamError, EventStreamOptions, HttpClient, NetworkSettings, WebSocketError,
    WebSocketOptions,
    http_client::{AsyncBody, HttpClient as _, Request, RequestTimeout, StatusCode},
    read_limited,
};

fn get_with_timeout(client: &HttpClient, url: &str, timeout: Duration) {
    let mut request = Request::builder()
        .uri(url)
        .body(AsyncBody::empty())
        .unwrap();
    request.extensions_mut().insert(RequestTimeout(timeout));
    let _ = block_on(client.send(request));
}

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

struct SimpleServer {
    addr: SocketAddr,
    hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl SimpleServer {
    fn start(body: &'static [u8]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_thread = Arc::clone(&hits);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            for incoming in listener.incoming() {
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(mut stream) = incoming else {
                    break;
                };
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                let hits_conn = Arc::clone(&hits_thread);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 1024];
                    let got_headers = loop {
                        match stream.read(&mut chunk) {
                            Ok(0) | Err(_) => break false,
                            Ok(n) => {
                                buf.extend_from_slice(&chunk[..n]);
                                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                    break true;
                                }
                            }
                        }
                    };
                    if !got_headers {
                        return;
                    }
                    hits_conn.fetch_add(1, Ordering::SeqCst);
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(body);
                    let _ = stream.flush();
                });
            }
        });
        Self {
            addr,
            hits,
            stop,
            handle: Some(handle),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }
}

impl Drop for SimpleServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[test]
fn setting_and_env_no_proxy_combine_for_explicit_and_automatic_modes() {
    clear_proxy_env();

    let origin = SimpleServer::start(b"direct-origin");
    let http_proxy = SimpleServer::start(b"via-proxy");
    let tls_origin = TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], |req, stream| {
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
    let connect_proxy = ConnectProxy::start_refusing("407 Proxy Authentication Required");

    // 1. Explicit unmanaged `network.proxy`: `NO_PROXY` and `network.no_proxy` apply together.
    // SAFETY: single test in this binary; no request is in flight.
    unsafe {
        std::env::set_var("NO_PROXY", "env-only.invalid");
    }
    let client = HttpClient::new(
        "CombineExplicit/1.0",
        &NetworkSettings {
            proxy: Some(format!("http://{}", http_proxy.addr)),
            no_proxy: Some("127.0.0.1".to_owned()),
        },
    )
    .unwrap();

    let resp =
        block_on(client.get(&origin.url("/from-setting"), AsyncBody::empty(), true)).unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        block_on(read_limited(resp, 1024)).unwrap(),
        b"direct-origin"
    );
    assert_eq!(origin.hits.load(Ordering::SeqCst), 1);
    assert_eq!(http_proxy.hits.load(Ordering::SeqCst), 0);

    get_with_timeout(
        &client,
        "http://env-only.invalid/from-env",
        Duration::from_millis(500),
    );
    assert_eq!(
        http_proxy.hits.load(Ordering::SeqCst),
        0,
        "NO_PROXY entry must also bypass explicit unmanaged network.proxy"
    );

    let neither =
        block_on(client.get("http://neither.invalid/proxied", AsyncBody::empty(), true)).unwrap();
    assert_eq!(block_on(read_limited(neither, 1024)).unwrap(), b"via-proxy");
    assert_eq!(http_proxy.hits.load(Ordering::SeqCst), 1);

    // 2. Lowercase `no_proxy` also combines with `network.no_proxy`.
    clear_proxy_env();
    // SAFETY: single test in this binary; no request is in flight.
    unsafe {
        std::env::set_var("no_proxy", "lower-only.invalid");
    }
    let proxy_before = http_proxy.hits.load(Ordering::SeqCst);
    get_with_timeout(
        &client,
        "http://lower-only.invalid/from-lower",
        Duration::from_millis(500),
    );
    assert_eq!(http_proxy.hits.load(Ordering::SeqCst), proxy_before);

    // 3. Explicit unmanaged `network.proxy` on SSE & WebSocket combines both sources.
    let stream_client = HttpClient::new(
        "CombineExplicitStreams/1.0",
        &NetworkSettings {
            proxy: Some(format!("http://{}", connect_proxy.addr)),
            no_proxy: Some("127.0.0.1".to_owned()),
        },
    )
    .unwrap();
    assert_eq!(
        block_on(
            stream_client.open_event_stream(EventStreamOptions::new(tls_origin.https_url("/s")))
        )
        .err()
        .unwrap(),
        EventStreamError::Tls
    );
    assert_eq!(
        block_on(stream_client.upgrade_websocket(WebSocketOptions::new(tls_origin.wss_url("/w"))))
            .err()
            .unwrap(),
        WebSocketError::Tls
    );
    assert_eq!(connect_proxy.tcp_accepts.load(Ordering::SeqCst), 0);

    // 4. Automatic mode (`network.proxy = None`): `network.no_proxy` and `NO_PROXY` apply together.
    clear_proxy_env();
    // SAFETY: single test in this binary; no request is in flight.
    unsafe {
        std::env::set_var("HTTP_PROXY", format!("http://{}", http_proxy.addr));
        std::env::set_var("HTTPS_PROXY", format!("http://{}", connect_proxy.addr));
        std::env::set_var("NO_PROXY", "env-only.invalid");
    }
    let auto_client = HttpClient::new(
        "CombineAuto/1.0",
        &NetworkSettings {
            proxy: None,
            no_proxy: Some("127.0.0.1".to_owned()),
        },
    )
    .unwrap();

    let origin_before = origin.hits.load(Ordering::SeqCst);
    let proxy_before = http_proxy.hits.load(Ordering::SeqCst);
    let auto_direct =
        block_on(auto_client.get(&origin.url("/auto-direct"), AsyncBody::empty(), true)).unwrap();
    assert_eq!(
        block_on(read_limited(auto_direct, 1024)).unwrap(),
        b"direct-origin"
    );
    assert_eq!(origin.hits.load(Ordering::SeqCst), origin_before + 1);
    assert_eq!(http_proxy.hits.load(Ordering::SeqCst), proxy_before);

    let tls_before = tls_origin.tcp_accepts.load(Ordering::SeqCst);
    let connect_before = connect_proxy.tcp_accepts.load(Ordering::SeqCst);
    assert_eq!(
        block_on(
            auto_client.open_event_stream(EventStreamOptions::new(tls_origin.https_url("/s2")))
        )
        .err()
        .unwrap(),
        EventStreamError::Tls
    );
    assert_eq!(
        block_on(auto_client.upgrade_websocket(WebSocketOptions::new(tls_origin.wss_url("/w2"))))
            .err()
            .unwrap(),
        WebSocketError::Tls
    );
    assert_eq!(
        connect_proxy.tcp_accepts.load(Ordering::SeqCst),
        connect_before
    );
    assert!(tls_origin.tcp_accepts.load(Ordering::SeqCst) >= tls_before + 2);

    get_with_timeout(
        &auto_client,
        "http://env-only.invalid/auto-env",
        Duration::from_millis(500),
    );
    assert_eq!(http_proxy.hits.load(Ordering::SeqCst), proxy_before);

    let auto_proxied = block_on(auto_client.get(
        "http://neither.invalid/auto-proxied",
        AsyncBody::empty(),
        true,
    ))
    .unwrap();
    assert_eq!(
        block_on(read_limited(auto_proxied, 1024)).unwrap(),
        b"via-proxy"
    );
    assert_eq!(http_proxy.hits.load(Ordering::SeqCst), proxy_before + 1);
}
