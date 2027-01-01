#![cfg(feature = "dev")]

use gpui::TestAppContext;
use serde_json::json;
use std::{
    ffi::OsString,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_shell::ToggleThemeMode;
use yard_test::{TestApp, capture_logs};
use yard_ui::active_theme;

yard_test::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-toggle-mode-managed-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Best-effort cleanup of the test temporary directory.
        fs::remove_dir_all(&self.0).ok();
    }
}

struct EnvGuard(String, Option<OsString>);

impl Drop for EnvGuard {
    fn drop(&mut self) {
        // SAFETY: this integration test file runs a single test with no sibling threads.
        unsafe {
            match &self.1 {
                Some(prev) => std::env::set_var(&self.0, prev),
                None => std::env::remove_var(&self.0),
            }
        }
    }
}

#[gpui::test]
fn toggle_theme_mode_refuses_when_mode_is_managed_and_logs_info_refusal(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let policy_file = temp.0.join("policy.json");
    fs::write(&policy_file, r#"{"policies":{"ThemeMode":"dark"}}"#).unwrap();

    let mut application = yard::startup::application();
    application.product = yard_product::Product {
        name: "ToggleModeManaged",
        version: "0.1.0",
        identifier: "com.example.toggle-mode-managed",
    };
    let key = format!("{}_POLICY_FILE", application.product.environment_prefix());
    let prev = std::env::var_os(&key);
    // SAFETY: this integration test file runs a single test with no sibling threads.
    unsafe { std::env::set_var(&key, &policy_file) };
    let _env = EnvGuard(key, prev);

    let app = TestApp::builder()
        .application(application)
        .settings(json!({"theme": {"mode": "dark", "dark": "One Dark", "light": "One Light"}}))
        .boot(cx);
    let before = fs::read(app.paths().settings_file()).unwrap();
    let mut visual = app.visual(cx);

    capture_logs(|trace| {
        let before_groups = trace.groups().len();
        let before_lines = trace.lines().len();
        visual.dispatch_action(ToggleThemeMode);
        cx.run_until_parked();

        assert_eq!(fs::read(app.paths().settings_file()).unwrap(), before);
        cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));

        let writes: Vec<_> = trace
            .groups()
            .into_iter()
            .skip(before_groups)
            .filter(|group| group.name == "settings-write")
            .collect();
        assert_eq!(writes.len(), 1, "{writes:#?}");
        assert_eq!(
            writes[0].fields.get("section").map(String::as_str),
            Some("theme")
        );
        assert_eq!(
            writes[0].fields.get("field").map(String::as_str),
            Some("mode")
        );
        let refused: Vec<_> = trace
            .lines()
            .into_iter()
            .skip(before_lines)
            .filter(|line| {
                line.group == Some(writes[0].id)
                    && line.level == tracing::Level::INFO
                    && line.message == "refused"
            })
            .collect();
        assert_eq!(refused.len(), 1, "{refused:#?}");
        trace.assert_no_errors();
        let warnings: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.level == log::Level::Warn)
            .collect();
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:#?}");
    });
}
