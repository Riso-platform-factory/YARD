//! Logging for body idle timeout:
//! - exactly one `WARN` in diagnostics and in the lifecycle trace, emitted inside the
//!   request's own `http-request` span;
//! - zero `ERROR`s;
//! - no second `WARN` when the failed body is polled again;
//! - no host, port, URL, path, or query in the error or any log.
//!
//! Installs a process-wide logger bridge and tracing subscriber; alone in its binary.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    error::Error as _,
    future::{Future, poll_fn},
    io::{ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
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

const MAX_WAIT: Duration = Duration::from_secs(30);
const PROBE: &str = "yard_http_idle_timeout_probe";
const SECRET_PATH: &str = "secret-idle-log-path";
const SECRET_QUERY: &str = "token=idle-log-secret-888";

#[derive(Clone, Debug)]
struct SpanRecord {
    name: &'static str,
    fields: String,
}

#[derive(Clone, Debug)]
struct LogEntry {
    span: Option<String>,
    level: String,
    message: String,
}

struct Captured {
    spans_by_id: BTreeMap<u64, SpanRecord>,
    diagnostics: Vec<LogEntry>,
    trace_events: Vec<LogEntry>,
}

static CAPTURED: Mutex<Captured> = Mutex::new(Captured {
    spans_by_id: BTreeMap::new(),
    diagnostics: Vec::new(),
    trace_events: Vec::new(),
});

thread_local! {
    static ENTERED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

fn current_span_label() -> Option<String> {
    let active = ENTERED.with(|stack| stack.borrow().last().copied())?;
    let captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    captured
        .spans_by_id
        .get(&active)
        .map(|s| format!("{}{}", s.name, s.fields))
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_http")
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let message = record.args().to_string();
        let span = current_span_label();
        CAPTURED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .diagnostics
            .push(LogEntry {
                span,
                level: record.level().to_string(),
                message: message.clone(),
            });
        match record.level() {
            log::Level::Error => tracing::error!(target: PROBE, "{message}"),
            log::Level::Warn => tracing::warn!(target: PROBE, "{message}"),
            log::Level::Info => tracing::info!(target: PROBE, "{message}"),
            log::Level::Debug => tracing::debug!(target: PROBE, "{message}"),
            log::Level::Trace => tracing::trace!(target: PROBE, "{message}"),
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
        let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        let id = captured.spans_by_id.len() as u64 + 1;
        captured.spans_by_id.insert(
            id,
            SpanRecord {
                name: attributes.metadata().name(),
                fields: fields.0,
            },
        );
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, id: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(span) = captured.spans_by_id.get_mut(&id.into_u64()) {
            span.fields.push_str(&fields.0);
        }
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let target = event.metadata().target();
        if !target.starts_with("yard_http") && target != PROBE {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let span = current_span_label();
        CAPTURED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .trace_events
            .push(LogEntry {
                span,
                level: event.metadata().level().to_string(),
                message: fields.0,
            });
    }

    fn enter(&self, id: &tracing::span::Id) {
        ENTERED.with(|stack| stack.borrow_mut().push(id.into_u64()));
    }

    fn exit(&self, _: &tracing::span::Id) {
        ENTERED.with(|stack| stack.borrow_mut().pop());
    }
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
    log::set_logger(&Diagnostics).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    tracing::subscriber::set_global_default(Trace).unwrap();

    let server = StallServer::start();
    let client = HttpClient::new("IdleLogTest/1.0", &NetworkSettings::default()).unwrap();
    let url = format!("http://{}/{SECRET_PATH}?{SECRET_QUERY}", server.addr);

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

    let captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    let diag_warns: Vec<_> = captured
        .diagnostics
        .iter()
        .filter(|e| e.level == "WARN")
        .collect();
    let diag_errors: Vec<_> = captured
        .diagnostics
        .iter()
        .filter(|e| e.level == "ERROR")
        .collect();
    let trace_warns: Vec<_> = captured
        .trace_events
        .iter()
        .filter(|e| e.level == "WARN")
        .collect();
    let trace_errors: Vec<_> = captured
        .trace_events
        .iter()
        .filter(|e| e.level == "ERROR")
        .collect();

    assert_eq!(
        diag_warns.len(),
        1,
        "expected exactly one diagnostic WARN: {diag_warns:#?}"
    );
    assert_eq!(
        trace_warns.len(),
        1,
        "expected exactly one trace WARN: {trace_warns:#?}"
    );
    assert!(
        diag_errors.is_empty(),
        "unexpected diagnostic ERROR: {diag_errors:#?}"
    );
    assert!(
        trace_errors.is_empty(),
        "unexpected trace ERROR: {trace_errors:#?}"
    );
    assert!(
        diag_warns[0]
            .span
            .as_deref()
            .is_some_and(|span| span.starts_with("http-request")),
        "idle timeout WARN must be logged inside the request's http-request span: {:?}",
        diag_warns[0]
    );
    assert_no_leak("diagnostic WARN", &diag_warns[0].message, server.addr);
    assert_no_leak("trace WARN", &trace_warns[0].message, server.addr);
}
