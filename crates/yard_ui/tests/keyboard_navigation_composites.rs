use gpui::{
    App, AppContext, Bounds, Element, ElementId, Entity, FocusHandle, Focusable, GlobalElementId,
    Hsla, InspectorElementId, InteractiveElement, IntoElement, KeyBinding, KeyUpEvent, Keystroke,
    LayoutId, ParentElement, Pixels, Quad, RenderOnce, Role, Styled, TestAppContext,
    VisualTestContext, Window, accesskit, div, px, size,
};
use std::{
    cell::{Cell, RefCell},
    panic::Location,
    rc::Rc,
};
use yard_ui::{
    Button, IconButton, IconName, Label, List, ListItem, StatusBar, Tab, TabBar, TextInput,
    bind_text_input_keys, h_flex, v_flex,
};

gpui::actions!(keyboard_nav_composites_test, [FocusNext, FocusPrevious]);

// `yard_ui` sits below `yard_test` in the crate graph, so `yard_ui` tests keep a local
// `press_key` helper matching `yard_test::press_key` (KeyDown + KeyUp).
fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .expect("valid keystroke")
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
}

fn step_frames(visual: &mut VisualTestContext, frames: usize) {
    for _ in 0..frames {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
}

fn has_border(quad: &Quad) -> bool {
    quad.border_widths.top.as_f32() > 0.
        || quad.border_widths.right.as_f32() > 0.
        || quad.border_widths.bottom.as_f32() > 0.
        || quad.border_widths.left.as_f32() > 0.
}

fn has_focus_ring_in(
    quads: &[Quad],
    bounds: Bounds<Pixels>,
    scale_factor: f32,
    border_focused: Hsla,
) -> bool {
    const TOLERANCE: f32 = 4.0;
    quads.iter().any(|quad| {
        if quad.border_color != border_focused || !has_border(quad) {
            return false;
        }
        let in_pixels = quad.bounds.map(|edge| px(edge.as_f32() / scale_factor));
        f32::from(in_pixels.left()) >= f32::from(bounds.left()) - TOLERANCE
            && f32::from(in_pixels.top()) >= f32::from(bounds.top()) - TOLERANCE
            && f32::from(in_pixels.right()) <= f32::from(bounds.right()) + TOLERANCE
            && f32::from(in_pixels.bottom()) <= f32::from(bounds.bottom()) + TOLERANCE
    })
}

fn ring_visible_on(visual: &mut VisualTestContext, selector: &'static str) -> bool {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    let (quads, scale, border_focused) = visual.update(|window, cx| {
        (
            window.painted_quads(),
            window.scale_factor(),
            yard_ui::palette(cx).border_focused,
        )
    });
    has_focus_ring_in(&quads, bounds, scale, border_focused)
}

fn focused_handle(visual: &mut VisualTestContext) -> Option<FocusHandle> {
    visual.update(|window, cx| window.focused(cx))
}

// Mirrors `yard_shell`'s `tab_region`: give sibling regions distinct tab-group paths so
// GPUI's TabStopMap keeps a composite's nested group in screen order between `before` and `after`.
fn tab_region(index: isize, region: gpui::Div) -> gpui::Div {
    region.tab_index(index).tab_stop(false).tab_group()
}

fn init_host(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_text_input_keys(cx);
        cx.bind_keys([
            KeyBinding::new("tab", FocusNext, Some("Host")),
            KeyBinding::new("shift-tab", FocusPrevious, Some("Host")),
        ]);
    });
}

// ---------------------------------------------------------------------------
// 1. TabBar: one stop, enters on selected tab, Left/Right/Home/End select, Tab leaves.
// ---------------------------------------------------------------------------

struct TabBarView {
    host_focus: FocusHandle,
    selected: Rc<Cell<usize>>,
}

impl TabBarView {
    fn new(cx: &mut gpui::Context<Self>, selected: Rc<Cell<usize>>) -> Self {
        Self {
            host_focus: cx.focus_handle(),
            selected,
        }
    }
}

impl gpui::Render for TabBarView {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let current = self.selected.get();
        let tabs = [("t1", "First"), ("t2", "Second"), ("t3", "Third")]
            .into_iter()
            .enumerate()
            .map(|(index, (id, label))| {
                let selected = self.selected.clone();
                let view = cx.weak_entity();
                Tab::new(id, label)
                    .selected(index == current)
                    .on_click(move |_, cx| {
                        selected.set(index);
                        let _ = view.update(cx, |_, cx| cx.notify());
                    })
            })
            .collect();

        v_flex()
            .id("host")
            .key_context("Host")
            .track_focus(&self.host_focus)
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .size_full()
            .p_4()
            .gap_4()
            .items_start()
            .child(
                tab_region(0, div().debug_selector(|| "WRAP-before".into()))
                    .child(Button::new("btn-before", "Before").on_click(|_, _| {})),
            )
            .child(tab_region(1, div().w_full()).child(TabBar::new("nav-tabs").tabs(tabs)))
            .child(
                tab_region(2, div().debug_selector(|| "WRAP-after".into()))
                    .child(Button::new("btn-after", "After").on_click(|_, _| {})),
            )
    }
}

#[gpui::test]
fn tab_bar_enters_on_selected_tab_arrows_select_home_end_and_tab_leaves(cx: &mut TestAppContext) {
    init_host(cx);
    let selected = Rc::new(Cell::new(1));
    let selected_for_view = selected.clone();
    let window = cx.open_window(size(px(640.), px(400.)), move |_, cx| {
        TabBarView::new(cx, selected_for_view)
    });
    let host_focus = window
        .read_with(cx, |view, _| view.host_focus.clone())
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);

    // Tab 1: lands on "Before".
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(ring_visible_on(&mut visual, "WRAP-before"));
    let before_handle = focused_handle(&mut visual).expect("before button focused");

    // Tab 2: enters the TabBar on the currently selected tab (index 1, "t2").
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    let tab2_handle = focused_handle(&mut visual).expect("selected tab focused");
    assert_ne!(tab2_handle, before_handle);
    assert_eq!(selected.get(), 1);
    assert!(
        ring_visible_on(&mut visual, "TAB-t2"),
        "Tab must enter TabBar on the selected tab (t2)"
    );
    assert!(!ring_visible_on(&mut visual, "TAB-t1"));
    assert!(!ring_visible_on(&mut visual, "TAB-t3"));

    // Tab 3: leaves the TabBar directly to "After" (TabBar is one stop).
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(
        ring_visible_on(&mut visual, "WRAP-after"),
        "Tab must leave TabBar directly to the next control as one stop"
    );
    let after_handle = focused_handle(&mut visual).expect("after button focused");
    assert_ne!(after_handle, tab2_handle);

    // Shift+Tab re-enters TabBar on the selected tab (t2).
    visual.simulate_keystrokes("shift-tab");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(tab2_handle.clone()));
    assert!(ring_visible_on(&mut visual, "TAB-t2"));

    // Left moves to t1 and selects it.
    visual.simulate_keystrokes("left");
    step_frames(&mut visual, 1);
    let tab1_handle = focused_handle(&mut visual).expect("t1 focused after Left");
    assert_ne!(tab1_handle, tab2_handle);
    assert_eq!(selected.get(), 0, "Left in TabBar selects previous tab");
    assert!(ring_visible_on(&mut visual, "TAB-t1"));

    // Right moves to t2 and selects it.
    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(tab2_handle.clone()));
    assert_eq!(selected.get(), 1, "Right in TabBar selects next tab");
    assert!(ring_visible_on(&mut visual, "TAB-t2"));

    // Right moves to t3 and selects it.
    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    let tab3_handle = focused_handle(&mut visual).expect("t3 focused after Right");
    assert_ne!(tab3_handle, tab2_handle);
    assert_ne!(tab3_handle, tab1_handle);
    assert_eq!(selected.get(), 2, "Right in TabBar selects last tab");
    assert!(ring_visible_on(&mut visual, "TAB-t3"));

    // Home goes to the first tab (t1) and selects it.
    visual.simulate_keystrokes("home");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(tab1_handle.clone()));
    assert_eq!(selected.get(), 0, "Home in TabBar selects first tab");
    assert!(ring_visible_on(&mut visual, "TAB-t1"));

    // End goes to the last tab (t3) and selects it.
    visual.simulate_keystrokes("end");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(tab3_handle.clone()));
    assert_eq!(selected.get(), 2, "End in TabBar selects last tab");
    assert!(ring_visible_on(&mut visual, "TAB-t3"));

    // Tab leaves to "After", and Shift+Tab re-enters on the newly selected tab (t3).
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(after_handle));
    visual.simulate_keystrokes("shift-tab");
    step_frames(&mut visual, 1);
    assert_eq!(
        focused_handle(&mut visual),
        Some(tab3_handle),
        "re-entering TabBar lands on the newly selected tab (t3)"
    );
    assert!(ring_visible_on(&mut visual, "TAB-t3"));
}

// ---------------------------------------------------------------------------
// 2. List with focusable rows: one stop, Up/Down clamp, Home/End, Enter/Space activate.
// ---------------------------------------------------------------------------

struct ListView {
    host_focus: FocusHandle,
    row_handles: [FocusHandle; 3],
    clicks: [Rc<Cell<usize>>; 3],
}

impl ListView {
    fn new(cx: &mut gpui::Context<Self>, clicks: [Rc<Cell<usize>>; 3]) -> Self {
        Self {
            host_focus: cx.focus_handle(),
            row_handles: [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()],
            clicks,
        }
    }
}

impl gpui::Render for ListView {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let mut list = List::new().id("nav-list");
        for (index, (id, label, selector)) in [
            ("row-0", "Alpha", "ROW-0"),
            ("row-1", "Beta", "ROW-1"),
            ("row-2", "Gamma", "ROW-2"),
        ]
        .into_iter()
        .enumerate()
        {
            let clicks = self.clicks[index].clone();
            list = list.child(
                div().debug_selector(move || selector.into()).child(
                    ListItem::new(id)
                        .track_focus(&self.row_handles[index])
                        .child(Label::new(label))
                        .on_click(move |_, _| clicks.set(clicks.get() + 1)),
                ),
            );
        }

        v_flex()
            .id("host")
            .key_context("Host")
            .track_focus(&self.host_focus)
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .size_full()
            .p_4()
            .gap_4()
            .items_start()
            .child(
                tab_region(0, div().debug_selector(|| "WRAP-before".into()))
                    .child(Button::new("btn-before", "Before").on_click(|_, _| {})),
            )
            .child(tab_region(1, div().w(px(240.))).child(list))
            .child(
                tab_region(2, div().debug_selector(|| "WRAP-after".into()))
                    .child(Button::new("btn-after", "After").on_click(|_, _| {})),
            )
    }
}

#[gpui::test]
fn list_with_focusable_rows_is_one_stop_with_up_down_home_end_and_activation(
    cx: &mut TestAppContext,
) {
    init_host(cx);
    let clicks = [
        Rc::new(Cell::new(0)),
        Rc::new(Cell::new(0)),
        Rc::new(Cell::new(0)),
    ];
    let clicks_for_view = clicks.clone();
    let window = cx.open_window(size(px(640.), px(480.)), move |_, cx| {
        ListView::new(cx, clicks_for_view)
    });
    let (host_focus, row_handles) = window
        .read_with(cx, |view, _| {
            (view.host_focus.clone(), view.row_handles.clone())
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);

    // Tab 1 -> "Before".
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(ring_visible_on(&mut visual, "WRAP-before"));

    // Tab 2 -> enters List on first focusable row.
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_eq!(
        focused_handle(&mut visual),
        Some(row_handles[0].clone()),
        "Tab enters List on its first focusable row"
    );
    assert!(ring_visible_on(&mut visual, "ROW-0"));

    // Tab 3 -> leaves List directly to "After" (one stop).
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(
        ring_visible_on(&mut visual, "WRAP-after"),
        "List with focusable rows must be one Tab stop"
    );
    let after_handle = focused_handle(&mut visual).expect("after button focused");

    // Shift+Tab returns to List.
    visual.simulate_keystrokes("shift-tab");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(row_handles[0].clone()));

    // Up at the start stops at row 0.
    visual.simulate_keystrokes("up");
    step_frames(&mut visual, 1);
    assert_eq!(
        focused_handle(&mut visual),
        Some(row_handles[0].clone()),
        "Up at the first row must stop at the start"
    );

    // Down moves through rows and stops at the last row.
    visual.simulate_keystrokes("down");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(row_handles[1].clone()));
    assert!(ring_visible_on(&mut visual, "ROW-1"));

    visual.simulate_keystrokes("down");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(row_handles[2].clone()));
    assert!(ring_visible_on(&mut visual, "ROW-2"));

    visual.simulate_keystrokes("down");
    step_frames(&mut visual, 1);
    assert_eq!(
        focused_handle(&mut visual),
        Some(row_handles[2].clone()),
        "Down at the last row must stop at the end"
    );

    // Up moves back from row 2 to row 1.
    visual.simulate_keystrokes("up");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(row_handles[1].clone()));

    // Home jumps to row 0, End jumps to row 2.
    visual.simulate_keystrokes("home");
    step_frames(&mut visual, 1);
    assert_eq!(
        focused_handle(&mut visual),
        Some(row_handles[0].clone()),
        "Home jumps to the first row"
    );

    visual.simulate_keystrokes("end");
    step_frames(&mut visual, 1);
    assert_eq!(
        focused_handle(&mut visual),
        Some(row_handles[2].clone()),
        "End jumps to the last row"
    );

    // Arrow movement alone did not activate any row.
    assert_eq!(
        [clicks[0].get(), clicks[1].get(), clicks[2].get()],
        [0, 0, 0],
        "moving with arrows must not activate rows"
    );

    // Enter activates the focused row (row 2).
    press_key(&mut visual, "enter");
    step_frames(&mut visual, 1);
    assert_eq!(clicks[2].get(), 1, "Enter activates the focused ListItem");

    // Home -> row 0, Space activates row 0.
    visual.simulate_keystrokes("home");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(row_handles[0].clone()));
    press_key(&mut visual, "space");
    step_frames(&mut visual, 1);
    assert_eq!(clicks[0].get(), 1, "Space activates the focused ListItem");

    // Tab leaves List to "After".
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(after_handle));
}

// ---------------------------------------------------------------------------
// 3. Toolbars: StatusBar has Role::Toolbar (non-focusable container), Tab
//    visits each enabled control in order, and Left/Right move between them.
// ---------------------------------------------------------------------------

#[derive(Default)]
struct A11yProbeResult {
    role: Option<Role>,
    focusable_after_layout: bool,
    focusable_after_paint: bool,
}

struct A11yProbe<E> {
    inner: E,
    result: Rc<RefCell<A11yProbeResult>>,
}

impl<E: Element> IntoElement for A11yProbe<E> {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl<E: Element> Element for A11yProbe<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.inner.id()
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        self.inner.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let layout = self.inner.request_layout(id, inspector, window, cx);
        let role = self.inner.a11y_role();
        let mut node = accesskit::Node::new(role.unwrap_or(Role::Unknown));
        self.inner.write_a11y_info(&mut node);
        let mut out = self.result.borrow_mut();
        out.role = role;
        out.focusable_after_layout = node.supports_action(accesskit::Action::Focus);
        layout
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.inner
            .prepaint(id, inspector, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner
            .paint(id, inspector, bounds, layout, prepaint, window, cx);
        let role = self.inner.a11y_role();
        let mut node = accesskit::Node::new(role.unwrap_or(Role::Unknown));
        self.inner.write_a11y_info(&mut node);
        let mut out = self.result.borrow_mut();
        out.role = role;
        out.focusable_after_paint = node.supports_action(accesskit::Action::Focus);
    }
}

struct StatusBarRoleView {
    result: Rc<RefCell<A11yProbeResult>>,
}

impl gpui::Render for StatusBarRoleView {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let element = RenderOnce::render(
            StatusBar::new("status-role").left(Button::new("sr-0", "One").on_click(|_, _| {})),
            window,
            cx,
        )
        .into_element();
        v_flex().size_full().child(A11yProbe {
            inner: element,
            result: self.result.clone(),
        })
    }
}

struct StatusBarView {
    host_focus: FocusHandle,
    clicks: [Rc<Cell<usize>>; 3],
}

impl StatusBarView {
    fn new(cx: &mut gpui::Context<Self>, clicks: [Rc<Cell<usize>>; 3]) -> Self {
        Self {
            host_focus: cx.focus_handle(),
            clicks,
        }
    }
}

impl gpui::Render for StatusBarView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let c0 = self.clicks[0].clone();
        let c1 = self.clicks[1].clone();
        let c2 = self.clicks[2].clone();
        v_flex()
            .id("host")
            .key_context("Host")
            .track_focus(&self.host_focus)
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .size_full()
            .p_4()
            .gap_4()
            .items_start()
            .child(
                tab_region(0, div().debug_selector(|| "WRAP-before".into()))
                    .child(Button::new("btn-before", "Before").on_click(|_, _| {})),
            )
            .child(
                tab_region(1, div().w_full()).child(
                    StatusBar::new("nav-status-bar")
                        .left(div().debug_selector(|| "SB-0".into()).child(
                            Button::new("sb-0", "One").on_click(move |_, _| {
                                c0.set(c0.get() + 1);
                            }),
                        ))
                        .left(
                            div().debug_selector(|| "SB-1".into()).child(
                                IconButton::new("sb-1", IconName::Plus)
                                    .aria_label("Add")
                                    .on_click(move |_, _| {
                                        c1.set(c1.get() + 1);
                                    }),
                            ),
                        )
                        .right(div().debug_selector(|| "SB-2".into()).child(
                            Button::new("sb-2", "Three").on_click(move |_, _| {
                                c2.set(c2.get() + 1);
                            }),
                        )),
                ),
            )
            .child(
                tab_region(2, div().debug_selector(|| "WRAP-after".into()))
                    .child(Button::new("btn-after", "After").on_click(|_, _| {})),
            )
    }
}

#[gpui::test]
fn status_bar_exposes_toolbar_accessibility_role(cx: &mut TestAppContext) {
    init_host(cx);
    let result = Rc::new(RefCell::new(A11yProbeResult::default()));
    let result_for_view = result.clone();
    let window = cx.open_window(size(px(640.), px(200.)), move |_, _| StatusBarRoleView {
        result: result_for_view,
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    let result = result.borrow();
    assert_eq!(
        result.role,
        Some(Role::Toolbar),
        "StatusBar must expose Role::Toolbar"
    );
    assert!(
        !result.focusable_after_layout && !result.focusable_after_paint,
        "StatusBar container must not track a focus handle or expose AccessKit Action::Focus"
    );
}

#[gpui::test]
fn status_bar_visits_each_control_with_tab_and_arrows_clamp(cx: &mut TestAppContext) {
    init_host(cx);
    let clicks = [
        Rc::new(Cell::new(0)),
        Rc::new(Cell::new(0)),
        Rc::new(Cell::new(0)),
    ];
    let clicks_for_view = clicks.clone();
    let window = cx.open_window(size(px(640.), px(400.)), move |_, cx| {
        StatusBarView::new(cx, clicks_for_view)
    });
    let host_focus = window
        .read_with(cx, |view, _| view.host_focus.clone())
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);

    // Tab walks Before -> SB-0 -> SB-1 -> SB-2 -> After -> wraps to Before.
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(ring_visible_on(&mut visual, "WRAP-before"));
    let before_handle = focused_handle(&mut visual).expect("before button focused");

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(
        ring_visible_on(&mut visual, "SB-0"),
        "Tab must visit StatusBar's first control (SB-0)"
    );
    let sb0 = focused_handle(&mut visual).expect("sb-0 focused");

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(
        ring_visible_on(&mut visual, "SB-1"),
        "Tab must visit StatusBar's second control (SB-1)"
    );
    let sb1 = focused_handle(&mut visual).expect("sb-1 focused");
    assert_ne!(sb1, sb0);

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(
        ring_visible_on(&mut visual, "SB-2"),
        "Tab must visit StatusBar's right-side control (SB-2)"
    );
    let sb2 = focused_handle(&mut visual).expect("sb-2 focused");
    assert_ne!(sb2, sb1);
    assert_ne!(sb2, sb0);

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(
        ring_visible_on(&mut visual, "WRAP-after"),
        "Tab after last StatusBar control moves to After"
    );
    let after_handle = focused_handle(&mut visual).expect("after button focused");

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(before_handle.clone()));

    // Shift+Tab walks in reverse: Before -> After -> SB-2 -> SB-1 -> SB-0 -> Before.
    for expected in [&after_handle, &sb2, &sb1, &sb0, &before_handle] {
        visual.simulate_keystrokes("shift-tab");
        step_frames(&mut visual, 1);
        assert_eq!(focused_handle(&mut visual), Some(expected.clone()));
    }

    // Enter StatusBar on SB-0 and verify Left/Right move across left & right groups and clamp.
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(sb0.clone()));

    visual.simulate_keystrokes("left");
    step_frames(&mut visual, 1);
    assert_eq!(
        focused_handle(&mut visual),
        Some(sb0.clone()),
        "Left at the first status bar control must stop at the start"
    );

    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(sb1.clone()));
    assert!(ring_visible_on(&mut visual, "SB-1"));

    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(sb2.clone()));
    assert!(ring_visible_on(&mut visual, "SB-2"));

    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    assert_eq!(
        focused_handle(&mut visual),
        Some(sb2.clone()),
        "Right at the last status bar control must stop at the end"
    );

    // Left moves back to SB-1, Space activates it, and Tab continues to SB-2 (not After).
    visual.simulate_keystrokes("left");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(sb1.clone()));
    press_key(&mut visual, "space");
    step_frames(&mut visual, 1);
    assert_eq!(
        clicks[1].get(),
        1,
        "Space activates focused status bar control"
    );

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_eq!(
        focused_handle(&mut visual),
        Some(sb2),
        "Tab from SB-1 moves to SB-2 in drawing order"
    );

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(after_handle));
}

// ---------------------------------------------------------------------------
// 4. No leak: TextInput inside or beside a composite keeps arrow / Home / End
//    for caret movement and never moves the composite.
// ---------------------------------------------------------------------------

struct NoLeakView {
    host_focus: FocusHandle,
    selected_tab: Rc<Cell<usize>>,
    row_handles: [FocusHandle; 2],
    tab_input: Entity<TextInput>,
    list_input: Entity<TextInput>,
    toolbar_input: Entity<TextInput>,
    beside_input: Entity<TextInput>,
}

impl NoLeakView {
    fn new(
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
        selected_tab: Rc<Cell<usize>>,
    ) -> Self {
        let make_input =
            |label: &'static str, window: &mut gpui::Window, cx: &mut gpui::Context<Self>| {
                cx.new(|cx| {
                    let mut input = TextInput::new(window, cx).label(label);
                    input.set_text("abcd", cx);
                    input
                })
            };
        Self {
            host_focus: cx.focus_handle(),
            selected_tab,
            row_handles: [cx.focus_handle(), cx.focus_handle()],
            tab_input: make_input("Tab input", window, cx),
            list_input: make_input("List input", window, cx),
            toolbar_input: make_input("Toolbar input", window, cx),
            beside_input: make_input("Beside input", window, cx),
        }
    }
}

impl gpui::Render for NoLeakView {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let current = self.selected_tab.get();
        let tabs = [("t1", "First"), ("t2", "Second"), ("t3", "Third")]
            .into_iter()
            .enumerate()
            .map(|(index, (id, label))| {
                let selected = self.selected_tab.clone();
                let view = cx.weak_entity();
                Tab::new(id, label)
                    .selected(index == current)
                    .on_click(move |_, cx| {
                        selected.set(index);
                        let _ = view.update(cx, |_, cx| cx.notify());
                    })
            })
            .collect();

        v_flex()
            .id("host")
            .key_context("Host")
            .track_focus(&self.host_focus)
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .size_full()
            .p_4()
            .gap_4()
            .items_start()
            .child(
                TabBar::new("leak-tabs")
                    .tabs(tabs)
                    .end_child(div().w(px(140.)).child(self.tab_input.clone())),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_4()
                    .child(
                        div().w(px(220.)).child(
                            List::new()
                                .id("leak-list")
                                .child(
                                    ListItem::new("lr-0")
                                        .track_focus(&self.row_handles[0])
                                        .child(Label::new("Row 0"))
                                        .on_click(|_, _| {}),
                                )
                                .child(div().w(px(180.)).child(self.list_input.clone()))
                                .child(
                                    ListItem::new("lr-1")
                                        .track_focus(&self.row_handles[1])
                                        .child(Label::new("Row 1"))
                                        .on_click(|_, _| {}),
                                ),
                        ),
                    )
                    .child(div().w(px(200.)).child(self.beside_input.clone())),
            )
            .child(
                StatusBar::new("leak-status")
                    .left(Button::new("ls-0", "Left").on_click(|_, _| {}))
                    .left(div().w(px(160.)).child(self.toolbar_input.clone()))
                    .right(Button::new("ls-1", "Right").on_click(|_, _| {})),
            )
    }
}

fn assert_caret_navigation_stays_in_input(
    visual: &mut VisualTestContext,
    input: &Entity<TextInput>,
    context_label: &str,
    also_send_up_down: bool,
) {
    let input_focus = visual.read(|cx| input.focus_handle(cx));
    visual.update(|window, cx| window.focus(&input_focus, cx));
    step_frames(visual, 1);

    // Move caret to end first, then verify Left, Right, Home, End move the caret.
    visual.simulate_keystrokes("end");
    step_frames(visual, 1);
    assert_eq!(
        focused_handle(visual),
        Some(input_focus.clone()),
        "End in {context_label} must keep focus in TextInput"
    );

    visual.simulate_keystrokes("left");
    visual.simulate_keystrokes("left");
    visual.simulate_input("X");
    step_frames(visual, 1);
    assert_eq!(
        input.read_with(visual, |i, _| i.text().to_owned()),
        "abXcd",
        "Left in {context_label} must move the caret inside TextInput"
    );
    assert_eq!(
        focused_handle(visual),
        Some(input_focus.clone()),
        "Left in {context_label} must not move focus to the composite"
    );

    visual.simulate_keystrokes("right");
    visual.simulate_input("Y");
    step_frames(visual, 1);
    assert_eq!(
        input.read_with(visual, |i, _| i.text().to_owned()),
        "abXcYd",
        "Right in {context_label} must move the caret inside TextInput"
    );
    assert_eq!(
        focused_handle(visual),
        Some(input_focus.clone()),
        "Right in {context_label} must not move focus to the composite"
    );

    if also_send_up_down {
        visual.simulate_keystrokes("up");
        visual.simulate_keystrokes("down");
        step_frames(visual, 1);
        assert_eq!(
            focused_handle(visual),
            Some(input_focus.clone()),
            "Up/Down in {context_label} must not move focus to a sibling composite"
        );
    }

    visual.simulate_keystrokes("home");
    visual.simulate_input("^");
    step_frames(visual, 1);
    assert_eq!(
        input.read_with(visual, |i, _| i.text().to_owned()),
        "^abXcYd",
        "Home in {context_label} must move caret to start, not the composite"
    );
    assert_eq!(focused_handle(visual), Some(input_focus.clone()));

    visual.simulate_keystrokes("end");
    visual.simulate_input("$");
    step_frames(visual, 1);
    assert_eq!(
        input.read_with(visual, |i, _| i.text().to_owned()),
        "^abXcYd$",
        "End in {context_label} must move caret to end, not the composite"
    );
    assert_eq!(focused_handle(visual), Some(input_focus));
}

#[gpui::test]
fn arrows_in_text_input_inside_or_beside_composites_move_caret_without_leaking(
    cx: &mut TestAppContext,
) {
    init_host(cx);
    let selected_tab = Rc::new(Cell::new(1));
    let selected_for_view = selected_tab.clone();
    let window = cx.open_window(size(px(720.), px(480.)), move |window, cx| {
        NoLeakView::new(window, cx, selected_for_view)
    });
    let (tab_input, list_input, toolbar_input, beside_input) = window
        .read_with(cx, |view, _| {
            (
                view.tab_input.clone(),
                view.list_input.clone(),
                view.toolbar_input.clone(),
                view.beside_input.clone(),
            )
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    assert_caret_navigation_stays_in_input(&mut visual, &toolbar_input, "StatusBar", false);
    assert_eq!(selected_tab.get(), 1);

    assert_caret_navigation_stays_in_input(&mut visual, &tab_input, "TabBar", false);
    assert_eq!(
        selected_tab.get(),
        1,
        "arrows inside a TextInput in TabBar must not change the selected tab"
    );

    assert_caret_navigation_stays_in_input(&mut visual, &list_input, "List", false);
    assert_eq!(selected_tab.get(), 1);

    assert_caret_navigation_stays_in_input(
        &mut visual,
        &beside_input,
        "TextInput beside composites",
        true,
    );
    assert_eq!(
        selected_tab.get(),
        1,
        "arrows in a TextInput beside TabBar must not change the selected tab"
    );
}

// ---------------------------------------------------------------------------
// 5. TabBar without a selection callback: arrows leave focus and selection
//    on the selected tab.
// ---------------------------------------------------------------------------

struct StaticTabBarView {
    host_focus: FocusHandle,
}

impl StaticTabBarView {
    fn new(cx: &mut gpui::Context<Self>) -> Self {
        Self {
            host_focus: cx.focus_handle(),
        }
    }
}

impl gpui::Render for StaticTabBarView {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let tabs = vec![
            Tab::new("s1", "First"),
            Tab::new("s2", "Second").selected(true),
            Tab::new("s3", "Third"),
        ];

        v_flex()
            .id("host")
            .key_context("Host")
            .track_focus(&self.host_focus)
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .size_full()
            .p_4()
            .gap_4()
            .items_start()
            .child(
                tab_region(0, div().debug_selector(|| "WRAP-before".into()))
                    .child(Button::new("btn-before", "Before").on_click(|_, _| {})),
            )
            .child(tab_region(1, div().w_full()).child(TabBar::new("static-tabs").tabs(tabs)))
            .child(
                tab_region(2, div().debug_selector(|| "WRAP-after".into()))
                    .child(Button::new("btn-after", "After").on_click(|_, _| {})),
            )
    }
}

#[gpui::test]
fn tab_bar_without_selection_callback_ignores_arrows_and_keeps_focus_on_selected_tab(
    cx: &mut TestAppContext,
) {
    init_host(cx);
    let window = cx.open_window(size(px(640.), px(320.)), |_, cx| StaticTabBarView::new(cx));
    let host_focus = window
        .read_with(cx, |view, _| view.host_focus.clone())
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);

    // Tab 1 -> Before, Tab 2 -> enters TabBar on selected tab (s2).
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(ring_visible_on(&mut visual, "WRAP-before"));

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    let selected_handle = focused_handle(&mut visual).expect("selected tab focused");
    assert!(
        ring_visible_on(&mut visual, "TAB-s2"),
        "Tab must enter static TabBar on the selected tab (s2)"
    );

    // Left, Right, Home, and End must leave focus and selection on s2.
    for key in ["left", "right", "home", "end"] {
        visual.simulate_keystrokes(key);
        step_frames(&mut visual, 1);
        assert_eq!(
            focused_handle(&mut visual),
            Some(selected_handle.clone()),
            "`{key}` in a TabBar without a selection callback must keep focus on the selected tab"
        );
        assert!(ring_visible_on(&mut visual, "TAB-s2"));
        assert!(!ring_visible_on(&mut visual, "TAB-s1"));
        assert!(!ring_visible_on(&mut visual, "TAB-s3"));
    }

    // Tab leaves to After, and Shift+Tab returns to the still-selected tab (s2).
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(ring_visible_on(&mut visual, "WRAP-after"));

    visual.simulate_keystrokes("shift-tab");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(selected_handle));
    assert!(ring_visible_on(&mut visual, "TAB-s2"));
}

struct MixedTabBarView {
    host_focus: FocusHandle,
    selected: Rc<Cell<usize>>,
    selectable: [bool; 3],
}

impl MixedTabBarView {
    fn new(cx: &mut gpui::Context<Self>, selected: Rc<Cell<usize>>, selectable: [bool; 3]) -> Self {
        Self {
            host_focus: cx.focus_handle(),
            selected,
            selectable,
        }
    }
}

impl gpui::Render for MixedTabBarView {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let current = self.selected.get();
        let tabs = [("m0", "A"), ("m1", "B"), ("m2", "C")]
            .into_iter()
            .enumerate()
            .map(|(index, (id, label))| {
                let tab = Tab::new(id, label).selected(index == current);
                if self.selectable[index] {
                    let selected = self.selected.clone();
                    let view = cx.weak_entity();
                    tab.on_click(move |_, cx| {
                        selected.set(index);
                        let _ = view.update(cx, |_, cx| cx.notify());
                    })
                } else {
                    tab
                }
            })
            .collect();

        v_flex()
            .id("host")
            .key_context("Host")
            .track_focus(&self.host_focus)
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .size_full()
            .p_4()
            .gap_4()
            .items_start()
            .child(
                tab_region(0, div().debug_selector(|| "WRAP-before".into()))
                    .child(Button::new("btn-before", "Before").on_click(|_, _| {})),
            )
            .child(tab_region(1, div().w_full()).child(TabBar::new("mixed-tabs").tabs(tabs)))
            .child(
                tab_region(2, div().debug_selector(|| "WRAP-after".into()))
                    .child(Button::new("btn-after", "After").on_click(|_, _| {})),
            )
    }
}

#[gpui::test]
fn tab_bar_arrows_skip_callback_free_tabs(cx: &mut TestAppContext) {
    init_host(cx);
    // Selectable A (0), callback-free B (1), selectable C (2).
    let selected = Rc::new(Cell::new(0));
    let selected_for_view = selected.clone();
    let window = cx.open_window(size(px(640.), px(320.)), move |_, cx| {
        MixedTabBarView::new(cx, selected_for_view, [true, false, true])
    });
    let host_focus = window
        .read_with(cx, |view, _| view.host_focus.clone())
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);

    // Tab 1 -> Before, Tab 2 -> enters TabBar on A (m0).
    visual.simulate_keystrokes("tab");
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    let tab_a = focused_handle(&mut visual).expect("tab A focused");
    assert!(ring_visible_on(&mut visual, "TAB-m0"));

    // Right from A skips callback-free B and lands on C.
    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    let tab_c = focused_handle(&mut visual).expect("tab C focused");
    assert_ne!(tab_c, tab_a);
    assert_eq!(
        selected.get(),
        2,
        "Right from A must skip callback-free B and select C"
    );
    assert!(ring_visible_on(&mut visual, "TAB-m2"));
    assert!(!ring_visible_on(&mut visual, "TAB-m1"));

    // Right at C stops at C.
    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(tab_c));
    assert_eq!(selected.get(), 2);

    // Left from C skips callback-free B and returns to A.
    visual.simulate_keystrokes("left");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(tab_a));
    assert_eq!(
        selected.get(),
        0,
        "Left from C must skip callback-free B and select A"
    );
    assert!(ring_visible_on(&mut visual, "TAB-m0"));
}

#[gpui::test]
fn tab_bar_end_goes_to_last_selectable_when_last_tab_has_no_callback(cx: &mut TestAppContext) {
    init_host(cx);
    // Selectable A (0), selectable B (1), callback-free C (2).
    let selected = Rc::new(Cell::new(0));
    let selected_for_view = selected.clone();
    let window = cx.open_window(size(px(640.), px(320.)), move |_, cx| {
        MixedTabBarView::new(cx, selected_for_view, [true, true, false])
    });
    let host_focus = window
        .read_with(cx, |view, _| view.host_focus.clone())
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);

    visual.simulate_keystrokes("tab");
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    let tab_a = focused_handle(&mut visual).expect("tab A focused");
    assert!(ring_visible_on(&mut visual, "TAB-m0"));

    // End goes to B (the last selectable tab), not callback-free C.
    visual.simulate_keystrokes("end");
    step_frames(&mut visual, 1);
    let tab_b = focused_handle(&mut visual).expect("tab B focused");
    assert_ne!(tab_b, tab_a);
    assert_eq!(
        selected.get(),
        1,
        "End must select the last selectable tab (B) when the last tab has no callback"
    );
    assert!(ring_visible_on(&mut visual, "TAB-m1"));
    assert!(!ring_visible_on(&mut visual, "TAB-m2"));

    // Right from B stays on B (never enters callback-free C).
    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(tab_b));
    assert_eq!(selected.get(), 1);
}

#[gpui::test]
fn tab_bar_home_goes_to_first_selectable_when_first_tab_has_no_callback(cx: &mut TestAppContext) {
    init_host(cx);
    // Callback-free A (0), selectable B (1), selectable C (2).
    let selected = Rc::new(Cell::new(2));
    let selected_for_view = selected.clone();
    let window = cx.open_window(size(px(640.), px(320.)), move |_, cx| {
        MixedTabBarView::new(cx, selected_for_view, [false, true, true])
    });
    let host_focus = window
        .read_with(cx, |view, _| view.host_focus.clone())
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);

    visual.simulate_keystrokes("tab");
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    let tab_c = focused_handle(&mut visual).expect("tab C focused");
    assert!(ring_visible_on(&mut visual, "TAB-m2"));

    // Home goes to B (the first selectable tab), not callback-free A.
    visual.simulate_keystrokes("home");
    step_frames(&mut visual, 1);
    let tab_b = focused_handle(&mut visual).expect("tab B focused");
    assert_ne!(tab_b, tab_c);
    assert_eq!(
        selected.get(),
        1,
        "Home must select the first selectable tab (B) when the first tab has no callback"
    );
    assert!(ring_visible_on(&mut visual, "TAB-m1"));
    assert!(!ring_visible_on(&mut visual, "TAB-m0"));

    // Left from B stays on B (never enters callback-free A).
    visual.simulate_keystrokes("left");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(tab_b));
    assert_eq!(selected.get(), 1);
}

// ---------------------------------------------------------------------------
// 6. Lists: two id-less lists from the same call site keep their old behavior
//    with no shared state and no collision; lists with explicit ids rove.
// ---------------------------------------------------------------------------

fn build_idless_list(
    handles: &[FocusHandle; 2],
    clicks: &[Rc<Cell<usize>>; 2],
    row_ids: [&'static str; 2],
) -> List {
    // One shared call site for `List::new()`.
    let mut list = List::new();
    for (index, label) in ["Alpha", "Beta"].into_iter().enumerate() {
        let clicks = clicks[index].clone();
        list = list.child(
            ListItem::new(row_ids[index])
                .track_focus(&handles[index])
                .child(Label::new(label))
                .on_click(move |_, _| clicks.set(clicks.get() + 1)),
        );
    }
    list
}

struct TwoIdlessListsSameRowIdsView {
    host_focus: FocusHandle,
    list_a: [FocusHandle; 2],
    list_b: [FocusHandle; 2],
    clicks_a: [Rc<Cell<usize>>; 2],
    clicks_b: [Rc<Cell<usize>>; 2],
}

impl TwoIdlessListsSameRowIdsView {
    fn new(
        cx: &mut gpui::Context<Self>,
        clicks_a: [Rc<Cell<usize>>; 2],
        clicks_b: [Rc<Cell<usize>>; 2],
    ) -> Self {
        Self {
            host_focus: cx.focus_handle(),
            list_a: [cx.focus_handle(), cx.focus_handle()],
            list_b: [cx.focus_handle(), cx.focus_handle()],
            clicks_a,
            clicks_b,
        }
    }
}

impl gpui::Render for TwoIdlessListsSameRowIdsView {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        // Two id-less lists from the same call site with the same row ids, scoped by parent ids.
        v_flex()
            .id("host")
            .key_context("Host")
            .track_focus(&self.host_focus)
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .size_full()
            .p_4()
            .gap_4()
            .child(
                div()
                    .id("list-parent-a")
                    .w(px(240.))
                    .child(build_idless_list(
                        &self.list_a,
                        &self.clicks_a,
                        ["row-0", "row-1"],
                    )),
            )
            .child(
                div()
                    .id("list-parent-b")
                    .w(px(240.))
                    .child(build_idless_list(
                        &self.list_b,
                        &self.clicks_b,
                        ["row-0", "row-1"],
                    )),
            )
    }
}

#[gpui::test]
fn two_idless_lists_from_same_call_site_with_same_row_ids_keep_old_behavior(
    cx: &mut TestAppContext,
) {
    init_host(cx);
    let clicks_a = [Rc::new(Cell::new(0)), Rc::new(Cell::new(0))];
    let clicks_b = [Rc::new(Cell::new(0)), Rc::new(Cell::new(0))];
    let ca = clicks_a.clone();
    let cb = clicks_b.clone();
    let window = cx.open_window(size(px(640.), px(480.)), move |_, cx| {
        TwoIdlessListsSameRowIdsView::new(cx, ca, cb)
    });
    let (host_focus, list_a, list_b) = window
        .read_with(cx, |view, _| {
            (
                view.host_focus.clone(),
                view.list_a.clone(),
                view.list_b.clone(),
            )
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);

    // Without an explicit list id, every focusable row is its own Tab stop (no roving).
    let expected_order = [
        list_a[0].clone(),
        list_a[1].clone(),
        list_b[0].clone(),
        list_b[1].clone(),
    ];
    for (step, expected) in expected_order.iter().enumerate() {
        visual.simulate_keystrokes("tab");
        step_frames(&mut visual, 1);
        assert_eq!(
            focused_handle(&mut visual),
            Some(expected.clone()),
            "Tab step {step} must visit every focusable row of id-less lists without roving"
        );
        // Arrows, Home, and End do not rove an id-less list.
        for key in ["down", "up", "home", "end"] {
            visual.simulate_keystrokes(key);
            step_frames(&mut visual, 1);
            assert_eq!(
                focused_handle(&mut visual),
                Some(expected.clone()),
                "`{key}` must not rove an id-less list"
            );
        }
        press_key(&mut visual, "space");
        step_frames(&mut visual, 1);
    }

    assert_eq!(
        [
            clicks_a[0].get(),
            clicks_a[1].get(),
            clicks_b[0].get(),
            clicks_b[1].get(),
        ],
        [1, 1, 1, 1],
        "each row in both id-less lists must activate independently with no collision"
    );

    // Shift+Tab walks back through every row in reverse.
    for expected in expected_order.iter().rev().skip(1) {
        visual.simulate_keystrokes("shift-tab");
        step_frames(&mut visual, 1);
        assert_eq!(focused_handle(&mut visual), Some(expected.clone()));
    }
}

struct TwoIdlessListsSameParentView {
    host_focus: FocusHandle,
    list_a: [FocusHandle; 2],
    list_b: [FocusHandle; 2],
    clicks_a: [Rc<Cell<usize>>; 2],
    clicks_b: [Rc<Cell<usize>>; 2],
}

impl TwoIdlessListsSameParentView {
    fn new(
        cx: &mut gpui::Context<Self>,
        clicks_a: [Rc<Cell<usize>>; 2],
        clicks_b: [Rc<Cell<usize>>; 2],
    ) -> Self {
        Self {
            host_focus: cx.focus_handle(),
            list_a: [cx.focus_handle(), cx.focus_handle()],
            list_b: [cx.focus_handle(), cx.focus_handle()],
            clicks_a,
            clicks_b,
        }
    }
}

impl gpui::Render for TwoIdlessListsSameParentView {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        // Two id-less lists from the same call site directly inside one parent (no parent ids).
        v_flex()
            .id("host")
            .key_context("Host")
            .track_focus(&self.host_focus)
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .size_full()
            .p_4()
            .gap_4()
            .child(build_idless_list(
                &self.list_a,
                &self.clicks_a,
                ["a-0", "a-1"],
            ))
            .child(build_idless_list(
                &self.list_b,
                &self.clicks_b,
                ["b-0", "b-1"],
            ))
    }
}

#[gpui::test]
fn two_idless_lists_from_same_call_site_in_same_parent_have_no_shared_state(
    cx: &mut TestAppContext,
) {
    init_host(cx);
    let clicks_a = [Rc::new(Cell::new(0)), Rc::new(Cell::new(0))];
    let clicks_b = [Rc::new(Cell::new(0)), Rc::new(Cell::new(0))];
    let ca = clicks_a.clone();
    let cb = clicks_b.clone();
    let window = cx.open_window(size(px(640.), px(480.)), move |_, cx| {
        TwoIdlessListsSameParentView::new(cx, ca, cb)
    });
    let (host_focus, list_a, list_b) = window
        .read_with(cx, |view, _| {
            (
                view.host_focus.clone(),
                view.list_a.clone(),
                view.list_b.clone(),
            )
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);

    for expected in [&list_a[0], &list_a[1], &list_b[0], &list_b[1]] {
        visual.simulate_keystrokes("tab");
        step_frames(&mut visual, 1);
        assert_eq!(focused_handle(&mut visual), Some(expected.clone()));
        visual.simulate_keystrokes("down");
        step_frames(&mut visual, 1);
        assert_eq!(
            focused_handle(&mut visual),
            Some(expected.clone()),
            "id-less lists in the same parent must not rove or share state"
        );
        press_key(&mut visual, "space");
        step_frames(&mut visual, 1);
    }

    assert_eq!(
        [
            clicks_a[0].get(),
            clicks_a[1].get(),
            clicks_b[0].get(),
            clicks_b[1].get(),
        ],
        [1, 1, 1, 1]
    );
}

fn build_identified_list(
    list_id: &'static str,
    handles: &[FocusHandle; 2],
    clicks: &[Rc<Cell<usize>>; 2],
) -> List {
    let mut list = List::new().id(list_id);
    for (index, (row_id, label)) in [("row-0", "Alpha"), ("row-1", "Beta")]
        .into_iter()
        .enumerate()
    {
        let clicks = clicks[index].clone();
        list = list.child(
            ListItem::new(row_id)
                .track_focus(&handles[index])
                .child(Label::new(label))
                .on_click(move |_, _| clicks.set(clicks.get() + 1)),
        );
    }
    list
}

struct TwoIdentifiedListsView {
    host_focus: FocusHandle,
    list_a: [FocusHandle; 2],
    list_b: [FocusHandle; 2],
    clicks_a: [Rc<Cell<usize>>; 2],
    clicks_b: [Rc<Cell<usize>>; 2],
}

impl TwoIdentifiedListsView {
    fn new(
        cx: &mut gpui::Context<Self>,
        clicks_a: [Rc<Cell<usize>>; 2],
        clicks_b: [Rc<Cell<usize>>; 2],
    ) -> Self {
        Self {
            host_focus: cx.focus_handle(),
            list_a: [cx.focus_handle(), cx.focus_handle()],
            list_b: [cx.focus_handle(), cx.focus_handle()],
            clicks_a,
            clicks_b,
        }
    }
}

impl gpui::Render for TwoIdentifiedListsView {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        v_flex()
            .id("host")
            .key_context("Host")
            .track_focus(&self.host_focus)
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .size_full()
            .p_4()
            .gap_4()
            .child(build_identified_list(
                "roving-list-a",
                &self.list_a,
                &self.clicks_a,
            ))
            .child(build_identified_list(
                "roving-list-b",
                &self.list_b,
                &self.clicks_b,
            ))
    }
}

#[gpui::test]
fn lists_with_explicit_ids_from_same_call_site_rove_independently(cx: &mut TestAppContext) {
    init_host(cx);
    let clicks_a = [Rc::new(Cell::new(0)), Rc::new(Cell::new(0))];
    let clicks_b = [Rc::new(Cell::new(0)), Rc::new(Cell::new(0))];
    let ca = clicks_a.clone();
    let cb = clicks_b.clone();
    let window = cx.open_window(size(px(640.), px(480.)), move |_, cx| {
        TwoIdentifiedListsView::new(cx, ca, cb)
    });
    let (host_focus, list_a, list_b) = window
        .read_with(cx, |view, _| {
            (
                view.host_focus.clone(),
                view.list_a.clone(),
                view.list_b.clone(),
            )
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);

    // Tab enters list A on row 0; Down roves to row 1.
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(list_a[0].clone()));

    visual.simulate_keystrokes("down");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(list_a[1].clone()));
    press_key(&mut visual, "enter");
    step_frames(&mut visual, 1);
    assert_eq!(clicks_a[1].get(), 1);

    // Tab leaves list A and enters list B on its own initial row (row 0).
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(list_b[0].clone()));

    visual.simulate_keystrokes("end");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(list_b[1].clone()));
    press_key(&mut visual, "space");
    step_frames(&mut visual, 1);
    assert_eq!(clicks_b[1].get(), 1);

    // Shift+Tab returns to list A on its remembered row (row 1).
    visual.simulate_keystrokes("shift-tab");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(list_a[1].clone()));
    assert_eq!(clicks_a[0].get(), 0);
    assert_eq!(clicks_b[0].get(), 0);
}

struct NestedIdlessListView {
    host_focus: FocusHandle,
    outer: [FocusHandle; 2],
    inner: [FocusHandle; 2],
    outer_clicks: [Rc<Cell<usize>>; 2],
    inner_clicks: [Rc<Cell<usize>>; 2],
}

impl NestedIdlessListView {
    fn new(
        cx: &mut gpui::Context<Self>,
        outer_clicks: [Rc<Cell<usize>>; 2],
        inner_clicks: [Rc<Cell<usize>>; 2],
    ) -> Self {
        Self {
            host_focus: cx.focus_handle(),
            outer: [cx.focus_handle(), cx.focus_handle()],
            inner: [cx.focus_handle(), cx.focus_handle()],
            outer_clicks,
            inner_clicks,
        }
    }
}

impl gpui::Render for NestedIdlessListView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let o0 = self.outer_clicks[0].clone();
        let o1 = self.outer_clicks[1].clone();
        let i0 = self.inner_clicks[0].clone();
        let i1 = self.inner_clicks[1].clone();

        let inner_list = List::new()
            .child(
                ListItem::new("inner-0")
                    .track_focus(&self.inner[0])
                    .child(Label::new("Inner 0"))
                    .on_click(move |_, _| i0.set(i0.get() + 1)),
            )
            .child(
                ListItem::new("inner-1")
                    .track_focus(&self.inner[1])
                    .child(Label::new("Inner 1"))
                    .on_click(move |_, _| i1.set(i1.get() + 1)),
            );

        let outer_list = List::new()
            .id("outer-keyed-list")
            .child(
                ListItem::new("outer-0")
                    .track_focus(&self.outer[0])
                    .child(Label::new("Outer 0"))
                    .on_click(move |_, _| o0.set(o0.get() + 1)),
            )
            .child(inner_list)
            .child(
                ListItem::new("outer-1")
                    .track_focus(&self.outer[1])
                    .child(Label::new("Outer 1"))
                    .on_click(move |_, _| o1.set(o1.get() + 1)),
            );

        v_flex()
            .id("host")
            .key_context("Host")
            .track_focus(&self.host_focus)
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .size_full()
            .p_4()
            .gap_4()
            .items_start()
            .child(
                tab_region(0, div().debug_selector(|| "WRAP-before".into()))
                    .child(Button::new("btn-before", "Before").on_click(|_, _| {})),
            )
            .child(tab_region(1, div().w(px(260.))).child(outer_list))
            .child(
                tab_region(2, div().debug_selector(|| "WRAP-after".into()))
                    .child(Button::new("btn-after", "After").on_click(|_, _| {})),
            )
    }
}

#[gpui::test]
fn nested_idless_list_inside_keyed_list_is_not_roved_by_outer_list(cx: &mut TestAppContext) {
    init_host(cx);
    let outer_clicks = [Rc::new(Cell::new(0)), Rc::new(Cell::new(0))];
    let inner_clicks = [Rc::new(Cell::new(0)), Rc::new(Cell::new(0))];
    let oc = outer_clicks.clone();
    let ic = inner_clicks.clone();
    let window = cx.open_window(size(px(640.), px(480.)), move |_, cx| {
        NestedIdlessListView::new(cx, oc, ic)
    });
    let (host_focus, outer, inner) = window
        .read_with(cx, |view, _| {
            (
                view.host_focus.clone(),
                view.outer.clone(),
                view.inner.clone(),
            )
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);

    // Tab 1 -> Before, Tab 2 -> outer list's active row (outer[0]).
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(ring_visible_on(&mut visual, "WRAP-before"));

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_eq!(
        focused_handle(&mut visual),
        Some(outer[0].clone()),
        "Tab must enter the keyed outer list on outer[0]"
    );

    // Outer list's Down/Up/End/Home rove only among outer rows, skipping nested id-less inner rows.
    visual.simulate_keystrokes("down");
    step_frames(&mut visual, 1);
    assert_eq!(
        focused_handle(&mut visual),
        Some(outer[1].clone()),
        "Down in the keyed outer list must move directly from outer[0] to outer[1], skipping inner id-less rows"
    );
    visual.simulate_keystrokes("down");
    step_frames(&mut visual, 1);
    assert_eq!(
        focused_handle(&mut visual),
        Some(outer[1].clone()),
        "Down at outer[1] must stop at outer[1]"
    );
    visual.simulate_keystrokes("up");
    step_frames(&mut visual, 1);
    assert_eq!(
        focused_handle(&mut visual),
        Some(outer[0].clone()),
        "Up in the keyed outer list must move directly from outer[1] back to outer[0]"
    );
    visual.simulate_keystrokes("end");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(outer[1].clone()));
    visual.simulate_keystrokes("home");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(outer[0].clone()));

    // Tab moves past outer[0] into each inner id-less row as its own Tab stop, then to After.
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_eq!(
        focused_handle(&mut visual),
        Some(inner[0].clone()),
        "inner[0] in a nested id-less List must remain its own Tab stop"
    );

    // Arrows / Home / End on an inner row must not rove either the inner list or the outer list.
    for key in ["down", "up", "home", "end"] {
        visual.simulate_keystrokes(key);
        step_frames(&mut visual, 1);
        assert_eq!(
            focused_handle(&mut visual),
            Some(inner[0].clone()),
            "`{key}` on inner[0] in a nested id-less List must not move focus"
        );
    }
    press_key(&mut visual, "space");
    step_frames(&mut visual, 1);
    assert_eq!(inner_clicks[0].get(), 1);

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_eq!(
        focused_handle(&mut visual),
        Some(inner[1].clone()),
        "inner[1] in a nested id-less List must remain its own Tab stop"
    );
    for key in ["down", "up", "home", "end"] {
        visual.simulate_keystrokes(key);
        step_frames(&mut visual, 1);
        assert_eq!(
            focused_handle(&mut visual),
            Some(inner[1].clone()),
            "`{key}` on inner[1] in a nested id-less List must not move focus"
        );
    }
    press_key(&mut visual, "space");
    step_frames(&mut visual, 1);
    assert_eq!(inner_clicks[1].get(), 1);

    // Tab leaves to After (outer[1] is not a Tab stop while outer[0] is active).
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(ring_visible_on(&mut visual, "WRAP-after"));

    // Shift+Tab walks back After -> inner[1] -> inner[0] -> outer[0].
    visual.simulate_keystrokes("shift-tab");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(inner[1].clone()));
    visual.simulate_keystrokes("shift-tab");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(inner[0].clone()));
    visual.simulate_keystrokes("shift-tab");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(outer[0].clone()));

    assert_eq!([outer_clicks[0].get(), outer_clicks[1].get()], [0, 0]);
}
