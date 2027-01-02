use super::Severity;
use super::messages::count_text;
use super::progress::percentage_text;
use crate::{
    A11yPreferences, IconId, IconName, ProductIconTheme, apply_theme_setting,
    claim_color_namespace, finish_theme_startup,
    forced_colors::{PaletteSource, SystemColorRole},
    forced_colors_active, icon_id, register_accessibility_setting,
    register_owned_product_icon_theme, set_system_a11y_preferences_for_test,
    set_system_forced_colors_for_test,
};
use gpui::{App, Rgba, TestAppContext};
use theme::ActiveTheme;

#[test]
fn percentage_text_rounds_and_formats_endpoints() {
    for (fraction, expected) in [
        (0.0, "0%"),
        (0.004, "0%"),
        (0.006, "1%"),
        (0.25, "25%"),
        (1.0 / 3.0, "33%"),
        (2.0 / 3.0, "67%"),
        (0.994, "99%"),
        (0.996, "100%"),
        (1.0, "100%"),
    ] {
        assert_eq!(
            percentage_text(fraction).as_ref(),
            expected,
            "fraction={fraction}"
        );
    }
}

#[test]
fn count_text_caps_above_ninety_nine() {
    for (count, expected) in [
        (0, "0"),
        (1, "1"),
        (99, "99"),
        (100, "99+"),
        (12_345, "99+"),
        (usize::MAX, "99+"),
    ] {
        assert_eq!(count_text(count).as_ref(), expected, "count={count}");
    }
}

fn rgb(hex: u32) -> Rgba {
    let [_, r, g, b] = hex.to_be_bytes();
    Rgba {
        r: f32::from(r) / 255.,
        g: f32::from(g) / 255.,
        b: f32::from(b) / 255.,
        a: 1.,
    }
}

const FORCED_WINDOW: u32 = 0x102030;
const FORCED_WINDOW_TEXT: u32 = 0xF0E0D0;

fn colorref(rgb: u32) -> u32 {
    let [_, r, g, b] = rgb.to_be_bytes();
    u32::from_le_bytes([r, g, b, 0])
}

struct ForcedPalette;

impl PaletteSource for ForcedPalette {
    fn read_color(&mut self, role: SystemColorRole) -> Result<u32, &'static str> {
        let color = match role {
            SystemColorRole::Window => FORCED_WINDOW,
            SystemColorRole::WindowText => FORCED_WINDOW_TEXT,
            SystemColorRole::ButtonFace => 0x203040,
            SystemColorRole::ButtonText => 0xE0F0FF,
            SystemColorRole::Highlight => 0x3366CC,
            SystemColorRole::HighlightText => 0xFFFFFF,
            SystemColorRole::GrayText => 0x888888,
            SystemColorRole::Hotlight => 0x44AAFF,
        };
        Ok(colorref(color))
    }
}

fn appearance_snapshot(cx: &App) -> [(Severity, IconName, gpui::Hsla, gpui::Hsla, gpui::Hsla); 4] {
    [
        Severity::Info,
        Severity::Success,
        Severity::Warning,
        Severity::Error,
    ]
    .map(|severity| {
        let (icon, fg, bg, border) = severity.appearance(cx);
        (severity, icon, fg, bg, border)
    })
}

fn init_with_settings(cx: &mut App, contents: &str) -> tempfile::NamedTempFile {
    let settings = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(settings.path(), contents).unwrap();
    yard_settings::init(cx);
    yard_settings::load(cx, settings.path().to_path_buf());
    crate::init(cx);
    apply_theme_setting(cx);
    settings
}

#[gpui::test]
fn severity_appearance_follows_theme_status_triplets_and_forced_colors(cx: &mut TestAppContext) {
    let mut triplets_by_mode = Vec::new();
    for mode in ["dark", "light"] {
        let app = cx.new_app();
        let _settings =
            app.update(|cx| init_with_settings(cx, &format!(r#"{{"theme":{{"mode":"{mode}"}}}}"#)));
        let snapshot = app.read(|cx| {
            let status = cx.theme().status();
            let expected = [
                (
                    Severity::Info,
                    IconName::Info,
                    status.info,
                    status.info_background,
                    status.info_border,
                ),
                (
                    Severity::Success,
                    IconName::Check,
                    status.success,
                    status.success_background,
                    status.success_border,
                ),
                (
                    Severity::Warning,
                    IconName::Warning,
                    status.warning,
                    status.warning_background,
                    status.warning_border,
                ),
                (
                    Severity::Error,
                    IconName::XCircle,
                    status.error,
                    status.error_background,
                    status.error_border,
                ),
            ];
            let actual = appearance_snapshot(cx);
            assert_eq!(actual, expected, "{mode}");
            actual.map(|(_, _, fg, bg, border)| (fg, bg, border))
        });
        triplets_by_mode.push(snapshot);
    }
    for (dark, light) in triplets_by_mode[0].into_iter().zip(triplets_by_mode[1]) {
        assert_ne!(dark, light, "callout appearance must follow theme mode");
    }

    let app = cx.new_app();
    let _settings = app.update(|cx| {
        let settings = init_with_settings(cx, r#"{"theme":{"mode":"dark"}}"#);
        register_accessibility_setting(cx);
        set_system_forced_colors_for_test(cx, ForcedPalette);
        set_system_a11y_preferences_for_test(
            cx,
            A11yPreferences {
                high_contrast: Some(true),
                ..Default::default()
            },
        );
        finish_theme_startup(cx);
        assert!(forced_colors_active(cx));
        settings
    });
    app.read(|cx| {
        let window_color: gpui::Hsla = rgb(FORCED_WINDOW).into();
        let window_text: gpui::Hsla = rgb(FORCED_WINDOW_TEXT).into();
        let expected = [
            (Severity::Info, IconName::Info),
            (Severity::Success, IconName::Check),
            (Severity::Warning, IconName::Warning),
            (Severity::Error, IconName::XCircle),
        ]
        .map(|(severity, icon)| (severity, icon, window_text, window_color, window_text));
        assert_eq!(
            appearance_snapshot(cx),
            expected,
            "forced colors must keep severity icons and map fg/border to WindowText and bg to Window"
        );
    });
}

const OVERRIDE: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2 2h12v12H2z"/></svg>"#;

#[gpui::test]
fn product_icon_theme_replaces_load_circle_bytes(cx: &mut TestAppContext) {
    for override_icon in [false, true] {
        let app = cx.new_app();
        let settings = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(
            settings.path(),
            r#"{"theme":{"product_icon_theme":"Feedback test"}}"#,
        )
        .unwrap();
        app.update(|cx| {
            yard_settings::init(cx);
            crate::init(cx);
            if override_icon {
                yard_settings::load(cx, settings.path().to_path_buf());
                let owner = claim_color_namespace(cx, "feedback-test").unwrap();
                owner.with_icon_init(cx, |cx| {
                    register_owned_product_icon_theme(
                        cx,
                        "feedback-test",
                        Some(&owner),
                        ProductIconTheme::new("Feedback test").icon("yard.load_circle", OVERRIDE),
                    );
                });
                apply_theme_setting(cx);
            }
            let registered = icon_id(cx, "yard.load_circle").expect("yard.load_circle registered");
            let builtin = IconId::from(IconName::LoadCircle);
            let expected = if override_icon {
                OVERRIDE
            } else {
                IconName::LoadCircle.bytes()
            };
            assert_eq!(registered.as_str(), "yard.load_circle");
            assert_eq!(registered.bytes(cx), expected);
            assert_eq!(builtin.bytes(cx), expected);
        });
    }
}
