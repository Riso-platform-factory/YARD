//! Logging for body idle timeout:
//! - exactly one `WARN`, emitted inside the request's own `http-request` span;
//! - zero `ERROR`s;
//! - no second `WARN` when the failed body is polled again;
//! - no host, port, URL, path, or query in the error or any log.

use std::{
    error::Error as _,
    future::{Future, poll_fn},
    io::{ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use yard_http::{
    BodyIdleTimeout, HttpClient, NetworkSettings,
    http_client::{AsyncBody, HttpClient as _, Inner, Request, StatusCode},
};
use yard_log_capture::capture_logs_on_all_threads;

const MAX_WAIT: Duration = Duration::from_secs(30);
const SECRET_PATH: &str = "secret-idle-log-path";
const SECRET_QUERY: &str = "token=idle-log-secret-888";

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

struct StallServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl StallServer {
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
                let stop_conn = Arc::clone(&stop_thread);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 512];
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
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nhalf",
                    );
                    let _ = stream.flush();
                    let deadline = Instant::now() + MAX_WAIT;
                    while !stop_conn.load(Ordering::Relaxed) && Instant::now() < deadline {
                        thread::sleep(Duration::from_millis(20));
                    }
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

impl Drop for StallServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn assert_no_leak(context: &str, text: &str, addr: SocketAddr) {
    let lower = text.to_ascii_lowercase();
    for forbidden in [
        "http://",
        &addr.to_string(),
        "127.0.0.1",
        SECRET_PATH,
        SECRET_QUERY,
        "idle-log-secret-888",
    ] {
        assert!(
            !lower.contains(&forbidden.to_ascii_lowercase()),
            "{context} leaked {forbidden:?}: {text:?}"
        );
    }
}

#[test]
fn idle_timeout_logs_one_warn_in_request_span_without_leaking_url() {
    let server = StallServer::start();
    let client = HttpClient::new("IdleLogTest/1.0", &NetworkSettings::default()).unwrap();
    let url = format!("http://{}/{SECRET_PATH}?{SECRET_QUERY}", server.addr);

    capture_logs_on_all_threads(|trace| {
        let mut request = Request::builder()
            .uri(&url)
            .body(AsyncBody::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(BodyIdleTimeout(Some(Duration::from_millis(150))));

        let started = Instant::now();
        let response = block_on(client.send(request)).unwrap();
        assert_eq!(response.status(), StatusCode::OK);

        let Inner::AsyncReader(mut reader) = response.into_body().0 else {
            panic!("expected streamed AsyncReader body");
        };

        let mut buf = [0u8; 64];
        let first_err = loop {
            assert!(started.elapsed() < MAX_WAIT, "body read hung past MAX_WAIT");
            let slice = &mut buf[..];
            let step = block_on(async {
                let mut pinned = reader.as_mut();
                poll_fn(move |cx| pinned.as_mut().poll_read(cx, slice)).await
            });
            match step {
                Ok(0) => panic!("expected TimedOut error, got EOF"),
                Ok(_) => continue,
                Err(err) => break err,
            }
        };
        assert_eq!(first_err.kind(), ErrorKind::TimedOut);

        let mut err_chain = format!("{first_err} | {first_err:?}");
        let mut current: Option<&dyn std::error::Error> = first_err.source();
        while let Some(source) = current {
            err_chain.push_str(&format!(" | {source}"));
            current = source.source();
        }
        assert_no_leak("first idle timeout error", &err_chain, server.addr);

        // Polling again stays failed and logs no second WARN.
        for _ in 0..2 {
            let slice = &mut buf[..];
            let err = block_on(async {
                let mut pinned = reader.as_mut();
                poll_fn(move |cx| pinned.as_mut().poll_read(cx, slice)).await
            })
            .expect_err("failed idle body must stay failed");
            assert_eq!(err.kind(), ErrorKind::TimedOut);
        }

        let groups = trace.groups();
        let records = trace.records();
        let lines = trace.lines();
        let diag_warns: Vec<_> = records
            .iter()
            .filter(|e| e.target.starts_with("yard_http") && e.level == log::Level::Warn)
            .collect();
        let diag_errors: Vec<_> = records
            .iter()
            .filter(|e| e.target.starts_with("yard_http") && e.level == log::Level::Error)
            .collect();
        let trace_warns: Vec<_> = lines
            .iter()
            .filter(|e| e.target.starts_with("yard_http") && e.level == tracing::Level::WARN)
            .collect();
        let trace_errors: Vec<_> = lines
            .iter()
            .filter(|e| e.target.starts_with("yard_http") && e.level == tracing::Level::ERROR)
            .collect();

        assert_eq!(
            diag_warns.len(),
            1,
            "expected exactly one diagnostic WARN: {diag_warns:#?}"
        );
        assert!(
            trace_warns.is_empty(),
            "expected no duplicate trace WARN: {trace_warns:#?}"
        );
        assert!(
            diag_errors.is_empty(),
            "unexpected diagnostic ERROR: {diag_errors:#?}"
        );
        assert!(
            trace_errors.is_empty(),
            "unexpected trace ERROR: {trace_errors:#?}"
        );
        let group_name = diag_warns[0]
            .group
            .and_then(|id| groups.iter().find(|g| g.id == id))
            .map(|g| g.name.as_str());
        assert_eq!(
            group_name,
            Some("http-request"),
            "idle timeout WARN must be logged inside the request's http-request span: {:?}",
            diag_warns[0]
        );
        assert_no_leak("diagnostic WARN", &diag_warns[0].message, server.addr);
    });
}
