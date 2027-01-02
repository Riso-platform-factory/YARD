#[path = "support/tree_view_part_b.rs"]
mod support;

use gpui::{
    AppContext, Focusable, IntoElement, Keystroke, ParentElement, Styled, TestAppContext,
    VisualTestContext, div, px,
};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    future::poll_fn,
    rc::Rc,
    task::{Poll, Waker},
    time::Duration,
};
use support::{
    Event, active, advance, draw, fixture, focus, lazy, leaf, open, press_key, scripted_loader,
    show, visible,
};
use yard_ui::{TreeChildren, TreeNode, TreeSelectionMode::Multiple, TreeView};

#[derive(Debug, Eq, Hash, PartialEq)]
struct BranchId(usize);

const SENTINEL: usize = usize::MAX;

thread_local! {
    static SENTINEL_CLONES: Cell<usize> = const { Cell::new(0) };
    static KEY_ALLOCATIONS: Cell<Option<usize>> = const { Cell::new(None) };
}

impl Clone for BranchId {
    fn clone(&self) -> Self {
        if self.0 == SENTINEL {
            SENTINEL_CLONES.set(SENTINEL_CLONES.get() + 1);
        }
        Self(self.0)
    }
}

struct CountingAllocator;

impl CountingAllocator {
    fn record_allocation() {
        // The thread-local counter may be gone during thread teardown.
        KEY_ALLOCATIONS
            .try_with(|count| {
                if let Some(previous) = count.get() {
                    count.set(Some(previous + 1));
                }
            })
            .ok();
    }
}

// Forward allocation operations unchanged to the system allocator.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        Self::record_allocation();
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        Self::record_allocation();
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        Self::record_allocation();
        unsafe { System.realloc(ptr, layout, size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

fn dispatch(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let key = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(key, cx));
}

fn next_frame(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| window.simulate_next_frame(cx));
    draw(visual);
}

#[derive(Default)]
struct Reply {
    ready: Cell<bool>,
    waker: RefCell<Option<Waker>>,
}

#[derive(Default)]
struct ManualLoads {
    started: RefCell<Vec<usize>>,
    finished: RefCell<Vec<usize>>,
    replies: RefCell<HashMap<usize, Rc<Reply>>>,
}

impl ManualLoads {
    fn finish(&self, id: usize) {
        let reply = self.replies.borrow()[&id].clone();
        reply.ready.set(true);
        if let Some(waker) = reply.waker.borrow_mut().take() {
            waker.wake();
        }
    }
}

fn node(id: usize, children: TreeChildren<BranchId>) -> TreeNode<BranchId> {
    TreeNode {
        id: BranchId(id),
        label: "Test node".into(),
        data: (),
        children,
    }
}

fn lazy_fixture(
    cx: &mut TestAppContext,
    count: usize,
) -> (
    gpui::Entity<TreeView<BranchId>>,
    VisualTestContext,
    Rc<ManualLoads>,
) {
    let loads = Rc::new(ManualLoads::default());
    let loader_loads = loads.clone();
    let tree = cx.update(|cx| {
        yard_ui::init(cx);
        cx.new(|cx| {
            let roots = (0..count)
                .map(|id| node(id, TreeChildren::Lazy))
                .chain([node(SENTINEL, TreeChildren::Leaf)])
                .collect();
            TreeView::new("tree", roots, cx)
                .unwrap()
                .with_loader(Rc::new(move |id, cx| {
                    let id = id.0;
                    let loads = loader_loads.clone();
                    loads.started.borrow_mut().push(id);
                    let reply = Rc::new(Reply::default());
                    loads.replies.borrow_mut().insert(id, reply.clone());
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
                        Ok(vec![node(10_000 + id, TreeChildren::Leaf)])
                    })
                }))
        })
    });
    let rendered = tree.clone();
    let mut visual = open(cx, 260., 160., move |_, _| {
        div()
            .w(px(220.))
            .h(px(130.))
            .child(rendered.clone())
            .into_any_element()
    });
    visual.update(|window, cx| {
        window.activate_window();
        tree.read(cx).focus_handle(cx).focus(window, cx);
    });
    draw(&mut visual);
    (tree, visual, loads)
}

#[gpui::test]
fn star_bounds_lazy_loads_and_collapse_cancels_waiting_and_running_requests(
    cx: &mut TestAppContext,
) {
    const SIBLINGS: usize = 1_000;
    const MAX_RUNNING: usize = 16;
    let (tree, mut visual, loads) = lazy_fixture(cx, SIBLINGS);

    press_key(&mut visual, "shift-8->*");
    next_frame(&mut visual);
    let first = loads.started.borrow().clone();
    assert!(
        (1..=MAX_RUNNING).contains(&first.len()),
        "started {} loaders before any finished",
        first.len()
    );

    let waiting = (0..SIBLINGS).rev().find(|id| !first.contains(id)).unwrap();
    let running = first[0];
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.collapse(&BranchId(waiting), cx);
            tree.collapse(&BranchId(running), cx);
        })
    });
    let mut released: HashSet<_> = first.iter().copied().collect();
    for id in first {
        loads.finish(id);
    }

    // Drain the rest in batches so a cancelled request cannot hide behind the queue.
    loop {
        next_frame(&mut visual);
        let started = loads.started.borrow().clone();
        assert!(
            !started.contains(&waiting),
            "a cancelled waiting load was started"
        );
        assert!(
            started.len() - released.len() <= MAX_RUNNING,
            "too many loaders started while draining"
        );
        let pending: Vec<_> = started
            .iter()
            .copied()
            .filter(|id| released.insert(*id))
            .collect();
        if pending.is_empty() {
            assert_eq!(
                started.len(),
                SIBLINGS - 1,
                "the queue stopped making progress"
            );
            break;
        }
        for id in pending {
            loads.finish(id);
        }
    }

    // An implementation may drop the running future or discard its late result.
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            assert_eq!(tree.visible_count(), SIBLINGS * 2 - 1);
            assert!(
                !(0..tree.visible_count())
                    .any(|index| tree.visible_id_at(index) == Some(&BranchId(10_000 + running)))
            );
            tree.expand(&BranchId(running), cx);
        })
    });
    next_frame(&mut visual);
    assert_eq!(
        loads
            .started
            .borrow()
            .iter()
            .filter(|&&id| id == running)
            .count(),
        2,
        "the cancelled load must start fresh when reopened"
    );
}

#[gpui::test]
fn loads_completed_together_rebuild_visible_rows_once(cx: &mut TestAppContext) {
    let (tree, mut visual, loads) = lazy_fixture(cx, 128);
    press_key(&mut visual, "shift-8->*");
    next_frame(&mut visual);
    let first = loads.started.borrow().clone();
    assert!(
        first.len() >= 2,
        "the loader must support concurrent requests"
    );
    SENTINEL_CLONES.set(0);
    for id in first.iter().take(2) {
        loads.finish(*id);
    }
    next_frame(&mut visual);

    let rebuild_clones = SENTINEL_CLONES.replace(0);
    assert_eq!(loads.finished.borrow().len(), 2);
    visual.read(|cx| {
        let tree = tree.read(cx);
        for id in first.iter().take(2) {
            assert!(
                (0..tree.visible_count())
                    .any(|index| tree.visible_id_at(index) == Some(&BranchId(10_000 + id)))
            );
        }
    });
    // One flatten clones this unrelated, off-screen ID into a row and its index.
    assert_eq!(
        rebuild_clones, 2,
        "two completions in one frame must share one visible rebuild"
    );
}

#[gpui::test]
fn roots_added_to_a_focused_empty_tree_are_immediately_actionable(cx: &mut TestAppContext) {
    let (tree, events, _subscription) = fixture(cx, vec![], Multiple, None);
    let mut visual = show(cx, &tree, 130.);
    focus(&mut visual, &tree);
    assert_eq!(active(&visual, &tree), None);
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.set_roots(vec![leaf(1), leaf(2)], cx).unwrap()
        })
    });
    draw(&mut visual);

    assert_eq!(active(&visual, &tree), Some(1));
    press_key(&mut visual, "enter");
    press_key(&mut visual, "space");
    assert!(
        events
            .borrow()
            .iter()
            .any(|event| matches!(event, Event::Activated { id: 1 }))
    );
    assert_eq!(
        visual.read(|cx| tree.read(cx).selected_ids().clone()),
        HashSet::from([1])
    );
}

#[gpui::test]
fn shifted_down_skips_retry_and_keeps_the_branch_as_anchor(cx: &mut TestAppContext) {
    let (loader, _) = scripted_loader([(Duration::ZERO, Err("failed".into()))]);
    let (tree, _, _subscription) =
        fixture(cx, vec![lazy(1), leaf(2), leaf(3)], Multiple, Some(loader));
    let mut visual = show(cx, &tree, 130.);
    focus(&mut visual, &tree);
    press_key(&mut visual, "right");
    advance(cx, &mut visual, Duration::from_millis(1));
    assert_eq!(active(&visual, &tree), Some(1));
    assert_eq!(visible(&visual, &tree), [Some(1), None, Some(2), Some(3)]);

    for next in [2, 3] {
        press_key(&mut visual, "shift-down");
        assert_eq!(active(&visual, &tree), Some(next));
        assert_eq!(
            visual.read(|cx| tree.read(cx).selected_ids().clone()),
            (1..=next).collect()
        );
    }
}

#[gpui::test]
fn unmatched_type_to_find_does_not_allocate_per_visible_row(cx: &mut TestAppContext) {
    let (tree, _, _subscription) = fixture(cx, (0..100_000).map(leaf).collect(), Multiple, None);
    let mut visual = show(cx, &tree, 130.);
    focus(&mut visual, &tree);
    press_key(&mut visual, "n");
    assert_eq!(active(&visual, &tree), Some(0));
    press_key(&mut visual, "home");
    assert_eq!(active(&visual, &tree), Some(0));

    // Count synchronous dispatch only. Allow incidental GPUI and prefix-buffer allocations.
    for key in ["z", "q"] {
        KEY_ALLOCATIONS.set(Some(0));
        dispatch(&mut visual, key);
        let allocations = KEY_ALLOCATIONS.replace(None).unwrap();
        assert_eq!(active(&visual, &tree), Some(0));
        assert!(
            allocations < 256,
            "{allocations} allocations for one unmatched key over 100,000 rows"
        );
    }
}
