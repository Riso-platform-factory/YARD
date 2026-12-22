//! `NumberField::commit(cx)` called by a form before it reads `value()`
//! (YARD#132).
//!
//! The contract (`docs/src/development/form-controls.md`, `NumberField`):
//! `commit(cx)` commits the text being typed as `enter` does, without
//! `Confirmed`, and returns `Some(value)` when the text is a valid number
//! (clamped and rounded) or unchanged, `None` when the text is not a number.
//! Invalid text is left as typed and the value is unchanged. A YARD button
//! keeps the focus on mouse down, so clicking it does not commit the field.

use gpui::{
    App, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement, KeyBinding,
    Modifiers, ParentElement, Render, Styled, Subscription, TestAppContext, VisualTestContext,
    Window, accesskit::Action, div, px, size,
};
use std::{cell::RefCell, rc::Rc};
use yard_ui::{Button, NumberField, NumberFieldEvent, v_flex};

/// The events of a field that is in no view, in the order they were emitted.
type Seen = Rc<RefCell<Vec<Event>>>;

gpui::actions!(number_field_commit_tests, [NextField]);

const PRIMARY: &str = if cfg!(target_os = "macos") {
    "cmd"
} else {
    "ctrl"
};

/// What one click on Save saw: what `commit(cx)` returned, then `value()`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Save {
    committed: Option<f64>,
    value: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Event {
    Changed(f64),
    Confirmed(f64),
}

/// A form as an application writes it: a number field, and a Save button
/// whose click commits the field and then reads its value.
struct SaveForm {
    field: Entity<NumberField>,
    saves: Vec<Save>,
    events: Vec<Event>,
    _events: Subscription,
}

impl SaveForm {
    fn new(value: f64, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| {
            NumberField::new(window, cx)
                .label("Font size")
                .range(6., 72.)
                .step(1.)
                .precision(0)
                .value(value)
        });
        let events = cx.subscribe(&field, |form: &mut Self, _, event, _| {
            form.events.push(match event {
                NumberFieldEvent::Changed(value) => Event::Changed(*value),
                NumberFieldEvent::Confirmed(value) => Event::Confirmed(*value),
            });
        });
        Self {
            field,
            saves: Vec::new(),
            events: Vec::new(),
            _events: events,
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let committed: Option<f64> = self.field.update(cx, |field, cx| field.commit(cx));
        let value = self.field.read(cx).value();
        self.saves.push(Save { committed, value });
        cx.notify();
    }
}

impl Render for SaveForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let form = cx.weak_entity();
        v_flex()
            .size_full()
            .p_4()
            .gap_2()
            .items_start()
            .key_context("NumberFieldCommitTest")
            .on_action(|_: &NextField, window, cx| window.focus_next(cx))
            .child(div().w(px(240.)).child(self.field.clone()))
            .child(div().debug_selector(|| "save-button".into()).child(
                Button::new("save", "Save").on_click(move |_, cx| {
                    form.update(cx, |form, cx| form.save(cx)).unwrap();
                }),
            ))
    }
}

struct Fixture {
    view: VisualTestContext,
    form: Entity<SaveForm>,
}

impl Fixture {
    fn open(cx: &mut TestAppContext, value: f64) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            yard_ui::bind_text_input_keys(cx);
            yard_ui::bind_number_field_keys(cx);
            cx.bind_keys([KeyBinding::new(
                "tab",
                NextField,
                Some("NumberFieldCommitTest"),
            )]);
        });
        let window = cx.open_window(size(px(500.), px(300.)), |window, cx| {
            SaveForm::new(value, window, cx)
        });
        let form = window.root(cx).unwrap();
        let mut view = VisualTestContext::from_window(window.into(), cx);
        view.update(|window, _| window.activate_window());
        let mut fixture = Self { view, form };
        fixture.draw();
        fixture
    }

    fn draw(&mut self) {
        self.view.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.view.run_until_parked();
    }

    fn field(&self) -> Entity<NumberField> {
        self.form
            .read_with(&self.view, |form, _| form.field.clone())
    }

    fn field_focused(&mut self) -> bool {
        let field = self.field();
        self.view
            .update(|window, cx| field.focus_handle(cx).is_focused(window))
    }

    /// Focuses the field and replaces its text, without committing.
    fn type_text(&mut self, text: &str) {
        let field = self.field();
        self.view
            .update(|window, cx| field.focus_handle(cx).focus(window, cx));
        self.draw();
        self.view.simulate_keystrokes(&format!("{PRIMARY}-a"));
        self.view.simulate_keystrokes("backspace");
        self.view.simulate_input(text);
        assert_eq!(self.text(), text);
        assert!(self.field_focused());
    }

    /// A mouse click on Save, as the form drew it after the typing.
    fn click_save(&mut self) {
        let at = self.view.debug_bounds("save-button").unwrap().center();
        self.view.simulate_click(at, Modifiers::default());
        self.draw();
    }

    fn text(&self) -> String {
        let input = self
            .field()
            .read_with(&self.view, |field, _| field.input().clone());
        input.read_with(&self.view, |input, _| input.text().to_owned())
    }

    fn value(&self) -> f64 {
        self.field().read_with(&self.view, |field, _| field.value())
    }

    fn saves(&self) -> Vec<Save> {
        self.form
            .read_with(&self.view, |form, _| form.saves.clone())
    }

    fn events(&self) -> Vec<Event> {
        self.form
            .read_with(&self.view, |form, _| form.events.clone())
    }
}

fn saved(value: f64) -> Save {
    Save {
        committed: Some(value),
        value,
    }
}

#[gpui::test]
fn a_save_button_clicked_with_the_mouse_reads_the_number_being_typed(cx: &mut TestAppContext) {
    let mut form = Fixture::open(cx, 14.);
    form.type_text("20");
    assert_eq!(form.value(), 14., "typing alone commits nothing");
    assert!(form.events().is_empty());

    form.click_save();
    assert!(
        form.field_focused(),
        "the click on Save leaves the focus in the field, so no blur committed the text"
    );
    assert_eq!(
        form.saves(),
        [saved(20.)],
        "the click sees what commit(cx) returned and then value()"
    );
    assert_eq!(form.value(), 20.);
    assert_eq!(form.text(), "20");
    assert_eq!(
        form.events(),
        [Event::Changed(20.)],
        "one Changed and no Confirmed"
    );

    // The text now is the value: a second click commits nothing new.
    form.click_save();
    assert_eq!(form.saves(), [saved(20.), saved(20.)]);
    assert_eq!(form.events(), [Event::Changed(20.)]);
    assert!(form.field_focused());
}

#[gpui::test]
fn commit_clamps_and_rounds_the_typed_number_as_enter_does(cx: &mut TestAppContext) {
    for (typed, value, shown) in [("100", 72., "72"), ("3", 6., "6"), ("20.6", 21., "21")] {
        let mut form = Fixture::open(cx, 14.);
        form.type_text(typed);
        form.click_save();
        assert_eq!(form.saves(), [saved(value)], "{typed} typed");
        assert_eq!(form.value(), value, "{typed} typed");
        assert_eq!(
            form.text(),
            shown,
            "{typed} typed: the committed value replaces the text, as on enter"
        );
        assert_eq!(form.events(), [Event::Changed(value)], "{typed} typed");
        assert!(form.field_focused(), "{typed} typed");
    }
}

#[gpui::test]
fn commit_returns_the_value_and_reports_no_change_when_nothing_is_being_typed(
    cx: &mut TestAppContext,
) {
    // The field never had the focus.
    let mut form = Fixture::open(cx, 14.);
    form.click_save();
    assert_eq!(form.saves(), [saved(14.)]);
    assert_eq!(form.text(), "14");
    assert!(form.events().is_empty());

    // The field has the focus and its text is the value, typed again.
    form.type_text("14");
    form.click_save();
    assert_eq!(form.saves(), [saved(14.), saved(14.)]);
    assert_eq!(form.value(), 14.);
    assert_eq!(form.text(), "14");
    assert!(form.events().is_empty());
}

#[gpui::test]
fn commit_refuses_text_that_is_not_a_number_and_keeps_the_text_and_the_value(
    cx: &mut TestAppContext,
) {
    for typed in ["abc", "", "-"] {
        let mut form = Fixture::open(cx, 14.);
        form.type_text(typed);
        form.click_save();
        assert_eq!(
            form.saves(),
            [Save {
                committed: None,
                value: 14.
            }],
            "{typed:?} typed: commit(cx) returns None and value() is unchanged"
        );
        assert_eq!(
            form.text(),
            typed,
            "{typed:?} typed: the text is left as typed, so the form can show the error"
        );
        assert!(form.events().is_empty(), "{typed:?} typed");
        assert!(form.field_focused(), "{typed:?} typed");

        // Leaving the field still reverts the text to the last value.
        form.view.simulate_keystrokes("tab");
        form.draw();
        assert!(!form.field_focused(), "tab leaves the field");
        assert_eq!(form.text(), "14", "{typed:?} typed, then blur");
        assert_eq!(form.value(), 14.);
        assert!(form.events().is_empty(), "{typed:?} typed, then blur");
        assert_eq!(form.saves().len(), 1);
    }
}

// A form may build a field and use it at once: in the same update, before the
// field is ever drawn and before any deferred work has run. The field then is
// "unchanged": its text is its built value.

/// The field of the contract's example, built but put in no view.
fn built(value: f64, window: &mut Window, cx: &mut Context<NumberField>) -> NumberField {
    NumberField::new(window, cx)
        .label("Font size")
        .range(6., 72.)
        .step(1.)
        .precision(0)
        .value(value)
}

/// A window that draws nothing, so a field made in it is never rendered.
fn empty_window(cx: &mut TestAppContext) -> &mut VisualTestContext {
    cx.update(yard_ui::init);
    cx.add_empty_window()
}

fn record(field: &Entity<NumberField>, cx: &mut App) -> Seen {
    let seen = Seen::default();
    let events = seen.clone();
    cx.subscribe(field, move |_, event: &NumberFieldEvent, _| {
        events.borrow_mut().push(match event {
            NumberFieldEvent::Changed(value) => Event::Changed(*value),
            NumberFieldEvent::Confirmed(value) => Event::Confirmed(*value),
        });
    })
    .detach();
    seen
}

#[gpui::test]
fn commit_in_the_update_that_built_the_field_returns_the_built_value(cx: &mut TestAppContext) {
    let view = empty_window(cx);
    let (field, seen, save) = view.update(|window, cx| {
        let field = cx.new(|cx| built(14., window, cx));
        let seen = record(&field, cx);
        let committed = field.update(cx, |field, cx| field.commit(cx));
        let value = field.read(cx).value();
        (field, seen, Save { committed, value })
    });
    assert_eq!(
        save,
        saved(14.),
        "a field built with value(14.0) is unchanged: commit(cx) in the same update returns \
         its value, also before the first render"
    );
    view.run_until_parked();
    assert_eq!(seen.borrow().as_slice(), [], "no Changed, no Confirmed");

    // The same once the deferred work has run, still without a render.
    let again = view.update(|_, cx| field.update(cx, |field, cx| field.commit(cx)));
    assert_eq!(again, Some(14.));
    assert_eq!(view.update(|_, cx| field.read(cx).value()), 14.);
    view.run_until_parked();
    assert_eq!(seen.borrow().as_slice(), []);

    // The recorder is live: a real change is seen.
    view.update(|window, cx| {
        field.update(cx, |field, cx| {
            field.a11y_action(Action::Increment, None, window, cx)
        })
    });
    view.run_until_parked();
    assert_eq!(seen.borrow().as_slice(), [Event::Changed(15.)]);
}

#[gpui::test]
fn commit_inside_the_callback_that_builds_the_field_returns_the_built_value(
    cx: &mut TestAppContext,
) {
    let view = empty_window(cx);
    let (field, save) = view.update(|window, cx| {
        let mut save = None;
        let field = cx.new(|cx| {
            let mut field = built(14., window, cx);
            let committed = field.commit(cx);
            save = Some(Save {
                committed,
                value: field.value(),
            });
            field
        });
        (field, save.unwrap())
    });
    assert_eq!(
        save,
        saved(14.),
        "commit(cx) on the field as value(14.0) returned it, before it is an entity"
    );
    view.run_until_parked();
    assert_eq!(view.update(|_, cx| field.read(cx).value()), 14.);
}

#[gpui::test]
fn set_value_then_commit_in_the_update_that_built_the_field_returns_the_new_value(
    cx: &mut TestAppContext,
) {
    let view = empty_window(cx);
    let (field, seen, save) = view.update(|window, cx| {
        let field = cx.new(|cx| built(14., window, cx));
        let seen = record(&field, cx);
        let committed = field.update(cx, |field, cx| {
            field.set_value(20., cx);
            field.commit(cx)
        });
        let value = field.read(cx).value();
        (field, seen, Save { committed, value })
    });
    assert_eq!(
        save,
        saved(20.),
        "set_value(20.0) right after the field is built, then commit(cx)"
    );
    view.run_until_parked();
    assert_eq!(
        seen.borrow().as_slice(),
        [],
        "set_value is not a user change"
    );

    // The deferred work must not bring the built 14 back.
    let again = view.update(|_, cx| field.update(cx, |field, cx| field.commit(cx)));
    assert_eq!(again, Some(20.));
    assert_eq!(view.update(|_, cx| field.read(cx).value()), 20.);
    view.run_until_parked();
    assert_eq!(seen.borrow().as_slice(), []);
}

#[gpui::test]
fn the_accessibility_node_of_a_field_never_rendered_reports_the_built_value(
    cx: &mut TestAppContext,
) {
    let view = empty_window(cx);
    let (whole, fraction) = view.update(|window, cx| {
        let whole = cx.new(|cx| built(14., window, cx));
        let fraction = cx.new(|cx| NumberField::new(window, cx).precision(2).value(1.5));
        (
            whole.read(cx).a11y_node(cx),
            fraction.read(cx).a11y_node(cx),
        )
    });
    assert_eq!(
        (whole.numeric_value(), whole.value()),
        (Some(14.), Some("14")),
        "built with value(14.0) and read in the same update: the number and the value string"
    );
    assert_eq!(whole.label(), Some("Font size"));
    assert_eq!(
        (fraction.numeric_value(), fraction.value()),
        (Some(1.5), Some("1.50")),
        "precision 2, built with value(1.5)"
    );
}
