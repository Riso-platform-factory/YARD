#[path = "support/tree_view_part_b.rs"]
mod support;
#[path = "support/text_area_text_system.rs"]
#[allow(dead_code)]
mod text_system;

use gpui::{
    AppContext, Bounds, Modifiers, Pixels, Role, TestAppContext, VisualTestContext,
    accesskit::{Action, Node, NodeId, TreeUpdate},
    px,
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    future::poll_fn,
    rc::Rc,
    sync::{Arc, Mutex},
    task::{Poll, Waker},
    time::{Duration, Instant},
};
use support::{
    Event, PRIMARY, TestNode, TestTree, TreeChildren, TreeEntity, active, advance, branch, click,
    draw, fixture, focus, init_scale_settings, lazy, leaf, press_key, scripted_loader, show,
    visible,
    visual_support::{assert_near, wheel},
};
use yard_ui::{
    Reveal, TreeEdit, TreeNode,
    TreeSelectionMode::{Multiple, None as NoSelection, Single},
    TreeView, TreeViewError,
};

fn named_leaf(id: usize, label: &str) -> TestNode {
    TestNode {
        id,
        label: label.to_owned().into(),
        data: "",
        children: TreeChildren::Leaf,
    }
}

fn named_branch(id: usize, label: &str, children: Vec<TestNode>) -> TestNode {
    TestNode {
        children: TreeChildren::Loaded(children),
        ..named_leaf(id, label)
    }
}

fn assert_visible(visual: &VisualTestContext, tree: &TreeEntity, expected: &[Option<usize>]) {
    assert_eq!(visible(visual, tree), expected);
}

fn snapshot(visual: &mut VisualTestContext, tree: &TreeEntity) -> TreeUpdate {
    visual.update(|window, cx| tree.read(cx).debug_a11y_snapshot(window, cx))
}

fn a11y_item<'a>(update: &'a TreeUpdate, label: &str) -> (NodeId, &'a Node) {
    let (id, node) = update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::TreeItem && node.label() == Some(label))
        .unwrap_or_else(|| panic!("missing a11y row {label:?} in {:?}", update.nodes));
    (*id, node)
}

fn a11y_labels(update: &TreeUpdate) -> Vec<&str> {
    update
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::TreeItem)
        .filter_map(|(_, node)| node.label())
        .collect()
}

fn selected(visual: &VisualTestContext, tree: &TreeEntity) -> HashSet<usize> {
    visual.read(|cx| tree.read(cx).selected_ids().clone())
}

fn static_selector(selector: &str) -> &'static str {
    thread_local! {
        static SELECTORS: RefCell<HashSet<&'static str>> = RefCell::new(HashSet::new());
    }
    SELECTORS.with(|cache| {
        if let Some(&existing) = cache.borrow().get(selector) {
            return existing;
        }
        let leaked: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        cache.borrow_mut().insert(leaked);
        leaked
    })
}

fn debug_rect(visual: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    visual
        .debug_bounds(static_selector(selector))
        .unwrap_or_else(|| panic!("missing debug bounds for {selector:?}"))
}

fn first_visible_row(
    visual: &mut VisualTestContext,
    tree: &TreeEntity,
    viewport: Bounds<Pixels>,
) -> (usize, Bounds<Pixels>) {
    let count = visual.read(|cx| tree.read(cx).visible_count());
    let (index, rect) = (0..count)
        .find_map(|index| {
            let rect = visual.debug_bounds(static_selector(&format!("tree/row/{index}")))?;
            (rect.bottom() > viewport.top() + px(0.5) && rect.top() < viewport.bottom() - px(0.5))
                .then_some((index, rect))
        })
        .unwrap_or_else(|| panic!("no visible row in {viewport:?}"));
    let id = visual.read(|cx| *tree.read(cx).visible_id_at(index).expect("node id"));
    (id, rect)
}

fn edit(
    visual: &mut VisualTestContext,
    tree: &TreeEntity,
    edits: impl IntoIterator<Item = TreeEdit<usize, &'static str>>,
) -> Result<(), TreeViewError> {
    let result = visual.update(|_, cx| tree.update(cx, |tree, cx| tree.edit(edits, cx)));
    draw(visual);
    result
}

#[derive(Default)]
struct ManualReply {
    ready: Cell<bool>,
    waker: RefCell<Option<Waker>>,
}

#[derive(Default)]
struct ManualLoads {
    started: RefCell<Vec<usize>>,
    finished: RefCell<Vec<usize>>,
    replies: RefCell<HashMap<usize, std::collections::VecDeque<Rc<ManualReply>>>>,
    queues: RefCell<HashMap<usize, std::collections::VecDeque<support::LoadResult>>>,
}

impl ManualLoads {
    fn push(&self, id: usize, result: support::LoadResult) {
        self.queues
            .borrow_mut()
            .entry(id)
            .or_default()
            .push_back(result);
    }

    fn count_started(&self, id: usize) -> usize {
        self.started.borrow().iter().filter(|&&s| s == id).count()
    }

    fn count_finished(&self, id: usize) -> usize {
        self.finished.borrow().iter().filter(|&&f| f == id).count()
    }

    fn wake_reply(reply: &Rc<ManualReply>) {
        reply.ready.set(true);
        if let Some(waker) = reply.waker.borrow_mut().take() {
            waker.wake();
        }
    }

    fn finish_all(&self, id: usize, visual: &mut VisualTestContext) {
        let replies: Vec<_> = self
            .replies
            .borrow_mut()
            .remove(&id)
            .unwrap_or_else(|| panic!("no pending load for {id}"))
            .into_iter()
            .collect();
        for reply in &replies {
            Self::wake_reply(reply);
        }
        visual.run_until_parked();
        visual.update(|window, cx| window.simulate_next_frame(cx));
        draw(visual);
    }

    fn finish_next(&self, id: usize, visual: &mut VisualTestContext) {
        self.finish_all(id, visual);
    }

    fn loader(self: &Rc<Self>) -> support::Loader {
        let loads = self.clone();
        Rc::new(move |&id, cx| {
            loads.started.borrow_mut().push(id);
            let result = loads
                .queues
                .borrow_mut()
                .entry(id)
                .or_default()
                .pop_front()
                .unwrap_or_else(|| panic!("unexpected load for {id}"));
            let reply = Rc::new(ManualReply::default());
            loads
                .replies
                .borrow_mut()
                .entry(id)
                .or_default()
                .push_back(reply.clone());
            let loads = loads.clone();
            cx.spawn(async move |_| {
                poll_fn(|cx| {
                    if reply.ready.get() {
                        Poll::Ready(())
                    } else {
                        *reply.waker.borrow_mut() = Some(cx.waker().clone());
                        Poll::Pending
                    }
                })
                .await;
                loads.finished.borrow_mut().push(id);
                result
            })
        })
    }
}

fn finish_frame(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| window.simulate_next_frame(cx));
    draw(visual);
}

#[derive(Clone, Copy)]
enum ReplacePath {
    SetRoots,
    SetChildren,
    FinishedLoad,
}

impl ReplacePath {
    const ALL: [Self; 3] = [Self::SetRoots, Self::SetChildren, Self::FinishedLoad];

    fn name(self) -> &'static str {
        match self {
            Self::SetRoots => "set_roots",
            Self::SetChildren => "set_children",
            Self::FinishedLoad => "finished_load",
        }
    }
}

fn setup_replace_fixture(
    cx: &mut TestAppContext,
    path: ReplacePath,
    initial_children: Vec<TestNode>,
    loads: &Rc<ManualLoads>,
) -> (
    TreeEntity,
    VisualTestContext,
    support::Events,
    gpui::Subscription,
) {
    let roots = match path {
        ReplacePath::SetRoots => initial_children,
        ReplacePath::SetChildren => vec![branch(0, initial_children)],
        ReplacePath::FinishedLoad => {
            loads.push(0, Ok(initial_children));
            vec![lazy(0)]
        }
    };
    let (tree, events, sub) = fixture(cx, roots, Multiple, Some(loads.loader()));
    let mut visual = show(cx, &tree, 320.);
    focus(&mut visual, &tree);
    match path {
        ReplacePath::SetRoots => {}
        ReplacePath::SetChildren => {
            visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&0, cx)));
            draw(&mut visual);
        }
        ReplacePath::FinishedLoad => {
            visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&0, cx)));
            draw(&mut visual);
            loads.finish_next(0, &mut visual);
        }
    }
    (tree, visual, events, sub)
}

fn apply_replace(
    path: ReplacePath,
    visual: &mut VisualTestContext,
    tree: &TreeEntity,
    loads: &Rc<ManualLoads>,
    new_nodes: Vec<TestNode>,
) {
    match path {
        ReplacePath::SetRoots => {
            visual.update(|_, cx| {
                tree.update(cx, |tree, cx| tree.set_roots(new_nodes, cx).unwrap());
            });
            draw(visual);
        }
        ReplacePath::SetChildren => {
            visual.update(|_, cx| {
                tree.update(cx, |tree, cx| tree.set_children(&0, new_nodes, cx).unwrap());
            });
            draw(visual);
        }
        ReplacePath::FinishedLoad => {
            loads.push(0, Ok(new_nodes));
            visual.update(|_, cx| tree.update(cx, |tree, cx| tree.reload_children(&0, cx)));
            draw(visual);
            loads.finish_next(0, visual);
        }
    }
}

#[gpui::test]
fn insert_at_root_and_branch_positions_and_deep_subtree(cx: &mut TestAppContext) {
    let (loader, loads) = scripted_loader([(Duration::ZERO, Ok(vec![leaf(91)]))]);
    let (tree, _, _sub) = fixture(
        cx,
        vec![branch(10, vec![leaf(11), leaf(12)]), leaf(20)],
        NoSelection,
        Some(loader),
    );
    let mut visual = show(cx, &tree, 360.);
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&10, cx)));
    draw(&mut visual);

    // Root: first, middle, end, past end.
    edit(
        &mut visual,
        &tree,
        [TreeEdit::Insert {
            parent: None,
            index: 0,
            node: leaf(1),
        }],
    )
    .unwrap();
    edit(
        &mut visual,
        &tree,
        [TreeEdit::Insert {
            parent: None,
            index: 2,
            node: leaf(2),
        }],
    )
    .unwrap();
    edit(
        &mut visual,
        &tree,
        [TreeEdit::Insert {
            parent: None,
            index: 4,
            node: leaf(3),
        }],
    )
    .unwrap();
    edit(
        &mut visual,
        &tree,
        [TreeEdit::Insert {
            parent: None,
            index: 99,
            node: leaf(4),
        }],
    )
    .unwrap();
    assert_visible(
        &visual,
        &tree,
        &[
            Some(1),
            Some(10),
            Some(11),
            Some(12),
            Some(2),
            Some(20),
            Some(3),
            Some(4),
        ],
    );

    // Branch: first, middle, end, past end.
    edit(
        &mut visual,
        &tree,
        [
            TreeEdit::Insert {
                parent: Some(10),
                index: 0,
                node: leaf(100),
            },
            TreeEdit::Insert {
                parent: Some(10),
                index: 2,
                node: leaf(101),
            },
            TreeEdit::Insert {
                parent: Some(10),
                index: 4,
                node: leaf(102),
            },
            TreeEdit::Insert {
                parent: Some(10),
                index: usize::MAX,
                node: leaf(103),
            },
        ],
    )
    .unwrap();
    assert_visible(
        &visual,
        &tree,
        &[
            Some(1),
            Some(10),
            Some(100),
            Some(11),
            Some(101),
            Some(12),
            Some(102),
            Some(103),
            Some(2),
            Some(20),
            Some(3),
            Some(4),
        ],
    );

    // Deep subtree and lazy node under a branch.
    let deep = branch(30, vec![branch(31, vec![branch(32, vec![leaf(33)])])]);
    edit(
        &mut visual,
        &tree,
        [
            TreeEdit::Insert {
                parent: Some(10),
                index: 0,
                node: deep,
            },
            TreeEdit::Insert {
                parent: None,
                index: usize::MAX,
                node: lazy(90),
            },
        ],
    )
    .unwrap();
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.expand(&30, cx);
            tree.expand(&31, cx);
            tree.expand(&32, cx);
        });
    });
    draw(&mut visual);
    let update = snapshot(&mut visual, &tree);
    assert_eq!(a11y_item(&update, "Node 30").1.level(), Some(1));
    assert_eq!(a11y_item(&update, "Node 31").1.level(), Some(2));
    assert_eq!(a11y_item(&update, "Node 32").1.level(), Some(3));
    assert_eq!(a11y_item(&update, "Node 33").1.level(), Some(4));

    // Inserting under a leaf makes it a branch.
    let leaf_before = snapshot(&mut visual, &tree);
    assert_eq!(a11y_item(&leaf_before, "Node 20").1.is_expanded(), None);
    edit(
        &mut visual,
        &tree,
        [TreeEdit::Insert {
            parent: Some(20),
            index: 0,
            node: leaf(21),
        }],
    )
    .unwrap();
    let leaf_after = snapshot(&mut visual, &tree);
    let (_, promoted) = a11y_item(&leaf_after, "Node 20");
    assert_eq!(promoted.is_expanded(), Some(false));
    assert!(promoted.supports_action(Action::Expand));
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&20, cx)));
    draw(&mut visual);
    assert!(visual.read(|cx| {
        let tree = tree.read(cx);
        (0..tree.visible_count()).any(|i| tree.visible_id_at(i) == Some(&21))
    }));

    // Inserted lazy node loads when expanded.
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&90, cx)));
    advance(cx, &mut visual, Duration::from_millis(1));
    assert_eq!(*loads.started.borrow(), [90]);
    assert!(visual.read(|cx| {
        let tree = tree.read(cx);
        (0..tree.visible_count()).any(|i| tree.visible_id_at(i) == Some(&91))
    }));
}

#[gpui::test]
fn remove_at_root_and_branch_and_last_child_leaves_empty_branch(cx: &mut TestAppContext) {
    let (loader, loads) = scripted_loader([(Duration::ZERO, Ok(vec![leaf(51)]))]);
    let (tree, _, _sub) = fixture(
        cx,
        vec![
            leaf(1),
            branch(2, vec![leaf(21), leaf(22), leaf(23)]),
            branch(3, vec![branch(31, vec![leaf(32)])]),
            lazy(50),
            leaf(4),
        ],
        NoSelection,
        Some(loader),
    );
    let mut visual = show(cx, &tree, 300.);
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.expand(&2, cx);
            tree.expand(&3, cx);
            tree.expand(&31, cx);
            tree.expand(&50, cx);
        });
    });
    advance(cx, &mut visual, Duration::from_millis(1));
    assert_eq!(*loads.started.borrow(), [50]);

    // Remove first, middle, end at branch and at root.
    edit(
        &mut visual,
        &tree,
        [
            TreeEdit::Remove { id: 21 },
            TreeEdit::Remove { id: 23 },
            TreeEdit::Remove { id: 1 },
            TreeEdit::Remove { id: 4 },
        ],
    )
    .unwrap();
    assert_visible(
        &visual,
        &tree,
        &[
            Some(2),
            Some(22),
            Some(3),
            Some(31),
            Some(32),
            Some(50),
            Some(51),
        ],
    );

    // Removing the middle/deep subtree removes descendants too.
    edit(&mut visual, &tree, [TreeEdit::Remove { id: 3 }]).unwrap();
    assert_visible(&visual, &tree, &[Some(2), Some(22), Some(50), Some(51)]);
    assert_eq!(
        edit(&mut visual, &tree, [TreeEdit::Remove { id: 32 }]),
        Err(TreeViewError::UnknownNode)
    );

    // Removing the last child leaves an empty branch (both known and formerly lazy).
    edit(
        &mut visual,
        &tree,
        [TreeEdit::Remove { id: 22 }, TreeEdit::Remove { id: 51 }],
    )
    .unwrap();
    assert_visible(&visual, &tree, &[Some(2), Some(50)]);
    let update = snapshot(&mut visual, &tree);
    assert_eq!(a11y_item(&update, "Node 2").1.is_expanded(), Some(true));
    assert_eq!(a11y_item(&update, "Node 50").1.is_expanded(), Some(true));
    assert!(visual.debug_bounds("tree/disclosure/0").is_some());
    assert!(visual.debug_bounds("tree/disclosure/1").is_some());

    // Reopening the formerly lazy branch does not re-invoke the loader.
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.collapse(&50, cx);
            tree.expand(&50, cx);
        });
    });
    advance(cx, &mut visual, Duration::from_millis(1));
    assert_eq!(*loads.started.borrow(), [50]);
    assert_visible(&visual, &tree, &[Some(2), Some(50)]);
}

#[gpui::test]
fn move_within_parent_across_parents_root_and_updates_levels_and_keeps_keys(
    cx: &mut TestAppContext,
) {
    let (loader, loads) = scripted_loader([(Duration::ZERO, Ok(vec![leaf(61)]))]);
    let (tree, _, _sub) = fixture(
        cx,
        vec![
            branch(1, vec![leaf(11), leaf(12), leaf(13)]),
            branch(2, vec![lazy(60)]),
            branch(3, vec![leaf(31)]),
            leaf(4),
            leaf(5),
        ],
        Multiple,
        Some(loader),
    );
    let mut visual = show(cx, &tree, 360.);
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.expand(&1, cx);
            tree.expand(&2, cx);
            tree.expand(&60, cx);
        });
    });
    advance(cx, &mut visual, Duration::from_millis(1));
    assert_eq!(*loads.started.borrow(), [60]);

    let before = snapshot(&mut visual, &tree);
    let key_60 = a11y_item(&before, "Node 60").0;
    let key_61 = a11y_item(&before, "Node 61").0;

    // Move within one parent forward: index counts siblings without moved node.
    // [11, 12, 13] -> move 11 to index 1 => [12, 11, 13].
    edit(
        &mut visual,
        &tree,
        [TreeEdit::Move {
            id: 11,
            parent: Some(1),
            index: 1,
        }],
    )
    .unwrap();
    assert_visible(
        &visual,
        &tree,
        &[
            Some(1),
            Some(12),
            Some(11),
            Some(13),
            Some(2),
            Some(60),
            Some(61),
            Some(3),
            Some(4),
            Some(5),
        ],
    );

    // Move forward past end: [12, 11, 13] -> move 12 to index 99 => [11, 13, 12].
    edit(
        &mut visual,
        &tree,
        [TreeEdit::Move {
            id: 12,
            parent: Some(1),
            index: 99,
        }],
    )
    .unwrap();
    // Move backward: [11, 13, 12] -> move 12 to index 0 => [12, 11, 13].
    edit(
        &mut visual,
        &tree,
        [TreeEdit::Move {
            id: 12,
            parent: Some(1),
            index: 0,
        }],
    )
    .unwrap();
    // No-op move at current index.
    edit(
        &mut visual,
        &tree,
        [TreeEdit::Move {
            id: 12,
            parent: Some(1),
            index: 0,
        }],
    )
    .unwrap();
    assert_visible(
        &visual,
        &tree,
        &[
            Some(1),
            Some(12),
            Some(11),
            Some(13),
            Some(2),
            Some(60),
            Some(61),
            Some(3),
            Some(4),
            Some(5),
        ],
    );

    // Move expanded lazy branch 60 from branch 2 to root: keeps subtree, expansion,
    // loaded children, and element keys; updates level; leaves branch 2 an empty branch.
    edit(
        &mut visual,
        &tree,
        [TreeEdit::Move {
            id: 60,
            parent: None,
            index: 0,
        }],
    )
    .unwrap();
    assert_visible(
        &visual,
        &tree,
        &[
            Some(60),
            Some(61),
            Some(1),
            Some(12),
            Some(11),
            Some(13),
            Some(2),
            Some(3),
            Some(4),
            Some(5),
        ],
    );
    let after_to_root = snapshot(&mut visual, &tree);
    let (id_60, node_60) = a11y_item(&after_to_root, "Node 60");
    let (id_61, node_61) = a11y_item(&after_to_root, "Node 61");
    assert_eq!(id_60, key_60);
    assert_eq!(id_61, key_61);
    assert_eq!(node_60.level(), Some(0));
    assert_eq!(node_61.level(), Some(1));
    assert_eq!(node_60.is_expanded(), Some(true));
    assert_eq!(
        a11y_item(&after_to_root, "Node 2").1.is_expanded(),
        Some(true)
    );

    // Reopening moved lazy branch does not re-invoke loader.
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.collapse(&60, cx);
            tree.expand(&60, cx);
        });
    });
    advance(cx, &mut visual, Duration::from_millis(1));
    assert_eq!(*loads.started.borrow(), [60]);

    // Move from root into another branch (updates levels again).
    edit(
        &mut visual,
        &tree,
        [TreeEdit::Move {
            id: 4,
            parent: Some(1),
            index: 1,
        }],
    )
    .unwrap();
    let after_into_branch = snapshot(&mut visual, &tree);
    let (_, node_4) = a11y_item(&after_into_branch, "Node 4");
    assert_eq!(node_4.level(), Some(1));
    assert_eq!(node_4.position_in_set(), Some(1));
    assert_eq!(node_4.size_of_set(), Some(4));

    // Move into a leaf turns the leaf into a branch.
    edit(
        &mut visual,
        &tree,
        [TreeEdit::Move {
            id: 13,
            parent: Some(5),
            index: 0,
        }],
    )
    .unwrap();
    let after_leaf_move = snapshot(&mut visual, &tree);
    let (_, promoted) = a11y_item(&after_leaf_move, "Node 5");
    assert_eq!(promoted.is_expanded(), Some(false));
    assert!(promoted.supports_action(Action::Expand));
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&5, cx)));
    draw(&mut visual);
    let expanded_promoted = snapshot(&mut visual, &tree);
    assert_eq!(a11y_item(&expanded_promoted, "Node 13").1.level(), Some(1));

    // Move an expanded branch into a closed branch: its expansion state is kept.
    edit(
        &mut visual,
        &tree,
        [TreeEdit::Move {
            id: 60,
            parent: Some(3),
            index: 0,
        }],
    )
    .unwrap();
    assert!(visual.read(|cx| tree.read(cx).is_expanded(&60)));
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&3, cx)));
    draw(&mut visual);
    let reopened = snapshot(&mut visual, &tree);
    assert_eq!(a11y_item(&reopened, "Node 60").1.level(), Some(1));
    assert_eq!(a11y_item(&reopened, "Node 61").1.level(), Some(2));
}

#[gpui::test]
fn each_refusal_leaves_rows_selection_active_and_expansion_unchanged(cx: &mut TestAppContext) {
    let loads = Rc::new(ManualLoads::default());
    let (tree, _, _sub) = fixture(
        cx,
        vec![
            branch(1, vec![branch(11, vec![leaf(111)]), leaf(12)]),
            lazy(2),
            lazy(3),
            lazy(4),
            lazy(5),
            lazy(6),
            leaf(7),
        ],
        Multiple,
        Some(loads.loader()),
    );
    let mut visual = show(cx, &tree, 360.);
    focus(&mut visual, &tree);
    loads.push(3, Ok(vec![leaf(30)])); // stays in flight during refusal check
    loads.push(4, Err("boom".into())); // failed never-loaded
    loads.push(5, Ok(vec![])); // loaded empty
    loads.push(6, Ok(vec![leaf(60)])); // loaded then reloading
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.expand(&1, cx);
            tree.expand(&11, cx);
            tree.expand(&3, cx);
            tree.expand(&4, cx);
            tree.expand(&5, cx);
            tree.expand(&6, cx);
        });
    });
    draw(&mut visual);
    loads.finish_next(4, &mut visual);
    loads.finish_next(5, &mut visual);
    loads.finish_next(6, &mut visual);
    loads.push(6, Ok(vec![leaf(61)]));
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.reload_children(&6, cx)));
    draw(&mut visual);

    click(&mut visual, 1, Modifiers::default()); // selects & activates 11
    click(&mut visual, 2, PRIMARY); // toggles 111 -> selected={11, 111}, active=111
    let expected_rows = visible(&visual, &tree);
    let expected_selected = selected(&visual, &tree);
    let expected_active = active(&visual, &tree);
    let expected_expanded = visual.read(|cx| {
        let tree = tree.read(cx);
        [1, 11, 2, 3, 4, 5, 6]
            .into_iter()
            .map(|id| (id, tree.is_expanded(&id)))
            .collect::<Vec<_>>()
    });

    let cases: Vec<(TreeEdit<usize, &'static str>, TreeViewError, &str)> = vec![
        // DuplicateNodeId
        (
            TreeEdit::Insert {
                parent: None,
                index: 0,
                node: leaf(7),
            },
            TreeViewError::DuplicateNodeId,
            "duplicate root id",
        ),
        (
            TreeEdit::Insert {
                parent: Some(1),
                index: 0,
                node: leaf(111),
            },
            TreeViewError::DuplicateNodeId,
            "duplicate existing descendant id",
        ),
        (
            TreeEdit::Insert {
                parent: None,
                index: 0,
                node: branch(90, vec![leaf(91), leaf(91)]),
            },
            TreeViewError::DuplicateNodeId,
            "duplicate sibling inside inserted node",
        ),
        (
            TreeEdit::Insert {
                parent: None,
                index: 0,
                node: branch(90, vec![leaf(90)]),
            },
            TreeViewError::DuplicateNodeId,
            "parent/child duplicate inside inserted node",
        ),
        (
            TreeEdit::Insert {
                parent: None,
                index: 0,
                node: branch(90, vec![branch(91, vec![leaf(12)])]),
            },
            TreeViewError::DuplicateNodeId,
            "deep duplicate against existing tree",
        ),
        // UnknownParent
        (
            TreeEdit::Insert {
                parent: Some(999),
                index: 0,
                node: leaf(90),
            },
            TreeViewError::UnknownParent,
            "insert under unknown parent",
        ),
        (
            TreeEdit::Move {
                id: 7,
                parent: Some(999),
                index: 0,
            },
            TreeViewError::UnknownParent,
            "move under unknown parent",
        ),
        // UnknownNode
        (
            TreeEdit::Remove { id: 999 },
            TreeViewError::UnknownNode,
            "remove unknown node",
        ),
        (
            TreeEdit::Rename {
                id: 999,
                label: "Ghost".into(),
            },
            TreeViewError::UnknownNode,
            "rename unknown node",
        ),
        (
            TreeEdit::Move {
                id: 999,
                parent: None,
                index: 0,
            },
            TreeViewError::UnknownNode,
            "move unknown node",
        ),
        (
            TreeEdit::Move {
                id: 999,
                parent: Some(888),
                index: 0,
            },
            TreeViewError::UnknownNode,
            "move unknown node to unknown parent",
        ),
        (
            TreeEdit::Move {
                id: 999,
                parent: Some(2),
                index: 0,
            },
            TreeViewError::UnknownNode,
            "move unknown node to unloaded lazy parent",
        ),
        // NotLoaded (closed, loading first time, failed first time)
        (
            TreeEdit::Insert {
                parent: Some(2),
                index: 0,
                node: leaf(90),
            },
            TreeViewError::NotLoaded,
            "insert under closed lazy branch",
        ),
        (
            TreeEdit::Move {
                id: 7,
                parent: Some(2),
                index: 0,
            },
            TreeViewError::NotLoaded,
            "move under closed lazy branch",
        ),
        (
            TreeEdit::Insert {
                parent: Some(3),
                index: 0,
                node: leaf(90),
            },
            TreeViewError::NotLoaded,
            "insert under loading never-loaded lazy branch",
        ),
        (
            TreeEdit::Move {
                id: 7,
                parent: Some(3),
                index: 0,
            },
            TreeViewError::NotLoaded,
            "move under loading never-loaded lazy branch",
        ),
        (
            TreeEdit::Insert {
                parent: Some(4),
                index: 0,
                node: leaf(90),
            },
            TreeViewError::NotLoaded,
            "insert under failed never-loaded lazy branch",
        ),
        (
            TreeEdit::Move {
                id: 7,
                parent: Some(4),
                index: 0,
            },
            TreeViewError::NotLoaded,
            "move under failed never-loaded lazy branch",
        ),
        // MoveIntoItself
        (
            TreeEdit::Move {
                id: 1,
                parent: Some(1),
                index: 0,
            },
            TreeViewError::MoveIntoItself,
            "move into itself",
        ),
        (
            TreeEdit::Move {
                id: 1,
                parent: Some(11),
                index: 0,
            },
            TreeViewError::MoveIntoItself,
            "move into direct child",
        ),
        (
            TreeEdit::Move {
                id: 1,
                parent: Some(111),
                index: 0,
            },
            TreeViewError::MoveIntoItself,
            "move into deep descendant",
        ),
    ];

    for (item, expected_err, label) in cases {
        let actual_err = edit(&mut visual, &tree, [item]);
        assert_eq!(actual_err, Err(expected_err), "{label}");
        assert_visible(&visual, &tree, &expected_rows);
        assert_eq!(selected(&visual, &tree), expected_selected, "{label}");
        assert_eq!(active(&visual, &tree), expected_active, "{label}");
        let actual_expanded = visual.read(|cx| {
            let tree = tree.read(cx);
            [1, 11, 2, 3, 4, 5, 6]
                .into_iter()
                .map(|id| (id, tree.is_expanded(&id)))
                .collect::<Vec<_>>()
        });
        assert_eq!(actual_expanded, expected_expanded, "{label}");
    }

    // Positive checks: loaded-empty lazy branch (5) and reloading lazy branch (6) accept edits.
    edit(
        &mut visual,
        &tree,
        [
            TreeEdit::Insert {
                parent: Some(5),
                index: 0,
                node: leaf(50),
            },
            TreeEdit::Insert {
                parent: Some(6),
                index: 0,
                node: leaf(62),
            },
            TreeEdit::Move {
                id: 7,
                parent: Some(5),
                index: 1,
            },
        ],
    )
    .unwrap();
}

#[gpui::test]
fn refused_edit_mid_list_keeps_earlier_edits_shows_them_and_skips_later_ones(
    cx: &mut TestAppContext,
) {
    let (tree, _, _sub) = fixture(
        cx,
        vec![named_leaf(1, "Alpha"), named_leaf(2, "Beta")],
        NoSelection,
        None,
    );
    let mut visual = show(cx, &tree, 200.);

    let result = edit(
        &mut visual,
        &tree,
        [
            TreeEdit::Insert {
                parent: None,
                index: 0,
                node: named_leaf(3, "InsertedBefore"),
            },
            TreeEdit::Rename {
                id: 1,
                label: "RenamedBefore".into(),
            },
            TreeEdit::Remove { id: 999 },
            TreeEdit::Insert {
                parent: None,
                index: 0,
                node: named_leaf(4, "SkippedAfter"),
            },
        ],
    );
    assert_eq!(result, Err(TreeViewError::UnknownNode));
    assert_visible(&visual, &tree, &[Some(3), Some(1), Some(2)]);
    let update = snapshot(&mut visual, &tree);
    let labels = a11y_labels(&update);
    assert_eq!(labels, ["InsertedBefore", "RenamedBefore", "Beta"]);
}

#[gpui::test]
fn later_edits_see_earlier_inserts_moves_and_removals(cx: &mut TestAppContext) {
    let (tree, _, _sub) = fixture(
        cx,
        vec![
            named_branch(1, "One", vec![named_leaf(2, "Two")]),
            named_leaf(3, "OldThree"),
        ],
        NoSelection,
        None,
    );
    let mut visual = show(cx, &tree, 240.);

    // Insert branch -> insert child under it -> rename child -> move child to root ->
    // remove id 3 and re-insert id 3 with new label -> move 2 out of 1, then move 1 under 2.
    edit(
        &mut visual,
        &tree,
        [
            TreeEdit::Insert {
                parent: None,
                index: 0,
                node: named_branch(10, "Ten", vec![]),
            },
            TreeEdit::Insert {
                parent: Some(10),
                index: 0,
                node: named_leaf(11, "Eleven"),
            },
            TreeEdit::Rename {
                id: 11,
                label: "ElevenRenamed".into(),
            },
            TreeEdit::Move {
                id: 11,
                parent: None,
                index: 0,
            },
            TreeEdit::Remove { id: 3 },
            TreeEdit::Insert {
                parent: None,
                index: usize::MAX,
                node: named_leaf(3, "NewThree"),
            },
            TreeEdit::Move {
                id: 2,
                parent: None,
                index: 0,
            },
            TreeEdit::Move {
                id: 1,
                parent: Some(2),
                index: 0,
            },
        ],
    )
    .unwrap();
    assert_visible(&visual, &tree, &[Some(2), Some(11), Some(10), Some(3)]);
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&2, cx)));
    draw(&mut visual);
    assert_visible(
        &visual,
        &tree,
        &[Some(2), Some(1), Some(11), Some(10), Some(3)],
    );
    let update = snapshot(&mut visual, &tree);
    assert_eq!(a11y_item(&update, "ElevenRenamed").1.level(), Some(0));
    assert_eq!(a11y_item(&update, "NewThree").1.level(), Some(0));
    assert_eq!(a11y_item(&update, "One").1.level(), Some(1));

    // Insert then remove then rename refuses with UnknownNode while leaving the insert+remove applied.
    let result = edit(
        &mut visual,
        &tree,
        [
            TreeEdit::Insert {
                parent: None,
                index: 0,
                node: leaf(50),
            },
            TreeEdit::Remove { id: 50 },
            TreeEdit::Rename {
                id: 50,
                label: "Gone".into(),
            },
        ],
    );
    assert_eq!(result, Err(TreeViewError::UnknownNode));
    assert_visible(
        &visual,
        &tree,
        &[Some(2), Some(1), Some(11), Some(10), Some(3)],
    );
}

#[gpui::test]
fn remove_and_insert_same_id_in_one_call_keeps_selection_active_and_anchor_and_clears_expansion(
    cx: &mut TestAppContext,
) {
    let (tree, events, _sub) = fixture(
        cx,
        vec![named_branch(1, "OldOne", vec![leaf(10)]), leaf(2), leaf(3)],
        Multiple,
        None,
    );
    let mut visual = show(cx, &tree, 220.);
    focus(&mut visual, &tree);
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&1, cx)));
    draw(&mut visual);
    click(&mut visual, 0, Modifiers::default());
    assert_eq!(active(&visual, &tree), Some(1));
    assert_eq!(selected(&visual, &tree), HashSet::from([1]));
    assert!(visual.read(|cx| tree.read(cx).is_expanded(&1)));

    events.borrow_mut().clear();
    edit(
        &mut visual,
        &tree,
        [
            TreeEdit::Remove { id: 1 },
            TreeEdit::Insert {
                parent: None,
                index: 1,
                node: named_branch(1, "NewOne", vec![leaf(11)]),
            },
        ],
    )
    .unwrap();
    assert_visible(&visual, &tree, &[Some(2), Some(1), Some(3)]);
    assert_eq!(active(&visual, &tree), Some(1));
    assert_eq!(selected(&visual, &tree), HashSet::from([1]));
    assert!(!visual.read(|cx| tree.read(cx).is_expanded(&1)));
    assert_eq!(
        a11y_item(&snapshot(&mut visual, &tree), "NewOne").1.label(),
        Some("NewOne")
    );
    assert!(events.borrow().iter().all(|event| !matches!(
        event,
        Event::ActiveChanged { .. } | Event::SelectionChanged { .. }
    )));

    // Extending down selects from the preserved anchor (id 1) to id 3, excluding id 2.
    press_key(&mut visual, "shift-down");
    assert_eq!(active(&visual, &tree), Some(3));
    assert_eq!(selected(&visual, &tree), HashSet::from([1, 3]));
}

#[gpui::test]
fn move_loading_node_under_closed_branch_and_remove_active_retry_row(cx: &mut TestAppContext) {
    // 1. Moving a running load under a closed branch lets it finish without reloading on open.
    {
        let mut app = cx.new_app();
        let loads = Rc::new(ManualLoads::default());
        loads.push(2, Ok(vec![leaf(20)]));
        let (tree, events, _sub) = fixture(
            &mut app,
            vec![branch(1, vec![]), lazy(2)],
            NoSelection,
            Some(loads.loader()),
        );
        let mut visual = show(&mut app, &tree, 200.);
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&2, cx)));
        draw(&mut visual);
        assert_eq!(loads.count_started(2), 1);

        edit(
            &mut visual,
            &tree,
            [TreeEdit::Move {
                id: 2,
                parent: Some(1),
                index: 0,
            }],
        )
        .unwrap();
        assert_visible(&visual, &tree, &[Some(1)]);
        assert_eq!(loads.count_started(2), 1);

        loads.finish_next(2, &mut visual);
        assert_eq!(loads.count_finished(2), 1);
        assert!(
            events
                .borrow()
                .iter()
                .any(|e| matches!(e, Event::ChildrenLoaded { id: 2, count: 1 }))
        );
        assert_visible(&visual, &tree, &[Some(1)]);

        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&1, cx)));
        draw(&mut visual);
        assert_visible(&visual, &tree, &[Some(1), Some(2), Some(20)]);
        assert_eq!(loads.count_started(2), 1);
    }

    // 2. Removing a node while its Retry error row is active keeps index semantics of set_roots.
    {
        let mut app = cx.new_app();
        let loads = Rc::new(ManualLoads::default());
        loads.push(1, Err("boom".into()));
        let (tree, _, _sub) = fixture(
            &mut app,
            vec![lazy(1), leaf(2), leaf(3)],
            Single,
            Some(loads.loader()),
        );
        let mut visual = show(&mut app, &tree, 200.);
        focus(&mut visual, &tree);
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&1, cx)));
        draw(&mut visual);
        loads.finish_next(1, &mut visual);
        assert_visible(&visual, &tree, &[Some(1), None, Some(2), Some(3)]);

        press_key(&mut visual, "home");
        press_key(&mut visual, "down");
        assert_eq!(active(&visual, &tree), None);
        let before = snapshot(&mut visual, &tree);
        let active_desc = before
            .nodes
            .iter()
            .find(|(id, _)| *id == before.tree.as_ref().unwrap().root)
            .unwrap()
            .1
            .active_descendant()
            .expect("retry row is active descendant");
        let retry_label = before
            .nodes
            .iter()
            .find(|(id, _)| *id == active_desc)
            .unwrap()
            .1
            .label()
            .unwrap_or_default();
        assert!(
            retry_label.contains("boom"),
            "expected retry row, got {retry_label:?}"
        );

        edit(&mut visual, &tree, [TreeEdit::Remove { id: 1 }]).unwrap();
        assert_visible(&visual, &tree, &[Some(2), Some(3)]);
        assert_eq!(active(&visual, &tree), Some(3));
    }
}

#[gpui::test]
fn selection_active_expansion_and_keys_across_edits_and_events_once_per_call(
    cx: &mut TestAppContext,
) {
    let (tree, events, _sub) = fixture(
        cx,
        vec![
            branch(1, vec![leaf(11), leaf(12)]),
            branch(2, vec![]),
            leaf(3),
            leaf(4),
        ],
        Multiple,
        None,
    );
    let mut visual = show(cx, &tree, 280.);
    focus(&mut visual, &tree);
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&1, cx)));
    draw(&mut visual);

    // Select & activate 11, also select 12.
    click(&mut visual, 1, Modifiers::default());
    click(&mut visual, 2, PRIMARY);
    assert_eq!(active(&visual, &tree), Some(12));
    assert_eq!(selected(&visual, &tree), HashSet::from([11, 12]));
    let key_12 = a11y_item(&snapshot(&mut visual, &tree), "Node 12").0;

    // Insert above, rename, and move to root keep active, selection, expansion, and key,
    // with zero ActiveChanged / SelectionChanged events.
    events.borrow_mut().clear();
    edit(
        &mut visual,
        &tree,
        [
            TreeEdit::Insert {
                parent: None,
                index: 0,
                node: leaf(100),
            },
            TreeEdit::Rename {
                id: 12,
                label: "Node 12 renamed".into(),
            },
            TreeEdit::Move {
                id: 12,
                parent: None,
                index: 0,
            },
        ],
    )
    .unwrap();
    assert_eq!(active(&visual, &tree), Some(12));
    assert_eq!(selected(&visual, &tree), HashSet::from([11, 12]));
    assert!(visual.read(|cx| tree.read(cx).is_expanded(&1)));
    assert_eq!(
        a11y_item(&snapshot(&mut visual, &tree), "Node 12 renamed").0,
        key_12
    );
    assert!(events.borrow().iter().all(|event| !matches!(
        event,
        Event::ActiveChanged { .. } | Event::SelectionChanged { .. }
    )));

    // Moving active/selected node under a closed branch drops it from selection and reconciles active.
    events.borrow_mut().clear();
    edit(
        &mut visual,
        &tree,
        [TreeEdit::Move {
            id: 12,
            parent: Some(2),
            index: 0,
        }],
    )
    .unwrap();
    assert!(!selected(&visual, &tree).contains(&12));
    assert_ne!(active(&visual, &tree), Some(12));
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|e| matches!(e, Event::ActiveChanged { .. }))
            .count(),
        1
    );
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|e| matches!(e, Event::SelectionChanged { .. }))
            .count(),
        1
    );

    // Removing multiple selected nodes including active in one call emits each event once.
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.set_roots(vec![leaf(1), leaf(2), leaf(3), leaf(4)], cx)
                .unwrap();
        });
    });
    draw(&mut visual);
    click(&mut visual, 0, Modifiers::default());
    click(&mut visual, 1, PRIMARY);
    click(&mut visual, 2, PRIMARY);
    assert_eq!(selected(&visual, &tree), HashSet::from([1, 2, 3]));
    assert_eq!(active(&visual, &tree), Some(3));
    events.borrow_mut().clear();
    edit(
        &mut visual,
        &tree,
        [
            TreeEdit::Remove { id: 1 },
            TreeEdit::Remove { id: 3 },
            TreeEdit::Insert {
                parent: None,
                index: 0,
                node: leaf(9),
            },
        ],
    )
    .unwrap();
    assert_eq!(selected(&visual, &tree), HashSet::from([2]));
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|e| matches!(e, Event::ActiveChanged { .. }))
            .count(),
        1
    );
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|e| matches!(e, Event::SelectionChanged { .. }))
            .count(),
        1
    );

    // Removing active row: first -> next in its place, middle -> next in its place, last -> new last,
    // last remaining -> None.
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.set_roots(vec![leaf(1), leaf(2), leaf(3), leaf(4)], cx)
                .unwrap();
            tree.set_active(&1, Reveal::Keep, cx);
        });
    });
    draw(&mut visual);
    edit(&mut visual, &tree, [TreeEdit::Remove { id: 1 }]).unwrap();
    assert_eq!(active(&visual, &tree), Some(2));
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.set_active(&3, Reveal::Keep, cx)));
    edit(&mut visual, &tree, [TreeEdit::Remove { id: 3 }]).unwrap();
    assert_eq!(active(&visual, &tree), Some(4));
    edit(&mut visual, &tree, [TreeEdit::Remove { id: 4 }]).unwrap();
    assert_eq!(active(&visual, &tree), Some(2));
    edit(&mut visual, &tree, [TreeEdit::Remove { id: 2 }]).unwrap();
    assert_eq!(active(&visual, &tree), None);

    // Removing an expanded branch holding the active row drops expansion and reconciles active.
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.set_roots(vec![branch(10, vec![leaf(11)]), leaf(20)], cx)
                .unwrap();
            tree.expand(&10, cx);
            tree.set_active(&11, Reveal::Keep, cx);
        });
    });
    draw(&mut visual);
    edit(&mut visual, &tree, [TreeEdit::Remove { id: 10 }]).unwrap();
    assert!(!visual.read(|cx| tree.read(cx).is_expanded(&10)));
    assert_eq!(active(&visual, &tree), Some(20));
}

#[gpui::test]
fn edits_above_viewport_keep_first_visible_row_in_place(cx: &mut TestAppContext) {
    let mut roots: Vec<TestNode> = (0..80).map(leaf).collect();
    roots[1] = branch(1, vec![leaf(101), leaf(102)]);
    let (tree, _, _sub) = fixture(cx, roots, Single, None);
    let mut visual = show(cx, &tree, 180.);
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.expand(&1, cx);
            tree.set_active(&2, Reveal::Keep, cx);
        });
    });
    draw(&mut visual);
    let area = debug_rect(&mut visual, "TREE_VIEWPORT");
    wheel(&mut visual, area.center(), 0., -720.);
    let (first_id, first_rect) = first_visible_row(&mut visual, &tree, area);
    assert!(first_id > 10 && first_id < 70, "scrolled to {first_id}");

    let steps: Vec<(&str, Vec<TreeEdit<usize, &'static str>>)> = vec![
        (
            "insert at root",
            vec![TreeEdit::Insert {
                parent: None,
                index: 0,
                node: leaf(500),
            }],
        ),
        (
            "insert under open branch above",
            vec![TreeEdit::Insert {
                parent: Some(1),
                index: 0,
                node: leaf(501),
            }],
        ),
        (
            "remove off-screen active row above",
            vec![TreeEdit::Remove { id: 2 }],
        ),
        (
            "remove open subtree above",
            vec![TreeEdit::Remove { id: 1 }],
        ),
        (
            "move row from above to below",
            vec![TreeEdit::Move {
                id: 3,
                parent: None,
                index: 999,
            }],
        ),
        (
            "move row from below to above",
            vec![TreeEdit::Move {
                id: 79,
                parent: None,
                index: 0,
            }],
        ),
    ];

    for (label, edits) in steps {
        edit(&mut visual, &tree, edits).unwrap();
        let (after_id, after_rect) = first_visible_row(&mut visual, &tree, area);
        assert_eq!(after_id, first_id, "{label}");
        assert_near(after_rect.top(), first_rect.top(), 1.0, label);
    }
}

#[gpui::test]
fn one_rebuild_per_call_and_zero_for_hidden_edits_or_rename(cx: &mut TestAppContext) {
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
            VISIBLE_ID_CLONES.set(0);

            tree.edit([], cx).unwrap();
            let empty_clones = VISIBLE_ID_CLONES.replace(0);

            tree.edit(
                [
                    TreeEdit::Insert {
                        parent: Some(Id(1)),
                        index: 0,
                        node: node(3, TreeChildren::Leaf),
                    },
                    TreeEdit::Rename {
                        id: Id(3),
                        label: "Renamed".into(),
                    },
                    TreeEdit::Move {
                        id: Id(3),
                        parent: Some(Id(1)),
                        index: 1,
                    },
                    TreeEdit::Remove { id: Id(3) },
                ],
                cx,
            )
            .unwrap();
            let hidden_clones = VISIBLE_ID_CLONES.replace(0);

            tree.edit(
                [TreeEdit::Rename {
                    id: Id(0),
                    label: "Root renamed".into(),
                }],
                cx,
            )
            .unwrap();
            let rename_clones = VISIBLE_ID_CLONES.replace(0);

            tree.edit(
                [
                    TreeEdit::Insert {
                        parent: None,
                        index: 0,
                        node: node(10, TreeChildren::Leaf),
                    },
                    TreeEdit::Insert {
                        parent: None,
                        index: 0,
                        node: node(11, TreeChildren::Leaf),
                    },
                    TreeEdit::Move {
                        id: Id(10),
                        parent: None,
                        index: 0,
                    },
                    TreeEdit::Remove { id: Id(11) },
                ],
                cx,
            )
            .unwrap();
            let batch_clones = VISIBLE_ID_CLONES.replace(0);

            // One flatten clones sentinel ID 9 once into visible rows and once into visible_indices.
            assert_eq!(empty_clones, 0);
            assert_eq!(hidden_clones, 0);
            assert_eq!(rename_clones, 0);
            assert_eq!(batch_clones, 2);
        });
    });
}

#[gpui::test]
fn rename_updates_displayed_label_and_type_to_find(cx: &mut TestAppContext) {
    let shaped = Arc::new(Mutex::new(Vec::new()));
    let mut app = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(text_system::TestTextSystem::RecordShaping(shaped.clone())),
    );
    app.update(|cx| {
        init_scale_settings(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
    });
    let (tree, _, _sub) = fixture(
        &mut app,
        vec![
            named_leaf(1, "Start"),
            named_leaf(2, "Kestrel"),
            named_branch(3, "Folder", vec![named_leaf(4, "OldHidden")]),
        ],
        Single,
        None,
    );
    let mut visual = show(&mut app, &tree, 220.);
    focus(&mut visual, &tree);

    shaped.lock().unwrap().clear();
    edit(
        &mut visual,
        &tree,
        [
            TreeEdit::Rename {
                id: 2,
                label: "Osprey".into(),
            },
            TreeEdit::Rename {
                id: 4,
                label: "NewHidden".into(),
            },
        ],
    )
    .unwrap();
    let lines = shaped.lock().unwrap().clone();
    assert!(lines.iter().any(|text| text == "Osprey"), "{lines:?}");
    assert!(!lines.iter().any(|text| text == "Kestrel"), "{lines:?}");
    assert_eq!(
        a11y_item(&snapshot(&mut visual, &tree), "Osprey").1.label(),
        Some("Osprey")
    );

    // Type-to-find matches the new label and no longer matches the old label.
    press_key(&mut visual, "home");
    assert_eq!(active(&visual, &tree), Some(1));
    press_key(&mut visual, "k");
    assert_eq!(active(&visual, &tree), Some(1));
    press_key(&mut visual, "escape");
    press_key(&mut visual, "o");
    assert_eq!(active(&visual, &tree), Some(2));

    // Renamed node inside a closed branch shows and matches after expanding.
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&3, cx)));
    draw(&mut visual);
    press_key(&mut visual, "home");
    press_key(&mut visual, "o");
    assert_eq!(active(&visual, &tree), Some(2));
    press_key(&mut visual, "escape");
    press_key(&mut visual, "n");
    assert_eq!(active(&visual, &tree), Some(4));
}

#[gpui::test]
fn remove_cancels_running_and_queued_loads_and_move_keeps_running_load(cx: &mut TestAppContext) {
    let loads = Rc::new(ManualLoads::default());
    // 1..=8 fill MAX_RUNNING_LOADS; 9 is queued; 10 is moved; 11 is removed under parent 12.
    let mut roots: Vec<TestNode> = (1..=10).map(lazy).collect();
    roots.push(branch(12, vec![lazy(11)]));
    roots.push(branch(20, vec![]));
    for id in 1..=11 {
        loads.push(id, Ok(vec![leaf(100 + id)]));
    }
    let (tree, events, _sub) = fixture(cx, roots, NoSelection, Some(loads.loader()));
    let mut visual = show(cx, &tree, 360.);
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            for id in 1..=10 {
                tree.expand(&id, cx);
            }
            tree.expand(&12, cx);
            tree.expand(&11, cx);
            tree.expand(&20, cx);
        });
    });
    draw(&mut visual);
    assert_eq!(loads.started.borrow().len(), 8);

    // Remove running (1), queued (9), and parent of queued (12 -> 11); move 10 (queued -> will start & finish).
    edit(
        &mut visual,
        &tree,
        [
            TreeEdit::Remove { id: 1 },
            TreeEdit::Remove { id: 9 },
            TreeEdit::Remove { id: 12 },
            TreeEdit::Move {
                id: 10,
                parent: Some(20),
                index: 0,
            },
        ],
    )
    .unwrap();
    // Finish 2..=8 so queued 10 starts (while removed 9 and 11 must never start).
    for id in 2..=8 {
        loads.finish_next(id, &mut visual);
    }
    loads.finish_all(1, &mut visual);
    assert!(!loads.started.borrow().contains(&9));
    assert!(!loads.started.borrow().contains(&11));
    assert!(loads.started.borrow().contains(&10));
    assert!(!loads.finished.borrow().contains(&1));

    // Move 10 again while its load is genuinely running, then finish it.
    edit(
        &mut visual,
        &tree,
        [TreeEdit::Move {
            id: 10,
            parent: None,
            index: 0,
        }],
    )
    .unwrap();
    loads.finish_next(10, &mut visual);
    assert!(loads.finished.borrow().contains(&10));
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| matches!(e, Event::ChildrenLoaded { id: 10, count: 1 }))
    );
    assert!(
        !events
            .borrow()
            .iter()
            .any(|e| matches!(e, Event::ChildrenLoaded { id: 1 | 9 | 11, .. }))
    );
    let area = debug_rect(&mut visual, "TREE_VIEWPORT");
    assert_eq!(first_visible_row(&mut visual, &tree, area).0, 2);
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.scroll_to_row(0, cx)));
    draw(&mut visual);
    let update = snapshot(&mut visual, &tree);
    assert_eq!(a11y_item(&update, "Node 10").1.level(), Some(0));
    assert_eq!(a11y_item(&update, "Node 110").1.level(), Some(1));
}

#[gpui::test]
fn kept_children_preserve_loaded_lazy_branches_and_open_descendants_across_all_three_paths(
    cx: &mut TestAppContext,
) {
    for path in ReplacePath::ALL {
        let mut app = cx.new_app();
        let loads = Rc::new(ManualLoads::default());
        loads.push(1, Ok(vec![lazy(2), leaf(10)]));
        loads.push(2, Ok(vec![leaf(20)]));
        loads.push(3, Ok(vec![leaf(30)]));
        let (tree, mut visual, _, _sub) = setup_replace_fixture(
            &mut app,
            path,
            vec![lazy(1), lazy(3), lazy(4), branch(5, vec![leaf(50)])],
            &loads,
        );
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.expand(&1, cx);
                tree.expand(&3, cx);
                tree.expand(&5, cx);
            });
        });
        draw(&mut visual);
        loads.finish_next(1, &mut visual);
        loads.finish_next(3, &mut visual);
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.expand(&2, cx);
                tree.collapse(&3, cx);
            });
        });
        draw(&mut visual);
        loads.finish_next(2, &mut visual);
        assert_eq!(loads.count_started(1), 1, "{}", path.name());
        assert_eq!(loads.count_started(2), 1, "{}", path.name());
        assert_eq!(loads.count_started(3), 1, "{}", path.name());

        // Replace parent bringing 1, 3, 4, and formerly non-lazy 5 all as Lazy.
        loads.push(5, Ok(vec![leaf(51)]));
        apply_replace(
            path,
            &mut visual,
            &tree,
            &loads,
            vec![lazy(1), lazy(3), lazy(4), lazy(5)],
        );
        assert_eq!(loads.count_started(5), 1, "{}", path.name());
        assert_eq!(loads.count_started(1), 1, "{}", path.name());
        assert_eq!(loads.count_started(2), 1, "{}", path.name());
        assert_eq!(loads.count_started(3), 1, "{}", path.name());
        visual.read(|cx| {
            let tree = tree.read(cx);
            assert!(tree.is_expanded(&1), "{}", path.name());
            assert!(tree.is_expanded(&2), "{}", path.name());
            assert!(!tree.is_expanded(&3), "{}", path.name());
            assert!(
                (0..tree.visible_count()).any(|i| tree.visible_id_at(i) == Some(&20)),
                "{}: open descendant stays open",
                path.name()
            );
        });

        // Closed kept lazy branch 3 keeps its children without reloading.
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&3, cx)));
        draw(&mut visual);
        assert_eq!(loads.count_started(3), 1, "{}", path.name());
        assert!(visual.read(|cx| {
            let tree = tree.read(cx);
            (0..tree.visible_count()).any(|i| tree.visible_id_at(i) == Some(&30))
        }));

        // Branch 4 loads on expand. Branch 5 was open and started loading at replacement.
        loads.push(4, Ok(vec![leaf(40)]));
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.expand(&4, cx);
            });
        });
        draw(&mut visual);
        assert_eq!(loads.count_started(4), 1, "{}", path.name());
        assert_eq!(loads.count_started(5), 1, "{}", path.name());
    }
}

#[gpui::test]
fn kept_children_collision_unloads_whole_branch_without_affecting_sibling(cx: &mut TestAppContext) {
    for path in ReplacePath::ALL {
        let mut app = cx.new_app();
        let loads = Rc::new(ManualLoads::default());
        loads.push(1, Ok(vec![lazy(2), leaf(10)]));
        loads.push(2, Ok(vec![leaf(20)]));
        loads.push(5, Ok(vec![leaf(50)]));
        loads.push(6, Ok(vec![leaf(60)]));
        let (tree, mut visual, _, _sub) =
            setup_replace_fixture(&mut app, path, vec![lazy(1), lazy(5), lazy(6)], &loads);
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.expand(&1, cx);
                tree.expand(&5, cx);
                tree.expand(&6, cx);
            });
        });
        draw(&mut visual);
        loads.finish_next(1, &mut visual);
        loads.finish_next(5, &mut visual);
        loads.finish_next(6, &mut visual);
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.expand(&2, cx);
                tree.collapse(&6, cx);
            });
        });
        draw(&mut visual);
        loads.finish_next(2, &mut visual);

        // New nodes bring leaf(20) (colliding deep inside 1 -> 2) and leaf(60) (direct child of closed 6).
        // Branch 1 is unloaded as a whole (stays open, loads again); closed 6 unloads quietly;
        // sibling 5 is unaffected.
        loads.push(1, Ok(vec![lazy(2)]));
        apply_replace(
            path,
            &mut visual,
            &tree,
            &loads,
            vec![lazy(1), lazy(5), lazy(6), leaf(20), leaf(60)],
        );
        assert_eq!(
            loads.count_started(1),
            2,
            "{}: branch 1 reloads",
            path.name()
        );
        assert_eq!(
            loads.count_started(5),
            1,
            "{}: sibling 5 untouched",
            path.name()
        );
        assert_eq!(
            loads.count_started(6),
            1,
            "{}: closed 6 does not load yet",
            path.name()
        );
        visual.read(|cx| {
            let tree = tree.read(cx);
            assert!(tree.is_expanded(&1), "{}", path.name());
            assert!(tree.is_expanded(&5), "{}", path.name());
            assert!(
                !tree.is_expanded(&2),
                "{}: inner expansion dropped",
                path.name()
            );
            assert!(
                (0..tree.visible_count()).any(|i| tree.visible_id_at(i) == Some(&50)),
                "{}: sibling 5 kept child",
                path.name()
            );
            assert!(
                (0..tree.visible_count()).any(|i| tree.visible_id_at(i) == Some(&20)),
                "{}: new node 20 wins",
                path.name()
            );
            assert!(
                !(0..tree.visible_count()).any(|i| tree.visible_id_at(i) == Some(&10)),
                "{}: old child 10 dropped",
                path.name()
            );
        });
        loads.finish_all(1, &mut visual);
        assert_eq!(
            loads.count_finished(1),
            2,
            "{}: reloaded once after collision",
            path.name()
        );
        visual.read(|cx| {
            let tree = tree.read(cx);
            assert!(
                !tree.is_expanded(&2),
                "{}: reloaded branch 2 stays closed",
                path.name()
            );
        });

        // Closed conflicting branch 6 loads again when next opened.
        loads.push(6, Ok(vec![leaf(61)]));
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&6, cx)));
        draw(&mut visual);
        assert_eq!(loads.count_started(6), 2, "{}", path.name());
    }
}

#[gpui::test]
fn kept_children_restarts_running_refresh(cx: &mut TestAppContext) {
    for path in ReplacePath::ALL {
        let mut app = cx.new_app();
        let loads = Rc::new(ManualLoads::default());
        loads.push(1, Ok(vec![leaf(10)]));
        let (tree, mut visual, _, _sub) =
            setup_replace_fixture(&mut app, path, vec![lazy(1)], &loads);
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&1, cx)));
        draw(&mut visual);
        loads.finish_next(1, &mut visual);

        // Start a refresh (stays running), then replace the parent with lazy(1).
        loads.push(1, Ok(vec![leaf(99)])); // stale, must be cancelled
        loads.push(1, Ok(vec![leaf(11)])); // fresh restarted refresh
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.reload_children(&1, cx)));
        draw(&mut visual);
        assert_eq!(loads.count_started(1), 2, "{}", path.name());

        apply_replace(path, &mut visual, &tree, &loads, vec![lazy(1)]);
        assert_eq!(
            loads.count_started(1),
            3,
            "{}: refresh restarted",
            path.name()
        );
        visual.read(|cx| {
            let tree = tree.read(cx);
            assert!(
                (0..tree.visible_count()).any(|i| tree.visible_id_at(i) == Some(&10)),
                "{}: keeps old children while restarted refresh runs",
                path.name()
            );
        });
        loads.finish_all(1, &mut visual);
        assert_eq!(
            loads.count_finished(1),
            2,
            "{}: stale refresh cancelled",
            path.name()
        );
        visual.read(|cx| {
            let tree = tree.read(cx);
            assert!(
                (0..tree.visible_count()).any(|i| tree.visible_id_at(i) == Some(&11)),
                "{}: restarted refresh result applied",
                path.name()
            );
            assert!(
                !(0..tree.visible_count()).any(|i| tree.visible_id_at(i) == Some(&99)),
                "{}",
                path.name()
            );
        });
    }
}

#[gpui::test]
fn kept_children_preserve_loaded_lazy_branches_across_reparent_and_depth_change(
    cx: &mut TestAppContext,
) {
    for path in ReplacePath::ALL {
        let mut app = cx.new_app();
        let loads = Rc::new(ManualLoads::default());
        let base_depth = match path {
            ReplacePath::SetRoots => 0,
            ReplacePath::SetChildren | ReplacePath::FinishedLoad => 1,
        };
        loads.push(1, Ok(vec![lazy(2), leaf(10)]));
        loads.push(2, Ok(vec![leaf(20)]));
        loads.push(4, Ok(vec![leaf(40)]));
        let (tree, mut visual, _, _sub) = setup_replace_fixture(
            &mut app,
            path,
            vec![lazy(1), branch(3, vec![lazy(4)])],
            &loads,
        );
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.expand(&1, cx);
                tree.expand(&3, cx);
                tree.expand(&4, cx);
            });
        });
        draw(&mut visual);
        loads.finish_next(1, &mut visual);
        loads.finish_next(4, &mut visual);
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&2, cx)));
        draw(&mut visual);
        loads.finish_next(2, &mut visual);

        // Reparent 1 deeper under branch(30, [lazy(1)]) and 4 shallower to the replaced parent.
        apply_replace(
            path,
            &mut visual,
            &tree,
            &loads,
            vec![branch(30, vec![lazy(1)]), lazy(4)],
        );
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&30, cx)));
        draw(&mut visual);

        assert_eq!(loads.count_started(1), 1, "{}", path.name());
        assert_eq!(loads.count_started(2), 1, "{}", path.name());
        assert_eq!(loads.count_started(4), 1, "{}", path.name());
        visual.read(|cx| {
            let tree = tree.read(cx);
            assert!(tree.is_expanded(&1), "{}", path.name());
            assert!(tree.is_expanded(&2), "{}", path.name());
            assert!(tree.is_expanded(&4), "{}", path.name());
        });
        let update = snapshot(&mut visual, &tree);
        assert_eq!(a11y_item(&update, "Node 30").1.level(), Some(base_depth));
        assert_eq!(a11y_item(&update, "Node 1").1.level(), Some(base_depth + 1));
        assert_eq!(a11y_item(&update, "Node 2").1.level(), Some(base_depth + 2));
        assert_eq!(
            a11y_item(&update, "Node 20").1.level(),
            Some(base_depth + 3)
        );
        assert_eq!(
            a11y_item(&update, "Node 10").1.level(),
            Some(base_depth + 2)
        );
        assert_eq!(a11y_item(&update, "Node 4").1.level(), Some(base_depth));
        assert_eq!(
            a11y_item(&update, "Node 40").1.level(),
            Some(base_depth + 1)
        );
    }
}

#[gpui::test]
fn kept_children_collision_with_inner_lazy_branch_cancels_pending_loads(cx: &mut TestAppContext) {
    let loads = Rc::new(ManualLoads::default());
    let mut roots = vec![branch(0, vec![lazy(1)])];
    roots.extend((10..=17).map(lazy));
    loads.push(1, Ok(vec![lazy(2), lazy(3), lazy(4)]));
    loads.push(2, Ok(vec![leaf(20)]));
    loads.push(3, Ok(vec![leaf(30)]));
    loads.push(4, Ok(vec![leaf(40)]));
    for id in 10..=17 {
        loads.push(id, Ok(vec![leaf(200 + id)]));
    }
    let (tree, events, _sub) = fixture(cx, roots, NoSelection, Some(loads.loader()));
    let mut visual = show(cx, &tree, 360.);
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.expand(&0, cx);
            tree.expand(&1, cx);
        });
    });
    draw(&mut visual);
    loads.finish_next(1, &mut visual);
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&2, cx)));
    draw(&mut visual);
    loads.finish_next(2, &mut visual);

    // Fill 7 running slots with 10..=16, slot 8 with running 3 inside 1, then queue 4 (inside 1)
    // and 17 (at root, behind 4).
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            for id in 10..=16 {
                tree.expand(&id, cx);
            }
            tree.expand(&3, cx);
            tree.expand(&4, cx);
            tree.expand(&17, cx);
        });
    });
    draw(&mut visual);
    assert_eq!(loads.count_started(3), 1);
    assert_eq!(loads.count_started(4), 0);
    assert_eq!(loads.count_started(17), 0);

    // Replace children of 0 with [lazy(1), lazy(2)]: inner lazy branch 2 collides directly.
    // Branch 1 unloads as a whole, cancelling running 3 (freeing slot for waiting 17) and queued 4.
    loads.push(1, Ok(vec![leaf(11)]));
    loads.push(2, Ok(vec![leaf(21)]));
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.set_children(&0, vec![lazy(1), lazy(2)], cx).unwrap();
        });
    });
    draw(&mut visual);
    assert_eq!(loads.count_started(17), 1, "freed slot goes to waiting 17");
    assert_eq!(loads.count_started(4), 0, "cancelled queued 4 never starts");
    assert!(!visual.read(|cx| tree.read(cx).is_expanded(&2)));

    // Late completion of cancelled running load 3 changes nothing.
    loads.finish_all(3, &mut visual);
    assert_eq!(
        loads.count_finished(3),
        0,
        "cancelled running 3 never finishes"
    );
    assert!(
        !events
            .borrow()
            .iter()
            .any(|e| matches!(e, Event::ChildrenLoaded { id: 3 | 4, .. }))
    );

    // Free slots so 1 reloads with its new child, and expanding 2 loads 2 anew.
    loads.finish_next(10, &mut visual);
    loads.finish_next(11, &mut visual);
    assert_eq!(loads.count_started(1), 2);
    loads.finish_next(1, &mut visual);
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&2, cx)));
    draw(&mut visual);
    assert_eq!(loads.count_started(2), 2);
    loads.finish_next(2, &mut visual);
    visual.read(|cx| {
        let tree = tree.read(cx);
        let ids: Vec<_> = (0..tree.visible_count())
            .filter_map(|i| tree.visible_id_at(i).copied())
            .collect();
        assert!(ids.contains(&11), "{ids:?}");
        assert!(ids.contains(&21), "{ids:?}");
        assert!(!ids.contains(&20), "{ids:?}");
        assert!(!ids.contains(&30), "{ids:?}");
        assert!(!ids.contains(&40), "{ids:?}");
    });
}

#[gpui::test]
fn kept_children_reloads_failed_refresh_across_all_three_paths(cx: &mut TestAppContext) {
    for path in ReplacePath::ALL {
        let mut app = cx.new_app();
        let loads = Rc::new(ManualLoads::default());
        // Branch 1: open loaded lazy branch with nested open loaded lazy branch 2 (both fail refresh).
        // Branch 3: closed loaded lazy branch whose refresh failed before closing.
        loads.push(1, Ok(vec![lazy(2), leaf(10)]));
        loads.push(2, Ok(vec![leaf(20)]));
        loads.push(3, Ok(vec![leaf(30)]));
        let (tree, mut visual, _, _sub) =
            setup_replace_fixture(&mut app, path, vec![lazy(1), lazy(3)], &loads);
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.expand(&1, cx);
                tree.expand(&3, cx);
            });
        });
        draw(&mut visual);
        loads.finish_next(1, &mut visual);
        loads.finish_next(3, &mut visual);
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&2, cx)));
        draw(&mut visual);
        loads.finish_next(2, &mut visual);

        // Fail refreshes on 1, 2, and 3; close 3 afterwards.
        loads.push(1, Err("refresh-1-failed".into()));
        loads.push(2, Err("refresh-2-failed".into()));
        loads.push(3, Err("refresh-3-failed".into()));
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.reload_children(&1, cx);
                tree.reload_children(&2, cx);
                tree.reload_children(&3, cx);
            });
        });
        draw(&mut visual);
        loads.finish_next(1, &mut visual);
        loads.finish_next(2, &mut visual);
        loads.finish_next(3, &mut visual);
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.collapse(&3, cx)));
        draw(&mut visual);
        assert_eq!(loads.count_started(1), 2, "{}", path.name());
        assert_eq!(loads.count_started(2), 2, "{}", path.name());
        assert_eq!(loads.count_started(3), 2, "{}", path.name());

        // Replace parent keeping 1 (with nested 2) and closed 3.
        loads.push(1, Ok(vec![lazy(2), leaf(11)]));
        loads.push(2, Ok(vec![leaf(21)]));
        loads.push(3, Ok(vec![leaf(31)]));
        apply_replace(path, &mut visual, &tree, &loads, vec![lazy(1), lazy(3)]);

        assert_eq!(
            loads.count_started(1),
            3,
            "{}: open 1 retries at once",
            path.name()
        );
        assert_eq!(
            loads.count_started(2),
            3,
            "{}: nested open 2 retries at once",
            path.name()
        );
        assert_eq!(
            loads.count_started(3),
            2,
            "{}: closed 3 waits for next open",
            path.name()
        );
        visual.read(|cx| {
            let tree = tree.read(cx);
            let ids: Vec<_> = (0..tree.visible_count())
                .filter_map(|i| tree.visible_id_at(i).copied())
                .collect();
            assert!(
                ids.contains(&10),
                "{}: old child 10 stays visible",
                path.name()
            );
            assert!(
                ids.contains(&20),
                "{}: old child 20 stays visible",
                path.name()
            );
        });

        loads.finish_next(2, &mut visual);
        loads.finish_next(1, &mut visual);
        assert_eq!(
            loads.count_started(2),
            3,
            "{}: quiet child 2 does not load again when 1 finishes",
            path.name()
        );
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&3, cx)));
        draw(&mut visual);
        assert_eq!(
            loads.count_started(3),
            3,
            "{}: closed 3 retries on next open",
            path.name()
        );
        visual.read(|cx| {
            let tree = tree.read(cx);
            let ids: Vec<_> = (0..tree.visible_count())
                .filter_map(|i| tree.visible_id_at(i).copied())
                .collect();
            assert!(
                ids.contains(&30),
                "{}: old child 30 stays visible while reloading",
                path.name()
            );
        });
        loads.finish_next(3, &mut visual);
        visual.read(|cx| {
            let tree = tree.read(cx);
            let ids: Vec<_> = (0..tree.visible_count())
                .filter_map(|i| tree.visible_id_at(i).copied())
                .collect();
            assert!(ids.contains(&11), "{}: {ids:?}", path.name());
            assert!(ids.contains(&21), "{}: {ids:?}", path.name());
            assert!(ids.contains(&31), "{}: {ids:?}", path.name());
            assert!(!ids.contains(&10), "{}: {ids:?}", path.name());
            assert!(!ids.contains(&20), "{}: {ids:?}", path.name());
            assert!(!ids.contains(&30), "{}: {ids:?}", path.name());
        });
    }
}

#[gpui::test]
fn kept_children_parent_finish_restarts_loading_child_once(cx: &mut TestAppContext) {
    let loads = Rc::new(ManualLoads::default());
    loads.push(1, Ok(vec![lazy(2), leaf(10)]));
    loads.push(2, Ok(vec![leaf(20)]));
    let (tree, mut visual, _, _sub) =
        setup_replace_fixture(cx, ReplacePath::SetRoots, vec![lazy(1)], &loads);
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&1, cx)));
    draw(&mut visual);
    loads.finish_next(1, &mut visual);
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&2, cx)));
    draw(&mut visual);
    loads.finish_next(2, &mut visual);

    // Refresh both 1 and 2, then finish 1 while 2 is still loading.
    loads.push(1, Ok(vec![lazy(2), leaf(11)]));
    loads.push(2, Ok(vec![leaf(99)])); // stale, cancelled when 1 finishes
    loads.push(2, Ok(vec![leaf(21)])); // restarted load for 2
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.reload_children(&1, cx);
            tree.reload_children(&2, cx);
        });
    });
    draw(&mut visual);
    assert_eq!(loads.count_started(1), 2);
    assert_eq!(loads.count_started(2), 2);

    loads.finish_next(1, &mut visual);
    assert_eq!(loads.count_started(2), 3, "child 2 starts again once");

    loads.finish_all(2, &mut visual);
    assert_eq!(loads.count_finished(2), 2, "stale child 2 load cancelled");
    assert_visible(&visual, &tree, &[Some(1), Some(2), Some(21), Some(11)]);
}

#[gpui::test]
fn kept_children_restarts_waiting_refresh(cx: &mut TestAppContext) {
    for path in ReplacePath::ALL {
        let mut app = cx.new_app();
        let loads = Rc::new(ManualLoads::default());
        // For SetRoots/SetChildren, 10..=17 occupy all 8 running slots.
        // For FinishedLoad, 10..=16 occupy 7 slots and reload(0) takes the 8th.
        let last_blocker = if matches!(path, ReplacePath::FinishedLoad) {
            16
        } else {
            17
        };
        let mut initial = vec![lazy(1)];
        initial.extend((10..=last_blocker).map(lazy));
        loads.push(1, Ok(vec![leaf(100)]));
        for id in 10..=last_blocker {
            loads.push(id, Ok(vec![leaf(200 + id)]));
        }
        let (tree, mut visual, _, _sub) = setup_replace_fixture(&mut app, path, initial, &loads);
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&1, cx)));
        draw(&mut visual);
        loads.finish_next(1, &mut visual);

        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                for id in 10..=last_blocker {
                    tree.expand(&id, cx);
                }
            });
        });
        draw(&mut visual);
        if matches!(path, ReplacePath::FinishedLoad) {
            loads.push(0, Ok(vec![lazy(1)]));
            visual.update(|_, cx| tree.update(cx, |tree, cx| tree.reload_children(&0, cx)));
            draw(&mut visual);
        }
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.reload_children(&1, cx)));
        draw(&mut visual);
        assert_eq!(
            loads.count_started(1),
            1,
            "{}: reload of 1 is still queued",
            path.name()
        );

        // Replace parent keeping 1 (with its waiting refresh) and dropping blockers so queue drains.
        loads.push(1, Ok(vec![leaf(101)]));
        if matches!(path, ReplacePath::FinishedLoad) {
            loads.finish_next(0, &mut visual);
        } else {
            apply_replace(path, &mut visual, &tree, &loads, vec![lazy(1)]);
        }
        assert_eq!(
            loads.count_started(1),
            2,
            "{}: waiting refresh started again",
            path.name()
        );
        visual.read(|cx| {
            let tree = tree.read(cx);
            assert!(
                (0..tree.visible_count()).any(|i| tree.visible_id_at(i) == Some(&100)),
                "{}: old child 100 stays visible",
                path.name()
            );
        });
        loads.finish_next(1, &mut visual);
        visual.read(|cx| {
            let tree = tree.read(cx);
            assert!(
                (0..tree.visible_count()).any(|i| tree.visible_id_at(i) == Some(&101)),
                "{}: fresh child 101 shown",
                path.name()
            );
        });
    }
}

#[gpui::test]
fn kept_children_forgets_failed_load_so_next_open_tries_again(cx: &mut TestAppContext) {
    for path in ReplacePath::ALL {
        let mut app = cx.new_app();
        let loads = Rc::new(ManualLoads::default());
        loads.push(1, Err("failed".into()));
        let (tree, mut visual, _, _sub) =
            setup_replace_fixture(&mut app, path, vec![lazy(1)], &loads);
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&1, cx)));
        draw(&mut visual);
        loads.finish_next(1, &mut visual);
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.collapse(&1, cx)));
        draw(&mut visual);

        loads.push(1, Ok(vec![leaf(10)]));
        apply_replace(path, &mut visual, &tree, &loads, vec![lazy(1)]);
        assert_eq!(loads.count_started(1), 1, "{}", path.name());
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&1, cx)));
        draw(&mut visual);
        assert_eq!(loads.count_started(1), 2, "{}", path.name());
        loads.finish_next(1, &mut visual);
        assert!(visual.read(|cx| {
            let tree = tree.read(cx);
            (0..tree.visible_count()).any(|i| tree.visible_id_at(i) == Some(&10))
        }));
    }
}

#[gpui::test]
fn reload_children_reloads_branch_while_its_loaded_lazy_children_keep_theirs(
    cx: &mut TestAppContext,
) {
    let loads = Rc::new(ManualLoads::default());
    loads.push(1, Ok(vec![lazy(2), leaf(10)]));
    loads.push(2, Ok(vec![leaf(20)]));
    let (tree, _, _sub) = fixture(cx, vec![lazy(1)], NoSelection, Some(loads.loader()));
    let mut visual = show(cx, &tree, 220.);
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&1, cx)));
    draw(&mut visual);
    loads.finish_next(1, &mut visual);
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&2, cx)));
    draw(&mut visual);
    loads.finish_next(2, &mut visual);

    loads.push(1, Ok(vec![lazy(2), leaf(11)]));
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.reload_children(&1, cx)));
    draw(&mut visual);
    loads.finish_next(1, &mut visual);

    assert_eq!(loads.count_started(1), 2);
    assert_eq!(loads.count_started(2), 1);
    assert_visible(&visual, &tree, &[Some(1), Some(2), Some(20), Some(11)]);
    assert!(visual.read(|cx| tree.read(cx).is_expanded(&2)));
    finish_frame(&mut visual);
}

#[gpui::test]
#[ignore]
fn bench_edit_100k_visible_rows(cx: &mut TestAppContext) {
    let build_tree = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            yard_ui::init(cx);
            let branches: Vec<TestNode> = (0..9)
                .map(|b| {
                    let base = 1 + b * 11_111;
                    branch(base, (base + 1..base + 11_111).map(leaf).collect())
                })
                .collect();
            let tree = cx.new(|cx| TestTree::new("tree", vec![branch(0, branches)], cx).unwrap());
            tree.update(cx, |tree, cx| {
                tree.expand(&0, cx);
                for b in 0..9 {
                    tree.expand(&(1 + b * 11_111), cx);
                }
                assert_eq!(tree.visible_count(), 100_000);
            });
            tree
        })
    };

    let make_edits = |offset: usize| -> Vec<TreeEdit<usize, &'static str>> {
        (0..25)
            .flat_map(|i| {
                let id = 2 + (offset + i) * 10;
                [
                    TreeEdit::Rename {
                        id,
                        label: "Renamed".into(),
                    },
                    TreeEdit::Insert {
                        parent: Some(0),
                        index: 0,
                        node: leaf(200_000 + offset * 100 + i),
                    },
                    TreeEdit::Move {
                        id: 200_000 + offset * 100 + i,
                        parent: None,
                        index: 0,
                    },
                    TreeEdit::Remove {
                        id: 200_000 + offset * 100 + i,
                    },
                ]
            })
            .collect()
    };

    let tree_batch = build_tree(cx);
    let batch_edits = make_edits(0);
    let start_batch = Instant::now();
    cx.update(|cx| {
        tree_batch.update(cx, |tree, cx| tree.edit(batch_edits, cx).unwrap());
    });
    let batch_elapsed = start_batch.elapsed();

    let tree_single = build_tree(cx);
    let single_edits = make_edits(1);
    let start_single = Instant::now();
    cx.update(|cx| {
        tree_single.update(cx, |tree, cx| {
            for item in single_edits {
                tree.edit([item], cx).unwrap();
            }
        });
    });
    let single_elapsed = start_single.elapsed();

    let tree_refresh = build_tree(cx);
    let refreshed_roots = vec![branch(
        0,
        (0..9)
            .map(|b| {
                let base = 1 + b * 11_111;
                branch(base, (base + 1..base + 11_111).map(leaf).collect())
            })
            .collect(),
    )];
    let start_refresh = Instant::now();
    cx.update(|cx| {
        tree_refresh.update(cx, |tree, cx| tree.set_roots(refreshed_roots, cx).unwrap());
    });
    let refresh_elapsed = start_refresh.elapsed();

    println!(
        "bench_edit_100k_visible_rows: 1 call x 100 edits = {batch_elapsed:?}; 100 calls x 1 edit = {single_elapsed:?}; set_roots 100k = {refresh_elapsed:?}"
    );
}
