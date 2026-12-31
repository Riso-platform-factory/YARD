#![allow(dead_code)]

#[path = "virtual_list_interaction.rs"]
pub(super) mod input;
#[path = "tree_view.rs"]
mod model;
#[path = "virtual_list.rs"]
pub(super) mod visual_support;

use gpui::{
    App, AppContext, Focusable, IntoElement, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    SharedString, Subscription, Task, TestAppContext, VisualTestContext,
};
use std::{cell::RefCell, collections::VecDeque, rc::Rc, time::Duration};
use yard_ui::{TreeSelectionMode, TreeViewEvent};

#[allow(unused_imports)]
pub use input::{draw, press_key};
#[allow(unused_imports)]
pub use model::{TestNode, TestTree, TreeChildren, TreeEntity, branch, leaf, viewport};
#[allow(unused_imports)]
pub use visual_support::{bounds, init_scale_settings, open};

pub const PRIMARY: Modifiers = Modifiers {
    platform: cfg!(target_os = "macos"),
    control: !cfg!(target_os = "macos"),
    shift: false,
    alt: false,
    function: false,
};

pub const SELECT_ALL: &str = if cfg!(target_os = "macos") {
    "cmd-a"
} else {
    "ctrl-a"
};

pub type Event = TreeViewEvent<usize>;
pub type Events = Rc<RefCell<Vec<Event>>>;
pub type LoadResult = Result<Vec<TestNode>, SharedString>;
pub type Loader = Rc<dyn Fn(&usize, &mut App) -> Task<LoadResult>>;

#[derive(Clone, Default)]
pub struct Loads {
    pub started: Rc<RefCell<Vec<usize>>>,
    pub finished: Rc<RefCell<Vec<usize>>>,
}

pub fn scripted_loader(
    replies: impl IntoIterator<Item = (Duration, LoadResult)>,
) -> (Loader, Loads) {
    let loads = Loads::default();
    let counters = loads.clone();
    let replies = RefCell::new(replies.into_iter().collect::<VecDeque<_>>());
    let loader: Loader = Rc::new(move |&id, cx| {
        counters.started.borrow_mut().push(id);
        let (delay, result) = replies.borrow_mut().pop_front().expect("unexpected load");
        let timer = cx.background_executor().timer(delay);
        let finished = counters.finished.clone();
        cx.spawn(async move |_| {
            timer.await;
            finished.borrow_mut().push(id);
            result
        })
    });
    (loader, loads)
}

pub fn lazy(id: usize) -> TestNode {
    TestNode {
        children: TreeChildren::Lazy,
        ..leaf(id)
    }
}

pub fn fixture(
    cx: &mut TestAppContext,
    roots: Vec<TestNode>,
    mode: TreeSelectionMode,
    loader: Option<Loader>,
) -> (TreeEntity, Events, Subscription) {
    cx.update(|cx| {
        yard_ui::init(cx);
        let tree = cx.new(|cx| {
            let tree = TestTree::new("tree", roots, cx)
                .unwrap()
                .with_selection_mode(mode);
            match loader {
                Some(loader) => tree.with_loader(loader),
                None => tree,
            }
        });
        let events: Events = Rc::default();
        let observed = events.clone();
        let subscription = cx.subscribe(&tree, move |_, event: &Event, _| {
            observed.borrow_mut().push(event.clone());
        });
        (tree, events, subscription)
    })
}

pub fn show(cx: &mut TestAppContext, tree: &TreeEntity, height: f32) -> VisualTestContext {
    let tree = tree.clone();
    open(cx, 260., height + 30., move |_, _| {
        viewport(&tree, height).into_any_element()
    })
}

pub fn focus(visual: &mut VisualTestContext, tree: &TreeEntity) {
    visual.update(|window, cx| {
        window.activate_window();
        tree.read(cx).focus_handle(cx).focus(window, cx);
    });
    draw(visual);
}

pub fn click(visual: &mut VisualTestContext, index: usize, modifiers: Modifiers) {
    click_row(visual, index, modifiers, 1);
}

pub fn click_row(visual: &mut VisualTestContext, index: usize, modifiers: Modifiers, count: usize) {
    let selector = ["tree/row/0", "tree/row/1", "tree/row/2", "tree/row/3"][index];
    let position = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
        .center();
    visual.simulate_mouse_move(position, None, modifiers);
    visual.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers,
        click_count: count,
        first_mouse: false,
    });
    visual.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers,
        click_count: count,
    });
    draw(visual);
}

pub fn active(visual: &VisualTestContext, tree: &TreeEntity) -> Option<usize> {
    visual.read(|cx| tree.read(cx).active_id().copied())
}

pub fn visible(visual: &VisualTestContext, tree: &TreeEntity) -> Vec<Option<usize>> {
    visual.read(|cx| {
        let tree = tree.read(cx);
        (0..tree.visible_count())
            .map(|index| tree.visible_id_at(index).copied())
            .collect()
    })
}

pub fn advance(cx: &TestAppContext, visual: &mut VisualTestContext, duration: Duration) {
    cx.executor().advance_clock(duration);
    visual.run_until_parked();
    draw(visual);
}
