//! Span fields updated after creation with `Span::record` appear in the
//! lifecycle trace for that group, across repeated updates, child spans, and
//! worker threads, while preserving HTTP-stack redaction.
//!
//! This file installs the process-wide logger and subscriber, so it holds one
//! test.

use serde_json::Value;
use std::{path::Path, time::Duration};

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

fn group_id(records: &[Value], name: &str) -> u64 {
    records
        .iter()
        .find_map(|record| {
            (record["kind"] == "group-start" && record["name"] == name)
                .then(|| record["id"].as_u64())
                .flatten()
        })
        .unwrap_or_else(|| panic!("missing group-start for {name:?} in {records:#?}"))
}

fn field_values<'a>(records: &'a [Value], id: u64, key: &str) -> Vec<&'a Value> {
    records
        .iter()
        .filter(|record| record["id"].as_u64() == Some(id) || record["group"].as_u64() == Some(id))
        .filter_map(|record| record.get("fields")?.get(key))
        .collect()
}

#[test]
fn span_record_updates_appear_in_lifecycle_trace_for_their_group() {
    let home = tempfile::tempdir().unwrap();
    // SAFETY: this file holds one test, and it has started no thread yet.
    unsafe {
        std::env::set_var("SAMPLE_LIFECYCLE", "info");
        std::env::remove_var("SAMPLE_LOG");
    }

    yard_log::start(yard_product::Product {
        name: "sample",
        version: "9.9.9",
        identifier: "com.example.sample",
    });
    let logs = home.path().join("logs");
    yard_log::open_files(&logs);

    // 1. Basic later field updates with Span::record.
    {
        let span = tracing::info_span!(
            "record-work",
            initial = "a",
            later = tracing::field::Empty,
            count = tracing::field::Empty,
        );
        let _entered = span.enter();
        span.record("later", "recorded-value");
        span.record("count", 42_u64);
    }

    // 2. Repeated updates to the same field preserve ordering (latest wins / appears last).
    {
        let span = tracing::info_span!("repeat-work", stage = tracing::field::Empty);
        let _entered = span.enter();
        span.record("stage", "first");
        span.record("stage", "second");
    }

    // 3. Updates before and after a child span stay attached to the parent group.
    {
        let parent = tracing::info_span!(
            "parent-work",
            before_child = tracing::field::Empty,
            after_child = tracing::field::Empty,
        );
        parent.record("before_child", "before-val");
        {
            let _entered = parent.enter();
            let _child = tracing::info_span!("child-work").entered();
        }
        parent.record("after_child", "after-val");
    }

    // 4. Cross-thread Span::record updates attach to the original group.
    {
        let span = tracing::info_span!("cross-thread-work", from_worker = tracing::field::Empty);
        let worker_span = span.clone();
        std::thread::spawn(move || {
            worker_span.record("from_worker", "worker-val");
        })
        .join()
        .unwrap();
    }

    // 5. Redaction consistency: HTTP-stack spans must not leak recorded fields.
    {
        let http_span =
            tracing::warn_span!(target: "reqwest", "http-req", secret = tracing::field::Empty);
        http_span.record("secret", "do-not-leak-8");
    }

    tracing::info!("span-record-done");

    let lifecycle = wait_for(&logs.join("lifecycle.jsonl"), "span-record-done");
    let records: Vec<Value> = lifecycle
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();

    let record_work = group_id(&records, "record-work");
    assert_eq!(field_values(&records, record_work, "initial"), vec!["a"]);
    assert!(
        field_values(&records, record_work, "later")
            .iter()
            .any(|v| **v == "recorded-value"),
        "expected Span::record field `later=\"recorded-value\"` for group {record_work} in:\n{lifecycle}"
    );
    assert!(
        field_values(&records, record_work, "count")
            .iter()
            .any(|v| **v == 42),
        "expected Span::record field `count=42` for group {record_work} in:\n{lifecycle}"
    );

    let repeat_work = group_id(&records, "repeat-work");
    let stages = field_values(&records, repeat_work, "stage");
    assert_eq!(
        stages.last().copied(),
        Some(&Value::from("second")),
        "expected final recorded `stage` to be \"second\" for group {repeat_work}, got {stages:?} in:\n{lifecycle}"
    );

    let parent_work = group_id(&records, "parent-work");
    let child_work = group_id(&records, "child-work");
    assert!(
        field_values(&records, parent_work, "before_child")
            .iter()
            .any(|v| **v == "before-val"),
        "expected `before_child=\"before-val\"` on parent group {parent_work} in:\n{lifecycle}"
    );
    assert!(
        field_values(&records, parent_work, "after_child")
            .iter()
            .any(|v| **v == "after-val"),
        "expected `after_child=\"after-val\"` on parent group {parent_work} in:\n{lifecycle}"
    );
    assert!(
        field_values(&records, child_work, "before_child").is_empty()
            && field_values(&records, child_work, "after_child").is_empty(),
        "parent recorded fields must not attach to child group {child_work} in:\n{lifecycle}"
    );

    let cross_thread = group_id(&records, "cross-thread-work");
    assert!(
        field_values(&records, cross_thread, "from_worker")
            .iter()
            .any(|v| **v == "worker-val"),
        "expected cross-thread `from_worker=\"worker-val\"` for group {cross_thread} in:\n{lifecycle}"
    );

    assert!(
        !lifecycle.contains("do-not-leak-8"),
        "HTTP-stack span recorded field must stay redacted:\n{lifecycle}"
    );
}
