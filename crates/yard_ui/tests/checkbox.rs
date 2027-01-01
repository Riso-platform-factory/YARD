#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[path = "support/form_controls.rs"]
mod support;

use gpui::{
    IntoElement, TestAppContext,
    accesskit::{Action, Role, Toggled},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use support::Form;
use yard_ui::{CheckState, Checkbox};

const ID: &str = "wrap-lines";
const LABEL: &str = "Wrap lines";
const DESCRIPTION: &str = "Wrap long lines at the window edge";

#[gpui::test]
fn checkbox_reports_each_transition_without_changing_its_controlled_state(cx: &mut TestAppContext) {
    for (initial, expected, toggled) in [
        (CheckState::Unchecked, CheckState::Checked, Toggled::False),
        (CheckState::Checked, CheckState::Unchecked, Toggled::True),
        (
            CheckState::Indeterminate,
            CheckState::Checked,
            Toggled::Mixed,
        ),
    ] {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let checkbox = {
            let seen = seen.clone();
            move || {
                let seen = seen.clone();
                Checkbox::new(ID, LABEL, initial)
                    .description(DESCRIPTION)
                    .on_change(move |next, _, _| seen.borrow_mut().push(next))
            }
        };
        let render = checkbox.clone();
        let mut form = Form::open(cx, move || render().into_any_element());
        let tree = a11y::draw_tree(&mut form.visual);
        let (_, node) = a11y::find_in(&tree, a11y::root_id(&tree), Role::CheckBox, LABEL);
        assert_eq!(node.role(), Role::CheckBox);
        assert_eq!(node.label(), Some(LABEL));
        assert_eq!(node.description(), Some(DESCRIPTION));
        assert_eq!(node.toggled(), Some(toggled));
        assert!(node.supports_action(Action::Click));
        assert!(!node.is_disabled());
        assert!(seen.borrow().is_empty(), "render does not report a change");

        form.click("checkbox-indicator");
        form.click("checkbox-label");
        form.visual
            .update(|window, cx| window.focus(&form.before, cx));
        form.key("tab");
        assert!(form.ring(ID));
        form.key("space");
        form.key("enter");
        form.visual
            .update(|window, cx| checkbox().a11y_click(window, cx));
        assert_eq!(
            &*seen.borrow(),
            &[expected; 5],
            "all paths use the caller's state"
        );
    }
}

#[gpui::test]
fn disabled_checkbox_has_no_tab_stop_or_activation(cx: &mut TestAppContext) {
    let disabled = Rc::new(Cell::new(false));
    let seen = Rc::new(Cell::new(0));
    let checkbox = {
        let (disabled, seen) = (disabled.clone(), seen.clone());
        move || {
            let seen = seen.clone();
            Checkbox::new(ID, LABEL, CheckState::Unchecked)
                .disabled(disabled.get())
                .on_change(move |_, _, _| seen.set(seen.get() + 1))
        }
    };
    let render = checkbox.clone();
    let mut form = Form::open(cx, move || render().into_any_element());
    form.key("tab");
    let enabled_focus = form.focused().unwrap();
    assert_ne!(enabled_focus, form.before);
    assert_ne!(enabled_focus, form.after);
    disabled.set(true);
    let tree = a11y::draw_tree(&mut form.visual);
    assert_eq!(form.focused(), Some(enabled_focus));
    let (_, node) = a11y::find_in(&tree, a11y::root_id(&tree), Role::CheckBox, LABEL);
    assert!(node.is_disabled());
    form.key("space");
    form.key("enter");
    form.click("checkbox-label");
    form.click("checkbox-indicator");
    form.visual
        .update(|window, cx| checkbox().a11y_click(window, cx));
    assert_eq!(seen.get(), 0);
    form.visual
        .update(|window, cx| window.focus(&form.before, cx));
    form.key("tab");
    assert_eq!(form.focused(), Some(form.after.clone()));
}

#[gpui::test]
fn checkbox_focus_ring_requires_keyboard_input_and_does_not_move_layout(cx: &mut TestAppContext) {
    let mut form = Form::open(cx, || {
        Checkbox::new(ID, LABEL, CheckState::Unchecked)
            .on_change(|_, _, _| {})
            .into_any_element()
    });
    let initial = form.bounds(ID);
    assert!(!form.ring(ID));
    form.key("tab");
    assert!(form.ring(ID));
    assert_eq!(form.bounds(ID), initial);
    form.click("checkbox-label");
    assert!(!form.ring(ID));
    assert_eq!(form.bounds(ID), initial);
}
