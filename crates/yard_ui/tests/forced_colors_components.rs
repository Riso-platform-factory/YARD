#![cfg(feature = "test-support")]
//! Component acceptance tests for windows-forced-colors (#52) part C:
//! pairs (`Highlight`/`HighlightText`, `ButtonFace`/`ButtonText`,
//! `Window`/`WindowText`), two-stroke focus visual (`WindowText` outside,
//! `Window` inside) on resting and selected rows alike, distinct state shapes
//! (hover outline, pressed edge, selected check/rail, active tab marker, raised
//! surface outline without shadow), disabled controls in opaque `GrayText` with
//! no opacity fade, status icons and labels in `WindowText` on `Window`,
//! untouched raster image pixels, surface-matched monochrome icons, text input
//! selection/IME underline/caret, window controls, WCAG AA contrast across the
//! four built-in Windows 11 palettes (`Aquatic`, `Desert`, `Dusk`, `Night sky`)
//! and `Custom`, plus live round-trip back to normal theme painting.
//!
//! Seams used (all already present from parts A & B and GPUI test-support):
//! - `yard_ui::set_system_forced_colors_for_test` and
//!   `yard_ui::set_system_a11y_preferences_for_test` (part A);
//! - `yard_ui::forced_colors::{PaletteSource, SystemColorRole, decode_colorref}`
//!   (part A & B);
//! - GPUI `HeadlessAppContext::with_platform` + `PlatformHeadlessRenderer` to
//!   inspect every painted `Quad`, `Shadow`, `Underline`, `MonochromeSprite`
//!   (text glyphs + SVG icons), and `PolychromeSprite` (raster images);
//! - `yard_ui::image::test_support::{ImageProbe, Paint}` for raster origin pixel
//!   verification.
//!
//! No new test seams are required in `src/`.

#[path = "support/forced_colors.rs"]
mod support;

use gpui::{
    AppContext, Bounds, Context, DismissEvent, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, Hsla, InteractiveElement, IntoElement, Modifiers, MouseButton,
    MouseMoveEvent, ParentElement, Pixels, PlatformInput, Point, Render, Rgba, Styled,
    TestAppContext, VisualTestContext, Window, WindowButton, div, point, px, size,
};
use std::{cell::RefCell, collections::HashSet, rc::Rc, sync::Arc, time::Duration};
use support::*;
use yard_ui::{
    A11yPreferences, ActionRow, Avatar, Button, ButtonStyle, Card, CheckState, Checkbox, Dropdown,
    Headline, HeadlineSize, Icon, IconButton, IconName, Image, ImageSource, Label, List, ListItem,
    Menu, Modal, ModalHeader, ModalSurface, Popover, RadioGroup, Reveal, RichText, SectionHeader,
    Slider, Space, Span, StatusLine, Switch, Tab, TabBar, TextField, TextInput, Toast, ToastKind,
    ToastLayer, Tooltip, TreeChildren, TreeNode, TreeSelectionMode, TreeView, WindowButtons,
    WindowsWindowButtons, default_button_layout,
    feedback::{Badge, Callout, Severity},
    h_flex,
    image::test_support::{ImageProbe, Paint},
    raised_frame, set_system_a11y_preferences_for_test, set_system_forced_colors_for_test, v_flex,
};

const RED_PNG: &[u8] = include_bytes!("fixtures/images/red.png");

type Slot<T> = Rc<RefCell<Option<T>>>;
type TestTree = TreeView<usize, ()>;

struct PopoverView(FocusHandle);
impl EventEmitter<DismissEvent> for PopoverView {}
impl Focusable for PopoverView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.0.clone()
    }
}
impl Render for PopoverView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.0)
            .w(px(150.))
            .h(px(64.))
            .child(Label::new("Popover content"))
    }
}

fn all_palettes() -> Vec<(&'static str, Roles)> {
    let mut list = vec![("Sentinels", SENTINELS)];
    list.extend(AUDITED_PALETTES);
    list
}

fn check_contrast_if_audited(label: &str, roles: Roles, fg: Hsla, bg: Hsla, minimum: f64) {
    if roles == SENTINELS {
        return;
    }
    let root = role_rgba(roles, RoleSlot::Window);
    assert_contrast(fg, bg, root, minimum, label);
}

fn assert_glyphs_color(
    scene: &SceneSnapshot,
    region: Bounds<Pixels>,
    expected: [u8; 4],
    label: &str,
) -> Hsla {
    let glyphs = scene.glyphs_in(region);
    assert!(
        !glyphs.is_empty(),
        "{label}: expected painted text glyphs in {region:?}"
    );
    for glyph in &glyphs {
        assert_eq!(
            hsla_bytes(glyph.color),
            expected,
            "{label}: glyph {:?} painted {:?}, expected {expected:?}",
            glyph.text,
            hsla_bytes(glyph.color),
        );
    }
    glyphs[0].color
}

fn assert_icons_color(
    scene: &SceneSnapshot,
    region: Bounds<Pixels>,
    expected: [u8; 4],
    label: &str,
) -> Hsla {
    let icons = scene.icons_in(region);
    assert!(
        !icons.is_empty(),
        "{label}: expected painted icons in {region:?}"
    );
    for icon in &icons {
        assert_eq!(
            hsla_bytes(icon.color),
            expected,
            "{label}: icon {:?} painted {:?}, expected {expected:?}",
            icon.svg_path,
            hsla_bytes(icon.color),
        );
    }
    icons[0].color
}

fn assert_has_fill(
    scene: &SceneSnapshot,
    region: Bounds<Pixels>,
    expected: [u8; 4],
    label: &str,
) -> Hsla {
    let fills = scene.fills_in(region);
    let found = fills.iter().copied().find(|&bg| hsla_bytes(bg) == expected);
    assert!(
        found.is_some(),
        "{label}: expected solid fill {expected:?} in {region:?}, got {:?}",
        fills.iter().map(|&c| hsla_bytes(c)).collect::<Vec<_>>()
    );
    found.unwrap()
}

fn has_selection_shape(
    selected_scene: &SceneSnapshot,
    selected_bounds: Bounds<Pixels>,
    resting_scene: &SceneSnapshot,
    resting_bounds: Bounds<Pixels>,
    hovered_scene: &SceneSnapshot,
    hovered_bounds: Bounds<Pixels>,
) -> bool {
    // 1. Extra check (or selection) SVG icon inside the selected row.
    if selected_scene.icons_in(selected_bounds).len() > resting_scene.icons_in(resting_bounds).len()
    {
        return true;
    }
    // 2. Narrow rail quad (vertical bar) inside the selected row that is not in resting/hovered.
    let is_rail = |quad: &&PaintedQuad, bounds: Bounds<Pixels>| {
        quad.solid_bg().is_some()
            && quad.bounds.size.width > px(0.)
            && quad.bounds.size.width <= px(8.)
            && quad.bounds.size.height >= bounds.size.height * 0.4
    };
    let selected_rails = selected_scene
        .quads_in(selected_bounds)
        .into_iter()
        .filter(|q| is_rail(q, selected_bounds))
        .count();
    let resting_rails = resting_scene
        .quads_in(resting_bounds)
        .into_iter()
        .filter(|q| is_rail(q, resting_bounds))
        .count();
    let hovered_rails = hovered_scene
        .quads_in(hovered_bounds)
        .into_iter()
        .filter(|q| is_rail(q, hovered_bounds))
        .count();
    if selected_rails > resting_rails && selected_rails > hovered_rails {
        return true;
    }
    // 3. Asymmetric rail border (e.g. thicker leading/trailing edge) distinct from resting & hover.
    let selected_borders = border_signatures(selected_scene, selected_bounds);
    let resting_borders = border_signatures(resting_scene, resting_bounds);
    let hovered_borders = border_signatures(hovered_scene, hovered_bounds);
    let has_asymmetric_border = selected_borders.iter().any(|sig| {
        let [t, r, b, l] = sig.widths_hundredths;
        let max_side = t.max(r).max(b).max(l);
        let min_side = t.min(r).min(b).min(l);
        max_side > min_side && max_side > 0
    });
    has_asymmetric_border
        && selected_borders != resting_borders
        && selected_borders != hovered_borders
}

fn has_active_tab_marker(
    scene: &SceneSnapshot,
    active_bounds: Bounds<Pixels>,
    inactive_bounds: Bounds<Pixels>,
) -> bool {
    let is_bar_marker = |quad: &&PaintedQuad, bounds: Bounds<Pixels>| {
        quad.solid_bg().is_some()
            && quad.bounds.size.height > px(0.)
            && quad.bounds.size.height <= px(6.)
            && quad.bounds.size.width >= bounds.size.width * 0.4
    };
    let active_bars = scene
        .quads_in(active_bounds)
        .into_iter()
        .filter(|q| is_bar_marker(q, active_bounds))
        .count();
    let inactive_bars = scene
        .quads_in(inactive_bounds)
        .into_iter()
        .filter(|q| is_bar_marker(q, inactive_bounds))
        .count();
    if active_bars > inactive_bars {
        return true;
    }
    let max_horiz_border = |bounds: Bounds<Pixels>| {
        scene
            .border_quads_in(bounds)
            .into_iter()
            .map(|q| q.border_widths[0].max(q.border_widths[2]))
            .fold(0.0_f32, f32::max)
    };
    max_horiz_border(active_bounds) >= 2.0
        && max_horiz_border(active_bounds) > max_horiz_border(inactive_bounds)
}

#[test]
fn filled_and_subtle_buttons_pair_colors_and_keep_hover_pressed_focus_and_disabled_states() {
    for (palette_name, roles) in all_palettes() {
        let before_focus: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
        let bf = before_focus.clone();

        let mut harness =
            SceneHarness::open_forced(roles, size(px(900.), px(420.)), move |bounds, _, cx| {
                let anchor = bf
                    .borrow_mut()
                    .get_or_insert_with(|| cx.focus_handle().tab_index(0).tab_stop(true))
                    .clone();
                v_flex()
                    .size_full()
                    .gap_4()
                    .items_start()
                    .child(
                        div()
                            .id("focus-anchor")
                            .track_focus(&anchor)
                            .w(px(8.))
                            .h(px(8.)),
                    )
                    .child(
                        h_flex()
                            .gap_4()
                            .child(probe_box(
                                bounds,
                                "filled",
                                Button::new("fc-filled", "Save")
                                    .style(ButtonStyle::Filled)
                                    .start_icon(IconName::Check)
                                    .on_click(|_, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "subtle",
                                Button::new("fc-subtle", "More")
                                    .style(ButtonStyle::Subtle)
                                    .start_icon(IconName::Plus)
                                    .on_click(|_, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "outlined",
                                Button::new("fc-outlined", "Edit")
                                    .style(ButtonStyle::Outlined)
                                    .start_icon(IconName::Info)
                                    .on_click(|_, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "toggled",
                                Button::new("fc-toggled", "Pin")
                                    .style(ButtonStyle::Subtle)
                                    .toggle_state(true)
                                    .start_icon(IconName::Check)
                                    .on_click(|_, _| {}),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_4()
                            .child(probe_box(
                                bounds,
                                "dis_filled",
                                Button::new("fc-dis-filled", "Locked")
                                    .style(ButtonStyle::Filled)
                                    .start_icon(IconName::Close)
                                    .disabled(true),
                            ))
                            .child(probe_box(
                                bounds,
                                "dis_subtle",
                                Button::new("fc-dis-subtle", "Unavailable")
                                    .style(ButtonStyle::Subtle)
                                    .start_icon(IconName::Dash)
                                    .disabled(true),
                            ))
                            .child(probe_box(
                                bounds,
                                "ib_filled",
                                IconButton::new("fc-ib-filled", IconName::Plus)
                                    .style(ButtonStyle::Filled)
                                    .aria_label("Add")
                                    .on_click(|_, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "ib_toggled",
                                IconButton::new("fc-ib-toggled", IconName::Check)
                                    .style(ButtonStyle::Subtle)
                                    .toggle_state(true)
                                    .aria_label("Selected")
                                    .on_click(|_, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "ib_disabled",
                                IconButton::new("fc-ib-disabled", IconName::Close)
                                    .style(ButtonStyle::Filled)
                                    .aria_label("Disabled")
                                    .disabled(true),
                            )),
                    )
                    .into_any_element()
            });

        let resting = harness.draw();
        let win_bg = Hsla::from(role_rgba(roles, RoleSlot::Window));
        let window_text = role_bytes(roles, RoleSlot::WindowText);
        let button_face = role_bytes(roles, RoleSlot::ButtonFace);
        let button_text = role_bytes(roles, RoleSlot::ButtonText);
        let highlight = role_bytes(roles, RoleSlot::Highlight);
        let highlight_text = role_bytes(roles, RoleSlot::HighlightText);
        let gray_text = role_bytes(roles, RoleSlot::GrayText);

        // Filled button resting: ButtonFace bg, ButtonText label + icon, essential border outline.
        let filled_box = harness.box_bounds("filled");
        let filled_bg = assert_has_fill(
            &resting,
            filled_box,
            button_face,
            &format!("{palette_name}: Filled button resting bg"),
        );
        let filled_fg = assert_glyphs_color(
            &resting,
            filled_box,
            button_text,
            &format!("{palette_name}: Filled button resting label"),
        );
        assert_icons_color(
            &resting,
            filled_box,
            button_text,
            &format!("{palette_name}: Filled button resting icon"),
        );
        let filled_resting_borders = resting.border_quads_in(filled_box);
        assert!(
            filled_resting_borders.iter().any(|q| q.has_all_borders()),
            "{palette_name}: Filled button resting must paint a 4-sided outline"
        );
        check_contrast_if_audited(
            &format!("{palette_name}: Filled button label/bg"),
            roles,
            filled_fg,
            filled_bg,
            4.5,
        );
        check_contrast_if_audited(
            &format!("{palette_name}: Filled button border/Window"),
            roles,
            filled_resting_borders[0].border_color,
            win_bg,
            3.0,
        );

        // Outlined button resting: ButtonFace bg, ButtonText label + icon.
        let outlined_box = harness.box_bounds("outlined");
        assert_has_fill(
            &resting,
            outlined_box,
            button_face,
            &format!("{palette_name}: Outlined button resting bg"),
        );
        assert_glyphs_color(
            &resting,
            outlined_box,
            button_text,
            &format!("{palette_name}: Outlined button resting label"),
        );
        assert_icons_color(
            &resting,
            outlined_box,
            button_text,
            &format!("{palette_name}: Outlined button resting icon"),
        );

        // Subtle button resting: WindowText label + icon, no resting outline.
        let subtle_box = harness.box_bounds("subtle");
        let subtle_fg = assert_glyphs_color(
            &resting,
            subtle_box,
            window_text,
            &format!("{palette_name}: Subtle button resting label"),
        );
        assert_icons_color(
            &resting,
            subtle_box,
            window_text,
            &format!("{palette_name}: Subtle button resting icon"),
        );
        check_contrast_if_audited(
            &format!("{palette_name}: Subtle button label/Window"),
            roles,
            subtle_fg,
            win_bg,
            4.5,
        );
        let subtle_resting_sigs = border_signatures(&resting, subtle_box);

        // Hover on Subtle button: Highlight bg, HighlightText label + icon, hover outline!
        let hovered_subtle = harness.hover_box("subtle");
        let hover_bg = assert_has_fill(
            &hovered_subtle,
            subtle_box,
            highlight,
            &format!("{palette_name}: Subtle button hover bg"),
        );
        let hover_fg = assert_glyphs_color(
            &hovered_subtle,
            subtle_box,
            highlight_text,
            &format!("{palette_name}: Subtle button hover label"),
        );
        assert_icons_color(
            &hovered_subtle,
            subtle_box,
            highlight_text,
            &format!("{palette_name}: Subtle button hover icon"),
        );
        let subtle_hover_borders = hovered_subtle.border_quads_in(subtle_box);
        assert!(
            subtle_hover_borders.iter().any(|q| q.has_all_borders()),
            "{palette_name}: hovered Subtle button must paint a 4-sided hover outline"
        );
        let subtle_hover_sigs = border_signatures(&hovered_subtle, subtle_box);
        assert_ne!(
            subtle_hover_sigs, subtle_resting_sigs,
            "{palette_name}: hovered Subtle button border must differ from resting"
        );
        check_contrast_if_audited(
            &format!("{palette_name}: Subtle button hover label/Highlight"),
            roles,
            hover_fg,
            hover_bg,
            4.5,
        );

        // Pressed on Subtle button: Highlight bg, HighlightText label + icon, pressed edge distinct from hover!
        let pressed_subtle = harness.press_box("subtle");
        assert_has_fill(
            &pressed_subtle,
            subtle_box,
            highlight,
            &format!("{palette_name}: Subtle button pressed bg"),
        );
        assert_glyphs_color(
            &pressed_subtle,
            subtle_box,
            highlight_text,
            &format!("{palette_name}: Subtle button pressed label"),
        );
        assert_icons_color(
            &pressed_subtle,
            subtle_box,
            highlight_text,
            &format!("{palette_name}: Subtle button pressed icon"),
        );
        let subtle_pressed_sigs = border_signatures(&pressed_subtle, subtle_box);
        assert!(
            !subtle_pressed_sigs.is_empty(),
            "{palette_name}: pressed Subtle button must paint an edge"
        );
        assert_ne!(
            subtle_pressed_sigs, subtle_hover_sigs,
            "{palette_name}: pressed Subtle button edge must differ from hover outline"
        );
        harness.release_box("subtle");

        // Hover and press on Filled button also pair Highlight + HighlightText and keep distinct shapes.
        let filled_resting_sigs = border_signatures(&resting, filled_box);
        let hovered_filled = harness.hover_box("filled");
        assert_has_fill(
            &hovered_filled,
            filled_box,
            highlight,
            &format!("{palette_name}: Filled button hover bg"),
        );
        assert_glyphs_color(
            &hovered_filled,
            filled_box,
            highlight_text,
            &format!("{palette_name}: Filled button hover label"),
        );
        assert_icons_color(
            &hovered_filled,
            filled_box,
            highlight_text,
            &format!("{palette_name}: Filled button hover icon"),
        );
        let filled_hover_sigs = border_signatures(&hovered_filled, filled_box);
        let pressed_filled = harness.press_box("filled");
        assert_has_fill(
            &pressed_filled,
            filled_box,
            highlight,
            &format!("{palette_name}: Filled button pressed bg"),
        );
        assert_glyphs_color(
            &pressed_filled,
            filled_box,
            highlight_text,
            &format!("{palette_name}: Filled button pressed label"),
        );
        let filled_pressed_sigs = border_signatures(&pressed_filled, filled_box);
        assert_ne!(
            filled_pressed_sigs, filled_hover_sigs,
            "{palette_name}: pressed Filled button edge must differ from hover outline"
        );
        assert_ne!(
            filled_pressed_sigs, filled_resting_sigs,
            "{palette_name}: pressed Filled button edge must differ from resting outline"
        );
        harness.release_box("filled");
        harness.leave_hover();

        // Toggled button and IconButton: Highlight bg + HighlightText fg.
        let toggled_box = harness.box_bounds("toggled");
        assert_has_fill(
            &resting,
            toggled_box,
            highlight,
            &format!("{palette_name}: toggled button bg"),
        );
        assert_glyphs_color(
            &resting,
            toggled_box,
            highlight_text,
            &format!("{palette_name}: toggled button label"),
        );
        assert_icons_color(
            &resting,
            toggled_box,
            highlight_text,
            &format!("{palette_name}: toggled button icon"),
        );

        let ib_filled_box = harness.box_bounds("ib_filled");
        assert_has_fill(
            &resting,
            ib_filled_box,
            button_face,
            &format!("{palette_name}: Filled IconButton bg"),
        );
        assert_icons_color(
            &resting,
            ib_filled_box,
            button_text,
            &format!("{palette_name}: Filled IconButton icon"),
        );
        let ib_toggled_box = harness.box_bounds("ib_toggled");
        assert_has_fill(
            &resting,
            ib_toggled_box,
            highlight,
            &format!("{palette_name}: toggled IconButton bg"),
        );
        assert_icons_color(
            &resting,
            ib_toggled_box,
            highlight_text,
            &format!("{palette_name}: toggled IconButton icon"),
        );

        // Keyboard focus on Filled button: two-stroke focus visual.
        let anchor = before_focus.borrow().clone().unwrap();
        harness.focus_via_keyboard(&anchor);
        harness.update_window(|window, cx| window.focus_next(cx));
        let focused = harness.draw();
        assert_two_stroke_focus_ring(
            &focused,
            filled_box,
            roles,
            &format!("{palette_name}: keyboard-focused Filled button"),
        );

        // Disabled buttons: GrayText for text, icons, and borders; NO opacity fade.
        for name in ["dis_filled", "dis_subtle"] {
            let region = harness.box_bounds(name);
            assert_no_opacity_fade_in(&resting, region, &format!("{palette_name}: {name}"));
            assert_glyphs_color(
                &resting,
                region,
                gray_text,
                &format!("{palette_name}: {name} label"),
            );
            assert_icons_color(
                &resting,
                region,
                gray_text,
                &format!("{palette_name}: {name} icon"),
            );
        }
        let dis_filled_borders = resting.border_quads_in(harness.box_bounds("dis_filled"));
        assert!(
            !dis_filled_borders.is_empty()
                && dis_filled_borders
                    .iter()
                    .all(|q| hsla_bytes(q.border_color) == gray_text),
            "{palette_name}: disabled Filled button border must be opaque GrayText, got {dis_filled_borders:#?}"
        );
        let ib_dis_box = harness.box_bounds("ib_disabled");
        assert_no_opacity_fade_in(
            &resting,
            ib_dis_box,
            &format!("{palette_name}: ib_disabled"),
        );
        assert_icons_color(
            &resting,
            ib_dis_box,
            gray_text,
            &format!("{palette_name}: disabled IconButton icon"),
        );
    }
}

#[test]
fn switch_checkbox_and_radio_group_pair_colors_and_disable_with_gray_text_without_fade() {
    for (palette_name, roles) in all_palettes() {
        let before_focus: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
        let bf = before_focus.clone();

        let mut harness =
            SceneHarness::open_forced(roles, size(px(900.), px(560.)), move |bounds, _, cx| {
                let anchor = bf
                    .borrow_mut()
                    .get_or_insert_with(|| cx.focus_handle().tab_index(0).tab_stop(true))
                    .clone();
                v_flex()
                    .size_full()
                    .gap_4()
                    .items_start()
                    .child(
                        div()
                            .id("fc-form-anchor")
                            .track_focus(&anchor)
                            .w(px(8.))
                            .h(px(8.)),
                    )
                    .child(
                        h_flex()
                            .gap_4()
                            .child(probe_box(
                                bounds,
                                "sw_off",
                                Switch::new("fc-sw-off", "Sync", false)
                                    .show_label(true)
                                    .on_toggle(|_, _, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "sw_on",
                                Switch::new("fc-sw-on", "Active", true)
                                    .show_label(true)
                                    .on_toggle(|_, _, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "sw_dis_off",
                                Switch::new("fc-sw-doff", "Muted off", false)
                                    .show_label(true)
                                    .disabled(true),
                            ))
                            .child(probe_box(
                                bounds,
                                "sw_dis_on",
                                Switch::new("fc-sw-don", "Muted on", true)
                                    .show_label(true)
                                    .disabled(true),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_4()
                            .child(probe_box(
                                bounds,
                                "cb_unchecked",
                                Checkbox::new("fc-cb-u", "Opt A", CheckState::Unchecked)
                                    .on_change(|_, _, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "cb_checked",
                                Checkbox::new("fc-cb-c", "Opt B", CheckState::Checked)
                                    .on_change(|_, _, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "cb_mixed",
                                Checkbox::new("fc-cb-m", "Opt C", CheckState::Indeterminate)
                                    .on_change(|_, _, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "cb_dis_checked",
                                Checkbox::new("fc-cb-dc", "Locked B", CheckState::Checked)
                                    .disabled(true),
                            ))
                            .child(probe_box(
                                bounds,
                                "cb_dis_unchecked",
                                Checkbox::new("fc-cb-du", "Locked A", CheckState::Unchecked)
                                    .disabled(true),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_6()
                            .items_start()
                            .child(probe_box(
                                bounds,
                                "radio_group",
                                RadioGroup::new("fc-rg", "Choice")
                                    .option("fc-r0", "First")
                                    .option("fc-r1", "Second")
                                    .option_disabled("fc-r2", "Third")
                                    .selected(Some(0))
                                    .on_change(|_, _, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "radio_disabled",
                                RadioGroup::new("fc-rg-dis", "Locked group")
                                    .option("fc-rd0", "Only")
                                    .selected(Some(0))
                                    .disabled(true),
                            )),
                    )
                    .into_any_element()
            });

        let scene = harness.draw();
        let window_bg = role_bytes(roles, RoleSlot::Window);
        let window_text = role_bytes(roles, RoleSlot::WindowText);
        let button_face = role_bytes(roles, RoleSlot::ButtonFace);
        let button_text = role_bytes(roles, RoleSlot::ButtonText);
        let highlight = role_bytes(roles, RoleSlot::Highlight);
        let highlight_text = role_bytes(roles, RoleSlot::HighlightText);
        let gray_text = role_bytes(roles, RoleSlot::GrayText);
        let win_hsla = Hsla::from(role_rgba(roles, RoleSlot::Window));

        let expected_pair = |bg: [u8; 4]| -> Option<[u8; 4]> {
            if bg == button_face {
                Some(button_text)
            } else if bg == highlight {
                Some(highlight_text)
            } else if bg == window_bg {
                Some(window_text)
            } else {
                None
            }
        };

        // --- Switch off and on ---
        for (name, label_text) in [("sw_off", "Sync"), ("sw_on", "Active")] {
            let region = harness.box_bounds(name);
            assert_no_opacity_fade_in(&scene, region, &format!("{palette_name}: {name}"));
            assert_glyphs_color(
                &scene,
                region,
                window_text,
                &format!("{palette_name}: {name} label {label_text}"),
            );
            let quads = scene.quads_in(region);
            let track = quads
                .iter()
                .find(|q| q.has_all_borders() && q.solid_bg().is_some())
                .unwrap_or_else(|| {
                    panic!("{palette_name}: {name} expected bordered track quad in {quads:#?}")
                });
            let track_bg = track.solid_bg().unwrap();
            let thumb = quads
                .iter()
                .find(|q| {
                    q.solid_bg().is_some()
                        && q.bounds.size.width < track.bounds.size.width
                        && q.bounds.size.height <= track.bounds.size.height
                })
                .unwrap_or_else(|| {
                    panic!("{palette_name}: {name} expected thumb quad inside track in {quads:#?}")
                });
            let thumb_fg = thumb.solid_bg().unwrap();
            let want_thumb = expected_pair(hsla_bytes(track_bg)).unwrap_or_else(|| {
                panic!(
                    "{palette_name}: {name} track bg {:?} is not a system control surface",
                    hsla_bytes(track_bg)
                )
            });
            assert_eq!(
                hsla_bytes(thumb_fg),
                want_thumb,
                "{palette_name}: {name} thumb must pair with track bg {:?}",
                hsla_bytes(track_bg)
            );
            check_contrast_if_audited(
                &format!("{palette_name}: {name} thumb/track"),
                roles,
                thumb_fg,
                track_bg,
                3.0,
            );
            check_contrast_if_audited(
                &format!("{palette_name}: {name} border/Window"),
                roles,
                track.border_color,
                win_hsla,
                3.0,
            );
        }

        // Disabled switches: opaque GrayText for label, border, and thumb.
        for name in ["sw_dis_off", "sw_dis_on"] {
            let region = harness.box_bounds(name);
            assert_no_opacity_fade_in(&scene, region, &format!("{palette_name}: {name}"));
            assert_glyphs_color(
                &scene,
                region,
                gray_text,
                &format!("{palette_name}: {name} disabled label"),
            );
            let borders = scene.border_quads_in(region);
            assert!(
                !borders.is_empty()
                    && borders
                        .iter()
                        .all(|q| hsla_bytes(q.border_color) == gray_text),
                "{palette_name}: {name} disabled track border must be GrayText: {borders:#?}"
            );
            assert!(
                scene
                    .fills_in(region)
                    .iter()
                    .any(|&bg| hsla_bytes(bg) == gray_text),
                "{palette_name}: {name} disabled thumb must be GrayText"
            );
        }

        // --- Checkbox unchecked, checked, indeterminate ---
        for name in ["cb_unchecked", "cb_checked", "cb_mixed"] {
            let region = harness.box_bounds(name);
            assert_no_opacity_fade_in(&scene, region, &format!("{palette_name}: {name}"));
            assert_glyphs_color(
                &scene,
                region,
                window_text,
                &format!("{palette_name}: {name} label"),
            );
            let box_quad = scene
                .border_quads_in(region)
                .into_iter()
                .find(|q| q.has_all_borders())
                .unwrap_or_else(|| panic!("{palette_name}: {name} expected bordered checkbox box"));
            check_contrast_if_audited(
                &format!("{palette_name}: {name} box border/Window"),
                roles,
                box_quad.border_color,
                win_hsla,
                3.0,
            );
            if name != "cb_unchecked" {
                let fill_color = box_quad.solid_bg().unwrap_or(win_hsla);
                let expected_icon = expected_pair(hsla_bytes(fill_color)).unwrap_or_else(|| {
                    panic!(
                        "{palette_name}: {name} box fill {:?} must be ButtonFace, Highlight, or Window",
                        hsla_bytes(fill_color)
                    )
                });
                let icon_color = assert_icons_color(
                    &scene,
                    region,
                    expected_icon,
                    &format!("{palette_name}: {name} check/dash icon"),
                );
                check_contrast_if_audited(
                    &format!("{palette_name}: {name} icon/box"),
                    roles,
                    icon_color,
                    fill_color,
                    4.5,
                );
            }
        }

        // Disabled checkboxes: opaque GrayText for label, border, and check icon (when checked).
        for name in ["cb_dis_checked", "cb_dis_unchecked"] {
            let region = harness.box_bounds(name);
            assert_no_opacity_fade_in(&scene, region, &format!("{palette_name}: {name}"));
            assert_glyphs_color(
                &scene,
                region,
                gray_text,
                &format!("{palette_name}: {name} label"),
            );
            let borders = scene.border_quads_in(region);
            assert!(
                !borders.is_empty()
                    && borders
                        .iter()
                        .all(|q| hsla_bytes(q.border_color) == gray_text),
                "{palette_name}: {name} disabled border must be GrayText: {borders:#?}"
            );
            if name == "cb_dis_checked" {
                assert_icons_color(
                    &scene,
                    region,
                    gray_text,
                    &format!("{palette_name}: {name} disabled check icon"),
                );
            }
        }

        // --- RadioGroup enabled & disabled ---
        let rg_box = harness.box_bounds("radio_group");
        assert_no_opacity_fade_in(&scene, rg_box, &format!("{palette_name}: radio_group"));
        for enabled_label in ["First", "Second"] {
            let g = scene.glyphs_named(enabled_label);
            assert!(
                !g.is_empty(),
                "{palette_name}: missing radio label {enabled_label}"
            );
            assert!(
                g.iter().all(|glyph| hsla_bytes(glyph.color) == window_text),
                "{palette_name}: enabled radio label {enabled_label} must be WindowText"
            );
        }
        // Selected first radio row: outer circle and inner dot must form a valid pair (never Hotlight on ButtonFace).
        let first_text = scene.text_bounds("First");
        let first_row = Bounds::new(
            point(rg_box.left(), first_text.center().y - px(12.)),
            size(rg_box.size.width, px(24.)),
        );
        let first_quads = scene.quads_in(first_row);
        let outer_circle = first_quads
            .iter()
            .find(|q| q.has_all_borders())
            .expect("selected radio outer circle");
        let outer_bg = outer_circle.solid_bg().unwrap_or(win_hsla);
        let inner_dot = first_quads
            .iter()
            .find(|q| {
                q.solid_bg().is_some()
                    && q.bounds.size.width < outer_circle.bounds.size.width
                    && q.bounds.size.height < outer_circle.bounds.size.height
            })
            .expect("selected radio inner dot");
        let dot_color = inner_dot.solid_bg().unwrap();
        let want_dot = expected_pair(hsla_bytes(outer_bg)).unwrap_or_else(|| {
            panic!(
                "{palette_name}: radio circle bg {:?} must be ButtonFace, Highlight, or Window",
                hsla_bytes(outer_bg)
            )
        });
        assert_eq!(
            hsla_bytes(dot_color),
            want_dot,
            "{palette_name}: selected radio dot must pair with outer bg {:?} (not Hotlight)",
            hsla_bytes(outer_bg)
        );
        check_contrast_if_audited(
            &format!("{palette_name}: radio dot/outer"),
            roles,
            dot_color,
            outer_bg,
            3.0,
        );

        // Disabled option "Third" inside enabled group and whole disabled group: opaque GrayText.
        let third_glyphs = scene.glyphs_named("Third");
        assert!(!third_glyphs.is_empty());
        assert!(
            third_glyphs
                .iter()
                .all(|glyph| hsla_bytes(glyph.color) == gray_text),
            "{palette_name}: disabled radio option label must be opaque GrayText"
        );
        let rg_dis_box = harness.box_bounds("radio_disabled");
        assert_no_opacity_fade_in(
            &scene,
            rg_dis_box,
            &format!("{palette_name}: radio_disabled"),
        );
        let only_glyphs = scene.glyphs_named("Only");
        assert!(!only_glyphs.is_empty());
        assert!(
            only_glyphs
                .iter()
                .all(|glyph| hsla_bytes(glyph.color) == gray_text),
            "{palette_name}: disabled radio group option label must be opaque GrayText"
        );
        let dis_borders = scene.border_quads_in(rg_dis_box);
        assert!(
            !dis_borders.is_empty()
                && dis_borders
                    .iter()
                    .all(|q| hsla_bytes(q.border_color) == gray_text),
            "{palette_name}: disabled radio border must be opaque GrayText: {dis_borders:#?}"
        );
        assert!(
            scene
                .fills_in(rg_dis_box)
                .iter()
                .any(|&bg| hsla_bytes(bg) == gray_text),
            "{palette_name}: disabled selected radio dot must be opaque GrayText"
        );

        // Keyboard focus on Switch shows two-stroke focus visual.
        let anchor = before_focus.borrow().clone().unwrap();
        harness.focus_via_keyboard(&anchor);
        harness.update_window(|window, cx| window.focus_next(cx));
        let focused = harness.draw();
        assert_two_stroke_focus_ring(
            &focused,
            harness.box_bounds("sw_off"),
            roles,
            &format!("{palette_name}: keyboard-focused Switch"),
        );
    }
}

#[test]
fn menu_items_pair_highlight_text_keep_hover_pressed_disabled_and_raised_outline_without_shadow() {
    for (palette_name, roles) in all_palettes() {
        let mut harness = SceneHarness::open_forced(roles, size(px(640.), px(480.)), |_, _, _| {
            div().size_full().into_any_element()
        });

        // Open a real Menu with icon item, checked item, submenu item, and disabled item.
        harness.update_window(|window, cx| {
            Menu::new("fc-menu")
                .entry("Open File", |_, _| {})
                .icon(IconName::Info)
                .check("Word Wrap", true, |_, _| {})
                .submenu("Export", |sub| sub.entry("PDF", |_, _| {}))
                .entry("Locked Action", |_, _| {})
                .icon(IconName::Close)
                .disabled(true)
                .open(window, cx, point(px(40.), px(40.)));
        });
        let resting = harness.draw();
        let window_text = role_bytes(roles, RoleSlot::WindowText);
        let highlight = role_bytes(roles, RoleSlot::Highlight);
        let highlight_text = role_bytes(roles, RoleSlot::HighlightText);
        let gray_text = role_bytes(roles, RoleSlot::GrayText);
        let window_bg = role_bytes(roles, RoleSlot::Window);

        let find_menu_quad = |scene: &SceneSnapshot, min_height: Pixels| {
            scene
                .quads
                .iter()
                .find(|q| {
                    q.bounds.left() >= px(30.)
                        && q.bounds.top() >= px(30.)
                        && q.bounds.size.width >= px(120.)
                        && q.bounds.size.height >= min_height
                        && q.solid_bg().is_some_and(|bg| hsla_bytes(bg) == window_bg)
                })
                .unwrap_or_else(|| {
                    panic!(
                        "{palette_name}: expected Menu raised surface quad with Window bg in {:#?}",
                        scene.quads
                    )
                })
                .clone()
        };
        let row_bounds = |menu_bounds: Bounds<Pixels>, index: usize, count: usize| {
            let row_h = menu_bounds.size.height / count as f32;
            Bounds::new(
                point(menu_bounds.left(), menu_bounds.top() + row_h * index as f32),
                size(menu_bounds.size.width, row_h),
            )
        };

        // Locate the menu surface quad around (40, 40).
        let menu_quad = find_menu_quad(&resting, px(80.));
        assert_raised_surface_forced(
            &resting,
            menu_quad.bounds,
            roles,
            &format!("{palette_name}: open Menu"),
        );

        // Row 0 ("Open File") is initially selected when the menu opens:
        // Highlight bg, HighlightText label & leading icon, and its 4-sided selection outline.
        let open_band = row_bounds(menu_quad.bounds, 0, 4);
        assert!(
            open_band.contains(&resting.text_bounds("Open File").center()),
            "{palette_name}: expected Open File glyphs inside row 0 bounds {open_band:?}"
        );
        let selected_bg = assert_has_fill(
            &resting,
            open_band,
            highlight,
            &format!("{palette_name}: initially selected menu item bg"),
        );
        let selected_fg = assert_glyphs_color(
            &resting,
            open_band,
            highlight_text,
            &format!("{palette_name}: initially selected menu item label"),
        );
        assert_icons_color(
            &resting,
            open_band,
            highlight_text,
            &format!("{palette_name}: initially selected menu item icon"),
        );
        let selected_row_borders: Vec<_> = resting
            .border_quads_in(open_band)
            .into_iter()
            .filter(|q| q.bounds.size.height < menu_quad.bounds.size.height - px(4.))
            .collect();
        assert!(
            selected_row_borders
                .iter()
                .any(|q| q.has_all_borders() && hsla_bytes(q.border_color) == highlight_text),
            "{palette_name}: initially selected menu item must paint a 4-sided HighlightText selection outline, got {selected_row_borders:#?}"
        );
        check_contrast_if_audited(
            &format!("{palette_name}: menu selected label/Highlight"),
            roles,
            selected_fg,
            selected_bg,
            4.5,
        );

        // Resting, unselected "Word Wrap" row (row 1 of 4): WindowText label & icon on Window,
        // with no Highlight fill or selection outline.
        let rest_band = row_bounds(menu_quad.bounds, 1, 4);
        assert!(
            rest_band.contains(&resting.text_bounds("Word Wrap").center()),
            "{palette_name}: expected Word Wrap glyphs inside row 1 bounds {rest_band:?}"
        );
        let rest_fills = resting.fills_in(rest_band);
        assert!(
            rest_fills.iter().all(|&bg| hsla_bytes(bg) == window_bg),
            "{palette_name}: resting unselected menu item must sit on Window ({window_bg:?}) without Highlight fill, got {:?}",
            rest_fills
                .iter()
                .map(|&c| hsla_bytes(c))
                .collect::<Vec<_>>()
        );
        let rest_row_borders: Vec<_> = resting
            .border_quads_in(rest_band)
            .into_iter()
            .filter(|q| q.bounds.size.height < menu_quad.bounds.size.height - px(4.))
            .collect();
        assert!(
            rest_row_borders.is_empty(),
            "{palette_name}: resting unselected menu item must not paint a selection outline, got {rest_row_borders:#?}"
        );
        let rest_fg = assert_glyphs_color(
            &resting,
            rest_band,
            window_text,
            &format!("{palette_name}: resting menu item label"),
        );
        assert_icons_color(
            &resting,
            rest_band,
            window_text,
            &format!("{palette_name}: resting menu item icon"),
        );
        let menu_bg = menu_quad
            .solid_bg()
            .expect("menu surface quad has verified Window fill");
        check_contrast_if_audited(
            &format!("{palette_name}: menu resting label/Window"),
            roles,
            rest_fg,
            menu_bg,
            4.5,
        );

        // Disabled "Locked Action" row (row 3 of 4): opaque GrayText label & icon.
        let locked_band = row_bounds(menu_quad.bounds, 3, 4);
        assert!(
            locked_band.contains(&resting.text_bounds("Locked Action").center()),
            "{palette_name}: expected Locked Action glyphs inside row 3 bounds {locked_band:?}"
        );
        assert_no_opacity_fade_in(
            &resting,
            locked_band,
            &format!("{palette_name}: disabled menu row"),
        );
        assert_glyphs_color(
            &resting,
            locked_band,
            gray_text,
            &format!("{palette_name}: disabled menu item label"),
        );
        assert_icons_color(
            &resting,
            locked_band,
            gray_text,
            &format!("{palette_name}: disabled menu item icon"),
        );

        // Hover "Open File": Highlight bg, HighlightText label + icon, hover outline!
        let open_center = open_band.center();
        let hovered = harness.hover_point(open_center);
        let hover_bg = assert_has_fill(
            &hovered,
            open_band,
            highlight,
            &format!("{palette_name}: hovered menu item bg"),
        );
        let hover_fg = assert_glyphs_color(
            &hovered,
            open_band,
            highlight_text,
            &format!("{palette_name}: hovered menu item label"),
        );
        assert_icons_color(
            &hovered,
            open_band,
            highlight_text,
            &format!("{palette_name}: hovered menu item icon"),
        );
        let hover_row_borders: Vec<_> = hovered
            .border_quads_in(open_band)
            .into_iter()
            .filter(|q| q.bounds.size.height < menu_quad.bounds.size.height - px(4.))
            .collect();
        assert!(
            hover_row_borders.iter().any(|q| q.has_all_borders()),
            "{palette_name}: hovered menu item must paint a 4-sided hover outline, got {hover_row_borders:#?}"
        );
        check_contrast_if_audited(
            &format!("{palette_name}: menu hover label/Highlight"),
            roles,
            hover_fg,
            hover_bg,
            4.5,
        );

        // Press "Open File": Highlight bg, HighlightText label + icon, pressed edge distinct from hover!
        let hover_sigs = border_signatures(&hovered, open_band);
        let pressed = harness.mouse_down_at(open_center);
        assert_has_fill(
            &pressed,
            open_band,
            highlight,
            &format!("{palette_name}: pressed menu item bg"),
        );
        assert_glyphs_color(
            &pressed,
            open_band,
            highlight_text,
            &format!("{palette_name}: pressed menu item label"),
        );
        let pressed_sigs = border_signatures(&pressed, open_band);
        assert_ne!(
            pressed_sigs, hover_sigs,
            "{palette_name}: pressed menu item edge must differ from hover outline"
        );
        harness.mouse_up_at(open_center);

        // Hover checked item "Word Wrap": check indicator icon flips to HighlightText on Highlight!
        harness.update_window(|window, cx| {
            Menu::new("fc-menu-check")
                .check("Word Wrap", true, |_, _| {})
                .submenu("Export", |sub| sub.entry("PDF", |_, _| {}))
                .open(window, cx, point(px(40.), px(40.)));
        });
        let reopened = harness.draw();
        let reopened_menu_quad = find_menu_quad(&reopened, px(40.));
        let wrap_band = row_bounds(reopened_menu_quad.bounds, 0, 2);
        assert!(
            wrap_band.contains(&reopened.text_bounds("Word Wrap").center()),
            "{palette_name}: expected Word Wrap glyphs inside row 0 bounds {wrap_band:?}"
        );
        let wrap_center = wrap_band.center();
        let wrap_hovered = harness.hover_point(wrap_center);
        assert_has_fill(
            &wrap_hovered,
            wrap_band,
            highlight,
            &format!("{palette_name}: hovered checked menu item bg"),
        );
        assert_icons_color(
            &wrap_hovered,
            wrap_band,
            highlight_text,
            &format!("{palette_name}: hovered checked menu item check icon"),
        );
    }
}

#[test]
fn list_items_and_tree_view_rows_keep_pairs_selection_shape_and_two_stroke_focus() {
    for (palette_name, roles) in all_palettes() {
        let rest_focus: Slot<FocusHandle> = Rc::default();
        let sel_focus: Slot<FocusHandle> = Rc::default();
        let tree_slot: Slot<Entity<TestTree>> = Rc::default();
        let rf = rest_focus.clone();
        let sf = sel_focus.clone();
        let ts = tree_slot.clone();

        let mut harness =
            SceneHarness::open_forced(roles, size(px(800.), px(520.)), move |bounds, _, cx| {
                let f_rest = rf
                    .borrow_mut()
                    .get_or_insert_with(|| cx.focus_handle())
                    .clone();
                let f_sel = sf
                    .borrow_mut()
                    .get_or_insert_with(|| cx.focus_handle())
                    .clone();
                let tree = ts
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            let root = TreeNode {
                                id: 1,
                                label: "Root Branch".into(),
                                data: (),
                                children: TreeChildren::Loaded(vec![
                                    TreeNode {
                                        id: 2,
                                        label: "Child Alpha".into(),
                                        data: (),
                                        children: TreeChildren::Leaf,
                                    },
                                    TreeNode {
                                        id: 3,
                                        label: "Child Beta".into(),
                                        data: (),
                                        children: TreeChildren::Leaf,
                                    },
                                ]),
                            };
                            let mut tv = TreeView::new("fc-tree", vec![root], cx)
                                .unwrap()
                                .with_selection_mode(TreeSelectionMode::Single);
                            tv.expand(&1, cx);
                            tv
                        })
                    })
                    .clone();

                h_flex()
                    .size_full()
                    .gap_6()
                    .items_start()
                    .child(
                        div().w(px(280.)).child(
                            List::new()
                                .id("fc-list")
                                .child(probe_box(
                                    bounds,
                                    "list_resting",
                                    ListItem::new("fc-lr")
                                        .track_focus(&f_rest)
                                        .start_slot(Icon::new(IconName::Info))
                                        .on_click(|_, _| {})
                                        .child(Label::new("Alpha row")),
                                ))
                                .child(probe_box(
                                    bounds,
                                    "list_selected",
                                    ListItem::new("fc-ls")
                                        .toggle_state(true)
                                        .track_focus(&f_sel)
                                        .start_slot(Icon::new(IconName::Plus))
                                        .on_click(|_, _| {})
                                        .child(Label::new("Bravo row")),
                                ))
                                .child(probe_box(
                                    bounds,
                                    "list_disabled",
                                    ListItem::new("fc-ld")
                                        .disabled(true)
                                        .start_slot(Icon::new(IconName::Close))
                                        .child(Label::new("Gamma row")),
                                )),
                        ),
                    )
                    .child(probe_box(
                        bounds,
                        "tree",
                        div().w(px(280.)).h(px(200.)).child(tree),
                    ))
                    .into_any_element()
            });

        let window_text = role_bytes(roles, RoleSlot::WindowText);
        let highlight = role_bytes(roles, RoleSlot::Highlight);
        let highlight_text = role_bytes(roles, RoleSlot::HighlightText);
        let gray_text = role_bytes(roles, RoleSlot::GrayText);

        let resting = harness.draw();
        let rest_box = harness.box_bounds("list_resting");
        let sel_box = harness.box_bounds("list_selected");
        let dis_box = harness.box_bounds("list_disabled");

        // Resting ListItem: WindowText label & icon.
        assert_glyphs_color(
            &resting,
            rest_box,
            window_text,
            &format!("{palette_name}: resting ListItem label"),
        );
        assert_icons_color(
            &resting,
            rest_box,
            window_text,
            &format!("{palette_name}: resting ListItem icon"),
        );

        // Hovered resting ListItem: keeps Window surface (never Highlight fill),
        // WindowText label & icon, and a 4-sided hover outline!
        let window_bg = role_bytes(roles, RoleSlot::Window);
        let hovered = harness.hover_box("list_resting");
        let hover_fills = hovered.fills_in(rest_box);
        assert!(
            !hover_fills.iter().any(|&bg| hsla_bytes(bg) == highlight),
            "{palette_name}: hovered unselected ListItem must not paint Highlight fill, got {:?}",
            hover_fills
                .iter()
                .map(|&bg| hsla_bytes(bg))
                .collect::<Vec<_>>()
        );
        let hover_bg = assert_has_fill(
            &hovered,
            rest_box,
            window_bg,
            &format!("{palette_name}: hovered unselected ListItem bg"),
        );
        let hover_fg = assert_glyphs_color(
            &hovered,
            rest_box,
            window_text,
            &format!("{palette_name}: hovered unselected ListItem label"),
        );
        assert_icons_color(
            &hovered,
            rest_box,
            window_text,
            &format!("{palette_name}: hovered unselected ListItem icon"),
        );
        assert!(
            hovered
                .border_quads_in(rest_box)
                .iter()
                .any(|q| q.has_all_borders() && hsla_bytes(q.border_color) == window_text),
            "{palette_name}: hovered unselected ListItem must paint a 4-sided WindowText hover outline, got {:?}",
            hovered.border_quads_in(rest_box)
        );
        check_contrast_if_audited(
            &format!("{palette_name}: ListItem hover label/Window"),
            roles,
            hover_fg,
            hover_bg,
            4.5,
        );

        // Selected ListItem: Highlight bg, HighlightText label & icon, PLUS selection check or rail!
        assert_has_fill(
            &resting,
            sel_box,
            highlight,
            &format!("{palette_name}: selected ListItem bg"),
        );
        assert_glyphs_color(
            &resting,
            sel_box,
            highlight_text,
            &format!("{palette_name}: selected ListItem label"),
        );
        assert_icons_color(
            &resting,
            sel_box,
            highlight_text,
            &format!("{palette_name}: selected ListItem icon"),
        );
        assert!(
            has_selection_shape(&resting, sel_box, &resting, rest_box, &hovered, rest_box),
            "{palette_name}: selected ListItem must paint a selection check or rail distinct from resting and hovered"
        );

        // Disabled ListItem: opaque GrayText label & icon.
        assert_no_opacity_fade_in(
            &resting,
            dis_box,
            &format!("{palette_name}: disabled ListItem"),
        );
        assert_glyphs_color(
            &resting,
            dis_box,
            gray_text,
            &format!("{palette_name}: disabled ListItem label"),
        );
        assert_icons_color(
            &resting,
            dis_box,
            gray_text,
            &format!("{palette_name}: disabled ListItem icon"),
        );

        // Two-stroke focus visual on resting AND selected ListItems alike!
        harness.leave_hover();
        let f_rest = rest_focus.borrow().clone().unwrap();
        let focused_rest = harness.focus_via_keyboard(&f_rest);
        assert_two_stroke_focus_ring(
            &focused_rest,
            rest_box,
            roles,
            &format!("{palette_name}: keyboard-focused resting ListItem"),
        );
        let f_sel = sel_focus.borrow().clone().unwrap();
        let focused_sel = harness.focus_via_keyboard(&f_sel);
        assert_two_stroke_focus_ring(
            &focused_sel,
            sel_box,
            roles,
            &format!("{palette_name}: keyboard-focused selected ListItem"),
        );

        // --- TreeView ---
        let tree_box = harness.box_bounds("tree");
        let tree_row_band = |scene: &SceneSnapshot, label: &str| {
            let text_center = scene.text_bounds(label).center();
            scene
                .quads
                .iter()
                .filter(|q| {
                    q.bounds.contains(&text_center)
                        && q.bounds.left() >= tree_box.left() - px(1.)
                        && q.bounds.right() <= tree_box.right() + px(1.)
                        && q.bounds.size.width >= tree_box.size.width - px(4.)
                        && q.bounds.size.height < tree_box.size.height - px(4.)
                })
                .min_by(|a, b| {
                    a.bounds
                        .size
                        .height
                        .as_f32()
                        .total_cmp(&b.bounds.size.height.as_f32())
                })
                .unwrap_or_else(|| {
                    panic!(
                        "{palette_name}: expected painted TreeView row quad for {label:?} inside {tree_box:?}"
                    )
                })
                .bounds
        };
        // Click "Child Alpha" to select it.
        let alpha_pt = tree_row_band(&resting, "Child Alpha").center();
        harness.mouse_down_at(alpha_pt);
        let after_select = harness.mouse_up_at(alpha_pt);
        let alpha_band = tree_row_band(&after_select, "Child Alpha");
        let beta_band = tree_row_band(&after_select, "Child Beta");
        let root_band = tree_row_band(&after_select, "Root Branch");

        // Selected TreeView row: Highlight bg, HighlightText label, selection check or rail!
        assert_has_fill(
            &after_select,
            alpha_band,
            highlight,
            &format!("{palette_name}: TreeView selected row bg"),
        );
        assert_glyphs_color(
            &after_select,
            alpha_band,
            highlight_text,
            &format!("{palette_name}: TreeView selected row label"),
        );
        // Hover unselected "Child Beta": keeps Window surface (never Highlight fill),
        // WindowText label, and a 4-sided WindowText hover outline!
        let beta_pt = beta_band.center();
        let tree_hovered = harness.hover_point(beta_pt);
        let tree_hover_fills = tree_hovered.fills_in(beta_band);
        assert!(
            !tree_hover_fills
                .iter()
                .any(|&bg| hsla_bytes(bg) == highlight),
            "{palette_name}: hovered unselected TreeView row must not paint Highlight fill, got {:?}",
            tree_hover_fills
                .iter()
                .map(|&bg| hsla_bytes(bg))
                .collect::<Vec<_>>()
        );
        let tree_hover_bg = assert_has_fill(
            &tree_hovered,
            beta_band,
            window_bg,
            &format!("{palette_name}: TreeView hovered unselected row bg"),
        );
        let tree_hover_fg = assert_glyphs_color(
            &tree_hovered,
            beta_band,
            window_text,
            &format!("{palette_name}: TreeView hovered unselected row label"),
        );
        assert!(
            tree_hovered
                .border_quads_in(beta_band)
                .iter()
                .any(|q| q.has_all_borders() && hsla_bytes(q.border_color) == window_text),
            "{palette_name}: TreeView hovered unselected row must paint a 4-sided WindowText hover outline, got {:?}",
            tree_hovered.border_quads_in(beta_band)
        );
        check_contrast_if_audited(
            &format!("{palette_name}: TreeView hover label/Window"),
            roles,
            tree_hover_fg,
            tree_hover_bg,
            4.5,
        );
        assert!(
            has_selection_shape(
                &after_select,
                alpha_band,
                &after_select,
                beta_band,
                &tree_hovered,
                beta_band,
            ),
            "{palette_name}: TreeView selected row must keep a check or rail shape"
        );

        // Two-stroke focus on TreeView selected row AND resting row alike!
        harness.leave_hover();
        let tree_focus = harness.update_window(|_, cx| {
            tree_slot
                .borrow()
                .as_ref()
                .unwrap()
                .read(cx)
                .focus_handle(cx)
        });
        // Active row is selected "Child Alpha" -> keyboard focus shows two strokes.
        let tree_focused_sel = harness.focus_via_keyboard(&tree_focus);
        assert_two_stroke_focus_ring(
            &tree_focused_sel,
            alpha_band,
            roles,
            &format!("{palette_name}: TreeView keyboard-focused selected row"),
        );
        // Move active focus to resting "Root Branch" via set_active -> keyboard focus shows two strokes.
        harness.update_window(|_, cx| {
            tree_slot
                .borrow()
                .as_ref()
                .unwrap()
                .update(cx, |tv, cx| tv.set_active(&1, Reveal::Nearest, cx));
        });
        let tree_focused_rest = harness.focus_via_keyboard(&tree_focus);
        assert_two_stroke_focus_ring(
            &tree_focused_rest,
            root_band,
            roles,
            &format!("{palette_name}: TreeView keyboard-focused resting row"),
        );
    }
}

#[test]
fn tabs_pair_selected_label_with_highlight_and_keep_active_marker_and_two_stroke_focus() {
    for (palette_name, roles) in all_palettes() {
        let before_focus: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
        let bf = before_focus.clone();

        let mut harness =
            SceneHarness::open_forced(roles, size(px(640.), px(240.)), move |bounds, _, cx| {
                let anchor = bf
                    .borrow_mut()
                    .get_or_insert_with(|| cx.focus_handle().tab_index(0).tab_stop(true))
                    .clone();
                v_flex()
                    .size_full()
                    .gap_4()
                    .child(
                        div()
                            .id("fc-tab-anchor")
                            .track_focus(&anchor)
                            .w(px(8.))
                            .h(px(8.)),
                    )
                    .child(probe_box(
                        bounds,
                        "tab_bar",
                        div().w(px(460.)).child(TabBar::new("fc-tabs").tabs(vec![
                                Tab::new("fc-t1", "Alpha")
                                    .icon(IconName::Info)
                                    .on_click(|_, _| {}),
                                Tab::new("fc-t2", "Bravo")
                                    .icon(IconName::Check)
                                    .selected(true)
                                    .on_click(|_, _| {})
                                    .on_close(|_, _| {}),
                                Tab::new("fc-t3", "Charlie").on_click(|_, _| {}),
                            ])),
                    ))
                    .into_any_element()
            });

        let scene = harness.draw();
        let bar_box = harness.box_bounds("tab_bar");
        let window_text = role_bytes(roles, RoleSlot::WindowText);
        let highlight = role_bytes(roles, RoleSlot::Highlight);
        let highlight_text = role_bytes(roles, RoleSlot::HighlightText);

        let tab_region = |label: &str| {
            let text_rect = scene.text_bounds(label);
            scene
                .quads_in(bar_box)
                .into_iter()
                .filter(|q| {
                    q.bounds.contains(&text_rect.center())
                        && q.bounds.size.width < bar_box.size.width - px(20.)
                        && q.bounds.size.height >= px(20.)
                })
                .min_by(|a, b| {
                    a.bounds
                        .size
                        .width
                        .partial_cmp(&b.bounds.size.width)
                        .unwrap()
                })
                .map(|q| q.bounds)
                .unwrap_or_else(|| {
                    Bounds::new(
                        point(text_rect.left() - px(32.), bar_box.top()),
                        size(text_rect.size.width + px(72.), bar_box.size.height),
                    )
                })
        };
        let alpha_box = tab_region("Alpha");
        let bravo_box = tab_region("Bravo");

        // Inactive tab "Alpha": WindowText label & icon.
        let alpha_glyphs = scene.glyphs_named("Alpha");
        assert!(!alpha_glyphs.is_empty());
        assert!(
            alpha_glyphs
                .iter()
                .all(|g| hsla_bytes(g.color) == window_text),
            "{palette_name}: inactive tab label must be WindowText"
        );
        assert_icons_color(
            &scene,
            alpha_box,
            window_text,
            &format!("{palette_name}: inactive tab icon"),
        );

        // Selected (active) tab "Bravo": Highlight bg, HighlightText label & icon, PLUS active-tab marker!
        let bravo_bg = assert_has_fill(
            &scene,
            bravo_box,
            highlight,
            &format!("{palette_name}: selected tab bg"),
        );
        let bravo_glyphs = scene.glyphs_named("Bravo");
        assert!(!bravo_glyphs.is_empty());
        for glyph in &bravo_glyphs {
            assert_eq!(
                hsla_bytes(glyph.color),
                highlight_text,
                "{palette_name}: selected tab label must be HighlightText"
            );
        }
        assert_icons_color(
            &scene,
            bravo_box,
            highlight_text,
            &format!("{palette_name}: selected tab icon"),
        );
        check_contrast_if_audited(
            &format!("{palette_name}: selected tab label/Highlight"),
            roles,
            bravo_glyphs[0].color,
            bravo_bg,
            4.5,
        );
        assert!(
            has_active_tab_marker(&scene, bravo_box, alpha_box),
            "{palette_name}: active tab must paint a distinct active-tab marker shape"
        );

        // Keyboard focus on the active tab shows two-stroke focus visual.
        let anchor = before_focus.borrow().clone().unwrap();
        harness.focus_via_keyboard(&anchor);
        harness.update_window(|window, cx| window.focus_next(cx));
        let focused = harness.draw();
        assert_two_stroke_focus_ring(
            &focused,
            bravo_box,
            roles,
            &format!("{palette_name}: keyboard-focused active Tab"),
        );
    }
}

#[test]
fn text_input_selection_ime_caret_focus_and_disabled_follow_forced_colors() {
    for (palette_name, roles) in all_palettes() {
        let input_sel: Rc<RefCell<Option<Entity<TextInput>>>> = Rc::default();
        let input_ime: Rc<RefCell<Option<Entity<TextInput>>>> = Rc::default();
        let input_caret: Rc<RefCell<Option<Entity<TextInput>>>> = Rc::default();
        let field_enabled: Rc<RefCell<Option<Entity<TextField>>>> = Rc::default();
        let field_disabled: Rc<RefCell<Option<Entity<TextField>>>> = Rc::default();

        let isel = input_sel.clone();
        let iime = input_ime.clone();
        let icaret = input_caret.clone();
        let fen = field_enabled.clone();
        let fdis = field_disabled.clone();

        let mut harness = SceneHarness::open_forced(
            roles,
            size(px(760.), px(520.)),
            move |bounds, window, cx| {
                let sel_entity = isel
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            let mut input = TextInput::new(window, cx);
                            input.set_text("hello world", cx);
                            input
                        })
                    })
                    .clone();
                let ime_entity = iime
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            let mut input = TextInput::new(window, cx);
                            input.set_text("hi ", cx);
                            input
                        })
                    })
                    .clone();
                let caret_entity = icaret
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            let mut input = TextInput::new(window, cx);
                            input.set_text("caret", cx);
                            input
                        })
                    })
                    .clone();
                let enabled_field = fen
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            let mut f = TextField::new(window, cx).label("Name");
                            f.set_text("Ada", cx);
                            f
                        })
                    })
                    .clone();
                let disabled_field = fdis
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            let mut f = TextField::new(window, cx).label("Locked").disabled(true);
                            f.set_text("Readonly", cx);
                            f
                        })
                    })
                    .clone();

                v_flex()
                    .size_full()
                    .gap_4()
                    .items_start()
                    .child(probe_box(
                        bounds,
                        "sel_input",
                        div().w(px(260.)).child(sel_entity),
                    ))
                    .child(probe_box(
                        bounds,
                        "ime_input",
                        div().w(px(260.)).child(ime_entity),
                    ))
                    .child(probe_box(
                        bounds,
                        "caret_input",
                        div().w(px(260.)).child(caret_entity),
                    ))
                    .child(probe_box(
                        bounds,
                        "enabled_field",
                        div().w(px(260.)).child(enabled_field),
                    ))
                    .child(probe_box(
                        bounds,
                        "disabled_field",
                        div().w(px(260.)).child(disabled_field),
                    ))
                    .into_any_element()
            },
        );

        let window_text = role_bytes(roles, RoleSlot::WindowText);
        let highlight = role_bytes(roles, RoleSlot::Highlight);
        let highlight_text = role_bytes(roles, RoleSlot::HighlightText);
        let gray_text = role_bytes(roles, RoleSlot::GrayText);
        let win_hsla = Hsla::from(role_rgba(roles, RoleSlot::Window));

        // GPUI delivers the harness's window activation on the foreground executor.
        harness.cx.run_until_parked();

        // 1. Select "world" (UTF-16 range 6..11) in `sel_input`.
        harness.update_window(|window, cx| {
            let entity = input_sel.borrow().as_ref().unwrap().clone();
            entity.update(cx, |input, cx| {
                input.replace_text_in_range(Some(6..11), "world", window, cx);
            });
            let focus = entity.read(cx).focus_handle(cx);
            focus.focus(window, cx);
        });
        harness.dispatch_key("shift-left");
        harness.dispatch_key("shift-left");
        harness.dispatch_key("shift-left");
        harness.dispatch_key("shift-left");
        harness.dispatch_key("shift-left");

        // 2. Mark IME composition "nihao" in `ime_input`.
        harness.update_window(|window, cx| {
            let entity = input_ime.borrow().as_ref().unwrap().clone();
            entity.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, "nihao", None, window, cx);
            });
        });

        // 3. Focus `caret_input` via keyboard (empty selection -> caret + two-stroke focus ring!).
        let caret_focus = harness.update_window(|_, cx| {
            input_caret
                .borrow()
                .as_ref()
                .unwrap()
                .read(cx)
                .focus_handle(cx)
        });
        let scene = harness.focus_via_keyboard(&caret_focus);

        // Verify selection in `sel_input`: Highlight rect + HighlightText glyphs inside, WindowText outside!
        let sel_box = harness.box_bounds("sel_input");
        let sel_rect = scene
            .quads_in(sel_box)
            .into_iter()
            .find(|q| {
                q.solid_bg().is_some_and(|bg| hsla_bytes(bg) == highlight)
                    && q.bounds.size.width > px(4.)
            })
            .unwrap_or_else(|| {
                panic!(
                    "{palette_name}: TextInput selection must paint an opaque Highlight quad in {:?}",
                    scene.quads_in(sel_box)
                )
            });
        let sel_bg = sel_rect.solid_bg().unwrap();
        let sel_glyphs = scene.glyphs_in(sel_box);
        let inside_sel: Vec<_> = sel_glyphs
            .iter()
            .filter(|g| {
                g.bounds.center().x >= sel_rect.bounds.left()
                    && g.bounds.center().x <= sel_rect.bounds.right()
            })
            .collect();
        let outside_sel: Vec<_> = sel_glyphs
            .iter()
            .filter(|g| g.bounds.right() <= sel_rect.bounds.left() + px(1.))
            .collect();
        assert!(
            !inside_sel.is_empty() && !outside_sel.is_empty(),
            "{palette_name}: expected glyphs both inside ({}) and outside ({}) selection rect {:?}",
            inside_sel.len(),
            outside_sel.len(),
            sel_rect.bounds
        );
        for glyph in &inside_sel {
            assert_eq!(
                hsla_bytes(glyph.color),
                highlight_text,
                "{palette_name}: selected text glyph must paint HighlightText"
            );
        }
        for glyph in &outside_sel {
            assert_eq!(
                hsla_bytes(glyph.color),
                window_text,
                "{palette_name}: unselected text glyph must paint WindowText"
            );
        }
        check_contrast_if_audited(
            &format!("{palette_name}: TextInput selected text/Highlight"),
            roles,
            inside_sel[0].color,
            sel_bg,
            4.5,
        );
        check_contrast_if_audited(
            &format!("{palette_name}: TextInput unselected text/Window"),
            roles,
            outside_sel[0].color,
            win_hsla,
            4.5,
        );

        // Verify IME marked text underline in `ime_input`: visible non-wavy underline in WindowText!
        let ime_box = harness.box_bounds("ime_input");
        let ime_underlines: Vec<_> = scene
            .underlines_in(ime_box)
            .into_iter()
            .filter(|u| !u.wavy && u.thickness > 0.0 && u.bounds.size.width > px(0.))
            .collect();
        assert!(
            !ime_underlines.is_empty(),
            "{palette_name}: IME marked text must paint a visible straight underline in {ime_box:?}"
        );
        assert!(
            ime_underlines
                .iter()
                .all(|u| hsla_bytes(u.color) == window_text),
            "{palette_name}: IME marked text underline must be opaque WindowText, got {ime_underlines:#?}"
        );
        check_contrast_if_audited(
            &format!("{palette_name}: TextInput IME underline/Window"),
            roles,
            ime_underlines[0].color,
            win_hsla,
            3.0,
        );

        // Verify caret in `caret_input`: narrow 2px quad in WindowText + two-stroke focus ring!
        let caret_box = harness.box_bounds("caret_input");
        let caret_quad = scene
            .quads_in(caret_box)
            .into_iter()
            .find(|q| {
                q.solid_bg().is_some_and(|bg| hsla_bytes(bg) == window_text)
                    && q.bounds.size.width >= px(1.)
                    && q.bounds.size.width <= px(4.)
                    && q.bounds.size.height >= px(8.)
            })
            .unwrap_or_else(|| {
                panic!(
                    "{palette_name}: focused TextInput must paint an opaque WindowText caret in {:?}",
                    scene.quads_in(caret_box)
                )
            });
        check_contrast_if_audited(
            &format!("{palette_name}: TextInput caret/Window"),
            roles,
            caret_quad.solid_bg().unwrap(),
            win_hsla,
            3.0,
        );
        assert_two_stroke_focus_ring(
            &scene,
            caret_box,
            roles,
            &format!("{palette_name}: keyboard-focused TextInput"),
        );

        // Verify TextField resting border (WindowText >= 3.0) and disabled TextField (GrayText text + border, no fade).
        let enabled_field_box = harness.box_bounds("enabled_field");
        let field_borders = scene.border_quads_in(enabled_field_box);
        assert!(
            field_borders
                .iter()
                .any(|q| q.has_all_borders() && hsla_bytes(q.border_color) == window_text),
            "{palette_name}: resting TextField must paint a WindowText border"
        );
        check_contrast_if_audited(
            &format!("{palette_name}: TextField border/Window"),
            roles,
            field_borders[0].border_color,
            win_hsla,
            3.0,
        );

        let enabled_field_focus = harness.update_window(|_, cx| {
            field_enabled
                .borrow()
                .as_ref()
                .unwrap()
                .read(cx)
                .focus_handle(cx)
        });
        let field_focused_scene = harness.focus_via_keyboard(&enabled_field_focus);
        let field_box = field_focused_scene
            .border_quads_in(enabled_field_box)
            .into_iter()
            .find(|q| q.has_all_borders())
            .expect("focused TextField box")
            .bounds;
        assert_two_stroke_focus_ring(
            &field_focused_scene,
            field_box,
            roles,
            &format!("{palette_name}: keyboard-focused TextField"),
        );

        let disabled_field_box = harness.box_bounds("disabled_field");
        assert_no_opacity_fade_in(
            &scene,
            disabled_field_box,
            &format!("{palette_name}: disabled TextField"),
        );
        let readonly_glyphs = scene.glyphs_named("Readonly");
        assert!(!readonly_glyphs.is_empty());
        assert!(
            readonly_glyphs
                .iter()
                .all(|g| hsla_bytes(g.color) == gray_text),
            "{palette_name}: disabled TextField value text must be opaque GrayText, got {:?}",
            readonly_glyphs
                .iter()
                .map(|g| hsla_bytes(g.color))
                .collect::<Vec<_>>()
        );
        let dis_field_borders = scene.border_quads_in(disabled_field_box);
        assert!(
            !dis_field_borders.is_empty()
                && dis_field_borders
                    .iter()
                    .all(|q| hsla_bytes(q.border_color) == gray_text),
            "{palette_name}: disabled TextField border must be opaque GrayText, got {dis_field_borders:#?}"
        );
    }
}

#[test]
fn raised_surfaces_replace_shadows_with_window_text_outlines_only_under_forced_colors() {
    for (palette_name, roles) in all_palettes() {
        let toast_slot: Rc<RefCell<Option<Entity<ToastLayer>>>> = Rc::default();
        let tooltip_slot: Rc<RefCell<Option<gpui::AnyView>>> = Rc::default();
        let ts = toast_slot.clone();
        let tts = tooltip_slot.clone();

        let mut harness = SceneHarness::open_forced(
            roles,
            size(px(900.), px(560.)),
            move |bounds, window, cx| {
                let toast = ts
                    .borrow_mut()
                    .get_or_insert_with(|| cx.new(|_| ToastLayer::new()))
                    .clone();
                let tooltip = tts
                    .borrow_mut()
                    .get_or_insert_with(|| Tooltip::text("Forced tooltip")(window, cx))
                    .clone();

                v_flex()
                    .size_full()
                    .gap_4()
                    .items_start()
                    .child(
                        h_flex()
                            .gap_4()
                            .items_start()
                            .child(probe_box(
                                bounds,
                                "raised",
                                raised_frame(
                                    div().w(px(120.)).h(px(50.)).child(Label::new("Frame")),
                                    cx,
                                ),
                            ))
                            .child(probe_box(
                                bounds,
                                "modal_surface",
                                ModalSurface::new()
                                    .id("fc-ms")
                                    .w(px(140.))
                                    .h(px(60.))
                                    .child(Label::new("Modal surface")),
                            ))
                            .child(probe_box(
                                bounds,
                                "modal",
                                Modal::new("fc-modal")
                                    .width(gpui::rems(12.))
                                    .header(ModalHeader::new().headline("Confirm")),
                            ))
                            .child(probe_box(bounds, "tooltip", tooltip))
                            .child(probe_box(
                                bounds,
                                "popover_trigger",
                                Popover::new(
                                    "fc-popover",
                                    Button::new("fc-pop-trigger", "Open pop"),
                                    |_, cx| cx.new(|cx| PopoverView(cx.focus_handle())),
                                ),
                            )),
                    )
                    .child(toast)
                    .into_any_element()
            },
        );

        harness.update_window(|_, cx| {
            let toast = toast_slot.borrow().as_ref().unwrap().clone();
            toast.update(cx, |layer, cx| {
                layer.show_toast(Toast::new(ToastKind::Info, "Toast note"), cx);
            });
        });
        let scene = harness.draw();

        for name in ["raised", "modal_surface", "modal"] {
            assert_raised_surface_forced(
                &scene,
                harness.box_bounds(name),
                roles,
                &format!("{palette_name}: {name}"),
            );
        }

        // Tooltip wraps its raised frame in Zed's cursor-clearance padding
        // (`pl_2`, `pt_2p5`), so measure the inner tooltip frame separately
        // from the outer positioning container while ensuring neither casts a
        // shadow under forced colors.
        let tooltip_container = harness.box_bounds("tooltip");
        let tooltip_shadows = scene.shadows_for(tooltip_container);
        assert!(
            tooltip_shadows.is_empty(),
            "{palette_name}: tooltip positioning container must paint no shadow under forced colors, got {tooltip_shadows:#?}"
        );
        let tooltip_text = scene.text_bounds("Forced tooltip");
        let tooltip_frame = scene
            .quads
            .iter()
            .filter(|q| {
                q.bounds.contains(&tooltip_text.center())
                    && q.bounds.left() >= tooltip_container.left()
                    && q.bounds.right() <= tooltip_container.right()
                    && q.bounds.top() >= tooltip_container.top()
                    && q.bounds.bottom() <= tooltip_container.bottom()
            })
            .max_by(|a, b| {
                let area_a = a.bounds.size.width.as_f32() * a.bounds.size.height.as_f32();
                let area_b = b.bounds.size.width.as_f32() * b.bounds.size.height.as_f32();
                area_a.total_cmp(&area_b)
            })
            .unwrap_or_else(|| {
                panic!(
                    "{palette_name}: expected painted tooltip frame inside {tooltip_container:?}"
                )
            })
            .bounds;
        assert_raised_surface_forced(
            &scene,
            tooltip_frame,
            roles,
            &format!("{palette_name}: tooltip"),
        );

        // Toast raised surface: outlined, no shadow.
        let toast_text = scene.text_bounds("Toast note");
        let toast_quad = scene
            .quads
            .iter()
            .find(|q| {
                q.bounds.contains(&toast_text.center())
                    && q.bounds.size.width < px(400.)
                    && q.solid_bg()
                        .is_some_and(|bg| hsla_bytes(bg) == role_bytes(roles, RoleSlot::Window))
            })
            .expect("Toast raised surface quad")
            .clone();
        assert_raised_surface_forced(
            &scene,
            toast_quad.bounds,
            roles,
            &format!("{palette_name}: Toast"),
        );

        // Open Popover: outlined, no shadow.
        let with_popover = harness.click_box("popover_trigger");
        let pop_text = with_popover.text_bounds("Popover content");
        let pop_quad = with_popover
            .quads
            .iter()
            .find(|q| {
                q.bounds.contains(&pop_text.center())
                    && q.bounds.size.width < px(400.)
                    && q.solid_bg()
                        .is_some_and(|bg| hsla_bytes(bg) == role_bytes(roles, RoleSlot::Window))
            })
            .expect("Popover raised surface quad")
            .clone();
        assert_raised_surface_forced(
            &with_popover,
            pop_quad.bounds,
            roles,
            &format!("{palette_name}: Popover"),
        );

        // Turning forced colors OFF restores shadows on every raised surface.
        harness.disable_forced_colors();
        let restored = harness.draw();
        for name in ["raised", "modal_surface", "modal", "tooltip"] {
            let shadows = restored.shadows_for(harness.box_bounds(name));
            assert!(
                !shadows.is_empty(),
                "{palette_name}: disabling forced colors must restore drop shadow on {name}"
            );
        }
    }
}

#[test]
fn status_callouts_and_toasts_keep_distinct_icons_and_labels_in_window_text_on_window() {
    for (palette_name, roles) in all_palettes() {
        let toast_slot: Rc<RefCell<Option<Entity<ToastLayer>>>> = Rc::default();
        let ts = toast_slot.clone();

        let mut harness =
            SceneHarness::open_forced(roles, size(px(900.), px(560.)), move |bounds, _, cx| {
                let toast = ts
                    .borrow_mut()
                    .get_or_insert_with(|| cx.new(|_| ToastLayer::new()))
                    .clone();
                v_flex()
                    .size_full()
                    .gap_3()
                    .items_start()
                    .child(probe_box(
                        bounds,
                        "info",
                        div().w(px(360.)).child(
                            Callout::new("fc-c-info", Severity::Info, "Info title")
                                .body("Info detail"),
                        ),
                    ))
                    .child(probe_box(
                        bounds,
                        "success",
                        div().w(px(360.)).child(
                            Callout::new("fc-c-success", Severity::Success, "Success title")
                                .body("Success detail"),
                        ),
                    ))
                    .child(probe_box(
                        bounds,
                        "warning",
                        div().w(px(360.)).child(
                            Callout::new("fc-c-warning", Severity::Warning, "Warning title")
                                .body("Warning detail"),
                        ),
                    ))
                    .child(probe_box(
                        bounds,
                        "error",
                        div().w(px(360.)).child(
                            Callout::new("fc-c-error", Severity::Error, "Error title")
                                .body("Error detail"),
                        ),
                    ))
                    .child(probe_box(
                        bounds,
                        "badge",
                        Badge::count("fc-badge", 7, "errors"),
                    ))
                    .child(toast)
                    .into_any_element()
            });

        let scene = harness.draw();
        let window_bg = role_bytes(roles, RoleSlot::Window);
        let window_text = role_bytes(roles, RoleSlot::WindowText);
        let win_hsla = Hsla::from(role_rgba(roles, RoleSlot::Window));

        let mut distinct_svg_paths = HashSet::new();
        for (name, title, body) in [
            ("info", "Info title", "Info detail"),
            ("success", "Success title", "Success detail"),
            ("warning", "Warning title", "Warning detail"),
            ("error", "Error title", "Error detail"),
        ] {
            let region = harness.box_bounds(name);
            let bg = assert_has_fill(
                &scene,
                region,
                window_bg,
                &format!("{palette_name}: Callout {name} bg"),
            );
            let icon_color = assert_icons_color(
                &scene,
                region,
                window_text,
                &format!("{palette_name}: Callout {name} icon"),
            );
            let icons = scene.icons_in(region);
            distinct_svg_paths.insert(icons[0].svg_path.clone());

            let title_glyphs = scene.glyphs_named(title);
            let body_glyphs = scene.glyphs_named(body);
            assert!(
                !title_glyphs.is_empty(),
                "{palette_name}: Callout {name} title missing"
            );
            assert!(
                !body_glyphs.is_empty(),
                "{palette_name}: Callout {name} body missing"
            );
            for glyph in title_glyphs.iter().chain(body_glyphs.iter()) {
                assert_eq!(
                    hsla_bytes(glyph.color),
                    window_text,
                    "{palette_name}: Callout {name} text must be WindowText"
                );
            }
            let borders = scene.border_quads_in(region);
            assert!(
                !borders.is_empty()
                    && borders
                        .iter()
                        .all(|q| hsla_bytes(q.border_color) == window_text),
                "{palette_name}: Callout {name} border must be WindowText"
            );
            check_contrast_if_audited(
                &format!("{palette_name}: Callout {name} icon/Window"),
                roles,
                icon_color,
                bg,
                4.5,
            );
            check_contrast_if_audited(
                &format!("{palette_name}: Callout {name} title/Window"),
                roles,
                title_glyphs[0].color,
                bg,
                4.5,
            );
        }
        assert_eq!(
            distinct_svg_paths.len(),
            4,
            "{palette_name}: Info, Success, Warning, and Error callouts must keep four distinct icons"
        );

        // Badge: WindowText count on Window with WindowText border.
        let badge_box = harness.box_bounds("badge");
        assert_has_fill(
            &scene,
            badge_box,
            window_bg,
            &format!("{palette_name}: Badge bg"),
        );
        assert_glyphs_color(
            &scene,
            badge_box,
            window_text,
            &format!("{palette_name}: Badge count"),
        );

        // Toasts for Info, Warning, Error: distinct icons and labels in WindowText on Window.
        let mut toast_svgs = HashSet::new();
        for (kind, text) in [
            (ToastKind::Info, "Status info"),
            (ToastKind::Warning, "Status warn"),
            (ToastKind::Error, "Status err"),
        ] {
            harness.update_window(|_, cx| {
                let toast = toast_slot.borrow().as_ref().unwrap().clone();
                toast.update(cx, |layer, cx| {
                    layer.hide_toast(yard_ui::ToastHideReason::HideToast, cx);
                    layer.show_toast(Toast::new(kind, text), cx);
                });
            });
            let toast_scene = harness.draw();
            let text_rect = toast_scene.text_bounds(text);
            let toast_band = text_rect.dilate(px(28.));
            let glyphs = toast_scene.glyphs_named(text);
            assert!(
                glyphs.iter().all(|g| hsla_bytes(g.color) == window_text),
                "{palette_name}: Toast {kind:?} label must be WindowText"
            );
            let icon_color = assert_icons_color(
                &toast_scene,
                toast_band,
                window_text,
                &format!("{palette_name}: Toast {kind:?} icon"),
            );
            toast_svgs.insert(toast_scene.icons_in(toast_band)[0].svg_path.clone());
            check_contrast_if_audited(
                &format!("{palette_name}: Toast {kind:?} icon/Window"),
                roles,
                icon_color,
                win_hsla,
                4.5,
            );
        }
        assert_eq!(
            toast_svgs.len(),
            3,
            "{palette_name}: Info, Warning, and Error toasts must keep distinct icons"
        );
    }
}

#[test]
fn images_keep_original_pixels_and_monochrome_icons_match_their_surface() {
    let probe_slot: Rc<RefCell<Option<ImageProbe>>> = Rc::default();
    let ps = probe_slot.clone();

    let mut harness = SceneHarness::open("dark", size(px(800.), px(460.)), move |bounds, _, cx| {
        let _probe = ps
            .borrow_mut()
            .get_or_insert_with(|| ImageProbe::install(cx));
        v_flex()
            .size_full()
            .gap_4()
            .items_start()
            .child(
                h_flex()
                    .gap_4()
                    .child(probe_box(
                        bounds,
                        "raster_image",
                        Image::new(ImageSource::Bytes(Arc::from(RED_PNG)))
                            .id("fc-raster")
                            .size(Space::S32, Space::S32)
                            .alt("Red sample"),
                    ))
                    .child(probe_box(
                        bounds,
                        "avatar_photo",
                        Avatar::new("Ada Lovelace")
                            .id("fc-avatar")
                            .image(ImageSource::Bytes(Arc::from(RED_PNG))),
                    )),
            )
            .child(
                h_flex()
                    .gap_4()
                    .child(probe_box(
                        bounds,
                        "icon_on_window",
                        Icon::new(IconName::Check),
                    ))
                    .child(probe_box(
                        bounds,
                        "icon_on_button_face",
                        IconButton::new("fc-i-bf", IconName::Plus)
                            .style(ButtonStyle::Filled)
                            .aria_label("Add")
                            .on_click(|_, _| {}),
                    ))
                    .child(probe_box(
                        bounds,
                        "icon_on_highlight",
                        IconButton::new("fc-i-hl", IconName::Info)
                            .style(ButtonStyle::Subtle)
                            .toggle_state(true)
                            .aria_label("Info")
                            .on_click(|_, _| {}),
                    ))
                    .child(probe_box(
                        bounds,
                        "icon_disabled",
                        IconButton::new("fc-i-dis", IconName::Close)
                            .style(ButtonStyle::Filled)
                            .aria_label("Disabled")
                            .disabled(true),
                    )),
            )
            .into_any_element()
    });

    // Settle async image decode on normal theme and record exact baseline pixels.
    let baseline = harness.settle();
    let probe = probe_slot.borrow().clone().unwrap();
    let baseline_rgba = match probe.snapshot("fc-raster").expect("raster snapshot").paint {
        Paint::Raster { rgba_at_origin, .. } => rgba_at_origin,
        other => panic!("expected raster image paint on normal theme, got {other:?}"),
    };
    let raster_box = harness.box_bounds("raster_image");
    let baseline_imgs = baseline.images_in(raster_box);
    assert_eq!(baseline_imgs.len(), 1, "baseline raster PolychromeSprite");
    let baseline_pixels = baseline_imgs[0].pixels.clone();
    assert!(!baseline_pixels.is_empty(), "decoded image pixels present");

    for (palette_name, roles) in all_palettes() {
        harness.enable_forced_colors(roles);
        let scene = harness.settle();

        // Images keep exact original pixels, grayscale = false, opacity = 1.0 (no tint!).
        for img_name in ["raster_image", "avatar_photo"] {
            let region = harness.box_bounds(img_name);
            let imgs = scene.images_in(region);
            assert_eq!(
                imgs.len(),
                1,
                "{palette_name}: {img_name} must still paint its PolychromeSprite"
            );
            assert!(
                !imgs[0].grayscale,
                "{palette_name}: {img_name} must not be forced to grayscale"
            );
            assert!(
                (imgs[0].opacity - 1.0).abs() <= 1e-4,
                "{palette_name}: {img_name} must keep opacity 1.0, got {}",
                imgs[0].opacity
            );
            assert_eq!(
                imgs[0].pixels, baseline_pixels,
                "{palette_name}: {img_name} pixels must remain byte-for-byte untouched"
            );
        }
        let forced_rgba = match probe.snapshot("fc-raster").expect("forced raster").paint {
            Paint::Raster { rgba_at_origin, .. } => rgba_at_origin,
            other => panic!("{palette_name}: expected raster paint, got {other:?}"),
        };
        assert_eq!(
            forced_rgba, baseline_rgba,
            "{palette_name}: raster origin RGBA must stay untouched"
        );

        // Monochrome icons take the exact color of what they sit on.
        assert_icons_color(
            &scene,
            harness.box_bounds("icon_on_window"),
            role_bytes(roles, RoleSlot::WindowText),
            &format!("{palette_name}: icon on Window"),
        );
        assert_icons_color(
            &scene,
            harness.box_bounds("icon_on_button_face"),
            role_bytes(roles, RoleSlot::ButtonText),
            &format!("{palette_name}: icon on ButtonFace"),
        );
        assert_icons_color(
            &scene,
            harness.box_bounds("icon_on_highlight"),
            role_bytes(roles, RoleSlot::HighlightText),
            &format!("{palette_name}: icon on Highlight"),
        );
        let dis_box = harness.box_bounds("icon_disabled");
        assert_no_opacity_fade_in(&scene, dis_box, &format!("{palette_name}: disabled icon"));
        assert_icons_color(
            &scene,
            dis_box,
            role_bytes(roles, RoleSlot::GrayText),
            &format!("{palette_name}: disabled icon"),
        );
    }
}

#[test]
fn window_controls_pair_hover_and_pressed_colors_with_shapes_and_no_opacity_fade() {
    for (palette_name, roles) in all_palettes() {
        let mut harness =
            SceneHarness::open_forced(roles, size(px(640.), px(280.)), |bounds, _, _| {
                let layout = default_button_layout();
                v_flex()
                    .size_full()
                    .gap_4()
                    .items_start()
                    .child(probe_box(
                        bounds,
                        "linux_resting",
                        WindowButtons::new("fc-wb-rest", layout.right),
                    ))
                    .child(probe_box(
                        bounds,
                        "linux_hovered",
                        WindowButtons::new("fc-wb-hov", layout.right).hovered(WindowButton::Close),
                    ))
                    .child(probe_box(
                        bounds,
                        "win_resting",
                        WindowsWindowButtons::new("fc-wwb-rest").preview(),
                    ))
                    .child(probe_box(
                        bounds,
                        "win_hover_min",
                        WindowsWindowButtons::new("fc-wwb-min")
                            .preview()
                            .hovered(WindowButton::Minimize),
                    ))
                    .child(probe_box(
                        bounds,
                        "win_hover_close",
                        WindowsWindowButtons::new("fc-wwb-close")
                            .preview()
                            .hovered(WindowButton::Close),
                    ))
                    .into_any_element()
            });

        let scene = harness.draw();
        let window_text = role_bytes(roles, RoleSlot::WindowText);
        let highlight = role_bytes(roles, RoleSlot::Highlight);
        let highlight_text = role_bytes(roles, RoleSlot::HighlightText);

        // Linux WindowButtons resting: WindowText icons.
        assert_icons_color(
            &scene,
            harness.box_bounds("linux_resting"),
            window_text,
            &format!("{palette_name}: resting WindowButtons icons"),
        );

        // Linux WindowButtons hovered Close: Highlight bg + HighlightText icon + hover outline.
        let linux_hov_box = harness.box_bounds("linux_hovered");
        let close_quad = scene
            .quads_in(linux_hov_box)
            .into_iter()
            .find(|q| q.solid_bg().is_some_and(|bg| hsla_bytes(bg) == highlight))
            .unwrap_or_else(|| {
                panic!("{palette_name}: hovered Linux close button must paint Highlight bg")
            });
        assert_icons_color(
            &scene,
            close_quad.bounds,
            highlight_text,
            &format!("{palette_name}: hovered Linux close button icon"),
        );
        assert!(
            scene
                .border_quads_in(close_quad.bounds)
                .iter()
                .any(|q| q.has_all_borders()),
            "{palette_name}: hovered Linux close button must paint a hover outline"
        );

        // Windows caption buttons: Minimize hover AND Close hover both use Highlight + HighlightText + outline!
        let system_close_red = hsla_bytes(
            gpui::Rgba {
                r: 232.0 / 255.0,
                g: 17.0 / 255.0,
                b: 32.0 / 255.0,
                a: 1.0,
            }
            .into(),
        );
        for name in ["win_hover_min", "win_hover_close"] {
            let region = harness.box_bounds(name);
            assert!(
                scene
                    .quads_in(region)
                    .into_iter()
                    .all(|q| q.solid_bg().map(hsla_bytes) != Some(system_close_red)),
                "{palette_name}: {name} must not paint system close red under forced colors"
            );
            let hovered_quad = scene
                .quads_in(region)
                .into_iter()
                .find(|q| q.solid_bg().is_some_and(|bg| hsla_bytes(bg) == highlight))
                .unwrap_or_else(|| {
                    panic!(
                        "{palette_name}: {name} must paint Highlight bg on hovered Windows caption button, got {:?}",
                        scene.fills_in(region).iter().map(|&c| hsla_bytes(c)).collect::<Vec<_>>()
                    )
                });
            assert_glyphs_color(
                &scene,
                hovered_quad.bounds,
                highlight_text,
                &format!("{palette_name}: {name} caption glyph"),
            );
            assert!(
                scene
                    .border_quads_in(hovered_quad.bounds)
                    .iter()
                    .any(|q| q.has_all_borders()),
                "{palette_name}: {name} must paint a hover outline"
            );
        }

        // Pressing Windows Close button keeps Highlight + HighlightText with NO 0.8 opacity fade and a distinct edge!
        let win_rest_box = harness.box_bounds("win_resting");
        let close_pt = point(win_rest_box.right() - px(18.), win_rest_box.center().y);
        let hovered_live = harness.hover_point(close_pt);
        let hover_sigs = border_signatures(&hovered_live, win_rest_box);
        let pressed_live = harness.mouse_down_at(close_pt);
        assert_no_opacity_fade_in(
            &pressed_live,
            win_rest_box,
            &format!("{palette_name}: pressed Windows caption Close"),
        );
        let pressed_quad = pressed_live
            .quads_in(win_rest_box)
            .into_iter()
            .find(|q| q.solid_bg().is_some_and(|bg| hsla_bytes(bg) == highlight))
            .unwrap_or_else(|| {
                panic!("{palette_name}: pressed Windows Close must paint opaque Highlight")
            });
        assert_glyphs_color(
            &pressed_live,
            pressed_quad.bounds,
            highlight_text,
            &format!("{palette_name}: pressed Windows Close glyph"),
        );
        let pressed_sigs = border_signatures(&pressed_live, win_rest_box);
        assert_ne!(
            pressed_sigs, hover_sigs,
            "{palette_name}: pressed Windows Close edge must differ from hover outline"
        );
        harness.mouse_up_at(close_pt);
    }
}

#[test]
fn windows_close_button_uses_system_red_and_white_glyph_in_normal_themes() {
    let red = hsla_bytes(
        gpui::Rgba {
            r: 232.0 / 255.0,
            g: 17.0 / 255.0,
            b: 32.0 / 255.0,
            a: 1.0,
        }
        .into(),
    );
    let red_pressed = hsla_bytes(
        gpui::Hsla::from(gpui::Rgba {
            r: 232.0 / 255.0,
            g: 17.0 / 255.0,
            b: 32.0 / 255.0,
            a: 1.0,
        })
        .opacity(0.8),
    );
    let white = hsla_bytes(gpui::white());
    let white_pressed = hsla_bytes(gpui::white().opacity(0.8));

    for mode in ["dark", "light"] {
        let mut harness = SceneHarness::open(mode, size(px(320.), px(120.)), |bounds, _, _| {
            v_flex()
                .size_full()
                .gap_4()
                .items_start()
                .child(probe_box(
                    bounds,
                    "win_rest",
                    WindowsWindowButtons::new("normal-wwb-rest").preview(),
                ))
                .child(probe_box(
                    bounds,
                    "win_hover_close",
                    WindowsWindowButtons::new("normal-wwb-close")
                        .preview()
                        .hovered(WindowButton::Close),
                ))
                .into_any_element()
        });
        let scene = harness.draw();
        let hover_box = harness.box_bounds("win_hover_close");
        let hover_quad = scene
            .quads_in(hover_box)
            .into_iter()
            .find(|q| q.solid_bg().is_some_and(|bg| hsla_bytes(bg) == red))
            .unwrap_or_else(|| {
                panic!(
                    "{mode}: hovered Windows close button must paint system red {red:?}, got {:?}",
                    scene
                        .fills_in(hover_box)
                        .iter()
                        .map(|&c| hsla_bytes(c))
                        .collect::<Vec<_>>()
                )
            });
        assert_glyphs_color(
            &scene,
            hover_quad.bounds,
            white,
            &format!("{mode}: hovered Windows close glyph"),
        );

        let rest_box = harness.box_bounds("win_rest");
        let close_pt = point(rest_box.right() - px(18.), rest_box.center().y);
        harness.hover_point(close_pt);
        let pressed = harness.mouse_down_at(close_pt);
        let pressed_quad = pressed
            .quads_in(rest_box)
            .into_iter()
            .find(|q| q.solid_bg().is_some_and(|bg| hsla_bytes(bg) == red_pressed))
            .unwrap_or_else(|| {
                panic!(
                    "{mode}: pressed Windows close button must paint system red at 0.8 opacity {red_pressed:?}, got {:?}",
                    pressed
                        .fills_in(rest_box)
                        .iter()
                        .map(|&c| hsla_bytes(c))
                        .collect::<Vec<_>>()
                )
            });
        assert_glyphs_color(
            &pressed,
            pressed_quad.bounds,
            white_pressed,
            &format!("{mode}: pressed Windows close glyph"),
        );
        harness.mouse_up_at(close_pt);
    }
}

#[test]
fn turning_forced_colors_off_restores_exact_normal_theme_painting() {
    let input_slot: Rc<RefCell<Option<Entity<TextInput>>>> = Rc::default();
    let is = input_slot.clone();

    let mut harness = SceneHarness::open(
        "dark",
        size(px(900.), px(640.)),
        move |bounds, window, cx| {
            let input = is
                .borrow_mut()
                .get_or_insert_with(|| {
                    cx.new(|cx| {
                        let mut input = TextInput::new(window, cx);
                        input.set_text("hello world", cx);
                        input
                    })
                })
                .clone();
            v_flex()
                .size_full()
                .gap_3()
                .items_start()
                .child(
                    h_flex()
                        .gap_3()
                        .child(probe_box(
                            bounds,
                            "filled",
                            Button::new("rt-filled", "Save")
                                .style(ButtonStyle::Filled)
                                .start_icon(IconName::Check)
                                .on_click(|_, _| {}),
                        ))
                        .child(probe_box(
                            bounds,
                            "subtle",
                            Button::new("rt-subtle", "More")
                                .style(ButtonStyle::Subtle)
                                .on_click(|_, _| {}),
                        ))
                        .child(probe_box(
                            bounds,
                            "switch",
                            Switch::new("rt-sw", "Sync", true).show_label(true),
                        ))
                        .child(probe_box(
                            bounds,
                            "checkbox",
                            Checkbox::new("rt-cb", "Check", CheckState::Checked),
                        )),
                )
                .child(
                    div().w(px(260.)).child(
                        List::new().id("rt-list").child(
                            ListItem::new("rt-row")
                                .toggle_state(true)
                                .child(Label::new("Selected")),
                        ),
                    ),
                )
                .child(div().w(px(300.)).child(TabBar::new("rt-tabs").tabs(vec![
                    Tab::new("rt-t1", "One").selected(true),
                    Tab::new("rt-t2", "Two"),
                ])))
                .child(
                    div()
                        .w(px(320.))
                        .child(Callout::new("rt-c", Severity::Warning, "Heads up")),
                )
                .child(div().w(px(240.)).child(input))
                .child(raised_frame(
                    div().w(px(140.)).h(px(48.)).child(Label::new("Raised")),
                    cx,
                ))
                .into_any_element()
        },
    );

    let baseline = harness.draw();

    harness.enable_forced_colors(SENTINELS);
    let forced = harness.draw();
    assert_ne!(
        forced, baseline,
        "enabling forced colors must visibly change the painted scene"
    );

    harness.disable_forced_colors();
    let restored = harness.draw();
    assert_eq!(
        restored, baseline,
        "turning forced colors off must restore the exact normal-theme painted scene"
    );
}

type ActivatedIndices = Rc<RefCell<Vec<usize>>>;

struct FocusedControlSpec {
    box_name: &'static str,
    has_label: bool,
    resting_bg: RoleSlot,
    resting_fg: RoleSlot,
}

fn check_focused_control_pair(
    scene: &SceneSnapshot,
    region: Bounds<Pixels>,
    roles: Roles,
    spec: &FocusedControlSpec,
    label: &str,
    failures: &mut Vec<String>,
) {
    assert_two_stroke_focus_ring(scene, region, roles, label);
    let highlight = role_bytes(roles, RoleSlot::Highlight);
    let highlight_text = role_bytes(roles, RoleSlot::HighlightText);
    let fills = scene.fills_in(region);
    let highlight_fill = fills
        .iter()
        .copied()
        .find(|&bg| hsla_bytes(bg) == highlight);

    if let Some(bg) = highlight_fill {
        if spec.has_label {
            let glyphs = scene.glyphs_in(region);
            if glyphs.is_empty() {
                failures.push(format!("{label}: missing painted label glyphs"));
            } else {
                for glyph in &glyphs {
                    if hsla_bytes(glyph.color) != highlight_text {
                        failures.push(format!(
                            "{label}: keyboard-focused label {:?} painted {:?} on Highlight ({highlight:?}), expected HighlightText ({highlight_text:?})",
                            glyph.text,
                            hsla_bytes(glyph.color),
                        ));
                    }
                }
                if roles != SENTINELS {
                    let ratio = contrast_ratio(
                        gpui::Rgba::from(glyphs[0].color),
                        gpui::Rgba::from(bg),
                        role_rgba(roles, RoleSlot::Window),
                    );
                    if ratio < 4.5 {
                        failures.push(format!(
                            "{label}: focused label/Highlight contrast {ratio:.3} < 4.5"
                        ));
                    }
                }
            }
        }
        let icons = scene.icons_in(region);
        if icons.is_empty() {
            failures.push(format!("{label}: missing painted icon"));
        } else {
            for icon in &icons {
                if hsla_bytes(icon.color) != highlight_text {
                    failures.push(format!(
                        "{label}: keyboard-focused icon {:?} painted {:?} on Highlight ({highlight:?}), expected HighlightText ({highlight_text:?})",
                        icon.svg_path,
                        hsla_bytes(icon.color),
                    ));
                }
            }
            if roles != SENTINELS {
                let ratio = contrast_ratio(
                    gpui::Rgba::from(icons[0].color),
                    gpui::Rgba::from(bg),
                    role_rgba(roles, RoleSlot::Window),
                );
                if ratio < 3.0 {
                    failures.push(format!(
                        "{label}: focused icon/Highlight contrast {ratio:.3} < 3.0"
                    ));
                }
            }
        }
    } else {
        let expected_fg = role_bytes(roles, spec.resting_fg);
        let bg = fills
            .into_iter()
            .find(|&fill| hsla_bytes(fill) == role_bytes(roles, spec.resting_bg))
            .unwrap_or_else(|| Hsla::from(role_rgba(roles, RoleSlot::Window)));
        if spec.has_label {
            let fg = assert_glyphs_color(scene, region, expected_fg, &format!("{label} label"));
            check_contrast_if_audited(&format!("{label} label/bg"), roles, fg, bg, 4.5);
        }
        let icon = assert_icons_color(scene, region, expected_fg, &format!("{label} icon"));
        check_contrast_if_audited(&format!("{label} icon/bg"), roles, icon, bg, 3.0);
    }
}

fn check_hovered_selected_rail_and_outline(
    scene: &SceneSnapshot,
    region: Bounds<Pixels>,
    roles: Roles,
    has_label: bool,
    has_icon: bool,
    label: &str,
    failures: &mut Vec<String>,
) {
    let highlight = role_bytes(roles, RoleSlot::Highlight);
    let highlight_text = role_bytes(roles, RoleSlot::HighlightText);
    let Some(bg) = scene
        .fills_in(region)
        .into_iter()
        .find(|&fill| hsla_bytes(fill) == highlight)
    else {
        failures.push(format!(
            "{label}: expected Highlight ({highlight:?}) fill, got {:?}",
            scene
                .fills_in(region)
                .into_iter()
                .map(hsla_bytes)
                .collect::<Vec<_>>()
        ));
        return;
    };
    if has_label {
        for glyph in scene.glyphs_in(region) {
            if hsla_bytes(glyph.color) != highlight_text {
                failures.push(format!(
                    "{label}: label {:?} painted {:?} on Highlight, expected HighlightText ({highlight_text:?})",
                    glyph.text,
                    hsla_bytes(glyph.color),
                ));
            }
        }
    }
    if has_icon {
        for icon in scene.icons_in(region) {
            if hsla_bytes(icon.color) != highlight_text {
                failures.push(format!(
                    "{label}: icon {:?} painted {:?} on Highlight, expected HighlightText ({highlight_text:?})",
                    icon.svg_path,
                    hsla_bytes(icon.color),
                ));
            }
        }
    }
    let borders = scene.border_quads_in(region);
    if !borders.iter().any(|q| q.has_all_borders()) {
        failures.push(format!(
            "{label}: hovered selected control must paint a 4-sided hover outline, got {borders:#?}"
        ));
    }
    for quad in &borders {
        if hsla_bytes(quad.border_color) != highlight_text {
            failures.push(format!(
                "{label}: border on Highlight painted {:?}, expected HighlightText ({highlight_text:?}) (widths={:?})",
                hsla_bytes(quad.border_color),
                quad.border_widths,
            ));
        } else if roles != SENTINELS {
            let ratio = contrast_ratio(
                gpui::Rgba::from(quad.border_color),
                gpui::Rgba::from(bg),
                role_rgba(roles, RoleSlot::Window),
            );
            if ratio < 3.0 {
                failures.push(format!(
                    "{label}: border/Highlight contrast {ratio:.3} < 3.0"
                ));
            }
        }
    }
    let has_leading_border_rail = borders
        .iter()
        .any(|q| q.border_widths[3] >= 1.5 && q.border_widths[3] > q.border_widths[1]);
    let has_leading_quad_rail = scene.quads_in(region).into_iter().any(|q| {
        q.solid_bg()
            .is_some_and(|fill| hsla_bytes(fill) == highlight_text)
            && q.bounds.size.width > px(0.)
            && q.bounds.size.width <= px(8.)
            && q.bounds.size.height >= region.size.height * 0.4
            && q.bounds.left() <= region.left() + px(6.)
    });
    if !has_leading_border_rail && !has_leading_quad_rail {
        failures.push(format!(
            "{label}: hovering selected control lost its leading selection rail (borders={borders:#?})"
        ));
    }
}

#[test]
fn keyboard_focused_resting_buttons_and_icon_buttons_pair_colors() {
    for (palette_name, roles) in all_palettes() {
        let before_focus: Slot<FocusHandle> = Rc::default();
        let bf = before_focus.clone();

        let mut harness =
            SceneHarness::open_forced(roles, size(px(900.), px(240.)), move |bounds, _, cx| {
                let anchor = bf
                    .borrow_mut()
                    .get_or_insert_with(|| cx.focus_handle().tab_index(0).tab_stop(true))
                    .clone();
                v_flex()
                    .size_full()
                    .gap_4()
                    .items_start()
                    .child(
                        div()
                            .id("fc-kf-anchor")
                            .track_focus(&anchor)
                            .w(px(8.))
                            .h(px(8.)),
                    )
                    .child(
                        h_flex()
                            .gap_4()
                            .child(probe_box(
                                bounds,
                                "btn_filled",
                                Button::new("fc-kf-btn-filled", "Save")
                                    .style(ButtonStyle::Filled)
                                    .start_icon(IconName::Check)
                                    .on_click(|_, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "btn_subtle",
                                Button::new("fc-kf-btn-subtle", "More")
                                    .style(ButtonStyle::Subtle)
                                    .start_icon(IconName::Plus)
                                    .on_click(|_, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "ib_filled",
                                IconButton::new("fc-kf-ib-filled", IconName::Check)
                                    .style(ButtonStyle::Filled)
                                    .aria_label("Save")
                                    .on_click(|_, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "ib_subtle",
                                IconButton::new("fc-kf-ib-subtle", IconName::Plus)
                                    .style(ButtonStyle::Subtle)
                                    .aria_label("More")
                                    .on_click(|_, _| {}),
                            )),
                    )
                    .into_any_element()
            });

        let specs = [
            FocusedControlSpec {
                box_name: "btn_filled",
                has_label: true,
                resting_bg: RoleSlot::ButtonFace,
                resting_fg: RoleSlot::ButtonText,
            },
            FocusedControlSpec {
                box_name: "btn_subtle",
                has_label: true,
                resting_bg: RoleSlot::Window,
                resting_fg: RoleSlot::WindowText,
            },
            FocusedControlSpec {
                box_name: "ib_filled",
                has_label: false,
                resting_bg: RoleSlot::ButtonFace,
                resting_fg: RoleSlot::ButtonText,
            },
            FocusedControlSpec {
                box_name: "ib_subtle",
                has_label: false,
                resting_bg: RoleSlot::Window,
                resting_fg: RoleSlot::WindowText,
            },
        ];

        let anchor = before_focus.borrow().clone().unwrap();
        harness.focus_via_keyboard(&anchor);
        let mut failures = Vec::new();
        for spec in &specs {
            harness.update_window(|window, cx| window.focus_next(cx));
            let focused = harness.draw();
            let region = harness.box_bounds(spec.box_name);
            check_focused_control_pair(
                &focused,
                region,
                roles,
                spec,
                &format!("{palette_name}: keyboard-focused {}", spec.box_name),
                &mut failures,
            );
        }
        assert!(
            failures.is_empty(),
            "{palette_name}: keyboard-focused resting button pair failures:\n{}",
            failures.join("\n"),
        );
    }
}

#[test]
fn keyboard_focused_and_hovered_dropdown_pairs_colors() {
    for (palette_name, roles) in all_palettes() {
        let before_focus: Slot<FocusHandle> = Rc::default();
        let bf = before_focus.clone();

        let mut harness =
            SceneHarness::open_forced(roles, size(px(640.), px(240.)), move |bounds, _, cx| {
                let anchor = bf
                    .borrow_mut()
                    .get_or_insert_with(|| cx.focus_handle().tab_index(0).tab_stop(true))
                    .clone();
                v_flex()
                    .size_full()
                    .gap_4()
                    .items_start()
                    .child(
                        div()
                            .id("fc-dd-anchor")
                            .track_focus(&anchor)
                            .w(px(8.))
                            .h(px(8.)),
                    )
                    .child(probe_box(
                        bounds,
                        "dropdown",
                        Dropdown::new(
                            "fc-dd",
                            "Theme",
                            vec!["Alpha".into(), "Beta".into()],
                            Some(0),
                        )
                        .on_select(|_, _, _| {}),
                    ))
                    .into_any_element()
            });

        let mut failures = Vec::new();
        let anchor = before_focus.borrow().clone().unwrap();
        harness.focus_via_keyboard(&anchor);
        harness.update_window(|window, cx| window.focus_next(cx));
        let focused = harness.draw();
        let dd_box = harness.box_bounds("dropdown");
        check_focused_control_pair(
            &focused,
            dd_box,
            roles,
            &FocusedControlSpec {
                box_name: "dropdown",
                has_label: true,
                resting_bg: RoleSlot::Window,
                resting_fg: RoleSlot::WindowText,
            },
            &format!("{palette_name}: keyboard-focused Dropdown"),
            &mut failures,
        );

        // Hovering the resting Dropdown must also pair HighlightText on Highlight.
        harness.focus_via_keyboard(&anchor);
        let hovered = harness.hover_box("dropdown");
        let highlight = role_bytes(roles, RoleSlot::Highlight);
        let highlight_text = role_bytes(roles, RoleSlot::HighlightText);
        if hovered
            .fills_in(dd_box)
            .iter()
            .any(|&bg| hsla_bytes(bg) == highlight)
        {
            for glyph in hovered.glyphs_in(dd_box) {
                if hsla_bytes(glyph.color) != highlight_text {
                    failures.push(format!(
                        "{palette_name}: hovered Dropdown label {:?} painted {:?} on Highlight, expected HighlightText ({highlight_text:?})",
                        glyph.text,
                        hsla_bytes(glyph.color),
                    ));
                }
            }
            for icon in hovered.icons_in(dd_box) {
                if hsla_bytes(icon.color) != highlight_text {
                    failures.push(format!(
                        "{palette_name}: hovered Dropdown icon {:?} painted {:?} on Highlight, expected HighlightText ({highlight_text:?})",
                        icon.svg_path,
                        hsla_bytes(icon.color),
                    ));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "{palette_name}: Dropdown forced-colors pair failures:\n{}",
            failures.join("\n"),
        );
    }
}

#[test]
fn disabled_checked_on_selected_controls_never_paint_gray_text_on_highlight() {
    for (palette_name, roles) in all_palettes() {
        let mut harness =
            SceneHarness::open_forced(roles, size(px(900.), px(520.)), |bounds, _, _| {
                v_flex()
                    .size_full()
                    .gap_4()
                    .items_start()
                    .child(
                        h_flex()
                            .gap_4()
                            .child(probe_box(
                                bounds,
                                "cb_dis_checked",
                                Checkbox::new("fc-d-cbc", "Checked", CheckState::Checked)
                                    .disabled(true),
                            ))
                            .child(probe_box(
                                bounds,
                                "cb_dis_mixed",
                                Checkbox::new("fc-d-cbm", "Mixed", CheckState::Indeterminate)
                                    .disabled(true),
                            ))
                            .child(probe_box(
                                bounds,
                                "sw_dis_on",
                                Switch::new("fc-d-sw-on", "Muted on", true)
                                    .show_label(true)
                                    .disabled(true),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_6()
                            .items_start()
                            .child(probe_box(
                                bounds,
                                "radio_dis_group",
                                RadioGroup::new("fc-d-rg", "Locked group")
                                    .option("fc-d-r0", "Only")
                                    .selected(Some(0))
                                    .disabled(true),
                            ))
                            .child(probe_box(
                                bounds,
                                "radio_dis_option",
                                RadioGroup::new("fc-d-rg2", "Partial group")
                                    .option_disabled("fc-d-r1", "Locked opt")
                                    .selected(Some(0))
                                    .on_change(|_, _, _| {}),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_4()
                            .child(probe_box(
                                bounds,
                                "btn_dis_toggled_subtle",
                                Button::new("fc-d-bts", "Pin subtle")
                                    .style(ButtonStyle::Subtle)
                                    .toggle_state(true)
                                    .start_icon(IconName::Check)
                                    .disabled(true),
                            ))
                            .child(probe_box(
                                bounds,
                                "btn_dis_toggled_filled",
                                Button::new("fc-d-btf", "Pin filled")
                                    .style(ButtonStyle::Filled)
                                    .toggle_state(true)
                                    .start_icon(IconName::Check)
                                    .disabled(true),
                            ))
                            .child(probe_box(
                                bounds,
                                "ib_dis_toggled",
                                IconButton::new("fc-d-ibt", IconName::Check)
                                    .style(ButtonStyle::Subtle)
                                    .toggle_state(true)
                                    .aria_label("Pinned disabled")
                                    .disabled(true),
                            )),
                    )
                    .child(
                        div().w(px(280.)).child(
                            List::new().id("fc-d-list").child(probe_box(
                                bounds,
                                "list_dis_selected",
                                ListItem::new("fc-d-ls")
                                    .toggle_state(true)
                                    .disabled(true)
                                    .start_slot(Icon::new(IconName::Check))
                                    .child(Label::new("Locked selected row")),
                            )),
                        ),
                    )
                    .into_any_element()
            });

        let scene = harness.draw();
        let window_bg = role_bytes(roles, RoleSlot::Window);
        let button_face = role_bytes(roles, RoleSlot::ButtonFace);
        let highlight = role_bytes(roles, RoleSlot::Highlight);
        let gray_text = role_bytes(roles, RoleSlot::GrayText);

        let controls: [(&str, Option<&str>); 9] = [
            ("cb_dis_checked", None),
            ("cb_dis_mixed", None),
            ("sw_dis_on", None),
            ("radio_dis_group", Some("Only")),
            ("radio_dis_option", Some("Locked opt")),
            ("btn_dis_toggled_subtle", None),
            ("btn_dis_toggled_filled", None),
            ("ib_dis_toggled", None),
            ("list_dis_selected", None),
        ];

        let mut failures = Vec::new();
        for (name, option_label) in controls {
            let region = harness.box_bounds(name);
            assert_no_opacity_fade_in(&scene, region, &format!("{palette_name}: {name}"));
            let fills = scene.fills_in(region);
            if fills.iter().any(|&bg| hsla_bytes(bg) == highlight) {
                failures.push(format!(
                    "{palette_name}: {name} painted Highlight ({highlight:?}) behind GrayText (fills={:?}); disabled fill must be Window ({window_bg:?}) or ButtonFace ({button_face:?})",
                    fills.iter().map(|&c| hsla_bytes(c)).collect::<Vec<_>>(),
                ));
            }
            for &fill in &fills {
                let bytes = hsla_bytes(fill);
                if bytes != window_bg && bytes != button_face && bytes != gray_text {
                    failures.push(format!(
                        "{palette_name}: {name} unexpected disabled fill {bytes:?} (expected Window, ButtonFace, or GrayText)"
                    ));
                }
            }
            let checked_glyphs = match option_label {
                Some(text) => scene.glyphs_named(text),
                None => scene.glyphs_in(region),
            };
            for glyph in checked_glyphs {
                if hsla_bytes(glyph.color) != gray_text {
                    failures.push(format!(
                        "{palette_name}: {name} disabled glyph {:?} painted {:?}, expected GrayText ({gray_text:?})",
                        glyph.text,
                        hsla_bytes(glyph.color),
                    ));
                }
            }
            for icon in scene.icons_in(region) {
                if hsla_bytes(icon.color) != gray_text {
                    failures.push(format!(
                        "{palette_name}: {name} disabled icon {:?} painted {:?}, expected GrayText ({gray_text:?})",
                        icon.svg_path,
                        hsla_bytes(icon.color),
                    ));
                }
            }
            for border in scene.border_quads_in(region) {
                if hsla_bytes(border.border_color) != gray_text {
                    failures.push(format!(
                        "{palette_name}: {name} disabled border painted {:?}, expected GrayText ({gray_text:?})",
                        hsla_bytes(border.border_color),
                    ));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "{palette_name}: disabled checked/on/selected controls failed:\n{}",
            failures.join("\n"),
        );
    }
}

#[test]
fn disabled_slider_uses_opaque_gray_text_without_opacity_fade_or_hotlight() {
    for (palette_name, roles) in all_palettes() {
        let mut harness =
            SceneHarness::open_forced(roles, size(px(520.), px(160.)), |bounds, _, _| {
                div()
                    .size_full()
                    .child(probe_box(
                        bounds,
                        "slider_disabled",
                        div()
                            .w(px(240.))
                            .child(Slider::new("fc-dis-slider", "Volume", 50.0).disabled(true)),
                    ))
                    .into_any_element()
            });

        let scene = harness.draw();
        let region = harness.box_bounds("slider_disabled");
        let window_bg = role_bytes(roles, RoleSlot::Window);
        let button_face = role_bytes(roles, RoleSlot::ButtonFace);
        let highlight = role_bytes(roles, RoleSlot::Highlight);
        let gray_text = role_bytes(roles, RoleSlot::GrayText);
        let hotlight = role_bytes(roles, RoleSlot::Hotlight);

        let mut failures = Vec::new();
        for quad in scene.quads_in(region) {
            if let Some(bg) = quad.background {
                if !is_transparent(bg) && !is_opaque(bg) {
                    failures.push(format!(
                        "{palette_name}: disabled Slider quad must not fade opacity, got alpha={}",
                        bg.a
                    ));
                }
                if !is_transparent(bg) {
                    let bytes = hsla_bytes(bg);
                    let rgb = [bytes[0], bytes[1], bytes[2]];
                    if rgb == [hotlight[0], hotlight[1], hotlight[2]]
                        || rgb == [highlight[0], highlight[1], highlight[2]]
                    {
                        failures.push(format!(
                            "{palette_name}: disabled Slider painted prohibited fill {bytes:?} (Hotlight={hotlight:?}, Highlight={highlight:?})"
                        ));
                    } else if bytes != gray_text && bytes != window_bg && bytes != button_face {
                        failures.push(format!(
                            "{palette_name}: disabled Slider painted non-disabled fill {bytes:?} (expected GrayText={gray_text:?}, Window, or ButtonFace)"
                        ));
                    }
                }
            }
        }
        if !scene
            .fills_in(region)
            .iter()
            .any(|&bg| hsla_bytes(bg) == gray_text)
        {
            failures.push(format!(
                "{palette_name}: disabled Slider must paint opaque GrayText ({gray_text:?}) for its disabled track/thumb, got {:?}",
                scene
                    .fills_in(region)
                    .iter()
                    .map(|&c| hsla_bytes(c))
                    .collect::<Vec<_>>(),
            ));
        }
        assert!(
            failures.is_empty(),
            "{palette_name}: disabled Slider failures:\n{}",
            failures.join("\n"),
        );
    }
}

#[test]
fn hovering_selected_rows_and_toggled_buttons_keeps_leading_rail_and_highlight_text_outline() {
    for (palette_name, roles) in all_palettes() {
        let tree_slot: Slot<Entity<TestTree>> = Rc::default();
        let ts = tree_slot.clone();

        let mut harness =
            SceneHarness::open_forced(roles, size(px(820.), px(460.)), move |bounds, _, cx| {
                let tree = ts
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            let root = TreeNode {
                                id: 1,
                                label: "Root Branch".into(),
                                data: (),
                                children: TreeChildren::Loaded(vec![
                                    TreeNode {
                                        id: 2,
                                        label: "Child Alpha".into(),
                                        data: (),
                                        children: TreeChildren::Leaf,
                                    },
                                    TreeNode {
                                        id: 3,
                                        label: "Child Beta".into(),
                                        data: (),
                                        children: TreeChildren::Leaf,
                                    },
                                ]),
                            };
                            let mut tv = TreeView::new("fc-hs-tree", vec![root], cx)
                                .unwrap()
                                .with_selection_mode(TreeSelectionMode::Single);
                            tv.expand(&1, cx);
                            tv
                        })
                    })
                    .clone();

                v_flex()
                    .size_full()
                    .gap_4()
                    .items_start()
                    .child(
                        h_flex()
                            .gap_4()
                            .child(probe_box(
                                bounds,
                                "btn_toggled",
                                Button::new("fc-hs-btn", "Pinned")
                                    .style(ButtonStyle::Subtle)
                                    .toggle_state(true)
                                    .start_icon(IconName::Check)
                                    .on_click(|_, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "ib_toggled",
                                IconButton::new("fc-hs-ib", IconName::Check)
                                    .style(ButtonStyle::Subtle)
                                    .toggle_state(true)
                                    .aria_label("Pinned")
                                    .on_click(|_, _| {}),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_6()
                            .items_start()
                            .child(
                                div().w(px(280.)).child(
                                    List::new()
                                        .id("fc-hs-list")
                                        .child(probe_box(
                                            bounds,
                                            "list_resting",
                                            ListItem::new("fc-hs-lr")
                                                .start_slot(Icon::new(IconName::Info))
                                                .on_click(|_, _| {})
                                                .child(Label::new("Resting row")),
                                        ))
                                        .child(probe_box(
                                            bounds,
                                            "list_selected",
                                            ListItem::new("fc-hs-ls")
                                                .toggle_state(true)
                                                .start_slot(Icon::new(IconName::Plus))
                                                .on_click(|_, _| {})
                                                .child(Label::new("Selected row")),
                                        )),
                                ),
                            )
                            .child(probe_box(
                                bounds,
                                "tree",
                                div().w(px(280.)).h(px(180.)).child(tree),
                            )),
                    )
                    .into_any_element()
            });

        let resting = harness.draw();
        let mut failures = Vec::new();

        // 1. Hover toggled Button.
        let hovered_btn = harness.hover_box("btn_toggled");
        check_hovered_selected_rail_and_outline(
            &hovered_btn,
            harness.box_bounds("btn_toggled"),
            roles,
            true,
            true,
            &format!("{palette_name}: hovered toggled Button"),
            &mut failures,
        );

        // 2. Hover toggled IconButton.
        let hovered_ib = harness.hover_box("ib_toggled");
        check_hovered_selected_rail_and_outline(
            &hovered_ib,
            harness.box_bounds("ib_toggled"),
            roles,
            false,
            true,
            &format!("{palette_name}: hovered toggled IconButton"),
            &mut failures,
        );

        // 3. Hover selected ListItem.
        let hovered_sel_list = harness.hover_box("list_selected");
        check_hovered_selected_rail_and_outline(
            &hovered_sel_list,
            harness.box_bounds("list_selected"),
            roles,
            true,
            true,
            &format!("{palette_name}: hovered selected ListItem"),
            &mut failures,
        );

        // 4. Hover resting ListItem: keeps Window surface with WindowText outline (never Highlight).
        let highlight = role_bytes(roles, RoleSlot::Highlight);
        let window_text = role_bytes(roles, RoleSlot::WindowText);
        let hovered_rest_list = harness.hover_box("list_resting");
        let rest_list_box = harness.box_bounds("list_resting");
        if hovered_rest_list
            .fills_in(rest_list_box)
            .iter()
            .any(|&bg| hsla_bytes(bg) == highlight)
        {
            failures.push(format!(
                "{palette_name}: hovered resting ListItem must not fill with Highlight ({highlight:?})"
            ));
        }
        for quad in hovered_rest_list.border_quads_in(rest_list_box) {
            if hsla_bytes(quad.border_color) != window_text {
                failures.push(format!(
                    "{palette_name}: hovered resting ListItem outline painted {:?} on Window, expected WindowText ({window_text:?})",
                    hsla_bytes(quad.border_color),
                ));
            }
        }

        // 5. Select TreeView "Child Alpha", then hover it while selected.
        let tree_box = harness.box_bounds("tree");
        let tree_row_band = |scene: &SceneSnapshot, label: &str| {
            let text_center = scene.text_bounds(label).center();
            scene
                .quads
                .iter()
                .filter(|q| {
                    q.bounds.contains(&text_center)
                        && q.bounds.left() >= tree_box.left() - px(1.)
                        && q.bounds.right() <= tree_box.right() + px(1.)
                        && q.bounds.size.width >= tree_box.size.width - px(4.)
                        && q.bounds.size.height < tree_box.size.height - px(4.)
                })
                .min_by(|a, b| {
                    a.bounds
                        .size
                        .height
                        .as_f32()
                        .total_cmp(&b.bounds.size.height.as_f32())
                })
                .unwrap_or_else(|| {
                    panic!(
                        "{palette_name}: expected painted TreeView row quad for {label:?} inside {tree_box:?}"
                    )
                })
                .bounds
        };
        let alpha_band = tree_row_band(&resting, "Child Alpha");
        let beta_band = tree_row_band(&resting, "Child Beta");
        harness.mouse_down_at(alpha_band.center());
        harness.mouse_up_at(alpha_band.center());
        let hovered_tree_sel = harness.hover_point(alpha_band.center());
        check_hovered_selected_rail_and_outline(
            &hovered_tree_sel,
            alpha_band,
            roles,
            true,
            false,
            &format!("{palette_name}: hovered selected TreeView row"),
            &mut failures,
        );

        // 6. Hover unselected TreeView "Child Beta": keeps Window surface with WindowText outline (never Highlight).
        let hovered_tree_rest = harness.hover_point(beta_band.center());
        if hovered_tree_rest
            .fills_in(beta_band)
            .iter()
            .any(|&bg| hsla_bytes(bg) == highlight)
        {
            failures.push(format!(
                "{palette_name}: hovered unselected TreeView row must not fill with Highlight ({highlight:?})"
            ));
        }
        let tree_rest_borders = hovered_tree_rest.border_quads_in(beta_band);
        if !tree_rest_borders
            .iter()
            .any(|q| q.has_all_borders() && hsla_bytes(q.border_color) == window_text)
        {
            failures.push(format!(
                "{palette_name}: hovered unselected TreeView row must paint a 4-sided WindowText ({window_text:?}) hover outline, got {tree_rest_borders:#?}"
            ));
        }
        for quad in &tree_rest_borders {
            if hsla_bytes(quad.border_color) != window_text {
                failures.push(format!(
                    "{palette_name}: hovered unselected TreeView row outline painted {:?} on Window, expected WindowText ({window_text:?})",
                    hsla_bytes(quad.border_color),
                ));
            }
        }

        assert!(
            failures.is_empty(),
            "{palette_name}: hovered selected rail / HighlightText outline failures:\n{}",
            failures.join("\n"),
        );
    }
}

#[test]
fn hover_and_pressed_states_differ_by_shape_on_switch_checkbox_radio_and_list_item() {
    for (palette_name, roles) in all_palettes() {
        let mut harness =
            SceneHarness::open_forced(roles, size(px(900.), px(520.)), |bounds, _, _| {
                v_flex()
                    .size_full()
                    .gap_4()
                    .items_start()
                    .child(
                        h_flex()
                            .gap_4()
                            .child(probe_box(
                                bounds,
                                "sw_on",
                                Switch::new("fc-sh-sw-on", "Active", true)
                                    .show_label(true)
                                    .on_toggle(|_, _, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "cb_checked",
                                Checkbox::new("fc-sh-cbc", "Checked", CheckState::Checked)
                                    .on_change(|_, _, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "cb_unchecked",
                                Checkbox::new("fc-sh-cbu", "Unchecked", CheckState::Unchecked)
                                    .on_change(|_, _, _| {}),
                            )),
                    )
                    .child(probe_box(
                        bounds,
                        "radio_group",
                        RadioGroup::new("fc-sh-rg", "Choice")
                            .option("fc-sh-r0", "First")
                            .option("fc-sh-r1", "Second")
                            .selected(Some(0))
                            .on_change(|_, _, _| {}),
                    ))
                    .child(
                        div().w(px(280.)).child(
                            List::new()
                                .id("fc-sh-list")
                                .child(probe_box(
                                    bounds,
                                    "list_resting",
                                    ListItem::new("fc-sh-lr")
                                        .on_click(|_, _| {})
                                        .child(Label::new("Resting row")),
                                ))
                                .child(probe_box(
                                    bounds,
                                    "list_selected",
                                    ListItem::new("fc-sh-ls")
                                        .toggle_state(true)
                                        .on_click(|_, _| {})
                                        .child(Label::new("Selected row")),
                                )),
                        ),
                    )
                    .into_any_element()
            });

        let resting = harness.draw();
        let mut failures = Vec::new();

        // 1. Switch on: rest vs hover must differ by shape, and hover vs pressed must differ by shape.
        let sw_box = harness.box_bounds("sw_on");
        let sw_rest_shape = region_shape(&resting, sw_box);
        let sw_hovered = harness.hover_box("sw_on");
        let sw_hover_shape = region_shape(&sw_hovered, sw_box);
        if sw_hover_shape == sw_rest_shape {
            failures.push(format!(
                "{palette_name}: on Switch hover must differ from rest by shape, not only color"
            ));
        }
        let sw_pressed = harness.press_box("sw_on");
        let sw_press_shape = region_shape(&sw_pressed, sw_box);
        if sw_press_shape == sw_hover_shape {
            failures.push(format!(
                "{palette_name}: on Switch pressed must differ from hover by shape, not only color"
            ));
        }
        harness.release_box("sw_on");
        harness.leave_hover();

        // 2. Checkbox (checked and unchecked): pressed must differ from hover by shape.
        for name in ["cb_checked", "cb_unchecked"] {
            let region = harness.box_bounds(name);
            let hovered = harness.hover_box(name);
            let hover_shape = region_shape(&hovered, region);
            let pressed = harness.press_box(name);
            let press_shape = region_shape(&pressed, region);
            if press_shape == hover_shape {
                failures.push(format!(
                    "{palette_name}: {name} pressed must differ from hover by shape, not only color"
                ));
            }
            harness.release_box(name);
            harness.leave_hover();
        }

        // 3. RadioOption (selected "First" and unselected "Second"): pressed must differ from hover by shape.
        let rg_box = harness.box_bounds("radio_group");
        for opt_label in ["First", "Second"] {
            let text_bounds = resting.text_bounds(opt_label);
            let row = Bounds::new(
                point(rg_box.left(), text_bounds.center().y - px(12.)),
                size(rg_box.size.width, px(24.)),
            );
            let hovered = harness.hover_point(row.center());
            let hover_shape = region_shape(&hovered, row);
            let pressed = harness.mouse_down_at(row.center());
            let press_shape = region_shape(&pressed, row);
            if press_shape == hover_shape {
                failures.push(format!(
                    "{palette_name}: RadioOption {opt_label:?} pressed must differ from hover by shape, not only color"
                ));
            }
            harness.mouse_up_at(row.center());
            harness.leave_hover();
        }

        // 4. ListItem (resting and selected): pressed must differ from hover by shape.
        for name in ["list_resting", "list_selected"] {
            let region = harness.box_bounds(name);
            let hovered = harness.hover_box(name);
            let hover_shape = region_shape(&hovered, region);
            let pressed = harness.press_box(name);
            let press_shape = region_shape(&pressed, region);
            if press_shape == hover_shape {
                failures.push(format!(
                    "{palette_name}: {name} pressed must differ from hover by shape, not only color"
                ));
            }
            harness.release_box(name);
            harness.leave_hover();
        }

        assert!(
            failures.is_empty(),
            "{palette_name}: hover/pressed shape failures:\n{}",
            failures.join("\n"),
        );
    }
}

#[test]
fn resting_off_switch_does_not_infer_hover_when_button_text_equals_highlight_text() {
    // Custom contrast palette where ButtonText == HighlightText: a resting off Switch
    // must keep ButtonFace (not infer hover from color equality and paint Highlight).
    let roles = CUSTOM_SHARED_BUTTON_AND_HIGHLIGHT_TEXT;
    let mut harness = SceneHarness::open_forced(roles, size(px(400.), px(160.)), |bounds, _, _| {
        div()
            .size_full()
            .child(probe_box(
                bounds,
                "sw_off",
                Switch::new("fc-sh-sw-off-eq", "Sync", false)
                    .show_label(true)
                    .on_toggle(|_, _, _| {}),
            ))
            .into_any_element()
    });
    let scene = harness.draw();
    let region = harness.box_bounds("sw_off");
    let button_face = role_bytes(roles, RoleSlot::ButtonFace);
    let highlight = role_bytes(roles, RoleSlot::Highlight);
    let fills = scene.fills_in(region);
    assert!(
        fills.iter().any(|&bg| hsla_bytes(bg) == button_face)
            && !fills.iter().any(|&bg| hsla_bytes(bg) == highlight),
        "resting off Switch with ButtonText == HighlightText must paint ButtonFace ({button_face:?}), not Highlight ({highlight:?}); got {:?}",
        fills.iter().map(|&c| hsla_bytes(c)).collect::<Vec<_>>(),
    );
}

#[test]
fn text_input_ime_marked_text_inside_selection_underlines_in_highlight_text() {
    for (palette_name, roles) in all_palettes() {
        let input_slot: Slot<Entity<TextInput>> = Rc::default();
        let is = input_slot.clone();

        let mut harness = SceneHarness::open_forced(
            roles,
            size(px(520.), px(180.)),
            move |bounds, window, cx| {
                let entity = is
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            let mut input = TextInput::new(window, cx);
                            input.set_text("hi ", cx);
                            input
                        })
                    })
                    .clone();
                div()
                    .size_full()
                    .child(probe_box(
                        bounds,
                        "ime_sel",
                        div().w(px(280.)).child(entity),
                    ))
                    .into_any_element()
            },
        );

        // Mark IME text "nihao" with a non-empty selection covering "iha" (1..4) inside it.
        harness.update_window(|window, cx| {
            let entity = input_slot.borrow().as_ref().unwrap().clone();
            entity.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, "nihao", Some(1..4), window, cx);
            });
            let focus = entity.read(cx).focus_handle(cx);
            focus.focus(window, cx);
        });
        let scene = harness.draw();
        let region = harness.box_bounds("ime_sel");
        let highlight = role_bytes(roles, RoleSlot::Highlight);
        let highlight_text = role_bytes(roles, RoleSlot::HighlightText);
        let window_text = role_bytes(roles, RoleSlot::WindowText);

        let sel_rect = scene
            .quads_in(region)
            .into_iter()
            .find(|q| {
                q.solid_bg().is_some_and(|bg| hsla_bytes(bg) == highlight)
                    && q.bounds.size.width > px(4.)
            })
            .unwrap_or_else(|| {
                panic!(
                    "{palette_name}: expected Highlight selection quad for IME selection in {:?}",
                    scene.quads_in(region)
                )
            });
        let sel_bg = sel_rect.solid_bg().unwrap();

        let underlines: Vec<_> = scene
            .underlines_in(region)
            .into_iter()
            .filter(|u| !u.wavy && u.thickness > 0.0 && u.bounds.size.width > px(0.))
            .collect();
        let inside_sel: Vec<_> = underlines
            .iter()
            .copied()
            .filter(|u| {
                u.bounds.center().x >= sel_rect.bounds.left()
                    && u.bounds.center().x <= sel_rect.bounds.right()
            })
            .collect();
        let outside_sel: Vec<_> = underlines
            .iter()
            .copied()
            .filter(|u| {
                u.bounds.right() <= sel_rect.bounds.left() + px(1.)
                    || u.bounds.left() >= sel_rect.bounds.right() - px(1.)
            })
            .collect();

        assert!(
            !inside_sel.is_empty(),
            "{palette_name}: expected IME underline inside selection {:?}, got {underlines:#?}",
            sel_rect.bounds,
        );
        for underline in &inside_sel {
            assert_eq!(
                hsla_bytes(underline.color),
                highlight_text,
                "{palette_name}: IME underline inside selection must paint HighlightText on Highlight, got {underline:#?}",
            );
            check_contrast_if_audited(
                &format!("{palette_name}: selected IME underline/Highlight"),
                roles,
                underline.color,
                sel_bg,
                3.0,
            );
        }
        assert!(
            !outside_sel.is_empty(),
            "{palette_name}: expected unselected IME underline outside selection {:?}, got {underlines:#?}",
            sel_rect.bounds,
        );
        for underline in &outside_sel {
            assert_eq!(
                hsla_bytes(underline.color),
                window_text,
                "{palette_name}: unselected IME underline must stay WindowText, got {underline:#?}",
            );
        }
    }
}

#[test]
fn closable_tab_close_button_becomes_visible_on_hover_under_forced_colors() {
    let tab_region = |scene: &SceneSnapshot, bar_box: Bounds<Pixels>, label: &str| {
        let text_rect = scene.text_bounds(label);
        scene
            .quads_in(bar_box)
            .into_iter()
            .filter(|q| {
                q.bounds.contains(&text_rect.center())
                    && q.bounds.size.width < bar_box.size.width - px(20.)
                    && q.bounds.size.height >= px(20.)
            })
            .min_by(|a, b| {
                a.bounds
                    .size
                    .width
                    .as_f32()
                    .total_cmp(&b.bounds.size.width.as_f32())
            })
            .map(|q| q.bounds)
            .unwrap_or_else(|| {
                Bounds::new(
                    point(text_rect.left() - px(24.), bar_box.top()),
                    size(text_rect.size.width + px(72.), bar_box.size.height),
                )
            })
    };

    for (palette_name, roles) in all_palettes() {
        let mut harness =
            SceneHarness::open_forced(roles, size(px(640.), px(180.)), |bounds, _, _| {
                div()
                    .size_full()
                    .child(probe_box(
                        bounds,
                        "tab_bar",
                        div()
                            .w(px(460.))
                            .child(TabBar::new("fc-close-tabs").tabs(vec![
                                Tab::new("fc-ct-1", "Alpha")
                                    .on_click(|_, _| {})
                                    .on_close(|_, _| {}),
                                Tab::new("fc-ct-2", "Bravo")
                                    .selected(true)
                                    .on_click(|_, _| {})
                                    .on_close(|_, _| {}),
                            ])),
                    ))
                    .into_any_element()
            });

        let resting = harness.draw();
        let bar_box = harness.box_bounds("tab_bar");
        let alpha_box = tab_region(&resting, bar_box, "Alpha");
        let bravo_box = tab_region(&resting, bar_box, "Bravo");

        // At rest (when accessibility is not active), visible_on_hover hides both close icons.
        assert!(
            resting.icons_in(alpha_box).is_empty() && resting.icons_in(bravo_box).is_empty(),
            "{palette_name}: closable tabs without leading icon should hide close buttons at rest"
        );

        let mut failures = Vec::new();
        for (tab_label, tab_box) in [("Alpha", alpha_box), ("Bravo", bravo_box)] {
            let hovered = harness.hover_point(tab_box.center());
            let icons = hovered.icons_in(tab_box);
            if icons.is_empty() {
                failures.push(format!(
                    "{palette_name}: hovering closable tab {tab_label:?} must make its close button icon visible under forced colors"
                ));
            }
            harness.leave_hover();
        }
        assert!(
            failures.is_empty(),
            "{palette_name}: closable tab visible_on_hover failures:\n{}",
            failures.join("\n"),
        );
    }
}

fn run_pointer_menu_keys(roles: Option<Roles>, keys: &[&'static str]) -> Vec<usize> {
    let mut harness = match roles {
        Some(roles) => SceneHarness::open_forced(roles, size(px(520.), px(360.)), |_, _, _| {
            div().size_full().into_any_element()
        }),
        None => SceneHarness::open("dark", size(px(520.), px(360.)), |_, _, _| {
            div().size_full().into_any_element()
        }),
    };
    // Ensure last_input_was_keyboard() == false before opening the menu via pointer.
    harness.hover_point(point(px(12.), px(12.)));

    let activated: ActivatedIndices = Rc::default();
    let a0 = activated.clone();
    let a1 = activated.clone();
    let a2 = activated.clone();
    harness.update_window(|window, cx| {
        Menu::new("fc-ptr-menu")
            .entry("First", move |_, _| a0.borrow_mut().push(0))
            .entry("Second", move |_, _| a1.borrow_mut().push(1))
            .entry("Third", move |_, _| a2.borrow_mut().push(2))
            .open(window, cx, point(px(40.), px(40.)));
    });
    harness.draw();

    for key in keys {
        harness.dispatch_key(key);
    }
    let activated = activated.borrow();
    activated.clone()
}

#[test]
fn pointer_opened_menu_matches_normal_theme_for_up_and_enter() {
    let normal_enter = run_pointer_menu_keys(None, &["enter"]);
    let normal_up_enter = run_pointer_menu_keys(None, &["up", "enter"]);
    assert_eq!(
        normal_enter,
        vec![0],
        "normal-theme pointer-opened menu should activate first entry on Enter"
    );
    assert_eq!(
        normal_up_enter,
        vec![2],
        "normal-theme pointer-opened menu should wrap to last entry on Up then Enter"
    );

    for (palette_name, roles) in all_palettes() {
        let forced_enter = run_pointer_menu_keys(Some(roles), &["enter"]);
        let forced_up_enter = run_pointer_menu_keys(Some(roles), &["up", "enter"]);
        let mut failures = Vec::new();
        if forced_enter != normal_enter {
            failures.push(format!(
                "{palette_name}: pointer-opened menu Enter activated {forced_enter:?}, expected normal-theme {normal_enter:?}"
            ));
        }
        if forced_up_enter != normal_up_enter {
            failures.push(format!(
                "{palette_name}: pointer-opened menu Up+Enter activated {forced_up_enter:?}, expected normal-theme {normal_up_enter:?}"
            ));
        }
        assert!(
            failures.is_empty(),
            "{palette_name}: pointer-opened menu keyboard parity failures:\n{}",
            failures.join("\n"),
        );
    }
}

struct PrivateTooltipHost;

impl Render for PrivateTooltipHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(yard_ui::palette(cx).background)
            .p_4()
            .child(
                RichText::new()
                    .id("fc-private-tip")
                    .text("Read ")
                    .link("the manual", "https://example.invalid/manual"),
            )
    }
}

fn check_private_tooltip_selector(cx: &mut TestAppContext, roles: Option<Roles>, label: &str) {
    const TOOLTIP_DELAY: Duration = Duration::from_millis(600);
    let settings = TempSettingsFile::write("dark");
    let fake = roles.map(FakePalette::new);

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings.path());
        yard_ui::init(cx);
        yard_ui::register_window_bar_colors(cx);
        yard_ui::register_theme_setting(cx);
        yard_ui::register_accessibility_setting(cx);
        yard_ui::finish_theme_startup(cx);
        if let Some(palette) = fake {
            set_system_forced_colors_for_test(cx, palette);
            set_system_a11y_preferences_for_test(
                cx,
                A11yPreferences {
                    high_contrast: Some(true),
                    reduce_motion: Some(true),
                    ..Default::default()
                },
            );
        }
    });

    let window = cx.open_window(size(px(480.), px(240.)), |window, _| {
        window.activate_window();
        PrivateTooltipHost
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let draw = |visual: &mut VisualTestContext| {
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    };
    draw(&mut visual);

    let link_bounds = visual
        .debug_bounds("fc-private-tip/link/0")
        .unwrap_or_else(|| panic!("{label}: missing RichText link bounds"));
    visual.simulate_mouse_move(
        link_bounds.center(),
        None::<MouseButton>,
        Modifiers::default(),
    );
    draw(&mut visual);
    visual.executor().advance_clock(TOOLTIP_DELAY);
    visual.run_until_parked();
    draw(&mut visual);

    assert!(
        visual.debug_bounds("yard-rich-text-link-tooltip").is_some(),
        "{label}: private tooltip must keep its debug selector \"yard-rich-text-link-tooltip\""
    );
}

#[gpui::test]
fn private_tooltip_keeps_debug_selector_under_forced_colors(cx: &mut TestAppContext) {
    // Baseline: normal theme keeps the private tooltip debug selector.
    let mut normal_cx = cx.new_app();
    check_private_tooltip_selector(&mut normal_cx, None, "Normal dark");

    // Forced colors across sentinel and built-in palettes must preserve it too.
    for (palette_name, roles) in all_palettes() {
        let mut app_cx = cx.new_app();
        check_private_tooltip_selector(&mut app_cx, Some(roles), palette_name);
    }
}

fn drag_pointer_while_pressed(
    harness: &mut SceneHarness,
    position: Point<Pixels>,
) -> SceneSnapshot {
    harness.update_window(|window, cx| {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            }),
            cx,
        );
    });
    harness.draw()
}

fn check_fill_label_icon_pair(
    scene: &SceneSnapshot,
    region: Bounds<Pixels>,
    roles: Roles,
    allow_button_face: bool,
    expect_icon: bool,
    label: &str,
    failures: &mut Vec<String>,
) {
    let window_bg = role_bytes(roles, RoleSlot::Window);
    let window_text = role_bytes(roles, RoleSlot::WindowText);
    let button_face = role_bytes(roles, RoleSlot::ButtonFace);
    let button_text = role_bytes(roles, RoleSlot::ButtonText);
    let highlight = role_bytes(roles, RoleSlot::Highlight);
    let highlight_text = role_bytes(roles, RoleSlot::HighlightText);
    let root_rgba = role_rgba(roles, RoleSlot::Window);

    let surface_at = |pt: Point<Pixels>| -> Hsla {
        scene
            .quads_in(region)
            .into_iter()
            .filter(|q| q.bounds.contains(&pt))
            .filter_map(|q| q.solid_bg())
            .next_back()
            .unwrap_or_else(|| Hsla::from(root_rgba))
    };

    let expected_pair = |bg_bytes: [u8; 4]| -> Option<([u8; 4], &'static str, &'static str)> {
        if bg_bytes == highlight {
            Some((highlight_text, "HighlightText", "Highlight"))
        } else if bg_bytes == window_bg {
            Some((window_text, "WindowText", "Window"))
        } else if allow_button_face && bg_bytes == button_face {
            Some((button_text, "ButtonText", "ButtonFace"))
        } else {
            None
        }
    };

    let glyphs = scene.glyphs_in(region);
    if glyphs.is_empty() {
        failures.push(format!(
            "{label}: expected painted text glyphs in {region:?}"
        ));
        return;
    }

    let icons = scene.icons_in(region);
    if expect_icon && icons.is_empty() {
        failures.push(format!("{label}: expected painted icons in {region:?}"));
    }

    let first_bg = hsla_bytes(surface_at(glyphs[0].bounds.center()));

    for glyph in &glyphs {
        let bg = surface_at(glyph.bounds.center());
        let bg_bytes = hsla_bytes(bg);
        if bg_bytes != first_bg {
            failures.push(format!(
                "{label}: label glyph {:?} sits on fill {bg_bytes:?}, differing from row fill {first_bg:?}",
                glyph.text,
            ));
            break;
        }
        match expected_pair(bg_bytes) {
            Some((want_fg, fg_name, bg_name)) => {
                let got_fg = hsla_bytes(glyph.color);
                if got_fg != want_fg {
                    failures.push(format!(
                        "{label}: label {:?} painted {got_fg:?} on {bg_name} ({bg_bytes:?}), expected {fg_name} ({want_fg:?})",
                        glyph.text,
                    ));
                    break;
                }
                if roles != SENTINELS {
                    let ratio = contrast_ratio(Rgba::from(glyph.color), Rgba::from(bg), root_rgba);
                    if ratio < 4.5 {
                        failures.push(format!(
                            "{label}: label {:?} contrast {ratio:.3} < 4.5 (fg={got_fg:?}, bg={bg_bytes:?})",
                            glyph.text,
                        ));
                        break;
                    }
                }
            }
            None => {
                failures.push(format!(
                    "{label}: label {:?} sits on unexpected fill {bg_bytes:?}",
                    glyph.text,
                ));
                break;
            }
        }
    }

    for icon in &icons {
        let bg = surface_at(icon.bounds.center());
        let bg_bytes = hsla_bytes(bg);
        if bg_bytes != first_bg {
            failures.push(format!(
                "{label}: icon {:?} sits on fill {bg_bytes:?}, differing from row fill {first_bg:?}",
                icon.svg_path,
            ));
            break;
        }
        match expected_pair(bg_bytes) {
            Some((want_fg, fg_name, bg_name)) => {
                let got_fg = hsla_bytes(icon.color);
                if got_fg != want_fg {
                    failures.push(format!(
                        "{label}: icon {:?} painted {got_fg:?} on {bg_name} ({bg_bytes:?}), expected {fg_name} ({want_fg:?})",
                        icon.svg_path,
                    ));
                    break;
                }
                if roles != SENTINELS {
                    let ratio = contrast_ratio(Rgba::from(icon.color), Rgba::from(bg), root_rgba);
                    if ratio < 4.5 {
                        failures.push(format!(
                            "{label}: icon {:?} contrast {ratio:.3} < 4.5 (fg={got_fg:?}, bg={bg_bytes:?})",
                            icon.svg_path,
                        ));
                        break;
                    }
                }
            }
            None => {
                failures.push(format!(
                    "{label}: icon {:?} sits on unexpected fill {bg_bytes:?}",
                    icon.svg_path,
                ));
                break;
            }
        }
    }
}

#[test]
fn pressed_then_dragged_outside_controls_keep_paired_fill_label_and_icon_colors() {
    let mut all_failures = Vec::new();

    for (palette_name, roles) in all_palettes() {
        let row_focus: Slot<FocusHandle> = Rc::default();
        let tree_slot: Slot<Entity<TestTree>> = Rc::default();
        let rf = row_focus.clone();
        let ts = tree_slot.clone();

        let mut harness =
            SceneHarness::open_forced(roles, size(px(800.), px(520.)), move |bounds, _, cx| {
                let f_row = rf
                    .borrow_mut()
                    .get_or_insert_with(|| cx.focus_handle())
                    .clone();
                let tree = ts
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            let root = TreeNode {
                                id: 1,
                                label: "Root Branch".into(),
                                data: (),
                                children: TreeChildren::Loaded(vec![
                                    TreeNode {
                                        id: 2,
                                        label: "Child Alpha".into(),
                                        data: (),
                                        children: TreeChildren::Leaf,
                                    },
                                    TreeNode {
                                        id: 3,
                                        label: "Child Beta".into(),
                                        data: (),
                                        children: TreeChildren::Leaf,
                                    },
                                ]),
                            };
                            let mut tv = TreeView::new("fc-drag-tree", vec![root], cx)
                                .unwrap()
                                .with_selection_mode(TreeSelectionMode::Single);
                            tv.expand(&1, cx);
                            tv
                        })
                    })
                    .clone();

                v_flex()
                    .size_full()
                    .gap_4()
                    .items_start()
                    .child(
                        h_flex()
                            .gap_4()
                            .child(probe_box(
                                bounds,
                                "btn_subtle",
                                Button::new("fc-drag-btn-subtle", "More")
                                    .style(ButtonStyle::Subtle)
                                    .start_icon(IconName::Plus)
                                    .on_click(|_, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "btn_filled",
                                Button::new("fc-drag-btn-filled", "Save")
                                    .style(ButtonStyle::Filled)
                                    .start_icon(IconName::Check)
                                    .on_click(|_, _| {}),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_6()
                            .items_start()
                            .child(
                                div().w(px(280.)).child(
                                    List::new()
                                        .id("fc-drag-list")
                                        .child(probe_box(
                                            bounds,
                                            "list_unselected",
                                            ListItem::new("fc-drag-li")
                                                .start_slot(Icon::new(IconName::Info))
                                                .on_click(|_, _| {})
                                                .child(Label::new("Unselected row")),
                                        ))
                                        .child(probe_box(
                                            bounds,
                                            "list_focusable",
                                            ListItem::new("fc-drag-li-focus")
                                                .track_focus(&f_row)
                                                .start_slot(Icon::new(IconName::Plus))
                                                .on_click(|_, _| {})
                                                .child(Label::new("Focusable row")),
                                        )),
                                ),
                            )
                            .child(probe_box(
                                bounds,
                                "tree",
                                div().w(px(280.)).h(px(200.)).child(tree),
                            )),
                    )
                    .into_any_element()
            });

        let resting = harness.draw();
        let outside_pt = point(px(2.), px(2.));
        let highlight = role_bytes(roles, RoleSlot::Highlight);
        let highlight_text = role_bytes(roles, RoleSlot::HighlightText);

        // 1. Unselected, enabled ListItems (plain and focus-tracked): press, drag outside before release.
        for (box_name, desc) in [
            ("list_unselected", "ListItem"),
            ("list_focusable", "focus-tracked ListItem"),
        ] {
            let region = harness.box_bounds(box_name);
            assert!(
                !region.contains(&outside_pt),
                "{palette_name}: outside point must sit outside {desc}"
            );
            let pressed = harness.mouse_down_at(region.center());
            assert_has_fill(
                &pressed,
                region,
                highlight,
                &format!("{palette_name}: pressed {desc} bg"),
            );
            assert_glyphs_color(
                &pressed,
                region,
                highlight_text,
                &format!("{palette_name}: pressed {desc} label"),
            );
            assert_icons_color(
                &pressed,
                region,
                highlight_text,
                &format!("{palette_name}: pressed {desc} icon"),
            );

            let dragged_out = drag_pointer_while_pressed(&mut harness, outside_pt);
            check_fill_label_icon_pair(
                &dragged_out,
                region,
                roles,
                false,
                true,
                &format!("{palette_name}: pressed-then-dragged-outside {desc}"),
                &mut all_failures,
            );
            harness.mouse_up_at(outside_pt);
        }

        // 2. Unselected TreeView rows (branch with disclosure icon + leaf): press, drag outside before release.
        let tree_box = harness.box_bounds("tree");
        let tree_row_band = |scene: &SceneSnapshot, label: &str| {
            let text_center = scene.text_bounds(label).center();
            scene
                .quads
                .iter()
                .filter(|q| {
                    q.bounds.contains(&text_center)
                        && q.bounds.left() >= tree_box.left() - px(1.)
                        && q.bounds.right() <= tree_box.right() + px(1.)
                        && q.bounds.size.width >= tree_box.size.width - px(4.)
                        && q.bounds.size.height < tree_box.size.height - px(4.)
                })
                .min_by(|a, b| {
                    a.bounds
                        .size
                        .height
                        .as_f32()
                        .total_cmp(&b.bounds.size.height.as_f32())
                })
                .unwrap_or_else(|| {
                    panic!(
                        "{palette_name}: expected painted TreeView row quad for {label:?} inside {tree_box:?}"
                    )
                })
                .bounds
        };

        let window_text = role_bytes(roles, RoleSlot::WindowText);
        let check_pressed_tree_row_borders =
            |scene: &SceneSnapshot,
             row_band: Bounds<Pixels>,
             ctx: &str,
             failures: &mut Vec<String>| {
                let borders = scene.border_quads_in(row_band);
                if !borders
                    .iter()
                    .any(|q| q.has_all_borders() && hsla_bytes(q.border_color) == window_text)
                {
                    failures.push(format!(
                        "{ctx}: expected a 4-sided WindowText ({window_text:?}) outline, got {:?}",
                        summarize_borders(&borders),
                    ));
                }
                if borders
                    .iter()
                    .any(|q| hsla_bytes(q.border_color) != window_text)
                {
                    failures.push(format!(
                        "{ctx}: unselected row border must be WindowText ({window_text:?}), got {:?}",
                        summarize_borders(&borders),
                    ));
                }
                if !borders.iter().any(|q| q.max_border_width() >= 2.0) {
                    failures.push(format!(
                        "{ctx}: expected a >= 2px pressed edge, got {:?}",
                        summarize_borders(&borders),
                    ));
                }
            };

        for (row_label, expect_icon) in [("Root Branch", true), ("Child Beta", false)] {
            let row_band = tree_row_band(&resting, row_label);
            let press_pt = resting.text_bounds(row_label).center();
            assert!(
                !row_band.contains(&outside_pt),
                "{palette_name}: outside point must sit outside TreeView row {row_label:?}"
            );
            let pressed = harness.mouse_down_at(press_pt);
            let press_ctx = format!("{palette_name}: pressed TreeView row {row_label:?}");
            check_unselected_tree_row_window_surface_and_text(
                &pressed,
                row_band,
                roles,
                expect_icon,
                &press_ctx,
                &mut all_failures,
            );
            check_pressed_tree_row_borders(&pressed, row_band, &press_ctx, &mut all_failures);

            let dragged_out = drag_pointer_while_pressed(&mut harness, outside_pt);
            let drag_ctx =
                format!("{palette_name}: pressed-then-dragged-outside TreeView row {row_label:?}");
            check_fill_label_icon_pair(
                &dragged_out,
                row_band,
                roles,
                false,
                expect_icon,
                &drag_ctx,
                &mut all_failures,
            );
            check_unselected_tree_row_window_surface_and_text(
                &dragged_out,
                row_band,
                roles,
                expect_icon,
                &drag_ctx,
                &mut all_failures,
            );
            check_pressed_tree_row_borders(&dragged_out, row_band, &drag_ctx, &mut all_failures);
            harness.mouse_up_at(outside_pt);
        }

        // 3. Enabled Buttons (Subtle and Filled): press, drag outside before release.
        for (box_name, desc, allow_button_face) in [
            ("btn_subtle", "Subtle Button", false),
            ("btn_filled", "Filled Button", true),
        ] {
            let region = harness.box_bounds(box_name);
            assert!(
                !region.contains(&outside_pt),
                "{palette_name}: outside point must sit outside {desc}"
            );
            let pressed = harness.mouse_down_at(region.center());
            assert_has_fill(
                &pressed,
                region,
                highlight,
                &format!("{palette_name}: pressed {desc} bg"),
            );
            assert_glyphs_color(
                &pressed,
                region,
                highlight_text,
                &format!("{palette_name}: pressed {desc} label"),
            );
            assert_icons_color(
                &pressed,
                region,
                highlight_text,
                &format!("{palette_name}: pressed {desc} icon"),
            );

            let dragged_out = drag_pointer_while_pressed(&mut harness, outside_pt);
            check_fill_label_icon_pair(
                &dragged_out,
                region,
                roles,
                allow_button_face,
                true,
                &format!("{palette_name}: pressed-then-dragged-outside {desc}"),
                &mut all_failures,
            );
            harness.mouse_up_at(outside_pt);
        }
    }

    assert!(
        all_failures.is_empty(),
        "pressed-then-dragged-outside color pair failures:\n{}",
        all_failures.join("\n"),
    );
}

#[test]
fn tour_card_painted_text_uses_only_opaque_palette_text_roles_without_root_text_color() {
    type FieldSlot = Slot<Entity<TextField>>;

    const SWATCH_LABELS: [&str; 8] = [
        "Window",
        "WindowText",
        "ButtonFace",
        "ButtonText",
        "Highlight",
        "HighlightText",
        "GrayText",
        "Hotlight",
    ];

    let mut failures = Vec::new();
    for (palette_name, roles) in AUDITED_PALETTES {
        let field_slot: FieldSlot = Rc::default();
        let fs = field_slot.clone();

        let mut harness = SceneHarness::open_forced_without_root_text_color(
            roles,
            size(px(1200.), px(1800.)),
            move |bounds, window, cx| {
                let input = fs
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            let mut field = TextField::new(window, cx).label("Selected text");
                            field.set_text("Selected text", cx);
                            field.input().update(cx, |input, cx| {
                                input.replace_and_mark_text_in_range(
                                    Some(0..13),
                                    "Selected text",
                                    Some(0..8),
                                    window,
                                    cx,
                                );
                                input.unmark_text(window, cx);
                            });
                            field
                        })
                    })
                    .clone();
                let swatch_border =
                    yard_ui::color("border", cx).unwrap_or_else(|| yard_ui::palette(cx).border);
                let mut swatches = ActionRow::new();
                for (index, label) in SWATCH_LABELS.into_iter().enumerate() {
                    let swatch_color = role_rgba(
                        roles,
                        match index {
                            0 => RoleSlot::Window,
                            1 => RoleSlot::WindowText,
                            2 => RoleSlot::ButtonFace,
                            3 => RoleSlot::ButtonText,
                            4 => RoleSlot::Highlight,
                            5 => RoleSlot::HighlightText,
                            6 => RoleSlot::GrayText,
                            _ => RoleSlot::Hotlight,
                        },
                    );
                    swatches = swatches.child(
                        v_flex()
                            .gap(Space::S4.rems(cx))
                            .child(
                                div()
                                    .w(Space::S32.rems(cx))
                                    .h(Space::S24.rems(cx))
                                    .border_1()
                                    .border_color(swatch_border)
                                    .bg(swatch_color),
                            )
                            .child(Label::new(label)),
                    );
                }
                let controls = v_flex()
                    .gap(Space::S8.rems(cx))
                    .child(
                        ActionRow::new()
                            .child(probe_box(
                                bounds,
                                "filled_btn",
                                Button::new("fc-tour-filled", "Filled").style(ButtonStyle::Filled),
                            ))
                            .child(probe_box(
                                bounds,
                                "subtle_btn",
                                Button::new("fc-tour-subtle", "Subtle").style(ButtonStyle::Subtle),
                            )),
                    )
                    .child(probe_box(
                        bounds,
                        "selected_row",
                        ListItem::new("fc-tour-selected")
                            .toggle_state(true)
                            .child(Label::new("Selected row")),
                    ))
                    .child(probe_box(
                        bounds,
                        "resting_row",
                        ListItem::new("fc-tour-resting")
                            .toggle_state(false)
                            .child(Label::new("Resting row")),
                    ))
                    .child(Switch::new("fc-tour-switch", "Switch", true).on_toggle(|_, _, _| {}))
                    .child(probe_box(
                        bounds,
                        "checkbox",
                        Checkbox::new("fc-tour-checkbox", "Checkbox", CheckState::Checked)
                            .on_change(|_, _, _| {}),
                    ))
                    .child(probe_box(bounds, "text_input", input))
                    .child(probe_box(
                        bounds,
                        "link",
                        RichText::new()
                            .id("fc-tour-link")
                            .span(Span::new("Example link").link("https://example.org")),
                    ))
                    .child(ActionRow::new().child(probe_box(
                        bounds,
                        "disabled_btn",
                        Button::new("fc-tour-disabled", "Disabled").disabled(true),
                    )))
                    .child(Callout::new(
                        "fc-tour-callout",
                        Severity::Info,
                        "Status keeps its icon and label",
                    ))
                    .child(
                        Image::new(ImageSource::Bytes(RED_PNG.into()))
                            .id("fc-tour-image")
                            .size(Space::S48, Space::S48)
                            .alt("Raster fixture"),
                    );
                Card::new()
                    .child(Headline::new("Windows forced colors").size(HeadlineSize::Small))
                    .child(
                        v_flex()
                            .gap(Space::S8.rems(cx))
                            .child(SectionHeader::new("System palette"))
                            .child(swatches)
                            .child(StatusLine::new("Active system palette").id("fc-tour-status-0")),
                    )
                    .child(
                        v_flex()
                            .gap(Space::S8.rems(cx))
                            .child(SectionHeader::new("Control fixtures"))
                            .child(controls)
                            .child(
                                StatusLine::new(
                                    "Compare selection, disabled states, and unchanged image pixels.",
                                )
                                .id("fc-tour-status-1"),
                            ),
                    )
                    .into_any_element()
            },
        );

        let scene = harness.draw();
        let window_text = role_bytes(roles, RoleSlot::WindowText);
        let button_text = role_bytes(roles, RoleSlot::ButtonText);
        let highlight_text = role_bytes(roles, RoleSlot::HighlightText);
        let gray_text = role_bytes(roles, RoleSlot::GrayText);
        let hotlight = role_bytes(roles, RoleSlot::Hotlight);
        let valid_text_roles = [
            window_text,
            button_text,
            highlight_text,
            gray_text,
            hotlight,
        ];

        assert!(
            !scene.glyphs.is_empty(),
            "{palette_name}: expected painted text glyphs on tour card"
        );

        // General audit: every painted text glyph on the tour card must be one of the
        // palette's five text roles at full opacity (alpha == 255).
        let mut bad_lines: Vec<(String, [u8; 4])> = Vec::new();
        for glyph in &scene.glyphs {
            let bytes = hsla_bytes(glyph.color);
            let valid = is_opaque(glyph.color) && valid_text_roles.contains(&bytes);
            if !valid
                && !bad_lines
                    .iter()
                    .any(|(t, c)| t == &glyph.text && *c == bytes)
            {
                bad_lines.push((glyph.text.clone(), bytes));
            }
        }
        for (text, bytes) in bad_lines {
            failures.push(format!(
                "{palette_name}: text {text:?} painted {bytes:?}, which is not an opaque palette text role (WindowText={window_text:?}, ButtonText={button_text:?}, HighlightText={highlight_text:?}, GrayText={gray_text:?}, Hotlight={hotlight:?})"
            ));
        }

        // Targeted role checks for secondary/Window labels and paired controls.
        let window_labels = [
            "Windows forced colors",
            "System palette",
            "Window",
            "WindowText",
            "ButtonFace",
            "ButtonText",
            "Highlight",
            "HighlightText",
            "GrayText",
            "Hotlight",
            "Active system palette",
            "Control fixtures",
            "Subtle",
            "Resting row",
            "Checkbox",
            "Status keeps its icon and label",
            "Compare selection, disabled states, and unchanged image pixels.",
        ];
        for text in window_labels {
            let glyphs = scene.glyphs_named(text);
            if glyphs.is_empty() {
                failures.push(format!("{palette_name}: missing glyphs for {text:?}"));
                continue;
            }
            if let Some(bad) = glyphs.iter().find(|g| hsla_bytes(g.color) != window_text) {
                failures.push(format!(
                    "{palette_name}: Window label {text:?} painted {:?}, expected WindowText={window_text:?}",
                    hsla_bytes(bad.color)
                ));
            }
        }
        for (box_name, expected, desc) in [
            ("filled_btn", button_text, "Filled button (ButtonText)"),
            (
                "selected_row",
                highlight_text,
                "Selected row (HighlightText)",
            ),
            ("disabled_btn", gray_text, "Disabled button (GrayText)"),
            ("link", hotlight, "Link (Hotlight)"),
        ] {
            let region = harness.box_bounds(box_name);
            let glyphs = scene.glyphs_in(region);
            if glyphs.is_empty() {
                failures.push(format!("{palette_name}: missing glyphs in {desc}"));
            } else if let Some(bad) = glyphs.iter().find(|g| hsla_bytes(g.color) != expected) {
                failures.push(format!(
                    "{palette_name}: {desc} text {:?} painted {:?}, expected {expected:?}",
                    bad.text,
                    hsla_bytes(bad.color)
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "tour card painted text role failures:\n{}",
        failures.join("\n"),
    );
}

#[test]
fn hovered_unselected_list_row_keeps_window_surface_outline_and_window_text() {
    let mut failures = Vec::new();
    for (palette_name, roles) in all_palettes() {
        let mut harness =
            SceneHarness::open_forced(roles, size(px(520.), px(240.)), |bounds, _, _| {
                div()
                    .w(px(320.))
                    .child(
                        List::new()
                            .id("fc-hover-list")
                            .child(probe_box(
                                bounds,
                                "selected_row",
                                ListItem::new("fc-hover-sel")
                                    .toggle_state(true)
                                    .start_slot(Icon::new(IconName::Check))
                                    .on_click(|_, _| {})
                                    .child(Label::new("Selected row")),
                            ))
                            .child(probe_box(
                                bounds,
                                "resting_row",
                                ListItem::new("fc-hover-rest")
                                    .toggle_state(false)
                                    .start_slot(Icon::new(IconName::Info))
                                    .on_click(|_, _| {})
                                    .child(Label::new("Resting row")),
                            )),
                    )
                    .into_any_element()
            });

        let window_bg = role_bytes(roles, RoleSlot::Window);
        let window_text = role_bytes(roles, RoleSlot::WindowText);
        let highlight = role_bytes(roles, RoleSlot::Highlight);
        let highlight_text = role_bytes(roles, RoleSlot::HighlightText);

        let hovered = harness.hover_box("resting_row");
        let rest_box = harness.box_bounds("resting_row");
        let sel_box = harness.box_bounds("selected_row");

        // Unselected hovered row: NO Highlight fill; keeps Window surface.
        let rest_fills: Vec<[u8; 4]> = hovered
            .fills_in(rest_box)
            .into_iter()
            .map(hsla_bytes)
            .collect();
        if rest_fills.contains(&highlight) {
            failures.push(format!(
                "{palette_name}: hovered unselected list row must not paint Highlight ({highlight:?}) fill, got {rest_fills:?}"
            ));
        }
        if !rest_fills.contains(&window_bg) {
            failures.push(format!(
                "{palette_name}: hovered unselected list row must keep Window ({window_bg:?}) surface, got {rest_fills:?}"
            ));
        }

        // Unselected hovered row: 4-sided hover outline in WindowText.
        let rest_borders = hovered.border_quads_in(rest_box);
        if !rest_borders
            .iter()
            .any(|q| q.has_all_borders() && hsla_bytes(q.border_color) == window_text)
        {
            failures.push(format!(
                "{palette_name}: hovered unselected list row must paint a 4-sided WindowText ({window_text:?}) hover outline, got {rest_borders:#?}"
            ));
        }

        // Unselected hovered row: text glyphs and icons stay WindowText at full opacity.
        let rest_glyphs = hovered.glyphs_in(rest_box);
        if rest_glyphs.is_empty() {
            failures.push(format!(
                "{palette_name}: missing glyphs in hovered unselected list row"
            ));
        } else if let Some(bad) = rest_glyphs
            .iter()
            .find(|g| hsla_bytes(g.color) != window_text)
        {
            failures.push(format!(
                "{palette_name}: hovered unselected list row text {:?} painted {:?}, expected WindowText={window_text:?}",
                bad.text,
                hsla_bytes(bad.color)
            ));
        }
        let rest_icons = hovered.icons_in(rest_box);
        if rest_icons.is_empty() {
            failures.push(format!(
                "{palette_name}: missing icons in hovered unselected list row"
            ));
        } else if let Some(bad) = rest_icons
            .iter()
            .find(|i| hsla_bytes(i.color) != window_text)
        {
            failures.push(format!(
                "{palette_name}: hovered unselected list row icon {:?} painted {:?}, expected WindowText={window_text:?}",
                bad.svg_path,
                hsla_bytes(bad.color)
            ));
        }

        // Selected row keeps Highlight fill + HighlightText text.
        assert_has_fill(
            &hovered,
            sel_box,
            highlight,
            &format!("{palette_name}: selected list row bg"),
        );
        assert_glyphs_color(
            &hovered,
            sel_box,
            highlight_text,
            &format!("{palette_name}: selected list row label"),
        );
    }

    assert!(
        failures.is_empty(),
        "hovered unselected list row failures:\n{}",
        failures.join("\n"),
    );
}

#[test]
fn hovered_unselected_tree_row_keeps_window_surface_outline_and_window_text() {
    let mut failures = Vec::new();
    for (palette_name, roles) in all_palettes() {
        let tree_slot: Slot<Entity<TestTree>> = Rc::default();
        let ts = tree_slot.clone();

        let mut harness =
            SceneHarness::open_forced(roles, size(px(520.), px(260.)), move |bounds, _, cx| {
                let tree = ts
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            let root = TreeNode {
                                id: 1,
                                label: "Root Branch".into(),
                                data: (),
                                children: TreeChildren::Loaded(vec![
                                    TreeNode {
                                        id: 2,
                                        label: "Branch Alpha".into(),
                                        data: (),
                                        children: TreeChildren::Loaded(vec![TreeNode {
                                            id: 4,
                                            label: "Leaf Gamma".into(),
                                            data: (),
                                            children: TreeChildren::Leaf,
                                        }]),
                                    },
                                    TreeNode {
                                        id: 3,
                                        label: "Child Beta".into(),
                                        data: (),
                                        children: TreeChildren::Leaf,
                                    },
                                ]),
                            };
                            let mut tv = TreeView::new("fc-hover-tree", vec![root], cx)
                                .unwrap()
                                .with_selection_mode(TreeSelectionMode::Single);
                            tv.expand(&1, cx);
                            tv
                        })
                    })
                    .clone();

                v_flex()
                    .size_full()
                    .items_start()
                    .child(probe_box(
                        bounds,
                        "tree",
                        div().w(px(320.)).h(px(200.)).child(tree),
                    ))
                    .into_any_element()
            });

        let window_bg = role_bytes(roles, RoleSlot::Window);
        let window_text = role_bytes(roles, RoleSlot::WindowText);
        let highlight = role_bytes(roles, RoleSlot::Highlight);
        let highlight_text = role_bytes(roles, RoleSlot::HighlightText);

        let resting = harness.draw();
        let tree_box = harness.box_bounds("tree");
        let tree_row_band = |scene: &SceneSnapshot, label: &str| {
            let text_center = scene.text_bounds(label).center();
            scene
                .quads
                .iter()
                .filter(|q| {
                    q.bounds.contains(&text_center)
                        && q.bounds.left() >= tree_box.left() - px(1.)
                        && q.bounds.right() <= tree_box.right() + px(1.)
                        && q.bounds.size.width >= tree_box.size.width - px(4.)
                        && q.bounds.size.height < tree_box.size.height - px(4.)
                })
                .min_by(|a, b| {
                    a.bounds
                        .size
                        .height
                        .as_f32()
                        .total_cmp(&b.bounds.size.height.as_f32())
                })
                .unwrap_or_else(|| {
                    panic!(
                        "{palette_name}: expected painted TreeView row quad for {label:?} inside {tree_box:?}"
                    )
                })
                .bounds
        };

        // Select "Branch Alpha" by clicking its label (leaving it collapsed so its disclosure icon stays visible).
        let alpha_click_pt = resting.text_bounds("Branch Alpha").center();
        harness.mouse_down_at(alpha_click_pt);
        let after_select = harness.mouse_up_at(alpha_click_pt);
        let root_band = tree_row_band(&after_select, "Root Branch");
        let alpha_band = tree_row_band(&after_select, "Branch Alpha");
        let beta_band = tree_row_band(&after_select, "Child Beta");

        let check_selected_unhovered =
            |scene: &SceneSnapshot, context: &str, failures: &mut Vec<String>| {
                let sel_fills: Vec<[u8; 4]> = scene
                    .fills_in(alpha_band)
                    .into_iter()
                    .map(hsla_bytes)
                    .collect();
                if !sel_fills.contains(&highlight) {
                    failures.push(format!(
                        "{palette_name}: selected tree row ({context}) must keep Highlight ({highlight:?}) fill, got {sel_fills:?}"
                    ));
                }
                let sel_glyphs = scene.glyphs_in(alpha_band);
                if sel_glyphs.is_empty() {
                    failures.push(format!(
                        "{palette_name}: missing glyphs in selected tree row ({context})"
                    ));
                } else if let Some(bad) = sel_glyphs
                    .iter()
                    .find(|g| hsla_bytes(g.color) != highlight_text)
                {
                    failures.push(format!(
                        "{palette_name}: selected tree row ({context}) text {:?} painted {:?}, expected HighlightText={highlight_text:?}",
                        bad.text,
                        hsla_bytes(bad.color)
                    ));
                }
                let sel_icons = scene.icons_in(alpha_band);
                if sel_icons.is_empty() {
                    failures.push(format!(
                        "{palette_name}: missing disclosure icon in selected tree row ({context})"
                    ));
                } else if let Some(bad) = sel_icons
                    .iter()
                    .find(|i| hsla_bytes(i.color) != highlight_text)
                {
                    failures.push(format!(
                        "{palette_name}: selected tree row ({context}) icon {:?} painted {:?}, expected HighlightText={highlight_text:?}",
                        bad.svg_path,
                        hsla_bytes(bad.color)
                    ));
                }
                let sel_borders = scene.border_quads_in(alpha_band);
                let has_leading_border_rail = sel_borders.iter().any(|q| {
                    q.border_widths[3] >= 1.5
                        && q.border_widths[3] > q.border_widths[1]
                        && hsla_bytes(q.border_color) == highlight_text
                });
                let has_leading_quad_rail = scene.quads_in(alpha_band).into_iter().any(|q| {
                    q.solid_bg()
                        .is_some_and(|fill| hsla_bytes(fill) == highlight_text)
                        && q.bounds.size.width > px(0.)
                        && q.bounds.size.width <= px(8.)
                        && q.bounds.size.height >= alpha_band.size.height * 0.4
                        && q.bounds.left() <= alpha_band.left() + px(6.)
                });
                if !has_leading_border_rail && !has_leading_quad_rail {
                    failures.push(format!(
                        "{palette_name}: selected tree row ({context}) lost its leading selection rail (borders={sel_borders:#?})"
                    ));
                }
            };

        // Hover unselected branch ("Root Branch", with disclosure icon) and unselected leaf ("Child Beta").
        for (row_label, row_band, expect_icon) in [
            ("Root Branch", root_band, true),
            ("Child Beta", beta_band, false),
        ] {
            let hovered = harness.hover_point(row_band.center());

            // Unselected hovered row: NO Highlight fill; keeps Window surface.
            let fills: Vec<[u8; 4]> = hovered
                .fills_in(row_band)
                .into_iter()
                .map(hsla_bytes)
                .collect();
            if fills.contains(&highlight) {
                failures.push(format!(
                    "{palette_name}: hovered unselected tree row {row_label:?} must not paint Highlight ({highlight:?}) fill, got {fills:?}"
                ));
            }
            if !fills.contains(&window_bg) {
                failures.push(format!(
                    "{palette_name}: hovered unselected tree row {row_label:?} must keep Window ({window_bg:?}) surface, got {fills:?}"
                ));
            }

            // Unselected hovered row: 4-sided hover outline in WindowText.
            let borders = hovered.border_quads_in(row_band);
            if !borders
                .iter()
                .any(|q| q.has_all_borders() && hsla_bytes(q.border_color) == window_text)
            {
                failures.push(format!(
                    "{palette_name}: hovered unselected tree row {row_label:?} must paint a 4-sided WindowText ({window_text:?}) hover outline, got {borders:#?}"
                ));
            }

            // Unselected hovered row: text glyphs and (on branch rows) icons stay WindowText.
            let glyphs = hovered.glyphs_in(row_band);
            if glyphs.is_empty() {
                failures.push(format!(
                    "{palette_name}: missing glyphs in hovered unselected tree row {row_label:?}"
                ));
            } else if let Some(bad) = glyphs.iter().find(|g| hsla_bytes(g.color) != window_text) {
                failures.push(format!(
                    "{palette_name}: hovered unselected tree row {row_label:?} text {:?} painted {:?}, expected WindowText={window_text:?}",
                    bad.text,
                    hsla_bytes(bad.color)
                ));
            }
            if expect_icon {
                let icons = hovered.icons_in(row_band);
                if icons.is_empty() {
                    failures.push(format!(
                        "{palette_name}: missing disclosure icon in hovered unselected tree row {row_label:?}"
                    ));
                } else if let Some(bad) = icons.iter().find(|i| hsla_bytes(i.color) != window_text)
                {
                    failures.push(format!(
                        "{palette_name}: hovered unselected tree row {row_label:?} icon {:?} painted {:?}, expected WindowText={window_text:?}",
                        bad.svg_path,
                        hsla_bytes(bad.color)
                    ));
                }
            }

            // Selected row stays Highlight + HighlightText + rail while another row is hovered.
            check_selected_unhovered(
                &hovered,
                &format!("while hovering {row_label:?}"),
                &mut failures,
            );
        }

        // Hover selected "Branch Alpha": stays Highlight + HighlightText (label & icon) + rail + HighlightText outline.
        let hovered_selected = harness.hover_point(alpha_band.center());
        check_hovered_selected_rail_and_outline(
            &hovered_selected,
            alpha_band,
            roles,
            true,
            true,
            &format!("{palette_name}: hovered selected TreeView branch row"),
            &mut failures,
        );
    }

    assert!(
        failures.is_empty(),
        "hovered unselected tree row failures:\n{}",
        failures.join("\n"),
    );
}

type ColorBytes = [u8; 4];
type BorderSummary = (ColorBytes, [f32; 4]);
type TreeSlot = Slot<Entity<TestTree>>;
type TreeRowFixture = (
    SceneHarness,
    Bounds<Pixels>,
    Bounds<Pixels>,
    Bounds<Pixels>,
    Bounds<Pixels>,
);

fn summarize_borders(borders: &[&PaintedQuad]) -> Vec<BorderSummary> {
    borders
        .iter()
        .map(|q| (hsla_bytes(q.border_color), q.border_widths))
        .collect()
}

fn open_forced_tree_with_selected_branch(roles: Roles, palette_name: &str) -> TreeRowFixture {
    let tree_slot: TreeSlot = Rc::default();
    let ts = tree_slot.clone();

    let mut harness =
        SceneHarness::open_forced(roles, size(px(520.), px(260.)), move |bounds, _, cx| {
            let tree = ts
                .borrow_mut()
                .get_or_insert_with(|| {
                    cx.new(|cx| {
                        let root = TreeNode {
                            id: 1,
                            label: "Root Branch".into(),
                            data: (),
                            children: TreeChildren::Loaded(vec![
                                TreeNode {
                                    id: 2,
                                    label: "Branch Alpha".into(),
                                    data: (),
                                    children: TreeChildren::Loaded(vec![TreeNode {
                                        id: 4,
                                        label: "Leaf Gamma".into(),
                                        data: (),
                                        children: TreeChildren::Leaf,
                                    }]),
                                },
                                TreeNode {
                                    id: 3,
                                    label: "Child Beta".into(),
                                    data: (),
                                    children: TreeChildren::Leaf,
                                },
                            ]),
                        };
                        let mut tv = TreeView::new("fc-press-tree", vec![root], cx)
                            .unwrap()
                            .with_selection_mode(TreeSelectionMode::Single);
                        tv.expand(&1, cx);
                        tv
                    })
                })
                .clone();

            v_flex()
                .size_full()
                .items_start()
                .child(probe_box(
                    bounds,
                    "tree",
                    div().w(px(320.)).h(px(200.)).child(tree),
                ))
                .into_any_element()
        });

    let resting = harness.draw();
    let tree_box = harness.box_bounds("tree");
    let row_band = |scene: &SceneSnapshot, label: &str| {
        let text_center = scene.text_bounds(label).center();
        scene
            .quads
            .iter()
            .filter(|q| {
                q.bounds.contains(&text_center)
                    && q.bounds.left() >= tree_box.left() - px(1.)
                    && q.bounds.right() <= tree_box.right() + px(1.)
                    && q.bounds.size.width >= tree_box.size.width - px(4.)
                    && q.bounds.size.height < tree_box.size.height - px(4.)
            })
            .min_by(|a, b| {
                a.bounds
                    .size
                    .height
                    .as_f32()
                    .total_cmp(&b.bounds.size.height.as_f32())
            })
            .unwrap_or_else(|| {
                panic!(
                    "{palette_name}: expected painted TreeView row quad for {label:?} inside {tree_box:?}"
                )
            })
            .bounds
    };

    // Select "Branch Alpha" by clicking its label (leaving it collapsed so its disclosure icon stays visible).
    let alpha_click_pt = resting.text_bounds("Branch Alpha").center();
    harness.mouse_down_at(alpha_click_pt);
    let after_select = harness.mouse_up_at(alpha_click_pt);
    let root_band = row_band(&after_select, "Root Branch");
    let alpha_band = row_band(&after_select, "Branch Alpha");
    let beta_band = row_band(&after_select, "Child Beta");
    (harness, tree_box, root_band, alpha_band, beta_band)
}

fn check_selected_tree_row_keeps_highlight_and_rail(
    scene: &SceneSnapshot,
    selected_band: Bounds<Pixels>,
    roles: Roles,
    context: &str,
    failures: &mut Vec<String>,
) {
    let highlight = role_bytes(roles, RoleSlot::Highlight);
    let highlight_text = role_bytes(roles, RoleSlot::HighlightText);

    let fills: Vec<ColorBytes> = scene
        .fills_in(selected_band)
        .into_iter()
        .map(hsla_bytes)
        .collect();
    if !fills.contains(&highlight) {
        failures.push(format!(
            "{context}: selected tree row must keep Highlight ({highlight:?}) fill, got {fills:?}"
        ));
    }

    let glyphs = scene.glyphs_in(selected_band);
    if glyphs.is_empty() {
        failures.push(format!("{context}: missing glyphs in selected tree row"));
    } else if let Some(bad) = glyphs
        .iter()
        .find(|g| hsla_bytes(g.color) != highlight_text)
    {
        failures.push(format!(
            "{context}: selected tree row text {:?} painted {:?}, expected HighlightText={highlight_text:?}",
            bad.text,
            hsla_bytes(bad.color),
        ));
    }

    let icons = scene.icons_in(selected_band);
    if icons.is_empty() {
        failures.push(format!(
            "{context}: missing disclosure icon in selected tree row"
        ));
    } else if let Some(bad) = icons.iter().find(|i| hsla_bytes(i.color) != highlight_text) {
        failures.push(format!(
            "{context}: selected tree row icon {:?} painted {:?}, expected HighlightText={highlight_text:?}",
            bad.svg_path,
            hsla_bytes(bad.color),
        ));
    }

    let borders = scene.border_quads_in(selected_band);
    let has_leading_border_rail = borders.iter().any(|q| {
        q.border_widths[3] >= 1.5
            && q.border_widths[3] > q.border_widths[1]
            && hsla_bytes(q.border_color) == highlight_text
    });
    let has_leading_quad_rail = scene.quads_in(selected_band).into_iter().any(|q| {
        q.solid_bg()
            .is_some_and(|fill| hsla_bytes(fill) == highlight_text)
            && q.bounds.size.width > px(0.)
            && q.bounds.size.width <= px(8.)
            && q.bounds.size.height >= selected_band.size.height * 0.4
            && q.bounds.left() <= selected_band.left() + px(6.)
    });
    if !has_leading_border_rail && !has_leading_quad_rail {
        failures.push(format!(
            "{context}: selected tree row lost its leading selection rail (borders={:?})",
            summarize_borders(&borders),
        ));
    }
}

fn check_unselected_tree_row_window_surface_and_text(
    scene: &SceneSnapshot,
    row_band: Bounds<Pixels>,
    roles: Roles,
    expect_icon: bool,
    context: &str,
    failures: &mut Vec<String>,
) {
    let window_bg = role_bytes(roles, RoleSlot::Window);
    let window_text = role_bytes(roles, RoleSlot::WindowText);
    let highlight = role_bytes(roles, RoleSlot::Highlight);

    let fills: Vec<ColorBytes> = scene
        .fills_in(row_band)
        .into_iter()
        .map(hsla_bytes)
        .collect();
    if fills.contains(&highlight) {
        failures.push(format!(
            "{context}: unselected tree row must not paint Highlight ({highlight:?}) fill, got {fills:?}"
        ));
    }
    if !fills.contains(&window_bg) {
        failures.push(format!(
            "{context}: unselected tree row must keep Window ({window_bg:?}) surface, got {fills:?}"
        ));
    }

    let glyphs = scene.glyphs_in(row_band);
    if glyphs.is_empty() {
        failures.push(format!("{context}: missing glyphs in unselected tree row"));
    } else if let Some(bad) = glyphs.iter().find(|g| hsla_bytes(g.color) != window_text) {
        failures.push(format!(
            "{context}: unselected tree row text {:?} painted {:?}, expected WindowText={window_text:?}",
            bad.text,
            hsla_bytes(bad.color),
        ));
    }

    if expect_icon {
        let icons = scene.icons_in(row_band);
        if icons.is_empty() {
            failures.push(format!(
                "{context}: missing disclosure icon in unselected tree row"
            ));
        } else if let Some(bad) = icons.iter().find(|i| hsla_bytes(i.color) != window_text) {
            failures.push(format!(
                "{context}: unselected tree row icon {:?} painted {:?}, expected WindowText={window_text:?}",
                bad.svg_path,
                hsla_bytes(bad.color),
            ));
        }
    }
}

#[test]
fn pressed_unselected_tree_row_keeps_window_surface_window_text_pressed_edge_and_outline() {
    let mut failures = Vec::new();
    for (palette_name, roles) in all_palettes() {
        let window_text = role_bytes(roles, RoleSlot::WindowText);
        let highlight_text = role_bytes(roles, RoleSlot::HighlightText);

        for (row_label, expect_icon) in [("Root Branch", true), ("Child Beta", false)] {
            let (mut harness, _tree_box, root_band, alpha_band, beta_band) =
                open_forced_tree_with_selected_branch(roles, palette_name);
            let row_band = if expect_icon { root_band } else { beta_band };

            let hovered = harness.hover_point(row_band.center());
            let hover_sigs = border_signatures(&hovered, row_band);

            // Mouse down without release on an unselected tree row.
            let pressed = harness.mouse_down_at(row_band.center());
            let ctx = format!("{palette_name}: pressed (mouse down without up) {row_label:?}");
            check_unselected_tree_row_window_surface_and_text(
                &pressed,
                row_band,
                roles,
                expect_icon,
                &ctx,
                &mut failures,
            );

            let borders = pressed.border_quads_in(row_band);
            if !borders
                .iter()
                .any(|q| q.has_all_borders() && hsla_bytes(q.border_color) == window_text)
            {
                failures.push(format!(
                    "{ctx}: expected a 4-sided WindowText ({window_text:?}) outline during press, got {:?}",
                    summarize_borders(&borders),
                ));
            }
            if borders
                .iter()
                .any(|q| hsla_bytes(q.border_color) != window_text)
            {
                failures.push(format!(
                    "{ctx}: pressed unselected row border must be WindowText ({window_text:?}), got {:?}",
                    summarize_borders(&borders),
                ));
            }
            let press_sigs = border_signatures(&pressed, row_band);
            if press_sigs == hover_sigs {
                failures.push(format!(
                    "{ctx}: pressed edge ({press_sigs:?}) must differ from hover outline ({hover_sigs:?})"
                ));
            }
            if !borders.iter().any(|q| q.max_border_width() >= 2.0) {
                failures.push(format!(
                    "{ctx}: expected a >= 2px pressed edge during mouse down, got {:?}",
                    summarize_borders(&borders),
                ));
            }

            // Selected row ("Branch Alpha") keeps Highlight + HighlightText + rail while another row is pressed.
            check_selected_tree_row_keeps_highlight_and_rail(
                &pressed,
                alpha_band,
                roles,
                &format!("{palette_name}: while pressing unselected {row_label:?}"),
                &mut failures,
            );
        }

        // Pressing the already-selected row keeps Highlight + HighlightText + leading rail + pressed edge.
        let (mut harness, _tree_box, _root_band, alpha_band, _beta_band) =
            open_forced_tree_with_selected_branch(roles, palette_name);
        let hovered_sel = harness.hover_point(alpha_band.center());
        let hover_sel_sigs = border_signatures(&hovered_sel, alpha_band);
        let pressed_sel = harness.mouse_down_at(alpha_band.center());
        check_selected_tree_row_keeps_highlight_and_rail(
            &pressed_sel,
            alpha_band,
            roles,
            &format!("{palette_name}: pressing selected Branch Alpha"),
            &mut failures,
        );
        let sel_borders = pressed_sel.border_quads_in(alpha_band);
        if !sel_borders
            .iter()
            .any(|q| q.has_all_borders() && hsla_bytes(q.border_color) == highlight_text)
        {
            failures.push(format!(
                "{palette_name}: pressed selected row must keep 4-sided HighlightText ({highlight_text:?}) outline, got {:?}",
                summarize_borders(&sel_borders),
            ));
        }
        let press_sel_sigs = border_signatures(&pressed_sel, alpha_band);
        if press_sel_sigs == hover_sel_sigs {
            failures.push(format!(
                "{palette_name}: pressed selected row edge ({press_sel_sigs:?}) must differ from hover outline ({hover_sel_sigs:?})"
            ));
        }
    }

    assert!(
        failures.is_empty(),
        "pressed unselected tree row failures:\n{}",
        failures.join("\n"),
    );
}

#[test]
fn cancelled_tree_row_press_keeps_window_surface_and_preserves_selection() {
    let mut failures = Vec::new();
    for (palette_name, roles) in all_palettes() {
        let window_text = role_bytes(roles, RoleSlot::WindowText);
        let outside_pt = point(px(2.), px(2.));

        for (row_label, expect_icon) in [("Root Branch", true), ("Child Beta", false)] {
            let (mut harness, tree_box, root_band, alpha_band, beta_band) =
                open_forced_tree_with_selected_branch(roles, palette_name);
            assert!(
                !tree_box.contains(&outside_pt),
                "{palette_name}: outside point must sit outside tree bounds"
            );
            let row_band = if expect_icon { root_band } else { beta_band };

            // 1. Mouse down on unselected row.
            let pressed = harness.mouse_down_at(row_band.center());
            check_unselected_tree_row_window_surface_and_text(
                &pressed,
                row_band,
                roles,
                expect_icon,
                &format!("{palette_name}: cancelled press step 1 (down) on {row_label:?}"),
                &mut failures,
            );
            check_selected_tree_row_keeps_highlight_and_rail(
                &pressed,
                alpha_band,
                roles,
                &format!("{palette_name}: cancelled press step 1 (down) on {row_label:?}"),
                &mut failures,
            );

            // 2. Drag pointer outside the row while button is still held.
            let dragged_out = drag_pointer_while_pressed(&mut harness, outside_pt);
            let drag_ctx =
                format!("{palette_name}: cancelled press step 2 (dragged out) on {row_label:?}");
            check_unselected_tree_row_window_surface_and_text(
                &dragged_out,
                row_band,
                roles,
                expect_icon,
                &drag_ctx,
                &mut failures,
            );
            let drag_borders = dragged_out.border_quads_in(row_band);
            if drag_borders
                .iter()
                .any(|q| hsla_bytes(q.border_color) != window_text)
            {
                failures.push(format!(
                    "{drag_ctx}: dragged-out unselected row border must be WindowText ({window_text:?}), got {:?}",
                    summarize_borders(&drag_borders),
                ));
            }
            check_selected_tree_row_keeps_highlight_and_rail(
                &dragged_out,
                alpha_band,
                roles,
                &drag_ctx,
                &mut failures,
            );

            // 3. Release mouse outside the row (cancelled press): returns to resting without outline; selection unchanged.
            let released = harness.mouse_up_at(outside_pt);
            let release_ctx = format!(
                "{palette_name}: cancelled press step 3 (released outside) on {row_label:?}"
            );
            check_unselected_tree_row_window_surface_and_text(
                &released,
                row_band,
                roles,
                expect_icon,
                &release_ctx,
                &mut failures,
            );
            let release_borders = released.border_quads_in(row_band);
            if !release_borders.is_empty() {
                failures.push(format!(
                    "{release_ctx}: released cancelled row must return to rest without borders, got {:?}",
                    summarize_borders(&release_borders),
                ));
            }
            check_selected_tree_row_keeps_highlight_and_rail(
                &released,
                alpha_band,
                roles,
                &release_ctx,
                &mut failures,
            );
        }
    }

    assert!(
        failures.is_empty(),
        "cancelled tree row press failures:\n{}",
        failures.join("\n"),
    );
}
