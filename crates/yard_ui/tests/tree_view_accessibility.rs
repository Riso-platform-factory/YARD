#![cfg(feature = "dev")]

#[path = "support/tree_view_part_b.rs"]
mod support;

use accesskit_consumer::Tree as ConsumerTree;
use gpui::{
    AppContext, Role, TestAppContext, VisualTestContext,
    accesskit::{Action, ActionRequest, Node, NodeId, TreeUpdate},
};
use std::time::Duration;
use support::{
    TestNode, TestTree, TreeEntity, advance, branch, draw, focus, lazy, leaf, press_key,
    scripted_loader, show,
};
use yard_ui::TreeSelectionMode::{self, Multiple, Single};

fn snapshot(visual: &mut VisualTestContext, tree: &TreeEntity) -> TreeUpdate {
    visual.update(|window, cx| tree.read(cx).debug_a11y_snapshot(window, cx))
}

fn root(update: &TreeUpdate) -> &Node {
    node(update, update.tree.as_ref().expect("AccessKit tree").root)
}

fn node(update: &TreeUpdate, id: NodeId) -> &Node {
    &update
        .nodes
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .expect("referenced node")
        .1
}

fn item<'a>(update: &'a TreeUpdate, label: &str) -> (NodeId, &'a Node) {
    let (id, node) = update
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(label))
        .unwrap_or_else(|| panic!("missing tree row {label:?}"));
    assert_eq!(node.role(), Role::TreeItem);
    (*id, node)
}

fn named_tree(
    cx: &mut TestAppContext,
    roots: Vec<TestNode>,
    mode: TreeSelectionMode,
) -> TreeEntity {
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        cx.new(|cx| {
            TestTree::new("tree", roots, cx)
                .unwrap()
                .with_selection_mode(mode)
                .with_aria_label("Workspace files")
        })
    })
}

#[gpui::test]
fn accesskit_tree_reports_sibling_metadata_and_selection_modes(cx: &mut TestAppContext) {
    for mode in [Multiple, Single, TreeSelectionMode::None] {
        let mut app = cx.new_app();
        let tree = named_tree(
            &mut app,
            vec![branch(0, vec![leaf(1), leaf(2)]), leaf(3)],
            mode,
        );
        let mut visual = show(&mut app, &tree, 180.);
        focus(&mut visual, &tree);
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&0, cx)));
        press_key(&mut visual, "home");
        press_key(&mut visual, "down");
        press_key(&mut visual, "space");
        draw(&mut visual);

        let update = snapshot(&mut visual, &tree);
        let root = root(&update);
        assert_eq!(root.role(), Role::Tree);
        assert_eq!(root.label(), Some("Workspace files"));
        assert_eq!(root.size_of_set(), None, "the tree is not a sibling set");
        assert_eq!(root.is_multiselectable(), mode == Multiple);
        assert_eq!(
            update
                .nodes
                .iter()
                .filter(|(_, n)| n.role() == Role::TreeItem)
                .count(),
            4
        );

        for (id, level, pos, expanded) in [
            (0, 0, 0, Some(true)),
            (1, 1, 0, None),
            (2, 1, 1, None),
            (3, 0, 1, None),
        ] {
            let (_, row) = item(&update, &format!("Node {id}"));
            assert_eq!(row.level(), Some(level));
            assert_eq!(row.position_in_set(), Some(pos));
            assert_eq!(row.size_of_set(), Some(2));
            assert_eq!(row.is_expanded(), expanded);
            assert_eq!(
                row.is_selected(),
                (mode != TreeSelectionMode::None).then_some(id == 1)
            );
            if expanded.is_none() {
                assert!(!row.supports_action(Action::Expand));
                assert!(!row.supports_action(Action::Collapse));
            }
        }

        let (active, _) = item(&update, "Node 1");
        assert_eq!(root.active_descendant(), Some(active));
        let consumer = ConsumerTree::new(update, true);
        assert_eq!(
            consumer
                .state()
                .focus()
                .expect("focused row")
                .label()
                .as_deref(),
            Some("Node 1")
        );
    }
}

#[gpui::test]
fn accesskit_expand_and_collapse_actions_change_the_branch(cx: &mut TestAppContext) {
    let tree = named_tree(cx, vec![branch(0, vec![leaf(1)])], Multiple);
    let mut visual = show(cx, &tree, 120.);
    focus(&mut visual, &tree);
    for (action, was_expanded) in [(Action::Expand, false), (Action::Collapse, true)] {
        let before = snapshot(&mut visual, &tree);
        let (target_node, row) = item(&before, "Node 0");
        assert_eq!(row.is_expanded(), Some(was_expanded));
        assert!(row.supports_action(action));
        let request = ActionRequest {
            action,
            target_tree: before.tree_id,
            target_node,
            data: None,
        };
        visual.update(|window, cx| {
            tree.update(cx, |tree, cx| {
                tree.debug_dispatch_a11y_action(request, window, cx);
            });
        });
        draw(&mut visual);
        let after = snapshot(&mut visual, &tree);
        assert_eq!(item(&after, "Node 0").1.is_expanded(), Some(!was_expanded));
        assert_eq!(
            after.nodes.iter().any(|(_, n)| n.label() == Some("Node 1")),
            !was_expanded
        );
        visual.read(|cx| assert_eq!(tree.read(cx).is_expanded(&0), !was_expanded));
    }
}

#[gpui::test]
fn active_description_and_lazy_placeholders_are_accessible(cx: &mut TestAppContext) {
    let delay = Duration::from_secs(1);
    let (loader, _) = scripted_loader([(delay, Err("Folder unavailable".into()))]);
    let tree = cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        cx.new(|cx| {
            TestTree::new("tree", vec![branch(0, vec![leaf(1), lazy(2), leaf(3)])], cx)
                .unwrap()
                .with_selection_mode(Multiple)
                .with_loader(loader)
        })
    });
    let mut visual = show(cx, &tree, 200.);
    focus(&mut visual, &tree);
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&0, cx)));
    for key in ["home", "down", "down", "space"] {
        press_key(&mut visual, key);
    }
    for (state, en, vi) in [
        (
            "closed",
            &["closed", "collapsed"][..],
            &["đóng", "thu gọn"][..],
        ),
        ("loading", &["loading"][..], &["đang tải"][..]),
        ("open", &["open", "expanded"][..], &["mở"][..]),
    ] {
        if state == "loading" {
            visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&2, cx)));
        } else if state == "open" {
            visual.update(|_, cx| {
                tree.update(cx, |tree, cx| {
                    tree.set_children(&2, vec![leaf(4)], cx).unwrap();
                })
            });
        }
        for (locale, levels, positions, selected, states) in [
            ("en", &["level 2"][..], &["2 of 3"][..], "selected", en),
            (
                "vi",
                &["cấp 2", "mức 2"][..],
                &["2 trên 3", "2 trên tổng số 3"][..],
                "đã chọn",
                vi,
            ),
        ] {
            visual.update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some(locale)));
            draw(&mut visual);
            let update = snapshot(&mut visual, &tree);
            let (id, row) = item(&update, "Node 2");
            assert_eq!(root(&update).active_descendant(), Some(id));
            let desc = row
                .description()
                .expect("active row description")
                .to_lowercase();
            for fragments in [levels, positions, states] {
                assert!(
                    fragments.iter().any(|fragment| desc.contains(*fragment)),
                    "{locale}/{state}: {desc:?} lacks any of {fragments:?}"
                );
            }
            assert!(
                desc.split([',', ';', '.'])
                    .any(|part| part.trim() == selected),
                "{locale}/{state}: expected selected state in {desc:?}"
            );
            assert!(
                item(&update, "Node 1")
                    .1
                    .description()
                    .is_none_or(str::is_empty)
            );
        }
        if state == "loading" {
            let update = snapshot(&mut visual, &tree);
            let (id, loading) = item(&update, "Đang tải…");
            assert_eq!(loading.level(), Some(2));
            assert_eq!(loading.is_selected(), None);
            assert_eq!(loading.is_expanded(), None);
            assert!(!loading.supports_action(Action::Click));
            assert_ne!(root(&update).active_descendant(), Some(id));

            visual.update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some("en")));
            advance(cx, &mut visual, delay);
            press_key(&mut visual, "down");
            let failed = snapshot(&mut visual, &tree);
            let (id, retry) = failed
                .nodes
                .iter()
                .find(|(_, n)| {
                    n.role() == Role::TreeItem
                        && n.label().is_some_and(|s| {
                            s.contains("Folder unavailable") && s.contains("Retry")
                        })
                })
                .expect("error row announces the failure and Retry");
            assert_eq!(retry.level(), Some(2));
            assert_eq!(retry.is_selected(), None);
            assert_eq!(retry.is_expanded(), None);
            assert!(retry.supports_action(Action::Click));
            assert_eq!(root(&failed).active_descendant(), Some(*id));
            press_key(&mut visual, "up");
        }
    }
}

#[gpui::test]
fn loading_refresh_and_kept_children_share_a_sibling_set(cx: &mut TestAppContext) {
    assert_refresh_sibling_set(cx, false);
}

#[gpui::test]
fn failed_refresh_and_kept_children_share_a_sibling_set(cx: &mut TestAppContext) {
    assert_refresh_sibling_set(cx, true);
}

fn assert_refresh_sibling_set(cx: &mut TestAppContext, wait_for_failure: bool) {
    let delay = Duration::from_secs(1);
    let (loader, _) = scripted_loader([
        (delay, Ok(vec![leaf(1), leaf(2)])),
        (delay, Err("Refresh failed".into())),
    ]);
    let tree = cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        cx.new(|cx| {
            TestTree::new("tree", vec![lazy(0)], cx)
                .unwrap()
                .with_loader(loader)
        })
    });
    let mut visual = show(cx, &tree, 200.);
    focus(&mut visual, &tree);
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&0, cx)));
    advance(cx, &mut visual, delay);
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.reload_children(&0, cx)));
    draw(&mut visual);

    let placeholder = if wait_for_failure {
        advance(cx, &mut visual, delay);
        "Refresh failed"
    } else {
        "Loading…"
    };
    let update = snapshot(&mut visual, &tree);
    let status = update
        .nodes
        .iter()
        .find_map(|(_, node)| {
            (node.role() == Role::TreeItem
                && node
                    .label()
                    .is_some_and(|label| label.starts_with(placeholder)))
            .then_some(node)
        })
        .expect("refresh placeholder is built");
    for (position, row) in [status, item(&update, "Node 1").1, item(&update, "Node 2").1]
        .into_iter()
        .enumerate()
    {
        assert_eq!(row.level(), Some(1));
        assert_eq!(
            row.position_in_set(),
            Some(position),
            "{placeholder}: {:?}",
            row.label()
        );
        assert_eq!(
            row.size_of_set(),
            Some(3),
            "{placeholder}: {:?}",
            row.label()
        );
    }
}

#[gpui::test]
fn far_scroll_exposes_exactly_built_rows_with_logical_sibling_positions(cx: &mut TestAppContext) {
    let count = 25_000;
    let tree = named_tree(
        cx,
        vec![branch(0, (1..=count).map(leaf).collect()), leaf(count + 1)],
        Multiple,
    );
    let mut visual = show(cx, &tree, 170.);
    focus(&mut visual, &tree);
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&0, cx)));
    for target in [count / 2, count] {
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.scroll_to_row(target, cx)));
        draw(&mut visual);
        let built = visual.read(|cx| tree.read(cx).built_range());
        assert!(built.contains(&target));
        assert!((1..30).contains(&built.len()), "{built:?}");
        let update = snapshot(&mut visual, &tree);
        assert_eq!(
            update
                .nodes
                .iter()
                .filter(|(_, n)| n.role() == Role::TreeItem)
                .count(),
            built.len()
        );
        assert_eq!(
            root(&update).active_descendant(),
            None,
            "the active branch is offscreen"
        );
        for index in built {
            let (_, row) = item(&update, &format!("Node {index}"));
            if index <= count {
                assert_eq!(row.level(), Some(1));
                assert_eq!(row.position_in_set(), Some(index - 1));
                assert_eq!(row.size_of_set(), Some(count));
            } else {
                assert_eq!(row.level(), Some(0));
                assert_eq!(row.position_in_set(), Some(1));
                assert_eq!(row.size_of_set(), Some(2));
            }
        }
        let _ = ConsumerTree::new(update, true);
    }
}
