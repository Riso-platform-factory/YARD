#![cfg(feature = "dev")]

//! Integration and template tests for `examples/websocket_tour` (`websocket` #69 part D):
//! - unset `WEBSOCKET_TOUR` does nothing and logs no warning;
//! - unknown `WEBSOCKET_TOUR` logs a `WARN` and draws nothing;
//! - each case (`echo`, `events`, `post`, `limits`, `disconnect`) draws one card titled `"WebSocket"` on
//!   the tour card template with the controls from the tour README;
//! - pressing the controls exercises the tour's own loopback server without reaching any other
//!   address and without using a configured proxy;
//! - each case produces the outcomes and log results stated in the README with zero `ERROR`s and
//!   without leaking message text, event data, event id, event name, or URL path into any log line.
//!
//! Assumed seams for `examples/websocket_tour` (wired in `app/yard/src/dev/review.rs` as
//! `"websocket_tour"`):
//! - Card prefix: `websocket-tour` (`websocket-tour-card`, `websocket-tour-title`,
//!   `websocket-tour-group-<n>`, `websocket-tour-group-<n>-heading`,
//!   `websocket-tour-group-<n>-status`), title `"WebSocket"`.
//! - Control selectors and README labels:
//!   - `echo`: `websocket-tour-connect` ("Connect"), `websocket-tour-send-text` ("Send text"),
//!     `websocket-tour-send-binary` ("Send binary"), `websocket-tour-close` ("Close").
//!   - `events`: `websocket-tour-subscribe` ("Subscribe").
//!   - `post`: `websocket-tour-ask` ("Ask").
//!   - `limits`: `websocket-tour-oversized-frame` ("Send an oversized frame"),
//!     `websocket-tour-oversized-line` ("Send an oversized line").
//!   - `disconnect`: `websocket-tour-connect-both` ("Connect both"),
//!     `websocket-tour-stop-server` ("Stop the server"),
//!     `websocket-tour-close-card` ("Close the card").
//! - Uses `LoopbackCapability` on an OS-assigned loopback port active only while the card is
//!   shown. In `disconnect`, SSE uses a short initial `retry:` (e.g. 250-500 ms) and a bounded
//!   retry cap >= 3 so growing delays are observable before "Close the card" cancels the wait.

#[path = "tour_cards_support/capture.rs"]
mod capture;
#[path = "../../../crates/yard_shell/tests/support/retry_time.rs"]
mod retry_time;
mod tour_cards_support;

use gpui::{AnyWindowHandle, Bounds, FocusHandle, Pixels, TestAppContext, VisualTestContext};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future as _,
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    task::{Context, Poll, Waker},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tour_cards_support::{
    BootedTour, RenderTrace, TourSpec, contains_rect, focused_border_quads_in, lock_tests,
    no_menus, verify_tour_card_template_with_env,
    window_bars_support::{TextRecorder, bounds, click, draw, resize},
};
use yard_shell::{Extension, yard_http::EventStreamOptions};
use yard_test::{TestApp, press_key};
use yard_ui::{A11yPreferences, set_system_a11y_preferences_for_test};

const ENV: &str = "WEBSOCKET_TOUR";
const PREFIX: &str = "websocket-tour";
const TITLE: &str = "WebSocket";

const CONNECT: (&str, &str) = ("websocket-tour-connect", "Connect");
const SEND_TEXT: (&str, &str) = ("websocket-tour-send-text", "Send text");
const SEND_BINARY: (&str, &str) = ("websocket-tour-send-binary", "Send binary");
const CLOSE: (&str, &str) = ("websocket-tour-close", "Close");
const SUBSCRIBE: (&str, &str) = ("websocket-tour-subscribe", "Subscribe");
const ASK: (&str, &str) = ("websocket-tour-ask", "Ask");
const OVERSIZED_FRAME: (&str, &str) = ("websocket-tour-oversized-frame", "Send an oversized frame");
const OVERSIZED_LINE: (&str, &str) = ("websocket-tour-oversized-line", "Send an oversized line");
const CONNECT_BOTH: (&str, &str) = ("websocket-tour-connect-both", "Connect both");
const STOP_SERVER: (&str, &str) = ("websocket-tour-stop-server", "Stop the server");
const CLOSE_CARD: (&str, &str) = ("websocket-tour-close-card", "Close the card");

const ALL_CONTROLS: [(&str, &str); 11] = [
    CONNECT,
    SEND_TEXT,
    SEND_BINARY,
    CLOSE,
    SUBSCRIBE,
    ASK,
    OVERSIZED_FRAME,
    OVERSIZED_LINE,
    CONNECT_BOTH,
    STOP_SERVER,
    CLOSE_CARD,
];

const PROXY_USER: &str = "secret-tour-proxy-user";
const PROXY_PASS: &str = "secret-tour-proxy-pass";

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    parent_id: Option<u64>,
    name: String,
    target: String,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    span_id: Option<u64>,
    level: tracing::Level,
    target: String,
    message: String,
    fields: BTreeMap<String, String>,
    bridged: bool,
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    level: log::Level,
    target: String,
    message: String,
}

// Match the production yard_log filter when inspecting records from `yard_log_capture`.
fn is_http_stack(target: &str) -> bool {
    matches!(
        target.split("::").next().unwrap_or_default(),
        "reqwest"
            | "zed_reqwest"
            | "hyper"
            | "hyper_util"
            | "hyper_rustls"
            | "h2"
            | "rustls"
            | "tungstenite"
            | "tokio_tungstenite"
    )
}

fn is_tls_verifier(target: &str) -> bool {
    matches!(
        target.split("::").next().unwrap_or_default(),
        "rustls_platform_verifier" | "rustls_native_certs"
    )
}

fn http_stack_message(error: bool) -> &'static str {
    if error {
        "HTTP stack error"
    } else {
        "HTTP stack warning"
    }
}

struct CaptureSnapshot {
    spans: Vec<SpanRecord>,
    closed: BTreeSet<u64>,
    events: Vec<EventRecord>,
    diags: Vec<DiagnosticRecord>,
    all_lines: Vec<String>,
}

fn snapshot_capture(trace: &yard_test::Trace) -> CaptureSnapshot {
    let mut spans = Vec::new();
    let mut closed = BTreeSet::new();
    let mut events_with_order: Vec<(u64, EventRecord)> = Vec::new();
    let mut diags_with_order: Vec<(u64, DiagnosticRecord)> = Vec::new();
    let mut all_lines = Vec::new();

    for group in trace.groups() {
        let target = group.target;
        let level = group.level;
        let http_stack = is_http_stack(&target);
        if is_tls_verifier(&target) || (http_stack && level > tracing::Level::WARN) {
            continue;
        }
        let (name, fields) = if http_stack {
            (
                http_stack_message(level == tracing::Level::ERROR).to_owned(),
                BTreeMap::new(),
            )
        } else {
            let fields: BTreeMap<String, String> = group
                .fields
                .into_iter()
                .map(|(k, v)| (k, capture::strip_quotes(v)))
                .collect();
            (group.name, fields)
        };
        all_lines.push(format!("SPAN {target} {name} {fields:?}"));
        if group.closed {
            closed.insert(group.id);
        }
        spans.push(SpanRecord {
            id: group.id,
            parent_id: group.parent,
            name,
            target,
            fields,
        });
    }

    for line in trace.lines() {
        let target = line.target;
        let level = line.level;
        if is_tls_verifier(&target) {
            continue;
        }
        let http_stack = is_http_stack(&target);
        if http_stack && level > tracing::Level::WARN {
            continue;
        }
        if http_stack {
            let error = level == tracing::Level::ERROR;
            let fixed = http_stack_message(error).to_owned();
            let diag_level = if error {
                log::Level::Error
            } else {
                log::Level::Warn
            };
            all_lines.push(format!("LOG {diag_level:?} {target} {fixed}"));
            all_lines.push(format!("EVENT {level:?} {target} {fixed} {{}}"));
            diags_with_order.push((
                line.order,
                DiagnosticRecord {
                    level: diag_level,
                    target: target.clone(),
                    message: fixed.clone(),
                },
            ));
            events_with_order.push((
                line.order,
                EventRecord {
                    span_id: line.group,
                    level,
                    target,
                    message: fixed,
                    fields: BTreeMap::new(),
                    bridged: false,
                },
            ));
        } else {
            let fields: BTreeMap<String, String> = line
                .fields
                .into_iter()
                .map(|(k, v)| (k, capture::strip_quotes(v)))
                .collect();
            let message = capture::strip_quotes(line.message);
            all_lines.push(format!("EVENT {level:?} {target} {message} {fields:?}"));
            events_with_order.push((
                line.order,
                EventRecord {
                    span_id: line.group,
                    level,
                    target,
                    message,
                    fields,
                    bridged: false,
                },
            ));
        }
    }

    for record in trace.records() {
        let target = record.target;
        if is_tls_verifier(&target) || (record.level > log::Level::Warn && is_http_stack(&target)) {
            continue;
        }
        let message = if is_http_stack(&target) {
            http_stack_message(record.level == log::Level::Error).to_owned()
        } else {
            record.message
        };
        let trace_level = capture::map_log_level(record.level);
        all_lines.push(format!("LOG {:?} {target} {message}", record.level));
        all_lines.push(format!("EVENT {trace_level:?} {target} {message} {{}}"));
        diags_with_order.push((
            record.order,
            DiagnosticRecord {
                level: record.level,
                target: target.clone(),
                message: message.clone(),
            },
        ));
        events_with_order.push((
            record.order,
            EventRecord {
                span_id: record.group,
                level: trace_level,
                target,
                message,
                fields: BTreeMap::new(),
                bridged: true,
            },
        ));
    }

    events_with_order.sort_by_key(|(order, _)| *order);
    diags_with_order.sort_by_key(|(order, _)| *order);
    CaptureSnapshot {
        spans,
        closed,
        events: events_with_order.into_iter().map(|(_, e)| e).collect(),
        diags: diags_with_order.into_iter().map(|(_, d)| d).collect(),
        all_lines,
    }
}

/// Counting loopback proxy configured in `settings.json`; the tour must never connect to it.
struct PoisonProxy {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    hits: Arc<AtomicUsize>,
    handle: Option<JoinHandle<()>>,
}

impl PoisonProxy {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let hits = Arc::new(AtomicUsize::new(0));
        let stop_thread = Arc::clone(&stop);
        let hits_thread = Arc::clone(&hits);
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
                hits_thread.fetch_add(1, Ordering::SeqCst);
                let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(
                    b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
                let _ = stream.flush();
            }
        });
        Self {
            addr,
            stop,
            hits,
            handle: Some(handle),
        }
    }

    fn url(&self) -> String {
        format!("http://{PROXY_USER}:{PROXY_PASS}@{}", self.addr)
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

impl Drop for PoisonProxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn spec() -> TourSpec {
    static EXTENSIONS: OnceLock<Vec<(&str, yard_app::Init)>> = OnceLock::new();
    let extensions = EXTENSIONS.get_or_init(|| {
        let registered: Vec<_> = yard::dev::extensions()
            .into_iter()
            .filter(|(name, _)| matches!(*name, "http_streams" | "websocket_tour"))
            .collect();
        let names: Vec<_> = registered.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            ["websocket_tour"],
            "the review entry point registers the tour and startup installs streams"
        );
        registered
    });
    TourSpec::simple("websocket_tour", PREFIX, ENV, "echo", extensions)
        .with_expected_titles(&[TITLE])
}

fn clear_case() {
    // SAFETY: every test in this binary holds the tour lock.
    unsafe { std::env::remove_var(ENV) };
}

struct LiveTour {
    cx: TestAppContext,
    app: TestApp,
    text: Arc<TextRecorder>,
}

impl LiveTour {
    fn open_with_proxy(case: &str, proxy_url: &str) -> Self {
        clear_case();
        // SAFETY: every test in this binary holds the tour lock.
        unsafe { std::env::set_var(ENV, case) };
        let extensions = spec().extensions;
        let text = Arc::new(TextRecorder::default());
        let mut cx = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            text.clone(),
        );
        cx.executor().allow_parking();
        cx.update(|cx| {
            set_system_a11y_preferences_for_test(
                cx,
                A11yPreferences {
                    high_contrast: None,
                    reduce_motion: None,
                    text_scale: Some(1.0),
                },
            );
        });
        let mut builder = TestApp::builder()
            .application(yard::startup::application())
            .menus(no_menus)
            .settings(json!({
                "theme": {
                    "ui_font_size": 16.0,
                    "ui_density": "default",
                    "mode": "dark"
                },
                "accessibility": {
                    "scale_text": false
                },
                "network": {
                    "proxy": proxy_url
                }
            }));
        for (ext_name, init) in tour_cards_support::instrument_extensions(extensions) {
            builder = builder.extension(ext_name, init);
        }
        let app = builder.boot(&mut cx);
        tour_cards_support::open_requested_tour_pages(app.window().into(), &mut cx);
        clear_case();
        let window: AnyWindowHandle = app.window().into();
        resize(window, &mut cx, 1400., 1200.);
        VisualTestContext::from_window(window, &cx).update(|window, _| window.activate_window());
        draw(window, &mut cx);
        Self { cx, app, text }
    }

    fn visual(&self) -> VisualTestContext {
        self.app.visual(&self.cx)
    }

    fn redraw(&mut self) {
        let window: AnyWindowHandle = self.app.window().into();
        if self.cx.windows().contains(&window) {
            draw(window, &mut self.cx);
        }
    }

    fn shaped_lines(&mut self) -> Vec<String> {
        self.text.lines.lock().unwrap().clear();
        self.text.sized.lock().unwrap().clear();
        self.cx
            .read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
        self.redraw();
        self.text.lines.lock().unwrap().clone()
    }

    fn press(&mut self, selector: &'static str) {
        click(&mut self.visual(), selector);
        self.cx.run_until_parked();
        self.redraw();
    }

    fn wait_until(
        &mut self,
        timeout: Duration,
        label: &str,
        mut done: impl FnMut(&mut Self) -> bool,
    ) {
        let deadline = Instant::now() + timeout;
        loop {
            self.cx.run_until_parked();
            self.redraw();
            if done(self) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {label}");
            thread::sleep(Duration::from_millis(15));
        }
    }

    fn shutdown(self) {
        self.cx.quit();
        self.cx.run_until_parked();
    }
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "::1" | "[::1]")
}

fn assert_loopback_only_and_no_errors(trace: &yard_test::Trace, proxy: &PoisonProxy) {
    assert_eq!(
        proxy.hits(),
        0,
        "tour must connect directly via its loopback capability and never touch the configured proxy"
    );
    let snap = snapshot_capture(trace);
    let (spans, events, diags, all_lines) = (snap.spans, snap.events, snap.diags, snap.all_lines);
    for span in &spans {
        if matches!(span.name.as_str(), "websocket-connection" | "http-request") {
            let host = span
                .fields
                .get("host")
                .map(String::as_str)
                .unwrap_or_default();
            assert!(
                is_loopback_host(host),
                "tour reached non-loopback host {host:?} in span {span:?}"
            );
            assert!(
                !host.contains('/') && !host.contains('?'),
                "host field must not carry a URL path or query: {span:?}"
            );
        } else if span.name == "sse-stream"
            && let Some(host) = span.fields.get("host").filter(|h| !h.is_empty())
        {
            assert!(
                is_loopback_host(host),
                "tour reached non-loopback host {host:?} in span {span:?}"
            );
            assert!(
                !host.contains('/') && !host.contains('?'),
                "host field must not carry a URL path or query: {span:?}"
            );
        }
    }
    let log_errors: Vec<_> = diags
        .iter()
        .filter(|d| d.level == log::Level::Error)
        .collect();
    assert!(
        log_errors.is_empty(),
        "unexpected log errors: {log_errors:#?}"
    );
    let trace_errors: Vec<_> = events
        .iter()
        .filter(|e| e.level == tracing::Level::ERROR)
        .collect();
    assert!(
        trace_errors.is_empty(),
        "unexpected trace errors: {trace_errors:#?}"
    );
    for line in &all_lines {
        assert!(
            !line.contains(PROXY_USER) && !line.contains(PROXY_PASS),
            "proxy credentials leaked into logs: {line}"
        );
    }
}

fn assert_no_url_path_in_http_logs(trace: &yard_test::Trace) {
    let snap = snapshot_capture(trace);
    let (spans, events, diags) = (snap.spans, snap.events, snap.diags);
    for span in &spans {
        if span.target.starts_with("yard_http") || span.target.starts_with("websocket_tour") {
            for (key, value) in &span.fields {
                let scrubbed_proxy = span.name == "http-configure"
                    && key == "proxy"
                    && yard_shell::yard_http::http_client::Url::parse(value).is_ok_and(|url| {
                        url.host_str().zip(url.port_or_known_default()).is_some_and(
                            |(host, port)| *value == format!("{}://{host}:{port}", url.scheme()),
                        )
                    });
                assert!(
                    scrubbed_proxy || (!value.contains("://") && !value.contains('/')),
                    "URL path leaked in span {} field {key}={value:?}",
                    span.name
                );
            }
        }
    }
    for event in &events {
        if event.target.starts_with("yard_http") || event.target.starts_with("websocket_tour") {
            assert!(
                !event.message.contains("://") && !event.message.contains('/'),
                "URL path leaked in event message: {event:?}"
            );
            for (key, value) in &event.fields {
                assert!(
                    !value.contains("://") && !value.contains('/'),
                    "URL path leaked in event field {key}={value:?}: {event:?}"
                );
            }
        }
    }
    for diag in &diags {
        if diag.target.starts_with("yard_http") || diag.target.starts_with("websocket_tour") {
            assert!(
                !diag.message.contains("://") && !diag.message.contains('/'),
                "URL path leaked in diagnostic log: {diag:?}"
            );
        }
    }
}

fn assert_no_card_payload_in_logs(trace: &yard_test::Trace, payload_lines: &[String]) {
    let all_lines = snapshot_capture(trace).all_lines;
    for payload in payload_lines {
        let trimmed = payload.trim();
        if trimmed.len() < 4 {
            continue;
        }
        for line in &all_lines {
            assert!(
                !line.contains(trimmed),
                "card payload text {trimmed:?} appeared in log/trace line: {line}"
            );
        }
    }
}

#[test]
fn unset_draws_nothing_unknown_draws_one_refusal_card_and_warns() {
    let _lock = lock_tests();
    clear_case();

    let baseline = BootedTour::open_custom(&[], None, &[], 16., 1400., 1200.).shaped_lines();
    let spec = spec();

    for case in [None, Some("not-a-websocket-case")] {
        clear_case();
        yard_test::capture_logs_on_all_threads(|trace| {
            let mut tour = BootedTour::open_with_env(spec, case, 16., 1400., 1200.);
            let render = RenderTrace::default();
            tour.redraw_capturing_in(trace, &render);
            assert_eq!(render.snapshot().cards, usize::from(case.is_some()));
            assert!(tour.visual().debug_bounds(spec.card_selector()).is_none());
            tour_cards_support::assert_refused_page(
                &mut tour,
                &baseline,
                "websocket_tour",
                case.is_some(),
            );

            let snap = snapshot_capture(trace);
            let (spans, events, diags) = (snap.spans, snap.events, snap.diags);
            assert!(
                spans
                    .iter()
                    .all(|span| span.name != "websocket-connection" && span.name != "sse-stream"),
                "inert tour case {case:?} must open no stream"
            );
            let warned = diags.iter().any(|record| {
                record.level == log::Level::Warn
                    && (record.target.starts_with("websocket_tour") || record.message.contains(ENV))
            }) || events.iter().any(|event| {
                event.level == tracing::Level::WARN
                    && (event.target.starts_with("websocket_tour")
                        || event.fields.values().any(|value| value == ENV))
            });
            assert_eq!(
                warned,
                case.is_some(),
                "only the unknown case should emit a WARN for {ENV}"
            );
            assert!(diags.iter().all(|d| d.level != log::Level::Error));
            assert!(events.iter().all(|e| e.level != tracing::Level::ERROR));

            tour.cx.quit();
            tour.cx.run_until_parked();
        });
    }
}

#[test]
fn each_case_draws_one_template_card_with_its_controls() {
    let _lock = lock_tests();
    clear_case();

    for (case, controls, control_selectors) in [
        (
            "echo",
            &[CONNECT, SEND_TEXT, SEND_BINARY, CLOSE][..],
            &[CONNECT.0, SEND_TEXT.0, SEND_BINARY.0, CLOSE.0][..],
        ),
        ("events", &[SUBSCRIBE][..], &[SUBSCRIBE.0][..]),
        ("post", &[ASK][..], &[ASK.0][..]),
        (
            "limits",
            &[OVERSIZED_FRAME, OVERSIZED_LINE][..],
            &[OVERSIZED_FRAME.0, OVERSIZED_LINE.0][..],
        ),
        (
            "disconnect",
            &[CONNECT_BOTH, STOP_SERVER, CLOSE_CARD][..],
            &[CONNECT_BOTH.0, STOP_SERVER.0, CLOSE_CARD.0][..],
        ),
    ] {
        let mut spec = spec().with_control_selectors(control_selectors);
        spec.expects_neighbour_pair = controls.len() > 1;
        verify_tour_card_template_with_env(spec, case);

        yard_test::capture_logs_on_all_threads(|trace| {
            let mut tour = BootedTour::open_with_env(spec, Some(case), 16., 1400., 1200.);
            let render = RenderTrace::default();
            tour.redraw_capturing_in(trace, &render);
            assert_eq!(render.snapshot().cards, 1, "{case}");
            let lines = tour.shaped_lines();
            assert_eq!(
                lines.iter().filter(|line| line.as_str() == TITLE).count(),
                2,
                "{case}: expected one {TITLE:?} headline"
            );
            let mut visual = tour.visual();
            let card = bounds(&mut visual, spec.card_selector());
            for &(selector, label) in controls {
                assert!(
                    contains_rect(card, bounds(&mut visual, selector)),
                    "{case}: {selector} must sit inside card"
                );
                assert!(
                    lines.iter().any(|line| line == label),
                    "{case}: missing control label {label:?} in {lines:?}"
                );
            }
            for (selector, label) in ALL_CONTROLS {
                if !controls.contains(&(selector, label)) {
                    assert!(
                        visual.debug_bounds(selector).is_none(),
                        "{case}: unexpected control {label:?} ({selector})"
                    );
                }
            }
            let spans = snapshot_capture(trace).spans;
            assert!(
                spans
                    .iter()
                    .all(|span| span.name != "websocket-connection" && span.name != "sse-stream"),
                "{case} must wait for a button press before opening connections"
            );
            tour.cx.quit();
            tour.cx.run_until_parked();
        });
    }
}

#[test]
fn echo_case_connects_echoes_text_and_binary_and_closes_cleanly() {
    let _lock = lock_tests();
    yard_test::capture_logs_on_all_threads(|trace| {
        let proxy = PoisonProxy::start();
        let mut tour = LiveTour::open_with_proxy("echo", &proxy.url());

        // 1. Connect
        tour.press(CONNECT.0);
        tour.wait_until(Duration::from_secs(10), "echo connected", |tour| {
            let lines = tour.shaped_lines();
            let spans = snapshot_capture(trace).spans;
            lines
                .iter()
                .any(|line| line.to_ascii_lowercase().contains("connected"))
                && spans.iter().any(|span| span.name == "websocket-connection")
        });
        let lines_after_connect = tour.shaped_lines();

        // 2. Send text
        tour.press(SEND_TEXT.0);
        tour.wait_until(Duration::from_secs(10), "echo text reply", |tour| {
            let events = snapshot_capture(trace).events;
            let recv_text = events.iter().any(|e| {
                e.level == tracing::Level::TRACE
                    && e.fields.get("direction").map(String::as_str) == Some("recv")
                    && e.fields.get("kind").map(String::as_str) == Some("text")
            });
            let lines = tour.shaped_lines();
            recv_text && lines != lines_after_connect
        });
        let lines_after_text = tour.shaped_lines();
        let text_reply_lines: Vec<String> = lines_after_text
            .iter()
            .filter(|line| !lines_after_connect.contains(line))
            .cloned()
            .collect();
        assert!(
            !text_reply_lines.is_empty(),
            "card must display the echoed text reply"
        );

        // 3. Send binary
        tour.press(SEND_BINARY.0);
        tour.wait_until(Duration::from_secs(10), "echo binary reply", |tour| {
            let events = snapshot_capture(trace).events;
            let recv_binary = events.iter().any(|e| {
                e.level == tracing::Level::TRACE
                    && e.fields.get("direction").map(String::as_str) == Some("recv")
                    && e.fields.get("kind").map(String::as_str) == Some("binary")
            });
            let lines = tour.shaped_lines();
            recv_binary
                && lines.iter().any(|line| {
                    let lower = line.to_ascii_lowercase();
                    (lower.contains("byte") || lower.contains("binary"))
                        && line.chars().any(|ch| ch.is_ascii_digit())
                })
        });

        // 4. Close with code 1000
        tour.press(CLOSE.0);
        tour.wait_until(Duration::from_secs(10), "echo closed 1000", |tour| {
            let snap = snapshot_capture(trace);
            let (spans, closed) = (snap.spans, snap.closed);
            let ws_closed = spans
                .iter()
                .any(|span| span.name == "websocket-connection" && closed.contains(&span.id));
            let lines = tour.shaped_lines();
            ws_closed
                && lines.iter().any(|line| {
                    let lower = line.to_ascii_lowercase();
                    lower.contains("closed") && line.contains("1000")
                })
        });

        let snap = snapshot_capture(trace);
        let (spans, closed, events) = (snap.spans, snap.closed, snap.events);
        let ws_spans: Vec<_> = spans
            .iter()
            .filter(|span| span.name == "websocket-connection")
            .collect();
        assert_eq!(
            ws_spans.len(),
            1,
            "expected one websocket-connection span: {ws_spans:#?}"
        );
        let ws_span = ws_spans[0];
        assert!(closed.contains(&ws_span.id));
        assert!(
            ws_span
                .fields
                .keys()
                .all(|k| matches!(k.as_str(), "caller" | "host")),
            "unexpected fields on websocket-connection span: {ws_span:?}"
        );
        let terminal = events.iter().find(|e| {
            e.span_id == Some(ws_span.id)
                && e.level == tracing::Level::DEBUG
                && e.fields.get("result").map(String::as_str) == Some("closed")
                && e.fields.get("close_code").map(String::as_str) == Some("1000")
        });
        assert!(
            terminal.is_some(),
            "expected DEBUG result=closed close_code=1000 in websocket-connection: {events:#?}"
        );

        let trace_frames: Vec<_> = events
            .iter()
            .filter(|e| {
                e.span_id == Some(ws_span.id)
                    && e.level == tracing::Level::TRACE
                    && e.target.starts_with("yard_http::")
            })
            .collect();
        assert!(
            trace_frames.len() >= 4,
            "expected send+recv trace lines for text and binary frames: {trace_frames:#?}"
        );
        for frame in &trace_frames {
            assert!(
                frame.message.is_empty(),
                "frame trace must carry no payload text: {frame:?}"
            );
            assert!(
                frame.fields.len() == 2
                    && frame.fields.contains_key("direction")
                    && frame.fields.contains_key("kind"),
                "frame trace must carry direction and kind only: {frame:?}"
            );
        }

        assert_loopback_only_and_no_errors(trace, &proxy);
        assert_no_url_path_in_http_logs(trace);
        assert_no_card_payload_in_logs(trace, &text_reply_lines);
        tour.shutdown();
    });
}

#[test]
fn events_case_receives_two_events_resumes_and_ends_on_204() {
    let _lock = lock_tests();
    yard_test::capture_logs_on_all_threads(|trace| {
        let proxy = PoisonProxy::start();
        let mut tour = LiveTour::open_with_proxy("events", &proxy.url());
        let baseline_lines = tour.shaped_lines();

        tour.press(SUBSCRIBE.0);
        tour.wait_until(Duration::from_secs(15), "events stream ended", |tour| {
            let snap = snapshot_capture(trace);
            let (spans, closed) = (snap.spans, snap.closed);
            let sse_closed = spans
                .iter()
                .any(|span| span.name == "sse-stream" && closed.contains(&span.id));
            let lines = tour.shaped_lines();
            sse_closed
                && lines
                    .iter()
                    .any(|line| line.to_ascii_lowercase().contains("ended"))
        });

        let final_lines = tour.shaped_lines();
        let new_lines: Vec<String> = final_lines
            .iter()
            .filter(|line| !baseline_lines.contains(line))
            .cloned()
            .collect();
        assert!(
            new_lines.len() >= 2,
            "card must display the received events and Ended status: {new_lines:?}"
        );
        assert!(
            new_lines
                .iter()
                .all(|line| !line.trim_start().starts_with(':')),
            "SSE comments must be skipped and not shown as event data: {new_lines:?}"
        );

        let snap = snapshot_capture(trace);
        let (spans, closed, events) = (snap.spans, snap.closed, snap.events);
        let sse_spans: Vec<_> = spans
            .iter()
            .filter(|span| span.name == "sse-stream")
            .collect();
        assert_eq!(
            sse_spans.len(),
            1,
            "expected one sse-stream span: {sse_spans:#?}"
        );
        let sse_span = sse_spans[0];
        assert!(closed.contains(&sse_span.id));
        assert!(
            sse_span
                .fields
                .keys()
                .all(|k| matches!(k.as_str(), "caller" | "host")),
            "unexpected fields on sse-stream span: {sse_span:?}"
        );

        let connect_spans: Vec<_> = spans
            .iter()
            .filter(|span| span.name == "sse-connect" && span.parent_id == Some(sse_span.id))
            .collect();
        assert_eq!(
            connect_spans.len(),
            2,
            "expected two sse-connect attempts (initial + resumed 204): {connect_spans:#?}"
        );
        assert_eq!(
            connect_spans[0].fields.get("attempt").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            connect_spans[1].fields.get("attempt").map(String::as_str),
            Some("2")
        );

        let terminal = events.iter().find(|e| {
            e.span_id == Some(sse_span.id)
                && e.level == tracing::Level::DEBUG
                && e.fields.get("result").map(String::as_str) == Some("ended")
        });
        assert!(
            terminal.is_some(),
            "expected DEBUG result=ended in sse-stream: {events:#?}"
        );

        let recv_events: Vec<_> = events
            .iter()
            .filter(|e| e.span_id == Some(sse_span.id) && e.level == tracing::Level::TRACE)
            .collect();
        assert_eq!(
            recv_events.len(),
            2,
            "expected two TRACE event lines in sse-stream: {recv_events:#?}"
        );
        for event in &recv_events {
            assert!(event.message.is_empty());
            assert_eq!(
                event.fields.get("direction").map(String::as_str),
                Some("recv")
            );
            assert_eq!(event.fields.get("kind").map(String::as_str), Some("event"));
            assert_eq!(
                event.fields.len(),
                2,
                "SSE trace must carry direction and kind only: {event:?}"
            );
        }

        assert_loopback_only_and_no_errors(trace, &proxy);
        assert_no_url_path_in_http_logs(trace);
        // Exclude a pure status line like "Ended" from the payload leak sweep.
        let payload_lines: Vec<String> = new_lines
            .into_iter()
            .filter(|line| !line.eq_ignore_ascii_case("ended"))
            .collect();
        assert_no_card_payload_in_logs(trace, &payload_lines);
        tour.shutdown();
    });
}

#[test]
fn post_case_streams_three_events_from_post_and_ends() {
    let _lock = lock_tests();
    yard_test::capture_logs_on_all_threads(|trace| {
        let proxy = PoisonProxy::start();
        let mut tour = LiveTour::open_with_proxy("post", &proxy.url());
        let baseline_lines = tour.shaped_lines();
        assert!(
            baseline_lines
                .iter()
                .any(|line| line == "Events from a POST"),
            "post case must show section heading \"Events from a POST\": {baseline_lines:?}"
        );
        assert!(
            !button_disabled_in_render(trace, &mut tour, ASK.0),
            "Ask button must start enabled"
        );

        // Click Ask and immediately check disabled state while the POST stream is running.
        click(&mut tour.visual(), ASK.0);
        tour.redraw();
        assert!(
            button_disabled_in_render(trace, &mut tour, ASK.0),
            "Ask button must be disabled while the POST stream runs"
        );

        tour.wait_until(Duration::from_secs(15), "POST stream ended", |tour| {
            let snap = snapshot_capture(trace);
            let sse_closed = snap
                .spans
                .iter()
                .any(|span| span.name == "sse-stream" && snap.closed.contains(&span.id));
            let lines = tour.shaped_lines();
            sse_closed
                && lines
                    .iter()
                    .any(|line| line.to_ascii_lowercase().contains("ended"))
        });

        assert!(
            !button_disabled_in_render(trace, &mut tour, ASK.0),
            "Ask button must be enabled again after the POST stream ends"
        );

        let final_lines = tour.shaped_lines();
        let new_lines: Vec<String> = final_lines
            .iter()
            .filter(|line| !baseline_lines.contains(line))
            .cloned()
            .collect();
        assert!(
            new_lines
                .iter()
                .any(|line| line.to_ascii_lowercase().contains("ended")),
            "status line must report that the POST stream ended: {new_lines:?}"
        );
        assert!(
            new_lines
                .iter()
                .any(|line| !line.eq_ignore_ascii_case("ended") && line.trim().len() >= 4),
            "status line must show the whole answer after the last event: {new_lines:?}"
        );

        let snap = snapshot_capture(trace);
        let (spans, closed, events) = (snap.spans, snap.closed, snap.events);
        let sse_spans: Vec<_> = spans
            .iter()
            .filter(|span| span.name == "sse-stream")
            .collect();
        assert_eq!(
            sse_spans.len(),
            1,
            "expected one sse-stream span: {sse_spans:#?}"
        );
        let sse_span = sse_spans[0];
        assert!(closed.contains(&sse_span.id));
        assert!(
            sse_span.fields.get("host").is_none_or(String::is_empty),
            "POST response sse-stream must carry no host value: {sse_span:?}"
        );
        assert!(
            spans
                .iter()
                .all(|span| span.name != "sse-connect" || span.parent_id != Some(sse_span.id)),
            "POST response sse-stream must have no sse-connect child: {spans:#?}"
        );

        let post_requests: Vec<_> = spans
            .iter()
            .filter(|span| {
                span.name == "http-request"
                    && span.fields.get("method").map(String::as_str) == Some("POST")
            })
            .collect();
        assert_eq!(
            post_requests.len(),
            1,
            "expected one POST http-request span: {spans:#?}"
        );

        let terminal = events.iter().find(|e| {
            e.span_id == Some(sse_span.id)
                && e.level == tracing::Level::DEBUG
                && e.fields.get("result").map(String::as_str) == Some("ended")
        });
        assert!(
            terminal.is_some(),
            "expected DEBUG result=ended in sse-stream: {events:#?}"
        );

        let recv_events: Vec<_> = events
            .iter()
            .filter(|e| e.span_id == Some(sse_span.id) && e.level == tracing::Level::TRACE)
            .collect();
        assert_eq!(
            recv_events.len(),
            3,
            "expected three TRACE event lines in sse-stream: {recv_events:#?}"
        );
        for event in &recv_events {
            assert!(event.message.is_empty());
            assert_eq!(
                event.fields.get("direction").map(String::as_str),
                Some("recv")
            );
            assert_eq!(event.fields.get("kind").map(String::as_str), Some("event"));
            assert_eq!(
                event.fields.len(),
                2,
                "SSE trace must carry direction and kind only: {event:?}"
            );
        }

        assert_loopback_only_and_no_errors(trace, &proxy);
        assert_no_url_path_in_http_logs(trace);
        let payload_lines: Vec<String> = new_lines
            .into_iter()
            .filter(|line| !line.eq_ignore_ascii_case("ended"))
            .collect();
        assert_no_card_payload_in_logs(trace, &payload_lines);
        tour.shutdown();
    });
}

#[test]
fn limits_case_ends_both_streams_with_typed_reasons_and_no_errors() {
    let _lock = lock_tests();
    yard_test::capture_logs_on_all_threads(|trace| {
        let proxy = PoisonProxy::start();
        let mut tour = LiveTour::open_with_proxy("limits", &proxy.url());

        // 1. Oversized WebSocket frame
        let prev_ws_diags = snapshot_capture(trace).diags.len();
        let prev_ws_events = snapshot_capture(trace).events.len();
        tour.press(OVERSIZED_FRAME.0);
        tour.wait_until(
            Duration::from_secs(10),
            "oversized WS frame ended",
            |tour| {
                let snap = snapshot_capture(trace);
                let (spans, closed) = (snap.spans, snap.closed);
                let ws_closed = spans
                    .iter()
                    .any(|span| span.name == "websocket-connection" && closed.contains(&span.id));
                let lines = tour.shaped_lines();
                ws_closed
                    && lines.iter().any(|line| {
                        let lower = line.to_ascii_lowercase();
                        lower.contains("message too large")
                            || lower.contains("exceeds the size limit")
                            || lower.contains("too large")
                    })
            },
        );

        let snap_ws = snapshot_capture(trace);
        let (spans_ws, events_ws, diags_ws) = (snap_ws.spans, snap_ws.events, snap_ws.diags);
        let ws_span = spans_ws
            .iter()
            .find(|span| span.name == "websocket-connection")
            .expect("websocket-connection span");
        assert!(
            events_ws.iter().any(|e| {
                e.span_id == Some(ws_span.id)
                    && e.level == tracing::Level::DEBUG
                    && e.fields.get("result").map(String::as_str) == Some("failed")
            }),
            "oversized WebSocket frame must end with result=failed: {events_ws:#?}"
        );
        let ws_warns: Vec<_> = diags_ws[prev_ws_diags..]
            .iter()
            .filter(|d| d.level == log::Level::Warn)
            .collect();
        assert_eq!(
            ws_warns.len(),
            1,
            "oversized WebSocket frame must emit exactly one diagnostic WARN across all retained targets: {:#?}",
            &diags_ws[prev_ws_diags..]
        );
        assert_eq!(
            ws_warns[0].message, "WebSocket message or frame exceeds the size limit",
            "oversized WebSocket diagnostic WARN must carry the fixed message: {ws_warns:#?}"
        );
        let ws_bridged_warns: Vec<_> = events_ws[prev_ws_events..]
            .iter()
            .filter(|e| {
                e.span_id == Some(ws_span.id)
                    && e.level == tracing::Level::WARN
                    && e.bridged
                    && e.message == "WebSocket message or frame exceeds the size limit"
            })
            .collect();
        assert_eq!(
            ws_bridged_warns.len(),
            1,
            "oversized WebSocket frame must emit exactly one bridged trace WARN in websocket-connection: {:#?}",
            &events_ws[prev_ws_events..]
        );
        let ws_other_notices: Vec<_> = events_ws[prev_ws_events..]
            .iter()
            .filter(|e| {
                e.span_id == Some(ws_span.id)
                    && matches!(e.level, tracing::Level::INFO | tracing::Level::WARN)
                    && !e.bridged
            })
            .collect();
        assert!(
            ws_other_notices.is_empty(),
            "oversized WebSocket frame must emit no other INFO or WARN notice: {ws_other_notices:#?}"
        );

        // 2. Oversized SSE line
        let prev_diags = diags_ws.len();
        let prev_events = events_ws.len();
        tour.press(OVERSIZED_LINE.0);
        tour.wait_until(
            Duration::from_secs(10),
            "oversized SSE line ended",
            |tour| {
                let snap = snapshot_capture(trace);
                let (spans, closed) = (snap.spans, snap.closed);
                let sse_closed = spans
                    .iter()
                    .any(|span| span.name == "sse-stream" && closed.contains(&span.id));
                let lines = tour.shaped_lines();
                sse_closed
                    && lines.iter().any(|line| {
                        let lower = line.to_ascii_lowercase();
                        lower.contains("line too long")
                            || lower.contains("exceeds the size limit")
                            || lower.contains("too long")
                    })
            },
        );

        let snap_all = snapshot_capture(trace);
        let (spans_all, events_all, diags_all) = (snap_all.spans, snap_all.events, snap_all.diags);
        let sse_span = spans_all
            .iter()
            .find(|span| span.name == "sse-stream")
            .expect("sse-stream span");
        let sse_child_ids: BTreeSet<u64> = spans_all
            .iter()
            .filter(|span| span.parent_id == Some(sse_span.id))
            .map(|span| span.id)
            .collect();
        assert!(
            events_all.iter().any(|e| {
                e.span_id == Some(sse_span.id)
                    && e.level == tracing::Level::DEBUG
                    && e.fields.get("result").map(String::as_str) == Some("failed")
            }),
            "oversized SSE line must end with result=failed: {events_all:#?}"
        );
        let sse_warns: Vec<_> = diags_all[prev_diags..]
            .iter()
            .filter(|d| d.level == log::Level::Warn)
            .collect();
        assert_eq!(
            sse_warns.len(),
            1,
            "oversized SSE line must emit exactly one diagnostic WARN across all retained targets: {:#?}",
            &diags_all[prev_diags..]
        );
        assert_eq!(
            sse_warns[0].message, "SSE line exceeds the size limit",
            "oversized SSE diagnostic WARN must carry the fixed message: {sse_warns:#?}"
        );
        let sse_bridged_warns: Vec<_> = events_all[prev_events..]
            .iter()
            .filter(|e| {
                e.span_id == Some(sse_span.id)
                    && e.level == tracing::Level::WARN
                    && e.bridged
                    && e.message == "SSE line exceeds the size limit"
            })
            .collect();
        assert_eq!(
            sse_bridged_warns.len(),
            1,
            "oversized SSE line must emit exactly one bridged trace WARN in sse-stream: {:#?}",
            &events_all[prev_events..]
        );
        let sse_other_notices: Vec<_> = events_all[prev_events..]
            .iter()
            .filter(|e| {
                let in_sse = e.span_id == Some(sse_span.id)
                    || e.span_id.is_some_and(|id| sse_child_ids.contains(&id));
                in_sse
                    && matches!(e.level, tracing::Level::INFO | tracing::Level::WARN)
                    && !(e.span_id == Some(sse_span.id)
                        && e.level == tracing::Level::WARN
                        && e.bridged)
            })
            .collect();
        assert!(
            sse_other_notices.is_empty(),
            "oversized SSE line must emit no other INFO or WARN notice: {sse_other_notices:#?}"
        );

        assert_loopback_only_and_no_errors(trace, &proxy);
        assert_no_url_path_in_http_logs(trace);
        tour.shutdown();
    });
}

#[test]
fn disconnect_case_fails_ws_retries_sse_with_growing_delays_and_cancels_on_card_close() {
    let _lock = lock_tests();
    yard_test::capture_logs_on_all_threads(|trace| {
        let proxy = PoisonProxy::start();
        let mut tour = LiveTour::open_with_proxy("disconnect", &proxy.url());

        // 1. Connect both
        tour.press(CONNECT_BOTH.0);
        tour.wait_until(Duration::from_secs(10), "both streams connected", |tour| {
            let snap = snapshot_capture(trace);
            let (spans, closed) = (snap.spans, snap.closed);
            let ws_open = spans
                .iter()
                .any(|s| s.name == "websocket-connection" && !closed.contains(&s.id));
            let sse_open = spans
                .iter()
                .any(|s| s.name == "sse-stream" && !closed.contains(&s.id));
            let lines = tour.shaped_lines();
            ws_open
                && sse_open
                && lines
                    .iter()
                    .any(|line| line.to_ascii_lowercase().contains("connected"))
        });

        // 2. Stop the server: WS fails, SSE retries with growing delays shown on the card.
        tour.press(STOP_SERVER.0);
        tour.wait_until(
            Duration::from_secs(15),
            "WS failed and SSE scheduled growing retry delays",
            |tour| {
                let snap = snapshot_capture(trace);
                let (spans, closed, events) = (snap.spans, snap.closed, snap.events);
                let ws_failed = spans.iter().any(|s| {
                    s.name == "websocket-connection"
                        && closed.contains(&s.id)
                        && events.iter().any(|e| {
                            e.span_id == Some(s.id)
                                && e.level == tracing::Level::DEBUG
                                && e.fields.get("result").map(String::as_str) == Some("failed")
                        })
                });
                let sse_span = spans.iter().find(|s| s.name == "sse-stream");
                let sse_still_open = sse_span.is_some_and(|s| !closed.contains(&s.id));
                let attempts = sse_span.map_or(0, |sse| {
                    spans
                        .iter()
                        .filter(|s| s.name == "sse-connect" && s.parent_id == Some(sse.id))
                        .count()
                });
                let delays: Vec<u64> = sse_span
                    .map(|sse| {
                        events
                            .iter()
                            .filter(|e| e.span_id == Some(sse.id))
                            .filter_map(|e| e.fields.get("delay_ms")?.parse::<u64>().ok())
                            .collect()
                    })
                    .unwrap_or_default();
                let growing = delays.len() >= 2 && delays[1] > delays[0];
                let lines = tour.shaped_lines();
                let card_shows_retry = lines.iter().any(|line| {
                    let lower = line.to_ascii_lowercase();
                    lower.contains("retry") || lower.contains("reconnect")
                });
                ws_failed && sse_still_open && attempts >= 2 && growing && card_shows_retry
            },
        );

        // 3. Close the card while SSE is waiting to retry -> cancels immediately (`result = cancelled`).
        let cancel_started = Instant::now();
        tour.press(CLOSE_CARD.0);
        tour.wait_until(
            Duration::from_secs(30),
            "closing the card cancels waiting SSE immediately",
            |_| {
                let snap = snapshot_capture(trace);
                let (spans, closed, events) = (snap.spans, snap.closed, snap.events);
                spans.iter().any(|s| {
                    s.name == "sse-stream"
                        && closed.contains(&s.id)
                        && events.iter().any(|e| {
                            e.span_id == Some(s.id)
                                && e.level == tracing::Level::DEBUG
                                && e.fields.get("result").map(String::as_str) == Some("cancelled")
                        })
                })
            },
        );
        assert!(
            cancel_started.elapsed() < Duration::from_secs(30),
            "closing the card must cancel the reconnect wait at once"
        );

        if !tour.cx.windows().is_empty() {
            assert!(
                tour.visual().debug_bounds(spec().card_selector()).is_none(),
                "card must be closed after pressing Close the card"
            );
        }

        // Ensure no further reconnect attempts happen after the card closed.
        let attempts_after_close = {
            let spans = snapshot_capture(trace).spans;
            spans.iter().filter(|s| s.name == "sse-connect").count()
        };
        thread::sleep(Duration::from_millis(400));
        tour.cx.run_until_parked();
        let attempts_later = {
            let spans = snapshot_capture(trace).spans;
            spans.iter().filter(|s| s.name == "sse-connect").count()
        };
        assert_eq!(
            attempts_later, attempts_after_close,
            "cancelled SSE stream must not start another reconnect attempt after card close"
        );

        assert_loopback_only_and_no_errors(trace, &proxy);
        assert_no_url_path_in_http_logs(trace);
        tour.shutdown();
    });
}

#[test]
fn capture_mirrors_production_http_stack_sanitization_and_log_bridge() {
    let _lock = lock_tests();
    yard_test::capture_logs_on_all_threads(|trace| {
        const SECRET_HYPER_TRACE: &str = "secret-tour-hyper-trace-01";
        const SECRET_HYPER_LOG: &str = "secret-tour-hyper-log-02";
        const SECRET_HYPER_INFO: &str = "secret-tour-hyper-info-03";
        const SECRET_VERIFIER: &str = "secret-tour-verifier-04";

        {
            let span = tracing::info_span!("tour-capture-parity");
            let _entered = span.enter();
            tracing::warn!(
                target: "hyper::proto::h1",
                raw_header = SECRET_HYPER_TRACE,
                "raw hyper trace {SECRET_HYPER_TRACE}"
            );
            tracing::info!(
                target: "hyper::proto::h1",
                secret = SECRET_HYPER_INFO,
                "ignored hyper info {SECRET_HYPER_INFO}"
            );
            log::warn!(
                target: "hyper::client::pool",
                "raw hyper log {SECRET_HYPER_LOG}"
            );
            log::warn!(
                target: "rustls_platform_verifier::verify",
                "ignored cert {SECRET_VERIFIER}"
            );
            log::warn!(
                target: "yard_http::dev::streams",
                "fixed bridge probe warning"
            );
        }

        let snap = snapshot_capture(trace);
        let probe_span = snap
            .spans
            .iter()
            .find(|s| s.name == "tour-capture-parity")
            .expect("parity probe span");

        let hyper_trace_events: Vec<_> = snap
            .events
            .iter()
            .filter(|e| e.target == "hyper::proto::h1")
            .collect();
        assert_eq!(hyper_trace_events.len(), 1, "{hyper_trace_events:#?}");
        assert_eq!(hyper_trace_events[0].level, tracing::Level::WARN);
        assert_eq!(hyper_trace_events[0].message, "HTTP stack warning");
        assert!(hyper_trace_events[0].fields.is_empty());
        assert_eq!(hyper_trace_events[0].span_id, Some(probe_span.id));

        let hyper_trace_diags: Vec<_> = snap
            .diags
            .iter()
            .filter(|d| d.target == "hyper::proto::h1")
            .collect();
        assert_eq!(hyper_trace_diags.len(), 1, "{hyper_trace_diags:#?}");
        assert_eq!(hyper_trace_diags[0].level, log::Level::Warn);
        assert_eq!(hyper_trace_diags[0].message, "HTTP stack warning");

        let hyper_log_diags: Vec<_> = snap
            .diags
            .iter()
            .filter(|d| d.target == "hyper::client::pool")
            .collect();
        assert_eq!(hyper_log_diags.len(), 1, "{hyper_log_diags:#?}");
        assert_eq!(hyper_log_diags[0].message, "HTTP stack warning");

        let hyper_log_bridged: Vec<_> = snap
            .events
            .iter()
            .filter(|e| e.target == "hyper::client::pool" && e.bridged)
            .collect();
        assert_eq!(hyper_log_bridged.len(), 1, "{hyper_log_bridged:#?}");
        assert_eq!(hyper_log_bridged[0].level, tracing::Level::WARN);
        assert_eq!(hyper_log_bridged[0].message, "HTTP stack warning");
        assert_eq!(hyper_log_bridged[0].span_id, Some(probe_span.id));

        let yard_bridged: Vec<_> = snap
            .events
            .iter()
            .filter(|e| {
                e.target == "yard_http::dev::streams"
                    && e.bridged
                    && e.message == "fixed bridge probe warning"
            })
            .collect();
        assert_eq!(yard_bridged.len(), 1, "{yard_bridged:#?}");
        assert_eq!(yard_bridged[0].span_id, Some(probe_span.id));

        assert!(
            snap.diags
                .iter()
                .all(|d| !d.target.starts_with("rustls_platform_verifier")),
            "TLS verifier warnings must be filtered"
        );
        for line in &snap.all_lines {
            for secret in [
                SECRET_HYPER_TRACE,
                SECRET_HYPER_LOG,
                SECRET_HYPER_INFO,
                SECRET_VERIFIER,
            ] {
                assert!(
                    !line.contains(secret),
                    "planted secret {secret:?} leaked into captured output: {line}"
                );
            }
        }
    });
}

#[test]
fn ordinary_startup_installs_http_streams() {
    use yard_shell::yard_http::LoopbackCapability;

    let _lock = lock_tests();
    clear_case();

    // Minimal loopback SSE server so we can verify real stream liveness across window/quit.
    struct MinimalSseServer {
        addr: SocketAddr,
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
    }

    impl MinimalSseServer {
        fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let stop_t = Arc::clone(&stop);
            let handle = thread::spawn(move || {
                for incoming in listener.incoming() {
                    if stop_t.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(mut stream) = incoming else {
                        break;
                    };
                    if stop_t.load(Ordering::Relaxed) {
                        break;
                    }
                    let stop_c = Arc::clone(&stop_t);
                    thread::spawn(move || {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0u8; 2048];
                        let _ = stream.read(&mut buf);
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: alive\n\n",
                        );
                        let _ = stream.flush();
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(20)));
                        loop {
                            if stop_c.load(Ordering::Relaxed) {
                                break;
                            }
                            match stream.read(&mut buf) {
                                Ok(0) => break,
                                Ok(_) => {}
                                Err(e)
                                    if matches!(
                                        e.kind(),
                                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                                    ) => {}
                                Err(_) => break,
                            }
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

        fn cap(&self) -> LoopbackCapability {
            LoopbackCapability::new(self.addr).unwrap()
        }
    }

    impl Drop for MinimalSseServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            let _ = TcpStream::connect(self.addr);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    static PROBE_EXT: Mutex<Option<Extension>> = Mutex::new(None);
    fn capture_probe_ext(_: &mut gpui::App, ext: &Extension) {
        *PROBE_EXT.lock().unwrap() = Some(ext.clone());
    }

    let mut retries = retry_time::RetryBudget::standard();
    loop {
        let server = MinimalSseServer::start();

        let mut cx = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            Arc::new(TextRecorder::default()),
        );
        cx.executor().allow_parking();
        let mut builder = TestApp::builder()
            .application(yard::startup::application())
            .menus(no_menus);
        for &(name, init) in yard::startup::EXTENSIONS {
            builder = builder.extension(name, init);
        }
        let app = builder
            .extension("ordinary_probe", capture_probe_ext)
            .boot(&mut cx);
        let ext = PROBE_EXT.lock().unwrap().clone().expect("probe extension");
        cx.update(|cx| {
            yard_shell::set_last_window_policy(cx, yard_shell::LastWindowPolicy::KeepAlive)
        });

        let window: AnyWindowHandle = app.window().into();
        let http_win = window
            .update(&mut cx, |_, window, cx| {
                ext.http_client_for_window(window, cx)
            })
            .unwrap();
        let http_app = cx.read(|cx| ext.http_client(cx));

        let mut win_sse = cx
            .foreground_executor()
            .block_test(http_win.open_event_stream(
                EventStreamOptions::new(server.url("/ordinary-win")).loopback(server.cap()),
            ))
            .expect("ordinary startup window SSE opens");
        let mut app_sse = cx
            .foreground_executor()
            .block_test(http_app.open_event_stream(
                EventStreamOptions::new(server.url("/ordinary-app")).loopback(server.cap()),
            ))
            .expect("ordinary startup app SSE opens");
        assert_eq!(
            cx.foreground_executor()
                .block_test(win_sse.next())
                .unwrap()
                .unwrap()
                .data,
            "alive"
        );
        assert_eq!(
            cx.foreground_executor()
                .block_test(app_sse.next())
                .unwrap()
                .unwrap()
                .data,
            "alive"
        );

        // Closing the window ends only `win_sse`.
        window.update(&mut cx, |_, w, _| w.remove_window()).unwrap();
        cx.run_until_parked();
        assert_eq!(cx.foreground_executor().block_test(win_sse.next()), None);

        assert_eq!(
            std::pin::pin!(app_sse.next()).poll(&mut Context::from_waker(Waker::noop())),
            Poll::Pending,
            "closing the window must leave application streams open"
        );

        // Committed quit ends `app_sse` within GPUI's shutdown deadline.
        let started = Instant::now();
        cx.quit();
        let elapsed = started.elapsed();
        assert_eq!(
            std::pin::pin!(app_sse.next()).poll(&mut Context::from_waker(Waker::noop())),
            Poll::Ready(None),
            "ordinary startup committed quit must end app streams before quit returns"
        );
        drop((win_sse, app_sse));
        if elapsed <= gpui::SHUTDOWN_TIMEOUT {
            return;
        }
        retries.fail_or_retry(format_args!(
            "ordinary startup committed quit took {elapsed:?}, exceeding {:?}",
            gpui::SHUTDOWN_TIMEOUT
        ));
    }
}

fn button_disabled_in_render(trace: &yard_test::Trace, tour: &mut LiveTour, id: &str) -> bool {
    let before = snapshot_capture(trace).events.len();
    tour.redraw();
    let events = snapshot_capture(trace).events;
    let render = events[before..]
        .iter()
        .rev()
        .find(|e| {
            e.target == "yard_ui::button"
                && e.message == "rendering button"
                && e.fields.get("id").map(String::as_str) == Some(id)
        })
        .unwrap_or_else(|| {
            panic!(
                "missing yard_ui::button render trace for {id:?} in {:#?}",
                &events[before..]
            )
        });
    match render.fields.get("disabled").map(String::as_str) {
        Some("true") => true,
        Some("false") => false,
        other => panic!("unexpected disabled field for {id:?}: {other:?}"),
    }
}

fn assert_button_states(
    trace: &yard_test::Trace,
    tour: &mut LiveTour,
    expected: &[((&'static str, &'static str), bool)],
) {
    for &((id, _label), disabled) in expected {
        assert_eq!(
            button_disabled_in_render(trace, tour, id),
            disabled,
            "button {id:?} disabled appearance state mismatch (expected disabled={disabled})"
        );
    }
    // Check live AccessKit tree when the platform exposes one (GPUI's test platform keeps
    // `is_a11y_active() == false`, returning `None`).
    let (active, tree_json) = tour
        .visual()
        .update(|window, _| (window.is_a11y_active(), window.debug_a11y_tree_json()));
    if let Some(tree_json) = tree_json {
        let tree: Value = serde_json::from_str(&tree_json).unwrap();
        let nodes = tree["nodes"].as_object().expect("AccessKit nodes");
        for &((_id, label), disabled) in expected {
            let matching = nodes
                .values()
                .find(|node| node["aria"]["role"] == "Button" && node["aria"]["label"] == label)
                .unwrap_or_else(|| panic!("missing AccessKit Button node for {label:?}"));
            let node_disabled = matching["aria"]["disabled"].as_bool().unwrap_or(false);
            assert_eq!(
                node_disabled, disabled,
                "AccessKit disabled state mismatch for {label:?}"
            );
        }
    } else {
        assert!(!active);
    }
}

fn tab_stop_rects_in_card(tour: &mut LiveTour) -> Vec<Bounds<Pixels>> {
    let window: AnyWindowHandle = tour.app.window().into();
    let card = bounds(&mut tour.visual(), spec().card_selector());
    let mut visual = tour.visual();
    visual.update(|window, cx| {
        window.blur(cx);
        window.activate_window();
    });
    draw(window, &mut tour.cx);

    let mut seen: Vec<FocusHandle> = Vec::new();
    let mut rects = Vec::new();
    for _ in 0..30 {
        press_key(&mut visual, "tab");
        draw(window, &mut tour.cx);
        let Some(handle) = visual.update(|window, cx| window.focused(cx)) else {
            continue;
        };
        if seen.contains(&handle) {
            break;
        }
        seen.push(handle);
        for (rect, _) in focused_border_quads_in(&mut visual, card) {
            rects.push(rect);
        }
    }
    visual.update(|window, cx| window.blur(cx));
    draw(window, &mut tour.cx);
    rects
}

fn tab_to_control(tour: &mut LiveTour, selector: &'static str) {
    let window: AnyWindowHandle = tour.app.window().into();
    let card = bounds(&mut tour.visual(), spec().card_selector());
    let target = bounds(&mut tour.visual(), selector);
    let mut visual = tour.visual();
    visual.update(|window, cx| {
        window.blur(cx);
        window.activate_window();
    });
    draw(window, &mut tour.cx);

    let mut seen: Vec<FocusHandle> = Vec::new();
    for _ in 0..30 {
        press_key(&mut visual, "tab");
        draw(window, &mut tour.cx);
        let Some(handle) = visual.update(|window, cx| window.focused(cx)) else {
            continue;
        };
        if seen.contains(&handle) {
            break;
        }
        seen.push(handle);
        if focused_border_quads_in(&mut visual, card)
            .iter()
            .any(|(rect, _)| contains_rect(target, *rect) || contains_rect(*rect, target))
        {
            return;
        }
    }
    panic!("Tab traversal never landed on enabled control {selector:?}");
}

fn press_keys_on_focused(tour: &mut LiveTour, keys: &[&str]) {
    let mut visual = tour.visual();
    for &key in keys {
        press_key(&mut visual, key);
        tour.cx.run_until_parked();
        tour.redraw();
    }
}

fn button_click_count(trace: &yard_test::Trace) -> usize {
    snapshot_capture(trace)
        .spans
        .iter()
        .filter(|span| span.name == "button-click")
        .count()
}

#[test]
fn unavailable_controls_are_disabled_until_available_and_ignore_activation() {
    let _lock = lock_tests();
    let proxy = PoisonProxy::start();

    // 1. `echo`: Send text / Send binary / Close disabled before connect, enabled once connected;
    //    Connect disabled while connected and ignores keyboard activation while disabled.
    yard_test::capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open_with_proxy("echo", &proxy.url());
        assert_button_states(
            trace,
            &mut tour,
            &[
                (CONNECT, false),
                (SEND_TEXT, true),
                (SEND_BINARY, true),
                (CLOSE, true),
            ],
        );

        let stops = tab_stop_rects_in_card(&mut tour);
        let connect_rect = bounds(&mut tour.visual(), CONNECT.0);
        assert!(
            stops.iter().any(
                |rect| contains_rect(connect_rect, *rect) || contains_rect(*rect, connect_rect)
            ),
            "enabled Connect button must be reachable via Tab"
        );
        for (selector, label) in [SEND_TEXT, SEND_BINARY, CLOSE] {
            let rect = bounds(&mut tour.visual(), selector);
            assert!(
                stops
                    .iter()
                    .all(|stop| !contains_rect(rect, *stop) && !contains_rect(*stop, rect)),
                "disabled {label:?} button must be skipped by Tab traversal"
            );
        }

        // Clicking a disabled button before connecting does nothing and does not overwrite status.
        let clicks_before = button_click_count(trace);
        tour.press(SEND_TEXT.0);
        assert_eq!(
            button_click_count(trace),
            clicks_before,
            "clicking disabled Send text must not fire button-click"
        );
        let lines = tour.shaped_lines();
        assert!(
            lines.iter().any(|line| line == "Ready")
                && !lines
                    .iter()
                    .any(|line| line.contains("Connect the WebSocket first")),
            "disabled Send text must not overwrite status: {lines:?}"
        );

        // Activate Connect via keyboard (Tab + Enter).
        tab_to_control(&mut tour, CONNECT.0);
        press_keys_on_focused(&mut tour, &["enter"]);
        tour.wait_until(
            Duration::from_secs(10),
            "echo connected via keyboard",
            |tour| {
                tour.shaped_lines()
                    .iter()
                    .any(|line| line.to_ascii_lowercase().contains("connected"))
            },
        );

        assert_button_states(
            trace,
            &mut tour,
            &[
                (CONNECT, true),
                (SEND_TEXT, false),
                (SEND_BINARY, false),
                (CLOSE, false),
            ],
        );

        // Connect still holds the focus handle while disabled: keyboard activation (Enter/Space)
        // on the disabled button must do nothing.
        let clicks_before_disabled_key = button_click_count(trace);
        let ws_spans_before = snapshot_capture(trace)
            .spans
            .iter()
            .filter(|s| s.name == "websocket-connection")
            .count();
        press_keys_on_focused(&mut tour, &["enter", "space"]);
        assert_eq!(
            button_click_count(trace),
            clicks_before_disabled_key,
            "keyboard activation of disabled Connect must not fire button-click"
        );
        assert_eq!(
            snapshot_capture(trace)
                .spans
                .iter()
                .filter(|s| s.name == "websocket-connection")
                .count(),
            ws_spans_before,
            "keyboard activation of disabled Connect must not open a second WebSocket"
        );
        let connected_lines = tour.shaped_lines();
        assert!(
            connected_lines.iter().any(|line| line == "Connected")
                && !connected_lines
                    .iter()
                    .any(|line| line.contains("already in use")),
            "keyboard activation of disabled Connect must not overwrite status: {connected_lines:?}"
        );

        // Tab now skips Connect and visits Send text, Send binary, Close.
        let connected_stops = tab_stop_rects_in_card(&mut tour);
        assert!(
            connected_stops
                .iter()
                .all(|stop| !contains_rect(connect_rect, *stop)
                    && !contains_rect(*stop, connect_rect)),
            "disabled Connect must be skipped by Tab while connected"
        );
        for (selector, label) in [SEND_TEXT, SEND_BINARY, CLOSE] {
            let rect = bounds(&mut tour.visual(), selector);
            assert!(
                connected_stops
                    .iter()
                    .any(|stop| contains_rect(rect, *stop) || contains_rect(*stop, rect)),
                "enabled {label:?} must be reachable by Tab while connected"
            );
        }

        // Activate Close via keyboard and verify controls return to initial disabled states.
        tab_to_control(&mut tour, CLOSE.0);
        press_keys_on_focused(&mut tour, &["enter"]);
        tour.wait_until(
            Duration::from_secs(10),
            "echo closed via keyboard",
            |tour| {
                tour.shaped_lines()
                    .iter()
                    .any(|line| line.contains("Closed with code 1000"))
            },
        );
        assert_button_states(
            trace,
            &mut tour,
            &[
                (CONNECT, false),
                (SEND_TEXT, true),
                (SEND_BINARY, true),
                (CLOSE, true),
            ],
        );
        tour.shutdown();
    });

    // 2. `disconnect`: Stop the server disabled until both streams open, then enabled;
    //    Connect both disabled once connected and ignores keyboard activation while disabled.
    yard_test::capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open_with_proxy("disconnect", &proxy.url());
        assert_button_states(
            trace,
            &mut tour,
            &[
                (CONNECT_BOTH, false),
                (STOP_SERVER, true),
                (CLOSE_CARD, false),
            ],
        );
        let stops = tab_stop_rects_in_card(&mut tour);
        let stop_rect = bounds(&mut tour.visual(), STOP_SERVER.0);
        assert!(
            stops
                .iter()
                .all(|stop| !contains_rect(stop_rect, *stop) && !contains_rect(*stop, stop_rect)),
            "disabled Stop the server must be skipped by Tab before both streams open"
        );

        let clicks_before = button_click_count(trace);
        tour.press(STOP_SERVER.0);
        assert_eq!(button_click_count(trace), clicks_before);
        let lines = tour.shaped_lines();
        assert!(
            lines.iter().any(|line| line == "Ready")
                && !lines
                    .iter()
                    .any(|line| line.contains("Connect both streams first")),
            "disabled Stop the server must not overwrite status: {lines:?}"
        );

        // Activate Connect both via keyboard.
        tab_to_control(&mut tour, CONNECT_BOTH.0);
        press_keys_on_focused(&mut tour, &["enter"]);
        tour.wait_until(
            Duration::from_secs(10),
            "disconnect both streams connected",
            |tour| tour.shaped_lines().iter().any(|line| line == "Connected"),
        );
        assert_button_states(
            trace,
            &mut tour,
            &[
                (CONNECT_BOTH, true),
                (STOP_SERVER, false),
                (CLOSE_CARD, false),
            ],
        );

        // Keyboard activation (Enter/Space) on now-disabled Connect both does nothing.
        let clicks_before_disabled_key = button_click_count(trace);
        press_keys_on_focused(&mut tour, &["enter", "space"]);
        assert_eq!(
            button_click_count(trace),
            clicks_before_disabled_key,
            "keyboard activation of disabled Connect both must do nothing"
        );

        // Tab now reaches Stop the server and skips Connect both.
        let connected_stops = tab_stop_rects_in_card(&mut tour);
        let connect_both_rect = bounds(&mut tour.visual(), CONNECT_BOTH.0);
        assert!(
            connected_stops.iter().all(|stop| {
                !contains_rect(connect_both_rect, *stop) && !contains_rect(*stop, connect_both_rect)
            }),
            "disabled Connect both must be skipped by Tab once connected"
        );
        assert!(
            connected_stops
                .iter()
                .any(|stop| contains_rect(stop_rect, *stop) || contains_rect(*stop, stop_rect)),
            "enabled Stop the server must be reachable by Tab once both streams open"
        );

        // Stop the server via keyboard; Stop the server then becomes disabled too.
        tab_to_control(&mut tour, STOP_SERVER.0);
        press_keys_on_focused(&mut tour, &["enter"]);
        tour.wait_until(
            Duration::from_secs(5),
            "server stopped via keyboard",
            |tour| {
                tour.shaped_lines()
                    .iter()
                    .any(|line| line == "Server stopped")
            },
        );
        assert_button_states(
            trace,
            &mut tour,
            &[
                (CONNECT_BOTH, true),
                (STOP_SERVER, true),
                (CLOSE_CARD, false),
            ],
        );
        let clicks_after_stop = button_click_count(trace);
        press_keys_on_focused(&mut tour, &["enter", "space"]);
        assert_eq!(
            button_click_count(trace),
            clicks_after_stop,
            "keyboard activation of disabled Stop the server must do nothing"
        );

        tour.press(CLOSE_CARD.0);
        tour.shutdown();
    });
}

#[test]
fn disconnect_case_exhausts_five_retries_with_terminal_failure_and_no_later_requests() {
    let _lock = lock_tests();
    yard_test::capture_logs_on_all_threads(|trace| {
        let proxy = PoisonProxy::start();
        let mut tour = LiveTour::open_with_proxy("disconnect", &proxy.url());

        tour.press(CONNECT_BOTH.0);
        tour.wait_until(Duration::from_secs(10), "both streams connected", |tour| {
            let snap = snapshot_capture(trace);
            let ws_open = snap
                .spans
                .iter()
                .any(|s| s.name == "websocket-connection" && !snap.closed.contains(&s.id));
            let sse_open = snap
                .spans
                .iter()
                .any(|s| s.name == "sse-stream" && !snap.closed.contains(&s.id));
            ws_open && sse_open && tour.shaped_lines().iter().any(|l| l == "Connected")
        });

        // Stop the server and let SSE run all the way through retry exhaustion without closing the card.
        tour.press(STOP_SERVER.0);
        tour.wait_until(
            Duration::from_secs(25),
            "SSE exhausted all 5 retries and ended with terminal failure",
            |_| {
                let snap = snapshot_capture(trace);
                snap.spans
                    .iter()
                    .any(|s| s.name == "sse-stream" && snap.closed.contains(&s.id))
            },
        );

        let snap = snapshot_capture(trace);
        let ws_span = snap
            .spans
            .iter()
            .find(|s| s.name == "websocket-connection")
            .expect("websocket-connection span");
        assert!(snap.closed.contains(&ws_span.id));
        assert!(
            snap.events.iter().any(|e| {
                e.span_id == Some(ws_span.id)
                    && e.level == tracing::Level::DEBUG
                    && e.fields.get("result").map(String::as_str) == Some("failed")
            }),
            "WebSocket must end with result=failed"
        );

        let sse_span = snap
            .spans
            .iter()
            .find(|s| s.name == "sse-stream")
            .expect("sse-stream span");
        assert!(snap.closed.contains(&sse_span.id));
        assert!(
            snap.events.iter().any(|e| {
                e.span_id == Some(sse_span.id)
                    && e.level == tracing::Level::DEBUG
                    && e.fields.get("result").map(String::as_str) == Some("failed")
            }),
            "exhausted SSE stream must end with real terminal result=failed (not cancelled): {:#?}",
            snap.events
        );

        let delays: Vec<u64> = snap
            .events
            .iter()
            .filter(|e| e.span_id == Some(sse_span.id))
            .filter_map(|e| e.fields.get("delay_ms")?.parse::<u64>().ok())
            .collect();
        assert_eq!(
            delays.len(),
            5,
            "disconnect tour must schedule exactly 5 retries before exhausting: delays={delays:?}"
        );
        assert!(
            delays.windows(2).all(|pair| pair[1] > pair[0]),
            "retry delays must grow with backoff: delays={delays:?}"
        );

        let connect_attempts = snap
            .spans
            .iter()
            .filter(|s| s.name == "sse-connect" && s.parent_id == Some(sse_span.id))
            .count();
        assert_eq!(
            connect_attempts, 6,
            "expected 1 initial connect plus 5 retries (6 sse-connect spans), got {connect_attempts}"
        );

        let lines = tour.shaped_lines();
        assert!(
            lines
                .iter()
                .any(|line| line.to_ascii_lowercase().contains("transport failed")),
            "card must display the terminal SSE transport failure after exhaustion: {lines:?}"
        );

        // Wait briefly and confirm no further retry attempts or requests happen after exhaustion.
        thread::sleep(Duration::from_millis(600));
        tour.cx.run_until_parked();
        let snap_later = snapshot_capture(trace);
        let later_attempts = snap_later
            .spans
            .iter()
            .filter(|s| s.name == "sse-connect" && s.parent_id == Some(sse_span.id))
            .count();
        let later_delays = snap_later
            .events
            .iter()
            .filter(|e| e.span_id == Some(sse_span.id) && e.fields.contains_key("delay_ms"))
            .count();
        assert_eq!(
            later_attempts, 6,
            "no later sse-connect attempts may happen after retry exhaustion"
        );
        assert_eq!(
            later_delays, 5,
            "no later retry timers may be scheduled after retry exhaustion"
        );

        assert_loopback_only_and_no_errors(trace, &proxy);
        assert_no_url_path_in_http_logs(trace);
        tour.shutdown();
    });
}

#[cfg(target_os = "macos")]
fn listening_loopback_ports() -> BTreeSet<u16> {
    let pid = std::process::id().to_string();
    let output = std::process::Command::new("lsof")
        .args(["-Fn", "-nP", "-a", "-p", &pid, "-iTCP", "-sTCP:LISTEN"])
        .output()
        .expect("run lsof to inspect process listening ports");
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .lines()
        .filter_map(|line| line.strip_prefix("n127.0.0.1:"))
        .filter_map(|port| port.parse::<u16>().ok())
        .collect()
}

#[cfg(target_os = "linux")]
fn listening_loopback_ports() -> BTreeSet<u16> {
    let mut inodes = BTreeSet::new();
    if let Ok(entries) = std::fs::read_dir("/proc/self/fd") {
        for entry in entries.flatten() {
            if let Ok(link) = std::fs::read_link(entry.path())
                && let Some(target) = link.to_str()
                && let Some(inode) = target
                    .strip_prefix("socket:[")
                    .and_then(|rest| rest.strip_suffix(']'))
            {
                inodes.insert(inode.to_owned());
            }
        }
    }
    let mut ports = BTreeSet::new();
    if let Ok(table) = std::fs::read_to_string("/proc/self/net/tcp") {
        for line in table.lines().skip(1) {
            let cols: Vec<_> = line.split_whitespace().collect();
            if cols.len() >= 10
                && cols[3] == "0A"
                && inodes.contains(cols[9])
                && let Some((ip_hex, port_hex)) = cols[1].split_once(':')
                && ip_hex == "0100007F"
                && let Ok(port) = u16::from_str_radix(port_hex, 16)
            {
                ports.insert(port);
            }
        }
    }
    ports
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn connect_external_disconnect_peer(addr: SocketAddr) -> TcpStream {
    let mut peer = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
        .expect("connect external peer to running tour listener");
    peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    peer.set_write_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    peer.write_all(b"GET /disconnect HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
        .unwrap();
    peer.flush().unwrap();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 256];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = peer.read(&mut chunk).expect("read tour SSE headers");
        assert!(n > 0, "tour listener closed before sending SSE headers");
        buf.extend_from_slice(&chunk[..n]);
    }
    let head = String::from_utf8_lossy(&buf);
    assert!(
        head.starts_with("HTTP/1.1 200 OK"),
        "expected 200 OK from tour /disconnect peer, got {head:?}"
    );
    peer
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn assert_peer_and_port_closed(addr: SocketAddr, mut peer: TcpStream) {
    peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut buf = [0u8; 256];
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match peer.read(&mut buf) {
            Ok(0) => break,
            Ok(_) => {
                // Drain any buffered SSE comment bytes sent before teardown.
                assert!(
                    Instant::now() < deadline,
                    "connected peer did not observe EOF after card removal"
                );
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::ConnectionReset
                        | io::ErrorKind::ConnectionAborted
                        | io::ErrorKind::BrokenPipe
                ) =>
            {
                break;
            }
            Err(error) => panic!("connected peer stayed open after card removal: {error}"),
        }
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match TcpStream::connect_timeout(&addr, Duration::from_millis(200)) {
            Err(_) => break,
            Ok(stream) => {
                drop(stream);
                assert!(
                    Instant::now() < deadline,
                    "former tour listener port {addr} remained open after card removal"
                );
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

#[test]
fn disconnect_removing_card_while_listener_runs_closes_port_and_peers() {
    let _lock = lock_tests();
    let proxy = PoisonProxy::start();

    for remove_via_window_close in [false, true] {
        yard_test::capture_logs_on_all_threads(|trace| {
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            let ports_before = listening_loopback_ports();

            let mut tour = LiveTour::open_with_proxy("disconnect", &proxy.url());
            tour.press(CONNECT_BOTH.0);
            tour.wait_until(
                Duration::from_secs(10),
                "both streams connected with listener running",
                |tour| {
                    let snap = snapshot_capture(trace);
                    let server_open = snap
                        .spans
                        .iter()
                        .any(|s| s.name == "websocket-tour-server" && !snap.closed.contains(&s.id));
                    let ws_open = snap
                        .spans
                        .iter()
                        .any(|s| s.name == "websocket-connection" && !snap.closed.contains(&s.id));
                    let sse_open = snap
                        .spans
                        .iter()
                        .any(|s| s.name == "sse-stream" && !snap.closed.contains(&s.id));
                    server_open
                        && ws_open
                        && sse_open
                        && tour.shaped_lines().iter().any(|l| l == "Connected")
                },
            );

            #[cfg(any(target_os = "macos", target_os = "linux"))]
            let (tour_addr, external_peer) = {
                let ports_after = listening_loopback_ports();
                let new_ports: Vec<u16> = ports_after.difference(&ports_before).copied().collect();
                assert_eq!(
                    new_ports.len(),
                    1,
                    "expected exactly one new loopback listening port for tour card, got {new_ports:?}"
                );
                let addr = SocketAddr::from(([127, 0, 0, 1], new_ports[0]));
                let peer = connect_external_disconnect_peer(addr);
                (addr, peer)
            };

            // Remove the card WITHOUT stopping the server first.
            if remove_via_window_close {
                let window: AnyWindowHandle = tour.app.window().into();
                window
                    .update(&mut tour.cx, |_, window, _| window.remove_window())
                    .unwrap();
                tour.cx.run_until_parked();
            } else {
                tour.press(CLOSE_CARD.0);
            }

            tour.wait_until(
                Duration::from_secs(5),
                "removing card closed tour server and cancelled both streams",
                |_| {
                    let snap = snapshot_capture(trace);
                    let server_closed = snap
                        .spans
                        .iter()
                        .any(|s| s.name == "websocket-tour-server" && snap.closed.contains(&s.id));
                    let ws_cancelled = snap.spans.iter().any(|s| {
                        s.name == "websocket-connection"
                            && snap.closed.contains(&s.id)
                            && snap.events.iter().any(|e| {
                                e.span_id == Some(s.id)
                                    && e.level == tracing::Level::DEBUG
                                    && e.fields.get("result").map(String::as_str)
                                        == Some("cancelled")
                            })
                    });
                    let sse_cancelled = snap.spans.iter().any(|s| {
                        s.name == "sse-stream"
                            && snap.closed.contains(&s.id)
                            && snap.events.iter().any(|e| {
                                e.span_id == Some(s.id)
                                    && e.level == tracing::Level::DEBUG
                                    && e.fields.get("result").map(String::as_str)
                                        == Some("cancelled")
                            })
                    });
                    server_closed && ws_cancelled && sse_cancelled
                },
            );

            #[cfg(any(target_os = "macos", target_os = "linux"))]
            assert_peer_and_port_closed(tour_addr, external_peer);

            assert_loopback_only_and_no_errors(trace, &proxy);
            assert_no_url_path_in_http_logs(trace);
            tour.shutdown();
        });
    }
}
