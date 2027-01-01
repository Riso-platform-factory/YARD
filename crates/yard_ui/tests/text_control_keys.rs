#[allow(dead_code)]
#[path = "support/form_text.rs"]
mod support;

use gpui::{EntityInputHandler, Focusable, KeyBinding, Render, TestAppContext};
use support::{Editor, NextField};
use yard_ui::{TextInput, bind_text_area_keys};

fn check_parent_bindings<E: Render + Focusable + EntityInputHandler>(
    mut editor: Editor<E>,
    keys: &[&'static str],
) {
    editor.view.update(|_, cx| {
        cx.bind_keys(
            keys.iter()
                .map(|key| KeyBinding::new(key, NextField, Some("FormTextTest"))),
        );
    });
    editor.update(|field, window, cx| {
        field.replace_text_in_range(None, "abc", window, cx);
        field.set_selected_text_range(1..1, window, cx);
    });
    assert_eq!(editor.events(), ["changed"]);
    for key in keys {
        editor.update(|field, window, cx| field.focus_handle(cx).focus(window, cx));
        editor.draw();
        editor.keys(key);
        assert!(
            editor
                .view
                .update(|window, _| editor.after.is_focused(window)),
            "the parent should handle {key}"
        );
        assert_eq!(editor.events(), ["changed"], "{key}");
        let selection = editor.update(|field, window, cx| {
            field.selected_text_range(false, window, cx).unwrap().range
        });
        assert_eq!(selection, 1..1, "{key}");
    }
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn single_line_input_leaves_vertical_control_keys_to_the_parent(cx: &mut TestAppContext) {
    let input = Editor::open(cx, TextInput::new);
    cx.update(bind_text_area_keys);
    check_parent_bindings(input, &["ctrl-p", "ctrl-n"]);
}

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn both_fields_leave_macos_control_keys_to_the_application(cx: &mut TestAppContext) {
    let keys = &[
        "ctrl-p", "ctrl-n", "ctrl-h", "ctrl-k", "ctrl-d", "ctrl-b", "ctrl-f",
    ];
    let mut app = cx.new_app();
    check_parent_bindings(Editor::open(&mut app, TextInput::new), keys);
    let area = Editor::open(cx, yard_ui::TextArea::new);
    cx.update(bind_text_area_keys);
    check_parent_bindings(area, keys);
}
