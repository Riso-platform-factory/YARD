#[path = "support/tree_view_part_b.rs"]
mod support;

use gpui::{
    FocusHandle, Focusable, InteractiveElement, IntoElement, KeyBinding, Modifiers, ParentElement,
    Styled, TestAppContext, VisualTestContext, div, px,
};
use std::{cell::Cell, rc::Rc, time::Duration};
use support::{
    Event, SELECT_ALL, TreeEntity, active, advance, bounds, branch, click_row, draw, fixture,
    focus, lazy, leaf, open, press_key, scripted_loader, viewport,
};
use yard_ui::{TreeSelectionMode::Multiple, v_flex};

gpui::actions!(tree_host_test, [NextTab, PreviousTab]);

struct Host {
    visual: VisualTestContext,
    before: FocusHandle,
    after: FocusHandle,
    leaked: Rc<Cell<usize>>,
}

fn host(cx: &mut TestAppContext, tree: &TreeEntity, height: f32) -> Host {
    let (before, after) = cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("tab", NextTab, Some("TreeHost")),
            KeyBinding::new("shift-tab", PreviousTab, Some("TreeHost")),
        ]);
        (
            cx.focus_handle().tab_index(0).tab_stop(true),
            cx.focus_handle().tab_index(2).tab_stop(true),
        )
    });
    let leaked = Rc::new(Cell::new(0));
    let rendered = tree.clone();
    let (first, last, leaks) = (before.clone(), after.clone(), leaked.clone());
    let visual = open(cx, 260., height + 50., move |_, _| {
        let leaks = leaks.clone();
        v_flex()
            .key_context("TreeHost")
            .on_key_down(move |_, _, _| leaks.set(leaks.get() + 1))
            .on_action(|_: &NextTab, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousTab, window, cx| window.focus_prev(cx))
            .child(div().id("before").h(px(16.)).track_focus(&first))
            .child(
                div()
                    .tab_index(1)
                    .tab_stop(false)
                    .tab_group()
                    .child(viewport(&rendered, height)),
            )
            .child(div().id("after").h(px(16.)).track_focus(&last))
            .into_any_element()
    });
    Host {
        visual,
        before,
        after,
        leaked,
    }
}

#[gpui::test]
fn tree_is_one_tab_stop_and_restores_its_active_row(cx: &mut TestAppContext) {
    let (tree, _, _subscription) = fixture(cx, (1..=8).map(leaf).collect(), Multiple, None);
    let Host {
        mut visual,
        before,
        after,
        ..
    } = host(cx, &tree, 130.);
    visual.update(|window, cx| {
        window.activate_window();
        before.focus(window, cx);
    });
    draw(&mut visual);

    press_key(&mut visual, "tab");
    assert!(visual.update(|window, cx| tree.read(cx).focus_handle(cx).is_focused(window)));
    press_key(&mut visual, "home");
    press_key(&mut visual, "down");
    assert_eq!(active(&visual, &tree), Some(2));
    press_key(&mut visual, "tab");
    assert!(visual.update(|window, _| after.is_focused(window)));
    press_key(&mut visual, "shift-tab");
    assert!(visual.update(|window, cx| tree.read(cx).focus_handle(cx).is_focused(window)));
    assert_eq!(active(&visual, &tree), Some(2));
    press_key(&mut visual, "shift-tab");
    assert!(visual.update(|window, _| before.is_focused(window)));
}

#[gpui::test]
fn arrows_traverse_and_toggle_branches_and_enter_or_double_click_act_on_the_row(
    cx: &mut TestAppContext,
) {
    let roots = vec![branch(1, vec![leaf(2), leaf(3)]), leaf(4)];
    let (tree, events, _subscription) = fixture(cx, roots, Multiple, None);
    let Host {
        mut visual, leaked, ..
    } = host(cx, &tree, 140.);
    focus(&mut visual, &tree);

    let expanded = |visual: &VisualTestContext| visual.read(|cx| tree.read(cx).is_expanded(&1));
    press_key(&mut visual, "home");
    press_key(&mut visual, "right");
    assert!(expanded(&visual));
    assert_eq!(active(&visual, &tree), Some(1));
    press_key(&mut visual, "right");
    assert_eq!(active(&visual, &tree), Some(2));
    press_key(&mut visual, "right");
    assert_eq!(active(&visual, &tree), Some(2), "right on a leaf");
    press_key(&mut visual, "down");
    assert_eq!(active(&visual, &tree), Some(3));
    press_key(&mut visual, "up");
    assert_eq!(active(&visual, &tree), Some(2));
    press_key(&mut visual, "enter");
    press_key(&mut visual, "left");
    assert_eq!(active(&visual, &tree), Some(1));
    assert!(expanded(&visual));
    press_key(&mut visual, "left");
    assert_eq!(active(&visual, &tree), Some(1));
    assert!(!expanded(&visual));

    click_row(&mut visual, 0, Modifiers::default(), 2);
    assert!(expanded(&visual));
    click_row(&mut visual, 0, Modifiers::default(), 2);
    assert!(!expanded(&visual));
    click_row(&mut visual, 1, Modifiers::default(), 2);
    let activations: Vec<_> = events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            Event::Activated { id } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(activations, [2, 4]);
    let expansions: Vec<_> = events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            Event::ExpandedChanged { id: 1, expanded } => Some(*expanded),
            _ => None,
        })
        .collect();
    assert_eq!(expansions, [true, false, true, false]);
    assert_eq!(leaked.get(), 0);
}

#[gpui::test]
fn page_and_corner_keys_reveal_active_row_and_bound_keys_stay_in_tree(cx: &mut TestAppContext) {
    let (tree, _, _subscription) = fixture(cx, (0..40).map(leaf).collect(), Multiple, None);
    let Host {
        mut visual, leaked, ..
    } = host(cx, &tree, 120.);
    focus(&mut visual, &tree);

    press_key(&mut visual, "home");
    let height = bounds(&mut visual, "TREE_VIEWPORT").size.height;
    let row_height = bounds(&mut visual, "tree/row/0").size.height;
    let page = (height / row_height).floor().max(1.) as usize;
    press_key(&mut visual, "pagedown");
    assert_eq!(active(&visual, &tree), Some(page));
    press_key(&mut visual, "pageup");
    assert_eq!(active(&visual, &tree), Some(0));

    let assert_revealed = |visual: &mut VisualTestContext, selector| {
        let viewport = bounds(visual, "TREE_VIEWPORT");
        let row = bounds(visual, selector);
        assert!(
            row.top() >= viewport.top() && row.bottom() <= viewport.bottom(),
            "{row:?} outside {viewport:?}"
        );
    };
    let mut corners = vec![("end", "home"), ("ctrl-end", "ctrl-home")];
    if cfg!(target_os = "macos") {
        corners.push(("cmd-down", "cmd-up"));
    }
    for (last, first) in corners {
        press_key(&mut visual, last);
        assert_eq!(active(&visual, &tree), Some(39));
        assert_revealed(&mut visual, "tree/row/39");
        press_key(&mut visual, first);
        assert_eq!(active(&visual, &tree), Some(0));
        assert_revealed(&mut visual, "tree/row/0");
    }

    for key in [
        "shift-up",
        "shift-down",
        "shift-pageup",
        "shift-pagedown",
        "shift-home",
        "shift-end",
        "space",
        SELECT_ALL,
        "escape",
    ] {
        press_key(&mut visual, key);
    }
    assert_eq!(leaked.get(), 0);
}

#[gpui::test]
fn star_expands_only_sibling_branches_including_lazy_ones(cx: &mut TestAppContext) {
    let delay = Duration::from_secs(1);
    let (loader, loads) = scripted_loader([(delay, Ok(vec![leaf(7)]))]);
    let roots = vec![
        branch(
            1,
            vec![leaf(2), branch(3, vec![branch(4, vec![leaf(5)])]), lazy(6)],
        ),
        branch(8, vec![]),
    ];
    let (tree, _, _subscription) = fixture(cx, roots, Multiple, Some(loader));
    let Host {
        mut visual, leaked, ..
    } = host(cx, &tree, 220.);
    focus(&mut visual, &tree);
    for key in ["home", "right", "right", "shift-8->*", "*"] {
        press_key(&mut visual, key);
    }
    assert_eq!(active(&visual, &tree), Some(2));
    visual.read(|cx| {
        let tree = tree.read(cx);
        assert!(tree.is_expanded(&3));
        assert!(tree.is_expanded(&6));
        assert!(!tree.is_expanded(&4));
        assert!(!tree.is_expanded(&8));
    });
    assert_eq!(*loads.started.borrow(), [6]);
    advance(cx, &mut visual, delay);
    assert_eq!(leaked.get(), 0);
}

#[gpui::test]
fn type_to_find_wraps_cycles_matches_and_ignores_hidden_or_synthetic_rows(cx: &mut TestAppContext) {
    let named = |id, label: &'static str| support::TestNode {
        label: label.into(),
        ..leaf(id)
    };
    let slow = Duration::from_secs(10);
    let (loader, _) = scripted_loader([
        (slow, Ok(vec![])),
        (Duration::ZERO, Err("ErrorSearchOnly".into())),
    ]);
    let roots = vec![
        named(0, "Start"),
        branch(1, vec![named(100, "az hidden")]),
        named(2, "Apricot"),
        named(3, "APPLE"),
        named(4, "Avocado"),
        named(5, "Maple"),
        support::TestNode {
            label: "Queued".into(),
            ..lazy(6)
        },
        support::TestNode {
            label: "Broken".into(),
            ..lazy(7)
        },
    ];
    let (tree, _, _subscription) = fixture(cx, roots, Multiple, Some(loader));
    cx.update(|cx| {
        tree.update(cx, |tree, cx| {
            tree.expand(&6, cx);
            tree.expand(&7, cx);
        })
    });
    let Host {
        mut visual, leaked, ..
    } = host(cx, &tree, 330.);
    focus(&mut visual, &tree);
    advance(cx, &mut visual, Duration::from_millis(1));
    assert_eq!(
        support::visible(&visual, &tree)
            .iter()
            .filter(|id| id.is_none())
            .count(),
        2
    );
    press_key(&mut visual, SELECT_ALL);
    visual.read(|cx| {
        assert_eq!(
            tree.read(cx).selected_ids(),
            &(0..=7).collect::<std::collections::HashSet<_>>()
        );
    });
    let steps = |visual: &mut VisualTestContext, keys: &[(&str, usize)]| {
        for &(key, expected) in keys {
            press_key(visual, key);
            assert_eq!(active(visual, &tree), Some(expected), "{key}");
        }
    };

    steps(
        &mut visual,
        &[("end", 7), ("a", 2), ("a", 3), ("a", 4), ("a", 2)],
    );
    press_key(&mut visual, "escape");
    // The 'az' prefix exists only inside the closed branch.
    steps(&mut visual, &[("home", 0), ("a", 2), ("z", 2)]);
    press_key(&mut visual, "escape");
    steps(&mut visual, &[("home", 0), ("a", 2), ("p", 2)]);
    advance(cx, &mut visual, Duration::from_secs(1));
    steps(&mut visual, &[("m", 5)]);
    // A navigation key or Escape clears the prefix even without waiting.
    steps(
        &mut visual,
        &[("down", 6), ("a", 2), ("escape", 2), ("m", 5)],
    );
    steps(
        &mut visual,
        &[
            ("escape", 5),
            ("c", 5), // "c" occurs only inside visible node labels.
            ("escape", 5),
            ("l", 5), // Loading placeholder.
            ("escape", 5),
            ("e", 5), // Error placeholder.
        ],
    );
    assert_eq!(leaked.get(), 0);
}

#[gpui::test]
fn second_letter_keeps_matching_row_and_fresh_letter_moves_on(cx: &mut TestAppContext) {
    let named = |id, label: &'static str| support::TestNode {
        label: label.into(),
        ..leaf(id)
    };
    let roots = vec![
        named(0, "Alpha"),
        named(1, "Share"),
        named(2, "Show"),
        named(3, "Shut"),
    ];
    let (tree, _, _subscription) = fixture(cx, roots, Multiple, None);
    let Host { mut visual, .. } = host(cx, &tree, 160.);
    focus(&mut visual, &tree);

    press_key(&mut visual, "home");
    press_key(&mut visual, "s");
    assert_eq!(active(&visual, &tree), Some(1));
    advance(cx, &mut visual, Duration::from_millis(100));
    press_key(&mut visual, "h");
    assert_eq!(active(&visual, &tree), Some(1));
    advance(cx, &mut visual, Duration::from_millis(100));
    press_key(&mut visual, "o");
    assert_eq!(active(&visual, &tree), Some(2));
    advance(cx, &mut visual, Duration::from_millis(700));
    press_key(&mut visual, "s");
    assert_eq!(active(&visual, &tree), Some(3));
}

#[gpui::test]
fn longer_prefix_moves_to_next_match_below_and_wraps_round_the_end(cx: &mut TestAppContext) {
    let named = |id, label: &'static str| support::TestNode {
        label: label.into(),
        ..leaf(id)
    };
    let roots = vec![
        named(0, "Shot"),
        named(1, "Alpha"),
        named(2, "Share"),
        named(3, "Show"),
    ];
    let (tree, _, _subscription) = fixture(cx, roots, Multiple, None);
    let Host { mut visual, .. } = host(cx, &tree, 160.);
    focus(&mut visual, &tree);

    press_key(&mut visual, "home");
    press_key(&mut visual, "down");
    assert_eq!(active(&visual, &tree), Some(1));
    press_key(&mut visual, "s");
    assert_eq!(active(&visual, &tree), Some(2));
    advance(cx, &mut visual, Duration::from_millis(100));
    press_key(&mut visual, "h");
    assert_eq!(active(&visual, &tree), Some(2));
    advance(cx, &mut visual, Duration::from_millis(100));
    press_key(&mut visual, "o");
    assert_eq!(active(&visual, &tree), Some(3));
    advance(cx, &mut visual, Duration::from_millis(100));
    press_key(&mut visual, "t");
    assert_eq!(active(&visual, &tree), Some(0));
}

#[gpui::test]
fn same_letter_twice_quickly_moves_to_next_match(cx: &mut TestAppContext) {
    let named = |id, label: &'static str| support::TestNode {
        label: label.into(),
        ..leaf(id)
    };
    let roots = vec![
        named(0, "Alpha"),
        named(1, "Share"),
        named(2, "Show"),
        named(3, "Shut"),
    ];
    let (tree, _, _subscription) = fixture(cx, roots, Multiple, None);
    let Host { mut visual, .. } = host(cx, &tree, 160.);
    focus(&mut visual, &tree);

    press_key(&mut visual, "home");
    for expected in [1, 2, 3, 1] {
        press_key(&mut visual, "s");
        assert_eq!(active(&visual, &tree), Some(expected));
        advance(cx, &mut visual, Duration::from_millis(100));
    }
}

#[gpui::test]
fn two_quick_letters_without_active_row_choose_first_match_from_top(cx: &mut TestAppContext) {
    let named = |id, label: &'static str| support::TestNode {
        label: label.into(),
        ..leaf(id)
    };
    let roots = vec![named(0, "Share"), named(1, "Show"), named(2, "Shut")];
    let (tree, _, _subscription) = fixture(cx, roots, Multiple, None);
    let Host { mut visual, .. } = host(cx, &tree, 160.);
    focus(&mut visual, &tree);
    assert_eq!(active(&visual, &tree), None);

    press_key(&mut visual, "s");
    assert_eq!(active(&visual, &tree), Some(0));
    advance(cx, &mut visual, Duration::from_millis(100));
    press_key(&mut visual, "h");
    assert_eq!(active(&visual, &tree), Some(0));
}

#[gpui::test]
fn placeholder_rows_are_neither_kept_nor_chosen_by_multi_letter_search(cx: &mut TestAppContext) {
    let named = |id, label: &'static str| support::TestNode {
        label: label.into(),
        ..leaf(id)
    };
    let slow = Duration::from_secs(10);
    let (loader, _) = scripted_loader([
        (slow, Ok(vec![])),
        (Duration::ZERO, Err("ErrorSearchOnly".into())),
    ]);
    let roots = vec![
        named(0, "Alpha"),
        support::TestNode {
            label: "Queued".into(),
            ..lazy(1)
        },
        support::TestNode {
            label: "Broken".into(),
            ..lazy(2)
        },
        named(3, "Erased"),
    ];
    let (tree, _, _subscription) = fixture(cx, roots, Multiple, Some(loader));
    cx.update(|cx| {
        tree.update(cx, |tree, cx| {
            tree.expand(&1, cx);
            tree.expand(&2, cx);
        })
    });
    let Host { mut visual, .. } = host(cx, &tree, 240.);
    focus(&mut visual, &tree);
    advance(cx, &mut visual, Duration::from_millis(1));

    press_key(&mut visual, "home");
    press_key(&mut visual, "l");
    advance(cx, &mut visual, Duration::from_millis(100));
    press_key(&mut visual, "o");
    assert_eq!(active(&visual, &tree), Some(0));

    // Move onto the error placeholder row under node 2.
    advance(cx, &mut visual, Duration::from_millis(700));
    press_key(&mut visual, "down");
    press_key(&mut visual, "down");
    press_key(&mut visual, "down");
    assert_eq!(active(&visual, &tree), None);
    press_key(&mut visual, "e");
    assert_eq!(active(&visual, &tree), Some(3));
    advance(cx, &mut visual, Duration::from_millis(100));
    press_key(&mut visual, "r");
    assert_eq!(active(&visual, &tree), Some(3));
}
