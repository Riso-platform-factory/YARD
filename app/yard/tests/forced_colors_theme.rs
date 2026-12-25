//! Theme overlay, precedence, and live-update acceptance tests for
//! windows-forced-colors (#52) part B, through the running `yard` application
//! and public `yard_ui` APIs.
//!
//! Covers:
//! - Mapping: eight distinct sentinel colors overlay every mapped YARD UI
//!   theme token family (`yard_ui::color`, `yard_ui::palette`, YARD window-bar
//!   aliases, extension token aliases) with no transparency fade for disabled,
//!   while unmapped tokens (terminal, vim, version control, extension literal
//!   colors) stay unchanged.
//! - Precedence: an active palette wins over the chosen theme, an explicit
//!   high-contrast theme (bundled or custom), and both global and theme-scoped
//!   `theme.color_customizations`; everything comes back unchanged when the
//!   palette goes away (system flag off or `accessibility.high_contrast = off`)
//!   without editing `settings.json`; `on` with no palette keeps today's
//!   bundled high-contrast palette; macOS and Linux (no palette source) keep
//!   today's exact resolved colors.
//! - Live updates: switching Aquatic -> Dusk with the flag still on rebuilds
//!   once; reloading user themes while active keeps the overlay and returns
//!   the reloaded theme once off; two open windows are each redrawn once per
//!   real change and zero times on duplicates.
//!
//! Seams used (no new test-only seams beyond part A):
//! - Part A's `set_system_forced_colors_for_test` and
//!   `forced_colors::{SystemColorRole, active_palette}`;
//! - Public `yard_ui::{active_theme, color, high_contrast, load_user_themes,
//!   palette}` observing part B's theme overlay.

mod forced_colors_support;

use forced_colors_support::*;
use gpui::{
    AnyWindowHandle, App, AppContext, Context, Global, IntoElement, Render, TestAppContext, Window,
    WindowId, div, rgb,
};
use serde_json::json;
use std::{collections::BTreeMap, fs};
use yard_shell::Extension;
use yard_test::{TestApp, Trace, capture_trace};
use yard_ui::{
    Color, ColorDefinition, active_theme, color,
    forced_colors::{SystemColorRole, active_palette},
    high_contrast, load_user_themes, palette as ui_palette,
};

yard_test::install_before_main!();

const MAPPED_APP_TOKENS: &[(&str, SystemColorRole)] = &[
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
    ("editor_background", SystemColorRole::Window),
    ("yard.activity-bar-background", SystemColorRole::Window),
    ("yard.side-bar-background", SystemColorRole::Window),
    // Text and icons on Window -> WindowText
    ("text", SystemColorRole::WindowText),
    ("text_muted", SystemColorRole::WindowText),
    ("text_placeholder", SystemColorRole::WindowText),
    ("editor_foreground", SystemColorRole::WindowText),
    ("icon", SystemColorRole::WindowText),
    ("icon_muted", SystemColorRole::WindowText),
    ("icon_placeholder", SystemColorRole::WindowText),
    // Borders, dividers, and focus -> WindowText
    ("border", SystemColorRole::WindowText),
    ("border_variant", SystemColorRole::WindowText),
    ("border_focused", SystemColorRole::WindowText),
    ("panel_focused_border", SystemColorRole::WindowText),
    ("pane_focused_border", SystemColorRole::WindowText),
    ("pane_group_border", SystemColorRole::WindowText),
    ("panel_indent_guide", SystemColorRole::WindowText),
    ("scrollbar_track_border", SystemColorRole::WindowText),
    ("yard.activity-bar-border", SystemColorRole::WindowText),
    ("yard.side-bar-border", SystemColorRole::WindowText),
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
    // Disabled -> GrayText
    ("text_disabled", SystemColorRole::GrayText),
    ("icon_disabled", SystemColorRole::GrayText),
    ("border_disabled", SystemColorRole::GrayText),
    // Links and accents -> Hotlight
    ("text_accent", SystemColorRole::Hotlight),
    ("icon_accent", SystemColorRole::Hotlight),
    ("link_text_hover", SystemColorRole::Hotlight),
];

const SAMPLE_TOKENS: &[&str] = &[
    "background",
    "surface_background",
    "panel_background",
    "elevated_surface_background",
    "text",
    "text_muted",
    "text_placeholder",
    "text_disabled",
    "text_accent",
    "icon",
    "icon_disabled",
    "border",
    "border_variant",
    "border_focused",
    "element_background",
    "element_hover",
    "element_selected",
    "ghost_element_selected",
    "drop_target_background",
    "link_text_hover",
];

fn count(trace: &Trace, name: &str) -> usize {
    trace
        .groups()
        .iter()
        .filter(|group| group.name == name)
        .count()
}

fn expect_role(cx: &App, token: &str, roles: Roles, role: SystemColorRole) {
    let actual = color(token, cx).unwrap_or_else(|| panic!("missing token {token}"));
    assert_eq!(
        hsla_bytes(actual),
        role_bytes(roles, role),
        "{token} must resolve to {role:?} (opaque)"
    );
}

fn expect_hex(cx: &App, token: &str, hex: u32) {
    assert_eq!(color(token, cx), Some(rgb(hex).into()), "{token}");
}

fn sample_snapshot(cx: &App) -> Vec<(&'static str, [u8; 4])> {
    SAMPLE_TOKENS
        .iter()
        .map(|&token| {
            let value = color(token, cx).unwrap_or_else(|| panic!("missing token {token}"));
            (token, hsla_bytes(value))
        })
        .collect()
}

fn register_sample_colors(cx: &mut App, ext: &Extension) {
    ext.register_colors(
        cx,
        &[
            ColorDefinition::new("literal", "Extension literal color")
                .light(rgb(0x13579B))
                .dark(rgb(0x2468AC))
                .high_contrast_light(rgb(0x3579BD))
                .high_contrast_dark(rgb(0x468ACE)),
            ColorDefinition::new("border_ref", "Reference to built-in border")
                .light(Color::Token("border"))
                .dark(Color::Token("border")),
        ],
    );
}

#[gpui::test]
fn sentinel_palette_overlays_all_mapped_tokens_in_the_running_app(cx: &mut TestAppContext) {
    let colors = FakeColors::new(SENTINELS);
    cx.update(|cx| install(cx, Some(false), &colors));
    let _app = TestApp::builder()
        .extension("sample", register_sample_colors)
        .settings(json!({
            "theme": {"mode": "dark"},
            "accessibility": {"high_contrast": "system"},
        }))
        .boot(cx);

    let baseline_terminal_red = cx.read(|cx| color("terminal_ansi_red", cx).unwrap());
    let baseline_vim_normal = cx.read(|cx| color("vim_normal_background", cx).unwrap());

    cx.update(|cx| notify(cx, Some(true)));
    cx.read(|cx| {
        assert_eq!(active_palette(cx), Some(palette(SENTINELS)));
        assert!(high_contrast(cx));

        for &(token, role) in MAPPED_APP_TOKENS {
            expect_role(cx, token, SENTINELS, role);
        }

        // Extension token referencing a mapped built-in follows the overlay.
        expect_role(
            cx,
            "sample.border_ref",
            SENTINELS,
            SystemColorRole::WindowText,
        );

        // Extension literal color is not recolored by forced colors; it uses its HC default.
        expect_hex(cx, "sample.literal", 0x468ACE);

        // Unmapped terminal/vim tokens are left untouched.
        assert_eq!(color("terminal_ansi_red", cx), Some(baseline_terminal_red));
        assert_eq!(
            color("vim_normal_background", cx),
            Some(baseline_vim_normal)
        );

        // Public palette() matches the sentinel overlay.
        let p = ui_palette(cx);
        assert_eq!(
            hsla_bytes(p.background),
            role_bytes(SENTINELS, SystemColorRole::Window)
        );
        assert_eq!(
            hsla_bytes(p.text),
            role_bytes(SENTINELS, SystemColorRole::WindowText)
        );
        assert_eq!(
            hsla_bytes(p.border),
            role_bytes(SENTINELS, SystemColorRole::WindowText)
        );
        assert_eq!(
            hsla_bytes(p.border_focused),
            role_bytes(SENTINELS, SystemColorRole::WindowText)
        );
        assert_eq!(
            hsla_bytes(p.drop_target),
            role_bytes(SENTINELS, SystemColorRole::Highlight)
        );
    });
}

#[gpui::test]
fn overlay_wins_over_chosen_theme_and_customizations_and_restores_them_when_flag_turns_off(
    cx: &mut TestAppContext,
) {
    let colors = FakeColors::new(SENTINELS);
    cx.update(|cx| install(cx, Some(false), &colors));
    let app = TestApp::builder()
        .extension("sample", register_sample_colors)
        .settings(json!({
            "theme": {
                "mode": "dark",
                "dark": "User Dark",
                "color_customizations": {
                    "text": "#aabbcc",
                    "border": "#334455",
                    "element_background": "#556677",
                    "element_selected": "#667788",
                    "text_disabled": "#778899",
                    "text_accent": "#8899aa",
                    "link_text_hover": "#99aabb",
                    "sample.literal": "#123456",
                    "[User Dark]": {
                        "text": "#ccddee",
                    },
                    "[Dark High Contrast]": {
                        "background": "#010203",
                        "text": "#fedcba",
                    },
                },
            },
            "accessibility": {"high_contrast": "system"},
        }))
        .boot(cx);

    let settings_path = app.paths().settings_file();
    let original_settings = fs::read(&settings_path).unwrap();
    let themes = app.paths().themes_dir();
    fs::create_dir_all(&themes).unwrap();
    fs::write(
        themes.join("user_dark.json"),
        r##"{"name":"User Dark","type":"dark","colors":{"editor.background":"#234567"}}"##,
    )
    .unwrap();
    cx.update(|cx| load_user_themes(cx, &themes));

    cx.read(|cx| {
        assert_eq!(active_theme(cx), "User Dark");
        expect_hex(cx, "background", 0x234567);
        expect_hex(cx, "text", 0xccddee);
        expect_hex(cx, "border", 0x334455);
        expect_hex(cx, "element_background", 0x556677);
        expect_hex(cx, "element_selected", 0x667788);
        expect_hex(cx, "text_disabled", 0x778899);
        expect_hex(cx, "text_accent", 0x8899aa);
        expect_hex(cx, "link_text_hover", 0x99aabb);
        expect_hex(cx, "sample.literal", 0x123456);
    });

    // Activating the Windows contrast palette overrides the chosen theme AND all mapped customizations.
    cx.update(|cx| notify(cx, Some(true)));
    cx.read(|cx| {
        assert_eq!(active_palette(cx), Some(palette(SENTINELS)));
        assert!(high_contrast(cx));
        expect_role(cx, "background", SENTINELS, SystemColorRole::Window);
        expect_role(cx, "text", SENTINELS, SystemColorRole::WindowText);
        expect_role(cx, "border", SENTINELS, SystemColorRole::WindowText);
        expect_role(
            cx,
            "element_background",
            SENTINELS,
            SystemColorRole::ButtonFace,
        );
        expect_role(
            cx,
            "element_selected",
            SENTINELS,
            SystemColorRole::Highlight,
        );
        expect_role(cx, "text_disabled", SENTINELS, SystemColorRole::GrayText);
        expect_role(cx, "text_accent", SENTINELS, SystemColorRole::Hotlight);
        expect_role(cx, "link_text_hover", SENTINELS, SystemColorRole::Hotlight);
        // Extension literal customization is preserved (not a system role).
        expect_hex(cx, "sample.literal", 0x123456);
    });
    assert_eq!(fs::read(&settings_path).unwrap(), original_settings);

    // Turning the system flag off restores the chosen theme and every customization unchanged.
    colors.show(NORMAL);
    cx.update(|cx| notify(cx, Some(false)));
    cx.read(|cx| {
        assert_eq!(active_palette(cx), None);
        assert!(!high_contrast(cx));
        assert_eq!(active_theme(cx), "User Dark");
        expect_hex(cx, "background", 0x234567);
        expect_hex(cx, "text", 0xccddee);
        expect_hex(cx, "border", 0x334455);
        expect_hex(cx, "element_background", 0x556677);
        expect_hex(cx, "element_selected", 0x667788);
        expect_hex(cx, "text_disabled", 0x778899);
        expect_hex(cx, "text_accent", 0x8899aa);
        expect_hex(cx, "link_text_hover", 0x99aabb);
        expect_hex(cx, "sample.literal", 0x123456);
    });
    assert_eq!(fs::read(&settings_path).unwrap(), original_settings);
}

#[gpui::test]
fn overlay_wins_over_an_explicit_high_contrast_theme_and_restores_it_on_off(
    cx: &mut TestAppContext,
) {
    let colors = FakeColors::new(SENTINELS);
    cx.update(|cx| install(cx, Some(true), &colors));
    let app = TestApp::builder()
        .settings(json!({
            "theme": {
                "mode": "light",
                "light": "Custom HC",
                "color_customizations": {"text": "#123456", "[Custom HC]": {"border": "#654321"}},
            },
            "accessibility": {"high_contrast": "system"},
        }))
        .boot(cx);

    let themes = app.paths().themes_dir();
    fs::create_dir_all(&themes).unwrap();
    fs::write(
        themes.join("custom_hc.json"),
        r##"{"name":"Custom HC","type":"hc-light","colors":{"editor.background":"#fedcba"}}"##,
    )
    .unwrap();
    cx.update(|cx| load_user_themes(cx, &themes));

    // While the system palette is active, it wins even over an explicit hc-light theme.
    cx.read(|cx| {
        assert_eq!(active_palette(cx), Some(palette(SENTINELS)));
        expect_role(cx, "background", SENTINELS, SystemColorRole::Window);
        expect_role(cx, "text", SENTINELS, SystemColorRole::WindowText);
        expect_role(cx, "border", SENTINELS, SystemColorRole::WindowText);
        expect_role(
            cx,
            "element_background",
            SENTINELS,
            SystemColorRole::ButtonFace,
        );
    });

    // With accessibility.high_contrast = "on" and palette active, system palette still wins.
    app.write_settings(
        cx,
        json!({
            "theme": {
                "mode": "light",
                "light": "Custom HC",
                "color_customizations": {"text": "#123456", "[Custom HC]": {"border": "#654321"}},
            },
            "accessibility": {"high_contrast": "on"},
        }),
    );
    cx.read(|cx| {
        assert_eq!(active_palette(cx), Some(palette(SENTINELS)));
        expect_role(cx, "background", SENTINELS, SystemColorRole::Window);
        expect_role(cx, "text", SENTINELS, SystemColorRole::WindowText);
        expect_role(cx, "border", SENTINELS, SystemColorRole::WindowText);
    });

    // Setting accessibility.high_contrast = "off" drops the overlay and restores Custom HC + customizations.
    app.write_settings(
        cx,
        json!({
            "theme": {
                "mode": "light",
                "light": "Custom HC",
                "color_customizations": {"text": "#123456", "[Custom HC]": {"border": "#654321"}},
            },
            "accessibility": {"high_contrast": "off"},
        }),
    );
    cx.read(|cx| {
        assert_eq!(active_palette(cx), None);
        assert_eq!(active_theme(cx), "Custom HC");
        expect_hex(cx, "background", 0xfedcba);
        expect_hex(cx, "text", 0x123456);
        expect_hex(cx, "border", 0x654321);
    });
}

#[gpui::test]
fn on_without_a_palette_keeps_the_bundled_high_contrast_palette_unchanged(cx: &mut TestAppContext) {
    // Baseline: explicit bundled Dark High Contrast with forced colors off.
    let baseline = {
        let mut baseline_cx = cx.new_app();
        let _app = TestApp::builder()
            .settings(json!({
                "theme": {"mode": "dark", "dark": "Dark High Contrast"},
                "accessibility": {"high_contrast": "off"},
            }))
            .boot(&mut baseline_cx);
        baseline_cx.read(sample_snapshot)
    };

    // Case 1: policy = "on", system contrast flag off (no palette).
    let colors = FakeColors::new(NORMAL);
    cx.update(|cx| install(cx, Some(false), &colors));
    let _app = TestApp::builder()
        .settings(json!({
            "theme": {"mode": "dark"},
            "accessibility": {"high_contrast": "on"},
        }))
        .boot(cx);
    cx.read(|cx| {
        assert_eq!(active_palette(cx), None);
        assert_eq!(active_theme(cx), "Dark High Contrast");
        assert_eq!(sample_snapshot(cx), baseline);
    });

    // Case 2: system contrast flag on, but palette read fails -> still bundled HC unchanged.
    colors.show(AQUATIC);
    colors.fail(SystemColorRole::Window, "fake read failure");
    cx.update(|cx| notify(cx, Some(true)));
    cx.read(|cx| {
        assert_eq!(active_palette(cx), None);
        assert_eq!(active_theme(cx), "Dark High Contrast");
        assert_eq!(sample_snapshot(cx), baseline);
    });
}

/// macOS (Increase Contrast) and Linux (the portal) deliver only a boolean
/// contrast preference and no palette source: every resolved color equals
/// today's theme colors, and user customizations still apply.
#[gpui::test]
fn macos_and_linux_without_a_palette_keep_todays_resolved_colors(cx: &mut TestAppContext) {
    let expected_one_dark = {
        let mut baseline_cx = cx.new_app();
        let _app = TestApp::builder()
            .settings(json!({
                "theme": {"mode": "dark"},
                "accessibility": {"high_contrast": "off"},
            }))
            .boot(&mut baseline_cx);
        baseline_cx.read(sample_snapshot)
    };
    let expected_dark_hc = {
        let mut baseline_cx = cx.new_app();
        let _app = TestApp::builder()
            .settings(json!({
                "theme": {"mode": "dark", "dark": "Dark High Contrast"},
                "accessibility": {"high_contrast": "off"},
            }))
            .boot(&mut baseline_cx);
        baseline_cx.read(sample_snapshot)
    };
    let expected_light_hc = {
        let mut baseline_cx = cx.new_app();
        let _app = TestApp::builder()
            .settings(json!({
                "theme": {"mode": "light", "light": "Light High Contrast"},
                "accessibility": {"high_contrast": "off"},
            }))
            .boot(&mut baseline_cx);
        baseline_cx.read(sample_snapshot)
    };

    // No `set_system_forced_colors_for_test` installed -> macOS/Linux snapshot.
    cx.update(|cx| notify(cx, Some(false)));
    let app = TestApp::builder()
        .settings(json!({"theme": {"mode": "dark"}}))
        .boot(cx);
    cx.read(|cx| {
        assert_eq!(active_palette(cx), None);
        assert_eq!(active_theme(cx), "One Dark");
        assert_eq!(sample_snapshot(cx), expected_one_dark);
    });

    cx.update(|cx| notify(cx, Some(true)));
    cx.read(|cx| {
        assert_eq!(active_palette(cx), None);
        assert_eq!(active_theme(cx), "Dark High Contrast");
        assert_eq!(sample_snapshot(cx), expected_dark_hc);
    });

    app.write_settings(cx, json!({"theme": {"mode": "light"}}));
    cx.read(|cx| {
        assert_eq!(active_palette(cx), None);
        assert_eq!(active_theme(cx), "Light High Contrast");
        assert_eq!(sample_snapshot(cx), expected_light_hc);
    });

    // Without a system palette, user color_customizations still apply in HC mode.
    app.write_settings(
        cx,
        json!({
            "theme": {
                "mode": "dark",
                "color_customizations": {"text": "#aabbcc"},
            }
        }),
    );
    cx.read(|cx| {
        assert_eq!(active_palette(cx), None);
        assert_eq!(active_theme(cx), "Dark High Contrast");
        expect_hex(cx, "text", 0xaabbcc);
    });
}

#[gpui::test]
fn palette_change_with_flag_still_on_rebuilds_once_and_duplicates_do_nothing(
    cx: &mut TestAppContext,
) {
    let colors = FakeColors::new(AQUATIC);
    cx.update(|cx| install(cx, Some(true), &colors));
    let _app = TestApp::builder()
        .settings(json!({
            "theme": {"mode": "dark"},
            "accessibility": {"high_contrast": "system"},
        }))
        .boot(cx);

    cx.read(|cx| {
        expect_role(cx, "background", AQUATIC, SystemColorRole::Window);
        expect_role(cx, "text_accent", AQUATIC, SystemColorRole::Hotlight);
        expect_role(cx, "element_selected", AQUATIC, SystemColorRole::Highlight);
    });

    // Live switch Aquatic -> Dusk with flag still on: exactly one apply and one rebuild.
    colors.show(DUSK);
    capture_trace(|trace| {
        cx.update(|cx| notify(cx, Some(true)));
        cx.run_until_parked();
        assert_eq!(count(trace, "a11y-apply"), 1, "{:?}", trace.groups());
        assert_eq!(count(trace, "color-snapshot"), 1, "{:?}", trace.groups());
        trace.assert_no_errors();
    });
    cx.read(|cx| {
        assert_eq!(active_palette(cx), Some(palette(DUSK)));
        for &(token, role) in MAPPED_APP_TOKENS {
            expect_role(cx, token, DUSK, role);
        }
    });

    // Duplicate notification with the same palette does nothing.
    capture_trace(|trace| {
        cx.update(|cx| notify(cx, Some(true)));
        cx.run_until_parked();
        assert_eq!(count(trace, "a11y-apply"), 0, "{:?}", trace.groups());
        assert_eq!(count(trace, "color-snapshot"), 0, "{:?}", trace.groups());
    });
}

#[gpui::test]
fn reloading_themes_while_active_keeps_the_overlay_and_returns_reloaded_theme_when_off(
    cx: &mut TestAppContext,
) {
    let colors = FakeColors::new(AQUATIC);
    cx.update(|cx| install(cx, Some(true), &colors));
    let app = TestApp::builder()
        .settings(json!({
            "theme": {"mode": "dark", "dark": "User Dark"},
            "accessibility": {"high_contrast": "system"},
        }))
        .boot(cx);

    let themes = app.paths().themes_dir();
    fs::create_dir_all(&themes).unwrap();
    let user_theme = themes.join("user_dark.json");
    let shadow_hc = themes.join("shadow_hc.json");
    fs::write(
        &user_theme,
        r##"{"name":"User Dark","type":"dark","colors":{"editor.background":"#234567"}}"##,
    )
    .unwrap();
    fs::write(
        &shadow_hc,
        r##"{"name":"Dark High Contrast","type":"hc-black","colors":{"editor.background":"#ff00ff"}}"##,
    )
    .unwrap();
    cx.update(|cx| load_user_themes(cx, &themes));

    // Reloading the chosen theme and a shadowed HC theme while forced colors is active keeps Aquatic.
    cx.read(|cx| {
        expect_role(cx, "background", AQUATIC, SystemColorRole::Window);
        expect_role(cx, "text", AQUATIC, SystemColorRole::WindowText);
        expect_role(cx, "text_accent", AQUATIC, SystemColorRole::Hotlight);
    });

    fs::write(
        &user_theme,
        r##"{"name":"User Dark","type":"dark","colors":{"editor.background":"#345678"}}"##,
    )
    .unwrap();
    cx.update(|cx| load_user_themes(cx, &themes));
    cx.read(|cx| {
        assert_eq!(active_palette(cx), Some(palette(AQUATIC)));
        expect_role(cx, "background", AQUATIC, SystemColorRole::Window);
        expect_role(cx, "text", AQUATIC, SystemColorRole::WindowText);
        expect_role(cx, "text_accent", AQUATIC, SystemColorRole::Hotlight);
    });

    // Turning forced colors off reveals the newly reloaded User Dark theme.
    colors.show(NORMAL);
    cx.update(|cx| notify(cx, Some(false)));
    cx.read(|cx| {
        assert_eq!(active_palette(cx), None);
        assert_eq!(active_theme(cx), "User Dark");
        expect_hex(cx, "background", 0x345678);
    });
}

#[derive(Default)]
struct WindowRenderLog {
    counts: BTreeMap<WindowId, usize>,
    last_background: BTreeMap<WindowId, [u8; 4]>,
}

impl Global for WindowRenderLog {}

impl WindowRenderLog {
    fn reset(&mut self) {
        self.counts.clear();
        self.last_background.clear();
    }

    fn count_for(&self, id: WindowId) -> usize {
        self.counts.get(&id).copied().unwrap_or(0)
    }

    fn background_for(&self, id: WindowId) -> Option<[u8; 4]> {
        self.last_background.get(&id).copied()
    }
}

struct RenderProbeView;

impl Render for RenderProbeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = window.window_handle().window_id();
        let bg = color("background", cx).map(hsla_bytes);
        let log = cx.default_global::<WindowRenderLog>();
        *log.counts.entry(id).or_insert(0) += 1;
        if let Some(bg) = bg {
            log.last_background.insert(id, bg);
        }
        div()
    }
}

fn register_render_probe(cx: &mut App, ext: &Extension) {
    ext.register(cx, "probe.view", &[], |_, _, _, cx| {
        cx.new(|_| RenderProbeView).into()
    });
    ext.place_root(cx, "root", "probe.view");
}

#[gpui::test]
fn two_windows_are_redrawn_once_per_real_change_and_not_on_duplicates(cx: &mut TestAppContext) {
    let colors = FakeColors::new(AQUATIC);
    cx.update(|cx| install(cx, Some(true), &colors));
    let app = TestApp::builder()
        .extension("probe", register_render_probe)
        .settings(json!({
            "theme": {"mode": "dark"},
            "accessibility": {"high_contrast": "system"},
        }))
        .boot(cx);

    let first = AnyWindowHandle::from(app.window());
    let mut one = app.visual(cx);
    one.update(|window, cx| {
        let action = cx
            .build_action("yard::NewWindow", None)
            .expect("yard::NewWindow action");
        window.dispatch_action(action, cx);
    });
    cx.run_until_parked();

    let windows = cx.windows();
    assert_eq!(windows.len(), 2, "two open windows");
    let second = windows
        .into_iter()
        .find(|window| *window != first)
        .expect("second window");
    let first_id = first.window_id();
    let second_id = second.window_id();

    // Ensure both windows have drawn cleanly once, then reset counters.
    for handle in [first, second] {
        handle
            .update(cx, |_, window, cx| {
                window.refresh();
                let _ = window.draw(cx);
            })
            .expect("draw window");
    }
    cx.run_until_parked();
    cx.update(|cx| cx.default_global::<WindowRenderLog>().reset());

    // 1. Live palette change Aquatic -> Dusk: one apply, one rebuild, one redraw per window.
    colors.show(DUSK);
    capture_trace(|trace| {
        cx.update(|cx| notify(cx, Some(true)));
        cx.run_until_parked();
        assert_eq!(count(trace, "a11y-apply"), 1, "{:?}", trace.groups());
        assert_eq!(count(trace, "color-snapshot"), 1, "{:?}", trace.groups());
        trace.assert_no_errors();
    });
    cx.read(|cx| {
        let log = cx.global::<WindowRenderLog>();
        let expected_bg = role_bytes(DUSK, SystemColorRole::Window);
        assert_eq!(log.count_for(first_id), 1, "first window redrawn once");
        assert_eq!(log.count_for(second_id), 1, "second window redrawn once");
        assert_eq!(log.background_for(first_id), Some(expected_bg));
        assert_eq!(log.background_for(second_id), Some(expected_bg));
    });

    // 2. Duplicate palette notifications: zero applies, zero rebuilds, zero redraws.
    cx.update(|cx| cx.default_global::<WindowRenderLog>().reset());
    capture_trace(|trace| {
        cx.update(|cx| notify(cx, Some(true)));
        cx.update(|cx| notify(cx, Some(true)));
        cx.run_until_parked();
        assert_eq!(count(trace, "a11y-apply"), 0, "{:?}", trace.groups());
        assert_eq!(count(trace, "color-snapshot"), 0, "{:?}", trace.groups());
    });
    cx.read(|cx| {
        let log = cx.global::<WindowRenderLog>();
        assert_eq!(
            log.count_for(first_id),
            0,
            "duplicate must not redraw window 1"
        );
        assert_eq!(
            log.count_for(second_id),
            0,
            "duplicate must not redraw window 2"
        );
    });

    // 3. Turning contrast off: one apply, one rebuild, one redraw per window with One Dark.
    colors.show(NORMAL);
    capture_trace(|trace| {
        cx.update(|cx| notify(cx, Some(false)));
        cx.run_until_parked();
        assert_eq!(count(trace, "a11y-apply"), 1, "{:?}", trace.groups());
        assert_eq!(count(trace, "color-snapshot"), 1, "{:?}", trace.groups());
        trace.assert_no_errors();
    });
    cx.read(|cx| {
        let log = cx.global::<WindowRenderLog>();
        let one_dark_bg = hsla_bytes(color("background", cx).unwrap());
        assert_ne!(one_dark_bg, role_bytes(DUSK, SystemColorRole::Window));
        assert_eq!(
            log.count_for(first_id),
            1,
            "first window redrawn once on off"
        );
        assert_eq!(
            log.count_for(second_id),
            1,
            "second window redrawn once on off"
        );
        assert_eq!(log.background_for(first_id), Some(one_dark_bg));
        assert_eq!(log.background_for(second_id), Some(one_dark_bg));
    });
}
