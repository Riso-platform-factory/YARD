//! Contract tests for `c6-stream-reconnect` finding 1 (what ends an SSE stream
//! that reconnects, and what `SharedConnector` recognises from real local proxies
//! and servers):
//! - Through `EventStreamFailure`, every row of the contract table at first open,
//!   at reconnect after events were received, and without `reconnect`.
//! - Through `SharedConnector` and real local proxies/servers: closed port, proxy
//!   closing while tunneling, HTTP 502 and 407 to `CONNECT`, SOCKS5 refusing and
//!   asking for authentication, SOCKS5 name lookup failure then success, server
//!   closing (`Tls`) and resetting (`Transport`) during the TLS handshake,
//!   untrusted TLS certificate, invalid `network.proxy` (ordinary and managed),
//!   a proxy resolver that fails, returns empty, and then works, and SSE
//!   reconnecting after receiving events through a real proxy with 502, resume
//!   with `Last-Event-ID`, and terminal 407.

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

use rustls::{
    ServerConfig,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
};
use sse_support::{
    DeterministicJitter, ScriptedSseConnector, SseManualClock, poll_for_sleep_or_ready,
};
use std::{
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use support::{ConnectProxy, ParsedRequest, block_on, read_http_request, write_http_response};
use tls_support::{TEST_ROOT_CA_DER, TEST_SERVER_CERT_DER, TEST_SERVER_KEY_DER, TlsWsServer};
use ws_peer::{block_on_timeout, poll_pinned_timeout};
use yard_http::{
    EventStreamError, EventStreamOptions, HttpClient, NetworkSettings,
    http_client::{StatusCode, Url},
};

const WAIT: Duration = Duration::from_secs(30);
const RECONNECT_WAIT: Duration = Duration::from_secs(3);
const SECOND_RECONNECT_WAIT: Duration = Duration::from_secs(6);

fn test_client() -> HttpClient {
    HttpClient::new("SseReconnectCauses/1.0", &NetworkSettings::default())
        .unwrap()
        .for_caller("sse-reconnect-causes")
}

fn closed_port() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    addr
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

fn assert_no_reconnect_sleep(clock: &SseManualClock, label: &str) {
    let sleeps = clock.recorded_sleeps();
    assert!(
        !sleeps
            .iter()
            .any(|&d| d == RECONNECT_WAIT || d == SECOND_RECONNECT_WAIT),
        "{label}: terminal failure must not schedule a reconnect sleep, got {sleeps:?}"
    );
}

struct ScriptedConnectProxy {
    addr: SocketAddr,
    connect_hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl ScriptedConnectProxy {
    fn start(handler: impl Fn(usize, &mut TcpStream) + Send + Sync + 'static) -> Self {
        Self::start_with_request(move |attempt, _req, stream| handler(attempt, stream))
    }

    fn start_with_request(
        handler: impl Fn(usize, ParsedRequest, &mut TcpStream) + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let connect_hits = Arc::new(AtomicUsize::new(0));
        let connect_hits_thread = Arc::clone(&connect_hits);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let handler = Arc::new(handler);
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
                let hits = Arc::clone(&connect_hits_thread);
                let handler = Arc::clone(&handler);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                    let Some(req) = read_http_request(&mut stream) else {
                        return;
                    };
                    let attempt = hits.fetch_add(1, Ordering::SeqCst) + 1;
                    handler(attempt, req, &mut stream);
                });
            }
        });
        Self {
            addr,
            connect_hits,
            stop,
            handle: Some(handle),
        }
    }
}

fn tunnel_connect(req: &ParsedRequest, client: &mut TcpStream) {
    let Ok(upstream) = TcpStream::connect(&req.target) else {
        write_http_response(client, "502 Bad Gateway", &[], b"");
        return;
    };
    let _ = client.set_read_timeout(None);
    let _ = upstream.set_read_timeout(None);
    if client
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .is_err()
        || client.flush().is_err()
    {
        return;
    }
    let Ok(mut client_read) = client.try_clone() else {
        return;
    };
    let Ok(mut upstream_write) = upstream.try_clone() else {
        return;
    };
    let relay = thread::spawn(move || {
        let _ = io::copy(&mut client_read, &mut upstream_write);
        let _ = upstream_write.shutdown(Shutdown::Write);
    });
    let mut upstream_read = upstream;
    let _ = io::copy(&mut upstream_read, client);
    let _ = client.shutdown(Shutdown::Write);
    let _ = relay.join();
}

impl Drop for ScriptedConnectProxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[derive(Clone, Copy)]
enum SocksBehavior {
    Refuse,
    RequireAuth,
}

struct ScriptedSocks5Proxy {
    addr: SocketAddr,
    hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl ScriptedSocks5Proxy {
    fn start(behavior: impl Fn(usize) -> SocksBehavior + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_thread = Arc::clone(&hits);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let behavior = Arc::new(behavior);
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
                let hits = Arc::clone(&hits_thread);
                let behavior = Arc::clone(&behavior);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                    let mut greeting = [0u8; 2];
                    if stream.read_exact(&mut greeting).is_err() || greeting[0] != 0x05 {
                        return;
                    }
                    let mut methods = vec![0u8; usize::from(greeting[1])];
                    if stream.read_exact(&mut methods).is_err() {
                        return;
                    }
                    let attempt = hits.fetch_add(1, Ordering::SeqCst) + 1;
                    match behavior(attempt) {
                        SocksBehavior::RequireAuth => {
                            let _ = stream.write_all(&[0x05, 0x02]);
                            let _ = stream.flush();
                        }
                        SocksBehavior::Refuse => {
                            if stream.write_all(&[0x05, 0x00]).is_err() {
                                return;
                            }
                            let _ = stream.flush();
                            let mut req = [0u8; 4];
                            if stream.read_exact(&mut req).is_err() {
                                return;
                            }
                            let skip = match req[3] {
                                0x01 => 6,
                                0x03 => {
                                    let mut len = [0u8; 1];
                                    if stream.read_exact(&mut len).is_err() {
                                        return;
                                    }
                                    usize::from(len[0]) + 2
                                }
                                0x04 => 18,
                                _ => return,
                            };
                            let mut rest = vec![0u8; skip];
                            let _ = stream.read_exact(&mut rest);
                            let _ = stream.write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0]);
                            let _ = stream.flush();
                        }
                    }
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
}

impl Drop for ScriptedSocks5Proxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[derive(Clone, Copy)]
enum TlsBehavior {
    Close,
    Reset,
    UntrustedCert,
}

struct ScriptedTlsServer {
    addr: SocketAddr,
    accepts: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl ScriptedTlsServer {
    fn start(behavior: impl Fn(usize) -> TlsBehavior + Send + Sync + 'static) -> Self {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let certs = vec![CertificateDer::from(TEST_SERVER_CERT_DER.to_vec())];
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(TEST_SERVER_KEY_DER.to_vec()));
        let mut config = ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .expect("valid test TLS certificate and key");
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let config = Arc::new(config);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let accepts = Arc::new(AtomicUsize::new(0));
        let accepts_thread = Arc::clone(&accepts);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let behavior = Arc::new(behavior);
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
                let attempt = accepts_thread.fetch_add(1, Ordering::SeqCst) + 1;
                let config = Arc::clone(&config);
                let behavior = Arc::clone(&behavior);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                    match behavior(attempt) {
                        TlsBehavior::Close => {
                            let mut buf = [0u8; 4096];
                            let _ = stream.read(&mut buf);
                            let _ = stream.shutdown(Shutdown::Both);
                        }
                        TlsBehavior::Reset => {
                            // Read a single byte so unread ClientHello bytes remain queued;
                            // closing a TCP socket with unread data sends RST on macOS, Linux,
                            // and Windows.
                            let mut one = [0u8; 1];
                            let _ = stream.read(&mut one);
                            drop(stream);
                        }
                        TlsBehavior::UntrustedCert => {
                            if let Ok(mut conn) = rustls::ServerConnection::new(config) {
                                let _ = conn.complete_io(&mut stream);
                            }
                        }
                    }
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

impl Drop for ScriptedTlsServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn direct_resolver_client() -> HttpClient {
    let resolver = Arc::new(|_url: &Url| Ok(vec!["DIRECT".to_owned()]));
    HttpClient::new("SseReconnectDirect/1.0", &NetworkSettings::default())
        .unwrap()
        .with_proxy_resolver_for_test(resolver)
}

// ---------------------------------------------------------------------------
// 1. Contract table through the `EventStreamFailure` seam
// ---------------------------------------------------------------------------

#[test]
fn contract_table_via_failure_seam_at_open_reconnect_and_without_reconnect() {
    let client = test_client();
    let rows: [(&str, EventStreamError, bool); 11] = [
        ("proxy-temporary", EventStreamError::Proxy, true),
        ("tls-temporary", EventStreamError::Tls, true),
        ("proxy-permanent", EventStreamError::Proxy, false),
        ("tls-permanent", EventStreamError::Tls, false),
        ("timeout", EventStreamError::Timeout, true),
        ("transport", EventStreamError::Transport, true),
        ("bad-status-429", EventStreamError::BadStatus(429), true),
        ("bad-status-503", EventStreamError::BadStatus(503), true),
        ("bad-status-403", EventStreamError::BadStatus(403), false),
        (
            "redirect-302",
            EventStreamError::RedirectRefused(302),
            false,
        ),
        (
            "invalid-content-type",
            EventStreamError::InvalidContentType,
            false,
        ),
    ];

    for (label, error, temporary) in rows {
        // Without reconnect: always returns the error once.
        {
            let connector = Arc::new(ScriptedSseConnector::new());
            let clock = SseManualClock::new();
            let jitter = DeterministicJitter::passthrough();
            push_case_outcome(&connector, error, temporary);
            connector.push_ok_bytes(b"data: must-not-run\n\n".to_vec());

            let got = block_on_timeout(
                client.open_event_stream_with_connector_for_test(
                    EventStreamOptions::new(format!("https://sse.test/no-recon-{label}"))
                        .with_clock_for_test(Arc::new(clock.clone()))
                        .with_jitter_for_test(Arc::new(jitter)),
                    Arc::clone(&connector),
                ),
                WAIT,
            )
            .unwrap()
            .expect_err("without reconnect, open must fail");
            assert_eq!(got, error, "no-reconnect open case={label}");
            assert_eq!(connector.request_count(), 1, "case={label}");
        }

        // At first open with reconnect(true).
        {
            let connector = Arc::new(ScriptedSseConnector::new());
            let clock = SseManualClock::new();
            let jitter = DeterministicJitter::passthrough();
            push_case_outcome(&connector, error, temporary);
            connector.push_ok_bytes(b"data: recovered\n\n".to_vec());
            connector.push_status(StatusCode::NO_CONTENT);

            let mut open_fut = std::pin::pin!(
                client.open_event_stream_with_connector_for_test(
                    EventStreamOptions::new(format!("https://sse.test/open-{label}"))
                        .reconnect(true)
                        .with_clock_for_test(Arc::new(clock.clone()))
                        .with_jitter_for_test(Arc::new(jitter)),
                    Arc::clone(&connector),
                )
            );

            if temporary {
                let res = poll_for_sleep_or_ready(open_fut.as_mut(), &clock, RECONNECT_WAIT, WAIT);
                assert!(
                    res.is_ok(),
                    "open case={label}: temporary failure ({error:?}) must retry after 3 s, but open returned {:?}",
                    res.err().and_then(|r| r.err())
                );
                assert_eq!(connector.request_count(), 1, "open case={label}");
                clock.advance(RECONNECT_WAIT);
                let mut stream = poll_pinned_timeout(open_fut.as_mut(), WAIT)
                    .expect("open must succeed on attempt 2")
                    .unwrap_or_else(|e| panic!("open case={label}: attempt 2 failed: {e:?}"));
                assert_eq!(
                    block_on_timeout(stream.next(), WAIT)
                        .unwrap()
                        .unwrap()
                        .unwrap()
                        .data,
                    "recovered",
                    "open case={label}"
                );
                assert_eq!(connector.request_count(), 2, "open case={label}");
                assert!(clock.wait_for_exact_sleep(RECONNECT_WAIT, WAIT));
                clock.advance(RECONNECT_WAIT);
                assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
            } else {
                let got = poll_pinned_timeout(open_fut.as_mut(), WAIT)
                    .expect("permanent failure must finish immediately")
                    .expect_err("permanent failure must return Err");
                assert_eq!(got, error, "open case={label}");
                assert_eq!(connector.request_count(), 1, "open case={label}");
                assert_no_reconnect_sleep(&clock, label);
            }
        }

        // At reconnect after events were received.
        {
            let connector = Arc::new(ScriptedSseConnector::new());
            let clock = SseManualClock::new();
            let jitter = DeterministicJitter::passthrough();
            connector.push_ok_bytes(b"id: e1\ndata: before\n\n".to_vec());
            push_case_outcome(&connector, error, temporary);
            connector.push_ok_bytes(b"data: after\n\n".to_vec());
            connector.push_status(StatusCode::NO_CONTENT);

            let mut stream = block_on_timeout(
                client.open_event_stream_with_connector_for_test(
                    EventStreamOptions::new(format!("https://sse.test/recon-{label}"))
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
                "before",
                "reconnect case={label}"
            );
            assert!(clock.wait_for_exact_sleep(RECONNECT_WAIT, WAIT));
            clock.advance(RECONNECT_WAIT);

            if temporary {
                let ev = {
                    let mut next_fut = std::pin::pin!(stream.next());
                    let res = poll_for_sleep_or_ready(
                        next_fut.as_mut(),
                        &clock,
                        SECOND_RECONNECT_WAIT,
                        WAIT,
                    );
                    assert!(
                        res.is_ok(),
                        "reconnect case={label}: temporary failure ({error:?}) after events must retry after 6 s, but next() returned {:?}",
                        res.err()
                    );
                    clock.advance(SECOND_RECONNECT_WAIT);
                    poll_pinned_timeout(next_fut.as_mut(), WAIT)
                        .expect("attempt 3 must deliver event")
                        .unwrap_or_else(|| {
                            panic!("reconnect case={label}: expected event, got None")
                        })
                        .unwrap_or_else(|e| {
                            panic!("reconnect case={label}: attempt 3 failed: {e:?}")
                        })
                };
                assert_eq!(ev.data, "after", "reconnect case={label}");
                assert_eq!(connector.request_count(), 3, "reconnect case={label}");
                assert_eq!(
                    connector.recorded_requests()[2].last_event_id(),
                    Some("e1"),
                    "reconnect case={label}: Last-Event-ID must persist"
                );
                assert!(clock.wait_for_exact_sleep(RECONNECT_WAIT, WAIT));
                clock.advance(RECONNECT_WAIT);
                assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
            } else {
                let got = block_on_timeout(stream.next(), WAIT)
                    .unwrap()
                    .unwrap_or_else(|| panic!("reconnect case={label}: expected error, got None"))
                    .expect_err("permanent failure must stop reconnect");
                assert_eq!(got, error, "reconnect case={label}");
                assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());
                assert_eq!(connector.request_count(), 2, "reconnect case={label}");
            }
        }
    }
}

fn push_case_outcome(connector: &ScriptedSseConnector, error: EventStreamError, temporary: bool) {
    match error {
        EventStreamError::BadStatus(code) | EventStreamError::RedirectRefused(code) => {
            connector.push_status(StatusCode::from_u16(code).unwrap());
        }
        EventStreamError::InvalidContentType => {
            connector.push_response(
                StatusCode::OK,
                sse_support::content_type_header("application/json"),
                sse_support::ChunkedBody::from_bytes(Vec::new()),
            );
        }
        _ => connector.push_failure(error, temporary),
    }
}

// ---------------------------------------------------------------------------
// 2. Real local proxies and servers through `SharedConnector`
// ---------------------------------------------------------------------------

#[test]
fn closed_proxy_port_retries_with_reconnect_and_fails_once_without() {
    let closed = closed_port();
    let proxy_url = format!("http://{closed}");
    let url = "https://origin.invalid/closed-proxy";

    // Without reconnect: Proxy, once.
    let client = HttpClient::new(
        "SseClosedProxy/1.0",
        &NetworkSettings {
            proxy: Some(proxy_url.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    let err = block_on(client.open_event_stream(EventStreamOptions::new(url)))
        .expect_err("closed proxy port must fail");
    assert_eq!(err, EventStreamError::Proxy);

    // With reconnect: retries; reconfiguring to a 407 proxy lets attempt 2 run and end cleanly.
    let terminal_proxy = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    let clock = SseManualClock::new();
    let jitter = DeterministicJitter::passthrough();
    let mut open_fut = std::pin::pin!(
        client.open_event_stream(
            EventStreamOptions::new(url)
                .reconnect(true)
                .with_clock_for_test(Arc::new(clock.clone()))
                .with_jitter_for_test(Arc::new(jitter)),
        )
    );
    let res = poll_for_sleep_or_ready(open_fut.as_mut(), &clock, RECONNECT_WAIT, WAIT);
    assert!(
        res.is_ok(),
        "closed proxy port with reconnect must schedule a 3 s retry, but open returned {:?}",
        res.err().and_then(|r| r.err())
    );
    client.reconfigure(&NetworkSettings {
        proxy: Some(format!("http://{}", terminal_proxy.addr)),
        ..Default::default()
    });
    clock.advance(RECONNECT_WAIT);
    let err = poll_pinned_timeout(open_fut.as_mut(), WAIT)
        .expect("407 proxy on attempt 2 must end open")
        .expect_err("407 proxy must return Err");
    assert_eq!(err, EventStreamError::Proxy);
    assert_eq!(terminal_proxy.connect_hits.load(Ordering::SeqCst), 1);
}

#[test]
fn proxy_closing_while_tunneling_retries_then_stops_on_407() {
    let proxy = ScriptedConnectProxy::start(|attempt, stream| {
        if attempt <= 2 {
            let _ = stream.shutdown(Shutdown::Both);
        } else {
            write_http_response(stream, "407 Proxy Authentication Required", &[], b"");
        }
    });
    let client = HttpClient::new(
        "SseTunnelClose/1.0",
        &NetworkSettings {
            proxy: Some(format!("http://{}", proxy.addr)),
            ..Default::default()
        },
    )
    .unwrap();
    let url = "https://origin.invalid/tunnel-close";

    // Without reconnect: Proxy, 1 hit.
    let err = block_on(client.open_event_stream(EventStreamOptions::new(url)))
        .expect_err("proxy closing while tunneling must fail");
    assert_eq!(err, EventStreamError::Proxy);
    assert_eq!(proxy.connect_hits.load(Ordering::SeqCst), 1);

    // Reset counter so attempt 1 closes, attempt 2 closes, attempt 3 answers 407.
    proxy.connect_hits.store(0, Ordering::SeqCst);
    let clock = SseManualClock::new();
    let jitter = DeterministicJitter::passthrough();
    let mut open_fut = std::pin::pin!(
        client.open_event_stream(
            EventStreamOptions::new(url)
                .reconnect(true)
                .with_clock_for_test(Arc::new(clock.clone()))
                .with_jitter_for_test(Arc::new(jitter)),
        )
    );
    let res = poll_for_sleep_or_ready(open_fut.as_mut(), &clock, RECONNECT_WAIT, WAIT);
    assert!(
        res.is_ok(),
        "proxy closing while tunneling with reconnect must retry after 3 s, got {:?}",
        res.err().and_then(|r| r.err())
    );
    assert_eq!(proxy.connect_hits.load(Ordering::SeqCst), 1);
    clock.advance(RECONNECT_WAIT);

    let res = poll_for_sleep_or_ready(open_fut.as_mut(), &clock, SECOND_RECONNECT_WAIT, WAIT);
    assert!(
        res.is_ok(),
        "second tunnel close must retry after 6 s, got {:?}",
        res.err().and_then(|r| r.err())
    );
    assert_eq!(proxy.connect_hits.load(Ordering::SeqCst), 2);
    clock.advance(SECOND_RECONNECT_WAIT);

    let err = poll_pinned_timeout(open_fut.as_mut(), WAIT)
        .expect("attempt 3 answering 407 must end open")
        .expect_err("407 must return Err");
    assert_eq!(err, EventStreamError::Proxy);
    assert_eq!(proxy.connect_hits.load(Ordering::SeqCst), 3);
}

#[test]
fn proxy_answering_502_to_connect_retries_then_stops_on_407() {
    let proxy = ScriptedConnectProxy::start(|attempt, stream| {
        let status = if attempt <= 2 {
            "502 Bad Gateway"
        } else {
            "407 Proxy Authentication Required"
        };
        write_http_response(stream, status, &[], b"");
    });
    let client = HttpClient::new(
        "SseConnect502/1.0",
        &NetworkSettings {
            proxy: Some(format!("http://{}", proxy.addr)),
            ..Default::default()
        },
    )
    .unwrap();
    let url = "https://origin.invalid/connect-502";

    // Without reconnect: Proxy, 1 hit.
    let err = block_on(client.open_event_stream(EventStreamOptions::new(url)))
        .expect_err("502 to CONNECT must fail");
    assert_eq!(err, EventStreamError::Proxy);
    assert_eq!(proxy.connect_hits.load(Ordering::SeqCst), 1);

    // With reconnect: attempts 1 and 2 (502) retry, attempt 3 (407) ends.
    proxy.connect_hits.store(0, Ordering::SeqCst);
    let clock = SseManualClock::new();
    let jitter = DeterministicJitter::passthrough();
    let mut open_fut = std::pin::pin!(
        client.open_event_stream(
            EventStreamOptions::new(url)
                .reconnect(true)
                .with_clock_for_test(Arc::new(clock.clone()))
                .with_jitter_for_test(Arc::new(jitter)),
        )
    );
    let res = poll_for_sleep_or_ready(open_fut.as_mut(), &clock, RECONNECT_WAIT, WAIT);
    assert!(
        res.is_ok(),
        "502 to CONNECT with reconnect must retry after 3 s, got {:?}",
        res.err().and_then(|r| r.err())
    );
    assert_eq!(proxy.connect_hits.load(Ordering::SeqCst), 1);
    clock.advance(RECONNECT_WAIT);

    let res = poll_for_sleep_or_ready(open_fut.as_mut(), &clock, SECOND_RECONNECT_WAIT, WAIT);
    assert!(
        res.is_ok(),
        "second 502 must retry after 6 s, got {:?}",
        res.err().and_then(|r| r.err())
    );
    assert_eq!(proxy.connect_hits.load(Ordering::SeqCst), 2);
    clock.advance(SECOND_RECONNECT_WAIT);

    let err = poll_pinned_timeout(open_fut.as_mut(), WAIT)
        .expect("attempt 3 answering 407 must end open")
        .expect_err("407 must return Err");
    assert_eq!(err, EventStreamError::Proxy);
    assert_eq!(proxy.connect_hits.load(Ordering::SeqCst), 3);
}

#[test]
fn proxy_answering_407_to_connect_ends_immediately_with_and_without_reconnect() {
    let proxy = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    let client = HttpClient::new(
        "SseConnect407/1.0",
        &NetworkSettings {
            proxy: Some(format!("http://{}", proxy.addr)),
            ..Default::default()
        },
    )
    .unwrap();
    let url = "https://origin.invalid/connect-407";

    for reconnect in [false, true] {
        let before = proxy.connect_hits.load(Ordering::SeqCst);
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::passthrough();
        let err = block_on_timeout(
            client.open_event_stream(
                EventStreamOptions::new(url)
                    .reconnect(reconnect)
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter)),
            ),
            WAIT,
        )
        .unwrap()
        .expect_err("407 to CONNECT must fail");
        assert_eq!(err, EventStreamError::Proxy, "reconnect={reconnect}");
        assert_eq!(
            proxy.connect_hits.load(Ordering::SeqCst),
            before + 1,
            "reconnect={reconnect}: 407 must hit proxy exactly once"
        );
        assert_no_reconnect_sleep(&clock, "connect-407");
    }
}

#[test]
fn socks_refusing_retries_then_stops_on_auth() {
    let socks = ScriptedSocks5Proxy::start(|attempt| {
        if attempt <= 2 {
            SocksBehavior::Refuse
        } else {
            SocksBehavior::RequireAuth
        }
    });
    let client = HttpClient::new(
        "SseSocksRefuse/1.0",
        &NetworkSettings {
            proxy: Some(format!("socks5h://{}", socks.addr)),
            ..Default::default()
        },
    )
    .unwrap();
    let url = "https://origin.invalid/socks-refuse";

    let err = block_on(client.open_event_stream(EventStreamOptions::new(url)))
        .expect_err("refusing SOCKS5 must fail");
    assert_eq!(err, EventStreamError::Proxy);
    assert_eq!(socks.hits.load(Ordering::SeqCst), 1);

    socks.hits.store(0, Ordering::SeqCst);
    let clock = SseManualClock::new();
    let jitter = DeterministicJitter::passthrough();
    let mut open_fut = std::pin::pin!(
        client.open_event_stream(
            EventStreamOptions::new(url)
                .reconnect(true)
                .with_clock_for_test(Arc::new(clock.clone()))
                .with_jitter_for_test(Arc::new(jitter)),
        )
    );
    let res = poll_for_sleep_or_ready(open_fut.as_mut(), &clock, RECONNECT_WAIT, WAIT);
    assert!(
        res.is_ok(),
        "SOCKS5 refusal with reconnect must retry after 3 s, got {:?}",
        res.err().and_then(|r| r.err())
    );
    assert_eq!(socks.hits.load(Ordering::SeqCst), 1);
    clock.advance(RECONNECT_WAIT);

    let res = poll_for_sleep_or_ready(open_fut.as_mut(), &clock, SECOND_RECONNECT_WAIT, WAIT);
    assert!(
        res.is_ok(),
        "second SOCKS5 refusal must retry after 6 s, got {:?}",
        res.err().and_then(|r| r.err())
    );
    assert_eq!(socks.hits.load(Ordering::SeqCst), 2);
    clock.advance(SECOND_RECONNECT_WAIT);

    let err = poll_pinned_timeout(open_fut.as_mut(), WAIT)
        .expect("SOCKS5 auth requirement on attempt 3 must end open")
        .expect_err("SOCKS5 auth requirement must return Err");
    assert_eq!(err, EventStreamError::Proxy);
    assert_eq!(socks.hits.load(Ordering::SeqCst), 3);
}

#[test]
fn socks_requiring_auth_ends_immediately_with_and_without_reconnect() {
    let url = "https://origin.invalid/socks-auth";
    let auth_socks = ScriptedSocks5Proxy::start(|_| SocksBehavior::RequireAuth);
    let auth_client = HttpClient::new(
        "SseSocksAuth/1.0",
        &NetworkSettings {
            proxy: Some(format!("socks5h://{}", auth_socks.addr)),
            ..Default::default()
        },
    )
    .unwrap();
    for reconnect in [false, true] {
        let before = auth_socks.hits.load(Ordering::SeqCst);
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::passthrough();
        let err = block_on_timeout(
            auth_client.open_event_stream(
                EventStreamOptions::new(url)
                    .reconnect(reconnect)
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter)),
            ),
            WAIT,
        )
        .unwrap()
        .expect_err("SOCKS5 requiring auth must fail");
        assert_eq!(err, EventStreamError::Proxy, "reconnect={reconnect}");
        assert_eq!(
            auth_socks.hits.load(Ordering::SeqCst),
            before + 1,
            "reconnect={reconnect}: SOCKS5 auth must hit proxy once"
        );
        assert_no_reconnect_sleep(&clock, "socks-auth");
    }
}

#[test]
fn socks_name_lookup_failure_retries_until_lookup_works() {
    let auth_socks = ScriptedSocks5Proxy::start(|_| SocksBehavior::RequireAuth);
    let auth_addr = auth_socks.addr;
    let lookup_calls = Arc::new(AtomicUsize::new(0));
    let calls_hook = Arc::clone(&lookup_calls);
    let client = HttpClient::new(
        "SseSocksDns/1.0",
        &NetworkSettings {
            proxy: Some("socks5h://proxy.invalid:1080".to_owned()),
            ..Default::default()
        },
    )
    .unwrap()
    .with_socks_lookup_for_test(Arc::new(move |_, _| {
        let n = calls_hook.fetch_add(1, Ordering::SeqCst) + 1;
        if n == 1 {
            Err(io::Error::new(io::ErrorKind::NotFound, "no such host"))
        } else {
            Ok(vec![auth_addr])
        }
    }));

    // Without reconnect: Proxy, 1 lookup.
    let err = block_on(
        client.open_event_stream(EventStreamOptions::new("https://origin.invalid/socks-dns")),
    )
    .expect_err("failed SOCKS lookup must fail");
    assert_eq!(err, EventStreamError::Proxy);
    assert_eq!(lookup_calls.load(Ordering::SeqCst), 1);

    // With reconnect: call 1 fails, sleeps 3 s, call 2 resolves to auth SOCKS proxy and ends.
    lookup_calls.store(0, Ordering::SeqCst);
    let calls_hook2 = Arc::clone(&lookup_calls);
    let client = HttpClient::new(
        "SseSocksDnsRetry/1.0",
        &NetworkSettings {
            proxy: Some("socks5h://proxy.invalid:1080".to_owned()),
            ..Default::default()
        },
    )
    .unwrap()
    .with_socks_lookup_for_test(Arc::new(move |_, _| {
        let n = calls_hook2.fetch_add(1, Ordering::SeqCst) + 1;
        if n == 1 {
            Err(io::Error::new(io::ErrorKind::NotFound, "no such host"))
        } else {
            Ok(vec![auth_addr])
        }
    }));
    let clock = SseManualClock::new();
    let jitter = DeterministicJitter::passthrough();
    let mut open_fut = std::pin::pin!(
        client.open_event_stream(
            EventStreamOptions::new("https://origin.invalid/socks-dns-retry")
                .reconnect(true)
                .with_clock_for_test(Arc::new(clock.clone()))
                .with_jitter_for_test(Arc::new(jitter)),
        )
    );
    let res = poll_for_sleep_or_ready(open_fut.as_mut(), &clock, RECONNECT_WAIT, WAIT);
    assert!(
        res.is_ok(),
        "SOCKS name lookup failure with reconnect must retry after 3 s, got {:?}",
        res.err().and_then(|r| r.err())
    );
    assert_eq!(lookup_calls.load(Ordering::SeqCst), 1);
    clock.advance(RECONNECT_WAIT);

    let err = poll_pinned_timeout(open_fut.as_mut(), WAIT)
        .expect("attempt 2 must reach auth SOCKS proxy and end")
        .expect_err("auth SOCKS proxy must return Err");
    assert_eq!(err, EventStreamError::Proxy);
    assert_eq!(lookup_calls.load(Ordering::SeqCst), 2);
    assert_eq!(auth_socks.hits.load(Ordering::SeqCst), 1);
}

fn check_tls_handshake_interruption(
    label: &str,
    fail_kind: TlsBehavior,
    expected_err: EventStreamError,
) {
    let server = ScriptedTlsServer::start(move |attempt| {
        if attempt <= 2 {
            fail_kind
        } else {
            TlsBehavior::UntrustedCert
        }
    });
    let client = direct_resolver_client();
    let url = format!("https://{}/{}", server.addr, label);

    // Without reconnect: expected error, 1 accept.
    let err = block_on(client.open_event_stream(EventStreamOptions::new(&url)))
        .expect_err("close/reset during TLS handshake must fail");
    assert_eq!(err, expected_err, "case={label}");
    assert_eq!(server.accepts.load(Ordering::SeqCst), 1, "case={label}");

    // With reconnect: attempts 1 and 2 retry, attempt 3 presents untrusted cert and ends.
    server.accepts.store(0, Ordering::SeqCst);
    let clock = SseManualClock::new();
    let jitter = DeterministicJitter::passthrough();
    let mut open_fut = std::pin::pin!(
        client.open_event_stream(
            EventStreamOptions::new(&url)
                .reconnect(true)
                .with_clock_for_test(Arc::new(clock.clone()))
                .with_jitter_for_test(Arc::new(jitter)),
        )
    );
    let res = poll_for_sleep_or_ready(open_fut.as_mut(), &clock, RECONNECT_WAIT, WAIT);
    assert!(
        res.is_ok(),
        "case={label}: close/reset during TLS handshake with reconnect must retry after 3 s, got {:?}",
        res.err().and_then(|r| r.err())
    );
    assert!(wait_for_counter(&server.accepts, 1, WAIT));
    clock.advance(RECONNECT_WAIT);

    let res = poll_for_sleep_or_ready(open_fut.as_mut(), &clock, SECOND_RECONNECT_WAIT, WAIT);
    assert!(
        res.is_ok(),
        "case={label}: second close/reset must retry after 6 s, got {:?}",
        res.err().and_then(|r| r.err())
    );
    assert!(wait_for_counter(&server.accepts, 2, WAIT));
    clock.advance(SECOND_RECONNECT_WAIT);

    let err = poll_pinned_timeout(open_fut.as_mut(), WAIT)
        .expect("attempt 3 untrusted cert must end open")
        .expect_err("untrusted cert must return Err");
    assert_eq!(err, EventStreamError::Tls, "case={label}");
    assert_eq!(server.accepts.load(Ordering::SeqCst), 3, "case={label}");
}

#[test]
fn server_closing_during_tls_handshake_retries_then_stops_on_untrusted_cert() {
    check_tls_handshake_interruption("tls-close", TlsBehavior::Close, EventStreamError::Tls);
}

#[test]
fn server_resetting_during_tls_handshake_retries_then_stops_on_untrusted_cert() {
    check_tls_handshake_interruption("tls-reset", TlsBehavior::Reset, EventStreamError::Transport);
}

#[test]
fn untrusted_tls_certificate_ends_immediately_with_and_without_reconnect() {
    let server = TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], |_req, stream| {
        write_http_response(
            stream,
            "200 OK",
            &[("Content-Type", "text/event-stream")],
            b"",
        );
    });
    let client = direct_resolver_client();
    let url = server.https_url("/untrusted-cert");

    for reconnect in [false, true] {
        let before = server.tcp_accepts.load(Ordering::SeqCst);
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::passthrough();
        let err = block_on_timeout(
            client.open_event_stream(
                EventStreamOptions::new(&url)
                    .reconnect(reconnect)
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter)),
            ),
            WAIT,
        )
        .unwrap()
        .expect_err("untrusted certificate must fail");
        assert_eq!(err, EventStreamError::Tls, "reconnect={reconnect}");
        assert_eq!(
            server.tcp_accepts.load(Ordering::SeqCst),
            before + 1,
            "reconnect={reconnect}: untrusted cert must hit server once"
        );
        assert_no_reconnect_sleep(&clock, "untrusted-cert");
    }
}

#[test]
fn invalid_network_proxy_and_managed_proxy_end_immediately() {
    for managed in [false, true] {
        let client = HttpClient::new_with_managed_proxy(
            "SseInvalidProxy/1.0",
            &NetworkSettings {
                proxy: Some("not a proxy url".to_owned()),
                ..Default::default()
            },
            managed,
        )
        .unwrap();
        for reconnect in [false, true] {
            let clock = SseManualClock::new();
            let jitter = DeterministicJitter::passthrough();
            let err = block_on_timeout(
                client.open_event_stream(
                    EventStreamOptions::new("https://origin.invalid/invalid-proxy")
                        .reconnect(reconnect)
                        .with_clock_for_test(Arc::new(clock.clone()))
                        .with_jitter_for_test(Arc::new(jitter)),
                ),
                WAIT,
            )
            .unwrap()
            .expect_err("invalid proxy must fail");
            assert_eq!(
                err,
                EventStreamError::Proxy,
                "managed={managed} reconnect={reconnect}"
            );
            assert_no_reconnect_sleep(&clock, "invalid-proxy");
        }
    }
}

#[test]
fn resolver_failure_and_empty_answer_retry_until_resolver_works() {
    let terminal_proxy = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    let proxy_url = format!("http://{}", terminal_proxy.addr);
    let url = "https://origin.invalid/resolver-retry";

    // Without reconnect: fails once on resolver error.
    {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_hook = Arc::clone(&calls);
        let proxy_url_hook = proxy_url.clone();
        let resolver = Arc::new(move |_: &Url| {
            let n = calls_hook.fetch_add(1, Ordering::SeqCst) + 1;
            if n == 1 {
                Err("HTTP proxy: OS proxy resolution failed; set network.proxy".to_owned())
            } else {
                Ok(vec![proxy_url_hook.clone()])
            }
        });
        let client = HttpClient::new("SseResolverNoRetry/1.0", &NetworkSettings::default())
            .unwrap()
            .with_proxy_resolver_for_test(resolver);
        let err = block_on(client.open_event_stream(EventStreamOptions::new(url)))
            .expect_err("resolver failure must fail");
        assert_eq!(err, EventStreamError::Proxy);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(terminal_proxy.connect_hits.load(Ordering::SeqCst), 0);
    }

    // With reconnect: call 1 fails, call 2 returns empty, call 3 returns 407 proxy and ends.
    {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_hook = Arc::clone(&calls);
        let seen_errors = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let seen_hook = Arc::clone(&seen_errors);
        let proxy_url_hook = proxy_url.clone();
        let resolver = Arc::new(move |_: &Url| {
            let n = calls_hook.fetch_add(1, Ordering::SeqCst) + 1;
            match n {
                1 => {
                    seen_hook.lock().unwrap().push("err");
                    Err("HTTP proxy: OS proxy resolution timed out; set network.proxy".to_owned())
                }
                2 => {
                    seen_hook.lock().unwrap().push("empty");
                    Ok(Vec::new())
                }
                _ => {
                    seen_hook.lock().unwrap().push("proxy");
                    Ok(vec![proxy_url_hook.clone()])
                }
            }
        });
        let client = HttpClient::new("SseResolverRetry/1.0", &NetworkSettings::default())
            .unwrap()
            .with_proxy_resolver_for_test(resolver);
        let clock = SseManualClock::new();
        let jitter = DeterministicJitter::passthrough();
        let mut open_fut = std::pin::pin!(
            client.open_event_stream(
                EventStreamOptions::new(url)
                    .reconnect(true)
                    .with_clock_for_test(Arc::new(clock.clone()))
                    .with_jitter_for_test(Arc::new(jitter)),
            )
        );

        let res = poll_for_sleep_or_ready(open_fut.as_mut(), &clock, RECONNECT_WAIT, WAIT);
        assert!(
            res.is_ok(),
            "resolver error with reconnect must retry after 3 s, got {:?}",
            res.err().and_then(|r| r.err())
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        clock.advance(RECONNECT_WAIT);

        let res = poll_for_sleep_or_ready(open_fut.as_mut(), &clock, SECOND_RECONNECT_WAIT, WAIT);
        assert!(
            res.is_ok(),
            "empty resolver answer with reconnect must retry after 6 s, got {:?}",
            res.err().and_then(|r| r.err())
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        clock.advance(SECOND_RECONNECT_WAIT);

        let err = poll_pinned_timeout(open_fut.as_mut(), WAIT)
            .expect("attempt 3 reaching 407 proxy must end open")
            .expect_err("407 proxy must return Err");
        assert_eq!(err, EventStreamError::Proxy);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert_eq!(terminal_proxy.connect_hits.load(Ordering::SeqCst), 1);
        assert_eq!(*seen_errors.lock().unwrap(), vec!["err", "empty", "proxy"]);
    }
}

#[test]
fn sse_reconnect_after_events_through_real_proxy_retries_502_resumes_then_stops_on_407() {
    let seen_last_ids = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
    let seen_last_ids_srv = Arc::clone(&seen_last_ids);
    let origin_hits = Arc::new(AtomicUsize::new(0));
    let origin_hits_srv = Arc::clone(&origin_hits);
    let origin = TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], move |req, stream| {
        let hit = origin_hits_srv.fetch_add(1, Ordering::SeqCst) + 1;
        seen_last_ids_srv
            .lock()
            .unwrap()
            .push(req.header("last-event-id").map(str::to_owned));
        let body = if hit == 1 {
            b"id: evt-1\ndata: first\n\n".as_slice()
        } else {
            b"id: evt-2\ndata: resumed\n\n".as_slice()
        };
        write_http_response(
            stream,
            "200 OK",
            &[("Content-Type", "text/event-stream")],
            body,
        );
    });

    // Attempt 1 tunnels (serves evt-1 + EOF), attempt 2 returns 502 (retries),
    // attempt 3 tunnels (serves evt-2 with Last-Event-ID + EOF), attempt 4 returns 407 (ends).
    let proxy = ScriptedConnectProxy::start_with_request(|attempt, req, stream| match attempt {
        1 | 3 => tunnel_connect(&req, stream),
        2 => write_http_response(stream, "502 Bad Gateway", &[], b""),
        _ => write_http_response(stream, "407 Proxy Authentication Required", &[], b""),
    });

    let client = HttpClient::new(
        "SseProxyAfterEvents/1.0",
        &NetworkSettings {
            proxy: Some(format!("http://{}", proxy.addr)),
            ..Default::default()
        },
    )
    .unwrap()
    .with_stream_root_for_test(TEST_ROOT_CA_DER);

    let clock = SseManualClock::new();
    let jitter = DeterministicJitter::passthrough();
    let mut stream = block_on_timeout(
        client.open_event_stream(
            EventStreamOptions::new(origin.https_url("/after-events"))
                .reconnect(true)
                .with_clock_for_test(Arc::new(clock.clone()))
                .with_jitter_for_test(Arc::new(jitter)),
        ),
        WAIT,
    )
    .unwrap()
    .expect("initial SSE open through real proxy must succeed");

    let ev1 = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("expected first event")
        .expect("first event must be Ok");
    assert_eq!(ev1.data, "first");
    assert_eq!(ev1.id.as_deref(), Some("evt-1"));

    // After EOF on attempt 1 (consecutive_failures reset by evt-1), SSE sleeps 3 s.
    assert!(clock.wait_for_exact_sleep(RECONNECT_WAIT, WAIT));
    clock.advance(RECONNECT_WAIT);

    // Attempt 2 hits 502 at the real proxy and must retry after 6 s (not terminate with Proxy).
    let ev2 = {
        let mut next_fut = std::pin::pin!(stream.next());
        let res = poll_for_sleep_or_ready(next_fut.as_mut(), &clock, SECOND_RECONNECT_WAIT, WAIT);
        assert!(
            res.is_ok(),
            "502 after events through real proxy must retry after 6 s, got {:?}",
            res.err()
        );
        assert_eq!(proxy.connect_hits.load(Ordering::SeqCst), 2);
        clock.advance(SECOND_RECONNECT_WAIT);
        poll_pinned_timeout(next_fut.as_mut(), WAIT)
            .expect("attempt 3 must deliver resumed event")
            .expect("expected resumed event")
            .expect("resumed event must be Ok")
    };
    assert_eq!(ev2.data, "resumed");
    assert_eq!(ev2.id.as_deref(), Some("evt-2"));

    // After EOF on attempt 3 (consecutive_failures reset by evt-2), SSE sleeps 3 s.
    assert!(clock.wait_for_exact_sleep(RECONNECT_WAIT, WAIT));
    clock.advance(RECONNECT_WAIT);

    // Attempt 4 hits 407 at the real proxy and must terminate with Proxy.
    let err = block_on_timeout(stream.next(), WAIT)
        .unwrap()
        .expect("expected terminal Proxy error")
        .expect_err("407 must terminate the stream");
    assert_eq!(err, EventStreamError::Proxy);
    assert!(block_on_timeout(stream.next(), WAIT).unwrap().is_none());

    assert_eq!(proxy.connect_hits.load(Ordering::SeqCst), 4);
    assert_eq!(origin_hits.load(Ordering::SeqCst), 2);
    assert_eq!(
        *seen_last_ids.lock().unwrap(),
        vec![None, Some("evt-1".to_owned())]
    );
}
