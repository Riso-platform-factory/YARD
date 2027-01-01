//! Logging for `network.no_proxy`:
//! - `http-configure` records how many entries `network.no_proxy` has, never the entries;
//! - managed `http-configure` also logs only the count, never the entries or proxy value;
//! - a non-text `no_proxy` (such as a number) deserializes cleanly, logs one `WARN`,
//!   counts as no exceptions, and leaves `network.proxy` in force.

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
use yard_log_capture::{Trace, TraceGroup, capture_logs_on_all_threads};

fn diagnostics(trace: &Trace, groups: &[TraceGroup]) -> Vec<(log::Level, Option<String>, String)> {
    trace
        .records()
        .into_iter()
        .filter(|d| d.target.starts_with("yard_http"))
        .map(|d| {
            let group_name = d
                .group
                .and_then(|id| groups.iter().find(|g| g.id == id))
                .map(|g| g.name.clone());
            (d.level, group_name, d.message)
        })
        .collect()
}

fn spans(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|s| s.target.starts_with("yard_http"))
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
fn http_configure_logs_no_proxy_count_and_non_text_warns_once() {
    let origin = SimpleServer::start(b"direct-origin");
    let proxy = SimpleServer::start(b"via-proxy");
    let proxy_url = format!("http://{}", proxy.addr);

    // 1. Unmanaged configuration logs the entry count (3) and never the entries themselves.
    capture_logs_on_all_threads(|trace| {
        let _client = HttpClient::new(
            "NoProxyLogTest/1.0",
            &NetworkSettings {
                proxy: Some(proxy_url.clone()),
                no_proxy: Some(
                    "alpha-secret.invalid, *.beta-secret.invalid, 10.20.30.0/24".to_owned(),
                ),
            },
        )
        .unwrap();
        let captured_spans = spans(trace);
        let captured_events = trace_events(trace);
        let captured_diag = diagnostics(trace, &captured_spans);
        let cfg: Vec<_> = captured_spans
            .iter()
            .filter(|g| g.name == "http-configure")
            .collect();
        assert_eq!(cfg.len(), 1, "expected one http-configure span: {cfg:?}");
        assert_eq!(cfg[0].level, tracing::Level::INFO);
        assert_eq!(
            cfg[0].fields.get("no_proxy_entries").map(String::as_str),
            Some("3"),
            "http-configure must record no_proxy_entries=3: {:?}",
            cfg[0]
        );
        trace.assert_absent(
            &["alpha-secret.invalid", "beta-secret.invalid", "10.20.30.0"],
            "no_proxy entry leaked",
        );
        assert!(
            captured_diag.is_empty()
                && captured_events
                    .iter()
                    .all(|(level, _)| *level != tracing::Level::WARN
                        && *level != tracing::Level::ERROR),
            "valid no_proxy must not warn: diag={captured_diag:?} events={captured_events:?}"
        );
    });

    // 2. Managed configuration also logs only the entry count (2) and no values.
    capture_logs_on_all_threads(|trace| {
        let _managed = HttpClient::new_with_managed_proxy(
            "NoProxyLogManaged/1.0",
            &NetworkSettings {
                proxy: Some("http://managed-proxy-secret.invalid:8473".to_owned()),
                no_proxy: Some("gamma-secret.invalid, delta-secret.invalid".to_owned()),
            },
            true,
        )
        .unwrap();
        let captured_spans = spans(trace);
        let captured_diag = diagnostics(trace, &captured_spans);
        let cfg: Vec<_> = captured_spans
            .iter()
            .filter(|g| g.name == "http-configure")
            .collect();
        assert_eq!(
            cfg.len(),
            1,
            "expected one managed http-configure span: {cfg:?}"
        );
        assert_eq!(
            cfg[0].fields.get("no_proxy_entries").map(String::as_str),
            Some("2"),
            "managed http-configure must record no_proxy_entries=2: {:?}",
            cfg[0]
        );
        trace.assert_absent(
            &[
                "managed-proxy-secret.invalid",
                "8473",
                "gamma-secret.invalid",
                "delta-secret.invalid",
            ],
            "managed config leaked",
        );
        assert!(captured_diag.is_empty());
    });

    // 3. A non-text `no_proxy` (number) logs nothing when deserialized repeatedly;
    //    using it in `HttpClient::new` logs one WARN inside `http-configure` with
    //    `no_proxy_entries=0`, never logs the value, and leaves `network.proxy` in force.
    let settings = capture_logs_on_all_threads(|trace| {
        let raw = serde_json::json!({
            "proxy": proxy_url,
            "no_proxy": 987654,
        });
        let _first: NetworkSettings = serde_json::from_value(raw.clone())
            .expect("non-text no_proxy must deserialize cleanly");
        let settings: NetworkSettings =
            serde_json::from_value(raw).expect("non-text no_proxy must deserialize cleanly");
        let captured_spans = spans(trace);
        let captured_events = trace_events(trace);
        let captured_diag = diagnostics(trace, &captured_spans);
        assert!(
            captured_diag.is_empty() && captured_events.is_empty() && captured_spans.is_empty(),
            "deserializing non-text no_proxy must log nothing: diag={captured_diag:?} events={captured_events:?} spans={captured_spans:?}"
        );
        settings
    });

    let client = capture_logs_on_all_threads(|trace| {
        let client = HttpClient::new("NoProxyNonText/1.0", &settings).unwrap();
        let captured_spans = spans(trace);
        let captured_diag = diagnostics(trace, &captured_spans);
        let cfg: Vec<_> = captured_spans
            .iter()
            .filter(|g| g.name == "http-configure")
            .collect();
        assert_eq!(cfg.len(), 1, "expected one http-configure span: {cfg:?}");
        assert_eq!(cfg[0].level, tracing::Level::INFO);
        assert_eq!(
            cfg[0].fields.get("no_proxy_entries").map(String::as_str),
            Some("0"),
            "non-text no_proxy must report no_proxy_entries=0: {:?}",
            cfg[0]
        );
        let warns: Vec<_> = captured_diag
            .iter()
            .filter(|(level, _, _)| *level == log::Level::Warn)
            .collect();
        let errors: Vec<_> = captured_diag
            .iter()
            .filter(|(level, _, _)| *level == log::Level::Error)
            .collect();
        assert_eq!(
            warns.len(),
            1,
            "non-text no_proxy must log exactly one diagnostic WARN: {captured_diag:?}"
        );
        assert_eq!(
            warns[0].1.as_deref(),
            Some("http-configure"),
            "non-text no_proxy WARN must be emitted inside http-configure: {:?}",
            warns[0]
        );
        assert!(
            errors.is_empty(),
            "non-text no_proxy must not log ERROR: {errors:?}"
        );
        trace.assert_absent(&["987654"], "non-text no_proxy value leaked in logs");
        client
    });

    let resp =
        block_on(client.get(&origin.url("/still-proxied"), AsyncBody::empty(), true)).unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(block_on(read_limited(resp, 1024)).unwrap(), b"via-proxy");
    assert_eq!(proxy.hits.load(Ordering::SeqCst), 1);
    assert_eq!(origin.hits.load(Ordering::SeqCst), 0);

    let resp_num = block_on(client.get("http://987654/num", AsyncBody::empty(), true)).unwrap();
    assert_eq!(
        block_on(read_limited(resp_num, 1024)).unwrap(),
        b"via-proxy"
    );
    assert_eq!(proxy.hits.load(Ordering::SeqCst), 2);
}
