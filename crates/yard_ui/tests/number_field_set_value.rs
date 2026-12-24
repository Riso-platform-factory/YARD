//! `NumberField::set_value` while text is being typed (YARD#165 item 2).
//!
//! The contract (`docs/src/development/form-controls.md`, `NumberField`):
//! `set_value(v)` sets the committed value and writes the field's text only
//! when the text still equals the old formatted value. Text being typed stays,
//! and its commit on `enter` or blur wins over the value set meanwhile.
//! `set_value` never emits `Changed`, and setting the same value does not
//! notify.

#[allow(dead_code)]
#[path = "support/number_field.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/form_text.rs"]
mod form_text;

use fixture::{Event, Number, focus, open, text, type_text};
use gpui::TestAppContext;
use std::{cell::Cell, rc::Rc};
use yard_ui::NumberField;

fn font_size(cx: &mut TestAppContext, value: f64) -> Number {
    open(cx, move |window, cx| {
        NumberField::new(window, cx)
            .label("Font size")
            .range(0., 72.)
            .step(1.)
            .precision(0)
            .value(value)
    })
}

fn observe_notifications(editor: &mut Number) -> (gpui::Subscription, Rc<Cell<usize>>) {
    let count = Rc::new(Cell::new(0));
    let observed = count.clone();
    let entity = editor.entity.clone();
    let subscription = editor
        .view
        .update(|_, cx| cx.observe(&entity, move |_, _| observed.set(observed.get() + 1)));
    (subscription, count)
}

#[gpui::test]
fn set_value_keeps_text_being_typed(cx: &mut TestAppContext) {
    let mut editor = font_size(cx, 14.);
    focus(&mut editor);
    type_text(&mut editor, "20");
    assert_eq!(text(&editor), "20");
    assert_eq!(editor.read(NumberField::value), 14.);

    editor.update(|field, _, cx| field.set_value(14., cx));
    editor.draw();
    assert_eq!(text(&editor), "20");
    assert_eq!(editor.read(NumberField::value), 14.);
    assert!(editor.events().is_empty());
}

#[gpui::test]
fn set_value_with_a_new_value_updates_an_untouched_text(cx: &mut TestAppContext) {
    let mut editor = font_size(cx, 14.);
    editor.update(|field, _, cx| field.set_value(15., cx));
    editor.draw();
    assert_eq!(text(&editor), "15");
    assert_eq!(editor.read(NumberField::value), 15.);
    assert!(editor.events().is_empty());
}

#[gpui::test]
fn set_value_to_the_same_value_does_not_notify(cx: &mut TestAppContext) {
    let mut editor = font_size(cx, 14.);
    let (_subscription, count) = observe_notifications(&mut editor);
    editor.update(|field, _, cx| field.set_value(14., cx));
    assert_eq!(count.get(), 0, "untouched field set to its own value");

    focus(&mut editor);
    type_text(&mut editor, "20");
    count.set(0);
    editor.update(|field, _, cx| field.set_value(14., cx));
    assert_eq!(
        count.get(),
        0,
        "field with typed text set to its committed value"
    );
}

#[gpui::test]
fn typed_text_wins_on_blur_after_set_value(cx: &mut TestAppContext) {
    let mut editor = font_size(cx, 14.);
    focus(&mut editor);
    type_text(&mut editor, "20");
    editor.update(|field, _, cx| field.set_value(30., cx));
    editor.draw();
    assert_eq!(text(&editor), "20");
    assert_eq!(editor.read(NumberField::value), 30.);
    assert!(editor.events().is_empty());

    editor.keys("tab");
    editor
        .view
        .update(|window, _| assert!(editor.after.is_focused(window)));
    editor.draw();
    assert_eq!(editor.read(NumberField::value), 20.);
    assert_eq!(text(&editor), "20");
    assert_eq!(editor.events(), [Event::Changed(20.)]);

    let mut confirmed = font_size(cx, 14.);
    focus(&mut confirmed);
    type_text(&mut confirmed, "20");
    confirmed.update(|field, _, cx| field.set_value(30., cx));
    confirmed.draw();
    confirmed.keys("enter");
    assert_eq!(confirmed.read(NumberField::value), 20.);
    assert_eq!(text(&confirmed), "20");
    assert_eq!(
        confirmed.events(),
        [Event::Changed(20.), Event::Confirmed(20.)]
    );
}

#[gpui::test]
fn set_value_after_a_failed_parse_keeps_the_invalid_text(cx: &mut TestAppContext) {
    let mut editor = font_size(cx, 14.);
    focus(&mut editor);
    type_text(&mut editor, "abc");
    editor.update(|field, _, cx| field.set_value(5., cx));
    editor.draw();
    assert_eq!(text(&editor), "abc");
    assert_eq!(editor.read(NumberField::value), 5.);
    assert!(editor.events().is_empty());

    editor.keys("tab");
    editor
        .view
        .update(|window, _| assert!(editor.after.is_focused(window)));
    editor.draw();
    assert_eq!(text(&editor), "5");
    assert_eq!(editor.read(NumberField::value), 5.);
    assert!(editor.events().is_empty());
}
