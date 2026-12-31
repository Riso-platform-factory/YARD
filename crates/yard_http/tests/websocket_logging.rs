//! Logging groups, levels, production target filtering, and privacy for `yard_http`
//! WebSocket upgrades:
//! - opens `websocket-connection{caller, host}` for every attempt;
//! - logs expected refusals at `info` with a fixed reason (never `WARN` or `ERROR`);
//! - logs transport failures at `WARN` (never `ERROR`);
//! - through `yard_log`'s production HTTP-stack and TLS-verifier filtering, an untrusted
//!   TLS certificate produces exactly one sanitized `WARN` and zero `ERROR` in both the
//!   diagnostic log and the lifecycle trace, with no raw certificate error text;
//! - never records URL path, query, redirect `Location`, request/response header names or
//!   values, subprotocols, frame payloads, or proxy credentials in any log line or error.
//!
//! Installs a process-wide `log` logger and a process-wide `tracing` subscriber so worker
//! threads are captured; alone in its binary.

#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;
#[path = "support/websocket_tls.rs"]
#[allow(dead_code)]
mod tls_support;

use std::{cell::RefCell, collections::BTreeMap, net::TcpListener, sync::Mutex};
use support::{
    WsServer, block_on, encode_server_text_frame, read_exact_upgraded, write_101_response,
    write_http_response,
};
use tls_support::TlsWsServer;
use yard_http::{
    HttpClient, LoopbackCapability, NetworkSettings, WebSocketError, WebSocketOptions,
};

const BRIDGED_LOG_TARGET: &str = "yard_http_test_bridged_log";

const SECRET_OK_PATH: &str = "secret-ws-ok-path";
const SECRET_OK_QUERY: &str = "token=ws-query-secret-11a";
const SECRET_OK_AUTH: &str = "auth-secret-22b";
const SECRET_OK_HDR_NAME: &str = "x-yard-ws-secret-req";
const SECRET_OK_HDR_VAL: &str = "custom-hdr-secret-33c";
const SECRET_OK_SUBPROTO: &str = "secret-subproto-44d";
const SECRET_RESP_HDR_NAME: &str = "x-yard-ws-secret-resp";
const SECRET_RESP_HDR_VAL: &str = "resp-hdr-secret-55e";
const SECRET_FRAME_BODY: &str = "frame-body-secret-66f";

const SECRET_REFUSED_PATH: &str = "secret-ws-refused-path";
const SECRET_REFUSED_QUERY: &str = "key=refused-query-77g";
const SECRET_REFUSED_AUTH: &str = "refused-auth-88h";
const SECRET_REFUSED_COOKIE: &str = "session=cookie-secret-89z";
const SECRET_REDIRECT_LOC: &str = "secret-redirect-location-90x";
const SECRET_REDIRECT_QUERY: &str = "code=redir-secret-91y";

const SECRET_PROXY_USER: &str = "ws-proxy-user-99i";
const SECRET_PROXY_PASS: &str = "ws-proxy-pass-00j";
const SECRET_FAIL_PATH: &str = "secret-ws-fail-path";
const SECRET_FAIL_QUERY: &str = "k=fail-query-11k";
const SECRET_FAIL_AUTH: &str = "fail-auth-22l";

const SECRET_TLS_PATH: &str = "secret-ws-tls-path";
const SECRET_TLS_QUERY: &str = "cert=tls-query-33m";
const SECRET_TLS_AUTH: &str = "tls-auth-44n";

// Mirrors `yard_log::diagnostic_log` production filtering for TLS verifier and HTTP stack targets.
fn is_tls_verifier(target: &str) -> bool {
    let name = target.split_once("::").map_or(target, |(name, _)| name);
    matches!(name, "rustls_platform_verifier" | "rustls_native_certs")
}

fn is_http_stack(target: &str) -> bool {
    let name = target.split_once("::").map_or(target, |(name, _)| name);
    matches!(
        name,
        "reqwest" | "zed_reqwest" | "hyper" | "hyper_util" | "hyper_rustls" | "h2" | "rustls"
    )
}

fn http_stack_message(error: bool) -> &'static str {
    if error {
        "HTTP stack error"
    } else {
        "HTTP stack warning"
    }
}

#[derive(Clone, Debug)]
struct SpanRecord {
    name: &'static str,
    level: tracing::Level,
    fields: String,
}

#[derive(Clone, Debug)]
struct EventRecord {
    target: String,
    span: Option<String>,
    level: tracing::Level,
    fields: String,
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    level: log::Level,
    target: String,
    message: String,
}

#[derive(Default)]
struct Captured {
    spans_by_id: BTreeMap<u64, SpanRecord>,
    yard_span_ids: Vec<u64>,
    events: Vec<EventRecord>,
    diagnostics: Vec<DiagnosticRecord>,
    step_lines: Vec<String>,
    all_lines: Vec<String>,
}

static CAPTURED: Mutex<Captured> = Mutex::new(Captured {
    spans_by_id: BTreeMap::new(),
    yard_span_ids: Vec::new(),
    events: Vec::new(),
    diagnostics: Vec::new(),
    step_lines: Vec::new(),
    all_lines: Vec::new(),
});

thread_local! {
    static ENTERED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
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

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        !is_tls_verifier(metadata.target())
            && !(metadata.level() > log::Level::Warn && is_http_stack(metadata.target()))
    }

    fn log(&self, record: &log::Record<'_>) {
        let target = record.target();
        if is_tls_verifier(target) {
            return;
        }
        let message = if is_http_stack(target) {
            if record.level() > log::Level::Warn {
                return;
            }
            http_stack_message(record.level() == log::Level::Error).to_owned()
        } else {
            record.args().to_string()
        };
        let line = format!("log {} {}: {message}", record.level(), target);
        {
            let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
            captured.diagnostics.push(DiagnosticRecord {
                level: record.level(),
                target: target.to_owned(),
                message: message.clone(),
            });
            captured.step_lines.push(line.clone());
            captured.all_lines.push(line);
        }
        // Bridge surviving `log` records into the lifecycle trace channel, matching `yard_log`.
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

struct Trace;

impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::always()
    }

    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        !is_tls_verifier(metadata.target())
            && (*metadata.level() <= tracing::Level::WARN || !is_http_stack(metadata.target()))
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let target = attributes.metadata().target();
        let level = *attributes.metadata().level();
        let keep =
            !is_tls_verifier(target) && (level <= tracing::Level::WARN || !is_http_stack(target));
        let mut fields = Fields::default();
        if keep && !is_http_stack(target) {
            attributes.record(&mut fields);
        }
        let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        let id = captured.spans_by_id.len() as u64 + 1;
        let record = SpanRecord {
            name: attributes.metadata().name(),
            level,
            fields: fields.0.clone(),
        };
        if target.starts_with("yard_http") {
            captured.yard_span_ids.push(id);
        }
        if keep {
            let line = if is_http_stack(target) {
                format!(
                    "span {level} {target}: {}",
                    http_stack_message(level == tracing::Level::ERROR)
                )
            } else {
                format!("span {level} {}{}", record.name, record.fields)
            };
            captured.step_lines.push(line.clone());
            captured.all_lines.push(line);
        }
        captured.spans_by_id.insert(id, record);
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, id: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(span) = captured.spans_by_id.get_mut(&id.into_u64()) {
            span.fields.push_str(&fields.0);
        }
        if !fields.0.is_empty() {
            let line = format!("record{}", fields.0);
            captured.step_lines.push(line.clone());
            captured.all_lines.push(line);
        }
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let target = event.metadata().target();
        let level = *event.metadata().level();
        if is_tls_verifier(target) {
            return;
        }
        let fields = if is_http_stack(target) {
            if level > tracing::Level::WARN {
                return;
            }
            format!(
                " message={}",
                http_stack_message(level == tracing::Level::ERROR)
            )
        } else {
            let mut collected = Fields::default();
            event.record(&mut collected);
            collected.0
        };
        let active = ENTERED.with(|stack| stack.borrow().last().copied());
        let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        let span = active.and_then(|id| {
            captured
                .spans_by_id
                .get(&id)
                .map(|s| format!("{}{}", s.name, s.fields))
        });
        let line = format!("event {level} {target}:{fields}");
        captured.step_lines.push(line.clone());
        captured.all_lines.push(line);
        captured.events.push(EventRecord {
            target: target.to_owned(),
            span,
            level,
            fields,
        });
    }

    fn enter(&self, id: &tracing::span::Id) {
        ENTERED.with(|stack| stack.borrow_mut().push(id.into_u64()));
    }

    fn exit(&self, _: &tracing::span::Id) {
        ENTERED.with(|stack| stack.borrow_mut().pop());
    }
}

fn take_step() -> (
    Vec<SpanRecord>,
    Vec<EventRecord>,
    Vec<DiagnosticRecord>,
    Vec<String>,
) {
    let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    let ids = std::mem::take(&mut captured.yard_span_ids);
    let spans = ids
        .into_iter()
        .filter_map(|id| captured.spans_by_id.get(&id).cloned())
        .collect();
    let events = std::mem::take(&mut captured.events);
    let diagnostics = std::mem::take(&mut captured.diagnostics);
    let step_lines = std::mem::take(&mut captured.step_lines);
    (spans, events, diagnostics, step_lines)
}

#[test]
fn websocket_connection_group_levels_and_privacy() {
    log::set_logger(&Diagnostics).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    tracing::subscriber::set_global_default(Trace).unwrap();

    let first_frame = encode_server_text_frame(SECRET_FRAME_BODY.as_bytes());
    let frame_server = first_frame.clone();
    let redirect_location =
        format!("wss://example.test/{SECRET_REDIRECT_LOC}?{SECRET_REDIRECT_QUERY}");
    let server = WsServer::start(move |req, stream| {
        if req.target.starts_with("/redirect") {
            write_http_response(
                stream,
                "302 Found",
                &[("Location", redirect_location.as_str())],
                b"",
            );
            return;
        }
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(
            stream,
            key,
            &[
                ("Sec-WebSocket-Protocol", SECRET_OK_SUBPROTO),
                (SECRET_RESP_HDR_NAME, SECRET_RESP_HDR_VAL),
            ],
            &frame_server,
        );
    });

    let client = HttpClient::new("WsLogTest/1.0", &NetworkSettings::default())
        .unwrap()
        .for_caller("chat-ext");
    let cap = LoopbackCapability::new(server.addr).unwrap();
    let mut error_strings = Vec::new();

    // 1. Successful upgrade opens `websocket-connection{caller, host}` with no WARN/ERROR.
    take_step();
    let mut upgraded = block_on(
        client.upgrade_websocket(
            WebSocketOptions::new(format!(
                "ws://{}/{SECRET_OK_PATH}?{SECRET_OK_QUERY}",
                server.addr
            ))
            .loopback(cap.clone())
            .authorization(format!("Bearer {SECRET_OK_AUTH}"))
            .header(SECRET_OK_HDR_NAME, SECRET_OK_HDR_VAL)
            .subprotocol(SECRET_OK_SUBPROTO),
        ),
    )
    .expect("loopback upgrade must succeed");
    let got = block_on(read_exact_upgraded(&mut upgraded, first_frame.len())).unwrap();
    assert_eq!(got, first_frame);
    drop(upgraded);

    let (spans, events, diags, _) = take_step();
    let ws_spans: Vec<_> = spans
        .iter()
        .filter(|s| s.name == "websocket-connection")
        .collect();
    assert_eq!(
        ws_spans.len(),
        1,
        "expected one `websocket-connection` span for successful open: {spans:#?}"
    );
    assert_eq!(ws_spans[0].level, tracing::Level::INFO);
    assert!(
        ws_spans[0].fields.contains("caller=chat-ext")
            && ws_spans[0].fields.contains("host=127.0.0.1"),
        "`websocket-connection` missing caller or host: {:?}",
        ws_spans[0]
    );
    assert!(
        diags
            .iter()
            .all(|d| d.level != log::Level::Warn && d.level != log::Level::Error),
        "successful upgrade must not log diagnostic WARN/ERROR: {diags:#?}"
    );
    assert!(
        events
            .iter()
            .all(|e| e.level != tracing::Level::WARN && e.level != tracing::Level::ERROR),
        "successful upgrade must not emit trace WARN/ERROR: {events:#?}"
    );

    // 2. Policy refusal (disallowed `ws:` without capability) opens `websocket-connection`
    //    and logs an `info` event with a fixed reason, never WARN or ERROR.
    take_step();
    let refused_scheme = block_on(
        client.upgrade_websocket(
            WebSocketOptions::new(format!(
                "ws://{}/{SECRET_REFUSED_PATH}?{SECRET_REFUSED_QUERY}",
                server.addr
            ))
            .authorization(format!("Bearer {SECRET_REFUSED_AUTH}")),
        ),
    )
    .err()
    .expect("ws:// without capability must be refused");
    assert_eq!(refused_scheme, WebSocketError::DisallowedScheme);
    error_strings.push(format!("{refused_scheme} | {refused_scheme:?}"));

    let (spans, events, diags, _) = take_step();
    let ws_spans: Vec<_> = spans
        .iter()
        .filter(|s| s.name == "websocket-connection")
        .collect();
    assert_eq!(
        ws_spans.len(),
        1,
        "expected one `websocket-connection` span for refused scheme: {spans:#?}"
    );
    assert!(
        ws_spans[0].fields.contains("caller=chat-ext")
            && ws_spans[0].fields.contains("host=127.0.0.1"),
        "`websocket-connection` missing caller or host on refusal: {:?}",
        ws_spans[0]
    );
    assert!(
        events.iter().any(|e| {
            e.target.starts_with("yard_http")
                && e.span
                    .as_deref()
                    .is_some_and(|s| s.starts_with("websocket-connection"))
                && e.level == tracing::Level::INFO
                && !e.fields.trim().is_empty()
        }),
        "expected INFO refusal reason inside `websocket-connection`: {events:#?}"
    );
    assert!(
        diags
            .iter()
            .all(|d| d.level != log::Level::Warn && d.level != log::Level::Error),
        "expected refusal must not log diagnostic WARN/ERROR: {diags:#?}"
    );
    assert!(
        events
            .iter()
            .all(|e| e.level != tracing::Level::WARN && e.level != tracing::Level::ERROR),
        "expected refusal must not emit trace WARN/ERROR: {events:#?}"
    );

    // 3. Forbidden header (`Cookie`) and 302 redirect (with secret `Location`) also log `info`
    //    refusals, never WARN/ERROR, and `reqwest`'s debug redirect line never leaks `Location`.
    take_step();
    let refused_header = block_on(
        client.upgrade_websocket(
            WebSocketOptions::new(format!(
                "ws://{}/{SECRET_REFUSED_PATH}?{SECRET_REFUSED_QUERY}",
                server.addr
            ))
            .loopback(cap.clone())
            .header("Cookie", SECRET_REFUSED_COOKIE),
        ),
    )
    .err()
    .expect("Cookie header must be refused");
    assert_eq!(refused_header, WebSocketError::DisallowedHeader);
    error_strings.push(format!("{refused_header} | {refused_header:?}"));
    let (spans, events, diags, _) = take_step();
    assert!(spans.iter().any(|s| s.name == "websocket-connection"));
    assert!(events.iter().any(|e| {
        e.target.starts_with("yard_http")
            && e.level == tracing::Level::INFO
            && !e.fields.trim().is_empty()
    }));
    assert!(
        diags
            .iter()
            .all(|d| d.level != log::Level::Warn && d.level != log::Level::Error)
    );
    assert!(
        events
            .iter()
            .all(|e| e.level != tracing::Level::WARN && e.level != tracing::Level::ERROR)
    );

    take_step();
    let refused_redirect = block_on(
        client.upgrade_websocket(
            WebSocketOptions::new(format!(
                "ws://{}/redirect/{SECRET_REFUSED_PATH}?{SECRET_REFUSED_QUERY}",
                server.addr
            ))
            .loopback(cap),
        ),
    )
    .err()
    .expect("302 redirect must be refused");
    assert_eq!(refused_redirect, WebSocketError::RedirectRefused(302));
    error_strings.push(format!("{refused_redirect} | {refused_redirect:?}"));
    let (spans, events, diags, _) = take_step();
    assert!(spans.iter().any(|s| s.name == "websocket-connection"));
    assert!(events.iter().any(|e| {
        e.target.starts_with("yard_http")
            && e.level == tracing::Level::INFO
            && !e.fields.trim().is_empty()
    }));
    assert!(
        diags
            .iter()
            .all(|d| d.level != log::Level::Warn && d.level != log::Level::Error)
    );
    assert!(
        events
            .iter()
            .all(|e| e.level != tracing::Level::WARN && e.level != tracing::Level::ERROR)
    );

    // 4. URL without a host still opens `websocket-connection` with empty host and logs `info`.
    take_step();
    let no_host = block_on(client.upgrade_websocket(WebSocketOptions::new(format!(
        "wss:///{SECRET_REFUSED_PATH}?{SECRET_REFUSED_QUERY}"
    ))))
    .err()
    .expect("URL without host must be refused");
    assert_eq!(no_host, WebSocketError::InvalidUrl);
    error_strings.push(format!("{no_host} | {no_host:?}"));
    let (spans, events, diags, _) = take_step();
    assert!(
        spans
            .iter()
            .any(|s| s.name == "websocket-connection" && s.fields.contains("caller=chat-ext")),
        "missing-host URL must still open `websocket-connection`: {spans:#?}"
    );
    assert!(
        events
            .iter()
            .any(|e| e.target.starts_with("yard_http") && e.level == tracing::Level::INFO)
    );
    assert!(
        diags
            .iter()
            .all(|d| d.level != log::Level::Warn && d.level != log::Level::Error)
    );
    assert!(
        events
            .iter()
            .all(|e| e.level != tracing::Level::WARN && e.level != tracing::Level::ERROR)
    );

    // 5. Transport/proxy failure with proxy credentials logs sanitized WARN (never ERROR)
    //    and leaks neither proxy credentials nor URL/header secrets.
    let unused = TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_addr = unused.local_addr().unwrap();
    drop(unused);

    take_step();
    let proxied_client = HttpClient::new(
        "WsProxyLogTest/1.0",
        &NetworkSettings {
            proxy: Some(format!(
                "http://{SECRET_PROXY_USER}:{SECRET_PROXY_PASS}@{closed_addr}"
            )),
            ..Default::default()
        },
    )
    .unwrap()
    .for_caller("chat-ext");
    let failed = block_on(
        proxied_client.upgrade_websocket(
            WebSocketOptions::new(format!(
                "wss://{closed_addr}/{SECRET_FAIL_PATH}?{SECRET_FAIL_QUERY}"
            ))
            .authorization(format!("Bearer {SECRET_FAIL_AUTH}")),
        ),
    )
    .err()
    .expect("closed proxy must fail the upgrade");
    assert!(
        matches!(failed, WebSocketError::Proxy | WebSocketError::Transport),
        "expected Proxy or Transport failure, got: {failed:?}"
    );
    error_strings.push(format!("{failed} | {failed:?}"));

    let (spans, events, diags, _) = take_step();
    assert!(
        spans.iter().any(|s| {
            s.name == "websocket-connection"
                && s.fields.contains("caller=chat-ext")
                && s.fields.contains("host=127.0.0.1")
        }),
        "failed open must record `websocket-connection{{caller, host}}`: {spans:#?}"
    );
    assert!(
        diags.iter().any(|d| d.level == log::Level::Warn),
        "transport/proxy failure must log a diagnostic WARN: {diags:#?}"
    );
    assert!(
        diags.iter().all(|d| d.level != log::Level::Error),
        "transport/proxy failure must never log diagnostic ERROR: {diags:#?}"
    );
    assert!(
        events.iter().all(|e| e.level != tracing::Level::ERROR),
        "transport/proxy failure must never emit trace ERROR: {events:#?}"
    );

    // 6. Untrusted TLS certificate through production filtering:
    //    exactly ONE sanitized WARN and ZERO ERROR in BOTH channels, with no raw
    //    certificate verification error text.
    let tls_server = TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], |req, stream| {
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(stream, key, &[], &[]);
    });

    take_step();
    let tls_err = block_on(
        client.upgrade_websocket(
            WebSocketOptions::new(format!(
                "wss://{}/{SECRET_TLS_PATH}?{SECRET_TLS_QUERY}",
                tls_server.addr
            ))
            .authorization(format!("Bearer {SECRET_TLS_AUTH}")),
        ),
    )
    .err()
    .expect("untrusted TLS certificate must fail the upgrade");
    assert_eq!(tls_err, WebSocketError::Tls);
    let tls_err_rendered = format!("{tls_err} | {tls_err:?}");
    error_strings.push(tls_err_rendered.clone());

    let (spans, events, diags, tls_step_lines) = take_step();
    assert!(
        spans.iter().any(|s| {
            s.name == "websocket-connection"
                && s.fields.contains("caller=chat-ext")
                && s.fields.contains("host=127.0.0.1")
        }),
        "untrusted TLS open must record `websocket-connection{{caller, host}}`: {spans:#?}"
    );

    let diag_warns: Vec<_> = diags
        .iter()
        .filter(|d| d.level == log::Level::Warn)
        .collect();
    assert_eq!(
        diag_warns.len(),
        1,
        "untrusted certificate must emit exactly one diagnostic WARN: {diags:#?}"
    );
    assert!(
        diag_warns[0].target.starts_with("yard_http"),
        "expected untrusted certificate WARN from yard_http, got: {:?}",
        diag_warns[0]
    );
    assert_eq!(diag_warns[0].message, "WebSocket TLS handshake failed");
    let diag_errors: Vec<_> = diags
        .iter()
        .filter(|d| d.level == log::Level::Error)
        .collect();
    assert!(
        diag_errors.is_empty(),
        "untrusted certificate must emit zero diagnostic ERROR: {diags:#?}"
    );

    let trace_warns: Vec<_> = events
        .iter()
        .filter(|e| e.level == tracing::Level::WARN)
        .collect();
    assert_eq!(
        trace_warns.len(),
        1,
        "untrusted certificate must emit exactly one trace WARN: {events:#?}"
    );
    assert!(
        trace_warns[0]
            .fields
            .contains("WebSocket TLS handshake failed"),
        "trace WARN must carry the sanitized TLS message: {:?}",
        trace_warns[0]
    );
    let trace_errors: Vec<_> = events
        .iter()
        .filter(|e| e.level == tracing::Level::ERROR)
        .collect();
    assert!(
        trace_errors.is_empty(),
        "untrusted certificate must emit zero trace ERROR: {events:#?}"
    );

    let mut tls_lines_lower: Vec<String> = tls_step_lines
        .iter()
        .map(|line| line.to_ascii_lowercase())
        .collect();
    tls_lines_lower.push(tls_err_rendered.to_ascii_lowercase());
    for raw_tls_needle in [
        "unknownissuer",
        "invalidcertificate",
        "sectrust",
        "certificate",
        "yard test root ca",
        "self-signed",
        "untrusted",
        "webpki",
        "x509",
        "osstatus",
        "errsec",
        "verify",
        "http stack error",
        "http stack warning",
    ] {
        assert!(
            tls_lines_lower
                .iter()
                .all(|line| !line.contains(raw_tls_needle)),
            "untrusted TLS log or error leaked raw verifier text ({raw_tls_needle}): {tls_step_lines:#?}"
        );
    }

    // 7. Privacy sweep across every captured log/trace line and every formatted error.
    let mut all_captured = CAPTURED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .all_lines
        .clone();
    all_captured.extend(error_strings);
    let lowered: Vec<String> = all_captured
        .iter()
        .map(|entry| entry.to_ascii_lowercase())
        .collect();

    for needle in [
        SECRET_OK_PATH,
        SECRET_OK_QUERY,
        SECRET_OK_AUTH,
        SECRET_OK_HDR_NAME,
        SECRET_OK_HDR_VAL,
        SECRET_OK_SUBPROTO,
        SECRET_RESP_HDR_NAME,
        SECRET_RESP_HDR_VAL,
        SECRET_FRAME_BODY,
        SECRET_REFUSED_PATH,
        SECRET_REFUSED_QUERY,
        SECRET_REFUSED_AUTH,
        SECRET_REFUSED_COOKIE,
        SECRET_REDIRECT_LOC,
        SECRET_REDIRECT_QUERY,
        SECRET_PROXY_USER,
        SECRET_PROXY_PASS,
        SECRET_FAIL_PATH,
        SECRET_FAIL_QUERY,
        SECRET_FAIL_AUTH,
        SECRET_TLS_PATH,
        SECRET_TLS_QUERY,
        SECRET_TLS_AUTH,
    ] {
        let needle_lower = needle.to_ascii_lowercase();
        assert!(
            lowered.iter().all(|entry| !entry.contains(&needle_lower)),
            "WebSocket log or error leaked sensitive data ({needle}): {all_captured:#?}"
        );
    }
}
