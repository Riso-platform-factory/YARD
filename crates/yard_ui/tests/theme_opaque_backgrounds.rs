//! Contract tests for `c6-theme-colours` (#166, first finding):
//! the four main backgrounds of a loaded theme are made opaque while keeping
//! their RGB, unrelated colours and user overrides keep their alpha, and
//! `window_background` answers `Transparent` on Linux and `Opaque` elsewhere.

#[allow(dead_code)]
#[path = "support/vscode.rs"]
mod support;

use gpui::{App, Hsla, Rgba, TestAppContext, WindowBackgroundAppearance};
use serde_json::{Value, json};
use support::ThemeHome;
use theme::ThemeRegistry;
use yard_ui::ThemeAsset;

const BG_RGB: u32 = 0x123456;
const SURFACE_RGB: u32 = 0x234567;
const ELEVATED_RGB: u32 = 0x345678;
const PANEL_RGB: u32 = 0x456789;
const OTHER_RGB: u32 = 0xabcdef;
const BORDER_RGB: u32 = 0x102030;
const TEXT_RGB: u32 = 0xf0e0d0;
const SELECT_RGB: u32 = 0x112233;

const ALPHAS: [(u8, &str); 3] = [(0x00, "00"), (0x80, "80"), (0xff, "ff")];

fn bytes(color: Hsla) -> [u8; 4] {
    let rgba = Rgba::from(color);
    [rgba.r, rgba.g, rgba.b, rgba.a].map(|channel| (channel * 255.).round() as u8)
}

fn hex_rgba(rgb: u32, alpha: &str) -> String {
    format!("#{rgb:06x}{alpha}")
}

fn opaque(rgb: u32) -> [u8; 4] {
    let [_, r, g, b] = rgb.to_be_bytes();
    [r, g, b, 0xff]
}

fn with_alpha(rgb: u32, alpha: u8) -> [u8; 4] {
    let [_, r, g, b] = rgb.to_be_bytes();
    [r, g, b, alpha]
}

fn composite_opaque(top: u32, bottom: u32) -> [u8; 4] {
    let [tr, tg, tb, ta] = top.to_be_bytes().map(f32::from);
    let [br, bg, bb, _] = bottom.to_be_bytes().map(f32::from);
    let alpha = ta / 255.;
    [
        (tr * alpha + br * (1. - alpha)).round() as u8,
        (tg * alpha + bg * (1. - alpha)).round() as u8,
        (tb * alpha + bb * (1. - alpha)).round() as u8,
        0xff,
    ]
}

#[track_caller]
fn assert_rgba(actual: Hsla, expected: [u8; 4], what: &str) {
    let actual_bytes = bytes(actual);
    assert_eq!(
        actual_bytes, expected,
        "{what}: got {actual_bytes:02x?}, expected {expected:02x?}"
    );
}

#[track_caller]
fn assert_rgba_near(actual: Hsla, expected: [u8; 4], what: &str) {
    let actual_bytes = bytes(actual);
    assert!(
        actual_bytes
            .iter()
            .zip(expected)
            .all(|(a, e)| a.abs_diff(e) <= 1),
        "{what}: got {actual_bytes:02x?}, expected {expected:02x?} (tolerance +/-1)"
    );
}

fn zed_theme_json(
    name: &str,
    alpha: &str,
    bg_rgb: u32,
    panel_rgb: u32,
    surface_rgb: u32,
    elevated_rgb: u32,
) -> Value {
    json!({
        "name": format!("{name} Family"),
        "author": "yard tests",
        "themes": [{
            "name": name,
            "appearance": "dark",
            "style": {
                "background": hex_rgba(bg_rgb, alpha),
                "surface.background": hex_rgba(surface_rgb, alpha),
                "elevated_surface.background": hex_rgba(elevated_rgb, alpha),
                "panel.background": hex_rgba(panel_rgb, alpha),
                "element.hover": hex_rgba(OTHER_RGB, "80"),
                "border": hex_rgba(BORDER_RGB, "40"),
                "text": hex_rgba(TEXT_RGB, "cc"),
                "players": [{ "selection": hex_rgba(SELECT_RGB, "80") }],
            }
        }]
    })
}

fn vscode_theme_json(
    name: &str,
    alpha: &str,
    bg_rgb: u32,
    panel_rgb: u32,
    surface_rgb: u32,
    elevated_rgb: u32,
) -> Value {
    json!({
        "name": name,
        "type": "dark",
        "colors": {
            "editor.background": hex_rgba(bg_rgb, alpha),
            "panel.background": hex_rgba(surface_rgb, alpha),
            "dropdown.background": hex_rgba(elevated_rgb, alpha),
            "sideBar.background": hex_rgba(panel_rgb, alpha),
            "checkbox.background": "#ff000080",
            "list.hoverBackground": hex_rgba(OTHER_RGB, "80"),
            "panel.border": hex_rgba(BORDER_RGB, "40"),
            "foreground": hex_rgba(TEXT_RGB, "cc"),
            "list.activeSelectionBackground": hex_rgba(SELECT_RGB, "80"),
        }
    })
}

fn boot(cx: &mut App, home: &ThemeHome, settings: Value) {
    home.write("settings.json", &json!({"theme": settings}).to_string());
    yard_settings::init(cx);
    yard_settings::load(cx, home.themes().with_file_name("settings.json"));
    yard_ui::init(cx);
}

fn write_customizations(cx: &mut TestAppContext, value: Value) {
    let task =
        cx.update(|cx| yard_settings::write_value(cx, "theme", "color_customizations", value));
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
        slot.borrow_mut()
            .take()
            .expect("write task did not complete"),
        yard_settings::WriteOutcome::Written
    );
}

fn assert_theme_opacity(
    cx: &App,
    name: &str,
    bg_rgb: u32,
    panel_rgb: u32,
    surface_rgb: u32,
    elevated_rgb: u32,
    is_vscode: bool,
) {
    let colors = ThemeRegistry::global(cx)
        .get(name)
        .unwrap()
        .styles
        .colors
        .clone();
    assert_rgba(
        colors.background,
        opaque(bg_rgb),
        &format!("{name}: background"),
    );
    assert_rgba(
        colors.surface_background,
        opaque(surface_rgb),
        &format!("{name}: surface_background"),
    );
    assert_rgba(
        colors.elevated_surface_background,
        opaque(elevated_rgb),
        &format!("{name}: elevated_surface_background"),
    );
    assert_rgba(
        colors.panel_background,
        opaque(panel_rgb),
        &format!("{name}: panel_background"),
    );
    // Unrelated colours keep their alpha.
    assert_rgba(
        colors.border,
        with_alpha(BORDER_RGB, 0x40),
        &format!("{name}: border keeps alpha"),
    );
    assert_rgba(
        colors.text,
        with_alpha(TEXT_RGB, 0xcc),
        &format!("{name}: text keeps alpha"),
    );
    if is_vscode {
        assert_rgba(
            colors.ghost_element_hover,
            with_alpha(OTHER_RGB, 0x80),
            &format!("{name}: ghost_element_hover keeps alpha"),
        );
        assert_rgba(
            colors.element_selected,
            with_alpha(SELECT_RGB, 0x80),
            &format!("{name}: element_selected keeps alpha"),
        );
        assert_rgba_near(
            colors.element_background,
            composite_opaque(0xff000080, (surface_rgb << 8) | 0xff),
            &format!("{name}: translucent checkbox composites over opaque surface_background"),
        );
    } else {
        assert_rgba(
            colors.element_hover,
            with_alpha(OTHER_RGB, 0x80),
            &format!("{name}: element_hover keeps alpha"),
        );
        assert_rgba(
            colors.element_selection_background,
            with_alpha(SELECT_RGB, 0x80),
            &format!("{name}: element_selection_background keeps alpha"),
        );
    }
    // Derived panel colours use the opaque panel colour.
    assert_rgba(
        colors.panel_overlay_background,
        opaque(panel_rgb),
        &format!("{name}: panel_overlay_background"),
    );
    assert_rgba_near(
        colors.panel_overlay_hover,
        composite_opaque((OTHER_RGB << 8) | 0x80, (panel_rgb << 8) | 0xff),
        &format!("{name}: panel_overlay_hover"),
    );
}

#[gpui::test]
fn zed_and_vscode_folder_themes_make_the_four_backgrounds_opaque(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    for (_, alpha) in ALPHAS {
        let zed_name = format!("Zed Folder {alpha}");
        let vscode_name = format!("VSCode Folder {alpha}");
        home.add(
            &format!("zed-{alpha}.json"),
            &zed_theme_json(
                &zed_name,
                alpha,
                BG_RGB,
                PANEL_RGB,
                SURFACE_RGB,
                ELEVATED_RGB,
            )
            .to_string(),
        );
        home.add(
            &format!("vscode-{alpha}.json"),
            &vscode_theme_json(
                &vscode_name,
                alpha,
                BG_RGB,
                PANEL_RGB,
                SURFACE_RGB,
                ELEVATED_RGB,
            )
            .to_string(),
        );
    }
    cx.update(|cx| {
        boot(cx, &home, json!({"mode": "dark"}));
        yard_ui::load_user_themes(cx, &home.themes());
        for (_, alpha) in ALPHAS {
            assert_theme_opacity(
                cx,
                &format!("Zed Folder {alpha}"),
                BG_RGB,
                PANEL_RGB,
                SURFACE_RGB,
                ELEVATED_RGB,
                false,
            );
            assert_theme_opacity(
                cx,
                &format!("VSCode Folder {alpha}"),
                BG_RGB,
                PANEL_RGB,
                SURFACE_RGB,
                ELEVATED_RGB,
                true,
            );
        }
    });
}

#[gpui::test]
fn embedded_zed_and_vscode_themes_make_the_four_backgrounds_opaque(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    cx.update(|cx| {
        boot(cx, &home, json!({"mode": "dark"}));
        for (order, (_, alpha)) in ALPHAS.iter().enumerate() {
            let zed_name = format!("Zed Embedded {alpha}");
            let zed_bytes: &'static [u8] = Box::leak(
                zed_theme_json(
                    &zed_name,
                    alpha,
                    BG_RGB,
                    PANEL_RGB,
                    SURFACE_RGB,
                    ELEVATED_RGB,
                )
                .to_string()
                .into_bytes()
                .into_boxed_slice(),
            );
            yard_ui::register_theme_asset(cx, "opaque-test", order, ThemeAsset::zed(zed_bytes));

            let vscode_name: &'static str =
                Box::leak(format!("VSCode Embedded {alpha}").into_boxed_str());
            let vscode_bytes: &'static [u8] = Box::leak(
                vscode_theme_json(
                    vscode_name,
                    alpha,
                    BG_RGB,
                    PANEL_RGB,
                    SURFACE_RGB,
                    ELEVATED_RGB,
                )
                .to_string()
                .into_bytes()
                .into_boxed_slice(),
            );
            yard_ui::register_theme_asset(
                cx,
                "opaque-test",
                order,
                ThemeAsset::vscode(vscode_name, vscode_bytes),
            );

            let bundled_name: &'static str =
                Box::leak(format!("VSCode Bundled Test {alpha}").into_boxed_str());
            yard_ui::load_bundled_vscode_for_test(
                cx,
                &format!("bundled-{alpha}.json"),
                bundled_name,
                vscode_bytes,
            );
        }

        for (_, alpha) in ALPHAS {
            assert_theme_opacity(
                cx,
                &format!("Zed Embedded {alpha}"),
                BG_RGB,
                PANEL_RGB,
                SURFACE_RGB,
                ELEVATED_RGB,
                false,
            );
            assert_theme_opacity(
                cx,
                &format!("VSCode Embedded {alpha}"),
                BG_RGB,
                PANEL_RGB,
                SURFACE_RGB,
                ELEVATED_RGB,
                true,
            );
            assert_theme_opacity(
                cx,
                &format!("VSCode Bundled Test {alpha}"),
                BG_RGB,
                PANEL_RGB,
                SURFACE_RGB,
                ELEVATED_RGB,
                true,
            );
        }
    });
}

#[gpui::test]
fn user_overrides_keep_alpha_and_removing_them_restores_opaque_backgrounds(
    cx: &mut TestAppContext,
) {
    let home = ThemeHome::new();
    home.add(
        "vscode-override.json",
        &vscode_theme_json(
            "VSCode Override",
            "80",
            BG_RGB,
            PANEL_RGB,
            SURFACE_RGB,
            ELEVATED_RGB,
        )
        .to_string(),
    );
    cx.update(|cx| {
        boot(
            cx,
            &home,
            json!({"mode": "dark", "dark": "VSCode Override"}),
        );
        yard_ui::register_theme_setting(cx);
        yard_ui::register_accessibility_setting(cx);
        yard_ui::load_user_themes(cx, &home.themes());
        yard_ui::finish_theme_startup(cx);
        assert_eq!(yard_ui::active_theme(cx), "VSCode Override");
        for (id, rgb) in [
            ("background", BG_RGB),
            ("surface_background", SURFACE_RGB),
            ("elevated_surface_background", ELEVATED_RGB),
            ("panel_background", PANEL_RGB),
        ] {
            assert_rgba(
                yard_ui::color(id, cx).unwrap(),
                opaque(rgb),
                &format!("initial {id}"),
            );
        }
    });

    write_customizations(
        cx,
        json!({
            "background": "#11223344",
            "surface_background": "#22334455",
            "elevated_surface_background": "#33445566",
            "panel_background": "#44556677",
        }),
    );
    cx.read(|cx| {
        assert_rgba(
            yard_ui::color("background", cx).unwrap(),
            [0x11, 0x22, 0x33, 0x44],
            "user override background keeps alpha",
        );
        assert_rgba(
            yard_ui::color("surface_background", cx).unwrap(),
            [0x22, 0x33, 0x44, 0x55],
            "user override surface_background keeps alpha",
        );
        assert_rgba(
            yard_ui::color("elevated_surface_background", cx).unwrap(),
            [0x33, 0x44, 0x55, 0x66],
            "user override elevated_surface_background keeps alpha",
        );
        assert_rgba(
            yard_ui::color("panel_background", cx).unwrap(),
            [0x44, 0x55, 0x66, 0x77],
            "user override panel_background keeps alpha",
        );
    });

    write_customizations(cx, json!({}));
    cx.read(|cx| {
        for (id, rgb) in [
            ("background", BG_RGB),
            ("surface_background", SURFACE_RGB),
            ("elevated_surface_background", ELEVATED_RGB),
            ("panel_background", PANEL_RGB),
        ] {
            assert_rgba(
                yard_ui::color(id, cx).unwrap(),
                opaque(rgb),
                &format!("restored {id}"),
            );
        }
    });
}

#[gpui::test]
fn reloaded_theme_files_keep_the_four_backgrounds_opaque(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    home.add(
        "zed-reload.json",
        &zed_theme_json(
            "Zed Reload",
            "80",
            BG_RGB,
            PANEL_RGB,
            SURFACE_RGB,
            ELEVATED_RGB,
        )
        .to_string(),
    );
    home.add(
        "vscode-reload.json",
        &vscode_theme_json(
            "VSCode Reload",
            "80",
            BG_RGB,
            PANEL_RGB,
            SURFACE_RGB,
            ELEVATED_RGB,
        )
        .to_string(),
    );
    cx.update(|cx| {
        boot(cx, &home, json!({"mode": "dark"}));
        yard_ui::load_user_themes(cx, &home.themes());
        assert_theme_opacity(
            cx,
            "Zed Reload",
            BG_RGB,
            PANEL_RGB,
            SURFACE_RGB,
            ELEVATED_RGB,
            false,
        );
        assert_theme_opacity(
            cx,
            "VSCode Reload",
            BG_RGB,
            PANEL_RGB,
            SURFACE_RGB,
            ELEVATED_RGB,
            true,
        );
    });

    let new_bg = 0x104060;
    let new_panel = 0x205070;
    let new_surface = 0x306080;
    let new_elevated = 0x407090;
    home.add(
        "zed-reload.json",
        &zed_theme_json(
            "Zed Reload",
            "00",
            new_bg,
            new_panel,
            new_surface,
            new_elevated,
        )
        .to_string(),
    );
    home.add(
        "vscode-reload.json",
        &vscode_theme_json(
            "VSCode Reload",
            "00",
            new_bg,
            new_panel,
            new_surface,
            new_elevated,
        )
        .to_string(),
    );
    cx.update(|cx| {
        yard_ui::load_user_themes(cx, &home.themes());
        assert_theme_opacity(
            cx,
            "Zed Reload",
            new_bg,
            new_panel,
            new_surface,
            new_elevated,
            false,
        );
        assert_theme_opacity(
            cx,
            "VSCode Reload",
            new_bg,
            new_panel,
            new_surface,
            new_elevated,
            true,
        );
    });
}

#[gpui::test]
fn window_background_is_transparent_only_on_linux_for_bundled_and_appearance_themes(
    cx: &mut TestAppContext,
) {
    let expected = if cfg!(target_os = "linux") {
        WindowBackgroundAppearance::Transparent
    } else {
        WindowBackgroundAppearance::Opaque
    };
    let home = ThemeHome::new();
    home.add(
        "appearance.json",
        &json!({
            "name": "Appearance Family",
            "author": "yard tests",
            "themes": [
                {
                    "name": "Transparent Appearance",
                    "appearance": "dark",
                    "style": {
                        "background.appearance": "transparent",
                        "background": "#101010",
                    }
                },
                {
                    "name": "Blurred Appearance",
                    "appearance": "light",
                    "style": {
                        "background.appearance": "blurred",
                        "background": "#f0f0f0",
                    }
                },
            ]
        })
        .to_string(),
    );
    cx.update(|cx| {
        boot(cx, &home, json!({"mode": "dark"}));
        yard_ui::register_theme_setting(cx);
        yard_ui::register_accessibility_setting(cx);
        yard_ui::load_user_themes(cx, &home.themes());
        yard_ui::finish_theme_startup(cx);
    });
    for name in [
        "One Dark",
        "One Light",
        "Dark+",
        "Light+",
        "Dark Modern",
        "Light Modern",
        "Dark High Contrast",
        "Light High Contrast",
        "Transparent Appearance",
        "Blurred Appearance",
    ] {
        cx.update(|cx| yard_ui::choose_theme(cx, name));
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(yard_ui::active_theme(cx), name);
            assert_eq!(yard_ui::window_background(cx), expected, "{name}");
        });
    }
}
