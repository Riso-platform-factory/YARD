#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[path = "support/form_controls.rs"]
mod support;

use accesskit_consumer::{FilterResult, Tree as ConsumerTree};
use gpui::{
    IntoElement, TestAppContext,
    accesskit::{NodeId, Orientation, Role, Toggled, TreeId},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use support::Form;
use yard_ui::RadioGroup;

const NAME: &str = "Appearance";
const LEGEND: &str = "radio-group-label";
const OPTIONS: [(&str, &str); 5] = [
    ("radio-disabled-first", "Default"),
    ("radio-light", "Light"),
    ("radio-disabled-middle", "Follow the system"),
    ("radio-dark", "Dark"),
    ("radio-sepia", "Sepia"),
];

fn group(selected: Option<usize>, horizontal: bool, disabled: bool) -> RadioGroup {
    let group = RadioGroup::new("appearance", NAME)
        .option_disabled(OPTIONS[0].0, OPTIONS[0].1)
        .option(OPTIONS[1].0, OPTIONS[1].1)
        .option_disabled(OPTIONS[2].0, OPTIONS[2].1)
        .option(OPTIONS[3].0, OPTIONS[3].1)
        .option(OPTIONS[4].0, OPTIONS[4].1)
        .selected(selected)
        .disabled(disabled);
    if horizontal {
        group.horizontal()
    } else {
        group
    }
}

#[gpui::test]
fn radio_group_draws_its_legend_above_the_first_option_by_default(cx: &mut TestAppContext) {
    for horizontal in [false, true] {
        let mut form = Form::open(cx, move || {
            group(Some(1), horizontal, false)
                .on_change(|_, _, _| {})
                .into_any_element()
        });
        let legend = form.bounds(LEGEND);
        let first = form.bounds(OPTIONS[0].0);
        assert!(
            legend.bottom() <= first.top(),
            "legend is above the first option in horizontal={horizontal}"
        );
    }
}

#[gpui::test]
fn hiding_the_radio_group_legend_keeps_its_accessible_name(cx: &mut TestAppContext) {
    let hidden = || {
        group(Some(1), false, false)
            .show_label(false)
            .on_change(|_, _, _| {})
    };
    let mut form = Form::open(cx, move || hidden().into_any_element());
    assert!(form.visual.debug_bounds(LEGEND).is_none());
    form.bounds(OPTIONS[0].0);
    let tree = a11y::draw_tree(&mut form.visual);
    let (_, node) = a11y::find_in(&tree, a11y::root_id(&tree), Role::RadioGroup, NAME);
    assert_eq!(node.role(), Role::RadioGroup);
    assert_eq!(node.label(), Some(NAME));
}

#[gpui::test]
fn radio_group_legend_is_not_a_tab_stop_and_does_not_select_on_click(cx: &mut TestAppContext) {
    let changes = Rc::new(RefCell::new(Vec::new()));
    let heard = changes.clone();
    let mut form = Form::open(cx, move || {
        let heard = heard.clone();
        group(Some(3), false, false)
            .on_change(move |index, _, _| heard.borrow_mut().push(index))
            .into_any_element()
    });

    form.key("tab");
    assert!(
        form.ring(OPTIONS[3].0),
        "first Tab reaches the checked option"
    );
    let checked = form.focused();
    form.key("tab");
    assert_eq!(form.focused(), Some(form.after.clone()));
    form.key("shift-tab");
    assert_eq!(form.focused(), checked);
    form.key("shift-tab");
    assert_eq!(form.focused(), Some(form.before.clone()));

    form.click(LEGEND);
    assert_eq!(form.focused(), Some(form.before.clone()));
    assert!(
        changes.borrow().is_empty(),
        "a click on the legend does not select an option"
    );
}

#[gpui::test]
fn tab_enters_on_the_checked_or_first_enabled_option_and_then_leaves(cx: &mut TestAppContext) {
    for (selected, expected) in [(Some(3), 3), (None, 1)] {
        let calls = Rc::new(Cell::new(0));
        let heard = calls.clone();
        let mut form = Form::open(cx, move || {
            let heard = heard.clone();
            group(selected, false, false)
                .on_change(move |_, _, _| heard.set(heard.get() + 1))
                .into_any_element()
        });
        form.key("tab");
        assert!(form.ring(OPTIONS[expected].0));
        form.key("tab");
        assert_eq!(form.focused(), Some(form.after.clone()));
        form.key("shift-tab");
        assert!(form.ring(OPTIONS[expected].0));
        form.key("shift-tab");
        assert_eq!(form.focused(), Some(form.before.clone()));
        assert_eq!(calls.get(), 0, "focus traversal never selects");
    }
}

#[gpui::test]
fn all_radio_arrows_wrap_and_skip_disabled_options_in_both_orientations(cx: &mut TestAppContext) {
    for horizontal in [false, true] {
        let selected = Rc::new(Cell::new(Some(1)));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut form = Form::open(cx, {
            let (selected, seen) = (selected.clone(), seen.clone());
            move || {
                let (next, seen) = (selected.clone(), seen.clone());
                group(selected.get(), horizontal, false)
                    .on_change(move |index, _, _| {
                        next.set(Some(index));
                        seen.borrow_mut().push(index);
                    })
                    .into_any_element()
            }
        });
        let light = form.bounds(OPTIONS[1].0).center();
        let dark = form.bounds(OPTIONS[3].0).center();
        if horizontal {
            assert!(light.x < dark.x);
            assert_eq!(light.y, dark.y);
        } else {
            assert!(light.y < dark.y);
        }
        form.key("tab");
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
                "{key} in horizontal={horizontal}"
            );
            assert_eq!(
                selected.get(),
                Some(index),
                "the caller adopted the reported option"
            );
        }
        form.click(OPTIONS[1].0);
        form.click(OPTIONS[2].0);
        assert_eq!(&*seen.borrow(), &[3, 4, 1, 4, 3, 1, 4, 1]);
    }
}

#[gpui::test]
fn space_and_enter_report_an_unchecked_option_without_selecting_it_on_their_own(
    cx: &mut TestAppContext,
) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let heard = seen.clone();
    let mut form = Form::open(cx, move || {
        let heard = heard.clone();
        group(None, false, false)
            .on_change(move |index, _, _| heard.borrow_mut().push(index))
            .into_any_element()
    });
    form.key("tab");
    assert!(form.ring(OPTIONS[1].0));
    form.key("space");
    form.key("enter");
    assert_eq!(&*seen.borrow(), &[1, 1]);
}

#[gpui::test]
fn disabled_radio_group_is_skipped_and_ignores_option_clicks(cx: &mut TestAppContext) {
    let seen = Rc::new(Cell::new(0));
    let heard = seen.clone();
    let mut form = Form::open(cx, move || {
        let heard = heard.clone();
        group(Some(1), false, true)
            .on_change(move |_, _, _| heard.set(heard.get() + 1))
            .into_any_element()
    });
    form.key("tab");
    assert_eq!(form.focused(), Some(form.after.clone()));
    form.click(OPTIONS[3].0);
    assert_eq!(seen.get(), 0);
}

#[gpui::test]
fn accessibility_exposes_radio_toggles_and_set_metadata(cx: &mut TestAppContext) {
    for (horizontal, orientation) in [
        (false, Orientation::Vertical),
        (true, Orientation::Horizontal),
    ] {
        let mut form = Form::open(cx, move || {
            group(Some(3), horizontal, false).into_any_element()
        });
        let tree = a11y::draw_tree(&mut form.visual);
        let (group_id, node) = a11y::find_in(&tree, a11y::root_id(&tree), Role::RadioGroup, NAME);
        assert_eq!(node.role(), Role::RadioGroup);
        assert_eq!(node.label(), Some(NAME));
        assert_eq!(node.orientation(), Some(orientation));
        let options: Vec<_> = a11y::descendants(&tree, group_id)
            .into_iter()
            .filter(|(_, option)| option.role() == Role::RadioButton)
            .collect();
        assert_eq!(options.len(), OPTIONS.len());
        for (index, (_, option)) in options.iter().enumerate() {
            assert_eq!(option.role(), Role::RadioButton);
            assert_eq!(option.label(), Some(OPTIONS[index].1));
            assert_eq!(
                option.toggled(),
                Some(if index == 3 {
                    Toggled::True
                } else {
                    Toggled::False
                })
            );
            assert_eq!(option.is_selected(), Some(index == 3));
            assert_eq!(option.position_in_set(), Some(index));
            assert_eq!(option.size_of_set(), Some(OPTIONS.len()));
            assert_eq!(option.is_disabled(), index == 0 || index == 2);
        }
        let mut form = Form::open(cx, move || group(None, horizontal, true).into_any_element());
        let tree = a11y::draw_tree(&mut form.visual);
        let (disabled_id, disabled) =
            a11y::find_in(&tree, a11y::root_id(&tree), Role::RadioGroup, NAME);
        assert!(disabled.is_disabled());
        let options: Vec<_> = a11y::descendants(&tree, disabled_id)
            .into_iter()
            .filter(|(_, option)| option.role() == Role::RadioButton)
            .collect();
        assert_eq!(options.len(), OPTIONS.len());
        assert!(options
            .iter()
            .all(|(_, option)| option.is_disabled() && option.toggled() == Some(Toggled::False)));
    }
}

fn published_group(
    cx: &mut TestAppContext,
    selected: Option<usize>,
) -> (ConsumerTree, TreeId, NodeId) {
    let mut form = Form::open(cx, move || group(selected, false, false).into_any_element());
    let tree = a11y::draw_tree(&mut form.visual);
    let tree_id = tree.tree_id;
    let (group_id, _) = a11y::find_in(&tree, a11y::root_id(&tree), Role::RadioGroup, NAME);
    (ConsumerTree::new(tree, true), tree_id, group_id)
}

#[gpui::test]
fn consumer_resolves_set_size_from_the_radio_group(cx: &mut TestAppContext) {
    let (tree, tree_id, group_id) = published_group(cx, Some(3));
    let state = tree.state();
    let group = state
        .node_by_tree_local_id(group_id, tree_id)
        .expect("drawn radio group");
    let options: Vec<_> = group.items(|_| FilterResult::Include).collect();
    assert_eq!(options.len(), OPTIONS.len());
    for (index, option) in options.iter().enumerate() {
        assert_eq!(option.size_of_set(), Some(OPTIONS.len()));
        // The consumer exposes zero-based positions; UIA and AT-SPI add one.
        assert_eq!(
            option.position_in_set().map(|position| position + 1),
            Some(index + 1)
        );
        assert_eq!(
            option.size_of_set_from_container(&|_| FilterResult::Include),
            Some(OPTIONS.len())
        );
    }
    assert_eq!(group.size_of_set(), Some(OPTIONS.len()));
}

#[gpui::test]
fn consumer_group_selection_contains_only_the_checked_radio(cx: &mut TestAppContext) {
    for selected in [Some(3), None] {
        let (tree, tree_id, group_id) = published_group(cx, selected);
        let state = tree.state();
        let group = state
            .node_by_tree_local_id(group_id, tree_id)
            .expect("drawn radio group");
        let selected_children: Vec<_> = group
            .items(|_| FilterResult::Include)
            .filter(|option| option.is_selected() == Some(true))
            .map(|option| option.label().expect("each option has a name"))
            .collect();
        assert_eq!(
            selected_children,
            selected
                .map(|index| OPTIONS[index].1)
                .into_iter()
                .collect::<Vec<_>>()
        );
    }
}
