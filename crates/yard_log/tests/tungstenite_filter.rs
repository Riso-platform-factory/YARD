//! Records and native `tracing` events/spans below `WARN` from `tungstenite` and
//! `tokio_tungstenite` (including module subpaths) are dropped from both the
//! diagnostic log and the lifecycle trace, `WARN` and `ERROR` are redacted to
//! `HTTP stack warning` / `HTTP stack error` without their original text or fields,
//! and targets that merely share a prefix (`tungstenite_extra`,
//! `tokio_tungstenite_extra`) are untouched.
//!
//! This file installs the process-wide logger and subscriber, so it holds one test.

use serde_json::Value;
use std::{path::Path, time::Duration};

/// Waits until the file holds `text`, and returns its content.
fn wait_for(path: &Path, text: &str) -> String {
    for _ in 0..200 {
        if let Ok(content) = std::fs::read_to_string(path)
            && content.contains(text)
        {
            return content;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{} never held {text:?}", path.display());
}

#[test]
fn tungstenite_targets_are_filtered_and_redacted_like_http_stack() {
    let home = tempfile::tempdir().unwrap();
    // SAFETY: this file holds one test, and it has started no thread yet.
    unsafe {
        std::env::set_var("SAMPLE_LIFECYCLE", "trace");
        std::env::set_var("SAMPLE_LOG", "trace");
    }
    yard_log::start(yard_product::Product {
        name: "sample",
        version: "9.9.9",
        identifier: "com.example.sample",
    });

    let logs = home.path().join("logs");
    yard_log::open_files(&logs);

    // `log` records below WARN from `tungstenite` and `tokio_tungstenite` must be dropped.
    log::trace!(
        target: "tungstenite::handshake::client",
        "Client handshake request: Authorization: Bearer secret-tungstenite-trace"
    );
    log::debug!(
        target: "tungstenite::protocol::frame",
        "received frame payload secret-tungstenite-debug"
    );
    log::info!(
        target: "tungstenite",
        "connected with secret-tungstenite-info"
    );
    log::trace!(
        target: "tokio_tungstenite",
        "poll_next secret-tokio-tungstenite-trace"
    );
    log::debug!(
        target: "tokio_tungstenite::compat",
        "compat buffer secret-tokio-tungstenite-debug"
    );
    log::info!(
        target: "tokio_tungstenite::stream",
        "stream info secret-tokio-tungstenite-info"
    );

    // Native `tracing` events and spans below WARN from `tungstenite` / `tokio_tungstenite`
    // must also be dropped.
    tracing::trace!(
        target: "tungstenite::protocol",
        payload = "secret-tracing-tungstenite-trace",
        "raw ws frame secret-tracing-tungstenite-trace-msg"
    );
    tracing::debug!(
        target: "tokio_tungstenite::compat",
        reason = "secret-tracing-tokio-tungstenite-debug",
        "raw ws debug secret-tracing-tokio-tungstenite-debug-msg"
    );
    {
        let _span = tracing::debug_span!(
            target: "tungstenite::protocol",
            "tungstenite-debug-span",
            body = "secret-tungstenite-span"
        )
        .entered();
        tracing::info!(
            target: "tungstenite::protocol",
            "inside span secret-tungstenite-inner"
        );
    }
    {
        let _span = tracing::info_span!(
            target: "tokio_tungstenite",
            "tokio-tungstenite-info-span",
            body = "secret-tokio-tungstenite-span"
        )
        .entered();
    }

    // WARN and ERROR from `tungstenite` / `tokio_tungstenite` must be redacted to
    // `HTTP stack warning` / `HTTP stack error`, never leaking their original message or fields.
    log::warn!(
        target: "tungstenite::protocol",
        "close reason leak: secret-tungstenite-log-warn"
    );
    tracing::warn!(
        target: "tokio_tungstenite::stream",
        payload = "secret-tokio-tungstenite-tracing-warn-field",
        "frame text leak: secret-tokio-tungstenite-tracing-warn-msg"
    );
    log::error!(
        target: "tungstenite::handshake::client",
        "handshake header leak: secret-tungstenite-log-error"
    );

    // Targets that merely share a prefix must NOT be filtered.
    log::debug!(target: "tungstenite_extra", "tungstenite-extra-log-visible");
    tracing::debug!(
        target: "tokio_tungstenite_extra::sub",
        "tokio-tungstenite-extra-tracing-visible"
    );

    log::info!("tungstenite-filter-done");

    let diagnostic_log = wait_for(&logs.join("sample.log"), "tungstenite-filter-done");
    let lifecycle = wait_for(&logs.join("lifecycle.jsonl"), "tungstenite-filter-done");

    let records: Vec<Value> = lifecycle
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();

    for dropped in [
        "secret-tungstenite-trace",
        "secret-tungstenite-debug",
        "secret-tungstenite-info",
        "secret-tokio-tungstenite-trace",
        "secret-tokio-tungstenite-debug",
        "secret-tokio-tungstenite-info",
        "secret-tracing-tungstenite-trace",
        "secret-tracing-tungstenite-trace-msg",
        "secret-tracing-tokio-tungstenite-debug",
        "secret-tracing-tokio-tungstenite-debug-msg",
        "tungstenite-debug-span",
        "secret-tungstenite-span",
        "secret-tungstenite-inner",
        "tokio-tungstenite-info-span",
        "secret-tokio-tungstenite-span",
        "secret-tungstenite-log-warn",
        "secret-tokio-tungstenite-tracing-warn-field",
        "secret-tokio-tungstenite-tracing-warn-msg",
        "secret-tungstenite-log-error",
    ] {
        assert!(
            !diagnostic_log.contains(dropped),
            "tungstenite filtered/redacted item ({dropped}) leaked into diagnostic log:\n{diagnostic_log}"
        );
        assert!(
            !lifecycle.contains(dropped),
            "tungstenite filtered/redacted item ({dropped}) leaked into lifecycle trace:\n{lifecycle}"
        );
    }

    // Below-WARN spans from tungstenite must not open lifecycle groups.
    let group_starts: Vec<&str> = records
        .iter()
        .filter(|record| record["kind"] == "group-start")
        .filter_map(|record| record["name"].as_str())
        .collect();
    assert_eq!(
        group_starts,
        vec!["app-startup", "log-open"],
        "unexpected `group-start` records in lifecycle trace:\n{lifecycle}"
    );

    // Exact count of redacted WARN (2) and ERROR (1) lines in both sinks.
    let lifecycle_warns = records
        .iter()
        .filter(|record| {
            record["kind"] == "line"
                && record["level"] == "WARN"
                && record["message"] == "HTTP stack warning"
        })
        .count();
    assert_eq!(
        lifecycle_warns, 2,
        "expected exactly 2 redacted WARN lines in lifecycle trace:\n{lifecycle}"
    );
    let diag_warns = diagnostic_log
        .lines()
        .filter(|line| line.contains("WARN") && line.contains("HTTP stack warning"))
        .count();
    assert_eq!(
        diag_warns, 2,
        "expected exactly 2 redacted WARN lines in diagnostic log:\n{diagnostic_log}"
    );

    let lifecycle_errors = records
        .iter()
        .filter(|record| {
            record["kind"] == "line"
                && record["level"] == "ERROR"
                && record["message"] == "HTTP stack error"
        })
        .count();
    assert_eq!(
        lifecycle_errors, 1,
        "expected exactly 1 redacted ERROR line in lifecycle trace:\n{lifecycle}"
    );
    let diag_errors = diagnostic_log
        .lines()
        .filter(|line| line.contains("ERROR") && line.contains("HTTP stack error"))
        .count();
    assert_eq!(
        diag_errors, 1,
        "expected exactly 1 redacted ERROR line in diagnostic log:\n{diagnostic_log}"
    );

    // Prefix-sharing non-tungstenite targets must still appear.
    assert!(
        diagnostic_log.contains("tungstenite-extra-log-visible"),
        "non-tungstenite target `tungstenite_extra` must reach diagnostic log:\n{diagnostic_log}"
    );
    assert!(
        records.iter().any(|record| {
            record["kind"] == "line"
                && record["level"] == "DEBUG"
                && record["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("tokio-tungstenite-extra-tracing-visible"))
        }),
        "non-tungstenite target `tokio_tungstenite_extra` must reach lifecycle trace:\n{lifecycle}"
    );
}
