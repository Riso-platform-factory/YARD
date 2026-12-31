//! Contract tests for `c6-theme-colours` (#152): VS Code control colours,
//! hover/active tints, `button.*` being ignored, `panel_overlay_hover`, and
//! painted-control contrast across all eight bundled themes.

#[path = "support/forced_colors.rs"]
mod scene_support;
#[allow(dead_code)]
#[path = "support/vscode.rs"]
mod support;

use gpui::{App, Hsla, IntoElement, ParentElement, Rgba, Styled, TestAppContext, div, px, size};
use scene_support::{SceneHarness, contrast_ratio, probe_box};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};
use support::ThemeHome;
use theme::{Theme, ThemeRegistry};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
};
use yard_ui::{
    Button, ButtonStyle, CheckState, Checkbox, RadioGroup,
    feedback::{Progress, ProgressBar},
    v_flex,
};

// Every test in this binary shares one lock so tracing interest caching never
// races between tests capturing `theme-load` events and tests that do not.
static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

fn boot(cx: &mut App, home: &ThemeHome, settings: Value) {
    home.write("settings.json", &json!({"theme": settings}).to_string());
    yard_settings::init(cx);
    yard_settings::load(cx, home.themes().with_file_name("settings.json"));
    yard_ui::init(cx);
}

fn load_and_activate(cx: &mut App, home: &ThemeHome, settings: Value, expected: &str) {
    boot(cx, home, settings);
    yard_ui::load_user_themes(cx, &home.themes());
    yard_ui::apply_theme_setting(cx);
    assert_eq!(yard_ui::active_theme(cx), expected);
}

fn bytes(color: Hsla) -> [u8; 4] {
    let rgba = Rgba::from(color);
    [rgba.r, rgba.g, rgba.b, rgba.a].map(|channel| (channel * 255.).round() as u8)
}

fn hex(color: Hsla) -> String {
    let [r, g, b, a] = bytes(color);
    format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
}

fn registered(cx: &App, name: &str) -> std::sync::Arc<Theme> {
    ThemeRegistry::global(cx).get(name).unwrap()
}

/// Straight-alpha RGBA composite of `top` over `bottom`, keeping `bottom.a = 1`.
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

fn tint(base: [u8; 4], text: [u8; 4], alpha: f32) -> [u8; 4] {
    [
        (f32::from(base[0]) * (1. - alpha) + f32::from(text[0]) * alpha).round() as u8,
        (f32::from(base[1]) * (1. - alpha) + f32::from(text[1]) * alpha).round() as u8,
        (f32::from(base[2]) * (1. - alpha) + f32::from(text[2]) * alpha).round() as u8,
        0xff,
    ]
}

#[track_caller]
fn assert_rgba(actual: Hsla, expected: [u8; 4], what: &str) {
    assert_eq!(
        bytes(actual),
        expected,
        "{what}: got {}, expected #{:02x}{:02x}{:02x}{:02x}",
        hex(actual),
        expected[0],
        expected[1],
        expected[2],
        expected[3],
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
        "{what}: got {}, expected #{:02x}{:02x}{:02x}{:02x} (tolerance +/-1)",
        hex(actual),
        expected[0],
        expected[1],
        expected[2],
        expected[3],
    );
}

#[derive(Debug, Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }
}

#[derive(Default)]
struct Capture {
    theme_load_spans: Vec<u64>,
    entered: Vec<u64>,
    events: Vec<(Level, Fields, bool)>,
}

#[derive(Clone)]
struct Trace {
    next_id: Arc<AtomicU64>,
    capture: Arc<Mutex<Capture>>,
}

impl Trace {
    fn new() -> Self {
        Self {
            next_id: Arc::new(AtomicU64::new(1)),
            capture: Arc::new(Mutex::new(Capture::default())),
        }
    }
}

impl Subscriber for Trace {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_ui::")
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        if attributes.metadata().name() == "theme-load" {
            self.capture.lock().unwrap().theme_load_spans.push(id);
        }
        Id::from_u64(id)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut capture = self.capture.lock().unwrap();
        let in_load = !capture.entered.is_empty();
        capture
            .events
            .push((*event.metadata().level(), fields, in_load));
    }

    fn enter(&self, id: &Id) {
        let mut capture = self.capture.lock().unwrap();
        if capture.theme_load_spans.contains(&id.into_u64()) {
            capture.entered.push(id.into_u64());
        }
    }

    fn exit(&self, id: &Id) {
        let mut capture = self.capture.lock().unwrap();
        if capture.theme_load_spans.contains(&id.into_u64()) {
            capture.entered.pop();
        }
    }
}

#[gpui::test]
fn checkbox_background_wins_over_input_and_button(cx: &mut TestAppContext) {
    let _guard = lock();
    let home = ThemeHome::new();
    home.add(
        "precedence.json",
        &json!({
            "name": "Checkbox Wins",
            "type": "dark",
            "colors": {
                "foreground": "#e0e0e0",
                "checkbox.background": "#30343a",
                "input.background": "#50545a",
                "button.background": "#0078d4",
                "button.hoverBackground": "#026ec1",
                "button.secondaryBackground": "#204080",
            }
        })
        .to_string(),
    );
    cx.update(|cx| {
        load_and_activate(
            cx,
            &home,
            json!({"mode": "dark", "dark": "Checkbox Wins"}),
            "Checkbox Wins",
        );
        let colors = registered(cx, "Checkbox Wins").styles.colors.clone();
        let base = 0x30343aff_u32.to_be_bytes();
        let text = 0xe0e0e0ff_u32.to_be_bytes();
        assert_rgba(colors.element_background, base, "element_background");
        assert_rgba_near(
            colors.element_hover,
            tint(base, text, 0.04),
            "element_hover is 4% text over checkbox.background",
        );
        assert_rgba_near(
            colors.element_active,
            tint(base, text, 0.08),
            "element_active is 8% text over checkbox.background",
        );
    });
}

#[gpui::test]
fn input_background_is_used_when_checkbox_is_absent(cx: &mut TestAppContext) {
    let _guard = lock();
    let home = ThemeHome::new();
    home.add(
        "input-only.json",
        &json!({
            "name": "Input Only",
            "type": "light",
            "colors": {
                "foreground": "#202020",
                "input.background": "#f0f2f4",
                "button.background": "#005fb8",
                "button.hoverBackground": "#0258a8",
            }
        })
        .to_string(),
    );
    cx.update(|cx| {
        load_and_activate(
            cx,
            &home,
            json!({"mode": "light", "light": "Input Only"}),
            "Input Only",
        );
        let colors = registered(cx, "Input Only").styles.colors.clone();
        let base = 0xf0f2f4ff_u32.to_be_bytes();
        let text = 0x202020ff_u32.to_be_bytes();
        assert_rgba(colors.element_background, base, "element_background");
        assert_rgba_near(
            colors.element_hover,
            tint(base, text, 0.04),
            "element_hover is 4% text over input.background",
        );
        assert_rgba_near(
            colors.element_active,
            tint(base, text, 0.08),
            "element_active is 8% text over input.background",
        );
    });
}

#[gpui::test]
fn translucent_control_colors_composite_over_opaque_surface_background(cx: &mut TestAppContext) {
    let _guard = lock();
    let home = ThemeHome::new();
    home.add(
        "alpha-checkbox.json",
        &json!({
            "name": "Alpha Checkbox",
            "type": "dark",
            "colors": {
                "foreground": "#ffffff",
                "panel.background": "#0000ff80",
                "checkbox.background": "#ff000080",
            }
        })
        .to_string(),
    );
    home.add(
        "alpha-input.json",
        &json!({
            "name": "Alpha Input",
            "type": "light",
            "colors": {
                "foreground": "#000000",
                "input.background": "#00ff0080",
            }
        })
        .to_string(),
    );
    cx.update(|cx| {
        boot(cx, &home, json!({"mode": "dark"}));
        let one_light_surface = registered(cx, "One Light").styles.colors.surface_background;
        yard_ui::load_user_themes(cx, &home.themes());

        let alpha_cb = registered(cx, "Alpha Checkbox").styles.colors.clone();
        let expected_cb = composite_opaque(0xff000080, 0x0000ffff);
        assert_rgba_near(
            alpha_cb.element_background,
            expected_cb,
            "translucent checkbox composites over opaque surface_background",
        );
        assert_rgba_near(
            alpha_cb.element_hover,
            tint(expected_cb, [0xff, 0xff, 0xff, 0xff], 0.04),
            "element_hover tints composited checkbox",
        );
        assert_rgba_near(
            alpha_cb.element_active,
            tint(expected_cb, [0xff, 0xff, 0xff, 0xff], 0.08),
            "element_active tints composited checkbox",
        );

        let alpha_input = registered(cx, "Alpha Input").styles.colors.clone();
        let surface_rgba = bytes(one_light_surface);
        let expected_input = composite_opaque(0x00ff0080, u32::from_be_bytes(surface_rgba));
        assert_rgba_near(
            alpha_input.element_background,
            expected_input,
            "translucent input composites over One Light surface_background",
        );
    });
}

#[gpui::test]
fn neither_checkbox_nor_input_keeps_one_theme_defaults_and_ignores_button_ids(
    cx: &mut TestAppContext,
) {
    let _guard = lock();
    let home = ThemeHome::new();
    home.add(
        "button-only-dark.json",
        &json!({
            "name": "Button Only Dark",
            "type": "dark",
            "colors": {
                "foreground": "#cccccc",
                "editor.background": "#1f1f1f",
                "button.background": "#0078d4",
                "button.hoverBackground": "#026ec1",
                "button.secondaryBackground": "#336699",
            }
        })
        .to_string(),
    );
    home.add(
        "button-only-light.json",
        &json!({
            "name": "Button Only Light",
            "type": "light",
            "colors": {
                "foreground": "#3b3b3b",
                "editor.background": "#ffffff",
                "button.background": "#005fb8",
                "button.hoverBackground": "#0258a8",
                "button.secondaryBackground": "#ddeeff",
            }
        })
        .to_string(),
    );
    let trace = Trace::new();
    cx.update(|cx| {
        boot(cx, &home, json!({"mode": "dark"}));
        let one_dark = registered(cx, "One Dark").styles.colors.clone();
        let one_light = registered(cx, "One Light").styles.colors.clone();
        tracing::subscriber::with_default(trace.clone(), || {
            yard_ui::load_user_themes(cx, &home.themes());
        });

        for (name, base) in [
            ("Button Only Dark", &one_dark),
            ("Button Only Light", &one_light),
        ] {
            let colors = registered(cx, name).styles.colors.clone();
            assert_eq!(
                colors.element_background, base.element_background,
                "{name}: button.background must not change element_background"
            );
            assert_eq!(
                colors.element_hover, base.element_hover,
                "{name}: button.hoverBackground must not change element_hover"
            );
            assert_eq!(
                colors.element_active, base.element_active,
                "{name}: button.* must not change element_active"
            );
            assert_eq!(
                colors.panel_overlay_hover, base.panel_overlay_hover,
                "{name}: button.* must not change panel_overlay_hover"
            );
        }
    });

    let capture = trace.capture.lock().unwrap();
    let ignored: Vec<_> = capture
        .events
        .iter()
        .filter(|(_, fields, _)| {
            fields.0.keys().any(|key| key.contains("ignored"))
                || fields
                    .0
                    .get("message")
                    .is_some_and(|message| message.contains("ignor"))
        })
        .collect();
    assert_eq!(
        ignored.len(),
        1,
        "expected one ignored-ids DEBUG event: {:?}",
        capture.events
    );
    let (level, fields, in_load) = ignored[0];
    assert_eq!(*level, Level::DEBUG);
    assert!(*in_load, "ignored-ids event must occur inside theme-load");
    assert_eq!(
        fields.0.get("ignored").map(String::as_str),
        Some("6"),
        "expected 3 button.* ids counted per theme (6 total): {fields:?}"
    );
    let all_output = format!("{:?}", capture.events);
    for forbidden in [
        "button.background",
        "button.hoverBackground",
        "button.secondaryBackground",
    ] {
        assert!(
            !all_output.contains(forbidden),
            "ignored id {forbidden} must only be counted: {all_output}"
        );
    }
}

#[gpui::test]
fn default_in_including_file_removes_included_control_colors(cx: &mut TestAppContext) {
    let _guard = lock();
    let home = ThemeHome::new();
    home.add(
        "control-base.json",
        &json!({
            "name": "Control Base",
            "type": "dark",
            "colors": {
                "foreground": "#e0e0e0",
                "checkbox.background": "#404040",
                "input.background": "#282c34",
            }
        })
        .to_string(),
    );
    home.add(
        "drop-checkbox.json",
        &json!({
            "name": "Drop Checkbox",
            "include": "./control-base.json",
            "colors": {
                "checkbox.background": "default",
            }
        })
        .to_string(),
    );
    home.add(
        "drop-both.json",
        &json!({
            "name": "Drop Both",
            "include": "./control-base.json",
            "colors": {
                "checkbox.background": "default",
                "input.background": "default",
            }
        })
        .to_string(),
    );
    cx.update(|cx| {
        boot(cx, &home, json!({"mode": "dark"}));
        let one_dark = registered(cx, "One Dark").styles.colors.clone();
        yard_ui::load_user_themes(cx, &home.themes());

        let drop_cb = registered(cx, "Drop Checkbox").styles.colors.clone();
        let input_base = 0x282c34ff_u32.to_be_bytes();
        let text = 0xe0e0e0ff_u32.to_be_bytes();
        assert_rgba(
            drop_cb.element_background,
            input_base,
            "removing checkbox.background falls back to input.background",
        );
        assert_rgba_near(
            drop_cb.element_hover,
            tint(input_base, text, 0.04),
            "element_hover follows input.background",
        );
        assert_rgba_near(
            drop_cb.element_active,
            tint(input_base, text, 0.08),
            "element_active follows input.background",
        );

        let drop_both = registered(cx, "Drop Both").styles.colors.clone();
        assert_eq!(
            drop_both.element_background, one_dark.element_background,
            "removing both keeps One Dark element_background"
        );
        assert_eq!(
            drop_both.element_hover, one_dark.element_hover,
            "removing both keeps One Dark element_hover"
        );
        assert_eq!(
            drop_both.element_active, one_dark.element_active,
            "removing both keeps One Dark element_active"
        );
    });
}

#[gpui::test]
fn list_hover_alone_is_kept_for_element_hover_and_panel_overlay_hover_never_uses_button(
    cx: &mut TestAppContext,
) {
    let _guard = lock();
    let home = ThemeHome::new();
    home.add(
        "list-hover-only.json",
        &json!({
            "name": "List Hover Only",
            "type": "dark",
            "colors": {
                "list.hoverBackground": "#445566",
                "button.hoverBackground": "#ff00ff",
            }
        })
        .to_string(),
    );
    home.add(
        "panel-and-button.json",
        &json!({
            "name": "Panel And Button",
            "type": "dark",
            "colors": {
                "sideBar.background": "#304050",
                "button.hoverBackground": "#ff00ff",
            }
        })
        .to_string(),
    );
    home.add(
        "panel-and-checkbox-no-list-hover.json",
        &json!({
            "name": "Panel And Checkbox",
            "type": "dark",
            "colors": {
                "foreground": "#ffffff",
                "sideBar.background": "#304050",
                "checkbox.background": "#202020",
                "button.hoverBackground": "#ff00ff",
            }
        })
        .to_string(),
    );
    home.add(
        "panel-checkbox-and-list-hover.json",
        &json!({
            "name": "Panel Checkbox List Hover",
            "type": "dark",
            "colors": {
                "foreground": "#ffffff",
                "sideBar.background": "#304050",
                "checkbox.background": "#202020",
                "button.hoverBackground": "#ff00ff",
                "list.hoverBackground": "#ffffff80",
            }
        })
        .to_string(),
    );
    cx.update(|cx| {
        boot(cx, &home, json!({"mode": "dark"}));
        let one_dark = registered(cx, "One Dark").styles.colors.clone();
        yard_ui::load_user_themes(cx, &home.themes());

        let list_only = registered(cx, "List Hover Only").styles.colors.clone();
        assert_eq!(list_only.element_background, one_dark.element_background);
        assert_rgba(
            list_only.element_hover,
            [0x44, 0x55, 0x66, 0xff],
            "list.hoverBackground kept for element_hover",
        );
        assert_rgba(
            list_only.ghost_element_hover,
            [0x44, 0x55, 0x66, 0xff],
            "list.hoverBackground kept for ghost_element_hover",
        );
        assert_eq!(list_only.element_active, one_dark.element_active);

        let panel_button = registered(cx, "Panel And Button").styles.colors.clone();
        assert_eq!(
            panel_button.panel_overlay_hover, one_dark.panel_overlay_hover,
            "panel_overlay_hover must never come from button.hoverBackground"
        );

        let panel_checkbox = registered(cx, "Panel And Checkbox").styles.colors.clone();
        assert_eq!(
            panel_checkbox.panel_overlay_hover, one_dark.panel_overlay_hover,
            "panel_overlay_hover must stay default when list.hoverBackground is absent"
        );

        let panel_all = registered(cx, "Panel Checkbox List Hover")
            .styles
            .colors
            .clone();
        assert_rgba_near(
            panel_all.panel_overlay_hover,
            composite_opaque(0xffffff80, 0x304050ff),
            "panel_overlay_hover uses list.hoverBackground, not tinted element_hover or button.hoverBackground",
        );
        assert_rgba_near(
            panel_all.element_hover,
            tint([0x20, 0x20, 0x20, 0xff], [0xff, 0xff, 0xff, 0xff], 0.04),
            "element_hover still uses 4% tint of checkbox.background",
        );
    });
}

const BUNDLED_THEMES: [&str; 8] = [
    "One Dark",
    "One Light",
    "Dark+",
    "Light+",
    "Dark Modern",
    "Light Modern",
    "Dark High Contrast",
    "Light High Contrast",
];

#[test]
fn painted_controls_meet_contrast_across_all_eight_bundled_themes() {
    let _guard = lock();
    let mut failures = Vec::new();
    for theme_name in BUNDLED_THEMES {
        let mut harness = SceneHarness::open("dark", size(px(600.), px(420.)), |bounds, _, _| {
            v_flex()
                .gap_4()
                .items_start()
                .child(probe_box(
                    bounds,
                    "btn",
                    Button::new("audit-btn", "Action")
                        .style(ButtonStyle::Filled)
                        .on_click(|_, _| {}),
                ))
                .child(probe_box(
                    bounds,
                    "radio",
                    RadioGroup::new("audit-radio", "Choice")
                        .option("r0", "First")
                        .selected(Some(0)),
                ))
                .child(probe_box(
                    bounds,
                    "checkbox",
                    Checkbox::new("audit-cb", "Checked", CheckState::Checked),
                ))
                .child(probe_box(
                    bounds,
                    "progress",
                    div().w(px(200.)).child(ProgressBar::new(
                        "audit-progress",
                        "Progress",
                        Progress::Determinate {
                            value: 50.,
                            max: 100.,
                        },
                    )),
                ))
                .into_any_element()
        });
        harness.update_window(|_, cx| {
            yard_ui::choose_theme(cx, theme_name);
        });
        let resting = harness.settle();
        let root = harness.update_window(|_, cx| {
            assert_eq!(yard_ui::active_theme(cx), theme_name);
            Rgba::from(yard_ui::palette(cx).background)
        });

        let check = |failures: &mut Vec<String>, pair: &str, fg: Hsla, bg: Hsla, min: f64| {
            let fg_rgba = Rgba::from(fg);
            let bg_rgba = Rgba::from(bg);
            let ratio = contrast_ratio(fg_rgba, bg_rgba, root);
            if ratio < min {
                failures.push(format!(
                    "{theme_name} / {pair}: {ratio:.3}:1 < {min:.1}:1 (fg={}, bg={}, root={})",
                    hex(fg),
                    hex(bg),
                    hex(root.into()),
                ));
            }
        };

        // Filled button: resting, hovered, pressed.
        let btn_bounds = harness.box_bounds("btn");
        let btn_bg = resting
            .fills_in(btn_bounds)
            .into_iter()
            .last()
            .unwrap_or_else(|| panic!("{theme_name}: missing filled button background"));
        let btn_fg = resting
            .glyphs_in(btn_bounds)
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("{theme_name}: missing filled button label"))
            .color;
        check(
            &mut failures,
            "filled button text on resting fill",
            btn_fg,
            btn_bg,
            4.5,
        );

        let hovered = harness.hover_box("btn");
        let hover_bg = hovered
            .fills_in(btn_bounds)
            .into_iter()
            .last()
            .unwrap_or_else(|| panic!("{theme_name}: missing hovered button background"));
        assert_ne!(
            bytes(hover_bg),
            bytes(btn_bg),
            "{theme_name}: hovering filled button must change its fill"
        );
        let hover_fg = hovered
            .glyphs_in(btn_bounds)
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("{theme_name}: missing hovered button label"))
            .color;
        check(
            &mut failures,
            "filled button text on hovered fill",
            hover_fg,
            hover_bg,
            4.5,
        );

        let pressed = harness.press_box("btn");
        let press_bg = pressed
            .fills_in(btn_bounds)
            .into_iter()
            .last()
            .unwrap_or_else(|| panic!("{theme_name}: missing pressed button background"));
        assert_ne!(
            bytes(press_bg),
            bytes(btn_bg),
            "{theme_name}: pressing filled button must change its fill"
        );
        let press_fg = pressed
            .glyphs_in(btn_bounds)
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("{theme_name}: missing pressed button label"))
            .color;
        check(
            &mut failures,
            "filled button text on pressed fill",
            press_fg,
            press_bg,
            4.5,
        );
        let _ = harness.release_box("btn");

        // Radio dot on indicator background (two filled quads: outer ring, inner dot).
        let radio_bounds = harness.box_bounds("radio");
        let mut radio_quads: Vec<_> = resting
            .quads_in(radio_bounds)
            .into_iter()
            .filter_map(|quad| quad.solid_bg().map(|bg| (quad.bounds.size.width, bg)))
            .collect();
        radio_quads.sort_by(|a, b| b.0.as_f32().total_cmp(&a.0.as_f32()));
        assert!(
            radio_quads.len() >= 2,
            "{theme_name}: expected radio circle and dot quads, got {radio_quads:?}"
        );
        check(
            &mut failures,
            "radio dot on indicator fill",
            radio_quads[radio_quads.len() - 1].1,
            radio_quads[0].1,
            3.0,
        );

        // Checkbox check mark icon on checked box fill.
        let cb_bounds = harness.box_bounds("checkbox");
        let cb_bg = resting
            .fills_in(cb_bounds)
            .into_iter()
            .last()
            .unwrap_or_else(|| panic!("{theme_name}: missing checkbox box fill"));
        let cb_icon = resting
            .icons_in(cb_bounds)
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("{theme_name}: missing checkbox check mark"))
            .color;
        check(
            &mut failures,
            "checkbox check mark on box fill",
            cb_icon,
            cb_bg,
            3.0,
        );

        // Progress bar determinate fill on track (two filled quads: track, fill).
        let progress_bounds = harness.box_bounds("progress");
        let mut progress_quads: Vec<_> = resting
            .quads_in(progress_bounds)
            .into_iter()
            .filter_map(|quad| quad.solid_bg().map(|bg| (quad.bounds.size.width, bg)))
            .collect();
        progress_quads.sort_by(|a, b| b.0.as_f32().total_cmp(&a.0.as_f32()));
        assert!(
            progress_quads.len() >= 2,
            "{theme_name}: expected progress track and fill quads, got {progress_quads:?}"
        );
        check(
            &mut failures,
            "progress fill on track",
            progress_quads[progress_quads.len() - 1].1,
            progress_quads[0].1,
            3.0,
        );
    }

    assert!(
        failures.is_empty(),
        "painted control contrast failures:\n{}",
        failures.join("\n")
    );
}
