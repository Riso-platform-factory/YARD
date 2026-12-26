// This binary alone installs the real application logger and subscriber to verify
// known-error matching against the renamed GPUI platform crate targets.
use serde_json::Value;
use std::{path::Path, sync::OnceLock, time::Duration};

const X11_MESSAGE: &str = "Found no xinput mouse pointers.";
const WINDOWS_REDRAW_MESSAGE: &str = "Invalid window handle. (0x80070578)";
const WINDOWS_REDRAW_LINE: u32 = 153;
const WINDOWS_INPUT_HIT_TEST: &str = r"hit-testing window controls for window WindowId(1v1): RefCell already borrowed: attempted mutable App borrow at crates\gpui\src\window.rs:2526:22; existing mutable borrow group began at crates\gpui\src\window.rs:2514:22";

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

fn lifecycle() -> &'static str {
    struct Logs {
        _home: tempfile::TempDir,
        lifecycle: String,
    }

    static LOGS: OnceLock<Logs> = OnceLock::new();
    &LOGS
        .get_or_init(|| {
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

            log::error!(target: "gpui_platform_linux::linux::x11::client", "{X11_MESSAGE}");
            log::error!(target: "gpui_linux::linux::x11::client", "{X11_MESSAGE}");
            for target in [
                "gpui_platform_windows::window::registry",
                "gpui_platform_windows::platform",
                "gpui_windows::platform",
            ] {
                log::logger().log(
                    &log::Record::builder()
                        .level(log::Level::Error)
                        .target(target)
                        .line(Some(WINDOWS_REDRAW_LINE))
                        .args(format_args!("{WINDOWS_REDRAW_MESSAGE}"))
                        .build(),
                );
            }
            log::logger().log(
                &log::Record::builder()
                    .level(log::Level::Error)
                    .target("gpui::window")
                    .line(Some(2540))
                    .args(format_args!("{WINDOWS_INPUT_HIT_TEST}"))
                    .build(),
            );
            log::info!("known-errors-targets-finished");
            Logs {
                lifecycle: wait_for(
                    &directory.join("lifecycle.jsonl"),
                    "known-errors-targets-finished",
                ),
                _home: home,
            }
        })
        .lifecycle
}

fn line_for(target: &str, message: &str) -> Value {
    let content = lifecycle();
    content
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|record| {
            record["kind"] == "line"
                && record["level"] == "ERROR"
                && record["target"] == target
                && record["message"] == message
        })
        .unwrap_or_else(|| panic!("missing record for {target:?} / {message:?} in:\n{content}"))
}

#[test]
fn windows_input_hit_test_is_not_a_known_toast_error() {
    let record = line_for("gpui::window", WINDOWS_INPUT_HIT_TEST);
    assert!(record.get("known").is_none(), "{record}");
}

#[test]
fn x11_no_xinput_pointers_matches_gpui_platform_linux_only() {
    let new_record = line_for("gpui_platform_linux::linux::x11::client", X11_MESSAGE);
    assert_eq!(
        new_record["known"].as_str(),
        Some("gpui-x11-no-xinput-pointers"),
        "{new_record}"
    );
    let old_record = line_for("gpui_linux::linux::x11::client", X11_MESSAGE);
    assert!(
        old_record.get("known").is_none(),
        "legacy target should not match known error: {old_record}"
    );
}

#[test]
fn windows_redraw_after_destroy_matches_gpui_platform_windows_only() {
    let new_record = line_for(
        "gpui_platform_windows::window::registry",
        WINDOWS_REDRAW_MESSAGE,
    );
    assert_eq!(
        new_record["known"].as_str(),
        Some("gpui-windows-redraw-after-destroy"),
        "{new_record}"
    );
    for legacy_or_wrong in ["gpui_platform_windows::platform", "gpui_windows::platform"] {
        let old_record = line_for(legacy_or_wrong, WINDOWS_REDRAW_MESSAGE);
        assert!(
            old_record.get("known").is_none(),
            "obsolete target should not match known error: {old_record}"
        );
    }
}
