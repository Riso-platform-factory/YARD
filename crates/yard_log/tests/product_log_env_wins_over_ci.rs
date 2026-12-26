//! `<PREFIX>_LOG` controls the diagnostic log level even when `CI` is set.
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
fn product_log_env_wins_over_ci() {
    let home = tempfile::tempdir().unwrap();
    // SAFETY: this file holds one test, and it has started no thread yet.
    unsafe {
        std::env::remove_var("RUST_LOG");
        std::env::remove_var("ZED_LOG");
        std::env::set_var("CI", "true");
        std::env::set_var("SAMPLE_LOG", "debug");
    }
    yard_log::start(yard_product::Product {
        name: "sample",
        version: "9.9.9",
        identifier: "com.example.sample",
    });

    let logs = home.path().join("logs");
    yard_log::open_files(&logs);

    log::debug!("product-log-debug-over-ci");
    log::info!("product-log-over-ci-done");

    let diagnostic_log = wait_for(&logs.join("sample.log"), "product-log-over-ci-done");
    assert!(
        diagnostic_log.contains("product-log-debug-over-ci"),
        "expected SAMPLE_LOG=debug to win over CI=true in diagnostic log:\n{diagnostic_log}"
    );
}
