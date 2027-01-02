#![cfg(feature = "test-support")]

#[path = "support/forced_colors.rs"]
mod support;

use gpui::{AppContext, Bounds, Focusable, Keystroke, Pixels, point, px, size};
use support::{RoleSlot, SENTINELS, SceneHarness, SceneSnapshot, hsla_bytes, role_bytes};
use theme::ActiveTheme;
use yard_ui::{Picker, PickerItem};

fn row_box(scene: &SceneSnapshot, label: &str) -> Bounds<Pixels> {
    let glyphs: Vec<_> = scene.glyphs.iter().filter(|g| g.text == label).collect();
    assert!(!glyphs.is_empty(), "expected painted glyphs for {label:?}");
    let left = glyphs
        .iter()
        .map(|g| g.bounds.left())
        .fold(Pixels::MAX, Pixels::min);
    let top = glyphs
        .iter()
        .map(|g| g.bounds.top())
        .fold(Pixels::MAX, Pixels::min);
    let right = glyphs
        .iter()
        .map(|g| g.bounds.right())
        .fold(Pixels::MIN, Pixels::max);
    let bottom = glyphs
        .iter()
        .map(|g| g.bounds.bottom())
        .fold(Pixels::MIN, Pixels::max);
    Bounds::from_corners(point(left, top - px(1.)), point(right, bottom + px(6.)))
}

#[test]
fn marks_underline_with_row_text_color_in_forced_colors_and_use_accent_without_underline_otherwise()
{
    let selected_label = "alpha middle one";
    let unselected_label = "beta middle two";
    let picker_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = picker_slot.clone();

    let mut harness =
        SceneHarness::open_forced(SENTINELS, size(px(480.), px(280.)), move |_, window, cx| {
            let picker = slot
                .borrow_mut()
                .get_or_insert_with(|| {
                    cx.new(|cx| {
                        Picker::new(
                            vec![
                                PickerItem::new(selected_label),
                                PickerItem::new(unselected_label),
                            ],
                            window,
                            cx,
                        )
                        .label("Search")
                    })
                })
                .clone();
            gpui::IntoElement::into_any_element(picker)
        });

    let picker = picker_slot
        .borrow()
        .clone()
        .expect("picker created during initial draw");
    let os = harness.cx.update(|cx| cx.platform_info().os);
    harness.update_window(|window, cx| {
        window.focus(&picker.focus_handle(cx), cx);
        for ch in "mid".chars() {
            let keystroke = Keystroke::parse_with_os(&ch.to_string(), os)
                .expect("valid keystroke")
                .with_simulated_ime();
            window.dispatch_keystroke(keystroke, cx);
        }
    });
    let forced_scene = harness.settle();

    let highlight_text = role_bytes(SENTINELS, RoleSlot::HighlightText);
    let window_text = role_bytes(SENTINELS, RoleSlot::WindowText);
    for (label, expected_text_color, role_name) in [
        (selected_label, highlight_text, "selected row"),
        (unselected_label, window_text, "unselected row"),
    ] {
        let region = row_box(&forced_scene, label);
        let glyphs: Vec<_> = forced_scene
            .glyphs
            .iter()
            .filter(|g| g.text == label)
            .collect();
        assert!(
            glyphs
                .iter()
                .all(|g| hsla_bytes(g.color) == expected_text_color),
            "in forced colors, {role_name} glyphs must keep the row text color ({expected_text_color:?})"
        );
        let underlines: Vec<_> = forced_scene
            .underlines_in(region)
            .into_iter()
            .filter(|u| !u.wavy && u.thickness > 0.0 && u.bounds.size.width > px(0.))
            .collect();
        assert!(
            !underlines.is_empty(),
            "in forced colors, {role_name} must underline matched characters in {region:?}"
        );
        assert!(
            underlines
                .iter()
                .all(|u| hsla_bytes(u.color) == expected_text_color),
            "in forced colors, {role_name} underline must use the row text color: {underlines:?}"
        );
    }

    // Without forced colors, marks use the accent color and paint no underline.
    harness.disable_forced_colors();
    let normal_scene = harness.settle();
    let accent = harness
        .cx
        .update(|cx| hsla_bytes(cx.theme().colors().text_accent));
    for (label, role_name) in [
        (selected_label, "selected row"),
        (unselected_label, "unselected row"),
    ] {
        let region = row_box(&normal_scene, label);
        let underlines: Vec<_> = normal_scene
            .underlines_in(region)
            .into_iter()
            .filter(|u| !u.wavy && u.thickness > 0.0 && u.bounds.size.width > px(0.))
            .collect();
        assert!(
            underlines.is_empty(),
            "without forced colors, {role_name} must not underline matched characters: {underlines:?}"
        );
        let glyphs: Vec<_> = normal_scene
            .glyphs
            .iter()
            .filter(|g| g.text == label)
            .collect();
        assert!(
            glyphs.iter().any(|g| hsla_bytes(g.color) == accent),
            "without forced colors, {role_name} must draw matched characters in the accent color"
        );
        assert!(
            glyphs.iter().any(|g| hsla_bytes(g.color) != accent),
            "without forced colors, {role_name} must keep unmarked characters in the normal text color"
        );
    }
}
