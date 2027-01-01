//! YARD#165 item 6a: `ToggleButtonGroup`, a few adjacent modes drawn as joined
//! buttons that behave as a `RadioGroup` (`docs/src/development/form-controls.md`,
//! `### ToggleButtonGroup`).
//!
//! The tests find each option by its id as a debug selector, as `RadioGroup`'s
//! tests do, and read the drawn accessibility tree through `support/a11y.rs`.

#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[path = "support/form_controls.rs"]
mod support;

use accesskit_consumer::{FilterResult, Tree as ConsumerTree};
use gpui::{
    FocusHandle, InteractiveElement, IntoElement, ParentElement, TestAppContext,
    accesskit::{Action, Orientation, Role, Toggled},
    div,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use support::Form;
use yard_ui::{IconName, ToggleButtonGroup};

/// The indices reported by `on_change`, in order.
type Seen = Rc<RefCell<Vec<usize>>>;
/// The keys that reached the group's parent, in order.
type Keys = Rc<RefCell<Vec<String>>>;

const ID: &str = "view-mode";
const NAME: &str = "View";
const OPTIONS: [(&str, &str); 5] = [
    ("toggle-disabled-first", "Off"),
    ("toggle-list", "List"),
    ("toggle-disabled-middle", "Columns"),
    ("toggle-grid", "Grid"),
    ("toggle-tree", "Tree"),
];
const DISABLED: [usize; 2] = [0, 2];

fn group(selected: usize, disabled: bool) -> ToggleButtonGroup {
    ToggleButtonGroup::new(ID, NAME)
        .option_disabled(OPTIONS[0].0, OPTIONS[0].1)
        .option(OPTIONS[1].0, OPTIONS[1].1)
        .option_disabled(OPTIONS[2].0, OPTIONS[2].1)
        .option(OPTIONS[3].0, OPTIONS[3].1)
        .option(OPTIONS[4].0, OPTIONS[4].1)
        .selected(selected)
        .disabled(disabled)
}

/// Opens a form whose caller adopts every reported index, as the contract asks.
fn adopting_form(cx: &mut TestAppContext, selected: usize) -> (Form, Rc<Cell<usize>>, Seen) {
    let selected = Rc::new(Cell::new(selected));
    let seen = Seen::default();
    let form = Form::open(cx, {
        let (selected, seen) = (selected.clone(), seen.clone());
        move || {
            let (next, seen) = (selected.clone(), seen.clone());
            group(selected.get(), false)
                .on_change(move |index, window, _| {
                    next.set(index);
                    seen.borrow_mut().push(index);
                    window.refresh();
                })
                .into_any_element()
        }
    });
    (form, selected, seen)
}

#[gpui::test]
fn the_group_has_one_tab_stop_and_enters_on_the_selected_option(cx: &mut TestAppContext) {
    for selected in [3, 1, 4] {
        let seen = Seen::default();
        let heard = seen.clone();
        let mut form = Form::open(cx, move || {
            let heard = heard.clone();
            group(selected, false)
                .on_change(move |index, _, _| heard.borrow_mut().push(index))
                .into_any_element()
        });
        form.key("tab");
        assert!(
            form.ring(OPTIONS[selected].0),
            "tab enters on the selected option {selected}"
        );
        let entered = form.focused();
        assert_ne!(entered, Some(form.before.clone()));
        assert_ne!(entered, Some(form.after.clone()));
        form.key("tab");
        assert_eq!(
            form.focused(),
            Some(form.after.clone()),
            "a second tab leaves the group: it has one tab stop (selected {selected})"
        );
        form.key("shift-tab");
        assert!(
            form.ring(OPTIONS[selected].0),
            "shift-tab comes back to the selected option {selected}"
        );
        assert_eq!(form.focused(), entered);
        form.key("shift-tab");
        assert_eq!(form.focused(), Some(form.before.clone()));
        assert!(
            seen.borrow().is_empty(),
            "moving focus with tab never selects: {:?}",
            seen.borrow()
        );
    }
}

#[gpui::test]
fn the_arrows_move_wrap_and_report_the_new_index(cx: &mut TestAppContext) {
    let (mut form, selected, seen) = adopting_form(cx, 1);

    // The options are drawn in one row, joined.
    let bounds: Vec<_> = OPTIONS.iter().map(|(id, _)| form.bounds(id)).collect();
    for pair in bounds.windows(2) {
        assert!(pair[0].center().x < pair[1].center().x, "{bounds:?}");
        assert_eq!(pair[0].center().y, pair[1].center().y, "{bounds:?}");
        let gap = (pair[1].left() - pair[0].right()).as_f32();
        assert!(
            gap.abs() <= 1.,
            "neighbouring options are joined, with no gap: {gap} px in {bounds:?}"
        );
    }

    form.key("tab");
    assert!(form.ring(OPTIONS[1].0));
    for (key, index) in [
        ("right", 3),
        ("down", 4),
        ("down", 1),
        ("up", 4),
        ("left", 3),
        ("left", 1),
        ("left", 4),
        ("right", 1),
    ] {
        form.key(key);
        assert!(
            form.ring(OPTIONS[index].0),
            "{key} moves the focus to option {index}"
        );
        assert_eq!(
            selected.get(),
            index,
            "{key} selects option {index} and reports it"
        );
    }
    assert_eq!(
        &*seen.borrow(),
        &[3, 4, 1, 4, 3, 1, 4, 1],
        "each move reports the new index once"
    );

    // Space and enter select the focused option when it is not already selected:
    // a caller that keeps its selection leaves the focus on an unselected option.
    let seen = Seen::default();
    let heard = seen.clone();
    let mut form = Form::open(cx, move || {
        let heard = heard.clone();
        group(1, false)
            .on_change(move |index, _, _| heard.borrow_mut().push(index))
            .into_any_element()
    });
    form.key("tab");
    form.key("right");
    assert!(form.ring(OPTIONS[3].0));
    assert_eq!(&*seen.borrow(), &[3]);
    form.key("space");
    form.key("enter");
    assert_eq!(
        &*seen.borrow(),
        &[3, 3, 3],
        "space and enter report the focused, unselected option"
    );
}

#[gpui::test]
fn a_disabled_option_is_skipped_and_cannot_be_clicked(cx: &mut TestAppContext) {
    let (mut form, selected, seen) = adopting_form(cx, 1);

    form.click(OPTIONS[0].0);
    form.click(OPTIONS[2].0);
    assert!(
        seen.borrow().is_empty(),
        "a click on a disabled option reports nothing: {:?}",
        seen.borrow()
    );
    assert_eq!(selected.get(), 1);

    form.visual
        .update(|window, cx| window.focus(&form.before, cx));
    form.key("tab");
    assert!(form.ring(OPTIONS[1].0));
    for (key, index) in [("left", 4), ("right", 1), ("right", 3), ("left", 1)] {
        form.key(key);
        assert!(
            form.ring(OPTIONS[index].0),
            "{key} skips the disabled options and lands on {index}"
        );
    }
    assert_eq!(&*seen.borrow(), &[4, 1, 3, 1]);
    for index in DISABLED {
        assert!(
            !form.ring(OPTIONS[index].0),
            "a disabled option never takes the focus"
        );
    }

    let tree = a11y::draw_tree(&mut form.visual);
    let (group_id, _) = a11y::find_in(&tree, a11y::root_id(&tree), Role::RadioGroup, NAME);
    let options: Vec<_> = a11y::descendants(&tree, group_id)
        .into_iter()
        .filter(|(_, option)| option.role() == Role::RadioButton)
        .collect();
    for index in DISABLED {
        assert!(options[index].1.is_disabled());
        assert!(!options[index].1.supports_action(Action::Click));
    }
}

#[gpui::test]
fn a_disabled_group_is_not_a_tab_stop_and_is_marked_disabled(cx: &mut TestAppContext) {
    let seen = Seen::default();
    let heard = seen.clone();
    let mut form = Form::open(cx, move || {
        let heard = heard.clone();
        group(1, true)
            .on_change(move |index, _, _| heard.borrow_mut().push(index))
            .into_any_element()
    });
    form.key("tab");
    assert_eq!(
        form.focused(),
        Some(form.after.clone()),
        "a disabled group is not a tab stop"
    );
    form.click(OPTIONS[3].0);
    form.click(OPTIONS[4].0);
    assert!(
        seen.borrow().is_empty(),
        "a disabled group reports no click: {:?}",
        seen.borrow()
    );

    let tree = a11y::draw_tree(&mut form.visual);
    let (group_id, node) = a11y::find_in(&tree, a11y::root_id(&tree), Role::RadioGroup, NAME);
    assert_eq!(node.role(), Role::RadioGroup);
    assert!(node.is_disabled(), "the group node is marked Disabled");
    let options: Vec<_> = a11y::descendants(&tree, group_id)
        .into_iter()
        .filter(|(_, option)| option.role() == Role::RadioButton)
        .collect();
    assert_eq!(options.len(), OPTIONS.len());
    for (_, option) in &options {
        assert!(option.is_disabled());
        assert!(!option.supports_action(Action::Click));
    }
}

#[gpui::test]
fn clicking_the_selected_option_reports_nothing(cx: &mut TestAppContext) {
    let (mut form, selected, seen) = adopting_form(cx, 3);
    form.click(OPTIONS[3].0);
    assert!(
        seen.borrow().is_empty(),
        "a click on the selected option reports nothing: {:?}",
        seen.borrow()
    );
    form.click(OPTIONS[4].0);
    assert_eq!(
        &*seen.borrow(),
        &[4],
        "a click on another option reports it"
    );
    assert_eq!(selected.get(), 4);
    form.click(OPTIONS[4].0);
    assert_eq!(
        &*seen.borrow(),
        &[4],
        "once adopted, clicking it again reports nothing"
    );

    // Keyboard activation of the selected option reports nothing either.
    form.visual
        .update(|window, cx| window.focus(&form.before, cx));
    form.key("tab");
    assert!(form.ring(OPTIONS[4].0));
    form.key("space");
    form.key("enter");
    assert_eq!(&*seen.borrow(), &[4]);
}

#[gpui::test]
fn the_node_tree_is_a_radio_group_with_positions(cx: &mut TestAppContext) {
    let mut form = Form::open(cx, || {
        group(3, false).on_change(|_, _, _| {}).into_any_element()
    });
    let tree = a11y::draw_tree(&mut form.visual);
    let (group_id, node) = a11y::find_in(&tree, a11y::root_id(&tree), Role::RadioGroup, NAME);
    assert_eq!(node.role(), Role::RadioGroup);
    assert_eq!(node.label(), Some(NAME), "the group is named by its label");
    assert_eq!(node.orientation(), Some(Orientation::Horizontal));
    assert_eq!(node.size_of_set(), Some(OPTIONS.len()));
    assert!(!node.is_disabled());
    let options: Vec<_> = a11y::descendants(&tree, group_id)
        .into_iter()
        .filter(|(_, option)| option.role() == Role::RadioButton)
        .collect();
    assert_eq!(options.len(), OPTIONS.len());
    for (index, (_, option)) in options.iter().enumerate() {
        let selected = index == 3;
        assert_eq!(option.role(), Role::RadioButton);
        assert_eq!(option.label(), Some(OPTIONS[index].1));
        assert_eq!(
            option.toggled(),
            Some(if selected {
                Toggled::True
            } else {
                Toggled::False
            })
        );
        assert_eq!(option.is_selected(), Some(selected));
        assert_eq!(option.position_in_set(), Some(index));
        assert_eq!(option.size_of_set(), Some(OPTIONS.len()));
        let disabled = DISABLED.contains(&index);
        assert_eq!(option.is_disabled(), disabled);
        assert_eq!(option.supports_action(Action::Click), !disabled);
    }

    // A screen reader resolves the set from the group, as for `RadioGroup`.
    let tree_id = tree.tree_id;
    let tree = ConsumerTree::new(tree, true);
    let state = tree.state();
    let published = state
        .node_by_tree_local_id(group_id, tree_id)
        .expect("drawn radio group");
    let items: Vec<_> = published.items(|_| FilterResult::Include).collect();
    assert_eq!(items.len(), OPTIONS.len());
    for (index, option) in items.iter().enumerate() {
        assert_eq!(option.position_in_set(), Some(index));
        assert_eq!(
            option.size_of_set_from_container(&|_| FilterResult::Include),
            Some(OPTIONS.len())
        );
    }
    let selected: Vec<_> = items
        .iter()
        .filter(|option| option.is_selected() == Some(true))
        .map(|option| option.label().expect("each option has a name"))
        .collect();
    assert_eq!(selected, vec![OPTIONS[3].1]);
}

#[gpui::test]
fn an_icon_option_is_named_by_its_label(cx: &mut TestAppContext) {
    let icons = || {
        ToggleButtonGroup::new("icon-mode", NAME)
            .option("icon-list", "List")
            .icon_option("icon-tree", IconName::ListTree, "Tree")
            .selected(0)
    };
    let seen = Seen::default();
    let heard = seen.clone();
    let mut form = Form::open(cx, move || {
        let heard = heard.clone();
        icons()
            .on_change(move |index, _, _| heard.borrow_mut().push(index))
            .into_any_element()
    });
    let tree = a11y::draw_tree(&mut form.visual);
    let (group_id, node) = a11y::find_in(&tree, a11y::root_id(&tree), Role::RadioGroup, NAME);
    assert_eq!(node.size_of_set(), Some(2));
    let options: Vec<_> = a11y::descendants(&tree, group_id)
        .into_iter()
        .filter(|(_, option)| option.role() == Role::RadioButton)
        .collect();
    assert_eq!(options[1].1.role(), Role::RadioButton);
    assert_eq!(
        options[1].1.label(),
        Some("Tree"),
        "an icon option is named by its third argument"
    );
    assert_eq!(options[1].1.position_in_set(), Some(1));
    assert_eq!(options[1].1.toggled(), Some(Toggled::False));

    let list = form.bounds("icon-list");
    let tree = form.bounds("icon-tree");
    assert_eq!(list.size.height, tree.size.height, "options of one size");
    form.click("icon-tree");
    assert_eq!(&*seen.borrow(), &[1], "the icon option is clicked like any");
}

#[gpui::test]
fn with_arrows_off_the_group_takes_no_keys_but_clicks_still_report(cx: &mut TestAppContext) {
    // Without a focus handle from its parent, the group is no tab stop of its own.
    let mut form = Form::open(cx, || {
        group(1, false)
            .arrows(false)
            .on_change(|_, _, _| {})
            .into_any_element()
    });
    form.key("tab");
    assert_eq!(
        form.focused(),
        Some(form.after.clone()),
        "with arrows off, the group is no tab stop of its own"
    );

    // Inside a parent that owns the keys and gives the group its focus handle.
    let handle: FocusHandle = cx.update(|cx| cx.focus_handle());
    let selected = Rc::new(Cell::new(1));
    let seen = Seen::default();
    let keys = Keys::default();
    let mut form = Form::open(cx, {
        let (handle, selected, seen, keys) =
            (handle.clone(), selected.clone(), seen.clone(), keys.clone());
        move || {
            let (parent_selected, parent_keys) = (selected.clone(), keys.clone());
            let (next, heard) = (selected.clone(), seen.clone());
            div()
                .id("toggle-parent")
                .on_key_down(move |event, window, _| {
                    let key = event.keystroke.key.clone();
                    // The parent changes the selection itself, between the enabled options.
                    let step = match key.as_str() {
                        "right" | "down" => Some([3, 3, 4, 4, 1]),
                        "left" | "up" => Some([4, 4, 1, 1, 3]),
                        _ => None,
                    };
                    if let Some(step) = step {
                        parent_selected.set(step[parent_selected.get()]);
                        window.refresh();
                    }
                    parent_keys.borrow_mut().push(key);
                })
                .child(
                    group(selected.get(), false)
                        .arrows(false)
                        .with_focus_handle(handle.clone())
                        .on_change(move |index, window, _| {
                            next.set(index);
                            heard.borrow_mut().push(index);
                            window.refresh();
                        }),
                )
                .into_any_element()
        }
    });
    form.visual.update(|window, cx| window.focus(&handle, cx));
    form.draw();
    assert_eq!(form.focused(), Some(handle.clone()));

    let pressed = ["right", "down", "left", "up", "space", "enter"];
    for key in pressed {
        form.key(key);
        assert_eq!(
            form.focused(),
            Some(handle.clone()),
            "{key}: the focus stays on the parent's handle"
        );
    }
    assert_eq!(
        &*keys.borrow(),
        &pressed,
        "with arrows off, every arrow, space, and enter reaches the parent"
    );
    assert!(
        seen.borrow().is_empty(),
        "with arrows off, the group reports no key: {:?}",
        seen.borrow()
    );
    // right 1 -> 3, down 3 -> 4, left 4 -> 3, up 3 -> 1: the parent's own moves.
    assert_eq!(selected.get(), 1);

    form.click(OPTIONS[4].0);
    assert_eq!(&*seen.borrow(), &[4], "a click still selects and reports");
    assert_eq!(selected.get(), 4);
    form.click(OPTIONS[4].0);
    assert_eq!(
        &*seen.borrow(),
        &[4],
        "clicking the selected one reports nothing"
    );

    let tree = a11y::draw_tree(&mut form.visual);
    let (group_id, _) = a11y::find_in(&tree, a11y::root_id(&tree), Role::RadioGroup, NAME);
    let options: Vec<_> = a11y::descendants(&tree, group_id)
        .into_iter()
        .filter(|(_, option)| option.role() == Role::RadioButton)
        .collect();
    assert_eq!(options.len(), OPTIONS.len());
    for (index, (_, option)) in options.iter().enumerate() {
        assert_eq!(
            option.supports_action(Action::Click),
            !DISABLED.contains(&index),
            "with arrows off, the accessibility click is still offered on option {index}"
        );
    }
}
