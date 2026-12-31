//! Tests for `yard_log::HangLog` and `yard_log::HangKind` (C3 batch 7, YARD #173 item 2).
//!
//! This file installs a process-wide `log::Log` recorder, so it holds one test.

use std::{sync::Mutex, time::Duration};
use yard_log::{HangKind, HangLog};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    level: log::Level,
    message: String,
}

static RECORDS: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

struct Recorder;

impl log::Log for Recorder {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        RECORDS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(Entry {
                level: record.level(),
                message: record.args().to_string(),
            });
    }

    fn flush(&self) {}
}

fn take_records() -> Vec<Entry> {
    let entries = std::mem::take(&mut *RECORDS.lock().unwrap_or_else(|poison| poison.into_inner()));
    for entry in &entries {
        assert_ne!(
            entry.level,
            log::Level::Error,
            "HangLog must never emit ERROR: {entry:?}"
        );
    }
    entries
}

/// Extracts the integer count following a label in a summary line, tolerating
/// separator variants such as `late_frame=2`, `late_frames=2`, `LateFrame: 2`.
fn count_after(message: &str, labels: &[&str]) -> Option<usize> {
    let lower = message.to_ascii_lowercase();
    for label in labels {
        if let Some(pos) = lower.find(label) {
            let rest = &lower[pos + label.len()..];
            let trimmed = rest.trim_start_matches([' ', ':', '=']);
            let digits: String = trimmed.chars().take_while(char::is_ascii_digit).collect();
            if !digits.is_empty() {
                return digits.parse().ok();
            }
        }
    }
    None
}

fn assert_summary_counts(
    entry: &Entry,
    threshold: usize,
    late_frame: usize,
    blocking_work: usize,
    suppressed: usize,
) {
    assert_eq!(
        entry.level,
        log::Level::Info,
        "finish must log at INFO: {entry:?}"
    );
    let msg = &entry.message;
    assert_eq!(
        count_after(msg, &["threshold"]),
        Some(threshold),
        "expected threshold count {threshold} in {msg:?}"
    );
    assert_eq!(
        count_after(msg, &["late_frame", "lateframe", "late_frames", "late"]),
        Some(late_frame),
        "expected late_frame count {late_frame} in {msg:?}"
    );
    assert_eq!(
        count_after(msg, &["blocking_work", "blockingwork", "blocking"]),
        Some(blocking_work),
        "expected blocking_work count {blocking_work} in {msg:?}"
    );
    assert_eq!(
        count_after(msg, &["suppressed"]),
        Some(suppressed),
        "expected suppressed count {suppressed} in {msg:?}"
    );
}

#[test]
fn hang_log_formats_warns_caps_suppressed_and_finishes_once() {
    log::set_logger(&Recorder).expect("install test logger");
    log::set_max_level(log::LevelFilter::Trace);

    // 1. Threshold incident during startup with 5 contributors logs at WARN with first 3 only.
    let mut hang_log = HangLog::new(10);
    let contributors = vec![
        "a/src/one.rs:1".to_owned(),
        "b/src/two.rs:2".to_owned(),
        "c/src/three.rs:3".to_owned(),
        "d/src/four.rs:4".to_owned(),
        "e/src/five.rs:5".to_owned(),
    ];
    hang_log.incident(
        HangKind::Threshold,
        true,
        Duration::from_millis(5432),
        &contributors,
    );
    let records = take_records();
    assert_eq!(records.len(), 1, "expected one WARN: {records:?}");
    assert_eq!(records[0].level, log::Level::Warn);
    let msg = &records[0].message;
    assert!(
        msg.contains("stall_ms=5432"),
        "missing stall_ms=5432 in {msg:?}"
    );
    assert!(
        msg.contains("phase=startup"),
        "missing phase=startup in {msg:?}"
    );
    for expected in ["a/src/one.rs:1", "b/src/two.rs:2", "c/src/three.rs:3"] {
        assert!(
            msg.contains(expected),
            "missing contributor {expected:?} in {msg:?}"
        );
    }
    for extra in ["d/src/four.rs:4", "e/src/five.rs:5"] {
        assert!(
            !msg.contains(extra),
            "must cap contributors at 3, found {extra:?} in {msg:?}"
        );
    }
    hang_log.finish();
    let records = take_records();
    assert_eq!(records.len(), 1, "expected one finish INFO: {records:?}");
    assert_summary_counts(&records[0], 1, 0, 0, 0);

    // 2. Steady phase and fewer than 3 contributors (and zero contributors).
    let mut hang_log = HangLog::new(10);
    hang_log.incident(
        HangKind::Threshold,
        false,
        Duration::from_millis(125),
        &["yard_ui/src/list.rs:42".to_owned()],
    );
    hang_log.incident(HangKind::Threshold, false, Duration::from_millis(200), &[]);
    let records = take_records();
    assert_eq!(records.len(), 2, "expected two WARNs: {records:?}");
    assert!(records[0].message.contains("stall_ms=125"));
    assert!(records[0].message.contains("phase=steady"));
    assert!(records[0].message.contains("yard_ui/src/list.rs:42"));
    assert!(records[1].message.contains("stall_ms=200"));
    assert!(records[1].message.contains("phase=steady"));

    // 3. LateFrame and BlockingWork write nothing immediately.
    hang_log.incident(HangKind::LateFrame, false, Duration::from_millis(30), &[]);
    hang_log.incident(
        HangKind::BlockingWork,
        false,
        Duration::from_millis(45),
        &[],
    );
    assert!(
        take_records().is_empty(),
        "LateFrame and BlockingWork must not log at once"
    );

    hang_log.finish();
    let records = take_records();
    assert_eq!(records.len(), 1);
    assert_summary_counts(&records[0], 2, 1, 1, 0);

    // 4. Cap at max_warnings: further Threshold incidents are silent and counted as suppressed.
    let mut hang_log = HangLog::new(2);
    for ms in [100, 200, 300, 400, 500] {
        hang_log.incident(HangKind::Threshold, false, Duration::from_millis(ms), &[]);
    }
    hang_log.incident(HangKind::LateFrame, false, Duration::from_millis(20), &[]);
    hang_log.incident(HangKind::LateFrame, false, Duration::from_millis(25), &[]);
    hang_log.incident(HangKind::BlockingWork, true, Duration::from_millis(50), &[]);
    let records = take_records();
    assert_eq!(
        records.len(),
        2,
        "only max_warnings=2 WARNs should be emitted: {records:?}"
    );
    assert!(records[0].message.contains("stall_ms=100"));
    assert!(records[1].message.contains("stall_ms=200"));

    hang_log.finish();
    let records = take_records();
    assert_eq!(records.len(), 1);
    assert_summary_counts(&records[0], 5, 2, 1, 3);

    // Second finish writes nothing.
    hang_log.finish();
    assert!(
        take_records().is_empty(),
        "second finish must write nothing"
    );

    // 5. Empty run still writes a finish INFO line with all zeros.
    let mut hang_log = HangLog::new(10);
    hang_log.finish();
    let records = take_records();
    assert_eq!(records.len(), 1);
    assert_summary_counts(&records[0], 0, 0, 0, 0);
    hang_log.finish();
    assert!(take_records().is_empty());

    // 6. max_warnings = 0 suppresses every Threshold WARN.
    let mut hang_log = HangLog::new(0);
    hang_log.incident(HangKind::Threshold, false, Duration::from_millis(600), &[]);
    assert!(take_records().is_empty());
    hang_log.finish();
    let records = take_records();
    assert_eq!(records.len(), 1);
    assert_summary_counts(&records[0], 1, 0, 0, 1);
}
