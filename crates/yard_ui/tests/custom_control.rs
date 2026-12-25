//! YARD#165 item 7: `yard_ui::CustomControl` integration tests.
//!
//! Kept outside `yard_ui` so only public items are visible: this models a
//! control written by an application that joins a `Toolbar` and a
//! `VirtualList` row.
//!
//! Contract (`docs/src/development/keyboard-navigation.md` and
//! `docs/src/development/list-row-controls.md`):
//! - `CustomControl::new(id, focus, label)`, `.disabled(bool)`,
//!   `.on_click(|window, cx|)`; implements `ParentElement`, `Styled`, and
//!   `IntoElement`.
//! - Inside a `Toolbar`: its own tab stop; `Left`/`Right` move to and from it
//!   as between `Button`s.
//! - Inside a `VirtualList` row: one of the row's controls (`Tab` enters it,
//!   `Escape` returns to the row, clicking it does not activate the row).
//! - Focus ring appears after keyboard input only, never after the mouse.
//! - `enter`, `space`, a click, and the accessibility `Click` each call
//!   `on_click` once. `Role::Button` with the label as its name.
//! - Disabled: no tab stop, no click, no key, no a11y action, `Disabled` on
//!   its node.
//! - `#[doc(hidden)] pub fn a11y_click(&self, window: &mut Window, cx: &mut App)`
//!   follows `Checkbox::a11y_click` because GPUI's `Window::handle_a11y_action`
//!   is `pub(crate)` and `TestPlatform` has no `action_receiver`.

#[path = "support/virtual_list.rs"]
mod list_base;
#[path = "support/virtual_list_interaction.rs"]
mod list_interaction;

use gpui::{
    AppContext, Bounds, ElementId, FocusHandle, Focusable, Hsla, InteractiveElement, IntoElement,
    KeyBinding, KeyUpEvent, Keystroke, Modifiers, MouseButton, ParentElement, Pixels, Quad, Render,
    Role, Styled, TestAppContext, VisualTestContext, Window,
    accesskit::{Action, Node, NodeId, TreeUpdate},
    div, point, px, size,
};
use list_base::{init_scale_settings, open as open_list_host};
use list_interaction::{click_selector, draw as draw_list, focus_list, is_list_focused};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use yard_ui::{
    Button, CustomControl, Label, Space, Toolbar, VirtualList, VirtualListEvent, VirtualListRow,
    debug_enable_production_a11y, debug_production_a11y_snapshot, h_flex, v_flex,
};

gpui::actions!(custom_control_test, [FocusNext, FocusPrevious]);

type Counter = Rc<Cell<usize>>;
type RecordedEvents = Rc<RefCell<Vec<VirtualListEvent>>>;

fn init_host(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        cx.bind_keys([
            KeyBinding::new("tab", FocusNext, Some("Host")),
            KeyBinding::new("shift-tab", FocusPrevious, Some("Host")),
        ]);
    });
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

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .expect("valid keystroke")
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    step_frames(visual, 1);
}

fn click_point(visual: &mut VisualTestContext, position: gpui::Point<Pixels>) {
    let modifiers = Modifiers::default();
    visual.simulate_mouse_move(position, None, modifiers);
    visual.simulate_mouse_down(position, MouseButton::Left, modifiers);
    visual.simulate_mouse_up(position, MouseButton::Left, modifiers);
    step_frames(visual, 1);
}

fn click_selector_in(visual: &mut VisualTestContext, selector: &'static str) {
    let center = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector:?}"))
        .center();
    click_point(visual, center);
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
        .unwrap_or_else(|| panic!("{context}: expected a control to hold focus"));
    assert!(
        allowed.iter().any(|handle| **handle == focused),
        "{context}: focus must never land on the toolbar container"
    );
    focused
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

fn tab_region(index: isize, region: gpui::Div) -> gpui::Div {
    region.tab_index(index).tab_stop(false).tab_group()
}

fn sample_control(
    id: &'static str,
    focus: FocusHandle,
    label: &'static str,
    disabled: bool,
    clicks: Counter,
) -> CustomControl {
    CustomControl::new(id, focus, label)
        .disabled(disabled)
        .on_click(move |_, _| clicks.set(clicks.get() + 1))
        .px_3()
        .py_1()
        .child(Label::new(label))
}

fn find_button<'a>(update: &'a TreeUpdate, label: &str) -> &'a Node {
    update
        .nodes
        .iter()
        .find_map(|(_, node)| {
            (node.role() == Role::Button && node.label() == Some(label)).then_some(node)
        })
        .unwrap_or_else(|| {
            let found: Vec<(Role, Option<&str>)> = update
                .nodes
                .iter()
                .map(|(_, node)| (node.role(), node.label()))
                .collect();
            panic!("missing Role::Button labeled {label:?} in {found:?}")
        })
}

fn tree_node(tree: &TreeUpdate, id: NodeId) -> &Node {
    &tree
        .nodes
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .unwrap_or_else(|| panic!("missing AccessKit node {id:?}"))
        .1
}

fn list_descendants(tree: &TreeUpdate, root: NodeId) -> Vec<(NodeId, &Node)> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = tree_node(tree, root)
        .children()
        .iter()
        .rev()
        .copied()
        .collect();
    while let Some(id) = stack.pop() {
        let current = tree_node(tree, id);
        out.push((id, current));
        for &child in current.children().iter().rev() {
            stack.push(child);
        }
    }
    out
}

fn snapshot(visual: &mut VisualTestContext) -> TreeUpdate {
    visual.update(|window, cx| debug_production_a11y_snapshot(window, cx))
}

fn enable_a11y(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.activate_window();
        debug_enable_production_a11y(window, cx);
    });
    step_frames(visual, 2);
}

// ---------------------------------------------------------------------------
// 1. Toolbar arrow keys
// ---------------------------------------------------------------------------

struct ArrowToolbarView {
    host_focus: FocusHandle,
    pin_focus: FocusHandle,
    star_focus: FocusHandle,
}

impl Render for ArrowToolbarView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let noop: Counter = Rc::new(Cell::new(0));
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
                tab_region(0, div().w_full()).child(
                    Toolbar::new("arrow-toolbar")
                        .aria_label("Actions")
                        .child(Button::new("tb-start", "Start").on_click(|_, _| {}))
                        .child(sample_control(
                            "tb-pin",
                            self.pin_focus.clone(),
                            "Pin",
                            false,
                            noop.clone(),
                        ))
                        .child(sample_control(
                            "tb-star",
                            self.star_focus.clone(),
                            "Star",
                            false,
                            noop,
                        ))
                        .child(Button::new("tb-end", "End").on_click(|_, _| {})),
                ),
            )
    }
}

#[gpui::test]
fn a_custom_control_joins_the_toolbars_arrow_keys(cx: &mut TestAppContext) {
    init_host(cx);
    let window = cx.open_window(size(px(640.), px(240.)), |_, cx| ArrowToolbarView {
        host_focus: cx.focus_handle(),
        pin_focus: cx.focus_handle(),
        star_focus: cx.focus_handle(),
    });
    let (host_focus, pin_focus, star_focus) = window
        .read_with(cx, |view, _| {
            (
                view.host_focus.clone(),
                view.pin_focus.clone(),
                view.star_focus.clone(),
            )
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host_focus, cx));
    step_frames(&mut visual, 1);

    // Tab enters the first button ("Start").
    press_key(&mut visual, "tab");
    let start_handle = focused_handle(&mut visual).expect("Start button focused");
    assert_ne!(start_handle, pin_focus);
    assert_ne!(start_handle, star_focus);

    // Right moves: Start -> Pin -> Star -> End, then stops at End.
    press_key(&mut visual, "right");
    assert_focused(&mut visual, &pin_focus, "Right from Start moves to Pin");

    press_key(&mut visual, "right");
    assert_focused(&mut visual, &star_focus, "Right from Pin moves to Star");

    press_key(&mut visual, "right");
    let end_handle = focused_handle(&mut visual).expect("End button focused");
    assert_ne!(end_handle, start_handle);
    assert_ne!(end_handle, pin_focus);
    assert_ne!(end_handle, star_focus);

    press_key(&mut visual, "right");
    assert_focused(&mut visual, &end_handle, "Right at End must stop");

    // Left moves back: End -> Star -> Pin -> Start, then stops at Start.
    press_key(&mut visual, "left");
    assert_focused(&mut visual, &star_focus, "Left from End moves to Star");

    press_key(&mut visual, "left");
    assert_focused(&mut visual, &pin_focus, "Left from Star moves to Pin");

    press_key(&mut visual, "left");
    assert_focused(&mut visual, &start_handle, "Left from Pin moves to Start");

    press_key(&mut visual, "left");
    assert_focused(&mut visual, &start_handle, "Left at Start must stop");
}

// ---------------------------------------------------------------------------
// 2. Toolbar tab stop
// ---------------------------------------------------------------------------

struct TabStopToolbarView {
    host_focus: FocusHandle,
    before_focus: FocusHandle,
    start_focus: FocusHandle,
    pin_focus: FocusHandle,
    end_focus: FocusHandle,
    after_focus: FocusHandle,
}

impl Render for TabStopToolbarView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let noop: Counter = Rc::new(Cell::new(0));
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
                tab_region(0, div()).child(
                    Button::new("before", "Before")
                        .with_focus_handle(self.before_focus.clone())
                        .on_click(|_, _| {}),
                ),
            )
            .child(
                tab_region(1, div().w_full()).child(
                    Toolbar::new("tab-stop-toolbar")
                        .aria_label("Tab stops")
                        .child(
                            Button::new("start", "Start")
                                .with_focus_handle(self.start_focus.clone())
                                .on_click(|_, _| {}),
                        )
                        .child(sample_control(
                            "pin",
                            self.pin_focus.clone(),
                            "Pin",
                            false,
                            noop,
                        ))
                        .child(
                            Button::new("end", "End")
                                .with_focus_handle(self.end_focus.clone())
                                .on_click(|_, _| {}),
                        ),
                ),
            )
            .child(
                tab_region(2, div()).child(
                    Button::new("after", "After")
                        .with_focus_handle(self.after_focus.clone())
                        .on_click(|_, _| {}),
                ),
            )
    }
}

#[gpui::test]
fn a_custom_control_is_a_tab_stop_in_a_toolbar(cx: &mut TestAppContext) {
    init_host(cx);
    let window = cx.open_window(size(px(640.), px(280.)), |_, cx| TabStopToolbarView {
        host_focus: cx.focus_handle(),
        before_focus: cx.focus_handle(),
        start_focus: cx.focus_handle(),
        pin_focus: cx.focus_handle(),
        end_focus: cx.focus_handle(),
        after_focus: cx.focus_handle(),
    });
    let (host, before, start, pin, end, after) = window
        .read_with(cx, |view, _| {
            (
                view.host_focus.clone(),
                view.before_focus.clone(),
                view.start_focus.clone(),
                view.pin_focus.clone(),
                view.end_focus.clone(),
                view.after_focus.clone(),
            )
        })
        .unwrap();
    let allowed = [&before, &start, &pin, &end, &after];
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    visual.update(|window, cx| window.focus(&host, cx));
    step_frames(&mut visual, 1);

    for (label, expected) in [
        ("Before", &before),
        ("Start", &start),
        ("Pin", &pin),
        ("End", &end),
        ("After", &after),
    ] {
        press_key(&mut visual, "tab");
        assert_focus_in(&mut visual, &allowed, "Tab forward");
        assert_focused(
            &mut visual,
            expected,
            &format!("Tab must visit {label} in drawing order"),
        );
    }

    for (label, expected) in [
        ("End", &end),
        ("Pin", &pin),
        ("Start", &start),
        ("Before", &before),
    ] {
        press_key(&mut visual, "shift-tab");
        assert_focus_in(&mut visual, &allowed, "Shift+Tab backward");
        assert_focused(
            &mut visual,
            expected,
            &format!("Shift+Tab must visit {label} in reverse order"),
        );
    }
}

// ---------------------------------------------------------------------------
// 3. VirtualList row registration
// ---------------------------------------------------------------------------

#[gpui::test]
fn a_custom_control_in_a_list_row_registers_with_the_row(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let events: RecordedEvents = Rc::new(RefCell::new(Vec::new()));
    let pin_clicks: Counter = Rc::new(Cell::new(0));

    let (_scale, before, after, pin_focus, approve_focus, list, _sub) = app.update(|cx| {
        let scale = init_scale_settings(cx);
        cx.bind_keys([
            KeyBinding::new("tab", FocusNext, Some("Host")),
            KeyBinding::new("shift-tab", FocusPrevious, Some("Host")),
        ]);
        let before = cx.focus_handle().tab_stop(true);
        let after = cx.focus_handle().tab_stop(true);
        let pin_focus = cx.focus_handle();
        let approve_focus = cx.focus_handle();
        let list = cx.new(|cx| {
            let pin_focus = pin_focus.clone();
            let approve_focus = approve_focus.clone();
            let pin_clicks = pin_clicks.clone();
            VirtualList::new(
                "custom-control-row-list",
                "Custom control list",
                2,
                |index, _| ElementId::Integer(index as u64),
                move |index, _, _, cx| {
                    let body = if index == 0 {
                        h_flex()
                            .w_full()
                            .p(Space::S6.rems(cx))
                            .child(Label::new("Plain row 0"))
                            .into_any_element()
                    } else {
                        h_flex()
                            .w_full()
                            .gap(Space::S8.rems(cx))
                            .p(Space::S6.rems(cx))
                            .child(Label::new("Row 1"))
                            .child(div().debug_selector(|| "ROW1-PIN".into()).child(
                                sample_control(
                                    "row1-pin",
                                    pin_focus.clone(),
                                    "Pin",
                                    false,
                                    pin_clicks.clone(),
                                ),
                            ))
                            .child(
                                Button::new("row1-approve", "Approve")
                                    .with_focus_handle(approve_focus.clone())
                                    .on_click(|_, _| {}),
                            )
                            .into_any_element()
                    };
                    VirtualListRow::new(body).aria_label(format!("Row {index}"))
                },
                cx,
            )
        });
        let recorded = events.clone();
        let sub = cx.subscribe(&list, move |_, event: &VirtualListEvent, _| {
            recorded.borrow_mut().push(*event);
        });
        (scale, before, after, pin_focus, approve_focus, list, sub)
    });

    let mut visual = open_list_host(&mut app, 700., 460., {
        let (list, before, after) = (list.clone(), before.clone(), after.clone());
        move |_, cx| {
            v_flex()
                .size_full()
                .gap(Space::S8.rems(cx))
                .p(Space::S8.rems(cx))
                .key_context("Host")
                .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
                .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
                .child(
                    Button::new("host-before", "Before")
                        .with_focus_handle(before.clone())
                        .on_click(|_, _| {}),
                )
                .child(
                    div()
                        .debug_selector(|| "LIST".into())
                        .w(px(640.))
                        .h(px(280.))
                        .child(list.clone()),
                )
                .child(
                    Button::new("host-after", "After")
                        .with_focus_handle(after.clone())
                        .on_click(|_, _| {}),
                )
                .into_any_element()
        }
    });
    draw_list(&mut visual);
    focus_list(&mut visual, &list);

    // Move to row 1 (which contains the CustomControl and Approve button).
    press_key(&mut visual, "down");
    assert_eq!(visual.read(|cx| list.read(cx).active_index()), Some(1));
    assert!(is_list_focused(&mut visual, &list));

    // Confirm the custom control is registered under Row 1 in the list's a11y tree.
    let tree = visual.update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
    let (list_id, _) = tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::List)
        .expect("List root node");
    let row_descendants = list_descendants(&tree, *list_id);
    assert!(
        row_descendants
            .iter()
            .any(|(_, node)| node.role() == Role::Button && node.label() == Some("Pin")),
        "CustomControl must be registered in the list row's accessibility tree"
    );

    // Tab enters the CustomControl inside row 1.
    press_key(&mut visual, "tab");
    assert!(!is_list_focused(&mut visual, &list));
    assert!(
        visual.update(|window, cx| list.read(cx).focus_handle(cx).contains_focused(window, cx)),
        "focus must sit inside the list row"
    );
    assert_focused(&mut visual, &pin_focus, "Tab enters CustomControl in row 1");

    // Escape returns focus to the list on row 1.
    press_key(&mut visual, "escape");
    assert!(
        is_list_focused(&mut visual, &list),
        "Escape from CustomControl must return focus to the list"
    );
    assert_eq!(visual.read(|cx| list.read(cx).active_index()), Some(1));

    // Tab walks CustomControl -> Approve -> After, and Shift+Tab returns to the list on row 1.
    press_key(&mut visual, "tab");
    assert_focused(&mut visual, &pin_focus, "Tab re-enters CustomControl");
    press_key(&mut visual, "tab");
    assert_focused(&mut visual, &approve_focus, "Tab moves to Approve");
    press_key(&mut visual, "tab");
    assert_focused(&mut visual, &after, "Tab leaves list to After");
    press_key(&mut visual, "shift-tab");
    assert!(is_list_focused(&mut visual, &list));
    assert_eq!(visual.read(|cx| list.read(cx).active_index()), Some(1));

    // Clicking the CustomControl invokes its on_click once and does NOT activate the row.
    click_selector(&mut visual, "ROW1-PIN");
    assert_eq!(pin_clicks.get(), 1, "click must invoke CustomControl once");
    let activated: Vec<usize> = events
        .borrow()
        .iter()
        .filter_map(|event| match *event {
            VirtualListEvent::Activated { index } => Some(index),
            _ => None,
        })
        .collect();
    assert!(
        activated.is_empty(),
        "clicking a CustomControl in a row must not activate the row: {activated:?}"
    );
}

// ---------------------------------------------------------------------------
// 4. Focus ring after keyboard input only
// ---------------------------------------------------------------------------

struct SingleControlView {
    host_focus: FocusHandle,
    before_focus: FocusHandle,
    control_focus: FocusHandle,
    after_focus: FocusHandle,
    disabled: bool,
    clicks: Counter,
}

impl Render for SingleControlView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        v_flex()
            .id("host")
            .key_context("Host")
            .track_focus(&self.host_focus)
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .size_full()
            .p_6()
            .gap_6()
            .items_start()
            .child(
                Button::new("before", "Before")
                    .with_focus_handle(self.before_focus.clone())
                    .on_click(|_, _| {}),
            )
            .child(div().debug_selector(|| "CC".into()).child(sample_control(
                "pin",
                self.control_focus.clone(),
                "Pin",
                self.disabled,
                self.clicks.clone(),
            )))
            .child(
                Button::new("after", "After")
                    .with_focus_handle(self.after_focus.clone())
                    .on_click(|_, _| {}),
            )
    }
}

fn open_single_control(
    cx: &mut TestAppContext,
    disabled: bool,
) -> (VisualTestContext, FocusHandle, FocusHandle, Counter) {
    init_host(cx);
    let clicks: Counter = Rc::new(Cell::new(0));
    let view_clicks = clicks.clone();
    let window = cx.open_window(size(px(480.), px(320.)), move |_, cx| SingleControlView {
        host_focus: cx.focus_handle(),
        before_focus: cx.focus_handle(),
        control_focus: cx.focus_handle(),
        after_focus: cx.focus_handle(),
        disabled,
        clicks: view_clicks,
    });
    let (before, control) = window
        .read_with(cx, |view, _| {
            (view.before_focus.clone(), view.control_focus.clone())
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    enable_a11y(&mut visual);
    (visual, before, control, clicks)
}

#[gpui::test]
fn the_custom_control_shows_its_focus_ring_after_keyboard_input_only(cx: &mut TestAppContext) {
    let (mut visual, before, control, clicks) = open_single_control(cx, false);

    let unfocused_size = visual.debug_bounds("CC").expect("CC bounds").size;
    assert!(
        !ring_visible_on(&mut visual, "CC"),
        "must not draw a focus ring before keyboard focus"
    );

    visual.update(|window, cx| window.focus(&before, cx));
    step_frames(&mut visual, 1);
    press_key(&mut visual, "tab");
    assert!(
        visual.update(|window, _| window.last_input_was_keyboard()),
        "Tab sets keyboard input modality"
    );
    assert_focused(&mut visual, &control, "Tab focuses CustomControl");
    assert!(
        ring_visible_on(&mut visual, "CC"),
        "CustomControl must show its focus ring after keyboard focus"
    );
    assert_eq!(
        visual.debug_bounds("CC").expect("CC bounds").size,
        unfocused_size,
        "focus ring must not shift layout"
    );

    // Clicking with the mouse clears keyboard modality and hides the focus ring.
    click_selector_in(&mut visual, "CC");
    assert_eq!(clicks.get(), 1);
    assert!(
        !visual.update(|window, _| window.last_input_was_keyboard()),
        "mouse click clears keyboard input modality"
    );
    assert!(
        !ring_visible_on(&mut visual, "CC"),
        "CustomControl must never show its focus ring after a mouse click"
    );

    // Neutral click also leaves no ring; tabbing back brings the ring back.
    click_point(&mut visual, point(px(440.), px(300.)));
    assert!(!ring_visible_on(&mut visual, "CC"));
    visual.update(|window, cx| window.focus(&before, cx));
    step_frames(&mut visual, 1);
    press_key(&mut visual, "tab");
    assert!(ring_visible_on(&mut visual, "CC"));
}

// ---------------------------------------------------------------------------
// 5. enter, space, click, and accessibility Click each call on_click once
// ---------------------------------------------------------------------------

#[gpui::test]
fn enter_space_click_and_accessibility_click_each_call_on_click_once(cx: &mut TestAppContext) {
    let (mut visual, before, control_focus, clicks) = open_single_control(cx, false);

    let snap = snapshot(&mut visual);
    let node = find_button(&snap, "Pin");
    assert!(
        node.supports_action(Action::Click),
        "enabled CustomControl with on_click must advertise Action::Click"
    );

    visual.update(|window, cx| window.focus(&before, cx));
    step_frames(&mut visual, 1);
    press_key(&mut visual, "tab");
    assert_focused(&mut visual, &control_focus, "Tab focuses CustomControl");

    press_key(&mut visual, "enter");
    assert_eq!(clicks.get(), 1, "Enter must call on_click once");

    press_key(&mut visual, "space");
    assert_eq!(clicks.get(), 2, "Space must call on_click once");

    click_selector_in(&mut visual, "CC");
    assert_eq!(clicks.get(), 3, "Mouse click must call on_click once");

    let control = sample_control("pin", control_focus, "Pin", false, clicks.clone());
    visual.update(|window, cx| control.a11y_click(window, cx));
    assert_eq!(
        clicks.get(),
        4,
        "Accessibility Click must call on_click once"
    );
}

// ---------------------------------------------------------------------------
// 6. Accessibility tree: Role::Button with label as name
// ---------------------------------------------------------------------------

#[gpui::test]
fn the_custom_control_is_a_named_button_in_the_accessibility_tree(cx: &mut TestAppContext) {
    let (mut visual, _, _, _) = open_single_control(cx, false);
    let snap = snapshot(&mut visual);
    let node = find_button(&snap, "Pin");

    assert_eq!(node.role(), Role::Button);
    assert_eq!(node.label(), Some("Pin"));
    assert!(!node.is_disabled());
    assert!(node.supports_action(Action::Focus));
    assert!(node.supports_action(Action::Click));
}

// ---------------------------------------------------------------------------
// 7. Disabled control: no tab stop, refuses everything, marked Disabled
// ---------------------------------------------------------------------------

struct DisabledToolbarView {
    host_focus: FocusHandle,
    before_focus: FocusHandle,
    start_focus: FocusHandle,
    disabled_focus: FocusHandle,
    end_focus: FocusHandle,
    after_focus: FocusHandle,
    clicks: Counter,
}

impl Render for DisabledToolbarView {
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
                tab_region(0, div()).child(
                    Button::new("before", "Before")
                        .with_focus_handle(self.before_focus.clone())
                        .on_click(|_, _| {}),
                ),
            )
            .child(
                tab_region(1, div().w_full()).child(
                    Toolbar::new("disabled-toolbar")
                        .aria_label("Disabled test")
                        .child(
                            Button::new("start", "Start")
                                .with_focus_handle(self.start_focus.clone())
                                .on_click(|_, _| {}),
                        )
                        .child(
                            div()
                                .debug_selector(|| "CC-DISABLED".into())
                                .child(sample_control(
                                    "disabled-pin",
                                    self.disabled_focus.clone(),
                                    "Pin",
                                    true,
                                    self.clicks.clone(),
                                )),
                        )
                        .child(
                            Button::new("end", "End")
                                .with_focus_handle(self.end_focus.clone())
                                .on_click(|_, _| {}),
                        ),
                ),
            )
            .child(
                tab_region(2, div()).child(
                    Button::new("after", "After")
                        .with_focus_handle(self.after_focus.clone())
                        .on_click(|_, _| {}),
                ),
            )
    }
}

#[gpui::test]
fn a_disabled_custom_control_is_not_a_tab_stop_and_refuses_everything(cx: &mut TestAppContext) {
    init_host(cx);
    let clicks: Counter = Rc::new(Cell::new(0));
    let view_clicks = clicks.clone();
    let window = cx.open_window(size(px(640.), px(280.)), move |_, cx| DisabledToolbarView {
        host_focus: cx.focus_handle(),
        before_focus: cx.focus_handle(),
        start_focus: cx.focus_handle(),
        disabled_focus: cx.focus_handle(),
        end_focus: cx.focus_handle(),
        after_focus: cx.focus_handle(),
        clicks: view_clicks,
    });
    let (before, start, disabled_focus, end, after) = window
        .read_with(cx, |view, _| {
            (
                view.before_focus.clone(),
                view.start_focus.clone(),
                view.disabled_focus.clone(),
                view.end_focus.clone(),
                view.after_focus.clone(),
            )
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    enable_a11y(&mut visual);

    // Accessibility node is marked Disabled and offers neither Click nor Focus.
    let snap = snapshot(&mut visual);
    let node = find_button(&snap, "Pin");
    assert!(
        node.is_disabled(),
        "disabled CustomControl must be marked Disabled"
    );
    assert!(
        !node.supports_action(Action::Click),
        "disabled CustomControl must not advertise Action::Click"
    );
    assert!(
        !node.supports_action(Action::Focus),
        "disabled CustomControl must not advertise Action::Focus"
    );

    // Tab skips the disabled control in both directions.
    visual.update(|window, cx| window.focus(&before, cx));
    step_frames(&mut visual, 1);
    for (label, expected) in [("Start", &start), ("End", &end), ("After", &after)] {
        press_key(&mut visual, "tab");
        assert_ne!(focused_handle(&mut visual).as_ref(), Some(&disabled_focus));
        assert_focused(&mut visual, expected, &format!("Tab skips Pin to {label}"));
    }
    for (label, expected) in [("End", &end), ("Start", &start), ("Before", &before)] {
        press_key(&mut visual, "shift-tab");
        assert_ne!(focused_handle(&mut visual).as_ref(), Some(&disabled_focus));
        assert_focused(
            &mut visual,
            expected,
            &format!("Shift+Tab skips Pin to {label}"),
        );
    }

    // Toolbar arrows skip the disabled control in both directions.
    press_key(&mut visual, "tab");
    assert_focused(&mut visual, &start, "Tab enters Start");
    press_key(&mut visual, "right");
    assert_focused(&mut visual, &end, "Right skips disabled Pin to End");
    press_key(&mut visual, "left");
    assert_focused(&mut visual, &start, "Left skips disabled Pin to Start");

    // Mouse click does nothing and shows no focus ring.
    click_selector_in(&mut visual, "CC-DISABLED");
    assert_eq!(clicks.get(), 0, "mouse click must be refused");
    assert!(!ring_visible_on(&mut visual, "CC-DISABLED"));

    // Keys do nothing even if focus is moved programmatically.
    visual.update(|window, cx| window.focus(&disabled_focus, cx));
    step_frames(&mut visual, 1);
    press_key(&mut visual, "enter");
    press_key(&mut visual, "space");
    assert_eq!(clicks.get(), 0, "Enter and Space must be refused");

    // Accessibility Click does nothing.
    let disabled_control =
        sample_control("disabled-pin", disabled_focus, "Pin", true, clicks.clone());
    visual.update(|window, cx| disabled_control.a11y_click(window, cx));
    assert_eq!(clicks.get(), 0, "accessibility Click must be refused");
}
