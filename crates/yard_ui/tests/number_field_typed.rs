//! Stepping a `NumberField` while a number is being typed (YARD#131, #105).
//!
//! The contract (`docs/src/development/form-controls.md`, `NumberField`):
//! keys, buttons, and accessibility `Increment` and `Decrement` step from the
//! text being typed when it is a valid number (clamped and rounded), or else
//! from the value. The result becomes the value and replaces the text, with
//! one `Changed` when the value changes. The buttons are disabled by the same
//! number.

#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[path = "support/number_field.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/form_text.rs"]
mod form_text;

use fixture::{Event, Number, focus, open, text, type_text};
use gpui::{
    Focusable, Modifiers, TestAppContext,
    accesskit::{Action, Role},
};
use yard_ui::NumberField;

/// The value, the text of the input, and every event since the field opened.
type Outcome = (f64, String, Vec<Event>);

/// What a stepper button says to a screen reader: `[decrement, increment]`.
type Enabled = [bool; 2];

const DECREMENT: &str = "number-field-decrement";
const INCREMENT: &str = "number-field-increment";

/// The field of the contract's example: 6–72, step 1, precision 0.
fn font_size(cx: &mut TestAppContext, value: f64) -> Number {
    open(cx, move |window, cx| {
        NumberField::new(window, cx)
            .label("Font size")
            .range(6., 72.)
            .step(1.)
            .precision(0)
            .value(value)
    })
}

/// Opens the field at `value`, focuses it, and types `typed` without committing.
fn typing(cx: &mut TestAppContext, value: f64, typed: &str) -> Number {
    let mut editor = font_size(cx, value);
    type_in(&mut editor, typed);
    assert_eq!(
        outcome(&editor),
        (value, typed.to_owned(), Vec::new()),
        "typing {typed:?} must not commit anything by itself"
    );
    editor
}

fn type_in(editor: &mut Number, typed: &str) {
    focus(editor);
    type_text(editor, typed);
}

fn outcome(editor: &Number) -> Outcome {
    (
        editor.read(NumberField::value),
        text(editor),
        editor.events(),
    )
}

/// The outcome of one step that lands on `value`: the value, its text, and
/// exactly one `Changed` (so no `Confirmed`, and no second `Changed`).
fn stepped_to(value: f64, shown: &str) -> Outcome {
    (value, shown.to_owned(), vec![Event::Changed(value)])
}

fn enabled(editor: &mut Number) -> Enabled {
    let (dec, inc) = editor.view.read(|cx| {
        (
            yard_i18n::t(cx, "yard_ui.decrement"),
            yard_i18n::t(cx, "yard_ui.increment"),
        )
    });
    let tree = a11y::draw_tree(&mut editor.view);
    let root = a11y::root_id(&tree);
    [dec, inc].map(|label| {
        let (_, node) = a11y::find_in(&tree, root, Role::Button, &label);
        !node.is_disabled() && node.supports_action(Action::Click)
    })
}

fn input_focused(editor: &mut Number) -> bool {
    let input = editor.read(|field| field.input().clone());
    editor
        .view
        .update(|window, cx| input.focus_handle(cx).is_focused(window))
}

/// A mouse click on a stepper button, with no redraw forced before it: the
/// button is clicked as the field drew it after the typing.
fn click(editor: &mut Number, selector: &'static str) {
    let at = editor.view.debug_bounds(selector).unwrap().center();
    editor.view.simulate_click(at, Modifiers::default());
    editor.draw();
}

fn report(failures: Vec<String>) {
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[gpui::test]
fn a_step_key_starts_from_the_number_being_typed(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for (key, value, shown) in [
        ("up", 21., "21"),
        ("down", 19., "19"),
        ("pageup", 30., "30"),
        ("pagedown", 10., "10"),
    ] {
        let mut editor = typing(cx, 14., "20");
        editor.keys(key);
        let got = outcome(&editor);
        if got != stepped_to(value, shown) {
            failures.push(format!(
                "14 committed, 20 typed, `{key}`: expected {:?}, got {got:?}",
                stepped_to(value, shown)
            ));
        }
    }
    report(failures);
}

#[gpui::test]
fn a_stepper_button_clicked_with_the_mouse_starts_from_the_number_being_typed(
    cx: &mut TestAppContext,
) {
    let mut failures = Vec::new();
    for (selector, value, shown) in [(INCREMENT, 21., "21"), (DECREMENT, 19., "19")] {
        let mut editor = typing(cx, 14., "20");
        assert!(input_focused(&mut editor));
        click(&mut editor, selector);
        // The buttons are not tab stops and take no focus, so no blur commits
        // the typed text before the click: the step itself has to read it.
        assert!(
            input_focused(&mut editor),
            "the input keeps the focus when {selector} is clicked"
        );
        let got = outcome(&editor);
        if got != stepped_to(value, shown) {
            failures.push(format!(
                "14 committed, 20 typed, click on {selector}: expected {:?}, got {got:?}",
                stepped_to(value, shown)
            ));
        }
    }
    report(failures);
}

#[gpui::test]
fn an_accessibility_step_starts_from_the_number_being_typed(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for (action, value, shown) in [
        (Action::Increment, 21., "21"),
        (Action::Decrement, 19., "19"),
    ] {
        let mut editor = typing(cx, 14., "20");
        let tree = a11y::draw_tree(&mut editor.view);
        assert!(
            a11y::find_by_role(&tree, Role::SpinButton)
                .1
                .supports_action(action)
        );
        editor.update(|field, window, cx| field.a11y_action(action, None, window, cx));
        let got = outcome(&editor);
        if got != stepped_to(value, shown) {
            failures.push(format!(
                "14 committed, 20 typed, {action:?}: expected {:?}, got {got:?}",
                stepped_to(value, shown)
            ));
        }
        let tree = a11y::draw_tree(&mut editor.view);
        let (_, node) = a11y::find_by_role(&tree, Role::SpinButton);
        let exposed = (node.numeric_value(), node.value().map(str::to_owned));
        if exposed != (Some(value), Some(shown.to_owned())) {
            failures.push(format!(
                "after {action:?} the spin button exposes {exposed:?}, expected {value} and {shown:?}"
            ));
        }
    }
    report(failures);
}

#[gpui::test]
fn typing_a_number_inside_the_range_enables_the_button_at_that_end(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for (end, typed, button, selector, key, value, shown) in [
        (72., "10", 1, INCREMENT, "up", 11., "11"),
        (6., "50", 0, DECREMENT, "down", 49., "49"),
    ] {
        let mut editor = font_size(cx, end);
        assert!(
            !enabled(&mut editor)[button],
            "{selector} is disabled at {end} before anything is typed"
        );
        type_in(&mut editor, typed);
        let got_enabled = enabled(&mut editor);
        if got_enabled != [true, true] {
            failures.push(format!(
                "{end} committed, {typed} typed: both buttons are enabled for a screen reader \
                 ([decrement, increment]), got {got_enabled:?}"
            ));
        }
        editor.keys(key);
        let got = outcome(&editor);
        if got != stepped_to(value, shown) {
            failures.push(format!(
                "{end} committed, {typed} typed, `{key}`: expected {:?}, got {got:?}",
                stepped_to(value, shown)
            ));
        }

        // The drawn button takes the click too, so it is enabled on the screen
        // and not only in the node handed to the screen reader.
        let mut editor = typing(cx, end, typed);
        click(&mut editor, selector);
        let got = outcome(&editor);
        if got != stepped_to(value, shown) {
            failures.push(format!(
                "{end} committed, {typed} typed, click on {selector}: expected {:?}, got {got:?}",
                stepped_to(value, shown)
            ));
        }
    }
    report(failures);
}

#[gpui::test]
fn typing_a_number_at_an_end_disables_that_button(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for (typed, expected) in [("72", [true, false]), ("6", [false, true])] {
        let mut editor = font_size(cx, 14.);
        assert_eq!(enabled(&mut editor), [true, true]);
        type_in(&mut editor, typed);
        let got_enabled = enabled(&mut editor);
        if got_enabled != expected {
            failures.push(format!(
                "14 committed, {typed} typed: expected [decrement, increment] enabled as \
                 {expected:?}, got {got_enabled:?}"
            ));
        }
    }
    report(failures);
}

#[gpui::test]
fn typed_text_outside_the_range_is_clamped_before_the_step(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    // `100` is 72 and `3` is 6 before the step is added: a step that goes back
    // into the range moves one step from the end, not from the typed text.
    for (typed, before, key, value, shown, after) in [
        ("100", [true, false], "up", 72., "72", [true, false]),
        ("100", [true, false], "down", 71., "71", [true, true]),
        ("3", [false, true], "down", 6., "6", [false, true]),
        ("3", [false, true], "up", 7., "7", [true, true]),
    ] {
        let mut editor = typing(cx, 14., typed);
        let got_before = enabled(&mut editor);
        if got_before != before {
            failures.push(format!(
                "14 committed, {typed} typed: expected [decrement, increment] enabled as \
                 {before:?}, got {got_before:?}"
            ));
        }
        editor.keys(key);
        let got = outcome(&editor);
        if got != stepped_to(value, shown) {
            failures.push(format!(
                "14 committed, {typed} typed, `{key}`: expected {:?}, got {got:?}",
                stepped_to(value, shown)
            ));
        }
        let got_after = enabled(&mut editor);
        if got_after != after {
            failures.push(format!(
                "after {typed} and `{key}`: expected [decrement, increment] enabled as \
                 {after:?}, got {got_after:?}"
            ));
        }
    }
    report(failures);
}

#[gpui::test]
fn a_click_on_a_button_disabled_by_the_typed_number_changes_nothing(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    // `100` is the maximum when clamped and `3` the minimum, so the button at
    // that end is disabled. Clicking it neither steps nor commits.
    for (typed, selector, button) in [("100", INCREMENT, 1), ("3", DECREMENT, 0)] {
        let mut editor = typing(cx, 14., typed);
        if enabled(&mut editor)[button] {
            failures.push(format!(
                "14 committed, {typed} typed: {selector} is disabled for a screen reader"
            ));
        }
        click(&mut editor, selector);
        let got = outcome(&editor);
        if got != (14., typed.to_owned(), Vec::new()) {
            failures.push(format!(
                "14 committed, {typed} typed, click on the disabled {selector}: the text stays \
                 {typed:?}, the value stays 14, and nothing is emitted; got {got:?}"
            ));
        }
        if !input_focused(&mut editor) {
            failures.push(format!(
                "the input keeps the focus when the disabled {selector} is clicked"
            ));
        }
    }
    report(failures);
}

#[gpui::test]
fn a_step_from_typed_text_that_lands_on_the_value_emits_no_changed(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    // `Changed` is emitted when the value changes: 13 plus a step is the 14
    // already committed, so the text becomes 14 and nothing is reported.
    for (typed, key) in [("13", "up"), ("15", "down")] {
        let mut editor = typing(cx, 14., typed);
        editor.keys(key);
        let got = outcome(&editor);
        if got != (14., "14".to_owned(), Vec::new()) {
            failures.push(format!(
                "14 committed, {typed} typed, `{key}`: expected the value 14, the text \"14\", \
                 and no event; got {got:?}"
            ));
        }
    }
    report(failures);
}

#[gpui::test]
fn typed_text_with_more_digits_than_the_precision_is_rounded_before_the_step(
    cx: &mut TestAppContext,
) {
    let mut failures = Vec::new();

    // Precision 0: `20.6` is 21 before the step.
    let mut editor = typing(cx, 14., "20.6");
    editor.keys("up");
    let got = outcome(&editor);
    if got != stepped_to(22., "22") {
        failures.push(format!(
            "14 committed, 20.6 typed, `up`: expected {:?}, got {got:?}",
            stepped_to(22., "22")
        ));
    }

    // `71.6` is 72, the maximum: `+` is disabled by the rounded number, and
    // `down` leaves it by one step.
    let mut editor = typing(cx, 14., "71.6");
    let got_enabled = enabled(&mut editor);
    if got_enabled != [true, false] {
        failures.push(format!(
            "14 committed, 71.6 typed (72 when rounded, the maximum): expected only the \
             decrement button enabled, got {got_enabled:?}"
        ));
    }
    editor.keys("down");
    let got = outcome(&editor);
    if got != stepped_to(71., "71") {
        failures.push(format!(
            "14 committed, 71.6 typed, `down`: expected {:?}, got {got:?}",
            stepped_to(71., "71")
        ));
    }

    // `-0.5` commits as -1 on `enter`, so a step up from it is 0. Adding the
    // step to the text as typed would give 0.5, which shows as 1.
    let mut editor = open(cx, |window, cx| {
        NumberField::new(window, cx)
            .range(-10., 10.)
            .step(1.)
            .precision(0)
            .value(3.)
    });
    type_in(&mut editor, "-0.5");
    editor.keys("up");
    let got = outcome(&editor);
    if got != stepped_to(0., "0") {
        failures.push(format!(
            "3 committed, -0.5 typed, `up`: expected {:?}, got {got:?}",
            stepped_to(0., "0")
        ));
    }

    // Precision 1 and step 0.1: `0.26` is 0.3 before the step.
    let mut editor = open(cx, |window, cx| {
        NumberField::new(window, cx)
            .range(0., 2.)
            .step(0.1)
            .precision(1)
            .value(1.)
    });
    type_in(&mut editor, "0.26");
    editor.keys("up");
    let got = outcome(&editor);
    if got != stepped_to(0.4, "0.4") {
        failures.push(format!(
            "1.0 committed, 0.26 typed, `up`: expected {:?}, got {got:?}",
            stepped_to(0.4, "0.4")
        ));
    }
    report(failures);
}

/// A guard: this holds on the code before the change and must keep holding.
#[gpui::test]
fn text_that_is_not_a_number_steps_from_the_committed_value(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for typed in ["", "-", "abc"] {
        let mut editor = typing(cx, 14., typed);
        let got_enabled = enabled(&mut editor);
        if got_enabled != [true, true] {
            failures.push(format!(
                "14 committed, {typed:?} typed: both buttons stay enabled, got {got_enabled:?}"
            ));
        }
        editor.keys("up");
        let got = outcome(&editor);
        if got != stepped_to(15., "15") {
            failures.push(format!(
                "14 committed, {typed:?} typed, `up`: expected {:?}, got {got:?}",
                stepped_to(15., "15")
            ));
        }
    }

    // At an end, text that is not a number leaves the buttons as the value has them.
    let mut editor = typing(cx, 72., "abc");
    let got_enabled = enabled(&mut editor);
    if got_enabled != [true, false] {
        failures.push(format!(
            "72 committed, \"abc\" typed: expected only the decrement button enabled, got {got_enabled:?}"
        ));
    }
    editor.keys("down");
    let got = outcome(&editor);
    if got != stepped_to(71., "71") {
        failures.push(format!(
            "72 committed, \"abc\" typed, `down`: expected {:?}, got {got:?}",
            stepped_to(71., "71")
        ));
    }
    report(failures);
}
