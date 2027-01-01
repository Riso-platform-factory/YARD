//! Logging contract tests for stream route fallback:
//! - A route given up for the next one logs one `WARN` with a fixed text inside
//!   `sse-connect` (for SSE) or `websocket-connection` (for WebSocket), with no
//!   host, IP address, port, or URL.
//! - The failure of the whole attempt is logged once, as today.

#![cfg(feature = "test-support")]

#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;
#[path = "support/websocket_tls.rs"]
#[allow(dead_code)]
mod tls_support;

use std::{sync::Arc, time::Duration};
use support::{ConnectProxy, block_on, write_http_response};
use tls_support::TlsWsServer;
use yard_http::{
    EventStreamError, EventStreamOptions, HttpClient, NetworkSettings, WebSocketError,
    WebSocketOptions, http_client::Url,
};
use yard_log_capture::{DiagnosticRecord, TraceGroup, TraceLine, capture_logs_on_all_threads};

const SECRET_PATH: &str = "secret-route-log-path-71";
const SECRET_QUERY: &str = "token=secret-route-log-query-72";

fn client_with_routes(routes: Vec<String>) -> HttpClient {
    let resolver = Arc::new(move |_url: &Url| Ok(routes.clone()));
    HttpClient::new("StreamRouteLogTest/1.0", &NetworkSettings::default())
        .unwrap()
        .with_proxy_resolver_for_test(resolver)
}

fn assert_no_private_route_text(
    lines: &[TraceLine],
    diagnostics: &[DiagnosticRecord],
    forbidden: &[String],
    context: &str,
) {
    for line in lines {
        if line.level == tracing::Level::WARN || line.level == tracing::Level::ERROR {
            let combined = format!("{} {:?}", line.message, line.fields);
            for secret in forbidden {
                assert!(
                    !combined.contains(secret.as_str()),
                    "{context}: WARN/ERROR event leaked {secret:?}: {line:?}"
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
    groups: &[TraceGroup],
    lines: &[TraceLine],
    diagnostics: &[DiagnosticRecord],
    expected_span: &str,
    expected_attempt_warn: &str,
    forbidden: &[String],
    context: &str,
) {
    assert_no_private_route_text(lines, diagnostics, forbidden, context);

    assert!(
        !diagnostics.iter().any(|d| d.level == log::Level::Error),
        "{context}: unexpected diagnostic ERROR: {diagnostics:#?}"
    );
    assert!(
        !lines.iter().any(|e| e.level == tracing::Level::ERROR),
        "{context}: unexpected trace ERROR: {lines:#?}"
    );

    let span_ids: Vec<u64> = groups
        .iter()
        .filter(|s| s.name == expected_span)
        .map(|s| s.id)
        .collect();
    assert!(
        !span_ids.is_empty(),
        "{context}: expected span {expected_span:?}, saw {groups:#?}"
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
    let route_warns: Vec<_> = diagnostics
        .iter()
        .filter(|d| {
            d.level == log::Level::Warn
                && d.group.is_some_and(|id| span_ids.contains(&id))
                && d.message != expected_attempt_warn
        })
        .collect();
    assert_eq!(
        route_warns.len(),
        1,
        "{context}: expected exactly one route-given-up WARN inside {expected_span:?}, got diagnostics={diagnostics:#?}"
    );
    let trace_warns: Vec<_> = lines
        .iter()
        .filter(|e| e.level == tracing::Level::WARN)
        .collect();
    assert!(
        trace_warns.is_empty(),
        "{context}: expected no duplicate trace WARN, got lines={trace_warns:#?}"
    );
}

#[test]
fn route_fallback_logs_one_sanitized_warn_inside_connect_span_and_one_attempt_failure() {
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
    capture_logs_on_all_threads(|trace| {
        let client = client_with_routes(vec![
            format!("http://{}", proxy1.addr),
            format!("http://{}", proxy2.addr),
        ]);
        let url = format!("https://{}/{}?{}", origin.addr, SECRET_PATH, SECRET_QUERY);
        let err = block_on(client.open_event_stream(EventStreamOptions::new(url)))
            .expect_err("both failing proxies must fail SSE open");
        assert_eq!(err, EventStreamError::Proxy);
        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|g| g.target.starts_with("yard_http"))
            .collect();
        let lines: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|l| l.target.starts_with("yard_http"))
            .collect();
        let diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|d| d.target.starts_with("yard_http"))
            .collect();
        assert_route_fallback_logged(
            &groups,
            &lines,
            &diagnostics,
            "sse-connect",
            "SSE proxy connection failed",
            &forbidden,
            "sse-two-routes-fail",
        );
    });

    // 2. WebSocket two-route walk: both fail -> 1 route WARN inside `websocket-connection`,
    //    1 attempt WARN.
    capture_logs_on_all_threads(|trace| {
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
        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|g| g.target.starts_with("yard_http"))
            .collect();
        let lines: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|l| l.target.starts_with("yard_http"))
            .collect();
        let diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|d| d.target.starts_with("yard_http"))
            .collect();
        assert_route_fallback_logged(
            &groups,
            &lines,
            &diagnostics,
            "websocket-connection",
            "WebSocket proxy route failed",
            &forbidden,
            "ws-two-routes-fail",
        );
    });

    // 3. SSE route 1 fails (407), route 2 reaches untrusted TLS origin -> 1 route WARN inside
    //    `sse-connect`, 1 TLS attempt WARN.
    capture_logs_on_all_threads(|trace| {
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
        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|g| g.target.starts_with("yard_http"))
            .collect();
        let lines: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|l| l.target.starts_with("yard_http"))
            .collect();
        let diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|d| d.target.starts_with("yard_http"))
            .collect();
        assert_route_fallback_logged(
            &groups,
            &lines,
            &diagnostics,
            "sse-connect",
            "SSE TLS connection failed",
            &forbidden_tls,
            "sse-route1-fail-route2-tls",
        );
    });
}
