//! Records, native `tracing` events, and spans at every level from `notify`
//! (including module subpaths such as `notify::fsevents`, `notify::inotify`,
//! `notify::windows`, and `notify::poll`) are dropped from both the diagnostic
//! log and the lifecycle trace, never mark a group or phase as failed, and
//! leave ordinary YARD warnings and targets that merely share a prefix
//! (`notify_extra`, `notify_extra::sub`) untouched.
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

macro_rules! emit_notify_at_all_levels {
    ($target:literal, $tag:literal) => {
        log::error!(
            target: $target,
            "watch error on /Users/canary-notify-user/canary-notify-folder/canary-notify-err-{}.note",
            $tag
        );
        log::warn!(
            target: $target,
            "watch warning on /Users/canary-notify-user/canary-notify-folder/canary-notify-warn-{}.note",
            $tag
        );
        log::info!(
            target: $target,
            "watch info on /Users/canary-notify-user/canary-notify-folder/canary-notify-info-{}.note",
            $tag
        );
        log::debug!(
            target: $target,
            "watch debug on /Users/canary-notify-user/canary-notify-folder/canary-notify-debug-{}.note",
            $tag
        );
        log::trace!(
            target: $target,
            "watch trace on /Users/canary-notify-user/canary-notify-folder/canary-notify-trace-{}.note",
            $tag
        );
        // Exercise `Logger::log` directly in case a caller bypasses `Logger::enabled`.
        log::logger().log(
            &log::Record::builder()
                .level(log::Level::Error)
                .target($target)
                .args(format_args!(
                    "direct logger error: canary-notify-direct-{}",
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
                    "normalized bridge error: canary-notify-bridge-{}",
                    $tag
                ))
                .build(),
        );

        tracing::error!(
            target: $target,
            path = concat!("/Users/canary-notify-user/canary-notify-field-err-", $tag),
            "notify trace error: canary-notify-trace-err-{}",
            $tag
        );
        tracing::warn!(
            target: $target,
            path = concat!("/Users/canary-notify-user/canary-notify-field-warn-", $tag),
            "notify trace warn: canary-notify-trace-warn-{}",
            $tag
        );
        tracing::info!(
            target: $target,
            path = concat!("/Users/canary-notify-user/canary-notify-field-info-", $tag),
            "notify trace info: canary-notify-trace-info-{}",
            $tag
        );
        tracing::debug!(
            target: $target,
            path = concat!("/Users/canary-notify-user/canary-notify-field-debug-", $tag),
            "notify trace debug: canary-notify-trace-debug-{}",
            $tag
        );
        tracing::trace!(
            target: $target,
            path = concat!("/Users/canary-notify-user/canary-notify-field-trace-", $tag),
            "notify trace trace: canary-notify-trace-trace-{}",
            $tag
        );

        {
            let _err_span = tracing::error_span!(
                target: $target,
                "notify-error-span",
                path = concat!("/Users/canary-notify-user/canary-notify-span-err-", $tag)
            )
            .entered();
            let _warn_span = tracing::warn_span!(
                target: $target,
                "notify-warn-span",
                path = concat!("/Users/canary-notify-user/canary-notify-span-warn-", $tag)
            )
            .entered();
            let _info_span = tracing::info_span!(
                target: $target,
                "notify-info-span",
                path = concat!("/Users/canary-notify-user/canary-notify-span-info-", $tag)
            )
            .entered();
            let _debug_span = tracing::debug_span!(
                target: $target,
                "notify-debug-span",
                path = concat!("/Users/canary-notify-user/canary-notify-span-debug-", $tag)
            )
            .entered();
            let _trace_span = tracing::trace_span!(
                target: $target,
                "notify-trace-span",
                path = concat!("/Users/canary-notify-user/canary-notify-span-trace-", $tag)
            )
            .entered();
        }
    };
}

#[test]
fn notify_logs_and_events_are_filtered_at_every_level() {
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

    // Emit filtered `notify` records, events, and spans inside an active YARD group
    // alongside ordinary YARD warnings.
    {
        let _group =
            tracing::info_span!("file-watch", extension = "notes", polling = false).entered();

        emit_notify_at_all_levels!("notify", "root");
        emit_notify_at_all_levels!("notify::fsevents", "fsevents");
        emit_notify_at_all_levels!("notify::inotify", "inotify");
        emit_notify_at_all_levels!("notify::windows", "windows");
        emit_notify_at_all_levels!("notify::poll", "poll");

        log::warn!(target: "yard_shell::file_watch", "file watcher backend warning");
        tracing::warn!(target: "yard_shell::file_watch", "file watcher trace warning");
    }

    // Also emit parentless `notify` errors directly in `app-startup` to verify
    // the phase itself is not marked failed.
    log::error!(
        target: "notify",
        "parentless canary-notify-phase-log"
    );
    tracing::error!(
        target: "notify::fsevents",
        path = "parentless-canary-notify-phase-field",
        "parentless canary-notify-phase-trace"
    );
    log::error!(
        target: "notify::inotify",
        "parentless canary-notify-inotify-log"
    );
    tracing::error!(
        target: "notify::windows",
        "parentless canary-notify-windows-trace"
    );

    // Targets merely starting with the same letters must NOT be filtered.
    log::warn!(target: "notify_extra", "extra-notify-log-warn");
    log::debug!(target: "notify_extra::sub", "extra-notify-sub-log-debug");
    tracing::warn!(target: "notify_extra", "extra-notify-trace-warn");
    tracing::debug!(target: "notify_extra::sub", "extra-notify-sub-trace-debug");

    // End `app-startup` so its `group-end` outcome is flushed to `lifecycle.jsonl`.
    yard_log::startup_finished();
    log::info!("notify-filter-done");

    let diagnostic_log = wait_for(&logs.join("sample.log"), "notify-filter-done");
    let lifecycle = wait_for(&logs.join("lifecycle.jsonl"), "notify-filter-done");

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

    // 2. None of the planted `notify` paths, messages, or span names may appear
    //    in either the diagnostic log or the lifecycle trace.
    for forbidden in [
        "canary-notify-",
        "direct logger error",
        "normalized bridge error",
        "parentless-canary-notify-phase-field",
        "notify-error-span",
        "notify-warn-span",
        "notify-info-span",
        "notify-debug-span",
        "notify-trace-span",
        "HTTP stack warning",
        "HTTP stack error",
    ] {
        assert!(
            !diagnostic_log.contains(forbidden),
            "notify text ({forbidden}) leaked into diagnostic log:\n{diagnostic_log}"
        );
        assert!(
            !lifecycle.contains(forbidden),
            "notify text ({forbidden}) leaked into lifecycle trace:\n{lifecycle}"
        );
    }

    // 3. No lifecycle line record may come from `notify` or `notify::*`, and no
    //    ERROR record may appear in either log.
    for record in &records {
        if record["kind"] == "line" {
            let target = record["target"].as_str().unwrap_or("");
            let crate_name = target.split_once("::").map_or(target, |(name, _)| name);
            assert_ne!(
                crate_name, "notify",
                "filtered notify target `{target}` reached lifecycle trace:\n{lifecycle}"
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

    // 4. `notify` spans created no groups, and every closed group (including
    //    `file-watch` and `app-startup`) ended with `success`, never failed.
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
        vec!["app-startup", "log-open", "file-watch", "app-running"],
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

    let watch_group_id = group_id("file-watch");
    let startup_group_id = group_id("app-startup");
    let log_open_group_id = group_id("log-open");
    assert_eq!(
        group_outcome(watch_group_id),
        "success",
        "`file-watch` must not be marked failed:\n{lifecycle}"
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
    //    no extra/rewritten WARN was produced by the filtered `notify` targets.
    let diagnostic_warns: Vec<&str> = diagnostic_log
        .lines()
        .filter(|line| line.contains("WARN"))
        .collect();
    assert_eq!(
        diagnostic_warns.len(),
        2,
        "expected only the 2 non-notify WARN lines in diagnostic log:\n{diagnostic_log}"
    );
    assert!(
        diagnostic_warns
            .iter()
            .any(|line| line.contains("file watcher backend warning")),
        "ordinary YARD WARN must reach diagnostic log untouched:\n{diagnostic_log}"
    );
    assert!(
        !diagnostic_log.contains("file watcher trace warning"),
        "native tracing WARN must not leak into diagnostic log:\n{diagnostic_log}"
    );

    let watch_group_warns: Vec<&Value> = records
        .iter()
        .filter(|record| {
            record["kind"] == "line"
                && record["group"].as_u64() == Some(watch_group_id)
                && record["level"] == "WARN"
        })
        .collect();
    assert_eq!(
        watch_group_warns.len(),
        2,
        "expected only the 2 ordinary YARD WARN lines inside `file-watch`:\n{lifecycle}"
    );
    assert!(
        watch_group_warns.iter().any(|record| {
            record["target"] == "yard_shell::file_watch"
                && record["message"] == "file watcher backend warning"
        }),
        "ordinary YARD `log::warn!` must reach lifecycle trace untouched:\n{lifecycle}"
    );
    assert!(
        watch_group_warns.iter().any(|record| {
            record["target"] == "yard_shell::file_watch"
                && record["message"] == "file watcher trace warning"
        }),
        "ordinary YARD `tracing::warn!` must reach lifecycle trace untouched:\n{lifecycle}"
    );

    let lifecycle_warns = records
        .iter()
        .filter(|record| record["kind"] == "line" && record["level"] == "WARN")
        .count();
    assert_eq!(
        lifecycle_warns, 4,
        "expected only the 4 non-notify WARN lines in lifecycle trace:\n{lifecycle}"
    );

    // 6. Targets merely starting with the same letters are NOT filtered.
    for (target, level, message) in [
        ("notify_extra", "WARN", "extra-notify-log-warn"),
        ("notify_extra::sub", "DEBUG", "extra-notify-sub-log-debug"),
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
        ("notify_extra", "WARN", "extra-notify-trace-warn"),
        ("notify_extra::sub", "DEBUG", "extra-notify-sub-trace-debug"),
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
