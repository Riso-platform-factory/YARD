//! Body read errors are sanitized: when a server sends headers and closes mid-body,
//! both `read_limited` and a caller streaming the body directly get an error with no
//! URL, path, or query, and exactly one `WARN` is logged.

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
    http_client::{AsyncBody, HttpClient as _, Inner, Response, StatusCode},
    read_limited,
};
use yard_log_capture::{Trace, capture_logs_on_all_threads};

const SECRET_PATH: &str = "secret-body-path";
const SECRET_QUERY: &str = "token=body-secret-999";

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

/// Sends headers declaring a 1024-byte body, waits for a signal, sends a few bytes,
/// and drops the connection mid-body.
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

async fn stream_body_directly(response: Response<AsyncBody>) -> std::io::Result<Vec<u8>> {
    let mut body = response.into_body().0;
    let mut out = Vec::new();
    let mut buf = [0u8; 256];
    loop {
        let read = match &mut body {
            Inner::Empty => return Ok(out),
            Inner::Bytes(cursor) => cursor.read(&mut buf)?,
            Inner::AsyncReader(reader) => {
                let mut pinned = reader.as_mut();
                let slice = &mut buf[..];
                poll_fn(move |cx| pinned.as_mut().poll_read(cx, slice)).await?
            }
        };
        if read == 0 {
            return Ok(out);
        }
        out.extend_from_slice(&buf[..read]);
    }
}

fn assert_no_url_leak(context: &str, text: &str, addr: SocketAddr) {
    let lower = text.to_ascii_lowercase();
    for forbidden in [
        "http://",
        &addr.to_string(),
        SECRET_PATH,
        SECRET_QUERY,
        "body-secret-999",
    ] {
        assert!(
            !lower.contains(&forbidden.to_ascii_lowercase()),
            "{context} leaked {forbidden:?}: {text:?}"
        );
    }
}

#[test]
fn truncated_body_errors_are_sanitized_with_one_warn_for_read_limited_and_streaming() {
    let (server, release) = TruncatedBodyServer::start();
    let client = HttpClient::new("BodyErrorTest/1.0", &NetworkSettings::default()).unwrap();
    let url = format!("http://{}/{SECRET_PATH}?{SECRET_QUERY}", server.addr);

    // 1. `read_limited` on a truncated body: sanitized error and exactly one WARN.
    capture_logs_on_all_threads(|trace| {
        let response = block_on(client.get(&url, AsyncBody::empty(), true)).unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        release.send(()).unwrap();

        let err = block_on(read_limited(response, 4096))
            .expect_err("mid-body close must fail in read_limited");
        let rendered = format!("{err:#}");
        assert_no_url_leak("read_limited error", &rendered, server.addr);

        let diag_warns = diag_warnings(trace);
        assert_eq!(
            diag_warns.len(),
            1,
            "read_limited body error must log exactly one diagnostic WARN: {diag_warns:#?}"
        );
        assert_no_url_leak("read_limited diagnostic WARN", &diag_warns[0], server.addr);
        assert!(
            diag_errors(trace).is_empty(),
            "read_limited body error must not log ERROR: {:?}",
            diag_errors(trace)
        );
        assert!(
            trace_warnings(trace).is_empty(),
            "read_limited body error must not emit a duplicate trace WARN: {:?}",
            trace_warnings(trace)
        );
        assert!(
            trace_errors(trace).is_empty(),
            "read_limited body error must not emit ERROR in trace: {:?}",
            trace_errors(trace)
        );
    });

    // 2. Streaming the body directly on a truncated body: sanitized error and exactly one WARN.
    capture_logs_on_all_threads(|trace| {
        let response = block_on(client.get(&url, AsyncBody::empty(), true)).unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        release.send(()).unwrap();

        let err = block_on(stream_body_directly(response))
            .expect_err("mid-body close must fail when streaming the body directly");
        let mut full_chain = format!("{err} | {err:?}");
        let mut current: Option<&dyn std::error::Error> = err.source();
        while let Some(source) = current {
            full_chain.push_str(&format!(" | {source}"));
            current = source.source();
        }
        assert_no_url_leak("direct body stream error", &full_chain, server.addr);

        let diag_warns = diag_warnings(trace);
        assert_eq!(
            diag_warns.len(),
            1,
            "direct body stream error must log exactly one diagnostic WARN: {diag_warns:#?}"
        );
        assert_no_url_leak(
            "direct body stream diagnostic WARN",
            &diag_warns[0],
            server.addr,
        );
        assert!(
            diag_errors(trace).is_empty(),
            "direct body stream error must not log ERROR: {:?}",
            diag_errors(trace)
        );
        assert!(
            trace_warnings(trace).is_empty(),
            "direct body stream error must not emit a duplicate trace WARN: {:?}",
            trace_warnings(trace)
        );
        assert!(
            trace_errors(trace).is_empty(),
            "direct body stream error must not emit ERROR in trace: {:?}",
            trace_errors(trace)
        );
    });
}
