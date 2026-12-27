use gpui::{App, TestAppContext, rgb};
use serde_json::json;
use std::{fs, path::Path};
use yard_shell::Extension;
use yard_test::TestApp;
use yard_ui::{ColorDefinition, ThemeAppearance, active_theme, color, theme_list};

fn contrast_probe(cx: &mut App, ext: &Extension) {
    ext.register_colors(
        cx,
        &[ColorDefinition::new("contrast", "Contrast probe")
            .dark(rgb(0x111111))
            .light(rgb(0x222222))
            .high_contrast_dark(rgb(0x333333))
            .high_contrast_light(rgb(0x444444))],
    );
}

#[gpui::test]
fn six_bundled_themes_are_selectable_with_their_appearance_and_contrast(cx: &mut TestAppContext) {
    let _app = TestApp::builder()
        .extension("probe", contrast_probe)
        .settings(json!({"theme":{"mode":"dark"}}))
        .boot(cx);
    cx.read(|cx| {
        let list = theme_list(cx);
        for hidden in [
            "dark_vs",
            "light_vs",
            "Dark (Visual Studio)",
            "Light (Visual Studio)",
            "Visual Studio Dark",
            "Visual Studio Light",
        ] {
            assert!(!list.iter().any(|entry| entry.name == hidden), "{hidden}");
        }
    });

    for (name, light, expected) in [
        ("Dark+", false, 0x111111),
        ("Light+", true, 0x222222),
        ("Dark Modern", false, 0x111111),
        ("Light Modern", true, 0x222222),
        ("Dark High Contrast", false, 0x333333),
        ("Light High Contrast", true, 0x444444),
    ] {
        cx.update(|cx| {
            let entry = theme_list(cx)
                .into_iter()
                .find(|entry| entry.name == name)
                .expect(name);
            assert_eq!(
                matches!(entry.appearance, ThemeAppearance::Light),
                light,
                "{name}"
            );
            yard_ui::choose_theme(cx, name);
        });
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(active_theme(cx), name);
            assert_eq!(
                color("probe.contrast", cx),
                Some(rgb(expected).into()),
                "{name}"
            );
        });
    }
}

#[gpui::test]
fn one_dark_and_one_light_remain_defaults(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .settings(json!({"theme":{"mode":"dark"}}))
        .boot(cx);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
    app.write_settings(cx, json!({"theme":{"mode":"light"}}));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
}

#[test]
fn repository_has_the_upstream_mit_notice_and_pinned_source() {
    let notice = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/yard_ui/assets/themes/vscode/NOTICE");
    let text =
        fs::read_to_string(&notice).unwrap_or_else(|error| panic!("{}: {error}", notice.display()));
    for required in [
        "Microsoft Corporation",
        "MIT License",
        "Permission is hereby granted",
        "THE SOFTWARE IS PROVIDED",
        "extensions/theme-defaults",
    ] {
        assert!(text.contains(required), "missing {required}");
    }
    assert!(
        text.split(|c: char| !c.is_ascii_hexdigit())
            .any(|part| part.len() == 40),
        "NOTICE records a full upstream commit"
    );
}
