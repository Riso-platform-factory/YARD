use gpui::TestAppContext;
use serde_json::json;
use yard_shell::ToggleThemeMode;
use yard_test::{TestApp, capture_logs};

yard_test::install_before_main!();

#[gpui::test]
fn toggle_theme_mode_writes_mode_once_in_one_settings_write_group(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .settings(json!({"theme": {"mode": "dark"}}))
        .boot(cx);
    let mut visual = app.visual(cx);

    capture_logs(|trace| {
        let before = trace.groups().len();
        visual.dispatch_action(ToggleThemeMode);
        cx.run_until_parked();

        let writes: Vec<_> = trace
            .groups()
            .into_iter()
            .skip(before)
            .filter(|group| group.name == "settings-write")
            .collect();
        assert_eq!(writes.len(), 1, "{writes:#?}");
        assert_eq!(writes[0].level, tracing::Level::INFO);
        assert_eq!(
            writes[0].fields.get("section").map(String::as_str),
            Some("theme")
        );
        assert_eq!(
            writes[0].fields.get("field").map(String::as_str),
            Some("mode")
        );
        trace.assert_no_errors();
        let warnings: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.level == log::Level::Warn)
            .collect();
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:#?}");
    });
}
