#![cfg(feature = "dev")]
//! Contrast tests for windows-forced-colors (#52) part B: every text-on-surface
//! and border-on-surface pair produced by the theme overlay meets the WCAG AA
//! contrast requirements from `a11y_contrast_aa` across all four built-in
//! Windows 11 contrast themes (Aquatic, Desert, Dusk, Night sky) and one custom
//! palette.
//!
//! Palette source: Windows 11 `%SystemRoot%\Resources\Ease of Access Themes\`
//! (`hcblack.theme` = Aquatic, `hcwhite.theme` = Desert, `hc1.theme` = Dusk,
//! `hc2.theme` = Night sky; also documented in `microsoft/fluentui#25995`).
//!
//! Reuses the shared WCAG 2.1 luminance/compositing helpers from
//! `contrast_support` (extracted from `a11y_contrast_aa.rs`).
//!
//! Seams used: part A's `set_system_forced_colors_for_test` and
//! `forced_colors::active_palette`, plus part B's theme overlay read through
//! the public `yard_ui::color(id, cx)` API.

mod contrast_support;
mod forced_colors_support;

use contrast_support::{audit_standard_surfaces, contrast_ratio, rgba};
use forced_colors_support::*;
use gpui::{App, Rgba, TestAppContext};
use serde_json::json;
use yard_test::TestApp;
use yard_ui::forced_colors::active_palette;

fn audit_forced_colors_palette(cx: &App, label: &str) {
    let sys = active_palette(cx).unwrap_or_else(|| panic!("{label}: expected active palette"));

    // Reuse the exact surface-and-foreground audit from `a11y_contrast_aa`.
    audit_standard_surfaces(cx, label);

    let root = rgba(cx, "background");
    assert_eq!(root.a, 1.0, "{label}: root background must be opaque");
    let mut failures = Vec::new();

    let mut check = |pair_name: &str, foreground: Rgba, surface: Rgba, minimum: f64| {
        if (foreground.a - 1.0).abs() > 1e-3 {
            failures.push(format!(
                "{pair_name}: foreground alpha {} != 1",
                foreground.a
            ));
        }
        if (surface.a - 1.0).abs() > 1e-3 {
            failures.push(format!("{pair_name}: surface alpha {} != 1", surface.a));
        }
        let ratio = contrast_ratio(foreground, surface, root);
        if ratio < minimum {
            failures.push(format!("{pair_name}: {ratio:.3} < {minimum}"));
        }
    };

    // Links, fields, and window bars on Window surfaces.
    check(
        "link_text_hover over background",
        rgba(cx, "link_text_hover"),
        rgba(cx, "background"),
        4.5,
    );
    check(
        "editor_foreground over editor_background",
        rgba(cx, "editor_foreground"),
        rgba(cx, "editor_background"),
        4.5,
    );
    check(
        "yard.activity-bar-border over yard.activity-bar-background",
        rgba(cx, "yard.activity-bar-border"),
        rgba(cx, "yard.activity-bar-background"),
        3.0,
    );
    check(
        "yard.side-bar-border over yard.side-bar-background",
        rgba(cx, "yard.side-bar-border"),
        rgba(cx, "yard.side-bar-background"),
        3.0,
    );

    // Filled controls: ButtonText on ButtonFace.
    check(
        "ButtonText over element_background",
        sys.button_text,
        rgba(cx, "element_background"),
        4.5,
    );
    check(
        "scrollbar_thumb_border over scrollbar_thumb_background",
        rgba(cx, "scrollbar_thumb_border"),
        rgba(cx, "scrollbar_thumb_background"),
        3.0,
    );

    // Hover, pressed, selected, search match, and drop target: HighlightText on Highlight.
    for highlight_surface in [
        "element_hover",
        "element_active",
        "element_selected",
        "element_selection_background",
        "ghost_element_hover",
        "ghost_element_active",
        "ghost_element_selected",
        "search_match_background",
        "search_active_match_background",
        "drop_target_background",
    ] {
        check(
            &format!("HighlightText over {highlight_surface}"),
            sys.highlight_text,
            rgba(cx, highlight_surface),
            4.5,
        );
    }
    check(
        "border_selected over element_selected",
        rgba(cx, "border_selected"),
        rgba(cx, "element_selected"),
        3.0,
    );
    check(
        "drop_target_border over drop_target_background",
        rgba(cx, "drop_target_border"),
        rgba(cx, "drop_target_background"),
        3.0,
    );

    // Disabled tokens remain opaque (no transparency fades).
    for disabled in [
        "text_disabled",
        "icon_disabled",
        "border_disabled",
        "element_disabled",
        "ghost_element_disabled",
    ] {
        let c = rgba(cx, disabled);
        if (c.a - 1.0).abs() > 1e-3 {
            failures.push(format!("{disabled}: disabled alpha {} != 1", c.a));
        }
    }

    assert!(failures.is_empty(), "{label}\n{}", failures.join("\n"));
}

fn verify_palette(cx: &mut TestAppContext, label: &str, roles: Roles) {
    let colors = FakeColors::new(roles);
    cx.update(|cx| install(cx, Some(true), &colors));
    let _app = TestApp::builder()
        .settings(json!({
            "theme": {"mode": "dark"},
            "accessibility": {"high_contrast": "system"},
        }))
        .boot(cx);
    cx.read(|cx| audit_forced_colors_palette(cx, label));
}

#[gpui::test]
fn aquatic_contrast_theme_meets_aa_on_all_overlay_pairs(cx: &mut TestAppContext) {
    verify_palette(cx, "Windows 11 Aquatic", AQUATIC);
}

#[gpui::test]
fn desert_contrast_theme_meets_aa_on_all_overlay_pairs(cx: &mut TestAppContext) {
    verify_palette(cx, "Windows 11 Desert", DESERT);
}

#[gpui::test]
fn dusk_contrast_theme_meets_aa_on_all_overlay_pairs(cx: &mut TestAppContext) {
    verify_palette(cx, "Windows 11 Dusk", DUSK);
}

#[gpui::test]
fn night_sky_contrast_theme_meets_aa_on_all_overlay_pairs(cx: &mut TestAppContext) {
    verify_palette(cx, "Windows 11 Night sky", NIGHT_SKY);
}

#[gpui::test]
fn custom_contrast_palette_meets_aa_on_all_overlay_pairs(cx: &mut TestAppContext) {
    verify_palette(cx, "Custom contrast palette", CUSTOM);
}

#[gpui::test]
fn switching_from_dark_to_light_contrast_palette_live_keeps_aa(cx: &mut TestAppContext) {
    let colors = FakeColors::new(AQUATIC);
    cx.update(|cx| install(cx, Some(true), &colors));
    let _app = TestApp::builder()
        .settings(json!({
            "theme": {"mode": "dark"},
            "accessibility": {"high_contrast": "system"},
        }))
        .boot(cx);
    cx.read(|cx| audit_forced_colors_palette(cx, "Aquatic initial"));

    colors.show(DESERT);
    cx.update(|cx| notify(cx, Some(true)));
    cx.read(|cx| audit_forced_colors_palette(cx, "Desert after live switch"));
}
