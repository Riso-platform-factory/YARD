#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[allow(dead_code)]
#[path = "support/form_text.rs"]
mod support;

use gpui::{
    Focusable, Hsla, Modifiers, TestAppContext,
    accesskit::{Invalid, Node, Role},
    px,
};
use support::Editor;
use theme::ActiveTheme;
use yard_ui::{TextField, TextInput};

fn node(editor: &Editor<TextField>) -> Node {
    editor
        .read(|field| field.input().clone())
        .read_with(&editor.view, |input, _| input.a11y_node())
}

fn has_border(editor: &mut Editor<TextField>, color: Hsla) -> bool {
    let bounds = editor
        .view
        .debug_bounds("text-field-box")
        .unwrap()
        .dilate(px(4.));
    editor.view.update(|window, _| {
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            quad.border_color == color
                && quad.border_widths.top.as_f32() > 0.
                && bounds.contains(&quad.bounds.origin.map(|value| px(value.as_f32() / scale)))
                && bounds.contains(
                    &quad
                        .bounds
                        .bottom_right()
                        .map(|value| px(value.as_f32() / scale)),
                )
        })
    })
}

#[gpui::test]
fn field_label_focuses_its_editor_and_field_relays_editor_events(cx: &mut TestAppContext) {
    let mut editor = Editor::open(cx, |window, cx| {
        TextField::new(window, cx)
            .label("Name")
            .placeholder("Jane Doe")
            .help("As it appears on invoices")
            .max_length(3)
    });
    let inner = editor.read(|field| field.input().clone());
    let label = editor.view.debug_bounds("text-field-label").unwrap();
    let chrome = editor.view.debug_bounds("text-field-box").unwrap();
    let help = editor.view.debug_bounds("text-field-help").unwrap();
    assert!(label.bottom() <= chrome.top());
    assert!(chrome.bottom() <= help.top());
    editor
        .view
        .simulate_click(label.center(), Modifiers::default());
    editor.draw();
    let focused = editor.view.update(|window, cx| {
        assert!(inner.focus_handle(cx).is_focused(window));
        yard_ui::palette(cx).border_focused
    });
    assert!(has_border(&mut editor, focused));

    editor.update(|field, _, cx| field.set_text("old", cx));
    assert_eq!(editor.read(|field| field.text().to_owned()), "old");
    assert_eq!(
        inner.read_with(&editor.view, |input, _| input.text().to_owned()),
        "old"
    );
    assert_eq!(editor.events(), ["changed"]);
    editor.shortcut("a");
    editor.view.simulate_input("adaz");
    editor.keys("enter");
    assert_eq!(editor.read(|field| field.text().to_owned()), "ada");
    assert_eq!(
        inner.read_with(&editor.view, |input, _| input.text().to_owned()),
        "ada"
    );
    assert_eq!(
        editor.events(),
        ["changed", "changed", "changed", "changed", "confirmed"]
    );
}

#[gpui::test]
fn field_error_replaces_visible_help_and_updates_the_input_node(cx: &mut TestAppContext) {
    let mut editor = Editor::open(cx, |window, cx| {
        TextField::new(window, cx)
            .label("Name")
            .placeholder("Jane Doe")
            .help("As it appears on invoices")
    });
    let clean = node(&editor);
    assert_eq!(clean.role(), Role::TextInput);
    assert_eq!(clean.label(), Some("Name"));
    assert_eq!(clean.placeholder(), Some("Jane Doe"));
    assert_eq!(clean.description(), Some("As it appears on invoices"));
    assert_ne!(clean.invalid(), Some(Invalid::True));

    editor.update(|field, _, cx| field.set_error(Some("Required".into()), cx));
    editor.draw();
    let chrome = editor.view.debug_bounds("text-field-box").unwrap();
    let error = editor.view.debug_bounds("text-field-error").unwrap();
    assert!(chrome.bottom() <= error.top());
    assert!(editor.view.debug_bounds("text-field-help").is_none());
    let error_border = editor.view.update(|_, cx| cx.theme().status().error_border);
    assert!(has_border(&mut editor, error_border));
    let invalid = node(&editor);
    assert_eq!(
        invalid.description(),
        Some("Required. As it appears on invoices")
    );
    assert_eq!(invalid.invalid(), Some(Invalid::True));

    editor.update(|field, _, cx| field.set_error(None, cx));
    editor.draw();
    assert!(editor.view.debug_bounds("text-field-help").is_some());
    assert!(editor.view.debug_bounds("text-field-error").is_none());
    assert!(!has_border(&mut editor, error_border));
    let restored = node(&editor);
    assert_eq!(restored.description(), Some("As it appears on invoices"));
    assert_ne!(restored.invalid(), Some(Invalid::True));
}

#[gpui::test]
fn field_builders_and_setters_forward_modes_to_the_inner_input(cx: &mut TestAppContext) {
    let mut editor = Editor::open(cx, |window, cx| {
        TextField::new(window, cx)
            .label("Password")
            .masked(true)
            .disabled(true)
            .read_only(true)
    });
    editor.update(|field, _, cx| field.set_text("a👩🏽‍💻", cx));
    editor.draw();
    let initial = node(&editor);
    assert_eq!(initial.role(), Role::PasswordInput);
    assert_eq!(initial.value(), Some("••"));
    assert!(initial.is_disabled());
    assert!(initial.is_read_only());

    editor.update(|field, _, cx| field.set_disabled(false, cx));
    editor.draw();
    let read_only = node(&editor);
    assert!(!read_only.is_disabled());
    assert!(read_only.is_read_only());

    editor.update(|field, _, cx| field.set_read_only(false, cx));
    editor.draw();
    assert!(!node(&editor).is_read_only());
    let inner = editor.read(|field| field.input().clone());
    editor
        .view
        .update(|window, cx| inner.focus_handle(cx).focus(window, cx));
    editor.draw();
    editor.view.simulate_input("z");
    assert_eq!(editor.read(|field| field.text().to_owned()), "a👩🏽‍💻z");
}

#[gpui::test]
fn only_the_text_field_box_paints_a_keyboard_focus_border(cx: &mut TestAppContext) {
    let mut editor = Editor::open(cx, |window, cx| TextField::new(window, cx).label("Name"));
    editor.keys("tab");
    editor.keys("left");
    editor.draw();
    let inner = editor.read(|field| field.input().clone());
    editor
        .view
        .update(|window, cx| assert!(inner.focus_handle(cx).is_focused(window)));
    support::assert_one_field_focus_border(&mut editor.view);
}

#[gpui::test]
fn text_input_without_label_or_placeholder_has_no_accessible_name(cx: &mut TestAppContext) {
    let mut editor = Editor::open(cx, TextInput::new);
    let tree = a11y::draw_tree(&mut editor.view);
    assert_eq!(a11y::find_by_role(&tree, Role::TextInput).1.label(), None);
}
