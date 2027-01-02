//! YARD#166 item 9: a theme need not name every color
//! (docs/src/building/colors-and-themes.md, "Shipping a Theme"). The colors
//! YARD draws are derived from the theme's own, and its `accents` are used.

use gpui::{App, Hsla, Rgba, TestAppContext};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use theme::{AccentColors, ActiveTheme as _, Theme, ThemeColors, ThemeRegistry};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-ui-derived-colors-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(path.join("themes")).unwrap();
        Self(path)
    }

    fn themes(&self) -> PathBuf {
        self.0.join("themes")
    }

    fn add(&self, name: &str, content: &Value) {
        fs::write(self.themes().join(name), content.to_string()).unwrap();
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).expect("remove temporary themes");
    }
}

yard_log_capture::install_before_main!();

fn records(trace: &yard_log_capture::Trace) -> Vec<(log::Level, String)> {
    trace
        .records()
        .into_iter()
        .filter(|r| r.target.starts_with("yard_ui"))
        .map(|r| (r.level, r.message))
        .collect()
}
fn warnings(trace: &yard_log_capture::Trace) -> Vec<String> {
    records(trace)
        .into_iter()
        .filter(|(level, _)| *level <= log::Level::Warn)
        .map(|(_, message)| message)
        .collect()
}
fn family(themes: &[Value]) -> Value {
    json!({"name": "Derived", "author": "yard's tests", "themes": themes})
}

fn zed(name: &str, appearance: &str, style: Value) -> Value {
    json!({"name": name, "appearance": appearance, "style": style})
}

fn load(cx: &mut App, home: &TempDir, expected: usize) {
    yard_ui::init(cx);
    assert_eq!(yard_ui::load_user_themes(cx, &home.themes()), expected);
}

fn registered(cx: &App, name: &str) -> std::sync::Arc<Theme> {
    ThemeRegistry::global(cx).get(name).unwrap()
}

fn bytes(color: Hsla) -> [u8; 4] {
    let rgba = Rgba::from(color);
    [rgba.r, rgba.g, rgba.b, rgba.a].map(|channel| (channel * 255.).round() as u8)
}

// Blending goes through float color spaces: one step of rounding is allowed.
#[track_caller]
fn assert_color(actual: Hsla, expected: u32, what: &str) {
    let actual = bytes(actual);
    let expected = expected.to_be_bytes();
    assert!(
        actual
            .iter()
            .zip(expected)
            .all(|(actual, expected)| actual.abs_diff(expected) <= 1),
        "{what}: {actual:02x?}, expected {expected:02x?}"
    );
}

fn accents(theme: &Theme) -> Vec<[u8; 4]> {
    theme.styles.accents.0.iter().copied().map(bytes).collect()
}

fn default_accents(light: bool) -> Vec<[u8; 4]> {
    let accents = if light {
        AccentColors::light()
    } else {
        AccentColors::dark()
    };
    accents.0.iter().copied().map(bytes).collect()
}

const RED: [u8; 4] = [0xff, 0, 0, 0xff];
const GREEN: [u8; 4] = [0, 0xff, 0, 0xff];

#[gpui::test]
fn a_zed_theme_derives_the_colors_it_does_not_name(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let home = TempDir::new();
        let style = json!({
            "border": "#ff0000ff",
            "panel.background": "#304050ff",
            "element.hover": "#ffffff80",
        });
        home.add(
            "derived.json",
            &family(&[
                zed("Derived Dark", "dark", style.clone()),
                zed("Derived Light", "light", style),
                zed(
                    "Translucent Panel",
                    "dark",
                    json!({"panel.background": "#30405080"}),
                ),
            ]),
        );
        cx.update(|cx| {
            load(cx, &home, 3);
            for name in ["Derived Dark", "Derived Light"] {
                let colors = registered(cx, name).styles.colors.clone();
                assert_color(colors.pane_group_border, 0xff0000ff, name);
                assert_color(colors.panel_overlay_background, 0x304050ff, name);
                // Half white over the panel background.
                assert_color(colors.panel_overlay_hover, 0x98a0a8ff, name);
            }
            let translucent = registered(cx, "Translucent Panel");
            assert_color(
                translucent.styles.colors.panel_overlay_background,
                0x304050ff,
                "the overlay is opaque",
            );
            assert_color(
                translucent.styles.colors.panel_background,
                0x304050ff,
                "the panel is opaque",
            );
        });
    });
}

// The active theme's colors, as YARD's own parts read them.
#[gpui::test]
fn the_active_theme_has_the_derived_colors(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let home = TempDir::new();
        home.add(
            "derived.json",
            &family(&[zed(
                "Derived",
                "dark",
                json!({"border": "#ff0000ff", "panel.background": "#304050ff"}),
            )]),
        );
        let settings = home.0.join("settings.json");
        fs::write(
            &settings,
            r#"{"theme": {"mode": "dark", "dark": "Derived"}}"#,
        )
        .unwrap();
        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, settings);
            load(cx, &home, 1);
            yard_ui::apply_theme_setting(cx);
            assert_eq!(yard_ui::active_theme(cx), "Derived");
            let color = |id| yard_ui::color(id, cx).unwrap();
            assert_color(color("pane_group_border"), 0xff0000ff, "pane_group_border");
            assert_color(
                color("panel_overlay_background"),
                0x304050ff,
                "panel_overlay_background",
            );
        });
    });
}

// Guard: what a theme names is what it gets.
#[gpui::test]
fn colors_a_zed_theme_names_are_not_derived(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let home = TempDir::new();
        home.add(
            "named.json",
            &family(&[zed(
                "Named",
                "dark",
                json!({
                    "border": "#ff0000ff",
                    "panel.background": "#304050ff",
                    "element.hover": "#ffffff80",
                    "pane_group.border": "#111111ff",
                    "panel.overlay_background": "#222222ff",
                    "panel.overlay_hover": "#333333ff",
                }),
            )]),
        );
        cx.update(|cx| {
            load(cx, &home, 1);
            let colors = registered(cx, "Named").styles.colors.clone();
            assert_color(colors.pane_group_border, 0x111111ff, "pane_group_border");
            assert_color(
                colors.panel_overlay_background,
                0x222222ff,
                "panel_overlay_background",
            );
            assert_color(colors.panel_overlay_hover, 0x333333ff, "overlay hover");
        });
    });
}

// Guard: the selection color still comes from the first player.
#[gpui::test]
fn the_element_selection_color_comes_from_the_first_player(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let home = TempDir::new();
        home.add(
            "player.json",
            &family(&[zed(
                "Player",
                "dark",
                json!({"players": [{"selection": "#11223380"}]}),
            )]),
        );
        cx.update(|cx| {
            load(cx, &home, 1);
            let colors = registered(cx, "Player").styles.colors.clone();
            assert_color(
                colors.element_selection_background,
                0x11223380,
                "element_selection_background",
            );
        });
    });
}

// Guard: every other missing color is the default of the theme's appearance.
#[gpui::test]
fn another_missing_color_takes_the_default_of_the_appearance(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let home = TempDir::new();
        let style = json!({"background": "#101010ff", "text": "#808080ff"});
        home.add(
            "sparse.json",
            &family(&[
                zed("Sparse Dark", "dark", style.clone()),
                zed("Sparse Light", "light", style),
            ]),
        );
        cx.update(|cx| {
            load(cx, &home, 2);
            for (name, default) in [
                ("Sparse Dark", ThemeColors::dark()),
                ("Sparse Light", ThemeColors::light()),
            ] {
                let colors = registered(cx, name).styles.colors.clone();
                assert_eq!(colors.border, default.border, "{name}");
                assert_eq!(colors.element_hover, default.element_hover, "{name}");
                assert_eq!(colors.text_muted, default.text_muted, "{name}");
                assert_eq!(colors.panel_background, default.panel_background, "{name}");
                assert_eq!(
                    colors.tab_active_background, default.tab_active_background,
                    "{name}"
                );
            }
        });
    });
}

#[gpui::test]
fn a_vs_code_theme_derives_the_colors_it_does_not_name(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let home = TempDir::new();
        for (file, name, kind) in [
            ("dark.json", "Code Dark", "dark"),
            ("light.json", "Code Light", "light"),
        ] {
            home.add(
                file,
                &json!({"name": name, "type": kind, "colors": {
                    "panel.border": "#ff0000",
                    "sideBar.background": "#304050",
                    "list.hoverBackground": "#ffffff80",
                }}),
            );
        }
        home.add(
            "translucent.json",
            &json!({"name": "Code Translucent", "type": "dark", "colors": {
                "sideBar.background": "#30405080",
            }}),
        );
        cx.update(|cx| {
            load(cx, &home, 3);
            for name in ["Code Dark", "Code Light"] {
                let colors = registered(cx, name).styles.colors.clone();
                assert_color(colors.pane_group_border, 0xff0000ff, name);
                assert_color(colors.panel_overlay_background, 0x304050ff, name);
                assert_color(colors.panel_overlay_hover, 0x98a0a8ff, name);
            }
            assert_color(
                registered(cx, "Code Translucent")
                    .styles
                    .colors
                    .panel_overlay_background,
                0x304050ff,
                "the overlay is opaque",
            );
        });
    });
}

// The panel background is made opaque first, then the hover color goes over it.
#[gpui::test]
fn the_overlay_hover_of_a_translucent_panel_is_opaque(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let home = TempDir::new();
        let style = json!({"panel.background": "#30405080", "element.hover": "#ffffff80"});
        home.add(
            "zed.json",
            &family(&[
                zed("Hovered Dark", "dark", style.clone()),
                zed("Hovered Light", "light", style),
            ]),
        );
        home.add(
            "code.json",
            &json!({"name": "Code Hovered", "type": "dark", "colors": {
                "sideBar.background": "#30405080",
                "list.hoverBackground": "#ffffff80",
            }}),
        );
        cx.update(|cx| {
            load(cx, &home, 3);
            for name in ["Hovered Dark", "Hovered Light", "Code Hovered"] {
                let colors = registered(cx, name).styles.colors.clone();
                assert_color(colors.panel_overlay_hover, 0x98a0a8ff, name);
            }
        });
    });
}

// Guard: one of the two named colors is not enough to derive the hover color.
#[gpui::test]
fn the_overlay_hover_is_the_default_unless_both_colors_are_named(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let home = TempDir::new();
        let panel = json!({"panel.background": "#30405080"});
        let hover = json!({"element.hover": "#ffffff80"});
        home.add(
            "zed.json",
            &family(&[
                zed("Panel Dark", "dark", panel.clone()),
                zed("Panel Light", "light", panel),
                zed("Hover Dark", "dark", hover.clone()),
                zed("Hover Light", "light", hover),
            ]),
        );
        // A VS Code theme starts from a base theme: its default is what a theme
        // that names neither color has.
        for (file, name, colors) in [
            ("plain.json", "Code Plain", json!({})),
            (
                "panel.json",
                "Code Panel",
                json!({"sideBar.background": "#30405080"}),
            ),
            (
                "hover.json",
                "Code Hover",
                json!({"list.hoverBackground": "#ffffff80"}),
            ),
        ] {
            home.add(
                file,
                &json!({"name": name, "type": "dark", "colors": colors}),
            );
        }
        cx.update(|cx| {
            load(cx, &home, 7);
            let hover = |name: &str| registered(cx, name).styles.colors.panel_overlay_hover;
            for (name, default) in [
                ("Panel Dark", ThemeColors::dark()),
                ("Hover Dark", ThemeColors::dark()),
                ("Panel Light", ThemeColors::light()),
                ("Hover Light", ThemeColors::light()),
            ] {
                assert_eq!(hover(name), default.panel_overlay_hover, "{name}");
            }
            for name in ["Code Panel", "Code Hover"] {
                assert_eq!(hover(name), hover("Code Plain"), "{name}");
            }
        });
    });
}

// Guard: `editorGroup.border` names the pane group border.
#[gpui::test]
fn a_border_a_vs_code_theme_names_is_not_derived(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let home = TempDir::new();
        home.add(
            "named.json",
            &json!({"name": "Code Named", "type": "dark", "colors": {
                "panel.border": "#ff0000",
                "editorGroup.border": "#111111",
            }}),
        );
        cx.update(|cx| {
            load(cx, &home, 1);
            let colors = registered(cx, "Code Named").styles.colors.clone();
            assert_color(colors.pane_group_border, 0x111111ff, "pane_group_border");
        });
    });
}

#[gpui::test]
fn a_themes_accents_are_used(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let home = TempDir::new();
        let style = json!({"accents": ["#ff0000ff", "#00ff00ff"]});
        home.add(
            "accents.json",
            &family(&[
                zed("Accented Dark", "dark", style.clone()),
                zed("Accented Light", "light", style),
            ]),
        );
        let settings = home.0.join("settings.json");
        fs::write(
            &settings,
            r#"{"theme": {"mode": "dark", "dark": "Accented Dark"}}"#,
        )
        .unwrap();
        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, settings);
            load(cx, &home, 2);
            yard_ui::apply_theme_setting(cx);
            for name in ["Accented Dark", "Accented Light"] {
                assert_eq!(accents(&registered(cx, name)), [RED, GREEN], "{name}");
            }
            assert_eq!(accents(cx.theme()), [RED, GREEN], "the active theme");
        });
        assert!(warnings(trace).is_empty(), "{:?}", warnings(trace));
    });
}

// Guard.
#[gpui::test]
fn a_theme_without_accents_keeps_the_default_ones(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let home = TempDir::new();
        home.add(
            "plain.json",
            &family(&[
                zed("Plain Dark", "dark", json!({})),
                zed("Plain Light", "light", json!({"accents": []})),
            ]),
        );
        cx.update(|cx| {
            load(cx, &home, 2);
            assert_eq!(
                accents(&registered(cx, "Plain Dark")),
                default_accents(false)
            );
            assert_eq!(
                accents(&registered(cx, "Plain Light")),
                default_accents(true)
            );
        });
        assert!(warnings(trace).is_empty(), "{:?}", warnings(trace));
    });
}

// One `WARN` about an accent, with neither the refused value nor any color.
#[track_caller]
fn assert_one_accent_warning(trace: &yard_log_capture::Trace) {
    let warnings = warnings(trace);
    assert_eq!(warnings.len(), 1, "expected one WARN: {warnings:?}");
    let warning = &warnings[0];
    assert!(warning.contains("accent"), "{warning}");
    assert!(!warning.contains("secret"), "{warning}");
    assert!(!warning.contains('#'), "{warning}");
}

#[gpui::test]
fn an_invalid_accent_is_skipped_with_one_warn(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let home = TempDir::new();
        home.add(
            "invalid.json",
            &family(&[zed(
                "Invalid Accent",
                "dark",
                json!({"accents": ["#ff0000ff", "#secret", "#00ff00ff"]}),
            )]),
        );
        cx.update(|cx| {
            load(cx, &home, 1);
            assert_eq!(accents(&registered(cx, "Invalid Accent")), [RED, GREEN]);
        });
        assert_one_accent_warning(trace);
    });
}

// An empty accent list would leave nothing to pick from.
#[gpui::test]
fn accents_with_no_valid_color_keep_the_default_ones(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let home = TempDir::new();
        home.add(
            "none.json",
            &family(&[zed(
                "No Valid Accent",
                "dark",
                json!({"accents": ["secret"]}),
            )]),
        );
        cx.update(|cx| {
            load(cx, &home, 1);
            assert_eq!(
                accents(&registered(cx, "No Valid Accent")),
                default_accents(false)
            );
        });
        assert_one_accent_warning(trace);
    });
}
