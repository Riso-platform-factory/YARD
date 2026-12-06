//! Records, native `tracing` events, and spans at every level from the TLS
//! verifier crates (`rustls_platform_verifier` and `rustls_native_certs`,
//! including module subpaths) are dropped from both the diagnostic log and the
//! lifecycle trace, never mark a group or phase as failed, and leave ordinary
//! YARD warnings and targets that merely share a prefix (such as
//! `rustls_platform_verifier_extra`) untouched.
//!
//! This file installs the process-wide logger and subscriber, so it holds one
//! test.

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

macro_rules! emit_tls_verifier_at_all_levels {
    ($target:literal, $tag:literal) => {
        log::error!(
            target: $target,
            "SecTrustEvaluateWithError failed: cert-err-log-error-{}",
            $tag
        );
        log::warn!(
            target: $target,
            "certificate chain rejected: cert-err-log-warn-{}",
            $tag
        );
        log::info!(
            target: $target,
            "certificate store note: cert-err-log-info-{}",
            $tag
        );
        log::debug!(
            target: $target,
            "verifying leaf certificate: cert-err-log-debug-{}",
            $tag
        );
        log::trace!(
            target: $target,
            "raw x509 subject: cert-err-log-trace-{}",
            $tag
        );
        // Exercise `Logger::log` directly in case a caller bypasses `Logger::enabled`.
        log::logger().log(
            &log::Record::builder()
                .level(log::Level::Error)
                .target($target)
                .args(format_args!(
                    "direct logger error: cert-err-log-direct-{}",
                    $tag
                ))
                .build(),
        );
        // Exercise `LifecycleLayer::on_event`'s normalized-metadata guard directly
        // (`format_trace` emits target `"log"`, which passes the layer's `filter_fn`).
        let _ = tracing_log::format_trace(
            &log::Record::builder()
                .level(log::Level::Error)
                .target($target)
                .args(format_args!(
                    "normalized bridge error: cert-err-bridge-direct-{}",
                    $tag
                ))
                .build(),
        );

        tracing::error!(
            target: $target,
            cert_error = concat!("cert-err-field-error-", $tag),
            "SecTrustEvaluateWithError failed: cert-err-trace-error-{}",
            $tag
        );
        tracing::warn!(
            target: $target,
            cert_error = concat!("cert-err-field-warn-", $tag),
            "certificate chain rejected: cert-err-trace-warn-{}",
            $tag
        );
        tracing::info!(
            target: $target,
            cert_error = concat!("cert-err-field-info-", $tag),
            "certificate store note: cert-err-trace-info-{}",
            $tag
        );
        tracing::debug!(
            target: $target,
            cert_error = concat!("cert-err-field-debug-", $tag),
            "verifying leaf certificate: cert-err-trace-debug-{}",
            $tag
        );
        tracing::trace!(
            target: $target,
            cert_error = concat!("cert-err-field-trace-", $tag),
            "raw x509 subject: cert-err-trace-trace-{}",
            $tag
        );

        {
            let _err_span = tracing::error_span!(
                target: $target,
                "verifier-error-span",
                cert_error = concat!("cert-err-span-error-", $tag)
            )
            .entered();
            let _warn_span = tracing::warn_span!(
                target: $target,
                "verifier-warn-span",
                cert_error = concat!("cert-err-span-warn-", $tag)
            )
            .entered();
            let _info_span = tracing::info_span!(
                target: $target,
                "verifier-info-span",
                cert_error = concat!("cert-err-span-info-", $tag)
            )
            .entered();
            let _debug_span = tracing::debug_span!(
                target: $target,
                "verifier-debug-span",
                cert_error = concat!("cert-err-span-debug-", $tag)
            )
            .entered();
            let _trace_span = tracing::trace_span!(
                target: $target,
                "verifier-trace-span",
                cert_error = concat!("cert-err-span-trace-", $tag)
            )
            .entered();
        }
    };
}

#[test]
fn tls_verifier_logs_and_events_are_filtered_at_every_level() {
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

    // Sanity check: trace-level logging is active in both sinks before testing drops.
    log::trace!("app-trace-visible");
    tracing::trace!("app-tracing-trace-visible");

    // Emit filtered TLS verifier records, events, and spans inside an active YARD group
    // alongside an ordinary YARD warning.
    {
        let _group = tracing::info_span!("tls-handshake", host = "example.test").entered();

        emit_tls_verifier_at_all_levels!("rustls_platform_verifier", "rpv-root");
        emit_tls_verifier_at_all_levels!(
            "rustls_platform_verifier::verification::apple",
            "rpv-apple"
        );
        emit_tls_verifier_at_all_levels!("rustls_native_certs", "rnc-root");
        emit_tls_verifier_at_all_levels!("rustls_native_certs::platform", "rnc-platform");

        log::warn!(target: "yard_http::streams", "WebSocket TLS handshake failed");
        tracing::warn!(target: "yard_http::streams", "WebSocket TLS trace warning");
    }

    // Also emit parentless TLS verifier errors directly in `app-startup` to verify
    // the phase itself is not marked failed.
    log::error!(
        target: "rustls_platform_verifier",
        "parentless cert-err-phase-log"
    );
    tracing::error!(
        target: "rustls_platform_verifier::verification::apple",
        cert_error = "parentless-cert-err-phase-field",
        "parentless cert-err-phase-trace"
    );
    log::error!(
        target: "rustls_native_certs",
        "parentless cert-err-native-log"
    );
    tracing::error!(
        target: "rustls_native_certs",
        "parentless cert-err-native-trace"
    );

    // Targets merely starting with the same letters must NOT be filtered.
    log::warn!(
        target: "rustls_platform_verifier_extra",
        "extra-verifier-log-warn"
    );
    log::debug!(
        target: "rustls_platform_verifier_extra::sub",
        "extra-verifier-sub-log-debug"
    );
    tracing::warn!(
        target: "rustls_platform_verifier_extra",
        "extra-verifier-trace-warn"
    );
    tracing::debug!(
        target: "rustls_platform_verifier_extra::sub",
        "extra-verifier-sub-trace-debug"
    );
    log::warn!(
        target: "rustls_native_certs_extra",
        "extra-native-certs-log-warn"
    );
    tracing::debug!(
        target: "rustls_native_certs_extra",
        "extra-native-certs-trace-debug"
    );

    // End `app-startup` so its `group-end` outcome is flushed to `lifecycle.jsonl`.
    yard_log::startup_finished();
    log::info!("tls-verifier-filter-done");

    let diagnostic_log = wait_for(&logs.join("sample.log"), "tls-verifier-filter-done");
    let lifecycle = wait_for(&logs.join("lifecycle.jsonl"), "tls-verifier-filter-done");

    let records: Vec<Value> = lifecycle
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();

    // 1. Sanity check: trace level really is active in both sinks.
    assert!(
        diagnostic_log.contains("app-trace-visible"),
        "expected trace logging to be enabled in diagnostic log:\n{diagnostic_log}"
    );
    assert!(
        lifecycle.contains("app-trace-visible") && lifecycle.contains("app-tracing-trace-visible"),
        "expected trace logging to be enabled in lifecycle trace:\n{lifecycle}"
    );

    // 2. None of the planted certificate error texts or verifier span names may appear
    //    in either the diagnostic log or the lifecycle trace.
    for forbidden in [
        "SecTrustEvaluateWithError",
        "cert-err-",
        "certificate chain rejected",
        "certificate store note",
        "verifying leaf certificate",
        "raw x509 subject",
        "direct logger error",
        "normalized bridge error",
        "parentless-cert-err-phase-field",
        "verifier-error-span",
        "verifier-warn-span",
        "verifier-info-span",
        "verifier-debug-span",
        "verifier-trace-span",
        "HTTP stack warning",
        "HTTP stack error",
    ] {
        assert!(
            !diagnostic_log.contains(forbidden),
            "TLS verifier text ({forbidden}) leaked into diagnostic log:\n{diagnostic_log}"
        );
        assert!(
            !lifecycle.contains(forbidden),
            "TLS verifier text ({forbidden}) leaked into lifecycle trace:\n{lifecycle}"
        );
    }

    // 3. No lifecycle line record may come from a filtered TLS verifier target, and no
    //    ERROR record may appear in either log.
    for record in &records {
        if record["kind"] == "line" {
            let target = record["target"].as_str().unwrap_or("");
            let crate_name = target.split_once("::").map_or(target, |(name, _)| name);
            assert!(
                !matches!(
                    crate_name,
                    "rustls_platform_verifier" | "rustls_native_certs"
                ),
                "filtered TLS verifier target `{target}` reached lifecycle trace:\n{lifecycle}"
            );
            assert_ne!(
                record["level"], "ERROR",
                "unexpected ERROR line in lifecycle trace:\n{lifecycle}"
            );
        }
    }
    assert!(
        !diagnostic_log.lines().any(|line| line.contains("ERROR")),
        "unexpected ERROR line in diagnostic log:\n{diagnostic_log}"
    );

    // 4. Verifier spans created no groups, and every closed group (including
    //    `tls-handshake` and `app-startup`) ended with `success`, never failed.
    let group_starts: Vec<(&str, u64)> = records
        .iter()
        .filter(|record| record["kind"] == "group-start")
        .map(|record| {
            (
                record["name"].as_str().unwrap(),
                record["id"].as_u64().unwrap(),
            )
        })
        .collect();
    let group_names: Vec<&str> = group_starts.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        group_names,
        vec!["app-startup", "log-open", "tls-handshake", "app-running"],
        "unexpected `group-start` records in lifecycle trace:\n{lifecycle}"
    );

    let group_id = |wanted: &str| {
        group_starts
            .iter()
            .find_map(|(name, id)| (*name == wanted).then_some(*id))
            .unwrap_or_else(|| panic!("missing group `{wanted}` in:\n{lifecycle}"))
    };
    let group_outcome = |id: u64| {
        records
            .iter()
            .find_map(|record| {
                (record["kind"] == "group-end" && record["id"].as_u64() == Some(id))
                    .then(|| record["outcome"].as_str().unwrap().to_owned())
            })
            .unwrap_or_else(|| panic!("missing `group-end` for id {id} in:\n{lifecycle}"))
    };

    let tls_group_id = group_id("tls-handshake");
    let startup_group_id = group_id("app-startup");
    let log_open_group_id = group_id("log-open");
    assert_eq!(
        group_outcome(tls_group_id),
        "success",
        "`tls-handshake` must not be marked failed:\n{lifecycle}"
    );
    assert_eq!(
        group_outcome(startup_group_id),
        "success",
        "`app-startup` must not be marked failed:\n{lifecycle}"
    );
    assert_eq!(
        group_outcome(log_open_group_id),
        "success",
        "`log-open` must end with success:\n{lifecycle}"
    );
    assert!(
        records
            .iter()
            .filter(|record| record["kind"] == "group-end")
            .all(|record| record["outcome"] == "success"),
        "no group may be marked failed in lifecycle trace:\n{lifecycle}"
    );

    // 5. Ordinary YARD WARN from another target in the same run is untouched, and
    //    no extra/rewritten WARN was produced by the filtered TLS verifier targets.
    let diagnostic_warns: Vec<&str> = diagnostic_log
        .lines()
        .filter(|line| line.contains("WARN"))
        .collect();
    assert_eq!(
        diagnostic_warns.len(),
        3,
        "expected only the 3 non-verifier WARN lines in diagnostic log:\n{diagnostic_log}"
    );
    assert!(
        diagnostic_warns
            .iter()
            .any(|line| line.contains("WebSocket TLS handshake failed")),
        "ordinary YARD WARN must reach diagnostic log untouched:\n{diagnostic_log}"
    );
    assert!(
        !diagnostic_log.contains("WebSocket TLS trace warning"),
        "native tracing WARN must not leak into diagnostic log:\n{diagnostic_log}"
    );
    let tls_group_warns: Vec<&Value> = records
        .iter()
        .filter(|record| {
            record["kind"] == "line"
                && record["group"].as_u64() == Some(tls_group_id)
                && record["level"] == "WARN"
        })
        .collect();
    assert_eq!(
        tls_group_warns.len(),
        2,
        "expected only the 2 ordinary YARD WARN lines inside `tls-handshake`:\n{lifecycle}"
    );
    assert!(
        tls_group_warns.iter().any(|record| {
            record["target"] == "yard_http::streams"
                && record["message"] == "WebSocket TLS handshake failed"
        }),
        "ordinary YARD `log::warn!` must reach lifecycle trace untouched:\n{lifecycle}"
    );
    assert!(
        tls_group_warns.iter().any(|record| {
            record["target"] == "yard_http::streams"
                && record["message"] == "WebSocket TLS trace warning"
        }),
        "ordinary YARD `tracing::warn!` must reach lifecycle trace untouched:\n{lifecycle}"
    );
    let lifecycle_warns = records
        .iter()
        .filter(|record| record["kind"] == "line" && record["level"] == "WARN")
        .count();
    assert_eq!(
        lifecycle_warns, 5,
        "expected only the 5 non-verifier WARN lines in lifecycle trace:\n{lifecycle}"
    );

    // 6. Targets merely starting with the same letters are NOT filtered.
    for (target, level, message) in [
        (
            "rustls_platform_verifier_extra",
            "WARN",
            "extra-verifier-log-warn",
        ),
        (
            "rustls_platform_verifier_extra::sub",
            "DEBUG",
            "extra-verifier-sub-log-debug",
        ),
        (
            "rustls_native_certs_extra",
            "WARN",
            "extra-native-certs-log-warn",
        ),
    ] {
        assert!(
            diagnostic_log
                .lines()
                .any(|line| line.contains(level) && line.contains(message)),
            "prefix-similar target `{target}` ({message}) must reach diagnostic log:\n{diagnostic_log}"
        );
        assert!(
            records.iter().any(|record| {
                record["kind"] == "line"
                    && record["level"] == level
                    && record["target"] == target
                    && record["message"] == message
            }),
            "prefix-similar `log` target `{target}` ({message}) must reach lifecycle trace:\n{lifecycle}"
        );
    }

    for (target, level, message) in [
        (
            "rustls_platform_verifier_extra",
            "WARN",
            "extra-verifier-trace-warn",
        ),
        (
            "rustls_platform_verifier_extra::sub",
            "DEBUG",
            "extra-verifier-sub-trace-debug",
        ),
        (
            "rustls_native_certs_extra",
            "DEBUG",
            "extra-native-certs-trace-debug",
        ),
    ] {
        assert!(
            records.iter().any(|record| {
                record["kind"] == "line"
                    && record["level"] == level
                    && record["target"] == target
                    && record["message"] == message
            }),
            "prefix-similar `tracing` target `{target}` ({message}) must reach lifecycle trace:\n{lifecycle}"
        );
    }
}
