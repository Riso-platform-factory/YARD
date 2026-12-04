#![cfg(feature = "dev")]

#[path = "support/tree_view_part_b.rs"]
mod support;

use gpui::{Modifiers, TestAppContext, VisualTestContext};
use std::collections::HashSet;
use support::{
    Event, PRIMARY, SELECT_ALL, TreeEntity, active, branch, click, draw, fixture, leaf, press_key,
    show,
};
use yard_ui::TreeSelectionMode::{Multiple, None as NoSelection, Single};

const SHIFT: Modifiers = Modifiers {
    shift: true,
    control: false,
    platform: false,
    ..PRIMARY
};

fn selected(visual: &VisualTestContext, tree: &TreeEntity, expected: &[usize]) {
    visual.read(|cx| {
        assert_eq!(
            tree.read(cx).selected_ids(),
            &expected.iter().copied().collect::<HashSet<_>>()
        );
    });
}

#[gpui::test]
fn pointer_gestures_and_selection_keys_follow_each_mode(cx: &mut TestAppContext) {
    for mode in [NoSelection, Single, Multiple] {
        let mut app = cx.new_app();
        let roots = vec![
            branch(90, vec![leaf(5), leaf(40)]),
            leaf(2),
            branch(80, vec![leaf(1)]),
        ];
        let (tree, _, _subscription) = fixture(&mut app, roots, mode, None);
        app.update(|cx| tree.update(cx, |tree, cx| tree.expand(&90, cx)));
        let mut visual = show(&mut app, &tree, 180.);
        draw(&mut visual);

        click(&mut visual, 1, Modifiers::default());
        assert_eq!(active(&visual, &tree), Some(5));
        selected(&visual, &tree, if mode == NoSelection { &[] } else { &[5] });

        click(&mut visual, 3, SHIFT);
        assert_eq!(active(&visual, &tree), Some(2));
        selected(
            &visual,
            &tree,
            match mode {
                NoSelection => &[],
                Single => &[2],
                Multiple => &[5, 40, 2],
            },
        );

        click(&mut visual, 2, PRIMARY);
        assert_eq!(active(&visual, &tree), Some(40));
        let after_toggle: &[usize] = match mode {
            NoSelection => &[],
            Single => &[40],
            Multiple => &[5, 2],
        };
        selected(&visual, &tree, after_toggle);

        press_key(&mut visual, "down");
        assert_eq!(active(&visual, &tree), Some(2));
        selected(&visual, &tree, after_toggle);
        press_key(&mut visual, "space");
        let after_space: &[usize] = match mode {
            NoSelection => &[],
            Single => &[2],
            Multiple => &[5],
        };
        selected(&visual, &tree, after_space);
        press_key(&mut visual, SELECT_ALL);
        selected(
            &visual,
            &tree,
            if mode == Multiple {
                &[90, 5, 40, 2, 80]
            } else {
                after_space
            },
        );
    }
}

#[gpui::test]
fn shifted_movement_extends_and_shrinks_from_the_anchor_only_in_multiple_mode(
    cx: &mut TestAppContext,
) {
    for mode in [NoSelection, Single, Multiple] {
        let mut app = cx.new_app();
        let (tree, _, _subscription) = fixture(&mut app, (0..30).map(leaf).collect(), mode, None);
        let mut visual = show(&mut app, &tree, 120.);
        draw(&mut visual);
        click(&mut visual, 2, Modifiers::default());

        for (key, target) in [
            ("shift-down", Some(3)),
            ("shift-up", Some(2)),
            ("shift-pagedown", None),
            ("shift-pageup", Some(2)),
            ("shift-home", Some(0)),
            ("shift-end", Some(29)),
        ] {
            press_key(&mut visual, key);
            let id = active(&visual, &tree).expect("active row");
            if let Some(target) = target {
                assert_eq!(id, target, "{key}");
            } else {
                assert!((4..29).contains(&id), "{key} moved to {id}");
            }
            let expected: Vec<_> = match mode {
                NoSelection => vec![],
                Single => vec![2],
                Multiple => (id.min(2)..=id.max(2)).collect(),
            };
            selected(&visual, &tree, &expected);
        }
    }
}

#[gpui::test]
fn collapse_prunes_hidden_selection_and_emits_changes_once(cx: &mut TestAppContext) {
    let (tree, events, _subscription) = fixture(
        cx,
        vec![branch(10, vec![leaf(20), leaf(30)]), leaf(40)],
        Multiple,
        None,
    );
    cx.update(|cx| tree.update(cx, |tree, cx| tree.expand(&10, cx)));
    let mut visual = show(cx, &tree, 150.);
    draw(&mut visual);
    click(&mut visual, 3, Modifiers::default());
    click(&mut visual, 2, PRIMARY);
    selected(&visual, &tree, &[30, 40]);
    assert_eq!(active(&visual, &tree), Some(30));
    events.borrow_mut().clear();

    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.collapse(&10, cx);
            tree.collapse(&10, cx);
        })
    });
    draw(&mut visual);
    selected(&visual, &tree, &[40]);
    assert_eq!(active(&visual, &tree), Some(10));
    press_key(&mut visual, "up");
    press_key(&mut visual, "home");

    let recorded = events.borrow();
    let active_changes: Vec<_> = recorded
        .iter()
        .filter_map(|event| match event {
            Event::ActiveChanged { id } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(active_changes, [Some(10)]);
    let selection_changes: Vec<_> = recorded
        .iter()
        .filter_map(|event| match event {
            Event::SelectionChanged {
                selected_ids,
                active_id,
            } => Some((selected_ids.clone(), *active_id)),
            _ => None,
        })
        .collect();
    assert_eq!(selection_changes, [(HashSet::from([40]), Some(10))]);
}

#[gpui::test]
fn repeated_single_selection_is_silent_and_unmodified_movement_emits_only_active(
    cx: &mut TestAppContext,
) {
    let (tree, events, _subscription) = fixture(cx, vec![leaf(1), leaf(2)], Single, None);
    let mut visual = show(cx, &tree, 100.);
    draw(&mut visual);
    click(&mut visual, 0, Modifiers::default());
    events.borrow_mut().clear();

    click(&mut visual, 0, Modifiers::default());
    press_key(&mut visual, "space");
    assert!(events.borrow().is_empty());
    press_key(&mut visual, "down");
    press_key(&mut visual, "down");
    assert!(matches!(
        events.borrow().as_slice(),
        [Event::ActiveChanged { id: Some(2) }]
    ));
    selected(&visual, &tree, &[1]);
}
