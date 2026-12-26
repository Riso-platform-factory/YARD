//! `<PREFIX>_LOG` controls the diagnostic log level even when `RUST_LOG` and
//! `ZED_LOG` are set.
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
fn product_log_env_wins_over_rust_log_and_zed_log() {
    let home = tempfile::tempdir().unwrap();
    // SAFETY: this file holds one test, and it has started no thread yet.
    unsafe {
        std::env::remove_var("CI");
        std::env::set_var("RUST_LOG", "error");
        std::env::set_var("ZED_LOG", "error");
        std::env::set_var("SAMPLE_LOG", "debug");
    }
    yard_log::start(yard_product::Product {
        name: "sample",
        version: "9.9.9",
        identifier: "com.example.sample",
    });

    let logs = home.path().join("logs");
    yard_log::open_files(&logs);

    log::debug!("product-log-debug-over-rust-log");
    log::error!("product-log-over-rust-log-done");

    let diagnostic_log = wait_for(&logs.join("sample.log"), "product-log-over-rust-log-done");
    assert!(
        diagnostic_log.contains("product-log-debug-over-rust-log"),
        "expected SAMPLE_LOG=debug to win over RUST_LOG=error and ZED_LOG=error in diagnostic log:\n{diagnostic_log}"
    );
}
