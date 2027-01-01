//! Typed HTTP errors (`yard_http::HttpError` / `HttpErrorKind`) and multi-proxy
//! fallback through loopback servers and `with_proxy_resolver_for_test`.
//!
//! No ordinary HTTP TLS root-injection fixture exists in `tests/support`, so the
//! HTTPS-to-HTTP redirect refusal is not exercised here; `with_stream_root_for_test`
//! applies only to stream opens.

#![cfg(feature = "test-support")]

use futures::future::poll_fn;
use std::{
    future::Future,
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    task::{Context, Poll, Wake, Waker},
    thread::{self, JoinHandle},
    time::Duration,
};
use yard_http::{
    BodyIdleTimeout, HttpClient, HttpError, HttpErrorKind, NetworkSettings,
    http_client::{
        AsyncBody, HttpClient as _, HttpRequestExt as _, Inner, Request, StatusCode, Url,
    },
    read_limited,
};

const MAX_WAIT: Duration = Duration::from_secs(20);
const SECRET_PATH: &str = "secret-error-path";
const SECRET_QUERY: &str = "token=error-secret-42";

fn block_on<F: Future + Send + 'static>(future: F) -> F::Output
where
    F::Output: Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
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
        let output = loop {
            match future.as_mut().poll(&mut cx) {
                Poll::Ready(output) => break output,
                Poll::Pending => thread::park(),
            }
        };
        let _ = tx.send(output);
    });
    rx.recv_timeout(MAX_WAIT).expect("future hung past 20 s")
}

fn closed_port() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    addr
}

struct ParsedRequest {
    method: String,
    body: Vec<u8>,
}

fn decode_chunked(data: &[u8]) -> Option<Vec<u8>> {
    let mut rest = data;
    let mut out = Vec::new();
    loop {
        let line_end = rest.windows(2).position(|w| w == b"\r\n")?;
        let size_line = std::str::from_utf8(&rest[..line_end]).ok()?;
        let size_hex = size_line.split(';').next()?.trim();
        let size = usize::from_str_radix(size_hex, 16).ok()?;
        rest = &rest[line_end + 2..];
        if size == 0 {
            return (rest.len() >= 2 && rest.starts_with(b"\r\n")).then_some(out);
        }
        if rest.len() < size + 2 {
            return None;
        }
        out.extend_from_slice(&rest[..size]);
        rest = &rest[size + 2..];
    }
}

fn read_http_request(stream: &mut TcpStream) -> Option<ParsedRequest> {
    let _ = stream.set_read_timeout(Some(MAX_WAIT));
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
    let mut lines = head.split("\r\n");
    let request_line = lines.next()?;
    let method = request_line.split_whitespace().next()?.to_owned();
    let mut content_length = None::<usize>;
    let mut chunked = false;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse::<usize>().ok();
            } else if name.eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
            {
                chunked = true;
            }
        }
    }

    let mut raw_body = buf[header_end..].to_vec();
    let body = if let Some(expected) = content_length {
        while raw_body.len() < expected {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => return None,
                Ok(n) => raw_body.extend_from_slice(&chunk[..n]),
            }
        }
        raw_body.truncate(expected);
        raw_body
    } else if chunked {
        loop {
            if let Some(decoded) = decode_chunked(&raw_body) {
                break decoded;
            }
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => return None,
                Ok(n) => raw_body.extend_from_slice(&chunk[..n]),
            }
        }
    } else {
        Vec::new()
    };

    Some(ParsedRequest { method, body })
}

fn write_raw_response(stream: &mut TcpStream, head: &str, body: &[u8]) {
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn write_response(stream: &mut TcpStream, status: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    write_raw_response(stream, &head, body);
}

struct LoopbackServer {
    addr: SocketAddr,
    hits: Arc<AtomicUsize>,
    bodies: Arc<Mutex<Vec<Vec<u8>>>>,
    release: Arc<Mutex<Vec<mpsc::Sender<()>>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl LoopbackServer {
    fn start(
        handler: impl Fn(ParsedRequest, &mut TcpStream, mpsc::Receiver<()>) + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let release = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let hits_thread = Arc::clone(&hits);
        let bodies_thread = Arc::clone(&bodies);
        let release_thread = Arc::clone(&release);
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
                let (tx, rx) = mpsc::channel();
                release_thread.lock().unwrap().push(tx);
                let hits_conn = Arc::clone(&hits_thread);
                let bodies_conn = Arc::clone(&bodies_thread);
                let handler = Arc::clone(&handler);
                thread::spawn(move || {
                    if let Some(req) = read_http_request(&mut stream) {
                        hits_conn.fetch_add(1, Ordering::SeqCst);
                        if !req.body.is_empty() {
                            bodies_conn.lock().unwrap().push(req.body.clone());
                        }
                        handler(req, &mut stream, rx);
                    }
                });
            }
        });
        Self {
            addr,
            hits,
            bodies,
            release,
            stop,
            handle: Some(handle),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }

    fn bodies(&self) -> Vec<Vec<u8>> {
        self.bodies.lock().unwrap().clone()
    }
}

impl Drop for LoopbackServer {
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

fn secret_url(addr: SocketAddr) -> String {
    format!("http://{addr}/{SECRET_PATH}?{SECRET_QUERY}")
}

fn client_with_routes(routes: Vec<String>) -> HttpClient {
    let resolver = Arc::new(move |_url: &Url| Ok(routes.clone()));
    HttpClient::new("HttpErrorsTest/1.0", &NetworkSettings::default())
        .unwrap()
        .with_proxy_resolver_for_test(resolver)
}

fn assert_no_url_leak(context: &str, text: &str) {
    let lower = text.to_ascii_lowercase();
    for forbidden in [SECRET_PATH, SECRET_QUERY, "error-secret-42"] {
        assert!(
            !lower.contains(forbidden),
            "{context} leaked {forbidden:?}: {text:?}"
        );
    }
}

fn assert_http_error(
    context: &str,
    error: &anyhow::Error,
    expected_kind: HttpErrorKind,
    expected_text: &str,
) {
    let http_error = error
        .downcast_ref::<HttpError>()
        .unwrap_or_else(|| panic!("{context}: expected HttpError, got {error:?}"));
    assert_eq!(http_error.kind(), expected_kind, "{context}: wrong kind");
    assert_eq!(
        http_error.to_string(),
        expected_text,
        "{context}: wrong HttpError text"
    );
    assert_eq!(
        error.to_string(),
        expected_text,
        "{context}: wrong outer error text"
    );
    let _: &dyn std::error::Error = http_error;
    assert_no_url_leak(context, &http_error.to_string());
    assert_no_url_leak(context, &format!("{error:#}"));
}

fn read_body_to_error(body: AsyncBody) -> io::Error {
    let Inner::AsyncReader(mut reader) = body.0 else {
        panic!("expected streamed AsyncReader body");
    };
    let mut buf = [0u8; 256];
    block_on(async move {
        loop {
            let slice = &mut buf[..];
            let mut pinned = reader.as_mut();
            match poll_fn(move |cx| pinned.as_mut().poll_read(cx, slice)).await {
                Ok(0) => panic!("expected body error, got EOF"),
                Ok(_) => continue,
                Err(error) => return error,
            }
        }
    })
}

fn assert_http_io_error(
    context: &str,
    error: &io::Error,
    expected_kind: HttpErrorKind,
    expected_io_kind: Option<io::ErrorKind>,
    expected_text: &str,
) {
    if let Some(expected_io_kind) = expected_io_kind {
        assert_eq!(
            error.kind(),
            expected_io_kind,
            "{context}: wrong io::ErrorKind"
        );
    }
    let http_error = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<HttpError>())
        .unwrap_or_else(|| panic!("{context}: expected HttpError in io::Error, got {error:?}"));
    assert_eq!(http_error.kind(), expected_kind, "{context}: wrong kind");
    assert_eq!(
        http_error.to_string(),
        expected_text,
        "{context}: wrong HttpError text"
    );
    assert_eq!(
        error.to_string(),
        expected_text,
        "{context}: wrong outer io::Error text"
    );
    let _: &dyn std::error::Error = http_error;
    assert_no_url_leak(context, &http_error.to_string());
    assert_no_url_leak(context, &format!("{error:?}"));
}

fn post_bytes(url: String, payload: &'static [u8]) -> Request<AsyncBody> {
    Request::builder()
        .method("POST")
        .uri(url)
        .header("content-length", payload.len().to_string())
        .body(AsyncBody::from(payload.to_vec()))
        .unwrap()
}

#[test]
fn unavailable_client_returns_unavailable_error() {
    let client = HttpClient::unavailable();
    let url = format!("http://127.0.0.1:9/{SECRET_PATH}?{SECRET_QUERY}");
    let error = block_on(client.get(&url, AsyncBody::empty(), true))
        .map(|r| r.status())
        .expect_err("unavailable client must fail");
    assert_http_error(
        "unavailable",
        &error,
        HttpErrorKind::Unavailable,
        "HTTP client unavailable",
    );
}

#[test]
fn disallowed_scheme_returns_refused_error() {
    let client = HttpClient::new("HttpErrorsTest/1.0", &NetworkSettings::default()).unwrap();
    let url = format!("ftp://127.0.0.1/{SECRET_PATH}?{SECRET_QUERY}");
    let error = block_on(client.get(&url, AsyncBody::empty(), true))
        .map(|r| r.status())
        .expect_err("disallowed scheme must be refused");
    assert_http_error(
        "disallowed scheme",
        &error,
        HttpErrorKind::Refused,
        "HTTP URL scheme refused",
    );
}

#[test]
fn redirect_limit_returns_refused_error() {
    let server = LoopbackServer::start(|_req, stream, _| {
        let head = format!(
            "HTTP/1.1 302 Found\r\nLocation: /{SECRET_PATH}?{SECRET_QUERY}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        write_raw_response(stream, &head, b"");
    });
    let client = HttpClient::new("HttpErrorsTest/1.0", &NetworkSettings::default()).unwrap();
    let error = block_on(client.get(&secret_url(server.addr), AsyncBody::empty(), true))
        .map(|r| r.status())
        .expect_err("redirect loop must hit limit");
    assert_http_error(
        "redirect limit",
        &error,
        HttpErrorKind::Refused,
        "HTTP redirect limit exceeded",
    );
}

#[test]
fn invalid_proxy_setting_returns_proxy_error() {
    let settings = NetworkSettings {
        proxy: Some("not a url".to_owned()),
        ..Default::default()
    };
    let client = HttpClient::new("HttpErrorsTest/1.0", &settings).unwrap();
    let url = format!("http://127.0.0.1:9/{SECRET_PATH}?{SECRET_QUERY}");
    let error = block_on(client.get(&url, AsyncBody::empty(), true))
        .map(|r| r.status())
        .expect_err("invalid proxy setting must fail");
    assert_http_error(
        "invalid proxy setting",
        &error,
        HttpErrorKind::Proxy,
        "invalid network.proxy URL",
    );
}

#[test]
fn socks_proxy_closed_port_returns_proxy_error() {
    let settings = NetworkSettings {
        proxy: Some(format!("socks5://{}", closed_port())),
        ..Default::default()
    };
    let client = HttpClient::new("HttpErrorsTest/1.0", &settings).unwrap();
    let url = format!("http://127.0.0.1:9/{SECRET_PATH}?{SECRET_QUERY}");
    let error = block_on(client.get(&url, AsyncBody::empty(), true))
        .map(|r| r.status())
        .expect_err("closed SOCKS proxy port must fail");
    assert_http_error(
        "socks closed port",
        &error,
        HttpErrorKind::Proxy,
        "HTTP proxy connection failed",
    );
}

#[test]
fn failing_proxy_resolver_returns_proxy_error() {
    let text = "HTTP proxy: OS proxy resolution failed; set network.proxy";
    let resolver = Arc::new(move |_url: &Url| Err(text.to_owned()));
    let client = HttpClient::new("HttpErrorsTest/1.0", &NetworkSettings::default())
        .unwrap()
        .with_proxy_resolver_for_test(resolver);
    let url = format!("http://127.0.0.1:9/{SECRET_PATH}?{SECRET_QUERY}");
    let error = block_on(client.get(&url, AsyncBody::empty(), true))
        .map(|r| r.status())
        .expect_err("failing proxy resolver must fail");
    assert_http_error("failing resolver", &error, HttpErrorKind::Proxy, text);
}

#[test]
fn direct_closed_port_returns_connect_error() {
    let client = HttpClient::new("HttpErrorsTest/1.0", &NetworkSettings::default()).unwrap();
    let error = block_on(client.get(&secret_url(closed_port()), AsyncBody::empty(), true))
        .map(|r| r.status())
        .expect_err("direct request to closed port must fail");
    assert_http_error(
        "direct closed port",
        &error,
        HttpErrorKind::Connect,
        "HTTP request failed",
    );
}

#[test]
fn http_proxy_closed_port_returns_connect_error() {
    let settings = NetworkSettings {
        proxy: Some(format!("http://{}", closed_port())),
        ..Default::default()
    };
    let client = HttpClient::new("HttpErrorsTest/1.0", &settings).unwrap();
    let url = format!("http://127.0.0.1:9/{SECRET_PATH}?{SECRET_QUERY}");
    let error = block_on(client.get(&url, AsyncBody::empty(), true))
        .map(|r| r.status())
        .expect_err("HTTP proxy at closed port must fail");
    assert_http_error(
        "http proxy closed port",
        &error,
        HttpErrorKind::Connect,
        "HTTP request failed",
    );
}

#[test]
fn silent_server_returns_timeout_error() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let handle = thread::spawn(move || {
        if let Ok((stream, _)) = listener.accept() {
            let _ = stop_rx.recv_timeout(MAX_WAIT);
            drop(stream);
        }
    });

    let client = HttpClient::new("HttpErrorsTest/1.0", &NetworkSettings::default()).unwrap();
    let request = Request::builder()
        .uri(secret_url(addr))
        .timeout(Duration::from_millis(150))
        .body(AsyncBody::empty())
        .unwrap();
    let error = block_on(client.send(request))
        .map(|r| r.status())
        .expect_err("silent server must time out");
    let _ = stop_tx.send(());
    let _ = handle.join();

    assert_http_error(
        "timeout",
        &error,
        HttpErrorKind::Timeout,
        "HTTP request timed out",
    );
}

#[test]
fn server_closing_after_request_returns_transport_error() {
    let server = LoopbackServer::start(|_req, _stream, _| {});
    let client = HttpClient::new("HttpErrorsTest/1.0", &NetworkSettings::default()).unwrap();
    let error = block_on(client.get(&secret_url(server.addr), AsyncBody::empty(), true))
        .map(|r| r.status())
        .expect_err("closing after request must fail");
    assert_eq!(server.hits(), 1);
    assert_http_error(
        "transport close",
        &error,
        HttpErrorKind::Transport,
        "HTTP request failed",
    );
}

#[test]
fn truncated_body_via_read_limited_returns_body_read_error() {
    let server = LoopbackServer::start(|_req, stream, _| {
        write_raw_response(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: 1024\r\nConnection: close\r\n\r\n",
            b"short",
        );
    });
    let client = HttpClient::new("HttpErrorsTest/1.0", &NetworkSettings::default()).unwrap();
    let response =
        block_on(client.get(&secret_url(server.addr), AsyncBody::empty(), true)).unwrap();
    let error = block_on(read_limited(response, 4096))
        .expect_err("truncated body must fail in read_limited");
    assert_http_error(
        "truncated body read_limited",
        &error,
        HttpErrorKind::BodyRead,
        "HTTP response body could not be read",
    );
}

#[test]
fn truncated_body_via_direct_read_returns_body_read_error() {
    let server = LoopbackServer::start(|_req, stream, _| {
        write_raw_response(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: 1024\r\nConnection: close\r\n\r\n",
            b"short",
        );
    });
    let client = HttpClient::new("HttpErrorsTest/1.0", &NetworkSettings::default()).unwrap();
    let response =
        block_on(client.get(&secret_url(server.addr), AsyncBody::empty(), true)).unwrap();
    let error = read_body_to_error(response.into_body());
    assert_http_io_error(
        "truncated body direct read",
        &error,
        HttpErrorKind::BodyRead,
        None,
        "HTTP response body could not be read",
    );
}

#[test]
fn body_idle_timeout_returns_body_read_error_with_timed_out_io_kind() {
    let server = LoopbackServer::start(|_req, stream, stop| {
        write_raw_response(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: 1024\r\nConnection: close\r\n\r\n",
            b"half",
        );
        let _ = stop.recv_timeout(MAX_WAIT);
    });
    let client = HttpClient::new("HttpErrorsTest/1.0", &NetworkSettings::default()).unwrap();
    let mut request = Request::builder()
        .uri(secret_url(server.addr))
        .body(AsyncBody::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(BodyIdleTimeout(Some(Duration::from_millis(150))));
    let response = block_on(client.send(request)).unwrap();
    let error = read_body_to_error(response.into_body());
    assert_http_io_error(
        "body idle timeout",
        &error,
        HttpErrorKind::BodyRead,
        Some(io::ErrorKind::TimedOut),
        "HTTP response body idle timeout",
    );
}

#[test]
fn body_at_limit_is_accepted_and_one_byte_over_returns_too_large_error() {
    const LIMIT: usize = 64;
    let exact_server = LoopbackServer::start(|_req, stream, _| {
        write_raw_response(
            stream,
            "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n",
            &[b'a'; LIMIT],
        );
    });
    let over_server = LoopbackServer::start(|_req, stream, _| {
        write_raw_response(
            stream,
            "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n",
            &[b'b'; LIMIT + 1],
        );
    });
    let client = HttpClient::new("HttpErrorsTest/1.0", &NetworkSettings::default()).unwrap();

    let exact_response =
        block_on(client.get(&secret_url(exact_server.addr), AsyncBody::empty(), true)).unwrap();
    let body = block_on(read_limited(exact_response, LIMIT)).unwrap();
    assert_eq!(body, vec![b'a'; LIMIT]);

    let over_response =
        block_on(client.get(&secret_url(over_server.addr), AsyncBody::empty(), true)).unwrap();
    let error = block_on(read_limited(over_response, LIMIT))
        .expect_err("one byte over limit without Content-Length must fail");
    assert_http_error(
        "too large",
        &error,
        HttpErrorKind::TooLarge,
        "HTTP response body exceeds the size limit",
    );
}

#[test]
fn post_retries_next_proxy_when_first_http_proxy_port_is_closed() {
    let payload = b"post-body-after-http-connect-failure";
    let second_proxy = LoopbackServer::start(|req, stream, _| {
        assert_eq!(req.method, "POST");
        write_response(stream, "200 OK", b"second-ok");
    });
    let client = client_with_routes(vec![
        format!("http://{}", closed_port()),
        format!("http://{}", second_proxy.addr),
    ]);
    let response = block_on(client.send(post_bytes(
        format!("http://origin.invalid/{SECRET_PATH}?{SECRET_QUERY}"),
        payload,
    )))
    .expect("POST with in-memory body must retry after HTTP proxy connect failure");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        block_on(read_limited(response, 1024)).unwrap(),
        b"second-ok"
    );
    assert_eq!(second_proxy.hits(), 1);
    assert_eq!(second_proxy.bodies(), vec![payload.to_vec()]);
}

#[test]
fn post_retries_next_proxy_when_first_socks_proxy_port_is_closed() {
    let payload = b"post-body-after-socks-connect-failure";
    let second_proxy = LoopbackServer::start(|req, stream, _| {
        assert_eq!(req.method, "POST");
        write_response(stream, "200 OK", b"second-socks-ok");
    });
    let client = client_with_routes(vec![
        format!("socks5h://{}", closed_port()),
        format!("http://{}", second_proxy.addr),
    ]);
    let response = block_on(client.send(post_bytes(
        format!("http://origin.invalid/{SECRET_PATH}?{SECRET_QUERY}"),
        payload,
    )))
    .expect("POST with in-memory body must retry after SOCKS proxy connect failure");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        block_on(read_limited(response, 1024)).unwrap(),
        b"second-socks-ok"
    );
    assert_eq!(second_proxy.hits(), 1);
    assert_eq!(second_proxy.bodies(), vec![payload.to_vec()]);
}

#[test]
fn post_does_not_retry_when_first_proxy_closes_after_reading_request() {
    let first_proxy = LoopbackServer::start(|_req, _stream, _| {});
    let second_proxy = LoopbackServer::start(|_req, stream, _| {
        write_response(stream, "200 OK", b"unexpected");
    });
    let client = client_with_routes(vec![
        format!("http://{}", first_proxy.addr),
        format!("http://{}", second_proxy.addr),
    ]);
    let error = block_on(client.send(post_bytes(
        format!("http://origin.invalid/{SECRET_PATH}?{SECRET_QUERY}"),
        b"do-not-replay",
    )))
    .map(|r| r.status())
    .expect_err("POST must not retry after Transport failure");
    assert_http_error(
        "post transport failure",
        &error,
        HttpErrorKind::Transport,
        "HTTP request failed",
    );
    assert_eq!(first_proxy.hits(), 1);
    assert_eq!(second_proxy.hits(), 0);
}

#[test]
fn get_retries_next_proxy_when_first_proxy_closes_after_reading_request() {
    let first_proxy = LoopbackServer::start(|_req, _stream, _| {});
    let second_proxy = LoopbackServer::start(|req, stream, _| {
        assert_eq!(req.method, "GET");
        write_response(stream, "200 OK", b"from-second");
    });
    let client = client_with_routes(vec![
        format!("http://{}", first_proxy.addr),
        format!("http://{}", second_proxy.addr),
    ]);
    let response = block_on(client.get(
        &format!("http://origin.invalid/{SECRET_PATH}?{SECRET_QUERY}"),
        AsyncBody::empty(),
        true,
    ))
    .expect("GET must retry after first proxy closes");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        block_on(read_limited(response, 1024)).unwrap(),
        b"from-second"
    );
    assert_eq!(first_proxy.hits(), 1);
    assert_eq!(second_proxy.hits(), 1);
}

#[test]
fn post_does_not_retry_after_timeout() {
    let first_proxy = LoopbackServer::start(|_req, _stream, stop| {
        let _ = stop.recv_timeout(MAX_WAIT);
    });
    let second_proxy = LoopbackServer::start(|_req, stream, _| {
        write_response(stream, "200 OK", b"unexpected");
    });
    let client = client_with_routes(vec![
        format!("http://{}", first_proxy.addr),
        format!("http://{}", second_proxy.addr),
    ]);
    let mut request = post_bytes(
        format!("http://origin.invalid/{SECRET_PATH}?{SECRET_QUERY}"),
        b"timeout-body",
    );
    request
        .extensions_mut()
        .insert(yard_http::http_client::RequestTimeout(
            Duration::from_millis(150),
        ));
    let error = block_on(client.send(request))
        .map(|r| r.status())
        .expect_err("POST must not retry after Timeout");
    assert_http_error(
        "post timeout failure",
        &error,
        HttpErrorKind::Timeout,
        "HTTP request timed out",
    );
    assert_eq!(second_proxy.hits(), 0);
}

#[test]
fn streaming_body_is_never_sent_twice() {
    let first_proxy = LoopbackServer::start(|_req, _stream, _| {});
    let second_proxy = LoopbackServer::start(|_req, stream, _| {
        write_response(stream, "200 OK", b"unexpected");
    });
    let client = client_with_routes(vec![
        format!("http://{}", first_proxy.addr),
        format!("http://{}", second_proxy.addr),
    ]);
    let payload = b"streamed-put-body".to_vec();
    let request = Request::builder()
        .method("PUT")
        .uri(format!(
            "http://origin.invalid/{SECRET_PATH}?{SECRET_QUERY}"
        ))
        .header("content-length", payload.len().to_string())
        .body(AsyncBody::from_reader(futures::io::Cursor::new(payload)))
        .unwrap();
    let error = block_on(client.send(request))
        .map(|r| r.status())
        .expect_err("streaming PUT must not be replayed on a second proxy");
    assert_http_error(
        "streaming body failure",
        &error,
        HttpErrorKind::Transport,
        "HTTP request failed",
    );
    assert_eq!(first_proxy.hits(), 1);
    assert_eq!(second_proxy.hits(), 0);
}

#[test]
fn all_routes_failing_returns_last_error_without_direct_fallback() {
    let origin = LoopbackServer::start(|_req, stream, _| {
        write_response(stream, "200 OK", b"must-not-hit-origin");
    });

    // HTTP closed then SOCKS closed -> last error is Proxy.
    let client_proxy_last = client_with_routes(vec![
        format!("http://{}", closed_port()),
        format!("socks5h://{}", closed_port()),
    ]);
    let error = block_on(client_proxy_last.get(
        &origin.url(&format!("/{SECRET_PATH}?{SECRET_QUERY}")),
        AsyncBody::empty(),
        true,
    ))
    .map(|r| r.status())
    .expect_err("all routes failing must return error");
    assert_http_error(
        "all routes fail proxy last",
        &error,
        HttpErrorKind::Proxy,
        "HTTP proxy connection failed",
    );
    assert_eq!(origin.hits(), 0);

    // SOCKS closed then HTTP closed -> last error is Connect.
    let client_connect_last = client_with_routes(vec![
        format!("socks5h://{}", closed_port()),
        format!("http://{}", closed_port()),
    ]);
    let error = block_on(client_connect_last.get(
        &origin.url(&format!("/{SECRET_PATH}?{SECRET_QUERY}")),
        AsyncBody::empty(),
        true,
    ))
    .map(|r| r.status())
    .expect_err("all routes failing must return error");
    assert_http_error(
        "all routes fail connect last",
        &error,
        HttpErrorKind::Connect,
        "HTTP request failed",
    );
    assert_eq!(origin.hits(), 0);
}
