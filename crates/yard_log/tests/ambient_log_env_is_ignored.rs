//! Ambient `RUST_LOG`, `ZED_LOG`, and `CI` variables do not change the diagnostic
//! log level when `<PREFIX>_LOG` is unset; the default stays `INFO`.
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
fn ambient_log_env_is_ignored_when_product_log_is_unset() {
    let home = tempfile::tempdir().unwrap();
    // SAFETY: this file holds one test, and it has started no thread yet.
    unsafe {
        std::env::remove_var("SAMPLE_LOG");
        std::env::set_var("RUST_LOG", "trace");
        std::env::set_var("ZED_LOG", "trace");
        std::env::set_var("CI", "true");
    }
    yard_log::start(yard_product::Product {
        name: "sample",
        version: "9.9.9",
        identifier: "com.example.sample",
    });

    let logs = home.path().join("logs");
    yard_log::open_files(&logs);

    log::debug!("ambient-debug-must-not-appear");
    log::info!("ambient-info-visible");

    let diagnostic_log = wait_for(&logs.join("sample.log"), "ambient-info-visible");
    assert!(
        diagnostic_log.contains("ambient-info-visible"),
        "expected default INFO line to reach diagnostic log:\n{diagnostic_log}"
    );
    assert!(
        !diagnostic_log.contains("ambient-debug-must-not-appear"),
        "expected ambient RUST_LOG=trace/ZED_LOG=trace/CI=true to be ignored when SAMPLE_LOG is unset:\n{diagnostic_log}"
    );
}
