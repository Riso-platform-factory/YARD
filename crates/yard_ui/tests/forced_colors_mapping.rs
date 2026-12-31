//! Mapping tests for `yard_ui/forced_colors` (windows-forced-colors #52, part B):
//! every YARD UI theme color token maps to its exact system color role from
//! `docs/src/development/windows-forced-colors.md`, status colors become
//! `WindowText` on `Window`, text selection becomes `Highlight` (with caret in
//! `WindowText`), disabled tokens keep no transparency fade, and unmapped
//! tokens (syntax, terminal, vim, version control) are left as they are.
//!
//! Seams this file assumes (part B adds `role_for` and the theme overlay;
//! until `role_for` exists, this file does not compile):
//! - `yard_ui::forced_colors::role_for(token: &str) -> Option<SystemColorRole>`:
//!   maps each YARD UI theme color token name (the mapped `ThemeColors` tokens
//!   and the four `StatusColors` triplets `info`/`success`/`warning`/`error`
//!   with their `*_background` and `*_border` names) to `Some(role)`, and
//!   returns `None` for tokens with no system role (`terminal_*`, `vim_*`,
//!   `version_control_*`, unknown names).
//! - Under `#[cfg(feature = "test-support")]`, boots `yard_ui` with the part A
//!   seams (`set_system_a11y_preferences_for_test`,
//!   `set_system_forced_colors_for_test`) and verifies the live overlay across
//!   `yard_ui::color(id, cx)`, `yard_ui::palette(cx)`, `cx.theme().colors()`,
//!   `cx.theme().status()`, and `cx.theme().players().local()`.

use yard_ui::forced_colors::{SystemColorRole, role_for};

#[cfg(feature = "test-support")]
use gpui::{App, Hsla, Rgba, TestAppContext};
#[cfg(feature = "test-support")]
use theme::ActiveTheme;
#[cfg(feature = "test-support")]
use yard_ui::forced_colors::{PaletteSource, active_palette};

/// Complete contract mapping for YARD's UI `ThemeColors` tokens.
const MAPPED_THEME_TOKENS: &[(&str, SystemColorRole)] = &[
    // Surfaces -> Window
    ("background", SystemColorRole::Window),
    ("surface_background", SystemColorRole::Window),
    ("elevated_surface_background", SystemColorRole::Window),
    ("panel_background", SystemColorRole::Window),
    ("panel_overlay_background", SystemColorRole::Window),
    ("status_bar_background", SystemColorRole::Window),
    ("title_bar_background", SystemColorRole::Window),
    ("title_bar_inactive_background", SystemColorRole::Window),
    ("toolbar_background", SystemColorRole::Window),
    ("tab_bar_background", SystemColorRole::Window),
    ("tab_inactive_background", SystemColorRole::Window),
    ("tab_active_background", SystemColorRole::Window),
    ("ghost_element_background", SystemColorRole::Window),
    ("ghost_element_disabled", SystemColorRole::Window),
    ("scrollbar_track_background", SystemColorRole::Window),
    ("content_background", SystemColorRole::Window),
    ("editor_background", SystemColorRole::Window),
    // Text and icons on Window -> WindowText
    ("text", SystemColorRole::WindowText),
    ("text_muted", SystemColorRole::WindowText),
    ("text_placeholder", SystemColorRole::WindowText),
    ("content_foreground", SystemColorRole::WindowText),
    ("editor_foreground", SystemColorRole::WindowText),
    ("icon", SystemColorRole::WindowText),
    ("icon_muted", SystemColorRole::WindowText),
    ("icon_placeholder", SystemColorRole::WindowText),
    // Borders, dividers, and focus outer stroke -> WindowText
    ("border", SystemColorRole::WindowText),
    ("border_variant", SystemColorRole::WindowText),
    ("border_focused", SystemColorRole::WindowText),
    ("panel_focused_border", SystemColorRole::WindowText),
    ("pane_focused_border", SystemColorRole::WindowText),
    ("pane_group_border", SystemColorRole::WindowText),
    ("panel_indent_guide", SystemColorRole::WindowText),
    ("scrollbar_track_border", SystemColorRole::WindowText),
    // Filled controls -> ButtonFace / ButtonText
    ("element_background", SystemColorRole::ButtonFace),
    ("element_disabled", SystemColorRole::ButtonFace),
    ("scrollbar_thumb_background", SystemColorRole::ButtonFace),
    ("scrollbar_thumb_border", SystemColorRole::ButtonText),
    // Hover, pressed, selected, search match, drop target -> Highlight / HighlightText
    ("element_hover", SystemColorRole::Highlight),
    ("element_active", SystemColorRole::Highlight),
    ("element_selected", SystemColorRole::Highlight),
    ("element_selection_background", SystemColorRole::Highlight),
    ("ghost_element_hover", SystemColorRole::Highlight),
    ("ghost_element_active", SystemColorRole::Highlight),
    ("ghost_element_selected", SystemColorRole::Highlight),
    ("panel_overlay_hover", SystemColorRole::Highlight),
    ("panel_indent_guide_hover", SystemColorRole::Highlight),
    ("panel_indent_guide_active", SystemColorRole::Highlight),
    ("search_match_background", SystemColorRole::Highlight),
    ("search_active_match_background", SystemColorRole::Highlight),
    ("drop_target_background", SystemColorRole::Highlight),
    (
        "scrollbar_thumb_hover_background",
        SystemColorRole::Highlight,
    ),
    (
        "scrollbar_thumb_active_background",
        SystemColorRole::Highlight,
    ),
    ("border_selected", SystemColorRole::HighlightText),
    ("drop_target_border", SystemColorRole::HighlightText),
    // Disabled -> GrayText (opaque, no transparency fade)
    ("text_disabled", SystemColorRole::GrayText),
    ("icon_disabled", SystemColorRole::GrayText),
    ("border_disabled", SystemColorRole::GrayText),
    // Links and accents -> Hotlight
    ("text_accent", SystemColorRole::Hotlight),
    ("icon_accent", SystemColorRole::Hotlight),
    ("link_text_hover", SystemColorRole::Hotlight),
];

/// Status colors become WindowText (foreground/border) on Window (background).
const MAPPED_STATUS_TOKENS: &[(&str, SystemColorRole)] = &[
    ("info", SystemColorRole::WindowText),
    ("info_border", SystemColorRole::WindowText),
    ("info_background", SystemColorRole::Window),
    ("success", SystemColorRole::WindowText),
    ("success_border", SystemColorRole::WindowText),
    ("success_background", SystemColorRole::Window),
    ("warning", SystemColorRole::WindowText),
    ("warning_border", SystemColorRole::WindowText),
    ("warning_background", SystemColorRole::Window),
    ("error", SystemColorRole::WindowText),
    ("error_border", SystemColorRole::WindowText),
    ("error_background", SystemColorRole::Window),
];

/// Tokens with no system role must stay unmapped.
const UNMAPPED_TOKENS: &[&str] = &[
    "terminal_background",
    "terminal_foreground",
    "terminal_ansi_black",
    "terminal_ansi_red",
    "terminal_ansi_green",
    "terminal_ansi_blue",
    "vim_normal_background",
    "vim_insert_background",
    "version_control_added",
    "version_control_deleted",
    "version_control_modified",
    "unknown_token",
];

#[test]
fn role_for_maps_every_ui_token_family_to_its_contract_role() {
    for &(token, expected) in MAPPED_THEME_TOKENS.iter().chain(MAPPED_STATUS_TOKENS) {
        assert_eq!(
            role_for(token),
            Some(expected),
            "{token} must map to {expected:?}"
        );
    }
    for &token in UNMAPPED_TOKENS {
        assert_eq!(
            role_for(token),
            None,
            "{token} has no system role and must stay unmapped"
        );
    }
}

#[test]
fn role_for_matches_legacy_and_content_aliases() {
    assert_eq!(role_for("editor_background"), Some(SystemColorRole::Window));
    assert_eq!(
        role_for("content_background"),
        role_for("editor_background")
    );
    assert_eq!(
        role_for("editor_foreground"),
        Some(SystemColorRole::WindowText)
    );
    assert_eq!(
        role_for("content_foreground"),
        role_for("editor_foreground")
    );
}

#[test]
fn all_eight_system_roles_are_covered_by_the_mapping() {
    for role in SystemColorRole::ALL {
        assert!(
            MAPPED_THEME_TOKENS
                .iter()
                .chain(MAPPED_STATUS_TOKENS)
                .any(|&(_, mapped)| mapped == role),
            "{role:?} must be used by at least one mapped token"
        );
    }
}

#[cfg(feature = "test-support")]
mod overlay {
    use super::*;
    use std::path::PathBuf;

    type Roles = [u32; 8];

    /// Eight distinct opaque sentinel colors, one per role.
    const SENTINELS: Roles = [
        0x112233, 0x445566, 0x778899, 0xAA3355, 0x22AA44, 0xEECC11, 0x8844CC, 0xDD6622,
    ];

    struct SentinelSource(Roles);

    impl PaletteSource for SentinelSource {
        fn read_color(&mut self, role: SystemColorRole) -> Result<u32, &'static str> {
            let rgb = self.0[slot(role)];
            let [_, r, g, b] = rgb.to_be_bytes();
            Ok(u32::from_le_bytes([r, g, b, 0]))
        }
    }

    fn slot(role: SystemColorRole) -> usize {
        match role {
            SystemColorRole::Window => 0,
            SystemColorRole::WindowText => 1,
            SystemColorRole::ButtonFace => 2,
            SystemColorRole::ButtonText => 3,
            SystemColorRole::Highlight => 4,
            SystemColorRole::HighlightText => 5,
            SystemColorRole::GrayText => 6,
            SystemColorRole::Hotlight => 7,
        }
    }

    fn hsla_bytes(color: Hsla) -> [u8; 4] {
        let rgba = Rgba::from(color);
        [rgba.r, rgba.g, rgba.b, rgba.a].map(|channel| (channel * 255.0).round() as u8)
    }

    fn expected_bytes(roles: Roles, role: SystemColorRole) -> [u8; 4] {
        let [_, r, g, b] = roles[slot(role)].to_be_bytes();
        [r, g, b, 255]
    }

    struct TempSettings {
        _dir: tempfile::TempDir,
        file: PathBuf,
    }

    impl TempSettings {
        fn new(content: &str) -> Self {
            let dir = tempfile::tempdir().expect("create temp dir");
            let file = dir.path().join("settings.json");
            std::fs::write(&file, content).expect("write settings");
            Self { _dir: dir, file }
        }
    }

    fn boot_with_forced_colors(cx: &mut App, settings: &TempSettings, high_contrast: Option<bool>) {
        yard_settings::init(cx);
        yard_settings::load(cx, settings.file.clone());
        yard_ui::init(cx);
        yard_ui::register_window_bar_colors(cx);
        yard_ui::register_theme_setting(cx);
        yard_ui::register_accessibility_setting(cx);
        yard_ui::set_system_a11y_preferences_for_test(
            cx,
            yard_ui::A11yPreferences {
                high_contrast,
                ..Default::default()
            },
        );
        yard_ui::set_system_forced_colors_for_test(cx, SentinelSource(SENTINELS));
        yard_ui::finish_theme_startup(cx);
    }

    #[gpui::test]
    fn eight_sentinels_overlay_theme_colors_status_colors_and_text_selection(
        cx: &mut TestAppContext,
    ) {
        let settings = TempSettings::new(r#"{"theme":{"mode":"dark"}}"#);

        // Start inactive so we can capture the baseline unmapped token values.
        cx.update(|cx| boot_with_forced_colors(cx, &settings, Some(false)));
        let baseline_unmapped: Vec<(&str, Hsla)> = cx.read(|cx| {
            UNMAPPED_TOKENS
                .iter()
                .filter_map(|&token| Some((token, yard_ui::color(token, cx)?)))
                .collect()
        });
        let baseline_status_error = cx.read(|cx| cx.theme().status().error);
        let baseline_selection = cx.read(|cx| cx.theme().players().local().selection);
        let baseline_background = cx.read(|cx| yard_ui::color("background", cx).unwrap());

        // Turn the Windows contrast theme on with eight distinct sentinel colors.
        cx.update(|cx| {
            yard_ui::set_system_a11y_preferences_for_test(
                cx,
                yard_ui::A11yPreferences {
                    high_contrast: Some(true),
                    ..Default::default()
                },
            );
        });

        cx.read(|cx| {
            assert!(active_palette(cx).is_some());

            // Every mapped ThemeColors token resolves via color(id, cx) to its role's opaque sentinel.
            for &(token, role) in MAPPED_THEME_TOKENS {
                let actual = yard_ui::color(token, cx)
                    .unwrap_or_else(|| panic!("missing mapped token {token}"));
                assert_eq!(
                    hsla_bytes(actual),
                    expected_bytes(SENTINELS, role),
                    "token {token} must resolve to {role:?} sentinel with full opacity"
                );
            }

            // Registered YARD bar tokens follow their underlying mapped tokens.
            for &(token, role) in &[
                ("yard.activity-bar-background", SystemColorRole::Window),
                ("yard.activity-bar-border", SystemColorRole::WindowText),
                ("yard.side-bar-background", SystemColorRole::Window),
                ("yard.side-bar-border", SystemColorRole::WindowText),
            ] {
                let actual = yard_ui::color(token, cx)
                    .unwrap_or_else(|| panic!("missing window bar token {token}"));
                assert_eq!(
                    hsla_bytes(actual),
                    expected_bytes(SENTINELS, role),
                    "{token} -> {role:?}"
                );
            }

            // yard_ui::palette(cx) reflects the overlaid GlobalTheme colors.
            let p = yard_ui::palette(cx);
            assert_eq!(
                hsla_bytes(p.background),
                expected_bytes(SENTINELS, SystemColorRole::Window)
            );
            assert_eq!(
                hsla_bytes(p.text),
                expected_bytes(SENTINELS, SystemColorRole::WindowText)
            );
            assert_eq!(
                hsla_bytes(p.border),
                expected_bytes(SENTINELS, SystemColorRole::WindowText)
            );
            assert_eq!(
                hsla_bytes(p.border_focused),
                expected_bytes(SENTINELS, SystemColorRole::WindowText)
            );
            assert_eq!(
                hsla_bytes(p.drop_target),
                expected_bytes(SENTINELS, SystemColorRole::Highlight)
            );

            // Status colors become WindowText (foreground & border) on Window (background).
            let status = cx.theme().status();
            let window = expected_bytes(SENTINELS, SystemColorRole::Window);
            let window_text = expected_bytes(SENTINELS, SystemColorRole::WindowText);
            for (name, actual, expected) in [
                ("info", status.info, window_text),
                ("info_border", status.info_border, window_text),
                ("info_background", status.info_background, window),
                ("success", status.success, window_text),
                ("success_border", status.success_border, window_text),
                ("success_background", status.success_background, window),
                ("warning", status.warning, window_text),
                ("warning_border", status.warning_border, window_text),
                ("warning_background", status.warning_background, window),
                ("error", status.error, window_text),
                ("error_border", status.error_border, window_text),
                ("error_background", status.error_background, window),
            ] {
                assert_eq!(
                    hsla_bytes(actual),
                    expected,
                    "status.{name} must be opaque WindowText on Window"
                );
            }

            // Text selection uses Highlight (opaque) and caret uses WindowText (opaque).
            let local = cx.theme().players().local();
            assert_eq!(
                hsla_bytes(local.selection),
                expected_bytes(SENTINELS, SystemColorRole::Highlight),
                "text selection must use opaque Highlight"
            );
            assert_eq!(
                hsla_bytes(local.cursor),
                window_text,
                "text caret must use opaque WindowText"
            );

            // Nothing keeps a transparency fade for disabled tokens.
            for disabled in [
                "text_disabled",
                "icon_disabled",
                "border_disabled",
                "element_disabled",
                "ghost_element_disabled",
            ] {
                let bytes = hsla_bytes(yard_ui::color(disabled, cx).unwrap());
                assert_eq!(bytes[3], 255, "{disabled} must not fade with alpha");
            }

            // Unmapped tokens (terminal, vim, version control) are left untouched.
            assert!(!baseline_unmapped.is_empty());
            for &(token, baseline) in &baseline_unmapped {
                let actual = yard_ui::color(token, cx).unwrap();
                assert_eq!(
                    hsla_bytes(actual),
                    hsla_bytes(baseline),
                    "unmapped token {token} must stay unchanged"
                );
            }
        });

        // Turning contrast off restores base ThemeColors, StatusColors, and PlayerColors.
        cx.update(|cx| {
            yard_ui::set_system_a11y_preferences_for_test(
                cx,
                yard_ui::A11yPreferences {
                    high_contrast: Some(false),
                    ..Default::default()
                },
            );
        });
        cx.read(|cx| {
            assert_eq!(active_palette(cx), None);
            assert_eq!(yard_ui::color("background", cx), Some(baseline_background));
            assert_eq!(cx.theme().status().error, baseline_status_error);
            assert_eq!(cx.theme().players().local().selection, baseline_selection);
        });
    }

    fn status_field(cx: &App, token: &str) -> Hsla {
        let status = cx.theme().status();
        match token {
            "info" => status.info,
            "info_border" => status.info_border,
            "info_background" => status.info_background,
            "success" => status.success,
            "success_border" => status.success_border,
            "success_background" => status.success_background,
            "warning" => status.warning,
            "warning_border" => status.warning_border,
            "warning_background" => status.warning_background,
            "error" => status.error,
            "error_border" => status.error_border,
            "error_background" => status.error_background,
            other => panic!("unexpected status token {other}"),
        }
    }

    #[gpui::test]
    fn forced_colors_override_customized_status_keys_and_aliases_and_restore_them(
        cx: &mut TestAppContext,
    ) {
        let settings = TempSettings::new(
            r##"{"theme":{"mode":"dark","color_customizations":{"error":"#aa1122","warning_background":"#bb3344"}}}"##,
        );
        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, settings.file.clone());
            yard_ui::init(cx);
            yard_ui::register_theme_setting(cx);
            yard_ui::register_accessibility_setting(cx);
            let owner = yard_ui::claim_color_namespace(cx, "sample").expect("claim sample");
            yard_ui::register_colors(
                cx,
                &owner,
                &[
                    yard_ui::ColorDefinition::new("error_alias", "Alias for error")
                        .light(yard_ui::Color::Token("error"))
                        .dark(yard_ui::Color::Token("error")),
                    yard_ui::ColorDefinition::new(
                        "warning_bg_alias",
                        "Alias for warning_background",
                    )
                    .light(yard_ui::Color::Token("warning_background"))
                    .dark(yard_ui::Color::Token("warning_background")),
                ],
            );
            yard_ui::set_system_a11y_preferences_for_test(
                cx,
                yard_ui::A11yPreferences {
                    high_contrast: Some(false),
                    ..Default::default()
                },
            );
            yard_ui::set_system_forced_colors_for_test(cx, SentinelSource(SENTINELS));
            yard_ui::finish_theme_startup(cx);
        });

        let custom_error = [0xaa, 0x11, 0x22, 0xff];
        let custom_warning_bg = [0xbb, 0x33, 0x44, 0xff];
        cx.read(|cx| {
            assert_eq!(
                hsla_bytes(yard_ui::color("error", cx).expect("error token")),
                custom_error
            );
            assert_eq!(hsla_bytes(cx.theme().status().error), custom_error);
            assert_eq!(
                hsla_bytes(yard_ui::color("sample.error_alias", cx).expect("error alias")),
                custom_error
            );
            assert_eq!(
                hsla_bytes(
                    yard_ui::color("warning_background", cx).expect("warning_background token")
                ),
                custom_warning_bg
            );
            assert_eq!(
                hsla_bytes(cx.theme().status().warning_background),
                custom_warning_bg
            );
            assert_eq!(
                hsla_bytes(
                    yard_ui::color("sample.warning_bg_alias", cx).expect("warning_bg alias")
                ),
                custom_warning_bg
            );
        });

        cx.update(|cx| {
            yard_ui::set_system_a11y_preferences_for_test(
                cx,
                yard_ui::A11yPreferences {
                    high_contrast: Some(true),
                    ..Default::default()
                },
            );
        });
        cx.read(|cx| {
            for &(token, role) in MAPPED_STATUS_TOKENS {
                let expected = expected_bytes(SENTINELS, role);
                let actual = yard_ui::color(token, cx)
                    .unwrap_or_else(|| panic!("missing status token {token}"));
                assert_eq!(hsla_bytes(actual), expected, "color({token})");
                assert_eq!(
                    hsla_bytes(status_field(cx, token)),
                    expected,
                    "status.{token}"
                );
            }
            assert_eq!(
                hsla_bytes(yard_ui::color("sample.error_alias", cx).unwrap()),
                expected_bytes(SENTINELS, SystemColorRole::WindowText)
            );
            assert_eq!(
                hsla_bytes(yard_ui::color("sample.warning_bg_alias", cx).unwrap()),
                expected_bytes(SENTINELS, SystemColorRole::Window)
            );
        });

        cx.update(|cx| {
            yard_ui::set_system_a11y_preferences_for_test(
                cx,
                yard_ui::A11yPreferences {
                    high_contrast: Some(false),
                    ..Default::default()
                },
            );
        });
        cx.read(|cx| {
            assert_eq!(
                hsla_bytes(yard_ui::color("error", cx).unwrap()),
                custom_error
            );
            assert_eq!(hsla_bytes(cx.theme().status().error), custom_error);
            assert_eq!(
                hsla_bytes(yard_ui::color("sample.error_alias", cx).unwrap()),
                custom_error
            );
            assert_eq!(
                hsla_bytes(yard_ui::color("warning_background", cx).unwrap()),
                custom_warning_bg
            );
            assert_eq!(
                hsla_bytes(cx.theme().status().warning_background),
                custom_warning_bg
            );
            assert_eq!(
                hsla_bytes(yard_ui::color("sample.warning_bg_alias", cx).unwrap()),
                custom_warning_bg
            );
        });
    }
}
