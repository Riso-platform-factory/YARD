use gpui::{
    App, AppContext, Bounds, Element, ElementId, Entity, FocusHandle, Focusable, GlobalElementId,
    Hsla, InspectorElementId, InteractiveElement, IntoElement, KeyBinding, KeyUpEvent, Keystroke,
    LayoutId, ParentElement, Pixels, Quad, RenderOnce, Role, StyleRefinement, Styled,
    TestAppContext, VisualTestContext, Window, accesskit, div, px, size,
};
use std::{
    cell::{Cell, RefCell},
    panic::Location,
    rc::Rc,
};
use yard_ui::{
    Button, Dropdown, IconButton, IconName, Switch, TextInput, Toolbar, bind_text_input_keys,
    v_flex,
};

gpui::actions!(toolbar_test, [FocusNext, FocusPrevious, TabChordAction]);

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

fn assert_focused(visual: &mut VisualTestContext, expected: &FocusHandle, context: &str) {
    assert_eq!(focused_handle(visual).as_ref(), Some(expected), "{context}");
}

fn assert_focus_in(
    visual: &mut VisualTestContext,
    allowed: &[&FocusHandle],
    context: &str,
) -> FocusHandle {
    let focused = focused_handle(visual)
        .unwrap_or_else(|| panic!("{context}: expected a member or sibling to hold focus"));
    assert!(
        allowed.iter().any(|handle| **handle == focused),
        "{context}: focus must never land on the toolbar container"
    );
    focused
}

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
// 1. Role Toolbar, its label, and non-focusable container (including a11y).
// ---------------------------------------------------------------------------

#[derive(Default)]
struct A11yProbeResult {
    role: Option<Role>,
    label: Option<String>,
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
        out.label = node.label().map(str::to_owned);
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
        out.label = node.label().map(str::to_owned);
        out.focusable_after_paint = node.supports_action(accesskit::Action::Focus);
    }
}

struct A11yToolbarView {
    labeled: Rc<RefCell<A11yProbeResult>>,
    unlabeled: Rc<RefCell<A11yProbeResult>>,
}

impl gpui::Render for A11yToolbarView {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let labeled = RenderOnce::render(
            Toolbar::new("editor-toolbar")
                .aria_label("Editor actions")
                .child(Button::new("a11y-btn", "Run").on_click(|_, _| {})),
            window,
            cx,
        )
        .into_element();
        let unlabeled = RenderOnce::render(
            Toolbar::new("plain-toolbar")
                .child(Button::new("a11y-plain-btn", "Plain").on_click(|_, _| {})),
            window,
            cx,
        )
        .into_element();

        v_flex()
            .size_full()
            .p_4()
            .gap_2()
            .child(A11yProbe {
                inner: labeled,
                result: self.labeled.clone(),
            })
            .child(A11yProbe {
                inner: unlabeled,
                result: self.unlabeled.clone(),
            })
    }
}

#[gpui::test]
fn toolbar_exposes_role_label_and_non_focusable_container(cx: &mut TestAppContext) {
    init_host(cx);
    let labeled = Rc::new(RefCell::new(A11yProbeResult::default()));
    let unlabeled = Rc::new(RefCell::new(A11yProbeResult::default()));
    let labeled_for_view = labeled.clone();
    let unlabeled_for_view = unlabeled.clone();

    let window = cx.open_window(size(px(400.), px(200.)), move |_, _| A11yToolbarView {
        labeled: labeled_for_view,
        unlabeled: unlabeled_for_view,
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    let labeled = labeled.borrow();
    assert_eq!(
        labeled.role,
        Some(Role::Toolbar),
        "Toolbar must expose Role::Toolbar"
    );
    assert_eq!(
        labeled.label.as_deref(),
        Some("Editor actions"),
        "Toolbar must expose its aria_label"
    );
    assert!(
        !labeled.focusable_after_layout && !labeled.focusable_after_paint,
        "Toolbar container must track no focus handle and must not expose AccessKit Action::Focus"
    );

    let unlabeled = unlabeled.borrow();
    assert_eq!(unlabeled.role, Some(Role::Toolbar));
    assert_eq!(unlabeled.label, None);
    assert!(
        !unlabeled.focusable_after_layout && !unlabeled.focusable_after_paint,
        "unlabeled Toolbar container must not expose AccessKit Action::Focus"
    );
}

// ---------------------------------------------------------------------------
// 2. Members of each supported kind (Button, IconButton, Switch, Dropdown)
//    visited by Tab/Shift+Tab in drawing order, arrows clamp, disabled skipped.
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct KindCounters {
    button: Rc<Cell<usize>>,
    icon: Rc<Cell<usize>>,
    switch_on: Rc<Cell<bool>>,
    switch_toggles: Rc<Cell<usize>>,
    dropdown_selected: Rc<Cell<Option<usize>>>,
    disabled_calls: Rc<Cell<usize>>,
}

impl Default for KindCounters {
    fn default() -> Self {
        Self {
            button: Rc::new(Cell::new(0)),
            icon: Rc::new(Cell::new(0)),
            switch_on: Rc::new(Cell::new(false)),
            switch_toggles: Rc::new(Cell::new(0)),
            dropdown_selected: Rc::new(Cell::new(Some(0))),
            disabled_calls: Rc::new(Cell::new(0)),
        }
    }
}

struct KindsToolbarView {
    host_focus: FocusHandle,
    counters: KindCounters,
}

impl KindsToolbarView {
    fn new(cx: &mut gpui::Context<Self>, counters: KindCounters) -> Self {
        Self {
            host_focus: cx.focus_handle(),
            counters,
        }
    }
}

impl gpui::Render for KindsToolbarView {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let btn = self.counters.button.clone();
        let icon = self.counters.icon.clone();
        let sw_on = self.counters.switch_on.clone();
        let sw_toggles = self.counters.switch_toggles.clone();
        let dd_selected = self.counters.dropdown_selected.clone();
        let d_btn = self.counters.disabled_calls.clone();
        let d_icon = self.counters.disabled_calls.clone();
        let d_sw = self.counters.disabled_calls.clone();
        let d_dd = self.counters.disabled_calls.clone();
        let view_sw = cx.weak_entity();
        let view_dd = cx.weak_entity();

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
                    Toolbar::new("kinds-toolbar")
                        .aria_label("Kinds")
                        .child(div().debug_selector(|| "TB-BTN".into()).child(
                            Button::new("tb-btn", "Save").on_click(move |_, _| {
                                btn.set(btn.get() + 1);
                            }),
                        ))
                        .child(
                            Button::new("tb-btn-disabled", "Disabled")
                                .disabled(true)
                                .on_click(move |_, _| {
                                    d_btn.set(d_btn.get() + 1);
                                }),
                        )
                        .child(
                            div().debug_selector(|| "TB-ICON".into()).child(
                                IconButton::new("tb-icon", IconName::Plus)
                                    .aria_label("Add")
                                    .on_click(move |_, _| {
                                        icon.set(icon.get() + 1);
                                    }),
                            ),
                        )
                        .child(
                            IconButton::new("tb-icon-disabled", IconName::Close)
                                .aria_label("Disabled icon")
                                .disabled(true)
                                .on_click(move |_, _| {
                                    d_icon.set(d_icon.get() + 1);
                                }),
                        )
                        .child(
                            div().debug_selector(|| "TB-SWITCH".into()).child(
                                Switch::new("tb-switch", "Wrap", self.counters.switch_on.get())
                                    .on_toggle(move |on, _, cx| {
                                        sw_on.set(on);
                                        sw_toggles.set(sw_toggles.get() + 1);
                                        let _ = view_sw.update(cx, |_, cx| cx.notify());
                                    }),
                            ),
                        )
                        .child(
                            Switch::new("tb-switch-disabled", "Disabled switch", false)
                                .disabled(true)
                                .on_toggle(move |_, _, _| {
                                    d_sw.set(d_sw.get() + 1);
                                }),
                        )
                        .child(
                            div().debug_selector(|| "TB-DROPDOWN".into()).child(
                                Dropdown::new(
                                    "tb-dropdown",
                                    "Format",
                                    vec!["Plain".into(), "Rich".into()],
                                    self.counters.dropdown_selected.get(),
                                )
                                .on_select(move |index, _, cx| {
                                    dd_selected.set(Some(index));
                                    let _ = view_dd.update(cx, |_, cx| cx.notify());
                                }),
                            ),
                        )
                        .child(
                            Dropdown::new("tb-dropdown-disabled", "Empty", Vec::new(), None)
                                .on_select(move |_, _, _| {
                                    d_dd.set(d_dd.get() + 1);
                                }),
                        ),
                ),
            )
            .child(
                tab_region(2, div().debug_selector(|| "WRAP-after".into()))
                    .child(Button::new("btn-after", "After").on_click(|_, _| {})),
            )
    }
}

#[gpui::test]
fn toolbar_members_of_each_kind_work_and_disabled_members_are_skipped(cx: &mut TestAppContext) {
    init_host(cx);
    let counters = KindCounters::default();
    let view_counters = counters.clone();
    let window = cx.open_window(size(px(720.), px(400.)), move |_, cx| {
        KindsToolbarView::new(cx, view_counters)
    });
    let host_focus = window
        .read_with(cx, |view, _| view.host_focus.clone())
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);

    // Tab walks Before -> Button -> IconButton -> Switch -> Dropdown -> After in drawing order,
    // skipping every disabled control.
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(ring_visible_on(&mut visual, "WRAP-before"));
    let before_handle = focused_handle(&mut visual).expect("Before focused");

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(
        ring_visible_on(&mut visual, "TB-BTN"),
        "Tab must land on Button first"
    );
    let btn_handle = focused_handle(&mut visual).expect("Button focused");
    assert_ne!(btn_handle, before_handle);
    press_key(&mut visual, "space");
    step_frames(&mut visual, 1);
    assert_eq!(counters.button.get(), 1);

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(
        ring_visible_on(&mut visual, "TB-ICON"),
        "Tab must visit IconButton next, skipping disabled Button"
    );
    let icon_handle = focused_handle(&mut visual).expect("IconButton focused");
    assert_ne!(icon_handle, btn_handle);
    press_key(&mut visual, "space");
    step_frames(&mut visual, 1);
    assert_eq!(counters.icon.get(), 1);

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(
        ring_visible_on(&mut visual, "TB-SWITCH"),
        "Tab must visit Switch next, skipping disabled IconButton"
    );
    let switch_handle = focused_handle(&mut visual).expect("Switch focused");
    assert_ne!(switch_handle, icon_handle);
    press_key(&mut visual, "space");
    step_frames(&mut visual, 1);
    assert_eq!(counters.switch_toggles.get(), 1);
    assert!(counters.switch_on.get());

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(
        ring_visible_on(&mut visual, "TB-DROPDOWN"),
        "Tab must visit Dropdown trigger next, skipping disabled Switch"
    );
    let dropdown_handle = focused_handle(&mut visual).expect("Dropdown focused");
    assert_ne!(dropdown_handle, switch_handle);

    // Space opens Dropdown menu; Down + Enter selects "Rich" and returns focus to trigger.
    press_key(&mut visual, "space");
    step_frames(&mut visual, 3);
    visual.simulate_keystrokes("down");
    step_frames(&mut visual, 1);
    press_key(&mut visual, "enter");
    step_frames(&mut visual, 2);
    assert_eq!(counters.dropdown_selected.get(), Some(1));
    assert_focused(
        &mut visual,
        &dropdown_handle,
        "Dropdown trigger after selection",
    );

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(
        ring_visible_on(&mut visual, "WRAP-after"),
        "Tab after last enabled member must skip trailing disabled Dropdown and land on After"
    );
    let after_handle = focused_handle(&mut visual).expect("After focused");

    let all_handles = [
        &before_handle,
        &btn_handle,
        &icon_handle,
        &switch_handle,
        &dropdown_handle,
        &after_handle,
    ];

    // Shift+Tab walks back in reverse drawing order through every enabled member.
    for (step, expected) in [
        &dropdown_handle,
        &switch_handle,
        &icon_handle,
        &btn_handle,
        &before_handle,
    ]
    .into_iter()
    .enumerate()
    {
        visual.simulate_keystrokes("shift-tab");
        step_frames(&mut visual, 1);
        assert_focus_in(&mut visual, &all_handles, "Shift+Tab step");
        assert_focused(
            &mut visual,
            expected,
            &format!("Shift+Tab step {step} must visit enabled members in reverse order"),
        );
    }

    // Enter toolbar on Button and verify Left/Right skip disabled members and clamp at ends.
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &btn_handle, "Tab into Button");

    visual.simulate_keystrokes("left");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &btn_handle, "Left at first member must stop");

    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    assert_focused(
        &mut visual,
        &icon_handle,
        "Right must skip disabled Button and reach IconButton",
    );

    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    assert_focused(
        &mut visual,
        &switch_handle,
        "Right must skip disabled IconButton and reach Switch",
    );

    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    assert_focused(
        &mut visual,
        &dropdown_handle,
        "Right must skip disabled Switch and reach Dropdown trigger",
    );

    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    assert_focused(
        &mut visual,
        &dropdown_handle,
        "Right at last enabled member must skip trailing disabled Dropdown and stop",
    );

    visual.simulate_keystrokes("left");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &switch_handle, "Left back to Switch");
    visual.simulate_keystrokes("left");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &icon_handle, "Left back to IconButton");
    visual.simulate_keystrokes("left");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &btn_handle, "Left back to Button");

    assert_eq!(
        counters.disabled_calls.get(),
        0,
        "disabled members must never be activated"
    );
}

// ---------------------------------------------------------------------------
// 3. Descendant view and `.cached(..)` view members on first frame and on
//    later frames where the cache is reused (both Tab and arrows).
// ---------------------------------------------------------------------------

struct DescendantButtonView {
    clicks: Rc<Cell<usize>>,
}

impl gpui::Render for DescendantButtonView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let clicks = self.clicks.clone();
        div().debug_selector(|| "TB-DESC".into()).child(
            IconButton::new("tb-descendant", IconName::Plus)
                .aria_label("Descendant")
                .on_click(move |_, _| clicks.set(clicks.get() + 1)),
        )
    }
}

struct CachedButtonView {
    clicks: Rc<Cell<usize>>,
    renders: Rc<Cell<usize>>,
}

impl gpui::Render for CachedButtonView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        self.renders.set(self.renders.get() + 1);
        let clicks = self.clicks.clone();
        div().debug_selector(|| "TB-CACHED".into()).child(
            Button::new("tb-cached", "Cached").on_click(move |_, _| {
                clicks.set(clicks.get() + 1);
            }),
        )
    }
}

struct ViewMembersToolbarHost {
    host_focus: FocusHandle,
    tick: usize,
    host_renders: Rc<Cell<usize>>,
    start_clicks: Rc<Cell<usize>>,
    end_clicks: Rc<Cell<usize>>,
    descendant: Entity<DescendantButtonView>,
    cached: Entity<CachedButtonView>,
}

impl ViewMembersToolbarHost {
    fn new(
        cx: &mut gpui::Context<Self>,
        clicks: [Rc<Cell<usize>>; 4],
        host_renders: Rc<Cell<usize>>,
        cached_renders: Rc<Cell<usize>>,
    ) -> Self {
        let descendant = cx.new(|_| DescendantButtonView {
            clicks: clicks[1].clone(),
        });
        let cached = cx.new(|_| CachedButtonView {
            clicks: clicks[2].clone(),
            renders: cached_renders,
        });
        Self {
            host_focus: cx.focus_handle(),
            tick: 0,
            host_renders,
            start_clicks: clicks[0].clone(),
            end_clicks: clicks[3].clone(),
            descendant,
            cached,
        }
    }
}

impl gpui::Render for ViewMembersToolbarHost {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        self.host_renders.set(self.host_renders.get() + 1);
        let start = self.start_clicks.clone();
        let end = self.end_clicks.clone();
        let _tick = self.tick;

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
                    Toolbar::new("views-toolbar")
                        .aria_label("View members")
                        .child(Button::new("tb-start", "Start").on_click(move |_, _| {
                            start.set(start.get() + 1);
                        }))
                        .child(self.descendant.clone())
                        .child(
                            self.cached
                                .clone()
                                .cached(StyleRefinement::default().flex_none()),
                        )
                        .child(Button::new("tb-end", "End").on_click(move |_, _| {
                            end.set(end.get() + 1);
                        })),
                ),
            )
            .child(
                tab_region(2, div().debug_selector(|| "WRAP-after".into()))
                    .child(Button::new("btn-after", "After").on_click(|_, _| {})),
            )
    }
}

#[gpui::test]
fn toolbar_includes_descendant_and_cached_view_members_on_first_and_reused_frames(
    cx: &mut TestAppContext,
) {
    init_host(cx);
    let clicks = [
        Rc::new(Cell::new(0)),
        Rc::new(Cell::new(0)),
        Rc::new(Cell::new(0)),
        Rc::new(Cell::new(0)),
    ];
    let host_renders = Rc::new(Cell::new(0));
    let cached_renders = Rc::new(Cell::new(0));
    let view_clicks = clicks.clone();
    let view_host_renders = host_renders.clone();
    let view_cached_renders = cached_renders.clone();
    let window = cx.open_window(size(px(720.), px(400.)), move |_, cx| {
        ViewMembersToolbarHost::new(cx, view_clicks, view_host_renders, view_cached_renders)
    });
    let host_entity = window.entity(cx).unwrap();
    let host_focus = window
        .read_with(cx, |view, _| view.host_focus.clone())
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    // First frame (drawn when the window opens): both host and cached view render once.
    assert_eq!(host_renders.get(), 1);
    assert_eq!(
        cached_renders.get(),
        1,
        "cached child view must render on the first frame"
    );

    visual.update(|window, cx| window.focus(&host_focus, cx));

    // Walk all controls with Tab on the first frame: Before -> Start -> Descendant -> Cached -> End -> After.
    visual.simulate_keystrokes("tab");
    let before_handle = focused_handle(&mut visual).expect("Before focused on first frame");

    visual.simulate_keystrokes("tab");
    let start_handle = focused_handle(&mut visual).expect("Start focused on first frame");
    assert_ne!(start_handle, before_handle);
    press_key(&mut visual, "space");
    assert_eq!(clicks[0].get(), 1, "Start activated via Tab on first frame");

    visual.simulate_keystrokes("tab");
    let desc_handle = focused_handle(&mut visual).expect("Descendant focused on first frame");
    assert_ne!(desc_handle, start_handle);
    press_key(&mut visual, "space");
    assert_eq!(
        clicks[1].get(),
        1,
        "descendant view's control must be reachable via Tab on first frame"
    );

    visual.simulate_keystrokes("tab");
    let cached_handle = focused_handle(&mut visual).expect("Cached focused on first frame");
    assert_ne!(cached_handle, desc_handle);
    press_key(&mut visual, "space");
    assert_eq!(
        clicks[2].get(),
        1,
        "cached view's control must be reachable via Tab on first frame"
    );

    visual.simulate_keystrokes("tab");
    let end_handle = focused_handle(&mut visual).expect("End focused on first frame");
    assert_ne!(end_handle, cached_handle);
    press_key(&mut visual, "space");
    assert_eq!(clicks[3].get(), 1, "End activated via Tab on first frame");

    // Arrow keys also walk across End -> Cached -> Descendant -> Start -> ... -> End on the first frame.
    visual.simulate_keystrokes("left");
    assert_focused(
        &mut visual,
        &cached_handle,
        "Left on first frame must reach cached view's control",
    );
    visual.simulate_keystrokes("left");
    assert_focused(
        &mut visual,
        &desc_handle,
        "Left on first frame must reach descendant view's control",
    );
    visual.simulate_keystrokes("left");
    assert_focused(
        &mut visual,
        &start_handle,
        "Left on first frame must reach Start",
    );
    visual.simulate_keystrokes("right");
    assert_focused(
        &mut visual,
        &desc_handle,
        "Right on first frame must reach descendant view's control",
    );
    visual.simulate_keystrokes("right");
    assert_focused(
        &mut visual,
        &cached_handle,
        "Right on first frame must reach cached view's control",
    );
    visual.simulate_keystrokes("right");
    assert_focused(
        &mut visual,
        &end_handle,
        "Right on first frame must reach End",
    );

    visual.simulate_keystrokes("tab");
    let after_handle = focused_handle(&mut visual).expect("After focused on first frame");
    assert_ne!(after_handle, end_handle);

    let known = [
        &before_handle,
        &start_handle,
        &desc_handle,
        &cached_handle,
        &end_handle,
        &after_handle,
    ];

    // GPUI refreshes cached views after Window::focus. Settle that refresh,
    // then replay the cached view (without re-rendering it) before each key in the replay pass.
    let key_on_replayed_frame = |visual: &mut VisualTestContext, key| {
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let host_renders_before = host_renders.get();
        let cached_renders_before = cached_renders.get();
        visual.update(|_, cx| {
            host_entity.update(cx, |view, cx| {
                view.tick += 1;
                cx.notify();
            });
        });
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(
                host_renders.get() > host_renders_before,
                "host view must re-render before {key}"
            );
            assert_eq!(
                cached_renders.get(),
                cached_renders_before,
                "host-only redraw must reuse the cached view before {key}"
            );
            let keystroke = Keystroke::parse_with_os(key, cx.platform_info().os).unwrap();
            window.dispatch_keystroke(keystroke, cx);
            assert_eq!(
                cached_renders.get(),
                cached_renders_before,
                "{key} must dispatch against the replayed frame"
            );
        });
    };

    // Shift+Tab across replayed frames walks After -> End -> Cached -> Descendant -> Start -> Before.
    for (label, expected) in [
        ("End", &end_handle),
        ("Cached", &cached_handle),
        ("Descendant", &desc_handle),
        ("Start", &start_handle),
        ("Before", &before_handle),
    ] {
        key_on_replayed_frame(&mut visual, "shift-tab");
        assert_focus_in(&mut visual, &known, "Shift+Tab on replayed frame");
        assert_focused(
            &mut visual,
            expected,
            &format!("Shift+Tab on a reused-cache frame must reach {label}"),
        );
    }

    // Tab across replayed frames walks Before -> Start -> Descendant -> Cached -> End.
    for (label, expected) in [
        ("Start", &start_handle),
        ("Descendant", &desc_handle),
        ("Cached", &cached_handle),
        ("End", &end_handle),
    ] {
        key_on_replayed_frame(&mut visual, "tab");
        assert_focus_in(&mut visual, &known, "Tab on replayed frame");
        assert_focused(
            &mut visual,
            expected,
            &format!("Tab on a reused-cache frame must reach {label}"),
        );
    }

    // Arrow navigation across replayed frames reaches Cached and Descendant and activates Cached.
    key_on_replayed_frame(&mut visual, "left");
    assert_focus_in(&mut visual, &known, "Left to Cached on replayed frame");
    assert_focused(
        &mut visual,
        &cached_handle,
        "Left on a reused-cache frame must reach the cached view's control",
    );
    press_key(&mut visual, "space");
    assert_eq!(
        clicks[2].get(),
        2,
        "cached view's control must activate on a reused-cache frame"
    );

    key_on_replayed_frame(&mut visual, "left");
    assert_focus_in(&mut visual, &known, "Left to Descendant on replayed frame");
    assert_focused(
        &mut visual,
        &desc_handle,
        "Left on a reused-cache frame must continue past cached view to descendant view",
    );

    key_on_replayed_frame(&mut visual, "left");
    assert_focused(
        &mut visual,
        &start_handle,
        "Left on a reused-cache frame must reach Start",
    );

    key_on_replayed_frame(&mut visual, "right");
    assert_focused(
        &mut visual,
        &desc_handle,
        "Right on a reused-cache frame must reach Descendant",
    );

    key_on_replayed_frame(&mut visual, "right");
    assert_focused(
        &mut visual,
        &cached_handle,
        "Right on a reused-cache frame must enter cached view from descendant view",
    );
    press_key(&mut visual, "space");
    assert_eq!(clicks[2].get(), 3);
}

// ---------------------------------------------------------------------------
// 4. Tab/Shift+Tab visit every member in drawing order (no remembered stop),
//    and arrows move between members and stop at both ends.
// ---------------------------------------------------------------------------

struct BasicToolbarView {
    host_focus: FocusHandle,
}

impl BasicToolbarView {
    fn new(cx: &mut gpui::Context<Self>) -> Self {
        Self {
            host_focus: cx.focus_handle(),
        }
    }
}

impl gpui::Render for BasicToolbarView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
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
                    Toolbar::new("basic-toolbar")
                        .aria_label("Basic")
                        .child(
                            div()
                                .debug_selector(|| "TB-0".into())
                                .child(Button::new("tb-0", "One").on_click(|_, _| {})),
                        )
                        .child(
                            div()
                                .debug_selector(|| "TB-1".into())
                                .child(Button::new("tb-1", "Two").on_click(|_, _| {})),
                        )
                        .child(
                            div()
                                .debug_selector(|| "TB-2".into())
                                .child(Button::new("tb-2", "Three").on_click(|_, _| {})),
                        ),
                ),
            )
            .child(
                tab_region(2, div().debug_selector(|| "WRAP-after".into()))
                    .child(Button::new("btn-after", "After").on_click(|_, _| {})),
            )
    }
}

#[gpui::test]
fn toolbar_tab_visits_members_in_order_and_arrows_stop_at_both_ends(cx: &mut TestAppContext) {
    init_host(cx);
    let window = cx.open_window(size(px(640.), px(320.)), |_, cx| BasicToolbarView::new(cx));
    let host_focus = window
        .read_with(cx, |view, _| view.host_focus.clone())
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);

    // Tab walks Before -> TB-0 -> TB-1 -> TB-2 -> After -> wraps to Before.
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(ring_visible_on(&mut visual, "WRAP-before"));
    let before = focused_handle(&mut visual).expect("before focused");

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(ring_visible_on(&mut visual, "TB-0"));
    let tb0 = focused_handle(&mut visual).expect("tb-0 focused");

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(ring_visible_on(&mut visual, "TB-1"));
    let tb1 = focused_handle(&mut visual).expect("tb-1 focused");
    assert_ne!(tb1, tb0);

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(ring_visible_on(&mut visual, "TB-2"));
    let tb2 = focused_handle(&mut visual).expect("tb-2 focused");
    assert_ne!(tb2, tb1);

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(ring_visible_on(&mut visual, "WRAP-after"));
    let after = focused_handle(&mut visual).expect("after focused");

    let known = [&before, &tb0, &tb1, &tb2, &after];

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_focus_in(&mut visual, &known, "Tab wrap to Before");
    assert_focused(&mut visual, &before, "Tab past After wraps to Before");

    // Shift+Tab walks Before -> After -> TB-2 -> TB-1 -> TB-0 -> Before.
    for (label, expected) in [
        ("After", &after),
        ("TB-2", &tb2),
        ("TB-1", &tb1),
        ("TB-0", &tb0),
        ("Before", &before),
    ] {
        visual.simulate_keystrokes("shift-tab");
        step_frames(&mut visual, 1);
        assert_focus_in(&mut visual, &known, "Shift+Tab step");
        assert_focused(
            &mut visual,
            expected,
            &format!("Shift+Tab must visit {label}"),
        );
    }

    // Enter toolbar on TB-0: Left stops at TB-0; Right walks TB-0 -> TB-1 -> TB-2 and stops at TB-2.
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &tb0, "Tab from Before enters TB-0");

    visual.simulate_keystrokes("left");
    step_frames(&mut visual, 1);
    assert_focused(
        &mut visual,
        &tb0,
        "Left at first Toolbar member must stop at start",
    );

    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &tb1, "Right moves TB-0 -> TB-1");

    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &tb2, "Right moves TB-1 -> TB-2");

    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    assert_focused(
        &mut visual,
        &tb2,
        "Right at last Toolbar member must stop at end",
    );

    // Move back to TB-1 with Left; Tab continues to TB-2 -> After (no "leave on one Tab").
    visual.simulate_keystrokes("left");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &tb1, "Left moves TB-2 -> TB-1");

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &tb2, "Tab from TB-1 moves to TB-2");

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &after, "Tab from TB-2 moves to After");

    // Re-entering from After via Shift+Tab lands on TB-2, and from Before via Tab lands on TB-0.
    visual.simulate_keystrokes("shift-tab");
    step_frames(&mut visual, 1);
    assert_focused(
        &mut visual,
        &tb2,
        "Shift+Tab from After must enter last member (TB-2)",
    );

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &after, "Tab to After");
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &before, "Tab wraps to Before");
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_focused(
        &mut visual,
        &tb0,
        "Tab from Before must enter first member (TB-0)",
    );
}

// ---------------------------------------------------------------------------
// 5. Plain sibling buttons before and after the toolbar in the same parent:
//    Tab visits sibling, each toolbar member in order, sibling; Shift+Tab reverses.
// ---------------------------------------------------------------------------

struct PlainSiblingsToolbarView {
    host_focus: FocusHandle,
}

impl PlainSiblingsToolbarView {
    fn new(cx: &mut gpui::Context<Self>) -> Self {
        Self {
            host_focus: cx.focus_handle(),
        }
    }
}

impl gpui::Render for PlainSiblingsToolbarView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        // Plain siblings in the exact same parent: no tab_group/tab_index wrappers.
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
                div()
                    .debug_selector(|| "SIB-BEFORE".into())
                    .child(Button::new("sib-before", "Before").on_click(|_, _| {})),
            )
            .child(
                Toolbar::new("plain-siblings-toolbar")
                    .aria_label("Actions")
                    .child(
                        div()
                            .debug_selector(|| "TB-0".into())
                            .child(Button::new("tb-0", "One").on_click(|_, _| {})),
                    )
                    .child(
                        div()
                            .debug_selector(|| "TB-1".into())
                            .child(Button::new("tb-1", "Two").on_click(|_, _| {})),
                    ),
            )
            .child(
                div()
                    .debug_selector(|| "SIB-AFTER".into())
                    .child(Button::new("sib-after", "After").on_click(|_, _| {})),
            )
    }
}

#[gpui::test]
fn toolbar_sits_between_plain_sibling_buttons_in_tab_and_shift_tab_order(cx: &mut TestAppContext) {
    init_host(cx);
    let window = cx.open_window(size(px(640.), px(320.)), |_, cx| {
        PlainSiblingsToolbarView::new(cx)
    });
    let host_focus = window
        .read_with(cx, |view, _| view.host_focus.clone())
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);

    // Forward Tab order: sibling before -> TB-0 -> TB-1 -> sibling after -> wrap to sibling before.
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(
        ring_visible_on(&mut visual, "SIB-BEFORE"),
        "first Tab must land on sibling before toolbar"
    );
    let before = focused_handle(&mut visual).expect("before focused");

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(
        ring_visible_on(&mut visual, "TB-0"),
        "second Tab must land on first Toolbar member between plain siblings"
    );
    let tb0 = focused_handle(&mut visual).expect("tb-0 focused");

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(
        ring_visible_on(&mut visual, "TB-1"),
        "third Tab must land on second Toolbar member"
    );
    let tb1 = focused_handle(&mut visual).expect("tb-1 focused");
    assert_ne!(tb1, tb0);

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(
        ring_visible_on(&mut visual, "SIB-AFTER"),
        "fourth Tab must leave Toolbar to sibling after"
    );
    let after = focused_handle(&mut visual).expect("after focused");

    let known = [&before, &tb0, &tb1, &after];

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_focus_in(&mut visual, &known, "Tab wrap");
    assert_focused(
        &mut visual,
        &before,
        "Tab past sibling after wraps to before",
    );

    // Reverse Shift+Tab order: before -> after -> TB-1 -> TB-0 -> before.
    for (label, expected) in [
        ("sibling after", &after),
        ("TB-1", &tb1),
        ("TB-0", &tb0),
        ("sibling before", &before),
    ] {
        visual.simulate_keystrokes("shift-tab");
        step_frames(&mut visual, 1);
        assert_focus_in(&mut visual, &known, "Shift+Tab between plain siblings");
        assert_focused(
            &mut visual,
            expected,
            &format!("Shift+Tab must reach {label}"),
        );
    }

    // Arrows move between TB-0 and TB-1 without touching plain siblings.
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &tb0, "Tab to TB-0");

    visual.simulate_keystrokes("left");
    step_frames(&mut visual, 1);
    assert_focused(
        &mut visual,
        &tb0,
        "Left at TB-0 does not cross into sibling before",
    );

    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &tb1, "Right moves TB-0 -> TB-1");

    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    assert_focused(
        &mut visual,
        &tb1,
        "Right at TB-1 does not cross into sibling after",
    );
}

// ---------------------------------------------------------------------------
// 6. Removing or disabling members, down to none:
//    Tab goes cleanly to the next sibling with no stuck focus and never
//    lands on a toolbar container.
// ---------------------------------------------------------------------------

struct DynamicToolbarView {
    host_focus: FocusHandle,
    present: [bool; 3],
    disabled: [bool; 3],
    clicks: [Rc<Cell<usize>>; 3],
}

impl DynamicToolbarView {
    fn new(cx: &mut gpui::Context<Self>, clicks: [Rc<Cell<usize>>; 3]) -> Self {
        Self {
            host_focus: cx.focus_handle(),
            present: [true, true, true],
            disabled: [false, false, false],
            clicks,
        }
    }
}

impl gpui::Render for DynamicToolbarView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let mut toolbar = Toolbar::new("dynamic-toolbar").aria_label("Dynamic");
        for (index, (id, label, selector)) in [
            ("dyn-0", "Alpha", "DYN-0"),
            ("dyn-1", "Beta", "DYN-1"),
            ("dyn-2", "Gamma", "DYN-2"),
        ]
        .into_iter()
        .enumerate()
        {
            if !self.present[index] {
                continue;
            }
            let clicks = self.clicks[index].clone();
            toolbar = toolbar.child(
                div().debug_selector(move || selector.into()).child(
                    Button::new(id, label)
                        .disabled(self.disabled[index])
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
            .child(tab_region(1, div().w_full()).child(toolbar))
            .child(
                tab_region(2, div().debug_selector(|| "WRAP-after".into()))
                    .child(Button::new("btn-after", "After").on_click(|_, _| {})),
            )
    }
}

struct DynamicSetup {
    view: Entity<DynamicToolbarView>,
    visual: VisualTestContext,
    before: FocusHandle,
    after: FocusHandle,
    members: [FocusHandle; 3],
    clicks: [Rc<Cell<usize>>; 3],
}

/// Opens DynamicToolbarView, records Before, all 3 members, and After, and parks focus on Before.
fn setup_dynamic_toolbar(cx: &mut TestAppContext) -> DynamicSetup {
    init_host(cx);
    let clicks = [
        Rc::new(Cell::new(0)),
        Rc::new(Cell::new(0)),
        Rc::new(Cell::new(0)),
    ];
    let view_clicks = clicks.clone();
    let window = cx.open_window(size(px(640.), px(320.)), move |_, cx| {
        DynamicToolbarView::new(cx, view_clicks)
    });
    let view = window.entity(cx).unwrap();
    let host_focus = window
        .read_with(cx, |view, _| view.host_focus.clone())
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    let before = focused_handle(&mut visual).expect("before focused");

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    let m0 = focused_handle(&mut visual).expect("dyn-0 focused");

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    let m1 = focused_handle(&mut visual).expect("dyn-1 focused");

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    let m2 = focused_handle(&mut visual).expect("dyn-2 focused");

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    let after = focused_handle(&mut visual).expect("after focused");
    assert!(ring_visible_on(&mut visual, "WRAP-after"));

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &before, "wrap back to Before");

    DynamicSetup {
        view,
        visual,
        before,
        after,
        members: [m0, m1, m2],
        clicks,
    }
}

#[gpui::test]
fn toolbar_removing_members_down_to_none_leaves_tab_going_to_next_sibling(cx: &mut TestAppContext) {
    let mut s = setup_dynamic_toolbar(cx);

    // 1. Remove middle member and draw strictly one frame: Tab visits m0 -> m2 -> After.
    s.visual.update(|window, cx| {
        s.view.update(cx, |view, cx| {
            view.present[1] = false;
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });

    s.visual.simulate_keystrokes("tab");
    assert_focused(&mut s.visual, &s.members[0], "Tab enters m0");

    // Arrows skip removed member directly to m2 and back to m0.
    s.visual.simulate_keystrokes("right");
    assert_focused(&mut s.visual, &s.members[2], "Right moves m0 -> m2");
    s.visual.simulate_keystrokes("left");
    assert_focused(&mut s.visual, &s.members[0], "Left moves m2 -> m0");

    s.visual.simulate_keystrokes("tab");
    assert_focused(&mut s.visual, &s.members[2], "Tab moves m0 -> m2");
    press_key(&mut s.visual, "space");
    assert_eq!(s.clicks[2].get(), 1);

    s.visual.simulate_keystrokes("tab");
    assert_focused(&mut s.visual, &s.after, "Tab moves m2 -> After");

    // Shift+Tab reverses After -> m2 -> m0 -> Before.
    s.visual.simulate_keystrokes("shift-tab");
    assert_focused(&mut s.visual, &s.members[2], "Shift+Tab After -> m2");
    s.visual.simulate_keystrokes("shift-tab");
    assert_focused(&mut s.visual, &s.members[0], "Shift+Tab m2 -> m0");
    s.visual.simulate_keystrokes("shift-tab");
    assert_focused(&mut s.visual, &s.before, "Shift+Tab m0 -> Before");

    // 2. Remove all remaining members (down to none) and draw one frame:
    //    Tab goes straight Before -> After, Shift+Tab goes straight After -> Before.
    s.visual.update(|window, cx| {
        s.view.update(cx, |view, cx| {
            view.present = [false, false, false];
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });

    s.visual.simulate_keystrokes("tab");
    assert_focused(
        &mut s.visual,
        &s.after,
        "Tab past an empty toolbar must go straight to the next sibling",
    );

    s.visual.simulate_keystrokes("shift-tab");
    assert_focused(
        &mut s.visual,
        &s.before,
        "Shift+Tab past an empty toolbar must go straight to the previous sibling",
    );

    s.visual.simulate_keystrokes("tab");
    assert_focused(
        &mut s.visual,
        &s.after,
        "second Tab pass past an empty toolbar still lands on After with no stuck focus",
    );
    assert_eq!(s.clicks[1].get(), 0);
}

#[gpui::test]
fn toolbar_disabling_members_down_to_none_leaves_tab_going_to_next_sibling(
    cx: &mut TestAppContext,
) {
    let mut s = setup_dynamic_toolbar(cx);

    // 1. Disable middle member and draw strictly one frame: Tab visits m0 -> m2 -> After.
    s.visual.update(|window, cx| {
        s.view.update(cx, |view, cx| {
            view.disabled[1] = true;
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });

    s.visual.simulate_keystrokes("tab");
    assert_focused(&mut s.visual, &s.members[0], "Tab enters m0");

    // Arrows skip disabled m1.
    s.visual.simulate_keystrokes("right");
    assert_focused(
        &mut s.visual,
        &s.members[2],
        "Right must skip newly disabled m1 and reach m2",
    );
    s.visual.simulate_keystrokes("left");
    assert_focused(
        &mut s.visual,
        &s.members[0],
        "Left must skip newly disabled m1 and reach m0",
    );

    s.visual.simulate_keystrokes("tab");
    assert_focused(
        &mut s.visual,
        &s.members[2],
        "Tab must skip newly disabled m1 and reach m2",
    );
    press_key(&mut s.visual, "space");
    assert_eq!(s.clicks[2].get(), 1);

    // 2. Disable all remaining members while m2 is focused:
    //    Tab leaves cleanly to After, and then Before <-> After with no stuck focus.
    s.visual.update(|window, cx| {
        s.view.update(cx, |view, cx| {
            view.disabled = [true, true, true];
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });

    s.visual.simulate_keystrokes("tab");
    assert_focused(
        &mut s.visual,
        &s.after,
        "Tab from a newly disabled member in an all-disabled toolbar must move to After",
    );

    s.visual.simulate_keystrokes("shift-tab");
    assert_focused(
        &mut s.visual,
        &s.before,
        "Shift+Tab past an all-disabled toolbar must go straight to Before",
    );

    s.visual.simulate_keystrokes("tab");
    assert_focused(
        &mut s.visual,
        &s.after,
        "Tab past an all-disabled toolbar must go straight to After with no stuck focus",
    );
    assert_eq!(s.clicks[1].get(), 0);
}

// ---------------------------------------------------------------------------
// 7. TextInput inside Toolbar (Button, TextInput, Button):
//    Tab/Shift+Tab visit all three controls in drawing order, arrows inside
//    TextInput edit text, and Left/Right on buttons move between buttons.
// ---------------------------------------------------------------------------

struct ToolbarWithInputView {
    host_focus: FocusHandle,
    input: Entity<TextInput>,
    left_clicks: Rc<Cell<usize>>,
    right_clicks: Rc<Cell<usize>>,
}

impl ToolbarWithInputView {
    fn new(
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
        left_clicks: Rc<Cell<usize>>,
        right_clicks: Rc<Cell<usize>>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut input = TextInput::new(window, cx).label("Filter");
            input.set_text("abcd", cx);
            input
        });
        Self {
            host_focus: cx.focus_handle(),
            input,
            left_clicks,
            right_clicks,
        }
    }
}

impl gpui::Render for ToolbarWithInputView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let left = self.left_clicks.clone();
        let right = self.right_clicks.clone();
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
                Toolbar::new("input-toolbar")
                    .aria_label("Search")
                    .child(div().debug_selector(|| "TB-LEFT".into()).child(
                        Button::new("tb-left", "Left").on_click(move |_, _| {
                            left.set(left.get() + 1);
                        }),
                    ))
                    .child(div().w(px(160.)).child(self.input.clone()))
                    .child(div().debug_selector(|| "TB-RIGHT".into()).child(
                        Button::new("tb-right", "Right").on_click(move |_, _| {
                            right.set(right.get() + 1);
                        }),
                    )),
            )
    }
}

#[gpui::test]
fn toolbar_with_text_input_visits_all_controls_in_order_and_keeps_input_arrows(
    cx: &mut TestAppContext,
) {
    init_host(cx);
    let left_clicks = Rc::new(Cell::new(0));
    let right_clicks = Rc::new(Cell::new(0));
    let l = left_clicks.clone();
    let r = right_clicks.clone();
    let window = cx.open_window(size(px(640.), px(320.)), move |window, cx| {
        ToolbarWithInputView::new(window, cx, l, r)
    });
    let (host_focus, input) = window
        .read_with(cx, |view, _| (view.host_focus.clone(), view.input.clone()))
        .unwrap();
    let input_focus = cx.read(|cx| input.focus_handle(cx));
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);

    // Tab visits all three controls in drawing order: Left button -> TextInput -> Right button -> wrap.
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(
        ring_visible_on(&mut visual, "TB-LEFT"),
        "first Tab stop must be Left button"
    );
    let left_handle = focused_handle(&mut visual).expect("Left button focused");
    press_key(&mut visual, "space");
    step_frames(&mut visual, 1);
    assert_eq!(left_clicks.get(), 1, "Left button activated from keyboard");

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_focused(
        &mut visual,
        &input_focus,
        "second Tab stop must be TextInput in drawing order",
    );

    // Arrows, Home, and End inside TextInput move the caret and never leave TextInput.
    visual.simulate_keystrokes("end");
    visual.simulate_keystrokes("left");
    visual.simulate_keystrokes("left");
    visual.simulate_input("X");
    step_frames(&mut visual, 1);
    assert_eq!(
        input.read_with(&visual, |i, _| i.text().to_owned()),
        "abXcd"
    );
    assert_focused(&mut visual, &input_focus, "Left stays in TextInput");

    visual.simulate_keystrokes("right");
    visual.simulate_input("Y");
    step_frames(&mut visual, 1);
    assert_eq!(
        input.read_with(&visual, |i, _| i.text().to_owned()),
        "abXcYd"
    );
    assert_focused(&mut visual, &input_focus, "Right stays in TextInput");

    visual.simulate_keystrokes("home");
    visual.simulate_input("^");
    visual.simulate_keystrokes("end");
    visual.simulate_input("$");
    step_frames(&mut visual, 1);
    assert_eq!(
        input.read_with(&visual, |i, _| i.text().to_owned()),
        "^abXcYd$"
    );
    assert_focused(&mut visual, &input_focus, "Home/End stay in TextInput");

    // Tab leaves TextInput to Right button, then wraps to Left button.
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(
        ring_visible_on(&mut visual, "TB-RIGHT"),
        "third Tab stop must be Right button"
    );
    let right_handle = focused_handle(&mut visual).expect("Right button focused");
    assert_ne!(right_handle, left_handle);
    assert_ne!(right_handle, input_focus);
    press_key(&mut visual, "space");
    step_frames(&mut visual, 1);
    assert_eq!(
        right_clicks.get(),
        1,
        "Right button activated from keyboard"
    );

    let known = [&left_handle, &input_focus, &right_handle];

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_focus_in(&mut visual, &known, "Tab wrap");
    assert_focused(
        &mut visual,
        &left_handle,
        "Tab past Right button wraps to Left button",
    );

    // Shift+Tab walks in reverse drawing order: Left -> Right -> TextInput -> Left.
    visual.simulate_keystrokes("shift-tab");
    step_frames(&mut visual, 1);
    assert_focused(
        &mut visual,
        &right_handle,
        "Shift+Tab wraps to Right button",
    );
    visual.simulate_keystrokes("shift-tab");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &input_focus, "Shift+Tab visits TextInput");
    visual.simulate_keystrokes("shift-tab");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &left_handle, "Shift+Tab visits Left button");

    // Right moves directly from Left button to Right button without entering TextInput;
    // Left returns directly to Left button.
    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    assert_focused(
        &mut visual,
        &right_handle,
        "Right from Left button must move to Right button, skipping TextInput",
    );

    visual.simulate_keystrokes("right");
    step_frames(&mut visual, 1);
    assert_focused(&mut visual, &right_handle, "Right stops on Right button");

    visual.simulate_keystrokes("left");
    step_frames(&mut visual, 1);
    assert_focused(
        &mut visual,
        &left_handle,
        "Left must return directly to Left button without entering TextInput",
    );
}

// ---------------------------------------------------------------------------
// 8. Tab-prefixed chord shortcut (`tab a`) in a context around a toolbar
//    still fires when focus is on a toolbar member.
// ---------------------------------------------------------------------------

struct ChordToolbarView {
    host_focus: FocusHandle,
    chord_runs: Rc<Cell<usize>>,
}

impl ChordToolbarView {
    fn new(cx: &mut gpui::Context<Self>, chord_runs: Rc<Cell<usize>>) -> Self {
        Self {
            host_focus: cx.focus_handle(),
            chord_runs,
        }
    }
}

impl gpui::Render for ChordToolbarView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let chord_runs = self.chord_runs.clone();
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
                div()
                    .id("chord-scope")
                    .key_context("ChordScope")
                    .on_action(move |_: &TabChordAction, _, _| {
                        chord_runs.set(chord_runs.get() + 1);
                    })
                    .child(
                        Toolbar::new("chord-toolbar")
                            .aria_label("Chord")
                            .child(
                                div()
                                    .debug_selector(|| "CHORD-0".into())
                                    .child(Button::new("chord-0", "One").on_click(|_, _| {})),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "CHORD-1".into())
                                    .child(Button::new("chord-1", "Two").on_click(|_, _| {})),
                            ),
                    ),
            )
    }
}

#[gpui::test]
fn tab_prefixed_shortcut_fires_when_focus_is_on_toolbar_member(cx: &mut TestAppContext) {
    init_host(cx);
    cx.update(|cx| {
        cx.bind_keys([KeyBinding::new("tab a", TabChordAction, Some("ChordScope"))]);
    });

    let chord_runs = Rc::new(Cell::new(0));
    let runs_for_view = chord_runs.clone();
    let window = cx.open_window(size(px(640.), px(320.)), move |_, cx| {
        ChordToolbarView::new(cx, runs_for_view)
    });
    let host_focus = window
        .read_with(cx, |view, _| view.host_focus.clone())
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    // Focus the first toolbar member (CHORD-0).
    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert!(ring_visible_on(&mut visual, "CHORD-0"));
    let member_focus = focused_handle(&mut visual).expect("CHORD-0 focused");

    // Dispatch the `tab a` chord while focus is on the toolbar member.
    visual.simulate_keystrokes("tab");
    visual.simulate_keystrokes("a");
    step_frames(&mut visual, 1);

    assert_eq!(
        chord_runs.get(),
        1,
        "a Tab-prefixed binding (`tab a`) around a toolbar must fire when focus is on a toolbar member"
    );
    assert_focused(
        &mut visual,
        &member_focus,
        "focus must remain on the toolbar member after the `tab a` chord fires",
    );
}
