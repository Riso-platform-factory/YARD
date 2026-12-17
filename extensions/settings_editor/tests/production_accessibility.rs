#[path = "support/structured_schema.rs"]
mod schema;
#[path = "support/contracts.rs"]
mod support;
use gpui::{
    Role, TestAppContext,
    accesskit::{Invalid, Live, TreeUpdate},
};
use support::Fixture;

// Required doc-hidden yard_ui seams (not synthetic Settings snapshots):
// pub fn debug_enable_production_a11y(window: &mut gpui::Window, cx: &mut gpui::App);
// pub fn debug_take_production_a11y_updates(window: &mut gpui::Window,
//     cx: &mut gpui::App) -> Vec<gpui::accesskit::TreeUpdate>;
// Record the payload yard_ui hands to GPUI, including transient polite/off frames.
fn enable(f: &mut Fixture) {
    f.visual.update(yard_ui::debug_enable_production_a11y);
    f.draw();
}
fn updates(f: &mut Fixture) -> Vec<TreeUpdate> {
    f.visual.update(yard_ui::debug_take_production_a11y_updates)
}
fn tree(f: &mut Fixture) -> TreeUpdate {
    updates(f)
        .pop()
        .expect("actual production update after draw")
}
fn focused_control(f: &mut Fixture, name: &str, selector: &'static str) {
    f.visual.update(|window, cx| {
        let focus = settings_editor::debug_control_focus(window, cx, selector)
            .expect("rendered field control focus handle");
        assert!(
            focus.is_focused(window),
            "native focus belongs to {selector}"
        );
    });
    let tree = tree(f);
    let role = match selector {
        "add:sample.colours" => Role::Button,
        "field:language.locale" => Role::ComboBox,
        _ => Role::TextInput,
    };
    // TODO(a11y-headless-capture): also compare this production identity with GPUI's tree focus.
    // https://github.com/Riso-platform-factory/YARD/issues/82
    let id = support::control_at(f, &tree, selector, name, role);
    let node = &tree
        .nodes
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .unwrap()
        .1;
    assert_eq!(node.label(), Some(name));
    assert_eq!(node.role(), role);
    assert_eq!(node.invalid(), None);
    if name == "Folders" {
        assert_eq!(node.description(), Some(support::HELP));
        assert!(node.text_selection().is_some());
        for child in node.children() {
            assert!(
                tree.nodes
                    .iter()
                    .any(|(id, n)| id == child && n.role() == Role::TextRun)
            );
        }
        assert!(!node.children().is_empty());
    } else if name == "Locale" {
        assert_eq!(
            node.description(),
            Some("Choose the language used in the interface.")
        );
    }
    // TODO(a11y-headless-capture): restore the window root and focused-control reachability assertion when GPUI exposes its assembled parent links.
    // https://github.com/Riso-platform-factory/YARD/issues/82
}

#[gpui::test]
fn list_reset_restores_focus_to_a_rendered_field_control(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample":{"folders":["override"]}}"#);
    enable(&mut f);
    f.open();
    f.click("settings-nav:app:sample");
    f.click("reset:sample.folders");
    focused_control(&mut f, "Folders", "item:sample.folders:0");
}
#[gpui::test]
fn map_reset_restores_focus_to_a_rendered_field_control(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample":{"colours":{"override":"blue"}}}"#);
    enable(&mut f);
    f.open();
    f.click("settings-nav:app:sample");
    f.click("reset:sample.colours");
    // The default map is empty: Add is the real control in this field.
    focused_control(&mut f, "Add", "add:sample.colours");
}
#[gpui::test]
fn language_reset_restores_focus_to_its_rendered_combobox(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"language":{"locale":"en"}}"#);
    enable(&mut f);
    f.open();
    f.click("settings-nav:general");
    f.click("reset:language.locale");
    focused_control(&mut f, "Locale", "field:language.locale");
}
#[gpui::test]
fn keyboard_field_repair_restores_focus_after_the_repair_button_disappears(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::new(cx, r#"{"sample":{"folders":42}}"#);
    enable(&mut f);
    f.open();
    f.click("settings-nav:app:sample");
    f.focus("repair-field:sample.folders");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert!(f.json()["sample"].get("folders").is_none());
    assert!(
        f.visual
            .debug_bounds("repair-field:sample.folders")
            .is_none()
    );
    focused_control(&mut f, "Folders", "item:sample.folders:0");
}
#[gpui::test]
fn refused_enum_marks_the_production_dropdown_invalid_and_describes_the_error(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::with(cx, "{}", schema::register);
    enable(&mut f);
    f.open();
    f.click("settings-nav:app:schema_probe");
    let before = f.bytes();
    for _ in 0..8 {
        let target = f
            .visual
            .debug_bounds("item:schema_probe.modes:0")
            .expect("Modes dropdown");
        let viewport = f.visual.update(|window, _| window.viewport_size());
        if target.top() >= gpui::px(40.) && target.bottom() <= viewport.height - gpui::px(20.) {
            break;
        }
        f.visual.simulate_event(gpui::ScrollEvent {
            position: gpui::point(target.center().x, viewport.height / 2.),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-200.))),
            ..Default::default()
        });
        f.draw();
    }
    f.click("item:schema_probe.modes:0");
    f.click("MENU_ITEM-refused");
    assert_eq!(f.bytes(), before);
    let tree = tree(&mut f);
    let dropdown = tree
        .nodes
        .iter()
        .map(|(_, n)| n)
        .find(|n| n.role() == Role::ComboBox && n.label() == Some("Modes"))
        .expect("actual enum Dropdown");
    assert_eq!(dropdown.invalid(), Some(Invalid::True));
    assert!(
        dropdown
            .description()
            .unwrap_or_default()
            .contains("Choose an allowed mode.")
    );
}
#[gpui::test]
fn production_language_combobox_carries_its_help(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, "{}");
    enable(&mut f);
    f.open();
    f.click("settings-nav:general");
    let tree = tree(&mut f);
    let dropdown = tree
        .nodes
        .iter()
        .map(|(_, n)| n)
        .find(|n| n.role() == Role::ComboBox && n.label() == Some("Locale"))
        .expect("actual Language Dropdown");
    assert_eq!(
        dropdown.description(),
        Some("Choose the language used in the interface.")
    );
}
#[gpui::test]
fn production_nested_controls_have_distinct_property_names(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", schema::register);
    enable(&mut f);
    f.open();
    f.click("settings-nav:app:schema_probe");
    let tree = tree(&mut f);
    for name in ["Width", "Height", "Caption"] {
        assert!(
            tree.nodes
                .iter()
                .any(|(_, n)| n.role() == Role::TextInput && n.label() == Some(name)),
            "missing distinct production control {name}: {tree:?}"
        );
    }
}
#[gpui::test]
fn feedback_publishes_one_polite_update_then_turns_live_off(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample":{"greeting":"PRIVATE_RESET_VALUE"}}"#);
    enable(&mut f);
    f.open();
    f.click("settings-nav:app:sample");
    updates(&mut f);
    f.click("reset:sample.greeting");
    let published = updates(&mut f);
    let messages: Vec<_> = published
        .iter()
        .flat_map(|t| &t.nodes)
        .filter(|(_, n)| n.live() == Some(Live::Polite))
        .filter(|(_, n)| n.label() == Some("Greeting reset to default"))
        .collect();
    assert_eq!(
        messages.len(),
        1,
        "one actual native live-region publication"
    );
    let id = messages[0].0;
    let reset_frame = published
        .iter()
        .position(|t| {
            t.nodes
                .iter()
                .any(|(candidate, n)| *candidate == id && n.live() == Some(Live::Polite))
        })
        .unwrap();
    assert!(!format!("{:?}", &published[reset_frame..]).contains("PRIVATE_RESET_VALUE"));
    assert!(
        published
            .iter()
            .flat_map(|t| &t.nodes)
            .any(|(candidate, n)| *candidate == id && n.live() == Some(Live::Off))
    );
    for (_, node) in published
        .iter()
        .flat_map(|t| &t.nodes)
        .filter(|(_, n)| n.live().is_some())
    {
        assert!(!format!("{node:?}").contains("PRIVATE_RESET_VALUE"));
    }
    // Pointer-down can still render the saved value in its editable input.
    // After the reset has rendered, no node may retain that value.
    assert!(!format!("{:?}", published.last().unwrap()).contains("PRIVATE_RESET_VALUE"));
    f.draw();
    let redraws = updates(&mut f);
    assert!(!format!("{redraws:?}").contains("PRIVATE_RESET_VALUE"));
    assert!(
        redraws
            .iter()
            .flat_map(|t| &t.nodes)
            .all(|(_, n)| n.live() != Some(Live::Polite))
    );
}

#[gpui::test]
fn recording_is_explicit_and_drain_consumes_frames(cx: &mut TestAppContext) {
    let mut f = Fixture::without_recording(cx);
    f.open();
    f.click("settings-nav:app:sample");
    assert!(updates(&mut f).is_empty());
    assert!(
        f.visual
            .update(|w, cx| yard_ui::debug_production_a11y_snapshot(w, cx))
            .nodes
            .is_empty()
    );
    f.draw();
    assert!(updates(&mut f).is_empty());
    enable(&mut f);
    assert!(
        !updates(&mut f).is_empty(),
        "positive control: recording sees the same Settings page"
    );
    assert!(updates(&mut f).is_empty(), "drain consumes frames");
}
#[gpui::test]
fn production_payload_contains_page_heading_and_labeled_field_groups(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, "{}");
    f.open();
    f.click("settings-nav:app:sample");
    let frames = updates(&mut f);
    let nodes: Vec<_> = frames
        .iter()
        .flat_map(|frame| &frame.nodes)
        .map(|(_, node)| node)
        .collect();
    assert!(
        nodes
            .iter()
            .any(|n| n.role() == Role::Heading && n.label() == Some("Sample"))
    );
    for label in ["Folders", "Colours", "Switches", "Greeting"] {
        assert!(
            nodes
                .iter()
                .any(|n| n.role() == Role::Group && n.label() == Some(label)),
            "missing field Group {label}"
        );
    }
}
