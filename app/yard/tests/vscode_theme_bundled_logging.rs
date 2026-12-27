use gpui::{TestAppContext, rgb};
use yard_test::{TestApp, capture_logs};

yard_test::install_before_main!();

#[gpui::test]
fn bundled_recoverable_problem_warns_and_broken_asset_errors(cx: &mut TestAppContext) {
    let _app = TestApp::builder().boot(cx);
    capture_logs(|trace| {
        cx.update(|cx| {
            yard_ui::load_bundled_vscode_for_test(
                cx,
                "recoverable.json",
                "Recoverable Bundled",
                br##"{"type":"dark","colors":{"foreground":"invalid-private-color","editor.background":"#2468ac"}}"##,
            );
            yard_ui::load_bundled_vscode_for_test(
                cx,
                "broken.json",
                "Broken Bundled",
                br#"{"colors": [broken"#,
            );
        });
        let warnings = trace.warnings();
        let errors = trace.errors();
        assert_eq!(
            warnings
                .iter()
                .filter(|line| line.contains("recoverable.json") && line.contains("foreground"))
                .count(),
            1,
            "{warnings:?}"
        );
        assert!(
            !warnings.iter().any(|line| line.contains("broken.json")),
            "{warnings:?}"
        );
        assert_eq!(
            errors
                .iter()
                .filter(|line| line.contains("broken.json"))
                .count(),
            1,
            "{errors:?}"
        );
        assert!(
            !errors.iter().any(|line| line.contains("recoverable.json")),
            "{errors:?}"
        );
        assert!(
            !format!(
                "{warnings:?} {errors:?} {:?} {:?}",
                trace.lines(),
                trace.groups()
            )
            .contains("invalid-private-color")
        );
    });
    cx.read(|cx| {
        let list = yard_ui::theme_list(cx);
        assert!(list.iter().any(|entry| entry.name == "Recoverable Bundled"));
        assert!(!list.iter().any(|entry| entry.name == "Broken Bundled"));
    });
    cx.update(|cx| yard_ui::choose_theme(cx, "Recoverable Bundled"));
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "Recoverable Bundled");
        assert_eq!(yard_ui::color("background", cx), Some(rgb(0x2468ac).into()));
    });
}
