//! Shared test helpers for keyboard pane split, move, and resize tests.
#![allow(dead_code)]

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, Entity, FocusHandle, InteractiveElement,
    IntoElement, KeyBindingContextPredicate, MouseButton, ParentElement, Pixels, Point, Render,
    SharedString, Size, Styled, Subscription, TestAppContext, VisualTestContext, Window,
    WindowHandle, WindowOptions, div, point, px,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};
use yard_layout::NodeId;
use yard_shell::{self as shell, Emptiable, Extension, NodeInfo, Page, Shell, Slots};

pub type Cards = Rc<RefCell<BTreeMap<String, Entity<Card>>>>;

pub struct Card {
    pub node: String,
    pub marker: usize,
    pub empty: bool,
    pub focus: FocusHandle,
    pub slots: Slots,
}

impl Emptiable for Card {
    fn is_empty(&self, _: &App) -> bool {
        self.empty
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        div()
            .id(SharedString::from(format!("card-{node}")))
            .debug_selector(move || format!("CARD-{node}"))
            .track_focus(&self.focus)
            .size_full()
            .children(self.slots.views("body"))
    }
}

pub struct SimplePage;

impl Render for SimplePage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child("Page")
    }
}

pub fn id(value: &str) -> NodeId {
    NodeId::parse(value).unwrap()
}

pub fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    cx.run_until_parked();
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

pub fn open_window(cx: &mut TestAppContext, window_size: Size<Pixels>) -> WindowHandle<Shell> {
    let open = cx.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    cx.simulate_window_resize(window.into(), window_size);
    draw(window, cx);
    window
}

pub fn register_card(cx: &mut App, ext: &Extension, component: &str, cards: &Cards) {
    let created = cards.clone();
    ext.register(cx, component, &["body"], move |node, slots, _, cx| {
        let focus = cx.focus_handle().tab_stop(true);
        let card = cx.new(|_| Card {
            node: node.to_string(),
            marker: 0,
            empty: false,
            focus,
            slots,
        });
        created.borrow_mut().insert(node.to_string(), card.clone());
        card.into()
    });
    ext.register_empty::<Card>(cx, component);
}

pub fn register_page(cx: &mut App, ext: &Extension, page_id: &str) {
    ext.register_page(cx, Page::new(page_id).title("Test Page"), |_, cx| {
        cx.new(|_| SimplePage).into()
    });
}

pub fn open_page(window: WindowHandle<Shell>, cx: &mut TestAppContext, ext: &Extension, id: &str) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.open_page(window, cx, id))
        .unwrap();
    draw(window, cx);
}

pub fn flush_saves(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(150));
    cx.run_until_parked();
}

pub fn flush_state_saves(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(350));
    cx.run_until_parked();
}

pub fn snapshot(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> Vec<NodeInfo> {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| shell::inspect(window, cx))
        .unwrap()
}

pub fn user_layer_len(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> usize {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| shell::user_layer_len(window, cx))
        .unwrap()
}

pub fn focused(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> Option<String> {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            shell::focused_node(window, cx).map(|node| node.to_string())
        })
        .unwrap()
}

pub fn selected(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    tabs: &str,
) -> Option<String> {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            shell::selected_tab(window, cx, tabs).map(|node| node.to_string())
        })
        .unwrap()
}

pub fn node_bounds(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    node: &str,
) -> Option<Bounds<Pixels>> {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| shell::node_bounds(window, cx, node))
        .unwrap()
}

fn selector(name: impl Into<String>) -> &'static str {
    Box::leak(name.into().into_boxed_str())
}

pub fn click_selector(window: WindowHandle<Shell>, cx: &mut TestAppContext, target: &str) {
    let target = selector(target);
    let mut visual = VisualTestContext::from_window(window.into(), &*cx);
    let bounds = visual
        .debug_bounds(target)
        .unwrap_or_else(|| panic!("missing debug bounds for {target}"));
    visual.simulate_click(bounds.center(), Default::default());
    draw(window, cx);
}

pub fn focus_card(window: WindowHandle<Shell>, cx: &mut TestAppContext, node: &str) {
    let selector = format!("CARD-{node}");
    click_selector(window, cx, &selector);
    assert_eq!(
        focused(window, cx).as_deref(),
        Some(node),
        "expected card {node} to have focus after clicking it"
    );
}

pub fn select_and_focus_tab(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    tabs: &str,
    node: &str,
) {
    if selected(window, cx, tabs).as_deref() != Some(node) {
        click_selector(window, cx, &format!("TAB-{node}"));
        assert_eq!(
            selected(window, cx, tabs).as_deref(),
            Some(node),
            "expected tab {node} to be selected in {tabs}"
        );
    }
    focus_card(window, cx, node);
}

pub fn dispatch_action(window: WindowHandle<Shell>, cx: &mut TestAppContext, name: &str) {
    let action = cx
        .update(|cx| cx.build_action(name, None))
        .unwrap_or_else(|_| panic!("missing action {name}"));
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| window.dispatch_action(action, cx))
        .unwrap();
    draw(window, cx);
}

pub fn press_keys(window: WindowHandle<Shell>, cx: &mut TestAppContext, keystrokes: &str) {
    let mut visual = VisualTestContext::from_window(window.into(), &*cx);
    visual.simulate_keystrokes(keystrokes);
    draw(window, cx);
}

pub fn zone_point(bounds: Bounds<Pixels>, zone: &str) -> Point<Pixels> {
    match zone {
        "left" => point(bounds.left() + px(8.), bounds.center().y),
        "right" => point(bounds.right() - px(8.), bounds.center().y),
        "top" => point(bounds.center().x, bounds.top() + px(8.)),
        "bottom" => point(bounds.center().x, bounds.bottom() - px(8.)),
        "center" => bounds.center(),
        other => panic!("unknown drop zone {other}"),
    }
}

pub fn drag_tab_to_node(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    tab_node: &str,
    target_node: &str,
    zone: &str,
) {
    let target = node_bounds(window, cx, target_node)
        .unwrap_or_else(|| panic!("missing bounds for drop target {target_node}"));
    let end = zone_point(target, zone);
    let mut visual = VisualTestContext::from_window(window.into(), &*cx);
    let tab_selector = selector(format!("TAB-{tab_node}"));
    let start = visual
        .debug_bounds(tab_selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {tab_selector}"))
        .center();
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(start.x + px(5.), start.y),
        MouseButton::Left,
        Default::default(),
    );
    draw(window, cx);
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    draw(window, cx);
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    draw(window, cx);
}

pub fn drag_handle(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    from: Point<Pixels>,
    to: Point<Pixels>,
) {
    let mut visual = VisualTestContext::from_window(window.into(), &*cx);
    visual.simulate_mouse_move(from, None, Default::default());
    visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(to, MouseButton::Left, Default::default());
    draw(window, cx);
}

pub fn assert_near(actual: Pixels, expected: Pixels, tolerance: f32, label: &str) {
    let diff = (f32::from(actual) - f32::from(expected)).abs();
    assert!(
        diff <= tolerance,
        "{label}: actual={actual:?} expected={expected:?} diff={diff} tolerance={tolerance}"
    );
}

pub fn save_baseline_file(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    ext: &Extension,
    file: &Path,
    toggle: &str,
) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.set_hidden(window, cx, toggle, true))
        .unwrap();
    draw(window, cx);
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.set_hidden(window, cx, toggle, false)
        })
        .unwrap();
    draw(window, cx);
    flush_saves(cx);
    assert!(file.exists(), "expected baseline layout file to be saved");
}

#[allow(clippy::too_many_arguments)]
pub fn assert_unchanged(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    file: &Path,
    saved_before: &[u8],
    tree_before: &[NodeInfo],
    len_before: usize,
    calls: &Cell<usize>,
    label: &str,
) {
    flush_saves(cx);
    assert_eq!(calls.get(), 0, "{label}: must not notify layout observers");
    assert_eq!(
        snapshot(window, cx),
        tree_before,
        "{label}: layout must not change"
    );
    assert_eq!(
        user_layer_len(window, cx),
        len_before,
        "{label}: user layer length must not change"
    );
    assert_eq!(
        fs::read(file).unwrap(),
        saved_before,
        "{label}: saved layout file must not change"
    );
}

pub struct Baseline {
    window: WindowHandle<Shell>,
    file: PathBuf,
    saved: Vec<u8>,
    tree: Vec<NodeInfo>,
    len: usize,
    calls: Rc<Cell<usize>>,
    _sub: Subscription,
}

impl Baseline {
    pub fn capture(window: WindowHandle<Shell>, cx: &mut TestAppContext, file: &Path) -> Self {
        flush_saves(cx);
        let saved = fs::read(file).unwrap();
        let tree = snapshot(window, cx);
        let len = user_layer_len(window, cx);
        let calls = Rc::new(Cell::new(0usize));
        let counter = calls.clone();
        let sub = AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| {
                shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
            })
            .unwrap();
        Self {
            window,
            file: file.to_path_buf(),
            saved,
            tree,
            len,
            calls,
            _sub: sub,
        }
    }

    pub fn assert_unchanged(&self, cx: &mut TestAppContext, label: &str) {
        assert_unchanged(
            self.window,
            cx,
            &self.file,
            &self.saved,
            &self.tree,
            self.len,
            &self.calls,
            label,
        );
    }
}

pub fn assert_action_bindings(cx: &mut TestAppContext, table: &[(&str, &[&str])]) {
    cx.update(|cx| {
        shell::bind_default_keys(cx);
        let os = cx.platform_info().os;
        let shell_ctx = KeyBindingContextPredicate::parse("Shell").unwrap();
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        for &(name, expected) in table {
            let action = cx
                .build_action(name, None)
                .unwrap_or_else(|_| panic!("missing action {name}"));
            let bindings: Vec<_> = keymap.bindings_for_action(action.as_ref()).collect();
            let mut keys: Vec<String> = bindings
                .iter()
                .map(|binding| {
                    binding
                        .keystrokes()
                        .iter()
                        .map(|keystroke| keystroke.unparse(os))
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect();
            keys.sort();
            let mut expected = expected.to_vec();
            expected.sort_unstable();
            assert_eq!(keys, expected, "keys bound for {name}");
            for binding in &bindings {
                assert_eq!(
                    binding.predicate().as_deref(),
                    Some(&shell_ctx),
                    "context of a {name} binding"
                );
            }
        }
    });
}
