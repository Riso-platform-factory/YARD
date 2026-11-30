mod workbench_support;

use gpui::{App, TestAppContext, rgb};
use serde_json::json;
use yard_shell::Extension;
use yard_test::TestApp;
use yard_ui::{ThemeAppearance, ThemeAsset, active_theme, color};

const TOKENS: [(&str, &str, u32); 6] = [
    (
        "yard.activity-bar-background",
        "title_bar_background",
        0x123456,
    ),
    ("yard.activity-bar-border", "border", 0x234567),
    ("yard.side-bar-background", "panel_background", 0x345678),
    ("yard.side-bar-border", "border", 0x456789),
    ("yard.panel-background", "panel_background", 0x56789a),
    ("yard.panel-border", "border", 0x6789ab),
];

fn theme(cx: &mut App, ext: &Extension) {
    ext.register_theme(
        cx,
        ThemeAsset::vscode(
            "Frame Colors",
            br##"{
        "colors": {
            "activityBar.background": "#123456", "activityBar.border": "#234567",
            "sideBar.background": "#345678", "sideBar.border": "#456789",
            "panel.background": "#56789a", "panel.border": "#6789ab",
            "editor.background": "#789abc"
        }
    }"##,
        )
        .appearance(ThemeAppearance::Dark),
    );
}

#[gpui::test]
fn default_workbench_colors_reference_the_effective_builtin_colors(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .application(yard::startup::application())
        .settings(json!({"theme":{"mode":"dark"}}))
        .boot(cx);

    for mode in ["dark", "light"] {
        app.write_settings(
            cx,
            json!({"theme":{"mode":mode,"color_customizations":{
                "border":"#aabbcc", "title_bar_background":"#234123", "panel_background":"#445566"
            }}}),
        );
        cx.read(|cx| {
            for (id, builtin, _) in TOKENS {
                let expected = color(builtin, cx).unwrap_or_else(|| panic!("missing {builtin}"));
                assert_eq!(color(id, cx), Some(expected), "{id} in {mode}");
            }
        });
    }
}

#[gpui::test]
fn all_six_vscode_colors_map_and_a_user_override_wins(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .application(yard::startup::application())
        .extension("frame_colors", theme)
        .extension("probe", workbench_support::populated)
        .settings(json!({"theme":{"mode":"dark","dark":"Frame Colors"}}))
        .boot(cx);
    cx.read(|cx| {
        assert_eq!(active_theme(cx), "Frame Colors");
        for (id, _, expected) in TOKENS {
            assert_eq!(color(id, cx), Some(rgb(expected).into()), "{id}");
        }
    });

    workbench_support::resize(app.window().into(), cx, 1200., 900.);
    let mut visual = app.visual(cx);
    for action in ["yard::TogglePanel", "yard::ToggleSecondarySideBar"] {
        workbench_support::dispatch(&mut visual, action);
    }
    app.draw(cx);
    visual.update(|window, _| {
        let quads = window.painted_quads();
        for (token, _, expected) in TOKENS {
            let expected = gpui::Hsla::from(rgb(expected));
            let painted = quads.iter().any(|quad| {
                quad.background == gpui::Background::from(expected) || quad.border_color == expected
            });
            assert_eq!(painted, !token.starts_with("yard.activity-bar-"), "{token}");
        }
        assert!(
            quads
                .iter()
                .any(|quad| quad.background
                    == gpui::Background::from(gpui::Hsla::from(rgb(0x789abc)))),
            "editor background"
        );
    });

    app.write_settings(
        cx,
        json!({"theme":{"mode":"dark","dark":"Frame Colors","color_customizations":{
            "yard.side-bar-border":"#abcdef"
        }}}),
    );
    cx.read(|cx| {
        for (id, _, expected) in TOKENS {
            let expected = if id == "yard.side-bar-border" {
                0xabcdef
            } else {
                expected
            };
            assert_eq!(color(id, cx), Some(rgb(expected).into()), "{id}");
        }
    });
}
