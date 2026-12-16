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
    accesskit::{Action, ActionData},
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
    assert_eq!(editor.read(NumberField::a11y_node).value(), Some("2,75"));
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
