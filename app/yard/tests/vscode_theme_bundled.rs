mod contrast_support;

use contrast_support::{contrast_ratio, rgba};
use gpui::{App, Hsla, Rgba, TestAppContext, rgb};
use serde_json::json;
use std::{fs, path::Path};
use yard_shell::Extension;
use yard_test::TestApp;
use yard_ui::{ColorDefinition, ThemeAppearance, active_theme, color, theme_list};

const ALL_BUNDLED_THEMES: [(&str, &str); 8] = [
    ("One Dark", "dark"),
    ("One Light", "light"),
    ("Dark+", "dark"),
    ("Light+", "light"),
    ("Dark Modern", "dark"),
    ("Light Modern", "light"),
    ("Dark High Contrast", "dark"),
    ("Light High Contrast", "light"),
];

fn hex(color: Rgba) -> String {
    let [r, g, b, a] = [color.r, color.g, color.b, color.a].map(|c| (c * 255.).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
}

fn check_pair(
    failures: &mut Vec<String>,
    theme: &str,
    pair: &str,
    fg: Rgba,
    bg: Rgba,
    root: Rgba,
    minimum: f64,
) {
    let ratio = contrast_ratio(fg, bg, root);
    if ratio < minimum {
        failures.push(format!(
            "{theme} / {pair}: {ratio:.3}:1 < {minimum:.1}:1 (fg={}, bg={}, root={})",
            hex(fg),
            hex(bg),
            hex(root),
        ));
    }
}

#[gpui::test]
fn all_eight_bundled_themes_meet_control_contrast(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .settings(json!({
            "theme": {"mode": "dark"},
            "accessibility": {"high_contrast": "off"},
        }))
        .boot(cx);
    let mut failures = Vec::new();
    for (name, mode) in ALL_BUNDLED_THEMES {
        let key = if mode == "dark" { "dark" } else { "light" };
        app.write_settings(cx, json!({"theme": {"mode": mode, key: name}}));
        cx.read(|cx| {
            assert_eq!(active_theme(cx), name);
            let root = rgba(cx, "background");
            let text = rgba(cx, "text");
            let icon = rgba(cx, "icon");
            let accent = rgba(cx, "text_accent");
            let element_bg = rgba(cx, "element_background");
            let element_hover = rgba(cx, "element_hover");
            let element_active = rgba(cx, "element_active");
            let element_selected = rgba(cx, "element_selected");
            let mut hovered_filled = Hsla::from(element_bg);
            hovered_filled.fade_out(0.5);
            let hovered_filled = Rgba::from(hovered_filled);

            check_pair(
                &mut failures,
                name,
                "text on element_background (filled control)",
                text,
                element_bg,
                root,
                4.5,
            );
            check_pair(
                &mut failures,
                name,
                "text on element_hover (hovered control token)",
                text,
                element_hover,
                root,
                4.5,
            );
            check_pair(
                &mut failures,
                name,
                "text on element_background.fade_out(0.5) (hovered filled button)",
                text,
                hovered_filled,
                root,
                4.5,
            );
            check_pair(
                &mut failures,
                name,
                "text on element_active (pressed control)",
                text,
                element_active,
                root,
                4.5,
            );
            check_pair(
                &mut failures,
                name,
                "text_accent on element_background (radio dot)",
                accent,
                element_bg,
                root,
                3.0,
            );
            check_pair(
                &mut failures,
                name,
                "icon on element_selected (checkbox check mark)",
                icon,
                element_selected,
                root,
                3.0,
            );
            check_pair(
                &mut failures,
                name,
                "text_accent on element_background (progress fill)",
                accent,
                element_bg,
                root,
                3.0,
            );
        });
    }
    assert!(
        failures.is_empty(),
        "bundled control contrast failures:\n{}",
        failures.join("\n")
    );
}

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
