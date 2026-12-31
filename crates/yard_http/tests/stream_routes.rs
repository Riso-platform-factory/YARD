//! Contract tests for `c6-stream-reconnect` finding 3 (a stream tries every route
//! returned by the system resolver in order, within one open deadline):
//! - Both SSE and WebSocket walk past a refused first route, a silent first route
//!   (full loopback backlog), a 407 proxy, a tunnel-refusing (502) proxy, and a
//!   refusing SOCKS5 proxy to reach the second route.
//! - With a fixture trust root on resolved routes, a closed first route falling back
//!   to a tunneling second proxy delivers an SSE event and echoes a WebSocket message,
//!   and the first of two working routes is used alone.
//! - Three routes, no `DIRECT` offered (origin counts zero), `DIRECT` offered and
//!   used, and `DIRECT` failing (closed port) advancing to the next proxy.
//! - When all routes fail, the error is the last route's and is temporary when any
//!   route's failure was.
//! - A response (SSE 503/403, WebSocket 403), an untrusted TLS certificate, and a
//!   connection closed during the TLS handshake at the first route stop the walk.
//! - One open deadline governs the whole open; a silent first route leaves time for
//!   the second.
//! - A single-route answer makes exactly one TCP connection to its proxy.
//! - Dropping the open between two routes opens nothing afterwards.
//! - A proxy from `network.proxy` is one route with no fallback.

#![cfg(feature = "test-support")]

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
    DeterministicJitter, SseManualClock, poll_for_sleep_or_ready, poll_until_condition_or_ready,
};
use std::{
    future::Future,
    io::{ErrorKind, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use support::{
    ConnectProxy, CountingListener, Socks5Proxy, block_on, read_http_request, write_101_response,
    write_http_response,
};
use tls_support::{TEST_ROOT_CA_DER, TlsWsServer};
use ws_peer::{block_on_timeout, encode_server_text, try_decode_client_frame};
use yard_http::{
    EventStreamError, EventStreamOptions, HttpClient, NetworkSettings, WebSocketError,
    WebSocketMessage, WebSocketOptions, http_client::Url,
};

const WAIT: Duration = Duration::from_secs(30);
const RECONNECT_WAIT: Duration = Duration::from_secs(3);

fn closed_port() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    addr
}

fn tls_origin() -> TlsWsServer {
    TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], |_req, stream| {
        write_http_response(
            stream,
            "200 OK",
            &[("Content-Type", "text/event-stream")],
            b"",
        );
    })
}

fn client_with_routes(routes: Vec<String>) -> HttpClient {
    let resolver = Arc::new(move |_url: &Url| Ok(routes.clone()));
    HttpClient::new("StreamRoutesTest/1.0", &NetworkSettings::default())
        .unwrap()
        .with_proxy_resolver_for_test(resolver)
}

fn trusted_client_with_routes(routes: Vec<String>) -> HttpClient {
    client_with_routes(routes).with_stream_root_for_test(TEST_ROOT_CA_DER)
}

fn sse_or_ws_echo_origin(sse_body: &'static [u8]) -> TlsWsServer {
    TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], move |req, stream| {
        if let Some(key) = req.header("sec-websocket-key") {
            write_101_response(stream, key, &[], &[]);
            let mut buf = Vec::new();
            let mut chunk = [0u8; 256];
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => return,
                    Ok(n) => {
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(frame) = try_decode_client_frame(&mut buf)
                            && frame.opcode == 0x1
                        {
                            let reply = encode_server_text(frame.as_text());
                            let _ = stream.write_all(&reply);
                            let _ = stream.flush();
                            return;
                        }
                    }
                }
            }
        } else {
            write_http_response(
                stream,
                "200 OK",
                &[("Content-Type", "text/event-stream")],
                sse_body,
            );
        }
    })
}

fn status_origin(status: &'static str) -> TlsWsServer {
    TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], move |_req, stream| {
        write_http_response(stream, status, &[], b"");
    })
}

/// Loopback TCP listener that reads the TLS ClientHello and closes cleanly (FIN).
struct TlsCloseListener {
    addr: SocketAddr,
    accepts: Arc<std::sync::atomic::AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl TlsCloseListener {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let accepts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let accepts_thread = Arc::clone(&accepts);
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
                accepts_thread.fetch_add(1, Ordering::SeqCst);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf);
                    let _ = stream.shutdown(Shutdown::Both);
                });
            }
        });
        Self {
            addr,
            accepts,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for TlsCloseListener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Loopback TCP listener whose listen backlog is filled so new SYNs stall instead of
/// being accepted or refused.
struct SilentListener {
    addr: SocketAddr,
    _listener: TcpListener,
    _fillers: Vec<TcpStream>,
}

impl SilentListener {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let mut fillers = Vec::new();
        // Standard Rust `TcpListener::bind` uses a backlog of 128 on Unix; keep opening
        // connections without calling `accept()` until a non-blocking connect stays
        // pending (proving the backlog stopped accepting immediately).
        for _ in 0..512 {
            match TcpStream::connect_timeout(&addr, Duration::from_millis(25)) {
                Ok(stream) => fillers.push(stream),
                Err(err)
                    if matches!(
                        err.kind(),
                        ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::AddrNotAvailable
                    ) =>
                {
                    break;
                }
                Err(err) => panic!("failed to fill silent listener backlog: {err}"),
            }
        }
        let check = TcpStream::connect_timeout(&addr, Duration::from_millis(80));
        assert!(
            matches!(check, Err(ref e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock)),
            "expected silent full-backlog listener to stall a new TCP connect, got {check:?} after {} fillers",
            fillers.len()
        );
        Self {
            addr,
            _listener: listener,
            _fillers: fillers,
        }
    }
}

/// HTTP `CONNECT` proxy that holds each request until released, then answers 502.
struct HoldConnectProxy {
    addr: SocketAddr,
    started_rx: mpsc::Receiver<()>,
    release_tx: mpsc::Sender<()>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl HoldConnectProxy {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Arc::new(std::sync::Mutex::new(release_rx));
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
                let started_tx = started_tx.clone();
                let release_rx = Arc::clone(&release_rx);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    if read_http_request(&mut stream).is_none() {
                        return;
                    }
                    let _ = started_tx.send(());
                    let _ = release_rx
                        .lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(10));
                    write_http_response(&mut stream, "502 Bad Gateway", &[], b"");
                });
            }
        });
        Self {
            addr,
            started_rx,
            release_tx,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for HoldConnectProxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.release_tx.send(());
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn assert_connect_seen(proxy: &ConnectProxy, authority: SocketAddr, label: &str) {
    let seen = proxy.seen_targets.lock().unwrap();
    assert!(
        seen.iter()
            .any(|line| line.starts_with("CONNECT ") && line.contains(&authority.to_string())),
        "{label}: expected second proxy to receive CONNECT {authority}, got {seen:?}"
    );
}

#[derive(Clone, Copy)]
enum Kind {
    Sse,
    Ws,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Proxy,
    Tls,
    Timeout,
    Transport,
}

fn open_once(
    kind: Kind,
    client: &HttpClient,
    addr: SocketAddr,
    timeout: Option<Duration>,
) -> Outcome {
    match kind {
        Kind::Sse => {
            let mut opts = EventStreamOptions::new(format!("https://{addr}/events"));
            if let Some(t) = timeout {
                opts = opts.with_open_timeout_for_test(t);
            }
            match block_on(client.open_event_stream(opts)).expect_err("expected SSE error") {
                EventStreamError::Proxy => Outcome::Proxy,
                EventStreamError::Tls => Outcome::Tls,
                EventStreamError::Timeout => Outcome::Timeout,
                EventStreamError::Transport => Outcome::Transport,
                other => panic!("unexpected SSE error: {other:?}"),
            }
        }
        Kind::Ws => {
            let mut opts = WebSocketOptions::new(format!("wss://{addr}/ws"));
            if let Some(t) = timeout {
                opts = opts.with_open_timeout_for_test(t);
            }
            match block_on(client.upgrade_websocket(opts))
                .err()
                .expect("expected WS error")
            {
                WebSocketError::Proxy => Outcome::Proxy,
                WebSocketError::Tls => Outcome::Tls,
                WebSocketError::Timeout => Outcome::Timeout,
                WebSocketError::Transport => Outcome::Transport,
                other => panic!("unexpected WS error: {other:?}"),
            }
        }
    }
}

fn label(kind: Kind, name: &str) -> String {
    match kind {
        Kind::Sse => format!("sse/{name}"),
        Kind::Ws => format!("ws/{name}"),
    }
}

#[test]
fn sse_and_ws_walk_past_failed_first_route_to_second_proxy() {
    for kind in [Kind::Sse, Kind::Ws] {
        // 1. Refused (closed port).
        {
            let origin = tls_origin();
            let closed = closed_port();
            let proxy2 = ConnectProxy::start_tunnel();
            let client = client_with_routes(vec![
                format!("http://{closed}"),
                format!("http://{}", proxy2.addr),
            ]);
            let out = open_once(kind, &client, origin.addr, None);
            assert_eq!(out, Outcome::Tls, "{}", label(kind, "refused->proxy2"));
            assert_eq!(
                proxy2.connect_hits.load(Ordering::SeqCst),
                1,
                "{}",
                label(kind, "refused->proxy2 hits")
            );
            assert_connect_seen(&proxy2, origin.addr, &label(kind, "refused->proxy2"));
            assert_eq!(origin.tcp_accepts.load(Ordering::SeqCst), 1);
        }

        // 2. 407 Proxy Authentication Required.
        {
            let origin = tls_origin();
            let proxy1 = ConnectProxy::start_refusing("407 Proxy Authentication Required");
            let proxy2 = ConnectProxy::start_tunnel();
            let client = client_with_routes(vec![
                format!("http://{}", proxy1.addr),
                format!("http://{}", proxy2.addr),
            ]);
            let out = open_once(kind, &client, origin.addr, None);
            assert_eq!(out, Outcome::Tls, "{}", label(kind, "407->proxy2"));
            assert_eq!(proxy1.connect_hits.load(Ordering::SeqCst), 1);
            assert_eq!(proxy2.connect_hits.load(Ordering::SeqCst), 1);
            assert_connect_seen(&proxy2, origin.addr, &label(kind, "407->proxy2"));
        }

        // 3. Tunnel refused (502).
        {
            let origin = tls_origin();
            let proxy1 = ConnectProxy::start_refusing("502 Bad Gateway");
            let proxy2 = ConnectProxy::start_tunnel();
            let client = client_with_routes(vec![
                format!("http://{}", proxy1.addr),
                format!("http://{}", proxy2.addr),
            ]);
            let out = open_once(kind, &client, origin.addr, None);
            assert_eq!(out, Outcome::Tls, "{}", label(kind, "502->proxy2"));
            assert_eq!(proxy1.connect_hits.load(Ordering::SeqCst), 1);
            assert_eq!(proxy2.connect_hits.load(Ordering::SeqCst), 1);
            assert_connect_seen(&proxy2, origin.addr, &label(kind, "502->proxy2"));
        }

        // 4. SOCKS5 refused.
        {
            let origin = tls_origin();
            let socks1 = Socks5Proxy::start_refusing();
            let proxy2 = ConnectProxy::start_tunnel();
            let client = client_with_routes(vec![
                format!("socks5h://{}", socks1.addr),
                format!("http://{}", proxy2.addr),
            ]);
            let out = open_once(kind, &client, origin.addr, None);
            assert_eq!(out, Outcome::Tls, "{}", label(kind, "socks->proxy2"));
            assert_eq!(socks1.connect_hits.load(Ordering::SeqCst), 1);
            assert_eq!(proxy2.connect_hits.load(Ordering::SeqCst), 1);
            assert_connect_seen(&proxy2, origin.addr, &label(kind, "socks->proxy2"));
        }

        // 5. Three routes: closed -> 502 -> tunnel.
        {
            let origin = tls_origin();
            let closed = closed_port();
            let proxy2 = ConnectProxy::start_refusing("502 Bad Gateway");
            let proxy3 = ConnectProxy::start_tunnel();
            let client = client_with_routes(vec![
                format!("http://{closed}"),
                format!("http://{}", proxy2.addr),
                format!("http://{}", proxy3.addr),
            ]);
            let out = open_once(kind, &client, origin.addr, None);
            assert_eq!(out, Outcome::Tls, "{}", label(kind, "three-routes"));
            assert_eq!(proxy2.connect_hits.load(Ordering::SeqCst), 1);
            assert_eq!(proxy3.connect_hits.load(Ordering::SeqCst), 1);
            assert_connect_seen(&proxy3, origin.addr, &label(kind, "three-routes"));
        }
    }
}

#[test]
fn silent_first_route_leaves_time_for_second_and_open_ends_within_deadline() {
    // 1. Silent first route (full loopback backlog) leaves budget for second route.
    //    Give each open 8 s (slow CI runners) and run SSE and WS in parallel.
    thread::scope(|scope| {
        for kind in [Kind::Sse, Kind::Ws] {
            scope.spawn(move || {
                let origin = tls_origin();
                let silent = SilentListener::start();
                let proxy2 = ConnectProxy::start_tunnel();
                let client = client_with_routes(vec![
                    format!("http://{}", silent.addr),
                    format!("http://{}", proxy2.addr),
                ]);
                let started = Instant::now();
                let out = open_once(kind, &client, origin.addr, Some(Duration::from_secs(8)));
                let elapsed = started.elapsed();
                assert_eq!(out, Outcome::Tls, "{}", label(kind, "silent->proxy2"));
                assert_eq!(proxy2.connect_hits.load(Ordering::SeqCst), 1);
                assert_connect_seen(&proxy2, origin.addr, &label(kind, "silent->proxy2"));
                assert!(
                    elapsed < WAIT,
                    "{}: elapsed={elapsed:?} exceeded generous cap",
                    label(kind, "silent->proxy2")
                );
            });
        }
    });

    // 2. Two silent routes end with Timeout within the single open deadline.
    for kind in [Kind::Sse, Kind::Ws] {
        let origin = tls_origin();
        let silent1 = SilentListener::start();
        let silent2 = SilentListener::start();
        let client = client_with_routes(vec![
            format!("http://{}", silent1.addr),
            format!("http://{}", silent2.addr),
        ]);
        let started = Instant::now();
        let out = open_once(kind, &client, origin.addr, Some(Duration::from_millis(600)));
        let elapsed = started.elapsed();
        assert_eq!(out, Outcome::Timeout, "{}", label(kind, "two-silent"));
        assert!(
            elapsed < WAIT,
            "{}: elapsed={elapsed:?} exceeded generous cap",
            label(kind, "two-silent")
        );
    }
}

#[test]
fn direct_route_rules_and_no_direct_fallback() {
    for kind in [Kind::Sse, Kind::Ws] {
        // 1. No DIRECT offered -> origin counts zero.
        {
            let origin = tls_origin();
            let proxy1 = ConnectProxy::start_refusing("407 Proxy Authentication Required");
            let proxy2 = ConnectProxy::start_refusing("502 Bad Gateway");
            let client = client_with_routes(vec![
                format!("http://{}", proxy1.addr),
                format!("http://{}", proxy2.addr),
            ]);
            let out = open_once(kind, &client, origin.addr, None);
            assert_eq!(out, Outcome::Proxy, "{}", label(kind, "no-direct"));
            assert_eq!(proxy1.connect_hits.load(Ordering::SeqCst), 1);
            assert_eq!(proxy2.connect_hits.load(Ordering::SeqCst), 1);
            assert_eq!(
                origin.tcp_accepts.load(Ordering::SeqCst),
                0,
                "{}: must never connect directly when DIRECT is not offered",
                label(kind, "no-direct")
            );
        }

        // 2. DIRECT offered after failing proxy -> origin reached directly.
        {
            let origin = tls_origin();
            let proxy1 = ConnectProxy::start_refusing("407 Proxy Authentication Required");
            let client =
                client_with_routes(vec![format!("http://{}", proxy1.addr), "DIRECT".into()]);
            let out = open_once(kind, &client, origin.addr, None);
            assert_eq!(out, Outcome::Tls, "{}", label(kind, "proxy->direct"));
            assert_eq!(proxy1.connect_hits.load(Ordering::SeqCst), 1);
            assert_eq!(origin.tcp_accepts.load(Ordering::SeqCst), 1);
        }

        // 3. DIRECT failing to connect (closed port) advances to next proxy.
        {
            let closed = closed_port();
            let proxy2 = ConnectProxy::start_tunnel();
            let client =
                client_with_routes(vec!["DIRECT".into(), format!("http://{}", proxy2.addr)]);
            let out = open_once(kind, &client, closed, None);
            assert_eq!(
                out,
                Outcome::Proxy,
                "{}",
                label(kind, "direct-closed->proxy2")
            );
            assert_eq!(proxy2.connect_hits.load(Ordering::SeqCst), 1);
            assert_connect_seen(&proxy2, closed, &label(kind, "direct-closed->proxy2"));
        }
    }
}

#[test]
fn all_fail_returns_last_error_and_is_temporary_when_any_route_was() {
    for kind in [Kind::Sse, Kind::Ws] {
        // [502, DIRECT(closed)] -> last route's error (Transport).
        let closed = closed_port();
        let proxy1 = ConnectProxy::start_refusing("502 Bad Gateway");
        let client = client_with_routes(vec![format!("http://{}", proxy1.addr), "DIRECT".into()]);
        let out = open_once(kind, &client, closed, None);
        assert_eq!(out, Outcome::Transport, "{}", label(kind, "all-fail-last"));
        assert_eq!(proxy1.connect_hits.load(Ordering::SeqCst), 1);
    }

    // SSE with reconnect(true): [502 (temporary), 407 (permanent)] returns Proxy AND retries
    // both routes because route 1 was temporary.
    {
        let origin = tls_origin();
        let proxy1 = ConnectProxy::start_refusing("502 Bad Gateway");
        let proxy2 = ConnectProxy::start_refusing("407 Proxy Authentication Required");
        let client = client_with_routes(vec![
            format!("http://{}", proxy1.addr),
            format!("http://{}", proxy2.addr),
        ]);
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::passthrough();
        let mut open_fut = std::pin::pin!(
            client.open_event_stream(
                EventStreamOptions::new(origin.https_url("/any-temp"))
                    .reconnect(true)
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter)),
            )
        );
        let res = poll_for_sleep_or_ready(open_fut.as_mut(), &clock, RECONNECT_WAIT, WAIT);
        assert!(
            res.is_ok(),
            "[502, 407] with reconnect must retry because route 1 was temporary, got {:?}",
            res.err().and_then(|r| r.err())
        );
        assert_eq!(proxy1.connect_hits.load(Ordering::SeqCst), 1);
        assert_eq!(proxy2.connect_hits.load(Ordering::SeqCst), 1);
        clock.advance(RECONNECT_WAIT);
        let res = poll_until_condition_or_ready(
            open_fut.as_mut(),
            || {
                proxy1.connect_hits.load(Ordering::SeqCst) >= 2
                    && proxy2.connect_hits.load(Ordering::SeqCst) >= 2
            },
            WAIT,
            "attempt 2 hits both routes",
        );
        assert!(
            res.is_ok(),
            "second attempt must also retry, got {:?}",
            res.err().and_then(|r| r.err())
        );
    }

    // Contrast: [407, 407] (both permanent) ends immediately with Proxy.
    {
        let origin = tls_origin();
        let proxy1 = ConnectProxy::start_refusing("407 Proxy Authentication Required");
        let proxy2 = ConnectProxy::start_refusing("407 Proxy Authentication Required");
        let client = client_with_routes(vec![
            format!("http://{}", proxy1.addr),
            format!("http://{}", proxy2.addr),
        ]);
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::passthrough();
        let err = block_on(
            client.open_event_stream(
                EventStreamOptions::new(origin.https_url("/all-perm"))
                    .reconnect(true)
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter)),
            ),
        )
        .expect_err("[407, 407] must fail");
        assert_eq!(err, EventStreamError::Proxy);
        assert_eq!(proxy1.connect_hits.load(Ordering::SeqCst), 1);
        assert_eq!(proxy2.connect_hits.load(Ordering::SeqCst), 1);
        assert!(!clock.recorded_sleeps().contains(&RECONNECT_WAIT));
    }
}

#[test]
fn tls_failure_at_first_route_stops_the_walk() {
    for kind in [Kind::Sse, Kind::Ws] {
        let origin = tls_origin();
        let proxy1 = ConnectProxy::start_tunnel();
        let proxy2 = ConnectProxy::start_tunnel();
        let client = client_with_routes(vec![
            format!("http://{}", proxy1.addr),
            format!("http://{}", proxy2.addr),
        ]);
        let out = open_once(kind, &client, origin.addr, None);
        assert_eq!(out, Outcome::Tls, "{}", label(kind, "tls-stops-walk"));
        assert_eq!(proxy1.connect_hits.load(Ordering::SeqCst), 1);
        assert_eq!(origin.tcp_accepts.load(Ordering::SeqCst), 1);
        assert_eq!(
            proxy2.connect_hits.load(Ordering::SeqCst),
            0,
            "{}: TLS failure must stop the route walk",
            label(kind, "tls-stops-walk")
        );
    }
}

#[test]
fn first_route_closed_second_tunnel_delivers_sse_event_and_echoes_ws_message() {
    let origin = sse_or_ws_echo_origin(b"data: via-route-2\n\n");
    let closed = closed_port();
    let proxy2 = ConnectProxy::start_tunnel();

    // SSE delivers an event through the second proxy.
    let sse_client = trusted_client_with_routes(vec![
        format!("http://{closed}"),
        format!("http://{}", proxy2.addr),
    ]);
    let mut stream = block_on_timeout(
        sse_client.open_event_stream(EventStreamOptions::new(origin.https_url("/sse-ok"))),
        WAIT,
    )
    .unwrap()
    .expect("SSE must succeed via second tunneling proxy");
    let ev = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("expected SSE event")
        .expect("SSE event must be Ok");
    assert_eq!(ev.data, "via-route-2");
    assert_eq!(proxy2.connect_hits.load(Ordering::SeqCst), 1);
    assert_connect_seen(&proxy2, origin.addr, "sse/closed->working-proxy2");

    // WebSocket echoes a text message through the second proxy.
    let ws_client = trusted_client_with_routes(vec![
        format!("http://{closed}"),
        format!("http://{}", proxy2.addr),
    ]);
    let mut conn = block_on_timeout(
        ws_client.connect_websocket(WebSocketOptions::new(origin.wss_url("/ws-ok"))),
        WAIT,
    )
    .unwrap()
    .expect("WebSocket must succeed via second tunneling proxy");
    let mut rx = conn.take_receiver().expect("expected WebSocket receiver");
    block_on_timeout(conn.send_text("hello-route-2"), WAIT)
        .unwrap()
        .expect("send_text must succeed");
    let msg = block_on_timeout(rx.recv(), WAIT)
        .unwrap()
        .expect("expected echoed message")
        .expect("echoed message must be Ok");
    assert_eq!(msg, WebSocketMessage::Text("hello-route-2".to_owned()));
    assert_eq!(proxy2.connect_hits.load(Ordering::SeqCst), 2);
}

#[test]
fn first_of_two_working_routes_is_used_alone() {
    let origin = sse_or_ws_echo_origin(b"data: via-route-1\n\n");
    let proxy1 = ConnectProxy::start_tunnel();
    let proxy2 = ConnectProxy::start_tunnel();

    let sse_client = trusted_client_with_routes(vec![
        format!("http://{}", proxy1.addr),
        format!("http://{}", proxy2.addr),
    ]);
    let mut stream = block_on_timeout(
        sse_client.open_event_stream(EventStreamOptions::new(origin.https_url("/sse-first"))),
        WAIT,
    )
    .unwrap()
    .expect("SSE must succeed via first proxy");
    let ev = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("expected SSE event")
        .expect("SSE event must be Ok");
    assert_eq!(ev.data, "via-route-1");
    assert_eq!(proxy1.connect_hits.load(Ordering::SeqCst), 1);
    assert_eq!(proxy2.tcp_accepts.load(Ordering::SeqCst), 0);

    let ws_client = trusted_client_with_routes(vec![
        format!("http://{}", proxy1.addr),
        format!("http://{}", proxy2.addr),
    ]);
    let mut conn = block_on_timeout(
        ws_client.connect_websocket(WebSocketOptions::new(origin.wss_url("/ws-first"))),
        WAIT,
    )
    .unwrap()
    .expect("WebSocket must succeed via first proxy");
    let mut rx = conn.take_receiver().expect("expected WebSocket receiver");
    block_on_timeout(conn.send_text("hello-route-1"), WAIT)
        .unwrap()
        .expect("send_text must succeed");
    let msg = block_on_timeout(rx.recv(), WAIT)
        .unwrap()
        .expect("expected echoed message")
        .expect("echoed message must be Ok");
    assert_eq!(msg, WebSocketMessage::Text("hello-route-1".to_owned()));
    assert_eq!(proxy1.connect_hits.load(Ordering::SeqCst), 2);
    assert_eq!(proxy2.tcp_accepts.load(Ordering::SeqCst), 0);
}

#[test]
fn response_at_first_route_stops_the_walk() {
    // SSE 503 and 403 stop the walk; second proxy gets no TCP connection.
    for (status_line, code) in [("503 Service Unavailable", 503), ("403 Forbidden", 403)] {
        let origin = status_origin(status_line);
        let proxy1 = ConnectProxy::start_tunnel();
        let proxy2 = ConnectProxy::start_tunnel();
        let client = trusted_client_with_routes(vec![
            format!("http://{}", proxy1.addr),
            format!("http://{}", proxy2.addr),
        ]);
        let err = block_on_timeout(
            client.open_event_stream(EventStreamOptions::new(origin.https_url("/sse-status"))),
            WAIT,
        )
        .unwrap()
        .expect_err("SSE response status must fail");
        assert_eq!(err, EventStreamError::BadStatus(code));
        assert_eq!(proxy1.connect_hits.load(Ordering::SeqCst), 1);
        assert_eq!(proxy2.tcp_accepts.load(Ordering::SeqCst), 0);
    }

    // WebSocket refused handshake (403) stops the walk; second proxy gets no TCP connection.
    let origin = status_origin("403 Forbidden");
    let proxy1 = ConnectProxy::start_tunnel();
    let proxy2 = ConnectProxy::start_tunnel();
    let client = trusted_client_with_routes(vec![
        format!("http://{}", proxy1.addr),
        format!("http://{}", proxy2.addr),
    ]);
    let err = block_on_timeout(
        client.upgrade_websocket(WebSocketOptions::new(origin.wss_url("/ws-403"))),
        WAIT,
    )
    .unwrap()
    .err()
    .expect("WebSocket 403 handshake must fail");
    assert_eq!(err, WebSocketError::BadStatus(403));
    assert_eq!(proxy1.connect_hits.load(Ordering::SeqCst), 1);
    assert_eq!(proxy2.tcp_accepts.load(Ordering::SeqCst), 0);
}

#[test]
fn tls_close_at_first_proxy_stops_the_walk() {
    for kind in [Kind::Sse, Kind::Ws] {
        let origin = TlsCloseListener::start();
        let proxy1 = ConnectProxy::start_tunnel();
        let proxy2 = ConnectProxy::start_tunnel();
        let client = trusted_client_with_routes(vec![
            format!("http://{}", proxy1.addr),
            format!("http://{}", proxy2.addr),
        ]);
        let out = open_once(kind, &client, origin.addr, None);
        assert_eq!(out, Outcome::Tls, "{}", label(kind, "tls-close-stops-walk"));
        assert_eq!(proxy1.connect_hits.load(Ordering::SeqCst), 1);
        assert_eq!(origin.accepts.load(Ordering::SeqCst), 1);
        assert_eq!(
            proxy2.tcp_accepts.load(Ordering::SeqCst),
            0,
            "{}: TLS close at first proxy must stop the route walk",
            label(kind, "tls-close-stops-walk")
        );
    }
}

#[test]
fn single_route_answer_makes_one_tcp_connection_and_settings_proxy_is_one_route() {
    for kind in [Kind::Sse, Kind::Ws] {
        // Single-route resolver answer: no extra pre-check TCP connection.
        {
            let origin = tls_origin();
            let proxy = ConnectProxy::start_refusing("407 Proxy Authentication Required");
            let client = client_with_routes(vec![format!("http://{}", proxy.addr)]);
            let out = open_once(kind, &client, origin.addr, None);
            assert_eq!(out, Outcome::Proxy, "{}", label(kind, "single-route"));
            assert_eq!(
                proxy.tcp_accepts.load(Ordering::SeqCst),
                1,
                "{}: single-route answer must open exactly one TCP connection to its proxy",
                label(kind, "single-route")
            );
            assert_eq!(proxy.connect_hits.load(Ordering::SeqCst), 1);
        }

        // Proxy from `network.proxy` settings is one route, with no direct fallback.
        {
            let origin = tls_origin();
            let proxy = ConnectProxy::start_refusing("502 Bad Gateway");
            let client = HttpClient::new(
                "StreamSettingsOneRoute/1.0",
                &NetworkSettings {
                    proxy: Some(format!("http://{}", proxy.addr)),
                    ..Default::default()
                },
            )
            .unwrap();
            let out = open_once(kind, &client, origin.addr, None);
            assert_eq!(out, Outcome::Proxy, "{}", label(kind, "settings-one-route"));
            assert_eq!(proxy.tcp_accepts.load(Ordering::SeqCst), 1);
            assert_eq!(origin.tcp_accepts.load(Ordering::SeqCst), 0);
        }
    }
}

#[test]
fn dropping_open_between_two_routes_opens_nothing_afterwards() {
    for kind in [Kind::Sse, Kind::Ws] {
        let origin = tls_origin();
        let proxy1 = HoldConnectProxy::start();
        let route2 = CountingListener::start();
        let client = client_with_routes(vec![
            format!("http://{}", proxy1.addr),
            format!("http://{}", route2.addr),
        ]);
        {
            let mut fut: Pin<Box<dyn Future<Output = ()>>> = match kind {
                Kind::Sse => {
                    let client = client.clone();
                    let url = origin.https_url("/drop-between");
                    Box::pin(async move {
                        let _ = client.open_event_stream(EventStreamOptions::new(url)).await;
                    })
                }
                Kind::Ws => {
                    let client = client.clone();
                    let url = origin.wss_url("/drop-between");
                    Box::pin(async move {
                        let _ = client.upgrade_websocket(WebSocketOptions::new(url)).await;
                    })
                }
            };
            let res = poll_until_condition_or_ready(
                fut.as_mut(),
                || proxy1.started_rx.try_recv().is_ok(),
                WAIT,
                "route 1 received CONNECT",
            );
            assert!(
                res.is_ok(),
                "{}: future resolved before route 1 received CONNECT",
                label(kind, "drop-between")
            );
            // Drop `fut` while route 1 is in flight.
        }
        let _ = proxy1.release_tx.send(());
        let check_until = Instant::now() + Duration::from_millis(300);
        while Instant::now() < check_until {
            assert_eq!(
                route2.tcp_accepts.load(Ordering::SeqCst),
                0,
                "{}: dropped open must never contact route 2",
                label(kind, "drop-between")
            );
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(origin.tcp_accepts.load(Ordering::SeqCst), 0);
    }
}
