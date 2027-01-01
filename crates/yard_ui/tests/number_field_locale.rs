#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[allow(dead_code)]
#[path = "support/number_field.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/form_text.rs"]
mod form_text;
#[allow(dead_code)]
#[path = "support/text_area_text_system.rs"]
mod text_system;

use fixture::{focus, open, text, type_text};
use gpui::{
    TestAppContext,
    accesskit::{Action, ActionData, Role},
};
use yard_ui::NumberField;

fn locale(cx: &mut TestAppContext, name: &str) {
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some(name));
    });
}

#[gpui::test]
fn comma_locale_formats_and_commits_decimal_without_grouping(cx: &mut TestAppContext) {
    locale(cx, "vi");
    let mut editor = open(cx, |window, cx| {
        NumberField::new(window, cx)
            .range(-2000., 2000.)
            .precision(2)
            .value(1234.5)
    });
    assert_eq!(text(&editor), "1234,50");
    focus(&mut editor);
    type_text(&mut editor, "-12,75");
    assert_eq!(text(&editor), "-12,75", "edit buffer is preserved");
    editor.keys("enter");
    assert_eq!(editor.read(NumberField::value), -12.75);
    assert_eq!(text(&editor), "-12,75");
    for invalid in ["1.234,50", "1,234.50", "1,2,3"] {
        type_text(&mut editor, invalid);
        editor.keys("enter");
        assert_eq!(editor.read(NumberField::value), -12.75, "{invalid}");
    }
}

#[gpui::test]
fn comma_locale_setvalue_accepts_text_and_numeric_accessibility_values(cx: &mut TestAppContext) {
    locale(cx, "vi");
    let mut editor = open(cx, |window, cx| {
        NumberField::new(window, cx).precision(2).value(1.)
    });
    editor.update(|field, window, cx| {
        field.a11y_action(
            Action::SetValue,
            Some(ActionData::Value("2,75".into())),
            window,
            cx,
        );
    });
    assert_eq!(editor.read(NumberField::value), 2.75);
    let tree = a11y::draw_tree(&mut editor.view);
    assert_eq!(
        a11y::find_by_role(&tree, Role::SpinButton).1.value(),
        Some("2,75")
    );
    editor.update(|field, window, cx| {
        field.a11y_action(
            Action::SetValue,
            Some(ActionData::NumericValue(3.5)),
            window,
            cx,
        );
    });
    assert_eq!(text(&editor), "3,50");
}

#[gpui::test]
fn dot_locale_keeps_dot_and_rejects_grouping(cx: &mut TestAppContext) {
    locale(cx, "en");
    let mut editor = open(cx, |window, cx| {
        NumberField::new(window, cx).precision(2).value(1.5)
    });
    assert_eq!(text(&editor), "1.50");
    focus(&mut editor);
    type_text(&mut editor, "2.75");
    editor.keys("enter");
    assert_eq!(editor.read(NumberField::value), 2.75);
    type_text(&mut editor, "1,234.50");
    editor.keys("enter");
    assert_eq!(editor.read(NumberField::value), 2.75);
}

fn comma_field(cx: &mut TestAppContext) -> fixture::Number {
    locale(cx, "vi");
    let mut editor = open(cx, |window, cx| {
        NumberField::new(window, cx)
            .range(6., 72.)
            .step(1.)
            .precision(1)
            .value(14.)
    });
    assert_eq!(text(&editor), "14,0");
    focus(&mut editor);
    editor
}

#[gpui::test]
fn comma_locale_steps_from_a_number_typed_with_a_comma(cx: &mut TestAppContext) {
    let mut editor = comma_field(cx);
    type_text(&mut editor, "20,5");
    assert_eq!(editor.read(NumberField::value), 14.);
    editor.keys("up");
    assert_eq!(
        (
            editor.read(NumberField::value),
            text(&editor),
            editor.events()
        ),
        (21.5, "21,5".to_owned(), vec![fixture::Event::Changed(21.5)]),
        "14,0 committed, 20,5 typed, `up`: the step starts from the typed number"
    );
}

/// A guard: this holds on the code before the change and must keep holding.
#[gpui::test]
fn comma_locale_steps_from_the_value_when_the_typed_text_has_a_dot(cx: &mut TestAppContext) {
    let mut editor = comma_field(cx);
    type_text(&mut editor, "20.5");
    assert_eq!(text(&editor), "20.5");
    let (dec, inc) = editor.view.read(|cx| {
        (
            yard_i18n::t(cx, "yard_ui.decrement"),
            yard_i18n::t(cx, "yard_ui.increment"),
        )
    });
    let tree = a11y::draw_tree(&mut editor.view);
    let root = a11y::root_id(&tree);
    assert_eq!(
        [
            a11y::find_in(&tree, root, Role::Button, &dec)
                .1
                .is_disabled(),
            a11y::find_in(&tree, root, Role::Button, &inc)
                .1
                .is_disabled(),
        ],
        [false, false]
    );
    editor.keys("up");
    assert_eq!(
        (
            editor.read(NumberField::value),
            text(&editor),
            editor.events()
        ),
        (15., "15,0".to_owned(), vec![fixture::Event::Changed(15.)]),
        "a typed `.` is refused in a `,` locale, so the step starts from the value 14,0"
    );
}
