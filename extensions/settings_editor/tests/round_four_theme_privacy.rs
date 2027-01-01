#![cfg(feature = "dev")]

#[path = "support/contracts.rs"]
mod support;
use gpui::TestAppContext;
use support::Fixture;

yard_log_capture::install_before_main!();

#[gpui::test]
fn real_theme_map_warnings_name_keys_but_never_values_over_twenty_runs(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for run in 0..20 {
        for (key, warning) in [
            ("unknown.theme.token", "invalid color customization"),
            ("[unknown.theme.token]", "color customization scope"),
        ] {
            let mut app = cx.new_app();
            let mut f = Fixture::with(&mut app, "{}", |cx| {
                yard_ui::apply_theme_setting(cx);
                yard_ui::describe_theme_settings(cx);
            });
            f.open();
            f.click("settings-nav:appearance");
            f.search("color_customizations");
            yard_log_capture::capture_logs(|trace| {
                f.focus("add:theme.color_customizations");
                f.visual.simulate_keystrokes("enter");
                f.draw();
                f.edit_with_keyboard("new-key:theme.color_customizations", key);
                f.edit_with_keyboard("new-value:theme.color_customizations", "not-a-color");
                f.focus("confirm-add:theme.color_customizations");
                f.visual.simulate_keystrokes("enter");
                f.draw();
                assert_eq!(
                    f.json()["theme"]["color_customizations"][key],
                    "not-a-color",
                    "exercise a successful Settings write"
                );
                let published = f
                    .visual
                    .update(|_, cx| yard_settings::saved_section(cx, "theme").unwrap());
                assert_eq!(published, f.json()["theme"]);

                let has_warn = trace.records().into_iter().any(|record| {
                    record.level == log::Level::Warn
                        && record.message.contains(warning)
                        && record.message.contains(key)
                });
                if !has_warn {
                    failures.push(format!(
                        "run {run}: diagnostic warning must name {key}: {warning}"
                    ));
                }
                assert!(
                    !trace.lines().is_empty(),
                    "capture the real Settings change trace"
                );
                trace.assert_absent(&["not-a-color"], &format!("run {run}: theme value leaked"));
            });
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
