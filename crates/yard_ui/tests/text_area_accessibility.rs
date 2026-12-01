#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/text_area.rs"]
mod support;

use gpui::{
    Element, IntoElement, Render, TestAppContext,
    accesskit::{Action, Node, Role},
    point, px, size,
};
use serde_json::Value;
use std::{cell::RefCell, fs, path::PathBuf};
use support::{Fixture, NORMALIZED, RAW};

fn rendered_metadata(f: &mut Fixture) -> Node {
    // TestPlatform never activates AccessKit. Read the same Element metadata
    // that GPUI uses to construct an active adapter's node.
    let area = f.area.clone();
    let node = RefCell::new(None);
    f.cx.draw(
        point(px(0.), px(0.)),
        size(px(240.), px(140.)),
        |window, cx| {
            area.update(cx, |area, cx| {
                let element = area.render(window, cx).into_element();
                let role = element
                    .a11y_role()
                    .expect("the rendered TextArea has a role");
                assert!(
                    element.id().is_some(),
                    "the accessibility node has a stable element id"
                );
                let mut metadata = Node::new(role);
                element.write_a11y_info(&mut metadata);
                node.replace(Some(metadata));
                element
            })
        },
    );
    node.into_inner().unwrap()
}

#[gpui::test]
fn rendered_metadata_exposes_name_value_role_and_editability(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., None, false);
    f.set_text(RAW);
    let node = rendered_metadata(&mut f);
    assert_eq!(node.role(), Role::MultilineTextInput);
    assert_eq!(node.value(), Some(NORMALIZED));
    assert_eq!(node.label(), Some("Notes"));
    assert!(node.supports_action(Action::Focus));
    assert!(node.supports_action(Action::SetValue));
    assert!(!node.is_read_only());

    let mut unlabeled = Fixture::with_label(cx, 240., None, true, None);
    unlabeled.set_text(RAW);
    unlabeled.update(|area, _, cx| area.set_placeholder("A fallback name", cx));
    let node = rendered_metadata(&mut unlabeled);
    assert_eq!(node.role(), Role::MultilineTextInput);
    assert_eq!(node.label(), Some("A fallback name"));
    assert_eq!(node.value(), Some(NORMALIZED));
    assert!(node.supports_action(Action::Focus));
    assert!(!node.supports_action(Action::SetValue));
    // The positive read-only bit is applied by the synthetic-children
    // callback, which requires an active tree and a GPUI-owned builder.
    // The native test below asserts that bit using the adapter capture.
    unlabeled.update(|area, _, cx| area.set_label("New label", cx));
    assert_eq!(rendered_metadata(&mut unlabeled).label(), Some("New label"));
    assert_eq!(unlabeled.changed.get(), 1);
}

fn native_dump(file: &str) -> Value {
    let dir = std::env::var_os("TEXT_AREA_A11Y_DUMPS").expect("set TEXT_AREA_A11Y_DUMPS");
    let path = PathBuf::from(dir).join(file);
    serde_json::from_slice(&fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
#[ignore = "requires live GPUI accessibility tree dumps"]
fn native_tree_keeps_the_same_focused_multiline_node() {
    // Capture Window::debug_a11y_tree_json() for a focused TextArea with value
    // "one\ntwo". Take labelled.json and read-only.json in the same window,
    // before and after enabling read-only. For placeholder.json use a control
    // built without a label and with the same value.
    // GPUI's debug JSON omits the raw read-only flag. Capture it directly
    // from the native adapter (for example UIA Value.IsReadOnly on Windows)
    // in native-read-only.json, keyed by the same snapshot filenames.
    let native_state = native_dump("native-read-only.json");
    let mut stable_id = None;
    for (file, label, editable) in [
        ("labelled.json", "Notes", true),
        ("placeholder.json", "Write something…", true),
        ("read-only.json", "Notes", false),
    ] {
        let dump = native_dump(file);
        let nodes = dump["nodes"].as_object().expect("debug dump nodes");
        let mut areas = nodes
            .iter()
            .filter(|(_, node)| node["aria"]["role"] == "MultilineTextInput");
        let (key, node) = areas.next().expect("one multiline input node");
        assert!(areas.next().is_none());
        assert_eq!(dump["gpui_focus"], key.as_str(), "{file}");
        assert_eq!(node["aria"]["label"], label, "{file}");
        assert_eq!(node["aria"]["value"], "one\ntwo", "{file}");
        let actions = node["aria"]["on_action"]
            .as_array()
            .expect("Focus is registered");
        assert_eq!(
            actions.iter().any(|action| action == "SetValue"),
            editable,
            "{file}"
        );
        assert_eq!(
            native_state[file]["read_only"].as_bool(),
            Some(!editable),
            "{file}"
        );
        let id = node["accesskit_id"].as_str().expect("stable AccessKit id");
        if file != "placeholder.json" {
            assert_eq!(
                stable_id.get_or_insert(id.to_owned()).as_str(),
                id,
                "{file}"
            );
        }
    }
}

#[test]
#[ignore = "requires a native SetValue-capable adapter and captured action observations"]
fn native_set_value_normalizes_undoes_and_refuses_writes_in_read_only() {
    // Record set-value.json from the live fixture. Begin with "before\nwrite"
    // and a fresh undo stack. Dispatch AccessKit SetValue with support::RAW,
    // move left once, dispatch the same raw write again, then invoke Undo.
    // Enable read-only and attempt SetValue with a different value. Capture
    // each named step's value, byte caret and Changed count relative to setup.
    // Capture the platform's read-only state as `read_only` in the last step.
    let observed = native_dump("set-value.json");
    let original = "before\nwrite";
    for (step, value, caret, changed) in [
        ("write", NORMALIZED, NORMALIZED.len(), 1),
        ("equal", NORMALIZED, NORMALIZED.len() - 1, 1),
        ("undo", original, original.len(), 2),
        ("read_only", original, original.len(), 2),
    ] {
        assert_eq!(observed[step]["value"], value, "{step}");
        assert_eq!(observed[step]["caret"], caret, "{step}");
        assert_eq!(observed[step]["changed"], changed, "{step}");
    }
    assert_eq!(observed["read_only"]["read_only"], true);
}
