//! A SOCKS proxy host name is not resolved at configuration:
//! - `HttpClient::new` and `reconfigure` with `socks5://no-such-host.invalid:1080` return
//!   without a DNS failure;
//! - a request then fails with a proxy error;
//! - a later `reconfigure` to a working setting succeeds (the failure is not kept).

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
    http_client::{AsyncBody, HttpClient as _, StatusCode},
    read_limited,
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

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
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
fn socks_host_name_is_resolved_at_request_not_at_configuration() {
    let origin = OriginServer::start();
    let bad_socks = NetworkSettings {
        proxy: Some("socks5://no-such-host.invalid:1080".to_owned()),
        ..Default::default()
    };

    // 1. `HttpClient::new` returns at once without a DNS failure or warning.
    let client = capture_logs_on_all_threads(|trace| {
        let client = HttpClient::new("SocksDnsTest/1.0", &bad_socks).unwrap();
        let all_spans = spans(trace);
        let cfg_spans: Vec<_> = all_spans
            .iter()
            .filter(|(name, _)| name == "http-configure")
            .collect();
        assert_eq!(cfg_spans.len(), 1);
        assert_eq!(
            cfg_spans[0].1.get("proxy").map(|v| v.trim_matches('"')),
            Some("socks5://no-such-host.invalid:1080"),
            "expected configured socks5 proxy in http-configure, got: {:?}",
            cfg_spans[0]
        );
        assert!(
            diagnostics(trace).is_empty(),
            "HttpClient::new with SOCKS hostname must not resolve DNS or log WARN at configure: {:?}",
            diagnostics(trace)
        );
        assert!(
            trace_events(trace)
                .iter()
                .all(|(level, _)| *level != tracing::Level::WARN && *level != tracing::Level::ERROR),
            "HttpClient::new with SOCKS hostname must not emit WARN/ERROR at configure: {:?}",
            trace_events(trace)
        );
        client
    });

    // 2. `reconfigure` with the same unresolvable SOCKS hostname also returns without a DNS failure.
    capture_logs_on_all_threads(|trace| {
        client.reconfigure(&bad_socks);
        assert!(
            diagnostics(trace).is_empty(),
            "reconfigure with SOCKS hostname must not resolve DNS or log WARN at configure: {:?}",
            diagnostics(trace)
        );
        assert!(
            trace_events(trace)
                .iter()
                .all(|(level, _)| *level != tracing::Level::WARN && *level != tracing::Level::ERROR),
            "reconfigure with SOCKS hostname must not emit WARN/ERROR at configure: {:?}",
            trace_events(trace)
        );
    });

    // 3. A request then fails with a proxy error and does not reach origin.
    let result = block_on(client.get(
        &origin.url("/secret-path?token=abc"),
        AsyncBody::empty(),
        true,
    ));
    let err = result
        .map(|r| r.status())
        .expect_err("request through unresolvable SOCKS proxy must fail");
    let err_lower = err.to_string().to_ascii_lowercase();
    assert!(
        err_lower.contains("proxy"),
        "request through unresolvable SOCKS proxy must fail with a proxy error, got: {err}"
    );
    assert!(
        !err_lower.contains("secret-path") && !err_lower.contains("token=abc"),
        "proxy error must not leak request URL: {err}"
    );
    assert_eq!(
        origin.hits.load(Ordering::SeqCst),
        0,
        "failed SOCKS proxy resolution must not fall back to direct request"
    );

    // 4. A later `reconfigure` to a working setting succeeds: the failure is not kept.
    client.reconfigure(&NetworkSettings {
        proxy: None,
        ..Default::default()
    });
    let ok = block_on(client.get(&origin.url("/recovered"), AsyncBody::empty(), true))
        .expect("reconfiguring to a working setting must succeed after SOCKS failure");
    assert_eq!(ok.status(), StatusCode::OK);
    let body = block_on(read_limited(ok, 1024)).unwrap();
    assert_eq!(body, b"ok");
    assert_eq!(origin.hits.load(Ordering::SeqCst), 1);
}
