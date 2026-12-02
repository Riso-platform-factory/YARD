use super::form_text::Editor;
use gpui::{Context, Focusable, TestAppContext, Window};
use yard_ui::{NumberField, NumberFieldEvent};

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Changed(f64),
    Confirmed(f64),
}

pub type Number = Editor<NumberField, Event>;

pub fn open(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut Context<NumberField>) -> NumberField,
) -> Number {
    let mut editor = Editor::open_with_events(cx, build, |event: &NumberFieldEvent| match event {
        NumberFieldEvent::Changed(value) => Event::Changed(*value),
        NumberFieldEvent::Confirmed(value) => Event::Confirmed(*value),
    });
    editor
        .view
        .update(|_, cx| yard_ui::bind_number_field_keys(cx));
    editor
}

pub fn focus(editor: &mut Number) {
    let input = editor.read(|field| field.input().clone());
    editor
        .view
        .update(|window, cx| input.focus_handle(cx).focus(window, cx));
    editor.draw();
}

pub fn text(editor: &Number) -> String {
    editor
        .read(|field| field.input().clone())
        .read_with(&editor.view, |input, _| input.text().to_owned())
}

pub fn type_text(editor: &mut Number, value: &str) {
    editor.shortcut("a");
    editor.keys("backspace");
    editor.view.simulate_input(value);
}
