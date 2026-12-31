//! Body idle timeout (`yard_http::BodyIdleTimeout`) behavior against real local servers:
//! - half a body then silence fails with `io::ErrorKind::TimedOut`, fixed sanitized text,
//!   and stays failed on subsequent polls;
//! - trickling one byte at a time for longer than the idle limit in total succeeds;
//! - caller pausing longer than the idle limit while not reading is not counted;
//! - the per-request limit is kept across redirects;
//! - `BodyIdleTimeout(None)` disables the idle limit;
//! - a shorter total `RequestTimeout` still ends the read before a longer idle limit;
//! - `read_limited` treats an idle timeout as a failed body;
//! - polling from a non-client executor still times out, and dropping the body ends cleanly.

use std::{
    error::Error as _,
    future::{Future, poll_fn},
    io::{ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    task::{Context, Poll, Wake, Waker},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use yard_http::{
    BodyIdleTimeout, HttpClient, NetworkSettings,
    http_client::{AsyncBody, HttpClient as _, Inner, Request, RequestTimeout, StatusCode},
    read_limited,
};

const MAX_WAIT: Duration = Duration::from_secs(30);
const SECRET_PATH: &str = "secret-idle-path";
const SECRET_QUERY: &str = "token=idle-secret-555";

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

fn read_headers(stream: &mut TcpStream) -> bool {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return false,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    return true;
                }
            }
        }
    }
}

struct TestServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    release: Arc<Mutex<Vec<mpsc::Sender<()>>>>,
    handle: Option<JoinHandle<()>>,
}

impl TestServer {
    fn start(handler: impl Fn(&mut TcpStream, mpsc::Receiver<()>) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let release = Arc::new(Mutex::new(Vec::new()));
        let stop_thread = Arc::clone(&stop);
        let release_thread = Arc::clone(&release);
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
                let (tx, rx) = mpsc::channel();
                release_thread.lock().unwrap().push(tx);
                let handler = Arc::clone(&handler);
                thread::spawn(move || {
                    if read_headers(&mut stream) {
                        handler(&mut stream, rx);
                    }
                });
            }
        });
        Self {
            addr,
            stop,
            release,
            handle: Some(handle),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for tx in self.release.lock().unwrap().drain(..) {
            let _ = tx.send(());
        }
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn send_request(
    client: &HttpClient,
    url: &str,
    idle: Option<BodyIdleTimeout>,
    total: Option<Duration>,
) -> anyhow::Result<yard_http::http_client::Response<AsyncBody>> {
    let mut request = Request::builder()
        .uri(url)
        .body(AsyncBody::empty())
        .unwrap();
    if let Some(idle) = idle {
        request.extensions_mut().insert(idle);
    }
    if let Some(total) = total {
        request.extensions_mut().insert(RequestTimeout(total));
    }
    block_on(client.send(request))
}

fn assert_sanitized_io_error(context: &str, err: &std::io::Error, addr: SocketAddr) {
    let mut chain = format!("{err} | {err:?}");
    let mut current: Option<&dyn std::error::Error> = err.source();
    while let Some(source) = current {
        chain.push_str(&format!(" | {source}"));
        current = source.source();
    }
    let lower = chain.to_ascii_lowercase();
    for forbidden in [
        "http://",
        &addr.to_string(),
        SECRET_PATH,
        SECRET_QUERY,
        "idle-secret-555",
    ] {
        assert!(
            !lower.contains(&forbidden.to_ascii_lowercase()),
            "{context} leaked {forbidden:?}: {chain:?}"
        );
    }
}

fn read_until_error(
    body: AsyncBody,
    deadline: Instant,
) -> (
    Vec<u8>,
    std::io::Error,
    std::pin::Pin<Box<dyn futures::io::AsyncRead + Send + Sync>>,
) {
    let Inner::AsyncReader(mut reader) = body.0 else {
        panic!("expected streamed AsyncReader body");
    };
    let mut received = Vec::new();
    let mut buf = [0u8; 256];
    let err = loop {
        assert!(Instant::now() < deadline, "body read hung past MAX_WAIT");
        let slice = &mut buf[..];
        let step = block_on(async {
            let mut pinned = reader.as_mut();
            poll_fn(move |cx| pinned.as_mut().poll_read(cx, slice)).await
        });
        match step {
            Ok(0) => panic!("expected timeout error, got EOF after {received:?}"),
            Ok(n) => received.extend_from_slice(&buf[..n]),
            Err(err) => break err,
        }
    };
    (received, err, reader)
}

#[test]
fn half_body_then_silence_times_out_and_stays_failed() {
    let server = TestServer::start(|stream, stop| {
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nhalf");
        let _ = stream.flush();
        let _ = stop.recv_timeout(MAX_WAIT);
    });
    let client = HttpClient::new("IdleHalfTest/1.0", &NetworkSettings::default()).unwrap();
    let url = format!("{}/{SECRET_PATH}?{SECRET_QUERY}", server.url(""));
    let started = Instant::now();
    let response = send_request(
        &client,
        &url,
        Some(BodyIdleTimeout(Some(Duration::from_millis(150)))),
        None,
    )
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let (received, err, mut reader) = read_until_error(response.into_body(), started + MAX_WAIT);
    let elapsed = started.elapsed();
    assert_eq!(received, b"half");
    assert_eq!(
        err.kind(),
        ErrorKind::TimedOut,
        "expected TimedOut, got {err:?}"
    );
    assert_sanitized_io_error("first idle timeout", &err, server.addr);
    assert!(
        elapsed < MAX_WAIT,
        "idle timeout took too long: {elapsed:?}"
    );

    // Subsequent polls stay failed with `TimedOut` and fixed sanitized text (never EOF).
    let mut buf = [0u8; 64];
    for attempt in 2..=3 {
        let slice = &mut buf[..];
        let next = block_on(async {
            let mut pinned = reader.as_mut();
            poll_fn(move |cx| pinned.as_mut().poll_read(cx, slice)).await
        });
        let next_err = next.expect_err("failed idle body must stay failed");
        assert_eq!(
            next_err.kind(),
            ErrorKind::TimedOut,
            "poll {attempt} must keep TimedOut, got {next_err:?}"
        );
        assert_eq!(next_err.to_string(), err.to_string());
        assert_sanitized_io_error("repeated idle timeout", &next_err, server.addr);
    }
}

#[test]
fn one_byte_at_a_time_longer_than_idle_limit_succeeds() {
    let payload = b"0123456789";
    let server = TestServer::start(move |stream, _| {
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            payload.len()
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.flush();
        for &byte in payload {
            thread::sleep(Duration::from_millis(250));
            let _ = stream.write_all(&[byte]);
            let _ = stream.flush();
        }
    });
    let client = HttpClient::new("IdleTrickleTest/1.0", &NetworkSettings::default()).unwrap();
    let started = Instant::now();
    let response = send_request(
        &client,
        &server.url("/trickle"),
        Some(BodyIdleTimeout(Some(Duration::from_secs(2)))),
        None,
    )
    .unwrap();
    let body = block_on(read_limited(response, 1024)).unwrap();
    let elapsed = started.elapsed();
    assert_eq!(body, payload);
    assert!(
        elapsed >= Duration::from_secs(2),
        "expected total trickle time past idle limit, got {elapsed:?}"
    );
}

#[test]
fn caller_pause_longer_than_idle_limit_is_not_counted() {
    // Part A: bytes wait in the socket while caller pauses before reading.
    let waiting_body = vec![b'w'; 1024];
    let waiting_body_server = waiting_body.clone();
    let waiting_server = TestServer::start(move |stream, _| {
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            waiting_body_server.len()
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(&waiting_body_server);
        let _ = stream.flush();
    });
    let client = HttpClient::new("IdleSlowCallerTest/1.0", &NetworkSettings::default()).unwrap();
    let response = send_request(
        &client,
        &waiting_server.url("/waiting"),
        Some(BodyIdleTimeout(Some(Duration::from_secs(1)))),
        None,
    )
    .unwrap();
    let Inner::AsyncReader(mut reader) = response.into_body().0 else {
        panic!("expected streamed body");
    };
    let mut first = [0u8; 16];
    let n = block_on(async {
        let slice = &mut first[..];
        let mut pinned = reader.as_mut();
        poll_fn(move |cx| pinned.as_mut().poll_read(cx, slice)).await
    })
    .unwrap();
    assert!(n > 0);
    thread::sleep(Duration::from_millis(1500));
    let mut collected = first[..n].to_vec();
    let mut buf = [0u8; 256];
    loop {
        let read = block_on(async {
            let slice = &mut buf[..];
            let mut pinned = reader.as_mut();
            poll_fn(move |cx| pinned.as_mut().poll_read(cx, slice)).await
        })
        .unwrap();
        if read == 0 {
            break;
        }
        collected.extend_from_slice(&buf[..read]);
    }
    assert_eq!(collected, waiting_body);

    // Part B: caller pauses longer than idle limit after headers arrive, before the first poll,
    // and before the server writes the body bytes.
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let go_rx = Arc::new(Mutex::new(Some(go_rx)));
    let gated_server = TestServer::start(move |stream, stop| {
        let _ =
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\n");
        let _ = stream.flush();
        if let Some(rx) = go_rx.lock().unwrap().take() {
            let _ = rx.recv_timeout(MAX_WAIT);
        }
        let _ = stream.write_all(b"ready");
        let _ = stream.flush();
        let _ = stop.recv_timeout(Duration::from_millis(500));
    });
    let gated_response = send_request(
        &client,
        &gated_server.url("/gated"),
        Some(BodyIdleTimeout(Some(Duration::from_secs(1)))),
        None,
    )
    .unwrap();
    thread::sleep(Duration::from_millis(1500));
    let _ = go_tx.send(());
    let body = block_on(read_limited(gated_response, 1024)).unwrap();
    assert_eq!(body, b"ready");
}

#[test]
fn body_idle_timeout_is_kept_over_redirect() {
    let target = TestServer::start(|stream, stop| {
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nhop");
        let _ = stream.flush();
        let _ = stop.recv_timeout(MAX_WAIT);
    });
    let location = target.url("/stall");
    let redirect = TestServer::start(move |stream, _| {
        let head = format!(
            "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.flush();
    });

    let client = HttpClient::new("IdleRedirectTest/1.0", &NetworkSettings::default()).unwrap();
    let started = Instant::now();
    let response = send_request(
        &client,
        &redirect.url("/go"),
        Some(BodyIdleTimeout(Some(Duration::from_millis(150)))),
        None,
    )
    .unwrap();
    let (received, err, _) = read_until_error(response.into_body(), started + MAX_WAIT);
    assert_eq!(received, b"hop");
    assert_eq!(err.kind(), ErrorKind::TimedOut);
    assert!(started.elapsed() < MAX_WAIT);
}

#[test]
fn none_idle_timeout_allows_silence_past_short_limit() {
    let server = TestServer::start(|stream, _| {
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nab");
        let _ = stream.flush();
        thread::sleep(Duration::from_millis(250));
        let _ = stream.write_all(b"cdefgh");
        let _ = stream.flush();
    });
    let client = HttpClient::new("IdleNoneTest/1.0", &NetworkSettings::default()).unwrap();
    let response = send_request(
        &client,
        &server.url("/none"),
        Some(BodyIdleTimeout(None)),
        None,
    )
    .unwrap();
    let body = block_on(read_limited(response, 1024)).unwrap();
    assert_eq!(body, b"abcdefgh");
}

#[test]
fn total_timeout_shorter_than_idle_limit_still_wins() {
    let server = TestServer::start(|stream, stop| {
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nab");
        let _ = stream.flush();
        let _ = stop.recv_timeout(MAX_WAIT);
    });
    let client = HttpClient::new("TotalVsIdleTest/1.0", &NetworkSettings::default()).unwrap();
    let started = Instant::now();
    let response = send_request(
        &client,
        &server.url("/total"),
        Some(BodyIdleTimeout(Some(Duration::from_secs(60)))),
        Some(Duration::from_millis(150)),
    );
    let failed = match response {
        Err(_) => true,
        Ok(resp) => block_on(read_limited(resp, 1024)).is_err(),
    };
    let elapsed = started.elapsed();
    assert!(failed, "short RequestTimeout must end the read");
    assert!(
        elapsed < MAX_WAIT,
        "short RequestTimeout must win before 60s BodyIdleTimeout, elapsed={elapsed:?}"
    );
}

#[test]
fn read_limited_treats_idle_timeout_as_failed_body() {
    let server = TestServer::start(|stream, stop| {
        let _ = stream.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\npartial",
        );
        let _ = stream.flush();
        let _ = stop.recv_timeout(MAX_WAIT);
    });
    let client = HttpClient::new("IdleReadLimitedTest/1.0", &NetworkSettings::default()).unwrap();
    let url = format!("{}/{SECRET_PATH}?{SECRET_QUERY}", server.url(""));
    let started = Instant::now();
    let response = send_request(
        &client,
        &url,
        Some(BodyIdleTimeout(Some(Duration::from_millis(150)))),
        None,
    )
    .unwrap();
    let err = block_on(read_limited(response, 1024))
        .expect_err("read_limited must fail on body idle timeout");
    let rendered = format!("{err:#}").to_ascii_lowercase();
    for forbidden in [
        "http://",
        &server.addr.to_string(),
        SECRET_PATH,
        SECRET_QUERY,
    ] {
        assert!(
            !rendered.contains(&forbidden.to_ascii_lowercase()),
            "read_limited leaked {forbidden:?}: {rendered:?}"
        );
    }
    assert!(started.elapsed() < MAX_WAIT);
}

#[test]
fn body_polled_from_non_client_executor_times_out_and_drop_ends_cleanly() {
    let (closed_tx, closed_rx) = mpsc::channel::<bool>();
    let server = TestServer::start(move |stream, stop| {
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nhalf");
        let _ = stream.flush();
        let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
        let mut buf = [0u8; 16];
        let deadline = Instant::now() + MAX_WAIT;
        let closed = loop {
            match stream.read(&mut buf) {
                Ok(0) => break true,
                Err(err)
                    if matches!(
                        err.kind(),
                        ErrorKind::ConnectionReset
                            | ErrorKind::ConnectionAborted
                            | ErrorKind::BrokenPipe
                            | ErrorKind::UnexpectedEof
                    ) =>
                {
                    break true;
                }
                Err(_) => {
                    if stop.try_recv().is_ok() || Instant::now() >= deadline {
                        break false;
                    }
                }
                Ok(_) => {}
            }
        };
        let _ = closed_tx.send(closed);
    });

    let client = HttpClient::new("IdleForeignExecTest/1.0", &NetworkSettings::default()).unwrap();
    let url = server.url("/foreign");
    let response = send_request(
        &client,
        &url,
        Some(BodyIdleTimeout(Some(Duration::from_millis(150)))),
        None,
    )
    .unwrap();
    let started = Instant::now();
    // Poll the body on a standalone OS thread with no tokio runtime entered.
    let (received, err) = thread::spawn(move || {
        let (received, err, _) = read_until_error(response.into_body(), started + MAX_WAIT);
        (received, err)
    })
    .join()
    .expect("polling thread must not panic");
    assert_eq!(received, b"half");
    assert_eq!(err.kind(), ErrorKind::TimedOut);
    assert!(closed_rx.recv_timeout(MAX_WAIT).is_ok());

    // Dropping a body mid-read ends its timer cleanly without hanging or panicking.
    let drop_response = send_request(
        &client,
        &url,
        Some(BodyIdleTimeout(Some(Duration::from_millis(120)))),
        None,
    )
    .unwrap();
    drop(drop_response);
    thread::sleep(Duration::from_millis(250));
    let saw_close = closed_rx
        .recv_timeout(MAX_WAIT)
        .expect("dropping timed body must close the connection");
    assert!(saw_close, "server must observe close after body drop");
}
