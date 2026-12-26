// This binary alone installs the real application logger and subscriber.
use serde_json::Value;
use std::{path::Path, sync::OnceLock, time::Duration};

const DROP_MESSAGE: &str = "Failed turn Url { scheme: \"https\", host: Some(Domain(\"private.example\")), path: \"/jane\" } into a file path";
const OLD_CRATE_DROP_MESSAGE: &str = "Failed turn Url { scheme: \"https\", host: Some(Domain(\"legacy-crate.example\")), path: \"/old\" } into a file path";
const CLIPBOARD_MESSAGE: &str =
    "Try to paste with unsupported clipboard format: 49161, Jane Doe Private Format.";
const DROP_WITHHELD: &str = "a dropped item was not a file (message withheld)";
const CLIPBOARD_WITHHELD: &str = "the clipboard held a format YARD cannot read (names withheld)";

struct Logs {
    // Keep files alive until all assertions using the shared run have finished.
    _home: tempfile::TempDir,
    diagnostic: String,
    lifecycle: String,
}

fn wait_for(path: &Path, marker: &str) -> String {
    for _ in 0..200 {
        if let Ok(content) = std::fs::read_to_string(path)
            && content.contains(marker)
        {
            return content;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{} never held {marker:?}", path.display());
}

fn logs() -> &'static Logs {
    static LOGS: OnceLock<Logs> = OnceLock::new();
    LOGS.get_or_init(|| {
        let home = tempfile::tempdir().unwrap();
        // SAFETY: initialization is serialized and no test in this binary reads
        // the environment or starts a logging thread before this point.
        unsafe {
            std::env::set_var("SAMPLE_LIFECYCLE", "trace");
            std::env::set_var("SAMPLE_LOG", "trace");
        }
        yard_log::start(yard_product::Product {
            name: "sample",
            version: "9.9.9",
            identifier: "com.example.sample",
        });
        let directory = home.path().join("logs");
        yard_log::open_files(&directory);

        // Deduplication is per shape, including across X11 and Wayland targets.
        for target in [
            "gpui_platform_linux::linux::x11::client",
            "gpui_platform_linux::linux::wayland::client",
        ] {
            for _ in 0..2 {
                log::error!(target: target, "{DROP_MESSAGE}");
            }
            log::error!(target: target, "Failed to open display");
        }
        for _ in 0..3 {
            log::warn!(target: "gpui_platform_windows::clipboard", "{CLIPBOARD_MESSAGE}");
        }
        // The old crate name is no longer matched after the GPUI pin move.
        log::error!(target: "gpui_linux::linux::x11::client", "{OLD_CRATE_DROP_MESSAGE}");
        log::info!("log-privacy-records-finished");
        Logs {
            diagnostic: wait_for(
                &directory.join("sample.log"),
                "log-privacy-records-finished",
            ),
            lifecycle: wait_for(
                &directory.join("lifecycle.jsonl"),
                "log-privacy-records-finished",
            ),
            _home: home,
        }
    })
}

fn assert_diagnostic_withheld(content: &str, message: &str) {
    assert_eq!(content.matches(message).count(), 1, "{content}");
    assert!(
        content
            .lines()
            .any(|line| line.contains(message) && line.contains("WARN")),
        "withheld message must be a warning: {content}"
    );
}

#[test]
fn diagnostic_withholds_dropped_urls_once_across_x11_and_wayland() {
    let content = &logs().diagnostic;
    for private in ["private.example", "jane"] {
        assert!(
            !content.contains(private),
            "private drop URL leaked: {content}"
        );
    }
    assert_diagnostic_withheld(content, DROP_WITHHELD);
}

#[test]
fn diagnostic_withholds_clipboard_format_names_once() {
    let content = &logs().diagnostic;
    assert!(
        !content.contains("Jane"),
        "private clipboard name leaked: {content}"
    );
    assert_diagnostic_withheld(content, CLIPBOARD_WITHHELD);
}

#[test]
fn unrelated_gpui_errors_are_written_unchanged() {
    let logs = logs();
    assert_eq!(logs.diagnostic.matches("Failed to open display").count(), 2);
    // zlog prints the module path rather than the record's explicit target.
    assert_eq!(
        logs.diagnostic
            .lines()
            .filter(|line| { line.contains("ERROR") && line.ends_with("Failed to open display") })
            .count(),
        2,
        "{}",
        logs.diagnostic
    );
    for target in [
        "gpui_platform_linux::linux::x11::client",
        "gpui_platform_linux::linux::wayland::client",
    ] {
        assert!(
            logs.lifecycle.lines().any(|line| {
                let record: Value = serde_json::from_str(line).unwrap();
                record["kind"] == "line"
                    && record["level"] == "ERROR"
                    && record["target"] == target
                    && record["message"] == "Failed to open display"
            }),
            "{}",
            logs.lifecycle
        );
    }
}

#[test]
fn lifecycle_withholds_private_drop_and_clipboard_records() {
    let content = &logs().lifecycle;
    for private in ["private.example", "jane", "Jane"] {
        assert!(
            !content.contains(private),
            "private dependency text leaked: {content}"
        );
    }
    let records: Vec<Value> = content
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    for message in [DROP_WITHHELD, CLIPBOARD_WITHHELD] {
        assert_eq!(content.matches(message).count(), 1, "{content}");
        assert!(
            records.iter().any(|record| {
                record["kind"] == "line"
                    && record["level"] == "WARN"
                    && record["message"] == message
                    && record["target"]
                        .as_str()
                        .is_some_and(|target| target.starts_with("yard_log"))
            }),
            "withheld message must be a YARD warning: {content}"
        );
    }
}

#[test]
fn old_gpui_linux_crate_name_passes_through_unchanged() {
    let logs = logs();
    assert!(
        logs.diagnostic.contains(OLD_CRATE_DROP_MESSAGE),
        "legacy crate target should no longer be withheld in diagnostic log: {}",
        logs.diagnostic
    );
    assert!(
        logs.lifecycle.lines().any(|line| {
            let record: Value = serde_json::from_str(line).unwrap();
            record["kind"] == "line"
                && record["level"] == "ERROR"
                && record["target"] == "gpui_linux::linux::x11::client"
                && record["message"] == OLD_CRATE_DROP_MESSAGE
        }),
        "legacy crate target should no longer be withheld in lifecycle log: {}",
        logs.lifecycle
    );
}
