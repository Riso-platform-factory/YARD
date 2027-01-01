//! Tests for proxy URL credential refusal and leak prevention.

use std::{
    future::Future,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
    thread::{self, JoinHandle},
    time::Duration,
};
use yard_http::{
    HttpClient, NetworkSettings,
    http_client::{AsyncBody, HttpClient as _, HttpRequestExt as _, Request},
    read_limited,
};
use yard_log_capture::capture_logs_on_all_threads;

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

fn read_request_line(stream: &mut TcpStream) -> Option<String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    let header_end = loop {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
            }
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end - 4]);
    head.split("\r\n").next().map(str::to_owned)
}

fn write_ok(stream: &mut TcpStream, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

struct TestServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl TestServer {
    fn start(handler: impl Fn(String, &mut TcpStream) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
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
                let handler = Arc::clone(&handler);
                thread::spawn(move || {
                    if let Some(line) = read_request_line(&mut stream) {
                        handler(line, &mut stream);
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

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn credential_case(proxy: &str) {
    refusal_case(
        proxy,
        "network.proxy must not contain a username or password",
    );
}

fn refusal_case(proxy: &str, expected_warning: &str) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    capture_logs_on_all_threads(|trace| {
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let url = format!("http://{}/must-not-go-direct", target.local_addr().unwrap());
        let client = HttpClient::new(
            "CredentialsTest/1.0",
            &NetworkSettings {
                proxy: Some(proxy.into()),
                ..Default::default()
            },
        )
        .unwrap();
        let request = Request::builder()
            .uri(url)
            .timeout(Duration::from_secs(2))
            .body(AsyncBody::empty())
            .unwrap();
        let result = block_on(client.send(request));
        assert!(
            matches!(target.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock),
            "invalid proxy must never fall back to a direct connection"
        );
        let error = result
            .err()
            .expect("invalid proxy must refuse requests")
            .to_string();
        assert!(error.to_ascii_lowercase().contains("proxy"), "{error}");
        let diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|d| d.target.starts_with("yard_http"))
            .map(|d| (d.level, d.message))
            .collect();
        let secrets = ["jane", "S3cret", "%6Aane", "S3%63ret"];
        for secret in secrets {
            assert!(!error.contains(secret));
        }
        trace.assert_absent(&secrets, "proxy credentials leaked");
        assert!(
            diagnostics
                .iter()
                .any(|(level, text)| *level == log::Level::Warn && text.contains(expected_warning)),
            "missing {expected_warning:?} warning: {diagnostics:?}"
        );
        if expected_warning == "invalid network.proxy URL" {
            assert!(
                diagnostics
                    .iter()
                    .all(|(_, text)| !text.contains("must not contain a username or password")),
                "path/query @ must not be labeled as credentials: {diagnostics:?}"
            );
        }
    });
}

#[test]
fn ipv6_path_at_sign_uses_invalid_url_warning() {
    refusal_case("http://[::1]:8080/@foo", "invalid network.proxy URL");
}

#[test]
fn query_at_sign_uses_invalid_url_warning() {
    refusal_case(
        "http://proxy.example:8080/?x=@",
        "invalid network.proxy URL",
    );
}
#[test]
fn username_proxy_is_refused_without_leaks() {
    credential_case("http://jane@proxy.example:8080");
}
#[test]
fn username_password_proxy_is_refused_without_leaks() {
    credential_case("http://jane:S3cret@proxy.example:8080");
}
#[test]
fn password_only_proxy_is_refused_without_leaks() {
    credential_case("http://:S3cret@proxy.example:8080");
}
#[test]
fn percent_encoded_proxy_is_refused_without_leaks() {
    credential_case("http://%6Aane:S3%63ret@proxy.example:8080");
}

#[test]
fn credential_free_proxy_still_carries_requests() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let origin = TcpListener::bind("127.0.0.1:0").unwrap();
    origin.set_nonblocking(true).unwrap();
    let seen = Arc::new(Mutex::new(None));
    let capture = seen.clone();
    let proxy = TestServer::start(move |line, stream| {
        *capture.lock().unwrap() = Some(line);
        write_ok(stream, b"via-proxy");
    });
    let url = format!("http://{}/plain", origin.local_addr().unwrap());
    let client = HttpClient::new(
        "CredentialsTest/1.0",
        &NetworkSettings {
            proxy: Some(proxy.url("")),
            ..Default::default()
        },
    )
    .unwrap();
    let response = block_on(client.get(&url, AsyncBody::empty(), true)).unwrap();
    assert_eq!(
        block_on(read_limited(response, 1024)).unwrap(),
        b"via-proxy"
    );
    assert_eq!(
        seen.lock().unwrap().as_deref(),
        Some(format!("GET {url} HTTP/1.1").as_str())
    );
    assert!(
        matches!(origin.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    );
}
