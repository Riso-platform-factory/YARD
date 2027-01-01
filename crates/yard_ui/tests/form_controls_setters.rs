//! Runtime setters on `TextField` and `NumberField` (YARD#165 item 1).
//!
//! The contract (`docs/src/development/form-controls.md`):
//! `TextField` supports `set_label(Option<SharedString>, cx)` and
//! `set_help(Option<SharedString>, cx)`. `NumberField` supports `set_label`,
//! `set_help`, `set_range(Option<(f64, f64)>, cx)`, `set_step(f64, cx)`, and
//! `set_large_step(f64, cx)`. Changing them updates the accessible name,
//! description, and range at once; a setter that changes nothing does not
//! notify. `set_range` rounds ends inward, keeps typed text until commit,
//! clamps the committed value with one `Changed` if it moved, and updates the
//! stepper buttons' disabled state. The buttons' names follow a live language
//! change.

#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[allow(dead_code)]
#[path = "support/form_text.rs"]
mod form_text;
#[allow(dead_code)]
#[path = "support/number_field.rs"]
mod number_fixture;

use form_text::Editor;
use gpui::{
    TestAppContext,
    accesskit::{Action, Node, Role, TreeUpdate},
};
use number_fixture::{Event, Number, focus, open, text, type_text};
use std::{cell::Cell, rc::Rc};
use yard_ui::{NumberField, TextField};

type Catalog = serde_json::Map<String, serde_json::Value>;

fn text_node(editor: &Editor<TextField>) -> Node {
    editor
        .read(|field| field.input().clone())
        .read_with(&editor.view, |input, _| input.a11y_node())
}

fn number_tree(editor: &mut Number) -> TreeUpdate {
    a11y::draw_tree(&mut editor.view)
}

fn spin_node(tree: &TreeUpdate) -> &Node {
    a11y::find_by_role(tree, Role::SpinButton).1
}

fn stepper_nodes<'a>(tree: &'a TreeUpdate, editor: &mut Number) -> (&'a Node, &'a Node) {
    let (dec, inc) = editor.view.read(|cx| {
        (
            yard_i18n::t(cx, "yard_ui.decrement"),
            yard_i18n::t(cx, "yard_ui.increment"),
        )
    });
    let root = a11y::root_id(tree);
    (
        a11y::find_in(tree, root, Role::Button, &dec).1,
        a11y::find_in(tree, root, Role::Button, &inc).1,
    )
}

fn observe_text(editor: &mut Editor<TextField>) -> (gpui::Subscription, Rc<Cell<usize>>) {
    let count = Rc::new(Cell::new(0));
    let observed = count.clone();
    let entity = editor.entity.clone();
    let subscription = editor
        .view
        .update(|_, cx| cx.observe(&entity, move |_, _| observed.set(observed.get() + 1)));
    (subscription, count)
}

fn observe_number(editor: &mut Number) -> (gpui::Subscription, Rc<Cell<usize>>) {
    let count = Rc::new(Cell::new(0));
    let observed = count.clone();
    let entity = editor.entity.clone();
    let subscription = editor
        .view
        .update(|_, cx| cx.observe(&entity, move |_, _| observed.set(observed.get() + 1)));
    (subscription, count)
}

fn catalog(source: &str) -> Catalog {
    serde_json::from_str(source).unwrap()
}

#[gpui::test]
fn a_label_change_updates_the_accessible_name(cx: &mut TestAppContext) {
    let mut text_field = Editor::open(cx, |window, cx| {
        TextField::new(window, cx)
            .label("Size")
            .placeholder("Fallback")
    });
    assert_eq!(text_node(&text_field).label(), Some("Size"));
    text_field.update(|field, _, cx| field.set_label(Some("Größe".into()), cx));
    text_field.draw();
    assert_eq!(text_node(&text_field).label(), Some("Größe"));
    text_field.update(|field, _, cx| field.set_label(None, cx));
    text_field.draw();
    assert_eq!(text_node(&text_field).label(), Some("Fallback"));

    let mut number_field = open(cx, |window, cx| {
        NumberField::new(window, cx).label("Size").value(10.)
    });
    assert_eq!(
        spin_node(&number_tree(&mut number_field)).label(),
        Some("Size")
    );
    number_field.update(|field, _, cx| field.set_label(Some("Größe".into()), cx));
    assert_eq!(
        spin_node(&number_tree(&mut number_field)).label(),
        Some("Größe")
    );
    number_field.update(|field, _, cx| field.set_label(None, cx));
    assert_eq!(spin_node(&number_tree(&mut number_field)).label(), None);
}

#[gpui::test]
fn a_help_change_updates_the_description(cx: &mut TestAppContext) {
    let mut text_field = Editor::open(cx, |window, cx| {
        TextField::new(window, cx).label("Name").help("Old help")
    });
    assert_eq!(text_node(&text_field).description(), Some("Old help"));
    text_field.update(|field, _, cx| field.set_help(Some("New help".into()), cx));
    text_field.draw();
    assert_eq!(text_node(&text_field).description(), Some("New help"));
    text_field.update(|field, _, cx| field.set_error(Some("Required".into()), cx));
    text_field.draw();
    assert_eq!(
        text_node(&text_field).description(),
        Some("Required. New help")
    );
    text_field.update(|field, _, cx| field.set_help(Some("Updated help".into()), cx));
    text_field.draw();
    assert_eq!(
        text_node(&text_field).description(),
        Some("Required. Updated help")
    );
    text_field.update(|field, _, cx| field.set_error(None, cx));
    text_field.draw();
    assert_eq!(text_node(&text_field).description(), Some("Updated help"));
    text_field.update(|field, _, cx| field.set_help(None, cx));
    text_field.draw();
    assert_eq!(text_node(&text_field).description(), None);

    let mut number_field = open(cx, |window, cx| {
        NumberField::new(window, cx)
            .label("Size")
            .help("Old help")
            .value(10.)
    });
    assert_eq!(
        spin_node(&number_tree(&mut number_field)).description(),
        Some("Old help")
    );
    number_field.update(|field, _, cx| field.set_help(Some("New help".into()), cx));
    assert_eq!(
        spin_node(&number_tree(&mut number_field)).description(),
        Some("New help")
    );
    number_field.update(|field, _, cx| field.set_error(Some("Too small".into()), cx));
    assert_eq!(
        spin_node(&number_tree(&mut number_field)).description(),
        Some("Too small. New help")
    );
    number_field.update(|field, _, cx| field.set_help(Some("Updated help".into()), cx));
    assert_eq!(
        spin_node(&number_tree(&mut number_field)).description(),
        Some("Too small. Updated help")
    );
    number_field.update(|field, _, cx| field.set_error(None, cx));
    assert_eq!(
        spin_node(&number_tree(&mut number_field)).description(),
        Some("Updated help")
    );
    number_field.update(|field, _, cx| field.set_help(None, cx));
    assert_eq!(
        spin_node(&number_tree(&mut number_field)).description(),
        None
    );
}

#[gpui::test]
fn set_label_to_the_same_value_does_not_notify(cx: &mut TestAppContext) {
    let mut text_field = Editor::open(cx, |window, cx| {
        TextField::new(window, cx).label("Size").help("In points")
    });
    let (_text_sub, text_count) = observe_text(&mut text_field);
    text_field.update(|field, _, cx| field.set_label(Some("Size".into()), cx));
    assert_eq!(text_count.get(), 0, "same TextField label");
    text_field.update(|field, _, cx| field.set_help(Some("In points".into()), cx));
    assert_eq!(text_count.get(), 0, "same TextField help");
    text_field.update(|field, _, cx| field.set_label(Some("Width".into()), cx));
    assert_eq!(text_count.get(), 1, "changed TextField label");
    text_field.update(|field, _, cx| field.set_label(Some("Width".into()), cx));
    assert_eq!(text_count.get(), 1, "repeated TextField label");

    let mut number_field = open(cx, |window, cx| {
        NumberField::new(window, cx)
            .label("Size")
            .help("In points")
            .range(1., 10.)
            .step(2.)
            .large_step(8.)
            .value(5.)
    });
    let (_number_sub, number_count) = observe_number(&mut number_field);
    number_field.update(|field, _, cx| {
        field.set_label(Some("Size".into()), cx);
        field.set_help(Some("In points".into()), cx);
        field.set_range(Some((1., 10.)), cx);
        field.set_step(2., cx);
        field.set_large_step(8., cx);
    });
    assert_eq!(number_count.get(), 0, "same NumberField properties");
    number_field.update(|field, _, cx| field.set_label(Some("Width".into()), cx));
    assert_eq!(number_count.get(), 1, "changed NumberField label");
    number_field.update(|field, _, cx| field.set_label(Some("Width".into()), cx));
    assert_eq!(number_count.get(), 1, "repeated NumberField label");
}

#[gpui::test]
fn a_range_change_while_the_field_is_focused_keeps_the_typed_text_and_clamps_the_value(
    cx: &mut TestAppContext,
) {
    let mut editor = open(cx, |window, cx| {
        NumberField::new(window, cx)
            .label("Count")
            .range(1., 10.)
            .step(1.)
            .precision(0)
            .value(8.)
    });
    focus(&mut editor);
    type_text(&mut editor, "7");
    editor.update(|field, _, cx| field.set_range(Some((1., 5.)), cx));
    editor.draw();

    assert_eq!(text(&editor), "7");
    assert_eq!(editor.read(NumberField::value), 5.);
    assert_eq!(editor.events(), [Event::Changed(5.)]);
    let tree = number_tree(&mut editor);
    let node = spin_node(&tree);
    assert_eq!(node.min_numeric_value(), Some(1.));
    assert_eq!(node.max_numeric_value(), Some(5.));
    let (dec, inc) = stepper_nodes(&tree, &mut editor);
    assert!(!dec.is_disabled());
    assert!(inc.is_disabled());

    editor.update(|field, _, cx| field.set_range(None, cx));
    let tree = number_tree(&mut editor);
    let unbounded = spin_node(&tree);
    assert_eq!(unbounded.min_numeric_value(), None);
    assert_eq!(unbounded.max_numeric_value(), None);
    let (dec, inc) = stepper_nodes(&tree, &mut editor);
    assert!(!dec.is_disabled());
    assert!(!inc.is_disabled());

    let mut rounded = open(cx, |window, cx| {
        NumberField::new(window, cx)
            .range(0., 10.)
            .precision(0)
            .value(8.)
    });
    rounded.update(|field, _, cx| field.set_range(Some((1.2, 4.9)), cx));
    let rounded_tree = number_tree(&mut rounded);
    assert_eq!(rounded.read(NumberField::value), 4.);
    assert_eq!(rounded.events(), [Event::Changed(4.)]);
    let rounded_node = spin_node(&rounded_tree);
    assert_eq!(rounded_node.min_numeric_value(), Some(2.));
    assert_eq!(rounded_node.max_numeric_value(), Some(4.));
}

#[gpui::test]
fn a_step_change_changes_the_next_step(cx: &mut TestAppContext) {
    let mut editor = open(cx, |window, cx| {
        NumberField::new(window, cx).step(1.).value(10.)
    });
    focus(&mut editor);
    editor.update(|field, _, cx| field.set_step(5., cx));
    let tree = number_tree(&mut editor);
    assert_eq!(spin_node(&tree).numeric_value_step(), Some(5.));
    assert_eq!(spin_node(&tree).numeric_value_jump(), Some(50.));

    editor.keys("up");
    assert_eq!(editor.read(NumberField::value), 15.);
    assert_eq!(text(&editor), "15");

    editor.update(|field, window, cx| field.a11y_action(Action::Increment, None, window, cx));
    assert_eq!(editor.read(NumberField::value), 20.);
    assert_eq!(text(&editor), "20");

    editor.update(|field, _, cx| field.set_large_step(12., cx));
    let tree = number_tree(&mut editor);
    assert_eq!(spin_node(&tree).numeric_value_jump(), Some(12.));
    editor.keys("pageup");
    assert_eq!(editor.read(NumberField::value), 32.);
    assert_eq!(text(&editor), "32");
}

#[gpui::test]
fn a_language_change_updates_the_step_button_names(cx: &mut TestAppContext) {
    let en = catalog(include_str!("../locales/en.json"));
    let vi = catalog(include_str!("../locales/vi.json"));
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    });
    let mut editor = open(cx, |window, cx| NumberField::new(window, cx).value(5.));
    let tree = number_tree(&mut editor);
    let root = a11y::root_id(&tree);
    let (_, decrement) =
        a11y::find_in(&tree, root, Role::Button, en["decrement"].as_str().unwrap());
    let (_, increment) =
        a11y::find_in(&tree, root, Role::Button, en["increment"].as_str().unwrap());
    assert_eq!(decrement.label(), en["decrement"].as_str());
    assert_eq!(increment.label(), en["increment"].as_str());

    editor
        .view
        .update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some("vi")));
    let tree = number_tree(&mut editor);
    let root = a11y::root_id(&tree);
    let (_, decrement) =
        a11y::find_in(&tree, root, Role::Button, vi["decrement"].as_str().unwrap());
    let (_, increment) =
        a11y::find_in(&tree, root, Role::Button, vi["increment"].as_str().unwrap());
    assert_eq!(decrement.label(), vi["decrement"].as_str());
    assert_eq!(increment.label(), vi["increment"].as_str());
}
