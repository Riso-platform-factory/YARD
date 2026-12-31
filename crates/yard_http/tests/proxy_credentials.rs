//! Installs process-wide log capture; isolated from other logging test binaries.
use std::{
    future::Future,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex, OnceLock,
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
const PROBE: &str = "yard_http_proxy_credentials_probe";

type DiagnosticRecords = Vec<(log::Level, String)>;
type TraceRecords = Vec<(tracing::Level, String)>;

static DIAGNOSTICS: Mutex<DiagnosticRecords> = Mutex::new(Vec::new());
static TRACE_EVENTS: Mutex<TraceRecords> = Mutex::new(Vec::new());

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_http")
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        DIAGNOSTICS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((record.level(), record.args().to_string()));
        match record.level() {
            log::Level::Error => tracing::error!(target: PROBE, "{}", record.args()),
            log::Level::Warn => tracing::warn!(target: PROBE, "{}", record.args()),
            log::Level::Info => tracing::info!(target: PROBE, "{}", record.args()),
            log::Level::Debug => tracing::debug!(target: PROBE, "{}", record.args()),
            log::Level::Trace => tracing::trace!(target: PROBE, "{}", record.args()),
        }
    }

    fn flush(&self) {}
}

#[derive(Default)]
struct Fields(String);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write;
        let rendered = format!("{value:?}").replace('"', "");
        write!(self.0, " {}={rendered}", field.name()).unwrap();
    }
}

struct Trace;

impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::always()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attrs: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        TRACE_EVENTS
            .lock()
            .unwrap()
            .push((*attrs.metadata().level(), fields.0));
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        TRACE_EVENTS
            .lock()
            .unwrap()
            .push((tracing::Level::TRACE, fields.0));
    }
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let target = event.metadata().target();
        if !target.starts_with("yard_http") && target != PROBE {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        TRACE_EVENTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((*event.metadata().level(), fields.0));
    }

    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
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

fn assert_refused(proxy: &str, expected_warning: &str) {
    DIAGNOSTICS.lock().unwrap().clear();
    TRACE_EVENTS.lock().unwrap().clear();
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
    let diagnostics = DIAGNOSTICS.lock().unwrap().clone();
    let traces = TRACE_EVENTS.lock().unwrap().clone();
    for secret in ["jane", "S3cret", "%6Aane", "S3%63ret"] {
        assert!(!error.contains(secret));
        assert!(
            diagnostics.iter().all(|(_, text)| !text.contains(secret)),
            "diagnostic log leaked {secret}"
        );
        assert!(
            traces.iter().all(|(_, text)| !text.contains(secret)),
            "trace leaked {secret}"
        );
    }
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
}

static TEST_LOCK: Mutex<()> = Mutex::new(());
static LOG_INIT: OnceLock<()> = OnceLock::new();
fn credential_case(proxy: &str) {
    refusal_case(
        proxy,
        "network.proxy must not contain a username or password",
    );
}

fn refusal_case(proxy: &str, expected_warning: &str) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    LOG_INIT.get_or_init(|| {
        log::set_logger(&Diagnostics).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
        tracing::subscriber::set_global_default(Trace).unwrap();
    });
    assert_refused(proxy, expected_warning);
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
