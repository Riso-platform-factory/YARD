//! With the lifecycle trace off (a build without debug assertions and no
//! `SAMPLE_LIFECYCLE`), `yard_log::open_files` removes any stale
//! `lifecycle.jsonl` left behind by an earlier run so it cannot be mistaken
//! for the current run's trace.
//!
//! Debug builds always run the lifecycle trace, so run this binary without
//! debug assertions:
//! `cargo test -p yard_log --test trace_off_removes_old_lifecycle --config
//! 'profile.dev.package.yard_log.debug-assertions=false'`.
//!
//! This file installs the process-wide logger and subscriber, so it holds one
//! test.

#![cfg(not(debug_assertions))]

use std::time::Duration;

#[test]
fn trace_off_removes_old_lifecycle_file() {
    let home = tempfile::tempdir().unwrap();
    let logs = home.path().join("logs");
    std::fs::create_dir_all(&logs).unwrap();

    let stale_lifecycle = logs.join("lifecycle.jsonl");
    std::fs::write(
        &stale_lifecycle,
        "{\"kind\":\"run-start\",\"name\":\"previous-run\"}\n",
    )
    .unwrap();
    assert!(stale_lifecycle.exists());

    // SAFETY: this file holds one test, and it has started no thread yet.
    unsafe {
        std::env::remove_var("SAMPLE_LIFECYCLE");
        std::env::remove_var("SAMPLE_LOG");
    }

    yard_log::start(yard_product::Product {
        name: "sample",
        version: "9.9.9",
        identifier: "com.example.sample",
    });
    yard_log::open_files(&logs);
    log::info!("trace-off diagnostic line");

    assert!(
        !stale_lifecycle.exists(),
        "open_files with lifecycle trace off must remove a preexisting lifecycle.jsonl"
    );

    let diagnostic_path = logs.join("sample.log");
    let mut content = String::new();
    for _ in 0..200 {
        content = std::fs::read_to_string(&diagnostic_path).unwrap_or_default();
        if content.contains("trace-off diagnostic line") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        content.contains("trace-off diagnostic line"),
        "diagnostic log should still be written when trace is off: {content}"
    );
    assert!(
        !stale_lifecycle.exists(),
        "lifecycle.jsonl must remain absent after diagnostic logging"
    );
}
