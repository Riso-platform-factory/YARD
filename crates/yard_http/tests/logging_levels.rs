//! Diagnostic and lifecycle trace levels for `yard_http`:
//! - 404 response -> `debug`, NOT `WARN` or `ERROR`;
//! - refused connection -> `WARN`, NOT `ERROR`;
//! - invalid proxy -> `WARN`, NOT `ERROR`;
//! - refused scheme -> `info`, NOT `WARN` or `ERROR`;
//! - size limit exceeded (`read_limited`) -> `WARN`, NOT `ERROR`.

use std::{
    future::Future,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
    thread::{self, JoinHandle},
    time::Duration,
};
use yard_http::{
    HttpClient, NetworkSettings,
    http_client::{AsyncBody, HttpClient as _, Request, Response, StatusCode},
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

fn diag_warnings(trace: &Trace) -> Vec<String> {
    diagnostics(trace)
        .into_iter()
        .filter(|(level, _)| *level == log::Level::Warn)
        .map(|(_, msg)| msg)
        .collect()
}

fn diag_errors(trace: &Trace) -> Vec<String> {
    diagnostics(trace)
        .into_iter()
        .filter(|(level, _)| *level == log::Level::Error)
        .map(|(_, msg)| msg)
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

struct NotFoundServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl NotFoundServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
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
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
                    );
                    let _ = stream.flush();
                });
            }
        });
        Self {
            addr,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for NotFoundServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[test]
fn logging_levels_match_contract() {
    let server = NotFoundServer::start();
    let client = HttpClient::new("LevelsTest/1.0", &NetworkSettings::default()).unwrap();

    // 1. A 404 is `debug`, NOT `WARN` or `ERROR`.
    capture_logs_on_all_threads(|trace| {
        let url = format!("http://{}/missing", server.addr);
        let response = block_on(client.get(&url, AsyncBody::empty(), true)).unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);

        assert!(
            diag_warnings(trace).is_empty(),
            "404 must not log diagnostic WARN: {:?}",
            diagnostics(trace)
        );
        assert!(
            diag_errors(trace).is_empty(),
            "404 must not log diagnostic ERROR: {:?}",
            diagnostics(trace)
        );
        let events = trace_events(trace);
        assert!(
            events.iter().any(|(level, fields)| {
                *level == tracing::Level::DEBUG
                    && fields.get("status").map(|v| v.trim_matches('"')) == Some("404")
            }),
            "404 must log status=404 at debug: {events:#?}"
        );
        assert!(
            events
                .iter()
                .all(|(level, _)| *level != tracing::Level::WARN && *level != tracing::Level::ERROR),
            "404 must not emit WARN or ERROR in trace: {events:#?}"
        );
    });

    // 2. A refused connection is `WARN`, NOT `ERROR`.
    capture_logs_on_all_threads(|trace| {
        let unused = TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_addr = unused.local_addr().unwrap();
        drop(unused);

        let url = format!("http://{closed_addr}/unreachable");
        let result = block_on(client.get(&url, AsyncBody::empty(), true));
        assert!(result.is_err(), "refused connection must return Err");

        assert!(
            !diag_warnings(trace).is_empty(),
            "refused connection must log diagnostic WARN: {:?} (trace: {:?})",
            diagnostics(trace),
            trace_events(trace)
        );
        assert!(
            diag_errors(trace).is_empty(),
            "refused connection must not log diagnostic ERROR: {:?}",
            diagnostics(trace)
        );
        assert!(
            trace_events(trace)
                .iter()
                .all(|(level, _)| *level != tracing::Level::ERROR),
            "refused connection must not log ERROR in trace: {:?}",
            trace_events(trace)
        );
    });

    // 3. An invalid proxy (`"not a url"`) fails closed with a `WARN`, NOT `ERROR`.
    capture_logs_on_all_threads(|trace| {
        let bad = HttpClient::new(
            "InvalidProxyLevel/1.0",
            &NetworkSettings {
                proxy: Some("not a url".to_owned()),
                ..Default::default()
            },
        )
        .unwrap();
        let url = format!("http://{}/blocked", server.addr);
        let result = block_on(bad.get(&url, AsyncBody::empty(), true));
        assert!(result.is_err(), "invalid proxy must refuse requests");

        assert!(
            !diag_warnings(trace).is_empty(),
            "invalid proxy must log diagnostic WARN: {:?} (trace: {:?})",
            diagnostics(trace),
            trace_events(trace)
        );
        assert!(
            diag_errors(trace).is_empty(),
            "invalid proxy must not log diagnostic ERROR: {:?}",
            diagnostics(trace)
        );
        assert!(
            trace_events(trace)
                .iter()
                .all(|(level, _)| *level != tracing::Level::ERROR),
            "invalid proxy must not log ERROR in trace: {:?}",
            trace_events(trace)
        );
    });

    // 4. A refused scheme is `info`, NOT `WARN` or `ERROR`.
    capture_logs_on_all_threads(|trace| {
        let req = Request::builder()
            .uri("ftp://127.0.0.1/file")
            .body(AsyncBody::empty())
            .unwrap();
        let result = block_on(client.send(req));
        assert!(result.is_err(), "ftp:// must be refused");

        assert!(
            diag_warnings(trace).is_empty(),
            "refused scheme must not log diagnostic WARN: {:?}",
            diagnostics(trace)
        );
        assert!(
            diag_errors(trace).is_empty(),
            "refused scheme must not log diagnostic ERROR: {:?}",
            diagnostics(trace)
        );
        let events = trace_events(trace);
        assert!(
            events
                .iter()
                .any(|(level, _)| *level == tracing::Level::INFO),
            "refused scheme must log at info: {events:#?}"
        );
        assert!(
            events
                .iter()
                .all(|(level, _)| *level != tracing::Level::WARN && *level != tracing::Level::ERROR),
            "refused scheme must not log WARN or ERROR in trace: {events:#?}"
        );
    });

    // 5. A body over the `read_limited` limit logs `WARN`, NOT `ERROR`.
    capture_logs_on_all_threads(|trace| {
        let big = Response::builder()
            .status(StatusCode::OK)
            .body(AsyncBody::from(vec![b'z'; 32]))
            .unwrap();
        let result = block_on(read_limited(big, 16));
        assert!(result.is_err(), "body over limit must be refused");

        assert!(
            !diag_warnings(trace).is_empty(),
            "size failure must log diagnostic WARN: {:?} (trace: {:?})",
            diagnostics(trace),
            trace_events(trace)
        );
        assert!(
            diag_errors(trace).is_empty(),
            "size failure must not log diagnostic ERROR: {:?}",
            diagnostics(trace)
        );
    });
}
