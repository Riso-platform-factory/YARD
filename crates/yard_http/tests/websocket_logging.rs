//! Logging groups, levels, production target filtering, and privacy for `yard_http`
//! WebSocket upgrades:
//! - opens `websocket-connection{caller, host}` for every attempt;
//! - logs expected refusals at `info` with a fixed reason (never `WARN` or `ERROR`);
//! - logs transport failures at `WARN` (never `ERROR`);
//! - through HTTP-stack and TLS-verifier filtering, an untrusted TLS certificate produces
//!   exactly one sanitized `WARN` and zero `ERROR` in both the diagnostic log and the
//!   lifecycle trace, with no raw certificate error text;
//! - never records URL path, query, redirect `Location`, request/response header names or
//!   values, subprotocols, frame payloads, or proxy credentials in any log line or error.

#[path = "support/http_trace.rs"]
mod http_trace;
#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;
#[path = "support/websocket_tls.rs"]
#[allow(dead_code)]
mod tls_support;

use http_trace::{
    assert_absent_ci, field_value, filter_groups, filter_lines, filter_records, render_filtered,
};
use std::net::TcpListener;
use support::{
    WsServer, block_on, encode_server_text_frame, read_exact_upgraded, write_101_response,
    write_http_response,
};
use tls_support::TlsWsServer;
use yard_http::{
    HttpClient, LoopbackCapability, NetworkSettings, WebSocketError, WebSocketOptions,
};
use yard_log_capture::{
    DiagnosticRecord, Trace, TraceGroup, TraceLine, capture_logs_on_all_threads,
};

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

fn take_filtered(
    trace: &Trace,
) -> (
    Vec<TraceGroup>,
    Vec<TraceLine>,
    Vec<DiagnosticRecord>,
    Vec<String>,
) {
    let groups = filter_groups(trace.groups(), false);
    let lines = filter_lines(trace.lines(), false);
    let diags = filter_records(trace.records(), false);
    let rendered = render_filtered(&groups, &lines, &diags);
    (groups, lines, diags, rendered)
}

#[test]
fn websocket_connection_group_levels_and_privacy() {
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
    let mut all_captured = Vec::new();

    // 1. Successful upgrade opens `websocket-connection{caller, host}` with no WARN/ERROR.
    capture_logs_on_all_threads(|trace| {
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

        let (spans, events, diags, rendered) = take_filtered(trace);
        all_captured.extend(rendered);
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
        assert_eq!(field_value(ws_spans[0], "caller"), Some("chat-ext"));
        assert_eq!(field_value(ws_spans[0], "host"), Some("127.0.0.1"));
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
    });

    // 2. Policy refusal (disallowed `ws:` without capability) opens `websocket-connection`
    //    and logs an `info` event with a fixed reason, never WARN or ERROR.
    capture_logs_on_all_threads(|trace| {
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

        let (spans, events, diags, rendered) = take_filtered(trace);
        all_captured.extend(rendered);
        let ws_spans: Vec<_> = spans
            .iter()
            .filter(|s| s.name == "websocket-connection")
            .collect();
        assert_eq!(
            ws_spans.len(),
            1,
            "expected one `websocket-connection` span for refused scheme: {spans:#?}"
        );
        assert_eq!(field_value(ws_spans[0], "caller"), Some("chat-ext"));
        assert_eq!(field_value(ws_spans[0], "host"), Some("127.0.0.1"));
        assert!(
            events.iter().any(|e| {
                e.target.starts_with("yard_http")
                    && e.group == Some(ws_spans[0].id)
                    && e.level == tracing::Level::INFO
                    && (!e.fields.is_empty() || !e.message.is_empty())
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
    });

    // 3. Forbidden header (`Cookie`) and 302 redirect (with secret `Location`) also log `info`
    //    refusals, never WARN/ERROR, and `reqwest`'s debug redirect line never leaks `Location`.
    capture_logs_on_all_threads(|trace| {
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
        let (spans, events, diags, rendered) = take_filtered(trace);
        all_captured.extend(rendered);
        assert!(spans.iter().any(|s| s.name == "websocket-connection"));
        assert!(events.iter().any(|e| {
            e.target.starts_with("yard_http")
                && e.level == tracing::Level::INFO
                && (!e.fields.is_empty() || !e.message.is_empty())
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
    });

    capture_logs_on_all_threads(|trace| {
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
        let (spans, events, diags, rendered) = take_filtered(trace);
        all_captured.extend(rendered);
        assert!(spans.iter().any(|s| s.name == "websocket-connection"));
        assert!(events.iter().any(|e| {
            e.target.starts_with("yard_http")
                && e.level == tracing::Level::INFO
                && (!e.fields.is_empty() || !e.message.is_empty())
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
    });

    // 4. URL without a host still opens `websocket-connection` with empty host and logs `info`.
    capture_logs_on_all_threads(|trace| {
        let no_host = block_on(client.upgrade_websocket(WebSocketOptions::new(format!(
            "wss:///{SECRET_REFUSED_PATH}?{SECRET_REFUSED_QUERY}"
        ))))
        .err()
        .expect("URL without host must be refused");
        assert_eq!(no_host, WebSocketError::InvalidUrl);
        error_strings.push(format!("{no_host} | {no_host:?}"));
        let (spans, events, diags, rendered) = take_filtered(trace);
        all_captured.extend(rendered);
        assert!(
            spans.iter().any(|s| s.name == "websocket-connection"
                && field_value(s, "caller") == Some("chat-ext")),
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
    });

    // 5. Transport/proxy failure with proxy credentials logs sanitized WARN (never ERROR)
    //    and leaks neither proxy credentials nor URL/header secrets.
    let unused = TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_addr = unused.local_addr().unwrap();
    drop(unused);

    capture_logs_on_all_threads(|trace| {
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

        let (spans, events, diags, rendered) = take_filtered(trace);
        all_captured.extend(rendered);
        assert!(
            spans.iter().any(|s| {
                s.name == "websocket-connection"
                    && field_value(s, "caller") == Some("chat-ext")
                    && field_value(s, "host") == Some("127.0.0.1")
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
    });

    // 6. Untrusted TLS certificate through production filtering:
    //    exactly ONE sanitized WARN and ZERO ERROR, with no raw certificate verification error text.
    let tls_server = TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], |req, stream| {
        let key = req.header("sec-websocket-key").unwrap();
        write_101_response(stream, key, &[], &[]);
    });

    capture_logs_on_all_threads(|trace| {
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

        let (spans, events, diags, mut tls_step_lines) = take_filtered(trace);
        all_captured.extend(tls_step_lines.clone());
        assert!(
            spans.iter().any(|s| {
                s.name == "websocket-connection"
                    && field_value(s, "caller") == Some("chat-ext")
                    && field_value(s, "host") == Some("127.0.0.1")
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
        assert!(
            trace_warns.is_empty(),
            "untrusted certificate must not emit a duplicate trace WARN: {trace_warns:#?}"
        );
        let trace_errors: Vec<_> = events
            .iter()
            .filter(|e| e.level == tracing::Level::ERROR)
            .collect();
        assert!(
            trace_errors.is_empty(),
            "untrusted certificate must emit zero trace ERROR: {events:#?}"
        );

        tls_step_lines.push(tls_err_rendered);
        assert_absent_ci(
            &tls_step_lines,
            &[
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
            ],
            "untrusted TLS log or error leaked raw verifier text",
        );
    });

    // 7. Privacy sweep across every captured log/trace line and every formatted error.
    all_captured.extend(error_strings);
    assert_absent_ci(
        &all_captured,
        &[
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
        ],
        "WebSocket log or error leaked sensitive data",
    );
}
