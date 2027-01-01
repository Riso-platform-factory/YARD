//! After a streamed response body returns an error, polling it again continues to
//! return a sanitized error (never EOF) and logs no second `WARN`.

use std::{
    error::Error as _,
    future::{Future, poll_fn},
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    task::{Context, Poll, Wake, Waker},
    thread::{self, JoinHandle},
    time::Duration,
};
use yard_http::{
    HttpClient, NetworkSettings,
    http_client::{AsyncBody, HttpClient as _, Inner, StatusCode},
};
use yard_log_capture::{Trace, capture_logs_on_all_threads};

const SECRET_PATH: &str = "secret-sticky-path";
const SECRET_QUERY: &str = "token=sticky-secret-777";

fn diag_warnings(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|d| d.target.starts_with("yard_http") && d.level == log::Level::Warn)
        .map(|d| d.message)
        .collect()
}

fn diag_errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|d| d.target.starts_with("yard_http") && d.level == log::Level::Error)
        .map(|d| d.message)
        .collect()
}

fn trace_warnings(trace: &Trace) -> Vec<String> {
    trace
        .lines()
        .into_iter()
        .filter(|e| e.target.starts_with("yard_http") && e.level == tracing::Level::WARN)
        .map(|e| e.message)
        .collect()
}

fn trace_errors(trace: &Trace) -> Vec<String> {
    trace
        .lines()
        .into_iter()
        .filter(|e| e.target.starts_with("yard_http") && e.level == tracing::Level::ERROR)
        .map(|e| e.message)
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

struct TruncatedBodyServer {
    addr: SocketAddr,
    release: Arc<Mutex<Option<mpsc::Receiver<()>>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl TruncatedBodyServer {
    fn start() -> (Self, mpsc::Sender<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::channel::<()>();
        let release = Arc::new(Mutex::new(Some(rx)));
        let release_thread = Arc::clone(&release);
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
                    continue;
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 1024\r\nConnection: close\r\n\r\n",
                );
                let _ = stream.flush();
                if let Some(rx) = release_thread.lock().unwrap().as_ref() {
                    let _ = rx.recv_timeout(Duration::from_secs(5));
                }
                let _ = stream.write_all(b"partial-body");
                let _ = stream.flush();
                drop(stream);
            }
        });
        (
            Self {
                addr,
                release,
                stop,
                handle: Some(handle),
            },
            tx,
        )
    }
}

impl Drop for TruncatedBodyServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        *self.release.lock().unwrap() = None;
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn assert_sanitized(context: &str, err: &std::io::Error, addr: SocketAddr) {
    let mut full_chain = format!("{err} | {err:?}");
    let mut current: Option<&dyn std::error::Error> = err.source();
    while let Some(source) = current {
        full_chain.push_str(&format!(" | {source}"));
        current = source.source();
    }
    let lower = full_chain.to_ascii_lowercase();
    for forbidden in [
        "http://",
        &addr.to_string(),
        SECRET_PATH,
        SECRET_QUERY,
        "sticky-secret-777",
    ] {
        assert!(
            !lower.contains(&forbidden.to_ascii_lowercase()),
            "{context} leaked {forbidden:?}: {full_chain:?}"
        );
    }
}

#[test]
fn failed_streamed_body_keeps_returning_error_without_second_warn() {
    let (server, release) = TruncatedBodyServer::start();
    let client = HttpClient::new("StickyBodyError/1.0", &NetworkSettings::default()).unwrap();
    let url = format!("http://{}/{SECRET_PATH}?{SECRET_QUERY}", server.addr);

    capture_logs_on_all_threads(|trace| {
        let response = block_on(client.get(&url, AsyncBody::empty(), true)).unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        release.send(()).unwrap();

        let Inner::AsyncReader(mut reader) = response.into_body().0 else {
            panic!("expected streamed AsyncReader body from HTTP response");
        };

        // Read until the mid-body close triggers the first error.
        let mut buf = [0u8; 256];
        let first_err = block_on(async {
            loop {
                let slice = &mut buf[..];
                let mut pinned = reader.as_mut();
                match poll_fn(move |cx| pinned.as_mut().poll_read(cx, slice)).await {
                    Ok(0) => panic!("truncated body ended with EOF instead of an error"),
                    Ok(_) => continue,
                    Err(err) => return err,
                }
            }
        });
        assert_sanitized("first body read error", &first_err, server.addr);
        assert_eq!(
            diag_warnings(trace).len(),
            1,
            "first body failure must log one diagnostic WARN: {:?}",
            diag_warnings(trace)
        );
        assert!(
            trace_warnings(trace).is_empty(),
            "first body failure must not emit a duplicate trace WARN: {:?}",
            trace_warnings(trace)
        );

        // Polling the same failed body again must return an error (not EOF) and log no second WARN.
        let second = block_on(async {
            let slice = &mut buf[..];
            let mut pinned = reader.as_mut();
            poll_fn(move |cx| pinned.as_mut().poll_read(cx, slice)).await
        });
        let second_err =
            second.expect_err("polling a failed body again must return Err, not Ok(0) EOF");
        assert_sanitized("second body read error", &second_err, server.addr);

        // A third poll also stays failed.
        let third = block_on(async {
            let slice = &mut buf[..];
            let mut pinned = reader.as_mut();
            poll_fn(move |cx| pinned.as_mut().poll_read(cx, slice)).await
        });
        let third_err =
            third.expect_err("third poll on a failed body must still return Err, not EOF");
        assert_sanitized("third body read error", &third_err, server.addr);

        assert_eq!(
            diag_warnings(trace).len(),
            1,
            "re-polling a failed body must not log a second diagnostic WARN: {:?}",
            diag_warnings(trace)
        );
        assert!(
            trace_warnings(trace).is_empty(),
            "re-polling a failed body must not emit a duplicate trace WARN: {:?}",
            trace_warnings(trace)
        );
        assert!(
            diag_errors(trace).is_empty() && trace_errors(trace).is_empty(),
            "body read failure must not log ERROR: diag={:?} trace={:?}",
            diag_errors(trace),
            trace_errors(trace)
        );
    });
}
