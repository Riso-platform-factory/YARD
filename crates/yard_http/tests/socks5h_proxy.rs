//! `socks5h://` is accepted as a `network.proxy` scheme: the proxy URL parses,
//! the client is configured without warnings, credential-bearing proxies are rejected
//! without exposing credentials, and requests connect to the configured proxy endpoint.

use std::{
    future::Future,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
    thread::{self, JoinHandle},
    time::Duration,
};
use yard_http::{
    HttpClient, NetworkSettings,
    http_client::{AsyncBody, HttpClient as _},
};
use yard_log_capture::{Trace, capture_logs_on_all_threads};

fn diagnostics(trace: &Trace) -> Vec<(log::Level, String)> {
    trace
        .records()
        .into_iter()
        .filter(|d| d.target.starts_with("yard_http"))
        .map(|d| (d.level, d.message))
        .collect()
}

fn spans(trace: &Trace) -> Vec<(String, std::collections::BTreeMap<String, String>)> {
    trace
        .groups()
        .into_iter()
        .filter(|s| s.target.starts_with("yard_http"))
        .map(|s| (s.name, s.fields))
        .collect()
}

fn trace_events(
    trace: &Trace,
) -> Vec<(tracing::Level, std::collections::BTreeMap<String, String>)> {
    trace
        .lines()
        .into_iter()
        .filter(|e| e.target.starts_with("yard_http"))
        .map(|e| (e.level, e.fields))
        .collect()
}

fn block_on<F: Future>(future: F) -> F::Output {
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
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => thread::park(),
        }
    }
}

struct AcceptCounter {
    addr: SocketAddr,
    accepted: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl AcceptCounter {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let accepted = Arc::new(AtomicUsize::new(0));
        let accepted_thread = Arc::clone(&accepted);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            for incoming in listener.incoming() {
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(stream) = incoming else {
                    break;
                };
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                accepted_thread.fetch_add(1, Ordering::SeqCst);
                drop(stream);
            }
        });
        Self {
            addr,
            accepted,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for AcceptCounter {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

struct OriginServer {
    addr: SocketAddr,
    hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl OriginServer {
    fn start() -> Self {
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
                let hits_req = Arc::clone(&hits_thread);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 512];
                    loop {
                        match stream.read(&mut chunk) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => {
                                buf.extend_from_slice(&chunk[..n]);
                                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                    break;
                                }
                            }
                        }
                    }
                    hits_req.fetch_add(1, Ordering::SeqCst);
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    );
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
}

impl Drop for OriginServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[test]
fn socks5h_proxy_scheme_is_accepted_and_configured() {
    // 1. `HttpClient::new` accepts `socks5h://` without warnings and logs scheme://host:port.
    let client = capture_logs_on_all_threads(|trace| {
        let client = HttpClient::new(
            "Socks5hTest/1.0",
            &NetworkSettings {
                proxy: Some("socks5h://127.0.0.1:1080".to_owned()),
                ..Default::default()
            },
        )
        .unwrap();

        let all_spans = spans(trace);
        let cfg_spans: Vec<_> = all_spans
            .iter()
            .filter(|(name, _)| name == "http-configure")
            .collect();
        assert_eq!(
            cfg_spans.len(),
            1,
            "expected one http-configure: {cfg_spans:#?}"
        );
        assert_eq!(
            cfg_spans[0].1.get("proxy").map(|v| v.trim_matches('"')),
            Some("socks5h://127.0.0.1:1080"),
            "socks5h:// must parse and appear in http-configure, got: {:?}",
            cfg_spans[0]
        );
        assert!(
            diagnostics(trace).is_empty(),
            "valid socks5h:// must not log diagnostic warnings/errors: {:?}",
            diagnostics(trace)
        );
        assert!(
            trace_events(trace)
                .iter()
                .all(|(level, _)| *level != tracing::Level::WARN && *level != tracing::Level::ERROR),
            "valid socks5h:// must not emit WARN/ERROR during configure: {:?}",
            trace_events(trace)
        );
        client
    });

    // 2. Reconfigure to a credential-free proxy without warnings.
    capture_logs_on_all_threads(|trace| {
        client.reconfigure(&NetworkSettings {
            proxy: Some("socks5h://127.0.0.1:1081".to_owned()),
            ..Default::default()
        });
        let all_spans = spans(trace);
        let cfg_spans: Vec<_> = all_spans
            .iter()
            .filter(|(name, _)| name == "http-configure")
            .collect();
        assert_eq!(cfg_spans.len(), 1);
        assert_eq!(
            cfg_spans[0].1.get("proxy").map(|v| v.trim_matches('"')),
            Some("socks5h://127.0.0.1:1081"),
            "socks5h:// must log scheme://host:port: {:?}",
            cfg_spans[0]
        );
        assert!(
            diagnostics(trace).is_empty(),
            "reconfiguring to valid socks5h:// must not log warnings/errors: {:?}",
            diagnostics(trace)
        );
        assert!(
            trace_events(trace)
                .iter()
                .all(|(level, _)| *level != tracing::Level::WARN && *level != tracing::Level::ERROR),
            "valid socks5h:// must not emit WARN/ERROR: {:?}",
            trace_events(trace)
        );
    });

    // Credentials are invalid, and neither the warning nor other logs expose them.
    capture_logs_on_all_threads(|trace| {
        client.reconfigure(&NetworkSettings {
            proxy: Some("socks5h://alice:top-secret@127.0.0.1:1081".to_owned()),
            ..Default::default()
        });
        let all_spans = spans(trace);
        let cfg_spans: Vec<_> = all_spans
            .iter()
            .filter(|(name, _)| name == "http-configure")
            .collect();
        assert_eq!(cfg_spans.len(), 1);
        assert_eq!(
            cfg_spans[0].1.get("proxy").map(|v| v.trim_matches('"')),
            Some("invalid")
        );
        assert_eq!(
            diagnostics(trace),
            vec![(
                log::Level::Warn,
                "network.proxy must not contain a username or password".to_owned()
            )]
        );
        trace.assert_absent(&["alice", "top-secret", "@"], "proxy credentials leaked");
    });

    // 3. With a local TCP listener as the `socks5h://` target, a request attempts to connect
    //    to the proxy listener (proving the transport is configured) and never hits origin.
    let fake_socks = AcceptCounter::start();
    let origin = OriginServer::start();
    let socks_url = format!("socks5h://{}", fake_socks.addr);
    capture_logs_on_all_threads(|trace| {
        client.reconfigure(&NetworkSettings {
            proxy: Some(socks_url.clone()),
            ..Default::default()
        });
        assert!(
            diagnostics(trace).is_empty(),
            "configuring socks5h:// local listener must not log warnings: {:?}",
            diagnostics(trace)
        );
    });

    let url = format!("http://{}/check", origin.addr);
    let result = block_on(client.get(&url, AsyncBody::empty(), true));
    assert!(
        result.is_err(),
        "request through closed non-SOCKS listener must fail"
    );
    assert!(
        fake_socks.accepted.load(Ordering::SeqCst) >= 1,
        "client configured with {socks_url} must connect to the socks5h proxy endpoint"
    );
    assert_eq!(
        origin.hits.load(Ordering::SeqCst),
        0,
        "client configured with socks5h:// must not bypass proxy and hit origin"
    );
}
