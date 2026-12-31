//! Logging for `network.no_proxy`:
//! - `http-configure` records how many entries `network.no_proxy` has, never the entries;
//! - managed `http-configure` also logs only the count, never the entries or proxy value;
//! - a non-text `no_proxy` (such as a number) deserializes cleanly, logs one `WARN`,
//!   counts as no exceptions, and leaves `network.proxy` in force.
//!
//! Installs a process-wide logger and tracing subscriber; alone in its binary.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    future::Future,
    io::{Read, Write},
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

#[derive(Clone, Debug)]
struct SpanRecord {
    name: &'static str,
    fields: String,
}

static DIAGNOSTICS: Mutex<Vec<(log::Level, Option<String>, String)>> = Mutex::new(Vec::new());
static SPANS: Mutex<Vec<(String, tracing::Level, String)>> = Mutex::new(Vec::new());
static SPANS_BY_ID: Mutex<BTreeMap<u64, SpanRecord>> = Mutex::new(BTreeMap::new());
static TRACE_EVENTS: Mutex<Vec<(tracing::Level, String)>> = Mutex::new(Vec::new());

thread_local! {
    static ENTERED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

fn current_span_name() -> Option<String> {
    let active = ENTERED.with(|stack| stack.borrow().last().copied())?;
    SPANS_BY_ID
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&active)
        .map(|s| s.name.to_owned())
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_http")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            let span = current_span_name();
            DIAGNOSTICS.lock().unwrap_or_else(|e| e.into_inner()).push((
                record.level(),
                span,
                record.args().to_string(),
            ));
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

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let name = attributes.metadata().name();
        let level = *attributes.metadata().level();
        let mut by_id = SPANS_BY_ID.lock().unwrap_or_else(|e| e.into_inner());
        let id = by_id.len() as u64 + 1;
        by_id.insert(
            id,
            SpanRecord {
                name,
                fields: fields.0.clone(),
            },
        );
        drop(by_id);
        if attributes.metadata().target().starts_with("yard_http") {
            SPANS.lock().unwrap_or_else(|e| e.into_inner()).push((
                name.to_owned(),
                level,
                fields.0,
            ));
        }
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, id: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        if let Some(span) = SPANS_BY_ID
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(&id.into_u64())
        {
            span.fields.push_str(&fields.0);
        }
    }
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if !event.metadata().target().starts_with("yard_http") {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        TRACE_EVENTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((*event.metadata().level(), fields.0));
    }

    fn enter(&self, id: &tracing::span::Id) {
        ENTERED.with(|stack| stack.borrow_mut().push(id.into_u64()));
    }

    fn exit(&self, _: &tracing::span::Id) {
        ENTERED.with(|stack| stack.borrow_mut().pop());
    }
}

fn clear() {
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    SPANS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    SPANS_BY_ID
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    TRACE_EVENTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

fn diagnostics() -> Vec<(log::Level, Option<String>, String)> {
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

fn spans() -> Vec<(String, tracing::Level, String)> {
    SPANS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn trace_events() -> Vec<(tracing::Level, String)> {
    TRACE_EVENTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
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

fn has_field(fields: &str, expected_name: &str, expected_value: &str) -> bool {
    fields
        .split_whitespace()
        .filter_map(|pair| pair.split_once('='))
        .any(|(name, value)| name == expected_name && value == expected_value)
}

#[test]
fn http_configure_logs_no_proxy_count_and_non_text_warns_once() {
    log::set_logger(&Diagnostics).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    tracing::subscriber::set_global_default(Trace).unwrap();

    let origin = SimpleServer::start(b"direct-origin");
    let proxy = SimpleServer::start(b"via-proxy");
    let proxy_url = format!("http://{}", proxy.addr);

    // 1. Unmanaged configuration logs the entry count (3) and never the entries themselves.
    clear();
    let _client = HttpClient::new(
        "NoProxyLogTest/1.0",
        &NetworkSettings {
            proxy: Some(proxy_url.clone()),
            no_proxy: Some("alpha-secret.invalid, *.beta-secret.invalid, 10.20.30.0/24".to_owned()),
        },
    )
    .unwrap();
    let captured_spans = spans();
    let captured_events = trace_events();
    let captured_diag = diagnostics();
    let cfg: Vec<_> = captured_spans
        .iter()
        .filter(|(name, _, _)| name == "http-configure")
        .collect();
    assert_eq!(cfg.len(), 1, "expected one http-configure span: {cfg:?}");
    assert_eq!(cfg[0].1, tracing::Level::INFO);
    assert!(
        has_field(&cfg[0].2, "no_proxy_entries", "3"),
        "http-configure must record no_proxy_entries=3: {:?}",
        cfg[0]
    );
    let combined = format!("{captured_spans:?} {captured_events:?} {captured_diag:?}");
    for secret in ["alpha-secret.invalid", "beta-secret.invalid", "10.20.30.0"] {
        assert!(
            !combined.contains(secret),
            "no_proxy entry leaked: {combined}"
        );
    }
    assert!(
        captured_diag.is_empty()
            && captured_events
                .iter()
                .all(|(level, _)| *level != tracing::Level::WARN && *level != tracing::Level::ERROR),
        "valid no_proxy must not warn: diag={captured_diag:?} events={captured_events:?}"
    );

    // 2. Managed configuration also logs only the entry count (2) and no values.
    clear();
    let _managed = HttpClient::new_with_managed_proxy(
        "NoProxyLogManaged/1.0",
        &NetworkSettings {
            proxy: Some("http://managed-proxy-secret.invalid:8473".to_owned()),
            no_proxy: Some("gamma-secret.invalid, delta-secret.invalid".to_owned()),
        },
        true,
    )
    .unwrap();
    let captured_spans = spans();
    let captured_events = trace_events();
    let captured_diag = diagnostics();
    let cfg: Vec<_> = captured_spans
        .iter()
        .filter(|(name, _, _)| name == "http-configure")
        .collect();
    assert_eq!(
        cfg.len(),
        1,
        "expected one managed http-configure span: {cfg:?}"
    );
    assert!(
        has_field(&cfg[0].2, "no_proxy_entries", "2"),
        "managed http-configure must record no_proxy_entries=2: {:?}",
        cfg[0]
    );
    let combined = format!("{captured_spans:?} {captured_events:?} {captured_diag:?}");
    for secret in [
        "managed-proxy-secret.invalid",
        "8473",
        "gamma-secret.invalid",
        "delta-secret.invalid",
    ] {
        assert!(
            !combined.contains(secret),
            "managed config leaked: {combined}"
        );
    }
    assert!(captured_diag.is_empty());

    // 3. A non-text `no_proxy` (number) logs nothing when deserialized repeatedly;
    //    using it in `HttpClient::new` logs one WARN inside `http-configure` with
    //    `no_proxy_entries=0`, never logs the value, and leaves `network.proxy` in force.
    clear();
    let raw = serde_json::json!({
        "proxy": proxy_url,
        "no_proxy": 987654,
    });
    let _first: NetworkSettings =
        serde_json::from_value(raw.clone()).expect("non-text no_proxy must deserialize cleanly");
    let settings: NetworkSettings =
        serde_json::from_value(raw).expect("non-text no_proxy must deserialize cleanly");
    assert!(
        diagnostics().is_empty() && trace_events().is_empty() && spans().is_empty(),
        "deserializing non-text no_proxy must log nothing: diag={:?} events={:?} spans={:?}",
        diagnostics(),
        trace_events(),
        spans()
    );

    let client = HttpClient::new("NoProxyNonText/1.0", &settings).unwrap();
    let captured_spans = spans();
    let captured_events = trace_events();
    let captured_diag = diagnostics();
    let cfg: Vec<_> = captured_spans
        .iter()
        .filter(|(name, _, _)| name == "http-configure")
        .collect();
    assert_eq!(cfg.len(), 1, "expected one http-configure span: {cfg:?}");
    assert_eq!(cfg[0].1, tracing::Level::INFO);
    assert!(
        has_field(&cfg[0].2, "no_proxy_entries", "0"),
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
    let combined = format!("{captured_spans:?} {captured_events:?} {captured_diag:?}");
    assert!(
        !combined.contains("987654"),
        "non-text no_proxy value leaked in logs: {combined}"
    );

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
