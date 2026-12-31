//! Logging contract tests for `c6-stream-reconnect` route fallback:
//! - A route given up for the next one logs one `WARN` with a fixed text inside
//!   `sse-connect` (for SSE) or `websocket-connection` (for WebSocket), with no
//!   host, IP address, port, or URL.
//! - The failure of the whole attempt is logged once, as today.
//!
//! Installs a process-wide `log` logger and `tracing` subscriber so worker threads
//! are captured; alone in its binary.

#![cfg(feature = "test-support")]

#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;
#[path = "support/websocket_tls.rs"]
#[allow(dead_code)]
mod tls_support;

use std::{
    cell::RefCell,
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use support::{ConnectProxy, block_on, write_http_response};
use tls_support::TlsWsServer;
use yard_http::{
    EventStreamError, EventStreamOptions, HttpClient, NetworkSettings, WebSocketError,
    WebSocketOptions, http_client::Url,
};

const BRIDGED_LOG_TARGET: &str = "yard_http_route_log_bridged";
const SECRET_PATH: &str = "secret-route-log-path-71";
const SECRET_QUERY: &str = "token=secret-route-log-query-72";

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    name: &'static str,
}

#[derive(Clone, Debug)]
struct EventRecord {
    span_id: Option<u64>,
    level: tracing::Level,
    message: String,
    fields: String,
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    level: log::Level,
    message: String,
}

#[derive(Default)]
struct Captured {
    next_id: u64,
    spans_by_id: BTreeMap<u64, SpanRecord>,
    events: Vec<EventRecord>,
    diagnostics: Vec<DiagnosticRecord>,
}

static CAPTURED: Mutex<Captured> = Mutex::new(Captured {
    next_id: 1,
    spans_by_id: BTreeMap::new(),
    events: Vec::new(),
    diagnostics: Vec::new(),
});

thread_local! {
    static SPAN_STACK: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

fn current_span_id() -> Option<u64> {
    SPAN_STACK.with(|stack| stack.borrow().last().copied())
}

#[derive(Default)]
struct FieldVisitor {
    message: String,
    fields: String,
}

impl tracing::field::Visit for FieldVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let rendered = format!("{value:?}");
        if field.name() == "message" {
            self.message = rendered.trim_matches('"').to_owned();
        }
        self.fields
            .push_str(&format!(" {}={rendered}", field.name()));
    }
}

struct TestLogger;

impl log::Log for TestLogger {
    fn enabled(&self, _metadata: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        if !record.target().starts_with("yard_http") {
            return;
        }
        let message = record.args().to_string();
        CAPTURED.lock().unwrap().diagnostics.push(DiagnosticRecord {
            level: record.level(),
            message: message.clone(),
        });
        match record.level() {
            log::Level::Error => tracing::error!(target: BRIDGED_LOG_TARGET, "{message}"),
            log::Level::Warn => tracing::warn!(target: BRIDGED_LOG_TARGET, "{message}"),
            log::Level::Info => tracing::info!(target: BRIDGED_LOG_TARGET, "{message}"),
            log::Level::Debug => tracing::debug!(target: BRIDGED_LOG_TARGET, "{message}"),
            log::Level::Trace => tracing::trace!(target: BRIDGED_LOG_TARGET, "{message}"),
        }
    }

    fn flush(&self) {}
}

struct TestSubscriber;

impl tracing::Subscriber for TestSubscriber {
    fn enabled(&self, _metadata: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut cap = CAPTURED.lock().unwrap();
        let id = cap.next_id;
        cap.next_id += 1;
        cap.spans_by_id.insert(
            id,
            SpanRecord {
                id,
                name: attributes.metadata().name(),
            },
        );
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, _id: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _id: &tracing::span::Id, _follows: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let target = event.metadata().target();
        if !target.starts_with("yard_http") && target != BRIDGED_LOG_TARGET {
            return;
        }
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);
        CAPTURED.lock().unwrap().events.push(EventRecord {
            span_id: current_span_id(),
            level: *event.metadata().level(),
            message: visitor.message,
            fields: visitor.fields,
        });
    }

    fn enter(&self, id: &tracing::span::Id) {
        SPAN_STACK.with(|stack| stack.borrow_mut().push(id.into_u64()));
    }

    fn exit(&self, _id: &tracing::span::Id) {
        SPAN_STACK.with(|stack| {
            let _ = stack.borrow_mut().pop();
        });
    }
}

fn take_captured() -> (Vec<SpanRecord>, Vec<EventRecord>, Vec<DiagnosticRecord>) {
    let mut cap = CAPTURED.lock().unwrap();
    let spans = cap.spans_by_id.values().cloned().collect();
    let events = std::mem::take(&mut cap.events);
    let diagnostics = std::mem::take(&mut cap.diagnostics);
    (spans, events, diagnostics)
}

fn client_with_routes(routes: Vec<String>) -> HttpClient {
    let resolver = Arc::new(move |_url: &Url| Ok(routes.clone()));
    HttpClient::new("StreamRouteLogTest/1.0", &NetworkSettings::default())
        .unwrap()
        .with_proxy_resolver_for_test(resolver)
}

fn assert_no_private_route_text(
    events: &[EventRecord],
    diagnostics: &[DiagnosticRecord],
    forbidden: &[String],
    context: &str,
) {
    for event in events {
        if event.level == tracing::Level::WARN || event.level == tracing::Level::ERROR {
            let combined = format!("{} {}", event.message, event.fields);
            for secret in forbidden {
                assert!(
                    !combined.contains(secret.as_str()),
                    "{context}: WARN/ERROR event leaked {secret:?}: {event:?}"
                );
            }
        }
    }
    for diag in diagnostics {
        if diag.level == log::Level::Warn || diag.level == log::Level::Error {
            for secret in forbidden {
                assert!(
                    !diag.message.contains(secret.as_str()),
                    "{context}: diagnostic WARN/ERROR leaked {secret:?}: {diag:?}"
                );
            }
        }
    }
}

fn assert_route_fallback_logged(
    spans: &[SpanRecord],
    events: &[EventRecord],
    diagnostics: &[DiagnosticRecord],
    expected_span: &str,
    expected_attempt_warn: &str,
    forbidden: &[String],
    context: &str,
) {
    assert_no_private_route_text(events, diagnostics, forbidden, context);

    assert!(
        !diagnostics.iter().any(|d| d.level == log::Level::Error),
        "{context}: unexpected diagnostic ERROR: {diagnostics:#?}"
    );
    assert!(
        !events.iter().any(|e| e.level == tracing::Level::ERROR),
        "{context}: unexpected trace ERROR: {events:#?}"
    );

    let span_ids: Vec<u64> = spans
        .iter()
        .filter(|s| s.name == expected_span)
        .map(|s| s.id)
        .collect();
    assert!(
        !span_ids.is_empty(),
        "{context}: expected span {expected_span:?}, saw {spans:#?}"
    );

    // One diagnostic WARN for the whole attempt's failure, as today.
    let attempt_diags: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.level == log::Level::Warn && d.message == expected_attempt_warn)
        .collect();
    assert_eq!(
        attempt_diags.len(),
        1,
        "{context}: expected exactly one whole-attempt WARN ({expected_attempt_warn:?}), got {diagnostics:#?}"
    );

    // One WARN inside the expected span for the route that was given up.
    let route_warns: Vec<_> = events
        .iter()
        .filter(|e| {
            e.level == tracing::Level::WARN
                && e.span_id.is_some_and(|id| span_ids.contains(&id))
                && e.message != expected_attempt_warn
        })
        .collect();
    assert_eq!(
        route_warns.len(),
        1,
        "{context}: expected exactly one route-given-up WARN inside {expected_span:?}, got events={events:#?}"
    );
}

#[test]
fn route_fallback_logs_one_sanitized_warn_inside_connect_span_and_one_attempt_failure() {
    log::set_logger(&TestLogger).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    tracing::subscriber::set_global_default(TestSubscriber).unwrap();

    let origin = TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], |_req, stream| {
        write_http_response(
            stream,
            "200 OK",
            &[("Content-Type", "text/event-stream")],
            b"",
        );
    });
    let proxy1 = ConnectProxy::start_refusing("407 Proxy Authentication Required");
    let proxy2 = ConnectProxy::start_refusing("502 Bad Gateway");
    let forbidden = vec![
        "127.0.0.1".to_owned(),
        proxy1.addr.port().to_string(),
        proxy2.addr.port().to_string(),
        origin.addr.port().to_string(),
        "http://".to_owned(),
        "https://".to_owned(),
        "wss://".to_owned(),
        SECRET_PATH.to_owned(),
        SECRET_QUERY.to_owned(),
    ];

    // 1. SSE two-route walk: both fail -> 1 route WARN inside `sse-connect`, 1 attempt WARN.
    {
        let client = client_with_routes(vec![
            format!("http://{}", proxy1.addr),
            format!("http://{}", proxy2.addr),
        ]);
        let url = format!("https://{}/{}?{}", origin.addr, SECRET_PATH, SECRET_QUERY);
        let err = block_on(client.open_event_stream(EventStreamOptions::new(url)))
            .expect_err("both failing proxies must fail SSE open");
        assert_eq!(err, EventStreamError::Proxy);
        let (spans, events, diagnostics) = take_captured();
        assert_route_fallback_logged(
            &spans,
            &events,
            &diagnostics,
            "sse-connect",
            "SSE proxy connection failed",
            &forbidden,
            "sse-two-routes-fail",
        );
    }

    // 2. WebSocket two-route walk: both fail -> 1 route WARN inside `websocket-connection`,
    //    1 attempt WARN.
    {
        let client = client_with_routes(vec![
            format!("http://{}", proxy1.addr),
            format!("http://{}", proxy2.addr),
        ]);
        let url = format!("wss://{}/{}?{}", origin.addr, SECRET_PATH, SECRET_QUERY);
        let err = block_on(client.upgrade_websocket(
            WebSocketOptions::new(url).with_open_timeout_for_test(Duration::from_secs(5)),
        ))
        .err()
        .expect("both failing proxies must fail WebSocket open");
        assert_eq!(err, WebSocketError::Proxy);
        let (spans, events, diagnostics) = take_captured();
        assert_route_fallback_logged(
            &spans,
            &events,
            &diagnostics,
            "websocket-connection",
            "WebSocket proxy route failed",
            &forbidden,
            "ws-two-routes-fail",
        );
    }

    // 3. SSE route 1 fails (407), route 2 reaches untrusted TLS origin -> 1 route WARN inside
    //    `sse-connect`, 1 TLS attempt WARN.
    {
        let tunnel = ConnectProxy::start_tunnel();
        let mut forbidden_tls = forbidden.clone();
        forbidden_tls.push(tunnel.addr.port().to_string());
        let client = client_with_routes(vec![
            format!("http://{}", proxy1.addr),
            format!("http://{}", tunnel.addr),
        ]);
        let url = format!("https://{}/{}?{}", origin.addr, SECRET_PATH, SECRET_QUERY);
        let err = block_on(client.open_event_stream(EventStreamOptions::new(url)))
            .expect_err("untrusted TLS on route 2 must fail");
        assert_eq!(err, EventStreamError::Tls);
        let (spans, events, diagnostics) = take_captured();
        assert_route_fallback_logged(
            &spans,
            &events,
            &diagnostics,
            "sse-connect",
            "SSE TLS connection failed",
            &forbidden_tls,
            "sse-route1-fail-route2-tls",
        );
    }
}
