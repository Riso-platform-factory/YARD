use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_settings::{Settings, describe, get, init, load, register, watch, write, write_value};

yard_log_capture::install_before_main!();

const SENTINEL_LOAD_NUM: &str = "sentinel-load-num-84d2a1";
const SENTINEL_WRITE_NUM: &str = "sentinel-write-num-19f3c7";
const SENTINEL_WRITE_ENUM: &str = "sentinel-write-enum-52b8e4";
const SENTINEL_WRITE_VALUE_NUM: &str = "sentinel-write-value-num-63c9d0";
const SENTINEL_WRITE_VALUE_ENUM: &str = "sentinel-write-value-enum-71a4f8";
const SENTINEL_RELOAD_NUM: &str = "sentinel-reload-num-38e5b2";
const SENTINEL_RELOAD_ENUM: &str = "sentinel-reload-enum-90d7c6";

const SENTINELS: [&str; 7] = [
    SENTINEL_LOAD_NUM,
    SENTINEL_WRITE_NUM,
    SENTINEL_WRITE_ENUM,
    SENTINEL_WRITE_VALUE_NUM,
    SENTINEL_WRITE_VALUE_ENUM,
    SENTINEL_RELOAD_NUM,
    SENTINEL_RELOAD_ENUM,
];

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-no-values-in-logs-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Order {
    #[default]
    Name,
    Date,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Sample {
    sort: Order,
    page_size: u32,
}

impl Default for Sample {
    fn default() -> Self {
        Self {
            sort: Order::Name,
            page_size: 10,
        }
    }
}

impl Settings for Sample {
    const KEY: &'static str = "sample";
}

#[gpui::test]
fn decode_failures_in_write_write_value_and_reload_never_log_values(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(
        &path,
        serde_json::to_vec(&json!({
            "sample": {
                "page_size": SENTINEL_LOAD_NUM
            }
        }))
        .unwrap(),
    )
    .unwrap();

    yard_log_capture::capture_logs(|trace| {
        // 1. Initial `load` + `register` on a file holding an undecodable sentinel value.
        cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register::<Sample>(cx);
            describe::<Sample>(cx);
            watch(cx);
        });
        cx.read(|cx| assert_eq!(get::<Sample>(cx), &Sample::default()));

        // Restore a valid file before testing `write` and `write_value` decode failures.
        fs::write(&path, "{}\n").unwrap();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();

        // 2. `write` with undecodable sentinel values.
        let (first, second) = cx.update(|cx| {
            (
                write::<Sample>(cx, "page_size", json!(SENTINEL_WRITE_NUM)),
                write::<Sample>(cx, "sort", json!(SENTINEL_WRITE_ENUM)),
            )
        });
        let _ = (first, second);
        cx.run_until_parked();

        // 3. `write_value` with undecodable sentinel values.
        let (third, fourth) = cx.update(|cx| {
            (
                write_value(cx, "sample", "page_size", json!(SENTINEL_WRITE_VALUE_NUM)),
                write_value(cx, "sample", "sort", json!(SENTINEL_WRITE_VALUE_ENUM)),
            )
        });
        let _ = (third, fourth);
        cx.run_until_parked();

        // 4. Reloading `settings.json` holding undecodable sentinel values.
        fs::write(
            &path,
            serde_json::to_vec(&json!({
                "sample": {
                    "page_size": SENTINEL_RELOAD_NUM
                }
            }))
            .unwrap(),
        )
        .unwrap();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();

        fs::write(
            &path,
            serde_json::to_vec(&json!({
                "sample": {
                    "sort": SENTINEL_RELOAD_ENUM
                }
            }))
            .unwrap(),
        )
        .unwrap();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();

        let has_events = trace
            .lines()
            .into_iter()
            .any(|e| e.target.starts_with("yard"));
        let has_diags = trace
            .records()
            .into_iter()
            .any(|d| d.target.starts_with("yard"));
        assert!(
            has_events && has_diags,
            "expected both tracing events and diagnostic logs to be captured"
        );
        trace.assert_absent(&SENTINELS, "setting values leaked into logs");
    });
}
