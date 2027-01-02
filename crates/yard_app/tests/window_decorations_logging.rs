#[path = "../src/startup/decorations.rs"]
mod decorations;
#[path = "../../yard_shell/tests/support/window_state_platform.rs"]
mod platform;

use gpui::{App, AppContext as _, EmptyView, TestAppContext, WindowDecorations, WindowOptions};
use platform::{PlatformConfig, run_with_window_platform};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use yard_settings::{Settings, WriteOutcome};

yard_log_capture::install_before_main!();

static SERIAL: Mutex<()> = Mutex::new(());

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct OtherSettings {
    flag: bool,
}

impl Settings for OtherSettings {
    const KEY: &'static str = "other";
}

struct SettingsFile {
    dir: PathBuf,
    path: PathBuf,
}

impl SettingsFile {
    fn new(contents: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "yard-window-decorations-log-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(&path, contents).unwrap();
        Self { dir, path }
    }
}

impl Drop for SettingsFile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn setup_settings(cx: &mut App, contents: &str) -> SettingsFile {
    let file = SettingsFile::new(contents);
    yard_settings::init(cx);
    yard_settings::load(cx, file.path.clone());
    decorations::register(cx);
    file
}

fn assert_no_errors(trace: &yard_log_capture::Trace) {
    let trace_errors: Vec<_> = trace
        .lines()
        .into_iter()
        .filter(|line| line.level == tracing::Level::ERROR)
        .collect();
    assert!(
        trace_errors.is_empty(),
        "unexpected tracing ERRORs: {trace_errors:#?}"
    );
    let diagnostic_errors: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|record| record.target.starts_with("yard") && record.level == log::Level::Error)
        .collect();
    assert!(
        diagnostic_errors.is_empty(),
        "unexpected diagnostic ERRORs: {diagnostic_errors:#?}"
    );
}

#[test]
fn change_opens_window_decorations_group_with_fields_and_debug_line() {
    let _lock = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    yard_log_capture::capture_logs(|trace| {
        run_with_window_platform(
            PlatformConfig::x11_with_client_decorations(),
            |cx, control| {
                let file = setup_settings(cx, "{}");
                let open_window = |cx: &mut App| {
                    let options = WindowOptions {
                        window_decorations: Some(decorations::window_decorations(cx)),
                        ..Default::default()
                    };
                    cx.open_window(options, |_, cx| cx.new(|_| EmptyView))
                };
                let first = open_window(cx);
                let second = open_window(cx);
                cx.spawn(async move |cx| {
                    let _keep_file = file;
                    let _first = first.await.expect("open first window");
                    let _second = second.await.expect("open second window");

                    let write = cx.update(|cx| {
                        yard_settings::write_value(cx, "window", "decorations", json!("server"))
                    });
                    assert_eq!(write.await, WriteOutcome::Written);
                    control.finish();
                })
                .detach();
            },
        );

        assert_no_errors(trace);
        let groups = trace.groups();
        let lines = trace.lines();
        let matches: Vec<_> = groups
            .iter()
            .filter(|group| group.name == "window-decorations")
            .collect();
        assert_eq!(
            matches.len(),
            1,
            "expected exactly one window-decorations group: {groups:#?}"
        );
        let group = matches[0];
        assert_eq!(group.level, tracing::Level::INFO);
        assert!(group.entered, "`window-decorations` must be entered");
        let decorations_field = group
            .fields
            .iter()
            .find(|(key, _)| *key == "decorations")
            .map(|(_, value)| value.as_str());
        assert_eq!(
            decorations_field,
            Some("server"),
            "expected decorations=server field, got {:?}",
            group.fields
        );
        let windows_field = group
            .fields
            .iter()
            .find(|(key, _)| *key == "windows")
            .map(|(_, value)| value.as_str());
        assert_eq!(
            windows_field,
            Some("2"),
            "expected windows=2 field, got {:?}",
            group.fields
        );
        assert!(
            lines.iter().any(|line| {
                line.group == Some(group.id)
                    && line.level == tracing::Level::DEBUG
                    && line.message == "requested"
            }),
            "expected DEBUG `requested` line inside window-decorations: {lines:#?}"
        );
    });
}

#[test]
fn no_group_is_opened_without_a_change() {
    let _lock = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    yard_log_capture::capture_logs(|trace| {
        run_with_window_platform(
            PlatformConfig::x11_with_client_decorations(),
            |cx, control| {
                let file = setup_settings(cx, "{}");
                yard_settings::register::<OtherSettings>(cx);
                assert!(
                    yard_settings::described_sections(cx)
                        .iter()
                        .any(|section| section.key == "window"),
                    "window settings section must be registered"
                );
                let first = cx.open_window(
                    WindowOptions {
                        window_decorations: Some(decorations::window_decorations(cx)),
                        ..Default::default()
                    },
                    |_, cx| cx.new(|_| EmptyView),
                );
                cx.spawn(async move |cx| {
                    let _keep_file = file;
                    let _first = first.await.expect("open window");

                    let write = cx.update(|cx| {
                        yard_settings::write_value(cx, "window", "decorations", json!("client"))
                    });
                    assert!(matches!(
                        write.await,
                        WriteOutcome::Written | WriteOutcome::Unchanged
                    ));
                    let write = cx.update(|cx| {
                        yard_settings::write::<OtherSettings>(cx, "flag", json!(true))
                    });
                    assert_eq!(write.await, WriteOutcome::Written);
                    control.finish();
                })
                .detach();
            },
        );

        assert_no_errors(trace);
        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "window-decorations")
            .collect();
        assert!(
            groups.is_empty(),
            "expected no window-decorations group without a real change: {groups:#?}"
        );
    });
}

#[gpui::test]
fn invalid_value_logs_warning_and_keeps_default_client(cx: &mut TestAppContext) {
    let _lock = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    for (input, expect_field) in [
        (r#"{"window":{"decorations":"bogus"}}"#, true),
        (r#"{"window":{"decorations":42}}"#, true),
        (r#"{"window":3}"#, false),
    ] {
        let app = cx.new_app();
        let warnings = yard_log_capture::capture_logs(|trace| {
            app.update(|cx| {
                let _file = setup_settings(cx, input);
                assert_eq!(
                    decorations::window_decorations(cx),
                    WindowDecorations::Client,
                    "input: {input}"
                );
            });
            trace
                .records()
                .into_iter()
                .filter(|record| record.level == log::Level::Warn)
                .map(|record| record.message)
                .collect::<Vec<_>>()
        });
        assert!(
            warnings.iter().any(|message| {
                message.contains("window") && (!expect_field || message.contains("decorations"))
            }),
            "expected WARN mentioning window (field={expect_field}) for {input}, got: {warnings:?}"
        );
    }
}
