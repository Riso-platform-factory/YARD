#[path = "support/vscode.rs"]
mod support;

use gpui::{App, Rgba, TestAppContext};
use serde_json::json;
use support::ThemeHome;
use yard_ui::{ColorDefinition, ThemeAppearance, color};

macro_rules! add {
    ($home:expr, $file:literal) => {
        $home.add($file, include_str!(concat!("fixtures/vscode/", $file)))
    };
}

fn boot(cx: &mut App, home: &ThemeHome, settings: serde_json::Value) {
    home.write("settings.json", &json!({"theme": settings}).to_string());
    yard_settings::init(cx);
    yard_settings::load(cx, home.themes().with_file_name("settings.json"));
    yard_ui::init(cx);
}

fn activate(cx: &mut App, home: &ThemeHome, settings: serde_json::Value, expected: &str) {
    boot(cx, home, settings);
    yard_ui::load_user_themes(cx, &home.themes());
    yard_ui::apply_theme_setting(cx);
    assert_eq!(yard_ui::active_theme(cx), expected);
}

fn expect(cx: &App, id: &str, rgba: u32) {
    let actual = color(id, cx).map(|color| {
        let rgba = Rgba::from(color);
        u32::from_be_bytes([rgba.r, rgba.g, rgba.b, rgba.a].map(|v| (v * 255.).round() as u8))
    });
    assert_eq!(actual, Some(rgba), "{id}");
}

fn expect_rgb(cx: &App, id: &str, rgb: u32) {
    expect(cx, id, (rgb << 8) | 0xff);
}

#[gpui::test]
fn jsonc_hex_and_filename_work_beside_native_families(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    add!(home, "hex.json");
    add!(home, "native.json");
    cx.update(|cx| {
        activate(cx, &home, json!({"mode":"dark","dark":"hex"}), "hex");
        expect(cx, "text", 0xaabbccff);
        expect(cx, "text_disabled", 0x11223344);
        expect(cx, "text_muted", 0x123456ff);
        expect(cx, "text_placeholder", 0x12345678);
        use theme::ActiveTheme as _;
        let keyword = cx.theme().styles.syntax.style_for_name("keyword");
        assert_ne!(
            keyword.and_then(|style| style.color),
            Some(gpui::rgb(0x123abc).into())
        );
    });
    cx.update(|cx| yard_ui::choose_theme(cx, "Native Example"));
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "Native Example");
        expect_rgb(cx, "background", 0xeaeaea);
        expect_rgb(cx, "editor_background", 0xbbbbbb);
    });
}

#[gpui::test]
fn native_family_still_loads_without_any_vscode_files(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    add!(home, "native.json");
    cx.update(|cx| {
        activate(
            cx,
            &home,
            json!({"mode":"light","light":"Native Example"}),
            "Native Example",
        );
        expect_rgb(cx, "background", 0xeaeaea);
        expect_rgb(cx, "editor_background", 0xbbbbbb);
    });
}

#[gpui::test]
fn invalid_values_are_ignored_without_losing_valid_colors(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    add!(home, "invalid.json");
    let original = cx.update(|cx| {
        boot(cx, &home, json!({"mode":"dark","dark":"Invalid Values"}));
        color("text", cx)
    });
    cx.update(|cx| {
        yard_ui::load_user_themes(cx, &home.themes());
        yard_ui::apply_theme_setting(cx);
        assert_eq!(yard_ui::active_theme(cx), "Invalid Values");
        expect_rgb(cx, "background", 0xd11a39);
        assert_eq!(color("text", cx), original);
    });
}

#[gpui::test]
fn all_workbench_mappings_prefer_primary_ids(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    add!(home, "mapping.json");
    cx.update(|cx| {
        activate(
            cx,
            &home,
            json!({"mode":"dark","dark":"Mapping"}),
            "Mapping",
        );
        for (id, rgb) in [
            ("text", 0x112201),
            ("text_disabled", 0x112202),
            ("text_muted", 0x112203),
            ("text_placeholder", 0x112204),
            ("icon", 0x112205),
            ("text_accent", 0x112206),
            ("link_text_hover", 0x112207),
            ("background", 0x112208),
            ("editor_background", 0x112208),
            ("editor_foreground", 0x112209),
            ("panel_background", 0x11220a),
            ("surface_background", 0x11220b),
            ("elevated_surface_background", 0x11220c),
            ("element_background", 0x11220d),
            ("ghost_element_hover", 0x11220f),
            ("element_selected", 0x112210),
            ("ghost_element_selected", 0x112210),
            ("element_selection_background", 0x112211),
            ("drop_target_background", 0x112212),
            ("border_focused", 0x112213),
            ("border_selected", 0x112214),
            ("border_variant", 0x112215),
            ("border", 0x112216),
            ("status_bar_background", 0x112217),
            ("title_bar_background", 0x112218),
            ("title_bar_inactive_background", 0x112219),
            ("toolbar_background", 0x11221a),
            ("tab_bar_background", 0x11221b),
            ("tab_active_background", 0x11221c),
            ("tab_inactive_background", 0x11221d),
            ("pane_group_border", 0x11221e),
            ("scrollbar_thumb_background", 0x11221f),
            ("scrollbar_thumb_hover_background", 0x112220),
            ("scrollbar_thumb_active_background", 0x112221),
        ] {
            expect_rgb(cx, id, rgb);
        }
        // element_hover and element_active are 4% and 8% tints of text over element_background.
        for (id, alpha) in [("element_hover", 0.04_f32), ("element_active", 0.08_f32)] {
            let actual = Rgba::from(color(id, cx).unwrap());
            let actual_bytes =
                [actual.r, actual.g, actual.b, actual.a].map(|v| (v * 255.).round() as u8);
            let base = 0x11220dff_u32.to_be_bytes();
            let text = 0x112201ff_u32.to_be_bytes();
            let expected = [
                (f32::from(base[0]) * (1. - alpha) + f32::from(text[0]) * alpha).round() as u8,
                (f32::from(base[1]) * (1. - alpha) + f32::from(text[1]) * alpha).round() as u8,
                (f32::from(base[2]) * (1. - alpha) + f32::from(text[2]) * alpha).round() as u8,
                0xff,
            ];
            assert!(
                actual_bytes
                    .iter()
                    .zip(expected)
                    .all(|(a, e)| a.abs_diff(e) <= 1),
                "{id}: got {actual_bytes:02x?}, expected {expected:02x?}"
            );
        }
    });
}

#[gpui::test]
fn all_workbench_fallback_ids_are_used_when_primaries_are_absent(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    add!(home, "fallbacks.json");
    cx.update(|cx| {
        activate(
            cx,
            &home,
            json!({"mode":"light","light":"Fallbacks"}),
            "Fallbacks",
        );
        for (id, rgb) in [
            ("text", 0x010203),
            ("panel_background", 0x020304),
            ("elevated_surface_background", 0x030405),
            ("element_hover", 0x040506),
            ("border_focused", 0x050607),
            ("border_variant", 0x060708),
        ] {
            expect_rgb(cx, id, rgb);
        }
    });
}

#[gpui::test]
fn includes_overlay_remove_inherit_type_and_keep_the_one_light_base(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    home.add(
        "parents/base.json",
        include_str!("fixtures/vscode/base.json"),
    );
    add!(home, "child.json");
    let base = cx.update(|cx| {
        boot(cx, &home, json!({"mode":"light"}));
        yard_ui::apply_theme_setting(cx);
        assert_eq!(yard_ui::active_theme(cx), "One Light");
        let base = [
            "status_bar_background",
            "terminal_background",
            "tab_active_background",
        ]
        .map(|key| (key, color(key, cx).expect("built-in color")));
        yard_ui::load_user_themes(cx, &home.themes());
        assert!(yard_ui::theme_list(cx).iter().any(|entry| {
            entry.name == "Include Child" && matches!(entry.appearance, ThemeAppearance::Light)
        }));
        base
    });
    cx.update(|cx| yard_ui::choose_theme(cx, "Include Child"));
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "Include Child");
        expect_rgb(cx, "text", 0x304050);
        expect_rgb(cx, "editor_background", 0x203040);
        for (key, original) in base {
            assert_eq!(color(key, cx), Some(original), "{key}");
        }
    });
}

#[gpui::test]
fn invalid_include_roots_are_refused_and_eight_edges_are_accepted(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    home.add_refused_themes();
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::load_user_themes(cx, &home.themes());
        let themes = yard_ui::theme_list(cx);
        for name in [
            "Cycle Sample",
            "Escape Sample",
            "Depth Sample",
            "Absolute Sample",
            #[cfg(unix)]
            "Symlink Include",
        ] {
            assert!(!themes.iter().any(|entry| entry.name == name), "{name}");
        }
        assert!(themes.iter().any(|entry| entry.name == "At Limit"));
    });
}

#[cfg(unix)]
#[gpui::test]
fn top_level_symlink_to_a_native_family_outside_themes_loads(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    home.write(
        "dotfiles/native.json",
        include_str!("fixtures/vscode/native.json"),
    );
    home.link("linked-native.json", "dotfiles/native.json");
    cx.update(|cx| {
        activate(
            cx,
            &home,
            json!({"mode":"light","light":"Native Example"}),
            "Native Example",
        );
        expect_rgb(cx, "background", 0xeaeaea);
    });
}

#[gpui::test]
fn unrelated_themes_field_is_ignored_at_top_level_and_in_include(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    add!(home, "unrelated-themes.json");
    home.add(
        "include-unrelated.json",
        r#"{"name":"Includes Unrelated","include":"./unrelated-themes.json"}"#,
    );
    cx.update(|cx| {
        activate(
            cx,
            &home,
            json!({"mode":"dark","dark":"Unrelated Themes"}),
            "Unrelated Themes",
        );
        expect_rgb(cx, "background", 0x314159);
    });
    cx.update(|cx| yard_ui::choose_theme(cx, "Includes Unrelated"));
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "Includes Unrelated");
        expect_rgb(cx, "background", 0x314159);
    });
}

#[gpui::test]
fn registered_colors_use_only_yard_colors_and_resolve_with_overrides(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    home.add(
        "parents/base.json",
        include_str!("fixtures/vscode/base.json"),
    );
    add!(home, "child.json");
    add!(home, "native.json");
    cx.update(|cx| {
        boot(cx, &home, json!({"mode":"light","light":"Include Child"}));
        yard_ui::load_user_themes(cx, &home.themes());
        yard_ui::apply_theme_setting(cx);
        assert_eq!(yard_ui::active_theme(cx), "Include Child");
        assert_eq!(color("future.badge", cx), None);
        let editor = yard_ui::claim_color_namespace(cx, "editor").unwrap();
        let future = yard_ui::claim_color_namespace(cx, "future").unwrap();
        yard_ui::close_color_namespace_claims(cx);
        yard_ui::register_colors(
            cx,
            &editor,
            &[
                ColorDefinition::new("badge", "Badge")
                    .light(gpui::rgb(0x010101))
                    .dark(gpui::rgb(0x020202)),
                ColorDefinition::new("parent", "Inherited")
                    .light(gpui::rgb(0x030303))
                    .dark(gpui::rgb(0x040404)),
                ColorDefinition::new("colors_only", "Workbench collision")
                    .light(gpui::rgb(0x050505))
                    .dark(gpui::rgb(0x060606)),
                ColorDefinition::new("alias", "Reference to badge")
                    .light(yard_ui::Color::Token("editor.badge"))
                    .dark(yard_ui::Color::Token("editor.badge")),
            ],
        );
        yard_ui::register_colors(
            cx,
            &future,
            &[
                ColorDefinition::new("badge", "Registered after themes loaded")
                    .light(gpui::rgb(0x070707))
                    .dark(gpui::rgb(0x080808)),
            ],
        );
        yard_ui::describe_theme_settings(cx);
        expect_rgb(cx, "editor.badge", 0x708090);
        expect_rgb(cx, "editor.alias", 0x708090);
        expect_rgb(cx, "editor.parent", 0x506070);
        expect_rgb(cx, "editor.colors_only", 0x050505);
        expect_rgb(cx, "future.badge", 0x607080);
        assert_eq!(color("future.unregistered", cx), None);
        assert_eq!(color("editor.drop", cx), None);
    });
    let task = cx.update(|cx| {
        yard_settings::write_value(
            cx,
            "theme",
            "color_customizations",
            json!({
                "editor.badge": "#a1b2c3",
                "[Include Child]": {"editor.badge": "#c3b2a1"}
            }),
        )
    });
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    assert_eq!(
        slot.borrow_mut().take().expect("task did not complete"),
        yard_settings::WriteOutcome::Written
    );
    cx.read(|cx| {
        expect_rgb(cx, "editor.badge", 0xc3b2a1);
        expect_rgb(cx, "editor.alias", 0xc3b2a1);
    });
    cx.update(|cx| yard_ui::choose_theme(cx, "Native Example"));
    cx.run_until_parked();
    cx.read(|cx| expect_rgb(cx, "editor.badge", 0xa1b2c3));
    let task =
        cx.update(|cx| yard_settings::write_value(cx, "theme", "color_customizations", json!({})));
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    assert_eq!(
        slot.borrow_mut().take().expect("task did not complete"),
        yard_settings::WriteOutcome::Written
    );
    cx.read(|cx| {
        expect_rgb(cx, "editor.badge", 0xabbccd);
        expect_rgb(cx, "future.badge", 0x070707);
    });
}

#[gpui::test]
fn appearance_and_contrast_of_each_type_drive_registered_defaults(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    add!(home, "dark.json");
    add!(home, "light.json");
    add!(home, "hc-black.json");
    add!(home, "hc-light.json");
    add!(home, "default-dark.json");
    add!(home, "native.json");
    let original = cx.update(|cx| {
        boot(cx, &home, json!({"mode":"dark"}));
        yard_ui::apply_theme_setting(cx);
        let original = color("tab_active_background", cx);
        yard_ui::load_user_themes(cx, &home.themes());
        let owner = yard_ui::claim_color_namespace(cx, "sample").unwrap();
        yard_ui::close_color_namespace_claims(cx);
        yard_ui::register_colors(
            cx,
            &owner,
            &[ColorDefinition::new("tone", "Contrast sample")
                .dark(gpui::rgb(0x111111))
                .light(gpui::rgb(0x222222))
                .high_contrast_dark(gpui::rgb(0x333333))
                .high_contrast_light(gpui::rgb(0x444444))],
        );
        yard_ui::describe_theme_settings(cx);
        original
    });
    for (name, light, normal, high) in [
        ("Dark Sample", false, 0x111111, 0x333333),
        ("Light Sample", true, 0x222222, 0x444444),
        ("HC Dark Sample", false, 0x333333, 0x333333),
        ("HC Light Sample", true, 0x444444, 0x444444),
        ("Default Dark", false, 0x111111, 0x333333),
        ("Native Contrast", false, 0x333333, 0x333333),
    ] {
        cx.update(|cx| {
            let entry = yard_ui::theme_list(cx)
                .into_iter()
                .find(|entry| entry.name == name)
                .unwrap();
            assert_eq!(
                matches!(entry.appearance, ThemeAppearance::Light),
                light,
                "{name}"
            );
            yard_ui::choose_theme(cx, name);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(yard_ui::active_theme(cx), name);
            expect_rgb(cx, "sample.tone", normal);
            yard_ui::set_high_contrast(cx, true);
            expect_rgb(cx, "sample.tone", high);
            yard_ui::set_high_contrast(cx, false);
            expect_rgb(cx, "sample.tone", normal);
            if name == "Default Dark" {
                assert_eq!(color("tab_active_background", cx), original);
            }
        });
    }
}

#[gpui::test]
fn user_vscode_themes_shadow_a_bundled_theme_and_earlier_native_file(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    add!(home, "one.json");
    add!(home, "early.json");
    add!(home, "late.json");
    cx.update(|cx| {
        activate(cx, &home, json!({"mode":"dark"}), "One Dark");
        expect_rgb(cx, "background", 0x9abcde);
    });
    cx.update(|cx| yard_ui::choose_theme(cx, "Shared Sample"));
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "Shared Sample");
        expect_rgb(cx, "background", 0x222222);
    });
}
