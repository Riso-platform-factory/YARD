#![cfg(feature = "dev")]

#[path = "support/tree_view.rs"]
mod support;
#[path = "support/virtual_list.rs"]
mod visual_support;

use gpui::{AppContext, IntoElement, TestAppContext, div};
use std::{cell::RefCell, rc::Rc};
use support::{TestTree, branch, leaf, viewport};
use visual_support::{draw_once, open};

fn assert_rows(tree: &TestTree, expected: &[usize]) {
    assert_eq!(tree.visible_count(), expected.len());
    for (index, id) in expected.iter().enumerate() {
        assert_eq!(tree.visible_id_at(index), Some(id), "visible row {index}");
    }
    assert_eq!(tree.visible_id_at(expected.len()), None);
}

#[gpui::test]
fn hidden_mutations_do_no_work_over_visible_rows(cx: &mut TestAppContext) {
    use std::cell::Cell;
    use yard_ui::{TreeChildren, TreeNode, TreeView};

    thread_local! {
        static VISIBLE_ID_CLONES: Cell<usize> = const { Cell::new(0) };
    }

    #[derive(Debug, PartialEq, Eq, Hash)]
    struct Id(usize);

    impl Clone for Id {
        fn clone(&self) -> Self {
            if self.0 == 9 {
                VISIBLE_ID_CLONES.set(VISIBLE_ID_CLONES.get() + 1);
            }
            Self(self.0)
        }
    }

    fn node(id: usize, children: TreeChildren<Id>) -> TreeNode<Id> {
        TreeNode {
            id: Id(id),
            label: "".into(),
            data: (),
            children,
        }
    }

    cx.update(|cx| {
        yard_ui::init(cx);
        let roots = vec![
            node(
                0,
                TreeChildren::Loaded(vec![node(
                    1,
                    TreeChildren::Loaded(vec![node(2, TreeChildren::Leaf)]),
                )]),
            ),
            node(9, TreeChildren::Leaf),
        ];
        let tree = cx.new(|cx| TreeView::new("tree", roots, cx).unwrap());
        tree.update(cx, |tree, cx| {
            let ids = |tree: &TreeView<Id>| {
                (0..tree.visible_count())
                    .map(|index| tree.visible_id_at(index).unwrap().0)
                    .collect::<Vec<_>>()
            };
            VISIBLE_ID_CLONES.set(0);
            tree.expand(&Id(1), cx);
            assert!(tree.is_expanded(&Id(1)));
            assert_eq!(ids(tree), [0, 9]);
            let hidden_expand = VISIBLE_ID_CLONES.replace(0);

            tree.collapse(&Id(1), cx);
            assert!(!tree.is_expanded(&Id(1)));
            assert_eq!(ids(tree), [0, 9]);
            let hidden_collapse = VISIBLE_ID_CLONES.replace(0);

            tree.set_children(&Id(1), vec![node(3, TreeChildren::Leaf)], cx)
                .unwrap();
            assert_eq!(ids(tree), [0, 9]);
            let hidden_replace = VISIBLE_ID_CLONES.replace(0);

            tree.expand(&Id(0), cx);
            assert_eq!(ids(tree), [0, 1, 9]);
            let visible_expand = VISIBLE_ID_CLONES.replace(0);
            tree.expand(&Id(1), cx);
            assert_eq!(ids(tree), [0, 1, 3, 9]);
            let reveal_replacement = VISIBLE_ID_CLONES.replace(0);
            tree.set_children(&Id(1), vec![node(4, TreeChildren::Leaf)], cx)
                .unwrap();
            assert_eq!(ids(tree), [0, 1, 4, 9]);
            let visible_replace = VISIBLE_ID_CLONES.replace(0);
            tree.collapse(&Id(1), cx);
            assert_eq!(ids(tree), [0, 1, 9]);
            let visible_collapse = VISIBLE_ID_CLONES.replace(0);

            // A full pass clones an unrelated visible ID once into the row
            // and once into its index. No mutation directly touches ID 9.
            let clone_counts = [
                hidden_expand,
                hidden_collapse,
                hidden_replace,
                visible_expand,
                reveal_replacement,
                visible_replace,
                visible_collapse,
            ];
            assert_eq!(clone_counts, [0, 0, 0, 2, 2, 2, 2]);
        });
    });
}

#[gpui::test]
fn flattening_respects_branch_order_and_model_updates(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        let tree = cx.new(|cx| TestTree::new("tree", vec![], cx).unwrap());
        tree.update(cx, |tree, cx| {
            assert_rows(tree, &[]);
            tree.set_roots(vec![leaf(9)], cx).unwrap();
            assert_rows(tree, &[9]);

            tree.set_roots(
                vec![branch(10, vec![branch(3, vec![leaf(7)]), leaf(2)]), leaf(1)],
                cx,
            )
            .unwrap();
            assert_rows(tree, &[10, 1]);
            tree.expand(&10, cx);
            assert!(tree.is_expanded(&10));
            assert_rows(tree, &[10, 3, 2, 1]);
            tree.toggle_expanded(&3, cx);
            assert_rows(tree, &[10, 3, 7, 2, 1]);
            tree.collapse(&3, cx);
            assert!(!tree.is_expanded(&3));
            assert_rows(tree, &[10, 3, 2, 1]);

            tree.set_children(&3, vec![leaf(8), leaf(7)], cx).unwrap();
            assert_rows(tree, &[10, 3, 2, 1]);
            tree.expand(&3, cx);
            assert_rows(tree, &[10, 3, 8, 7, 2, 1]);
            tree.set_children(&3, vec![leaf(7), leaf(6)], cx).unwrap();
            assert_rows(tree, &[10, 3, 7, 6, 2, 1]);

            tree.collapse_all(cx);
            assert!(!tree.is_expanded(&3));
            assert!(!tree.is_expanded(&10));
            assert_rows(tree, &[10, 1]);
            tree.expand(&1, cx);
            assert!(!tree.is_expanded(&1));
            assert_rows(tree, &[10, 1]);
            tree.set_roots(vec![], cx).unwrap();
            assert_rows(tree, &[]);
        });
    });
}

#[gpui::test]
fn duplicate_updates_preserve_the_model_and_expansion(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        let tree = cx
            .new(|cx| TestTree::new("tree", vec![branch(1, vec![leaf(2)]), leaf(3)], cx).unwrap());
        tree.update(cx, |tree, cx| {
            tree.expand(&1, cx);
            for roots in [
                vec![leaf(40), leaf(40)],
                vec![branch(40, vec![leaf(41)]), branch(42, vec![leaf(41)])],
            ] {
                assert!(tree.set_roots(roots, cx).is_err());
                assert!(tree.is_expanded(&1));
                assert_rows(tree, &[1, 2, 3]);
            }
            // Sibling duplicates, a collision outside the replaced subtree,
            // and a collision with the parent itself.
            for children in [vec![leaf(4), leaf(4)], vec![leaf(3)], vec![leaf(1)]] {
                assert!(tree.set_children(&1, children, cx).is_err());
                assert!(tree.is_expanded(&1));
                assert_rows(tree, &[1, 2, 3]);
            }
            tree.collapse(&1, cx);
            tree.expand(&1, cx);
            assert_rows(tree, &[1, 2, 3]);
        });
    });
}

#[gpui::test]
fn row_builder_is_bounded_on_a_multilevel_tree_and_after_jumps(cx: &mut TestAppContext) {
    let built = Rc::new(RefCell::new(Vec::new()));
    let tree = cx.update(|cx| {
        yard_ui::init(cx);
        let observed = built.clone();
        cx.new(|cx| {
            TestTree::new("tree", vec![], cx)
                .unwrap()
                .render_node(move |node, _, _, _| {
                    observed.borrow_mut().push(node.id);
                    div().into_any_element()
                })
        })
    });
    let rendered = tree.clone();
    let mut visual = open(cx, 260., 180., move |_, _| {
        viewport(&rendered, 120.).into_any_element()
    });
    draw_once(&mut visual);
    assert!(built.borrow().is_empty());

    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.set_roots(vec![leaf(9)], cx).unwrap()));
    draw_once(&mut visual);
    assert!(!built.borrow().is_empty());
    assert!(built.borrow().iter().all(|id| *id == 9));
    assert_eq!(visual.read(|cx| tree.read(cx).built_range()), 0..1);

    // Root plus nine branches of 11,111 nodes. IDs equal flattened indices
    // when every branch is open.
    let branches = (0..9)
        .map(|index| {
            let id = 1 + index * 11_111;
            branch(id, (id + 1..id + 11_111).map(leaf).collect())
        })
        .collect();
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.set_roots(vec![branch(0, branches)], cx).unwrap();
            assert_rows(tree, &[0]);
            tree.expand(&0, cx);
            assert_eq!(tree.visible_count(), 10);
            for index in 0..9 {
                tree.expand(&(1 + index * 11_111), cx);
            }
            assert_eq!(tree.visible_count(), 100_000);
        });
    });

    for requested in [0, 50_000, 99_999, 123] {
        built.borrow_mut().clear();
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| tree.scroll_to_row(requested, cx));
        });
        draw_once(&mut visual);
        let range = visual.read(|cx| tree.read(cx).built_range());
        assert!(range.contains(&requested), "jump to {requested}: {range:?}");
        assert!(range.end <= 100_000 && range.len() <= 10, "{range:?}");
        let calls = built.borrow();
        // GPUI can also request the first row to measure a uniform list.
        assert!(
            calls.len() <= range.len() + 2,
            "unexpected builder calls: {calls:?}"
        );
        assert!(
            range.clone().all(|id| calls.contains(&id)),
            "{range:?}: {calls:?}"
        );
        assert!(
            calls.iter().all(|id| *id == 0 || range.contains(id)),
            "{calls:?}"
        );
    }
}
