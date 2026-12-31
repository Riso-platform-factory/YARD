//! Proxy exception rules (`network.no_proxy`) for ordinary HTTP requests:
//! - entry forms: host names (exact and subdomains), leading `.`, leading `*.`, IPv4, IPv4 CIDR,
//!   IPv6, IPv6 CIDR, `*`, case-insensitivity, invalid entries match nothing;
//! - loopback is not an exception by itself;
//! - redirects crossing from an excepted host to a non-excepted host and back;
//! - invalid `network.proxy` fails closed even for excepted hosts;
//! - excepted hosts skip SOCKS proxy DNS lookups;
//! - `reconfigure` applies changed exceptions to subsequent requests.

use std::{
    future::Future,
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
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

fn write_response(
    stream: &mut TcpStream,
    status: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
) {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (name, value) in extra_headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

struct TestServer {
    addr: SocketAddr,
    hits: Arc<AtomicUsize>,
    seen: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl TestServer {
    fn start(handler: impl Fn(&str, &mut TcpStream) + Send + Sync + 'static) -> Self {
        Self::start_on("127.0.0.1:0", handler)
    }

    fn try_start_ipv6(
        handler: impl Fn(&str, &mut TcpStream) + Send + Sync + 'static,
    ) -> Option<Self> {
        let listener = TcpListener::bind("[::1]:0").ok()?;
        Some(Self::from_listener(listener, handler))
    }

    fn start_on(
        bind: &str,
        handler: impl Fn(&str, &mut TcpStream) + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind(bind).unwrap();
        Self::from_listener(listener, handler)
    }

    fn from_listener(
        listener: TcpListener,
        handler: impl Fn(&str, &mut TcpStream) + Send + Sync + 'static,
    ) -> Self {
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let hits_thread = Arc::clone(&hits);
        let seen_thread = Arc::clone(&seen);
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
                let hits_conn = Arc::clone(&hits_thread);
                let seen_conn = Arc::clone(&seen_thread);
                let handler = Arc::clone(&handler);
                thread::spawn(move || {
                    if let Some(line) = read_request_line(&mut stream) {
                        hits_conn.fetch_add(1, Ordering::SeqCst);
                        seen_conn.lock().unwrap().push(line.clone());
                        handler(&line, &mut stream);
                    }
                });
            }
        });
        Self {
            addr,
            hits,
            seen,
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

fn recording_origin() -> TestServer {
    TestServer::start(|_, stream| write_response(stream, "200 OK", &[], b"direct-origin"))
}

fn recording_proxy() -> TestServer {
    TestServer::start(|_, stream| write_response(stream, "200 OK", &[], b"via-proxy"))
}

fn client_with(proxy: &str, no_proxy: Option<&str>) -> HttpClient {
    HttpClient::new(
        "ProxyExceptionsTest/1.0",
        &NetworkSettings {
            proxy: Some(proxy.to_owned()),
            no_proxy: no_proxy.map(str::to_owned),
        },
    )
    .unwrap()
}

fn get_body(client: &HttpClient, url: &str) -> anyhow::Result<Vec<u8>> {
    let response = block_on(client.get(url, AsyncBody::empty(), true))?;
    assert_eq!(response.status(), StatusCode::OK);
    block_on(read_limited(response, 4096))
}

#[test]
fn network_no_proxy_entry_forms_and_case_rules() {
    let origin = recording_origin();
    let proxy = recording_proxy();
    let proxy_url = format!("http://{}", proxy.addr);

    // Loopback is not an exception by itself when `no_proxy` is missing, empty, or whitespace.
    for no_proxy in [None, Some(""), Some("   , ,  ")] {
        let proxy_before = proxy.hits.load(Ordering::SeqCst);
        let origin_before = origin.hits.load(Ordering::SeqCst);
        let client = client_with(&proxy_url, no_proxy);
        let body = get_body(&client, &origin.url("/loopback")).unwrap();
        assert_eq!(body, b"via-proxy", "no_proxy={no_proxy:?}");
        assert_eq!(proxy.hits.load(Ordering::SeqCst), proxy_before + 1);
        assert_eq!(origin.hits.load(Ordering::SeqCst), origin_before);
    }

    // Entry forms (names, leading dot, leading `*.`, case, IPv6, CIDR, invalid entries, `*`)
    // go through the same matcher for `network.no_proxy` and `NO_PROXY`; check them without
    // dialling anything outside this machine.
    const TEST_PROXY: &str = "http://proxy.example:8080";
    for (no_proxy, url, expect_proxied) in [
        ("example.invalid", "http://example.invalid/a", false),
        ("example.invalid", "http://sub.example.invalid/a", false),
        ("example.invalid", "http://badexample.invalid/a", true),
        (".example.invalid", "http://example.invalid/a", false),
        (".example.invalid", "http://sub.example.invalid/a", false),
        (".example.invalid", "http://badexample.invalid/a", true),
        ("*.example.invalid", "http://example.invalid/a", false),
        ("*.example.invalid", "http://sub.example.invalid/a", false),
        ("*.example.invalid", "http://badexample.invalid/a", true),
        ("EXAMPLE.INVALID", "http://sub.example.invalid/a", false),
        ("*.example.invalid", "http://SUB.EXAMPLE.INVALID/a", false),
        ("*.EXAMPLE.INVALID", "http://example.invalid/a", false),
        ("example.invalid", "http://example.invalid./a", false),
        ("example.invalid", "http://sub.example.invalid./a", false),
        ("example.invalid.", "http://example.invalid/a", false),
        (".example.invalid.", "http://example.invalid/a", false),
        (".", "http://example.invalid/a", true),
        ("2001:db8::1", "http://[2001:db8::1]/a", false),
        ("[2001:db8::1]", "http://[2001:db8::1]/a", false),
        ("2001:DB8::1", "http://[2001:db8::1]/a", false),
        ("2001:db8::/32", "http://[2001:db8::42]/a", false),
        ("[2001:db8::]/32", "http://[2001:db8::1]/a", false),
        ("2001:db9::/32", "http://[2001:db8::42]/a", true),
        ("::1/129", "http://[::1]/a", true),
        ("127.0.0.1/33", "http://127.0.0.1:9/a", true),
        ("not a host", "http://example.invalid/a", true),
        ("999.999.999.999", "http://example.invalid/a", true),
        ("http://example.invalid", "http://example.invalid/a", true),
        ("*", "http://example.invalid/a", false),
        ("*", "http://[::1]/a", false),
    ] {
        let routes = yard_http::proxy_routes_for_tests(
            Some(TEST_PROXY),
            &[("NO_PROXY", no_proxy)],
            None,
            None,
            url,
        )
        .unwrap_or_else(|err| panic!("no_proxy={no_proxy:?} url={url} failed: {err}"));
        let expected = if expect_proxied { TEST_PROXY } else { "DIRECT" };
        assert_eq!(
            routes,
            vec![expected.to_owned()],
            "no_proxy={no_proxy:?} url={url}"
        );
    }

    // Real local IPv4 hits: exact IP, CIDR, wildcard `*`, and whitespace/comma lists.
    for (no_proxy, expect_direct) in [
        ("127.0.0.1", true),
        ("127.0.0.1/32", true),
        ("127.0.0.0/8", true),
        ("10.0.0.0/8", false),
        ("*", true),
        (" , other.invalid , 127.0.0.1 , ", true),
    ] {
        let proxy_before = proxy.hits.load(Ordering::SeqCst);
        let origin_before = origin.hits.load(Ordering::SeqCst);
        let client = client_with(&proxy_url, Some(no_proxy));
        let body = get_body(&client, &origin.url("/ipv4")).unwrap();
        if expect_direct {
            assert_eq!(body, b"direct-origin", "no_proxy={no_proxy:?}");
            assert_eq!(origin.hits.load(Ordering::SeqCst), origin_before + 1);
            assert_eq!(proxy.hits.load(Ordering::SeqCst), proxy_before);
        } else {
            assert_eq!(body, b"via-proxy", "no_proxy={no_proxy:?}");
            assert_eq!(proxy.hits.load(Ordering::SeqCst), proxy_before + 1);
            assert_eq!(origin.hits.load(Ordering::SeqCst), origin_before);
        }
    }

    // Real local IPv6 loopback hits when IPv6 loopback is available on this host.
    if let Some(v6_origin) =
        TestServer::try_start_ipv6(|_, stream| write_response(stream, "200 OK", &[], b"direct-v6"))
    {
        for (no_proxy, expect_direct) in [
            (None, false),
            (Some("::1"), true),
            (Some("::1/128"), true),
            (Some("2001:db8::/32"), false),
            (Some("*"), true),
        ] {
            let proxy_before = proxy.hits.load(Ordering::SeqCst);
            let origin_before = v6_origin.hits.load(Ordering::SeqCst);
            let client = client_with(&proxy_url, no_proxy);
            let body = get_body(&client, &v6_origin.url("/ipv6")).unwrap();
            if expect_direct {
                assert_eq!(body, b"direct-v6", "no_proxy={no_proxy:?}");
                assert_eq!(v6_origin.hits.load(Ordering::SeqCst), origin_before + 1);
                assert_eq!(proxy.hits.load(Ordering::SeqCst), proxy_before);
            } else {
                assert_eq!(body, b"via-proxy", "no_proxy={no_proxy:?}");
                assert_eq!(proxy.hits.load(Ordering::SeqCst), proxy_before + 1);
                assert_eq!(v6_origin.hits.load(Ordering::SeqCst), origin_before);
            }
        }
    }
}

#[test]
fn redirect_crossing_exception_boundary_and_back() {
    let origin = TestServer::start(|line, stream| {
        if line.contains(" /start ") {
            write_response(
                stream,
                "302 Found",
                &[("Location", "http://outside.invalid/middle")],
                b"",
            );
        } else if line.contains(" /end ") {
            write_response(stream, "200 OK", &[], b"back-direct");
        } else {
            write_response(stream, "404 Not Found", &[], b"");
        }
    });
    let end_url = origin.url("/end");
    let proxy = TestServer::start(move |line, stream| {
        if line.contains("http://outside.invalid/middle") {
            write_response(stream, "302 Found", &[("Location", &end_url)], b"");
        } else {
            write_response(stream, "502 Bad Gateway", &[], b"unexpected-proxy-hop");
        }
    });

    let client = client_with(&format!("http://{}", proxy.addr), Some("127.0.0.1"));
    let body = get_body(&client, &origin.url("/start")).unwrap();
    assert_eq!(body, b"back-direct");
    assert_eq!(
        origin.hits.load(Ordering::SeqCst),
        2,
        "origin must receive hop 1 and hop 3 directly: {:?}",
        *origin.seen.lock().unwrap()
    );
    assert_eq!(
        proxy.hits.load(Ordering::SeqCst),
        1,
        "proxy must receive only hop 2: {:?}",
        *proxy.seen.lock().unwrap()
    );
    assert!(
        proxy.seen.lock().unwrap()[0].contains("http://outside.invalid/middle"),
        "proxy saw unexpected request line: {:?}",
        *proxy.seen.lock().unwrap()
    );
}

#[test]
fn invalid_proxy_fails_closed_even_for_excepted_host() {
    let origin = recording_origin();
    for no_proxy in [Some("127.0.0.1"), Some("*")] {
        let client = client_with("not a url", no_proxy);
        let err = block_on(client.get(&origin.url("/blocked"), AsyncBody::empty(), true))
            .err()
            .expect("invalid network.proxy must refuse excepted hosts");
        assert!(
            err.to_string().to_ascii_lowercase().contains("proxy"),
            "expected proxy error, got: {err}"
        );
        assert_eq!(
            origin.hits.load(Ordering::SeqCst),
            0,
            "invalid network.proxy must never fall back to direct for no_proxy={no_proxy:?}"
        );
    }
}

#[test]
fn excepted_host_skips_socks_proxy_dns_lookup() {
    let origin = recording_origin();
    let lookups = Arc::new(AtomicUsize::new(0));
    let lookups_hook = Arc::clone(&lookups);
    let client = client_with("socks5://no-such-host.invalid:1080", Some("127.0.0.1"))
        .with_socks_lookup_for_test(Arc::new(move |_, _| {
            lookups_hook.fetch_add(1, Ordering::SeqCst);
            Err(io::Error::new(io::ErrorKind::NotFound, "no such host"))
        }));

    let direct = get_body(&client, &origin.url("/direct")).unwrap();
    assert_eq!(direct, b"direct-origin");
    assert_eq!(origin.hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        lookups.load(Ordering::SeqCst),
        0,
        "excepted host must not resolve SOCKS proxy host name"
    );

    let err = block_on(client.get(
        "http://not-excepted.invalid/proxied",
        AsyncBody::empty(),
        true,
    ))
    .err()
    .expect("non-excepted host must attempt unresolvable SOCKS proxy");
    assert!(
        err.to_string().to_ascii_lowercase().contains("proxy"),
        "expected proxy error, got: {err}"
    );
    assert!(
        lookups.load(Ordering::SeqCst) >= 1,
        "non-excepted host must resolve SOCKS proxy host name"
    );
}

#[test]
fn reconfigure_changes_exceptions_between_requests() {
    let origin = recording_origin();
    let proxy = recording_proxy();
    let proxy_url = format!("http://{}", proxy.addr);

    let client = client_with(&proxy_url, None);
    assert_eq!(
        get_body(&client, &origin.url("/step1")).unwrap(),
        b"via-proxy"
    );
    assert_eq!(proxy.hits.load(Ordering::SeqCst), 1);
    assert_eq!(origin.hits.load(Ordering::SeqCst), 0);

    client.reconfigure(&NetworkSettings {
        proxy: Some(proxy_url.clone()),
        no_proxy: Some("127.0.0.1".to_owned()),
    });
    assert_eq!(
        get_body(&client, &origin.url("/step2")).unwrap(),
        b"direct-origin"
    );
    assert_eq!(proxy.hits.load(Ordering::SeqCst), 1);
    assert_eq!(origin.hits.load(Ordering::SeqCst), 1);

    client.reconfigure(&NetworkSettings {
        proxy: Some(proxy_url),
        no_proxy: Some("other.invalid".to_owned()),
    });
    assert_eq!(
        get_body(&client, &origin.url("/step3")).unwrap(),
        b"via-proxy"
    );
    assert_eq!(proxy.hits.load(Ordering::SeqCst), 2);
    assert_eq!(origin.hits.load(Ordering::SeqCst), 1);

    client.reconfigure(&NetworkSettings {
        proxy: Some("not a url".to_owned()),
        no_proxy: Some("127.0.0.1".to_owned()),
    });
    assert!(block_on(client.get(&origin.url("/step4"), AsyncBody::empty(), true)).is_err());
    assert_eq!(origin.hits.load(Ordering::SeqCst), 1);

    client.reconfigure(&NetworkSettings::default());
    assert_eq!(
        get_body(&client, &origin.url("/step5")).unwrap(),
        b"direct-origin"
    );
    assert_eq!(origin.hits.load(Ordering::SeqCst), 2);
}
