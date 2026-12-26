//! Records whose `module_path` (or `file` fallback) ends in `.rs` keep their
//! line number in the diagnostic log both before and after `open_files`, while
//! ordinary module paths omit the line number.
//!
//! This file installs the process-wide logger and subscriber, so it holds one test.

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
fn rs_records_keep_source_line_in_diagnostic_log() {
    let home = tempfile::tempdir().unwrap();
    // SAFETY: this file holds one test, and it has started no thread yet.
    unsafe {
        std::env::remove_var("CI");
        std::env::remove_var("RUST_LOG");
        std::env::remove_var("ZED_LOG");
        std::env::set_var("SAMPLE_LOG", "info");
    }
    yard_log::start(yard_product::Product {
        name: "sample",
        version: "9.9.9",
        identifier: "com.example.sample",
    });

    log::logger().log(
        &log::Record::builder()
            .level(log::Level::Info)
            .target("src/before.rs")
            .module_path(Some("src/before.rs"))
            .file(Some("src/before.rs"))
            .line(Some(41))
            .args(format_args!("source-line-before"))
            .build(),
    );

    let logs = home.path().join("logs");
    yard_log::open_files(&logs);

    log::logger().log(
        &log::Record::builder()
            .level(log::Level::Info)
            .target("src/after.rs")
            .module_path(Some("src/after.rs"))
            .file(Some("src/after.rs"))
            .line(Some(52))
            .args(format_args!("source-line-after"))
            .build(),
    );
    log::logger().log(
        &log::Record::builder()
            .level(log::Level::Info)
            .target("example::module")
            .module_path(Some("example::module"))
            .line(Some(7))
            .args(format_args!("source-line-ordinary"))
            .build(),
    );
    log::info!("source-line-done");

    let diagnostic_log = wait_for(&logs.join("sample.log"), "source-line-done");

    assert_eq!(
        diagnostic_log.matches("[src/before.rs:41]").count(),
        1,
        "expected `[src/before.rs:41]` exactly once in diagnostic log:\n{diagnostic_log}"
    );
    assert!(
        diagnostic_log.contains("[src/before.rs:41] source-line-before"),
        "expected pre-open `.rs` record with source line in diagnostic log:\n{diagnostic_log}"
    );
    assert_eq!(
        diagnostic_log.matches("[src/after.rs:52]").count(),
        1,
        "expected `[src/after.rs:52]` exactly once in diagnostic log:\n{diagnostic_log}"
    );
    assert!(
        diagnostic_log.contains("[src/after.rs:52] source-line-after"),
        "expected post-open `.rs` record with source line in diagnostic log:\n{diagnostic_log}"
    );
    assert!(
        diagnostic_log.contains("[example::module] source-line-ordinary"),
        "expected ordinary record marker without line number in diagnostic log:\n{diagnostic_log}"
    );
    assert!(
        !diagnostic_log.contains("example::module:7"),
        "ordinary record must not show its line number next to `example::module`:\n{diagnostic_log}"
    );
}
