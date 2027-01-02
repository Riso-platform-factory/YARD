//! Current behavior promises for the six core interactive controls of `yard_ui`
//! that are not already covered by existing tests.

#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[allow(dead_code)]
#[path = "support/control_promises.rs"]
mod control_support;
#[path = "support/virtual_list.rs"]
mod list_base;
#[path = "support/virtual_list_interaction.rs"]
mod list_interaction;
#[allow(dead_code)]
#[path = "support/text_input_state_platform.rs"]
mod platform;

use control_support::{BuildOptions, ControlKind, VIEWPORT_HEIGHT, build_control, run_a11y_action};
use gpui::{
    AppContext as _, Bounds, Context, ElementId, FocusHandle, InteractiveElement, IntoElement,
    KeyBinding, KeyUpEvent, Keystroke, Modifiers, MouseButton, ParentElement, Pixels, Render,
    StatefulInteractiveElement, Styled, TestAppContext, VisualTestContext, Window,
    accesskit::{Action as A11yAction, Role},
    div, px, size,
};
use list_base::{init_scale_settings, open as open_list_host};
use list_interaction::{draw as draw_list, focus_list};
use std::{cell::Cell, rc::Rc};
use yard_ui::{
    Button, CheckState, Checkbox, CustomControl, IconButton, IconName, Label, RadioGroup, Space,
    Switch, Tab, TabBar, Toolbar, VirtualList, VirtualListRow, h_flex, v_flex,
};

gpui::actions!(control_promises_test, [NextStop, PreviousStop]);

fn init_host(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        cx.bind_keys([
            KeyBinding::new("tab", NextStop, Some("ControlPromisesHost")),
            KeyBinding::new("shift-tab", PreviousStop, Some("ControlPromisesHost")),
        ]);
    });
}

fn draw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap_or_else(|err| panic!("invalid keystroke {key:?}: {err}"))
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    draw(visual);
}

fn click_selector(visual: &mut VisualTestContext, selector: &'static str) {
    let center = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector:?}"))
        .center();
    let modifiers = Modifiers::default();
    visual.simulate_mouse_move(center, None, modifiers);
    visual.simulate_mouse_down(center, MouseButton::Left, modifiers);
    visual.simulate_mouse_up(center, MouseButton::Left, modifiers);
    draw(visual);
}

fn ring_visible_on(visual: &mut VisualTestContext, selector: &'static str) -> bool {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing bounds for {selector:?}"))
        .dilate(px(4.));
    visual.update(|window, cx| {
        let color = yard_ui::palette(cx).border_focused;
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            quad.border_color == color
                && quad.border_widths.top.as_f32() > 0.
                && bounds.contains(&quad.bounds.origin.map(|value| px(value.as_f32() / scale)))
                && bounds.contains(
                    &quad
                        .bounds
                        .bottom_right()
                        .map(|value| px(value.as_f32() / scale)),
                )
        })
    })
}

struct SingleHost {
    kind: ControlKind,
    disabled: bool,
    with_handler: bool,
    before: FocusHandle,
    control: FocusHandle,
    after: FocusHandle,
    activations: Rc<Cell<usize>>,
    parent_clicks: Rc<Cell<usize>>,
}

impl Render for SingleHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let activations = self.activations.clone();
        let parent_clicks = self.parent_clicks.clone();
        let control = build_control(
            self.kind,
            BuildOptions {
                disabled: self.disabled,
                with_handler: self.with_handler,
                focus: Some(self.control.clone()),
                on_activate: Rc::new(move || activations.set(activations.get() + 1)),
            },
        );
        v_flex()
            .id("host")
            .key_context("ControlPromisesHost")
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
            .size_full()
            .p_4()
            .gap_3()
            .items_start()
            .child(
                div()
                    .id("before")
                    .track_focus(&self.before)
                    .h(px(20.))
                    .w(px(40.)),
            )
            .child(
                div()
                    .id("clickable-parent")
                    .on_click(move |_, _, _| parent_clicks.set(parent_clicks.get() + 1))
                    .child(control),
            )
            .child(
                div()
                    .id("after")
                    .track_focus(&self.after)
                    .h(px(20.))
                    .w(px(40.)),
            )
    }
}

struct Harness {
    visual: VisualTestContext,
    before: FocusHandle,
    control: FocusHandle,
    after: FocusHandle,
    activations: Rc<Cell<usize>>,
    parent_clicks: Rc<Cell<usize>>,
}

impl Harness {
    fn open(
        cx: &mut TestAppContext,
        kind: ControlKind,
        disabled: bool,
        with_handler: bool,
    ) -> Self {
        init_host(cx);
        let activations = Rc::new(Cell::new(0));
        let parent_clicks = Rc::new(Cell::new(0));
        let view_activations = activations.clone();
        let view_parent = parent_clicks.clone();
        let window = cx.open_window(size(px(480.), px(320.)), move |_, cx| SingleHost {
            kind,
            disabled,
            with_handler,
            before: cx.focus_handle().tab_stop(true),
            control: cx.focus_handle(),
            after: cx.focus_handle().tab_stop(true),
            activations: view_activations,
            parent_clicks: view_parent,
        });
        let (before, control, after) = window
            .read_with(cx, |host, _| {
                (
                    host.before.clone(),
                    host.control.clone(),
                    host.after.clone(),
                )
            })
            .unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        draw(&mut visual);
        visual.update(|window, cx| {
            window.activate_window();
            window.focus(&before, cx);
        });
        draw(&mut visual);
        Self {
            visual,
            before,
            control,
            after,
            activations,
            parent_clicks,
        }
    }

    fn focused(&mut self) -> Option<FocusHandle> {
        self.visual.update(|window, cx| window.focused(cx))
    }

    fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing bounds for {selector:?}"))
    }
}

fn dispatch_a11y_click(kind: ControlKind, disabled: bool, offscreen: bool) -> (usize, Option<f64>) {
    let (count, node) = run_a11y_action(kind, disabled, true, offscreen, Some(A11yAction::Click));
    if disabled {
        assert!(node.is_disabled(), "{} must be disabled", kind.name());
        assert!(
            !node.supports_action(A11yAction::Click),
            "disabled {} must not advertise Action::Click",
            kind.name()
        );
    } else {
        assert!(
            node.supports_action(A11yAction::Click),
            "enabled {} must advertise Action::Click",
            kind.name()
        );
    }
    (count, node.bounds().map(|rect| rect.y0))
}

// ---------------------------------------------------------------------------
// 1. Standalone pointer click on RadioOption + visible & offscreen a11y Click
// ---------------------------------------------------------------------------

#[gpui::test]
fn radio_option_pointer_click_activates_unchecked_option_once(cx: &mut TestAppContext) {
    let mut harness = Harness::open(cx, ControlKind::RadioOption, false, true);
    click_selector(&mut harness.visual, ControlKind::RadioOption.selector());
    assert_eq!(harness.activations.get(), 1);
}

#[test]
fn a11y_click_activates_visible_and_offscreen_controls_once() {
    let cases = [
        (ControlKind::Checkbox, false, true),
        (ControlKind::Switch, false, false),
        (ControlKind::RadioOption, false, false),
        (ControlKind::RadioOption, false, true),
        (ControlKind::CustomControl, false, true),
    ];
    for (kind, disabled, offscreen) in cases {
        let (count, y0) = dispatch_a11y_click(kind, disabled, offscreen);
        if offscreen {
            let y0 = y0.unwrap_or_else(|| panic!("{} offscreen node has bounds", kind.name()));
            assert!(
                y0 > f64::from(VIEWPORT_HEIGHT),
                "{} must lie below the {VIEWPORT_HEIGHT}px viewport, got y0={y0}",
                kind.name()
            );
        }
        assert_eq!(
            count,
            1,
            "{} (offscreen={offscreen}) must activate once on real Action::Click",
            kind.name()
        );
    }
}

// ---------------------------------------------------------------------------
// 2. Disabled control: enter/space, a11y Click, pointer press focus
// ---------------------------------------------------------------------------

#[gpui::test]
fn disabled_enter_and_space_do_not_activate(cx: &mut TestAppContext) {
    let missing = [
        ControlKind::Switch,
        ControlKind::RadioOption,
        ControlKind::Button,
        ControlKind::IconButton,
    ];
    for kind in missing {
        let mut harness = Harness::open(cx, kind, true, true);
        let control = harness.control.clone();
        harness
            .visual
            .update(|window, cx| window.focus(&control, cx));
        draw(&mut harness.visual);
        press_key(&mut harness.visual, "enter");
        press_key(&mut harness.visual, "space");
        assert_eq!(
            harness.activations.get(),
            0,
            "disabled {} must ignore enter and space",
            kind.name()
        );
    }
}

#[test]
fn disabled_a11y_click_does_not_activate() {
    let missing = [ControlKind::Switch, ControlKind::RadioOption];
    for kind in missing {
        let (count, _) = dispatch_a11y_click(kind, true, false);
        assert_eq!(
            count,
            0,
            "disabled {} must ignore real Action::Click",
            kind.name()
        );
    }
}

#[gpui::test]
fn disabled_pointer_press_keeps_focus(cx: &mut TestAppContext) {
    for kind in ControlKind::ALL {
        let mut harness = Harness::open(cx, kind, true, true);
        assert_eq!(harness.focused(), Some(harness.before.clone()));
        click_selector(&mut harness.visual, kind.selector());
        assert_eq!(
            harness.activations.get(),
            0,
            "disabled {} must not activate on pointer click",
            kind.name()
        );
        assert_eq!(
            harness.focused(),
            Some(harness.before.clone()),
            "pointer press on disabled {} must not move focus",
            kind.name()
        );
    }
}

#[gpui::test]
fn button_pointer_press_without_handler_and_in_toolbar_keeps_focus(cx: &mut TestAppContext) {
    let cases = [(true, false), (false, false)];
    for kind in [ControlKind::Button, ControlKind::IconButton] {
        for (disabled, with_handler) in cases {
            let mut harness = Harness::open(cx, kind, disabled, with_handler);
            assert_eq!(harness.focused(), Some(harness.before.clone()));
            click_selector(&mut harness.visual, kind.selector());
            assert_eq!(
                harness.activations.get(),
                0,
                "{} (disabled={disabled}, with_handler={with_handler}) must not activate",
                kind.name()
            );
            assert_eq!(
                harness.focused(),
                Some(harness.before.clone()),
                "pointer press on {} (disabled={disabled}, with_handler={with_handler}) must not move focus",
                kind.name()
            );
        }

        for (disabled, with_handler) in [(true, true), (true, false), (false, false)] {
            let (mut visual, before, _start, _end, _after) =
                open_toolbar(cx, kind, disabled, with_handler);
            assert_eq!(visual.update(|w, cx| w.focused(cx)), Some(before.clone()));
            click_selector(&mut visual, kind.selector());
            assert_eq!(
                visual.update(|w, cx| w.focused(cx)),
                Some(before),
                "toolbar pointer press on {} (disabled={disabled}, with_handler={with_handler}) must not move focus",
                kind.name()
            );
        }
    }
}

#[gpui::test]
fn pointer_press_on_disabled_or_handlerless_button_prevents_default_and_keeps_focus(
    cx: &mut TestAppContext,
) {
    struct LayeredButtons {
        before: FocusHandle,
        kind: ControlKind,
        disabled: bool,
        with_handler: bool,
        button_clicks: Rc<Cell<usize>>,
        default_prevented_presses: Rc<Cell<usize>>,
        unprevented_parent_presses: Rc<Cell<usize>>,
    }

    impl Render for LayeredButtons {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let button_clicks = self.button_clicks.clone();
            let default_prevented_presses = self.default_prevented_presses.clone();
            let unprevented_parent_presses = self.unprevented_parent_presses.clone();
            let control = match self.kind {
                ControlKind::Button => {
                    let button = Button::new("layered-button", "Blocked").disabled(self.disabled);
                    if self.with_handler {
                        button
                            .on_click(move |_, _| button_clicks.set(button_clicks.get() + 1))
                            .into_any_element()
                    } else {
                        button.into_any_element()
                    }
                }
                ControlKind::IconButton => {
                    let button = IconButton::new("layered-icon", IconName::Check)
                        .aria_label("Blocked")
                        .disabled(self.disabled);
                    if self.with_handler {
                        button
                            .on_click(move |_, _| button_clicks.set(button_clicks.get() + 1))
                            .into_any_element()
                    } else {
                        button.into_any_element()
                    }
                }
                _ => unreachable!("only Button and IconButton are tested here"),
            };
            v_flex()
                .size_full()
                .items_start()
                .gap_2()
                .child(div().id("before").track_focus(&self.before).h(px(12.)))
                .child(
                    div()
                        .id("under-parent")
                        .relative()
                        .p_2()
                        .on_mouse_down(MouseButton::Left, move |_, window, _| {
                            if window.default_prevented() {
                                default_prevented_presses.set(default_prevented_presses.get() + 1);
                            } else {
                                unprevented_parent_presses
                                    .set(unprevented_parent_presses.get() + 1);
                            }
                        })
                        .child(div().debug_selector(|| "LAYERED-BTN".into()).child(control)),
                )
        }
    }

    init_host(cx);
    for kind in [ControlKind::Button, ControlKind::IconButton] {
        for (disabled, with_handler) in [(true, true), (true, false), (false, false)] {
            let button_clicks = Rc::new(Cell::new(0usize));
            let default_prevented_presses = Rc::new(Cell::new(0usize));
            let unprevented_parent_presses = Rc::new(Cell::new(0usize));
            let bc = button_clicks.clone();
            let dp = default_prevented_presses.clone();
            let up = unprevented_parent_presses.clone();
            let window = cx.open_window(size(px(320.), px(200.)), move |_, cx| LayeredButtons {
                before: cx.focus_handle().tab_stop(true),
                kind,
                disabled,
                with_handler,
                button_clicks: bc,
                default_prevented_presses: dp,
                unprevented_parent_presses: up,
            });
            let before = window
                .root(cx)
                .expect("layered buttons root")
                .read_with(cx, |this, _| this.before.clone());
            let mut visual = VisualTestContext::from_window(window.into(), cx);
            visual.update(|window, cx| {
                window.activate_window();
                window.focus(&before, cx);
            });
            draw(&mut visual);
            click_selector(&mut visual, "LAYERED-BTN");
            assert_eq!(
                button_clicks.get(),
                0,
                "{} (disabled={disabled}, with_handler={with_handler}) must not activate",
                kind.name()
            );
            assert_eq!(
                default_prevented_presses.get(),
                1,
                "pressing {} (disabled={disabled}, with_handler={with_handler}) must mark the mouse-down default-prevented",
                kind.name()
            );
            assert_eq!(
                unprevented_parent_presses.get(),
                0,
                "pressing {} (disabled={disabled}, with_handler={with_handler}) must not reach a parent handler that honors default_prevented",
                kind.name()
            );
            assert_eq!(
                visual.update(|window, cx| window.focused(cx)),
                Some(before),
                "pressing {} (disabled={disabled}, with_handler={with_handler}) must not move focus",
                kind.name()
            );
        }
    }
}

#[gpui::test]
fn loading_button_pointer_press_does_not_activate(cx: &mut TestAppContext) {
    let mut harness = RingHarness::open(cx, ControlKind::Button, true, ActionEffect::Load);
    press_key(&mut harness.visual, "tab");
    press_key(&mut harness.visual, "enter");
    assert_eq!(harness.activations.get(), 1);

    let before = harness.before.clone();
    harness
        .visual
        .update(|window, cx| window.focus(&before, cx));
    draw(&mut harness.visual);
    click_selector(&mut harness.visual, ControlKind::Button.selector());
    assert_eq!(
        harness.activations.get(),
        1,
        "pointer press on loading Button must not activate"
    );
    assert_eq!(
        harness.focused(),
        Some(before),
        "pointer press on loading Button must leave focus where it was"
    );
}

// ---------------------------------------------------------------------------
// 3. Enabled control without a handler: tab stop and AccessKit actions
// ---------------------------------------------------------------------------

#[gpui::test]
fn enabled_control_without_handler_tab_stop_and_actions(cx: &mut TestAppContext) {
    struct Spec {
        kind: ControlKind,
        tab_stop: bool,
        has_focus_action: bool,
        has_click_action: bool,
    }
    let table = [
        Spec {
            kind: ControlKind::Checkbox,
            tab_stop: true,
            has_focus_action: true,
            has_click_action: false,
        },
        Spec {
            kind: ControlKind::Switch,
            tab_stop: false,
            has_focus_action: false,
            has_click_action: false,
        },
        Spec {
            kind: ControlKind::RadioOption,
            tab_stop: true,
            has_focus_action: true,
            has_click_action: false,
        },
        Spec {
            kind: ControlKind::Button,
            tab_stop: false,
            has_focus_action: true,
            has_click_action: false,
        },
        Spec {
            kind: ControlKind::IconButton,
            tab_stop: false,
            has_focus_action: true,
            has_click_action: false,
        },
        Spec {
            kind: ControlKind::CustomControl,
            tab_stop: true,
            has_focus_action: true,
            has_click_action: false,
        },
    ];

    for spec in table {
        let (_, node) = run_a11y_action(spec.kind, false, false, false, None);
        assert!(
            !node.is_disabled(),
            "{} without handler is enabled",
            spec.kind.name()
        );
        assert_eq!(
            node.supports_action(A11yAction::Focus),
            spec.has_focus_action,
            "{} without handler Action::Focus",
            spec.kind.name()
        );
        assert_eq!(
            node.supports_action(A11yAction::Click),
            spec.has_click_action,
            "{} without handler Action::Click",
            spec.kind.name()
        );

        let mut harness = Harness::open(cx, spec.kind, false, false);
        press_key(&mut harness.visual, "tab");
        if spec.tab_stop {
            assert_ne!(
                harness.focused(),
                Some(harness.after.clone()),
                "{} without handler must be a tab stop",
                spec.kind.name()
            );
            assert_ne!(
                harness.focused(),
                Some(harness.before.clone()),
                "{} without handler must leave before on Tab",
                spec.kind.name()
            );
        } else {
            assert_eq!(
                harness.focused(),
                Some(harness.after.clone()),
                "{} without handler must not be a tab stop",
                spec.kind.name()
            );
        }
    }
}

#[test]
fn enabled_control_with_handler_offers_focus_and_click_actions() {
    for kind in ControlKind::ALL {
        let (_, node) = run_a11y_action(kind, false, true, false, None);
        assert!(
            !node.is_disabled(),
            "{} with handler is enabled",
            kind.name()
        );
        assert!(
            node.supports_action(A11yAction::Focus),
            "enabled {} with handler must advertise Action::Focus",
            kind.name()
        );
        assert!(
            node.supports_action(A11yAction::Click),
            "enabled {} with handler must advertise Action::Click",
            kind.name()
        );
    }
}

struct MarkedTooltip {
    view: gpui::AnyView,
}

impl Render for MarkedTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "CP-TOOLTIP".into())
            .child(self.view.clone())
    }
}

struct DisabledTooltipHost {
    kind: ControlKind,
}

impl Render for DisabledTooltipHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let tooltip = |window: &mut Window, cx: &mut gpui::App| {
            let view = yard_ui::Tooltip::text("Unavailable")(window, cx);
            cx.new(|_| MarkedTooltip { view }).into()
        };
        let control = match self.kind {
            ControlKind::Button => Button::new("cp-tip-button", "Apply")
                .disabled(true)
                .on_click(|_, _| {})
                .tooltip(tooltip)
                .into_any_element(),
            ControlKind::IconButton => IconButton::new("cp-tip-icon-button", IconName::Check)
                .aria_label("Pin item")
                .disabled(true)
                .on_click(|_, _| {})
                .tooltip(tooltip)
                .into_any_element(),
            other => panic!("unexpected tooltip test control {}", other.name()),
        };
        v_flex().size_full().p_4().items_start().child(
            div()
                .debug_selector(|| "CP-TIP-TARGET".into())
                .child(control),
        )
    }
}

#[gpui::test]
fn disabled_button_tooltip_shows_on_hover(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    for kind in [ControlKind::Button, ControlKind::IconButton] {
        let window = cx.open_window(size(px(360.), px(200.)), move |_, _| DisabledTooltipHost {
            kind,
        });
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        draw(&mut visual);
        let center = visual
            .debug_bounds("CP-TIP-TARGET")
            .unwrap_or_else(|| panic!("missing bounds for disabled {}", kind.name()))
            .center();
        visual.simulate_mouse_move(center, None, Modifiers::default());
        visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(600));
        visual.run_until_parked();
        draw(&mut visual);
        let tip = visual
            .debug_bounds("CP-TOOLTIP")
            .unwrap_or_else(|| panic!("disabled {} tooltip did not show on hover", kind.name()));
        assert!(
            tip.size.width > px(0.) && tip.size.height > px(0.),
            "disabled {} tooltip must have non-zero size: {tip:?}",
            kind.name()
        );
    }
}

// ---------------------------------------------------------------------------
// 4. Pointer press on an enabled control: whether focus moves (as today)
// ---------------------------------------------------------------------------

#[gpui::test]
fn enabled_pointer_press_focus_movement_matches_current_behavior(cx: &mut TestAppContext) {
    let table = [
        (ControlKind::Checkbox, true),
        (ControlKind::Switch, true),
        (ControlKind::RadioOption, true),
        (ControlKind::IconButton, false),
        (ControlKind::CustomControl, true),
    ];
    for (kind, moves_focus) in table {
        let mut harness = Harness::open(cx, kind, false, true);
        click_selector(&mut harness.visual, kind.selector());
        assert_eq!(
            harness.activations.get(),
            1,
            "{} must activate once on pointer click",
            kind.name()
        );
        if moves_focus {
            assert_ne!(
                harness.focused(),
                Some(harness.before.clone()),
                "pointer press on enabled {} moves focus today",
                kind.name()
            );
        } else {
            assert_eq!(
                harness.focused(),
                Some(harness.before.clone()),
                "pointer press on enabled {} keeps focus on before today",
                kind.name()
            );
        }
    }
}

// ---------------------------------------------------------------------------
// 5. Click propagation to a clickable parent (as today)
// ---------------------------------------------------------------------------

#[gpui::test]
fn click_does_not_reach_clickable_parent(cx: &mut TestAppContext) {
    let table = [
        (ControlKind::Checkbox, 0),
        (ControlKind::Switch, 0),
        (ControlKind::RadioOption, 0),
        (ControlKind::Button, 0),
        (ControlKind::IconButton, 0),
        (ControlKind::CustomControl, 0),
    ];
    for (kind, expected_parent_clicks) in table {
        let mut harness = Harness::open(cx, kind, false, true);
        click_selector(&mut harness.visual, kind.selector());
        assert_eq!(
            harness.activations.get(),
            1,
            "{} must activate once",
            kind.name()
        );
        assert_eq!(
            harness.parent_clicks.get(),
            expected_parent_clicks,
            "parent clicks when clicking {} today",
            kind.name()
        );
    }
}

// ---------------------------------------------------------------------------
// 6. Keyboard ring appears after key, not after pointer; bounds unchanged
// ---------------------------------------------------------------------------

#[gpui::test]
fn keyboard_ring_and_bounds_for_missing_controls(cx: &mut TestAppContext) {
    let missing = [
        ControlKind::Switch,
        ControlKind::RadioOption,
        ControlKind::IconButton,
    ];
    for kind in missing {
        let mut harness = Harness::open(cx, kind, false, true);
        let initial = harness.bounds(kind.selector());
        assert!(
            !ring_visible_on(&mut harness.visual, kind.selector()),
            "{} must not show focus ring before keyboard input",
            kind.name()
        );

        press_key(&mut harness.visual, "tab");
        assert!(
            ring_visible_on(&mut harness.visual, kind.selector()),
            "{} must show focus ring after Tab",
            kind.name()
        );
        assert_eq!(
            harness.bounds(kind.selector()),
            initial,
            "{} bounds must not change when focus ring appears",
            kind.name()
        );

        click_selector(&mut harness.visual, kind.selector());
        assert!(
            !ring_visible_on(&mut harness.visual, kind.selector()),
            "{} must not show focus ring after pointer click",
            kind.name()
        );
        assert_eq!(
            harness.bounds(kind.selector()),
            initial,
            "{} bounds must not change after pointer click",
            kind.name()
        );
    }
}

// ---------------------------------------------------------------------------
// 7. Toolbar membership for Checkbox (enabled/disabled) and RadioGroup
// ---------------------------------------------------------------------------

struct ToolbarMembershipHost {
    before: FocusHandle,
    start: FocusHandle,
    end: FocusHandle,
    after: FocusHandle,
    kind: ControlKind,
    disabled: bool,
    with_handler: bool,
}

impl Render for ToolbarMembershipHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let middle = build_control(
            self.kind,
            BuildOptions {
                disabled: self.disabled,
                with_handler: self.with_handler,
                focus: None,
                on_activate: Rc::new(|| {}),
            },
        );
        v_flex()
            .id("tb-host")
            .key_context("ControlPromisesHost")
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
            .size_full()
            .p_4()
            .gap_3()
            .items_start()
            .child(
                div().tab_index(0).tab_stop(false).tab_group().child(
                    Button::new("tb-before", "Before")
                        .with_focus_handle(self.before.clone())
                        .on_click(|_, _| {}),
                ),
            )
            .child(
                div().tab_index(1).tab_stop(false).tab_group().child(
                    Toolbar::new("cp-toolbar")
                        .aria_label("Toolbar")
                        .child(
                            Button::new("tb-start", "Start")
                                .with_focus_handle(self.start.clone())
                                .on_click(|_, _| {}),
                        )
                        .child(middle)
                        .child(
                            Button::new("tb-end", "End")
                                .with_focus_handle(self.end.clone())
                                .on_click(|_, _| {}),
                        ),
                ),
            )
            .child(
                div().tab_index(2).tab_stop(false).tab_group().child(
                    Button::new("tb-after", "After")
                        .with_focus_handle(self.after.clone())
                        .on_click(|_, _| {}),
                ),
            )
    }
}

fn open_toolbar(
    cx: &mut TestAppContext,
    kind: ControlKind,
    disabled: bool,
    with_handler: bool,
) -> (
    VisualTestContext,
    FocusHandle,
    FocusHandle,
    FocusHandle,
    FocusHandle,
) {
    init_host(cx);
    let window = cx.open_window(size(px(640.), px(280.)), move |_, cx| {
        ToolbarMembershipHost {
            before: cx.focus_handle(),
            start: cx.focus_handle(),
            end: cx.focus_handle(),
            after: cx.focus_handle(),
            kind,
            disabled,
            with_handler,
        }
    });
    let (before, start, end, after) = window
        .read_with(cx, |host, _| {
            (
                host.before.clone(),
                host.start.clone(),
                host.end.clone(),
                host.after.clone(),
            )
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    draw(&mut visual);
    visual.update(|window, cx| window.focus(&before, cx));
    draw(&mut visual);
    (visual, before, start, end, after)
}

#[gpui::test]
fn checkbox_toolbar_membership_enabled_and_disabled(cx: &mut TestAppContext) {
    // Enabled checkbox is a tab stop and a toolbar arrow member.
    let (mut visual, _before, start, end, after) =
        open_toolbar(cx, ControlKind::Checkbox, false, true);
    press_key(&mut visual, "tab");
    assert_eq!(visual.update(|w, cx| w.focused(cx)), Some(start.clone()));
    press_key(&mut visual, "right");
    let checkbox_focus = visual
        .update(|w, cx| w.focused(cx))
        .expect("checkbox focused");
    assert_ne!(checkbox_focus, start);
    assert_ne!(checkbox_focus, end);
    press_key(&mut visual, "right");
    assert_eq!(visual.update(|w, cx| w.focused(cx)), Some(end.clone()));
    press_key(&mut visual, "left");
    assert_eq!(
        visual.update(|w, cx| w.focused(cx)),
        Some(checkbox_focus.clone())
    );
    press_key(&mut visual, "tab");
    assert_eq!(visual.update(|w, cx| w.focused(cx)), Some(end));
    press_key(&mut visual, "tab");
    assert_eq!(visual.update(|w, cx| w.focused(cx)), Some(after));

    // Disabled checkbox is skipped by both Tab and toolbar arrows.
    let (mut visual, _before, start, end, after) =
        open_toolbar(cx, ControlKind::Checkbox, true, true);
    press_key(&mut visual, "tab");
    assert_eq!(visual.update(|w, cx| w.focused(cx)), Some(start.clone()));
    press_key(&mut visual, "right");
    assert_eq!(visual.update(|w, cx| w.focused(cx)), Some(end.clone()));
    press_key(&mut visual, "left");
    assert_eq!(visual.update(|w, cx| w.focused(cx)), Some(start));
    press_key(&mut visual, "tab");
    assert_eq!(visual.update(|w, cx| w.focused(cx)), Some(end));
    press_key(&mut visual, "tab");
    assert_eq!(visual.update(|w, cx| w.focused(cx)), Some(after));
}

#[gpui::test]
fn radio_option_does_not_join_toolbar_arrow_group(cx: &mut TestAppContext) {
    let (mut visual, _before, start, end, _after) =
        open_toolbar(cx, ControlKind::RadioOption, false, true);
    press_key(&mut visual, "tab");
    assert_eq!(visual.update(|w, cx| w.focused(cx)), Some(start.clone()));
    press_key(&mut visual, "right");
    assert_eq!(
        visual.update(|w, cx| w.focused(cx)),
        Some(end.clone()),
        "toolbar Right skips RadioGroup options because they do not register as toolbar members"
    );
    press_key(&mut visual, "left");
    assert_eq!(visual.update(|w, cx| w.focused(cx)), Some(start));
    press_key(&mut visual, "tab");
    let first_option = visual
        .update(|w, cx| w.focused(cx))
        .expect("first radio focused");
    assert_ne!(first_option, end);
    press_key(&mut visual, "right");
    let second_option = visual
        .update(|w, cx| w.focused(cx))
        .expect("second radio focused");
    assert_ne!(second_option, first_option);
    assert_ne!(
        second_option, end,
        "RadioGroup roving handles Right between its options"
    );
}

// ---------------------------------------------------------------------------
// 8. Disabled controls register in VirtualList row with role, label, disabled
// ---------------------------------------------------------------------------

#[gpui::test]
fn disabled_controls_register_in_list_row_accessibility_tree(cx: &mut TestAppContext) {
    let missing = [
        ControlKind::Checkbox,
        ControlKind::Switch,
        ControlKind::RadioOption,
        ControlKind::IconButton,
        ControlKind::CustomControl,
    ];
    let mut app = cx.new_app();
    let (_scale, custom_focus, list) = app.update(|cx| {
        let scale = init_scale_settings(cx);
        let custom_focus = cx.focus_handle();
        let cf = custom_focus.clone();
        let list = cx.new(|cx| {
            VirtualList::new(
                "cp-disabled-row-list",
                "Disabled controls list",
                1,
                |index, _| ElementId::Integer(index as u64),
                move |_, _, _, cx| {
                    let row = h_flex()
                        .w_full()
                        .gap(Space::S8.rems(cx))
                        .p(Space::S6.rems(cx))
                        .children(missing.into_iter().map(|kind| {
                            build_control(
                                kind,
                                BuildOptions {
                                    disabled: true,
                                    with_handler: true,
                                    focus: (kind == ControlKind::CustomControl).then(|| cf.clone()),
                                    on_activate: Rc::new(|| {}),
                                },
                            )
                        }));
                    VirtualListRow::new(row).aria_label("Row 0")
                },
                cx,
            )
        });
        (scale, custom_focus, list)
    });
    let _ = custom_focus;
    let mut visual = open_list_host(&mut app, 700., 300., {
        let list = list.clone();
        move |_, cx| {
            v_flex()
                .size_full()
                .p(Space::S8.rems(cx))
                .child(div().w(px(640.)).h(px(200.)).child(list.clone()))
                .into_any_element()
        }
    });
    draw_list(&mut visual);
    focus_list(&mut visual, &list);
    let tree = a11y::draw_tree(&mut visual);
    let (list_id, _) = a11y::find_by_role(&tree, Role::List);
    let row_descendants = a11y::descendants(&tree, list_id);

    for kind in missing {
        let node = row_descendants
            .iter()
            .find_map(|(_, node)| {
                (node.role() == kind.role() && node.label() == Some(kind.label())).then_some(*node)
            })
            .unwrap_or_else(|| panic!("disabled {} missing from list row a11y tree", kind.name()));
        assert!(
            node.is_disabled(),
            "disabled {} in list row must report disabled",
            kind.name()
        );
    }
}

// ---------------------------------------------------------------------------
// 9. IconButton inside a parent's focus registers in neither toolbar nor row
// ---------------------------------------------------------------------------

struct ParentFocusToolbarHost {
    start: FocusHandle,
    end: FocusHandle,
}

impl Render for ParentFocusToolbarHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("pf-tb-host")
            .key_context("ControlPromisesHost")
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
            .size_full()
            .p_4()
            .child(
                Toolbar::new("pf-toolbar")
                    .aria_label("Parent focus toolbar")
                    .child(
                        Button::new("pf-start", "Start")
                            .with_focus_handle(self.start.clone())
                            .on_click(|_, _| {}),
                    )
                    .child(TabBar::new("pf-tabs").tabs(vec![
                        Tab::new("pf-tab", "General")
                            .selected(true)
                            .close_label("Close General")
                            .on_click(|_, _| {})
                            .on_close(|_, _| {}),
                    ]))
                    .child(
                        Button::new("pf-end", "End")
                            .with_focus_handle(self.end.clone())
                            .on_click(|_, _| {}),
                    ),
            )
    }
}

#[gpui::test]
fn parent_focus_icon_button_registers_in_neither_toolbar_nor_list_row(cx: &mut TestAppContext) {
    // 1. Inside a Toolbar, the close IconButton drawn with parent focus is not a toolbar member.
    init_host(cx);
    let window = cx.open_window(size(px(640.), px(200.)), |_, cx| ParentFocusToolbarHost {
        start: cx.focus_handle(),
        end: cx.focus_handle(),
    });
    let (start, end) = window
        .read_with(cx, |host, _| (host.start.clone(), host.end.clone()))
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    draw(&mut visual);
    visual.update(|window, cx| window.focus(&start, cx));
    draw(&mut visual);
    press_key(&mut visual, "right");
    assert_eq!(
        visual.update(|w, cx| w.focused(cx)),
        Some(end.clone()),
        "toolbar Right must skip Tab's close IconButton drawn with parent focus"
    );
    press_key(&mut visual, "left");
    assert_eq!(visual.update(|w, cx| w.focused(cx)), Some(start));

    // 2. Inside a VirtualList row, the close IconButton drawn with parent focus is not a row
    //    control for keyboard traversal (even though a screen reader sees it in the drawn tree).
    let mut app = cx.new_app();
    let (_scale, list, after) = app.update(|cx| {
        let scale = init_scale_settings(cx);
        cx.bind_keys([
            KeyBinding::new("tab", NextStop, Some("ControlPromisesHost")),
            KeyBinding::new("shift-tab", PreviousStop, Some("ControlPromisesHost")),
        ]);
        let after = cx.focus_handle().tab_stop(true);
        let list = cx.new(|cx| {
            VirtualList::new(
                "pf-row-list",
                "Parent focus list",
                1,
                |index, _| ElementId::Integer(index as u64),
                |_, _, _, cx| {
                    let row = h_flex()
                        .w_full()
                        .gap(Space::S8.rems(cx))
                        .p(Space::S6.rems(cx))
                        .child(TabBar::new("pf-row-tabs").tabs(vec![
                            Tab::new("pf-row-tab", "General")
                                .selected(true)
                                .close_label("Close General")
                                .on_click(|_, _| {})
                                .on_close(|_, _| {}),
                        ]))
                        .child(Button::new("pf-row-btn", "Action").on_click(|_, _| {}));
                    VirtualListRow::new(row).aria_label("Row 0")
                },
                cx,
            )
        });
        (scale, list, after)
    });
    let mut visual = open_list_host(&mut app, 700., 300., {
        let (list, after) = (list.clone(), after.clone());
        move |_, cx| {
            v_flex()
                .size_full()
                .key_context("ControlPromisesHost")
                .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
                .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
                .p(Space::S8.rems(cx))
                .child(div().w(px(640.)).h(px(200.)).child(list.clone()))
                .child(div().id("pf-after").track_focus(&after).h(px(16.)))
                .into_any_element()
        }
    });
    draw_list(&mut visual);
    focus_list(&mut visual, &list);

    let mut visited = Vec::new();
    for _ in 0..6 {
        press_key(&mut visual, "tab");
        if visual.update(|window, _| after.is_focused(window)) {
            break;
        }
        let tree = a11y::draw_tree(&mut visual);
        let (_, focused) = a11y::focused_node(&tree);
        visited.push((focused.role(), focused.label().map(str::to_owned)));
    }
    assert!(
        visual.update(|window, _| after.is_focused(window)),
        "Tab must leave the list after traversing row controls; visited {visited:?}"
    );
    assert!(
        visited
            .iter()
            .any(|(role, label)| *role == Role::Button && label.as_deref() == Some("Action")),
        "Tab must reach the ordinary Action button in the row; visited {visited:?}"
    );
    assert!(
        !visited
            .iter()
            .any(|(_, label)| label.as_deref() == Some("Close General")),
        "Tab must skip the close IconButton drawn with parent focus; visited {visited:?}"
    );
    assert_eq!(
        visited
            .last()
            .map(|(role, label)| (*role, label.as_deref())),
        Some((Role::Button, Some("Action"))),
        "Action must be the last row control before leaving the list; visited {visited:?}"
    );
}

// ---------------------------------------------------------------------------
// 10. Focus ring after disabling, loading, or focusing without a handler
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Eq, PartialEq)]
enum ActionEffect {
    None,
    Disable,
    Load,
}

struct FocusRingHost {
    kind: ControlKind,
    disabled: bool,
    loading: bool,
    with_handler: bool,
    effect: ActionEffect,
    before: FocusHandle,
    control: FocusHandle,
    after: FocusHandle,
    activations: Rc<Cell<usize>>,
}

impl FocusRingHost {
    fn apply_effect(&mut self, cx: &mut Context<Self>) {
        self.activations.set(self.activations.get() + 1);
        match self.effect {
            ActionEffect::None => {}
            ActionEffect::Disable => self.disabled = true,
            ActionEffect::Load => self.loading = true,
        }
        cx.notify();
    }
}

impl Render for FocusRingHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kind = self.kind;
        let id = kind.id();
        let label = kind.label();
        type HostActivate = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
        let entity = cx.entity().downgrade();
        let on_activate: HostActivate = Rc::new(move |_, cx| {
            let _ = entity.update(cx, |host, cx| host.apply_effect(cx));
        });
        let control = match kind {
            ControlKind::Checkbox => {
                let mut control = Checkbox::new(id, label, CheckState::Unchecked)
                    .with_focus_handle(self.control.clone())
                    .disabled(self.disabled);
                if self.with_handler {
                    let on_activate = on_activate.clone();
                    control = control.on_change(move |_, window, cx| on_activate(window, cx));
                }
                control.into_any_element()
            }
            ControlKind::Switch => {
                let mut control = Switch::new(id, label, false)
                    .with_focus_handle(self.control.clone())
                    .disabled(self.disabled);
                if self.with_handler {
                    let on_activate = on_activate.clone();
                    control = control.on_toggle(move |_, window, cx| on_activate(window, cx));
                }
                control.into_any_element()
            }
            ControlKind::RadioOption => {
                let mut group = RadioGroup::new("cp-radio-group", "Theme")
                    .option(id, label)
                    .option("cp-radio-other", "Light mode")
                    .with_focus_handle(self.control.clone())
                    .disabled(self.disabled);
                if self.with_handler {
                    let on_activate = on_activate.clone();
                    group = group.on_change(move |_, window, cx| on_activate(window, cx));
                }
                group.into_any_element()
            }
            ControlKind::Button => {
                let mut control = Button::new(id, label)
                    .with_focus_handle(self.control.clone())
                    .disabled(self.disabled)
                    .loading(self.loading);
                if self.with_handler {
                    let on_activate = on_activate.clone();
                    control = control.on_click(move |window, cx| on_activate(window, cx));
                }
                control.into_any_element()
            }
            ControlKind::IconButton => {
                let mut control = IconButton::new(id, IconName::Check)
                    .aria_label(label)
                    .with_focus_handle(self.control.clone())
                    .disabled(self.disabled);
                if self.with_handler {
                    let on_activate = on_activate.clone();
                    control = control.on_click(move |window, cx| on_activate(window, cx));
                }
                control.into_any_element()
            }
            ControlKind::CustomControl => {
                let mut control = CustomControl::new(id, self.control.clone(), label)
                    .disabled(self.disabled)
                    .px_2()
                    .py_1()
                    .child(Label::new(label));
                if self.with_handler {
                    let on_activate = on_activate.clone();
                    control = control.on_click(move |window, cx| on_activate(window, cx));
                }
                control.into_any_element()
            }
        };
        v_flex()
            .id("ring-host")
            .key_context("ControlPromisesHost")
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
            .size_full()
            .p_4()
            .gap_3()
            .items_start()
            .child(
                div()
                    .id("before")
                    .track_focus(&self.before)
                    .h(px(20.))
                    .w(px(40.)),
            )
            .child(
                div()
                    .debug_selector(move || kind.selector().into())
                    .child(control),
            )
            .child(
                div()
                    .id("after")
                    .track_focus(&self.after)
                    .h(px(20.))
                    .w(px(40.)),
            )
    }
}

struct RingHarness {
    visual: VisualTestContext,
    before: FocusHandle,
    control: FocusHandle,
    activations: Rc<Cell<usize>>,
}

impl RingHarness {
    fn open(
        cx: &mut TestAppContext,
        kind: ControlKind,
        with_handler: bool,
        effect: ActionEffect,
    ) -> Self {
        init_host(cx);
        let activations = Rc::new(Cell::new(0));
        let view_activations = activations.clone();
        let window = cx.open_window(size(px(480.), px(320.)), move |_, cx| FocusRingHost {
            kind,
            disabled: false,
            loading: false,
            with_handler,
            effect,
            before: cx.focus_handle().tab_stop(true),
            control: cx.focus_handle(),
            after: cx.focus_handle().tab_stop(true),
            activations: view_activations,
        });
        let (before, control) = window
            .read_with(cx, |host, _| (host.before.clone(), host.control.clone()))
            .unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        draw(&mut visual);
        visual.update(|window, cx| {
            window.activate_window();
            window.focus(&before, cx);
        });
        draw(&mut visual);
        Self {
            visual,
            before,
            control,
            activations,
        }
    }

    fn focused(&mut self) -> Option<FocusHandle> {
        self.visual.update(|window, cx| window.focused(cx))
    }

    fn last_input_was_keyboard(&mut self) -> bool {
        self.visual
            .update(|window, _| window.last_input_was_keyboard())
    }
}

#[gpui::test]
fn button_disabled_by_own_action_keeps_focus_ring(cx: &mut TestAppContext) {
    let kind = ControlKind::Button;
    let mut harness = RingHarness::open(cx, kind, true, ActionEffect::Disable);
    press_key(&mut harness.visual, "tab");
    assert_eq!(harness.focused(), Some(harness.control.clone()));
    assert!(ring_visible_on(&mut harness.visual, kind.selector()));

    press_key(&mut harness.visual, "enter");
    assert_eq!(harness.activations.get(), 1);
    assert_eq!(harness.focused(), Some(harness.control.clone()));
    assert!(harness.last_input_was_keyboard());
    assert!(
        ring_visible_on(&mut harness.visual, kind.selector()),
        "Button disabled while focused must keep its keyboard focus ring"
    );
}

#[gpui::test]
fn icon_button_disabled_by_own_action_keeps_focus_ring(cx: &mut TestAppContext) {
    let kind = ControlKind::IconButton;
    let mut harness = RingHarness::open(cx, kind, true, ActionEffect::Disable);
    press_key(&mut harness.visual, "tab");
    assert_eq!(harness.focused(), Some(harness.control.clone()));
    assert!(ring_visible_on(&mut harness.visual, kind.selector()));

    press_key(&mut harness.visual, "enter");
    assert_eq!(harness.activations.get(), 1);
    assert_eq!(harness.focused(), Some(harness.control.clone()));
    assert!(harness.last_input_was_keyboard());
    assert!(
        ring_visible_on(&mut harness.visual, kind.selector()),
        "IconButton disabled while focused must keep its keyboard focus ring"
    );
}

#[gpui::test]
fn button_loading_by_own_action_keeps_focus_ring(cx: &mut TestAppContext) {
    let kind = ControlKind::Button;
    let mut harness = RingHarness::open(cx, kind, true, ActionEffect::Load);
    press_key(&mut harness.visual, "tab");
    assert_eq!(harness.focused(), Some(harness.control.clone()));
    assert!(ring_visible_on(&mut harness.visual, kind.selector()));

    press_key(&mut harness.visual, "enter");
    assert_eq!(harness.activations.get(), 1);
    assert_eq!(harness.focused(), Some(harness.control.clone()));
    assert!(harness.last_input_was_keyboard());
    assert!(
        ring_visible_on(&mut harness.visual, kind.selector()),
        "Button entering loading while focused must keep its keyboard focus ring"
    );
}

#[gpui::test]
fn button_without_handler_given_focus_draws_focus_ring(cx: &mut TestAppContext) {
    let kind = ControlKind::Button;
    let mut harness = RingHarness::open(cx, kind, false, ActionEffect::None);
    press_key(&mut harness.visual, "tab");
    let control = harness.control.clone();
    harness
        .visual
        .update(|window, cx| window.focus(&control, cx));
    draw(&mut harness.visual);
    assert_eq!(harness.focused(), Some(control));
    assert!(harness.last_input_was_keyboard());
    assert!(
        ring_visible_on(&mut harness.visual, kind.selector()),
        "Button without a handler given focus after keyboard input must draw its focus ring"
    );
}

#[gpui::test]
fn icon_button_without_handler_given_focus_draws_focus_ring(cx: &mut TestAppContext) {
    let kind = ControlKind::IconButton;
    let mut harness = RingHarness::open(cx, kind, false, ActionEffect::None);
    press_key(&mut harness.visual, "tab");
    let control = harness.control.clone();
    harness
        .visual
        .update(|window, cx| window.focus(&control, cx));
    draw(&mut harness.visual);
    assert_eq!(harness.focused(), Some(control));
    assert!(harness.last_input_was_keyboard());
    assert!(
        ring_visible_on(&mut harness.visual, kind.selector()),
        "IconButton without a handler given focus after keyboard input must draw its focus ring"
    );
}

#[gpui::test]
fn other_controls_disabled_by_own_action_drop_focus_ring(cx: &mut TestAppContext) {
    let cases = [
        ControlKind::Checkbox,
        ControlKind::Switch,
        ControlKind::RadioOption,
        ControlKind::CustomControl,
    ];
    for kind in cases {
        let mut harness = RingHarness::open(cx, kind, true, ActionEffect::Disable);
        press_key(&mut harness.visual, "tab");
        assert_eq!(
            harness.focused(),
            Some(harness.control.clone()),
            "{} must take focus on Tab",
            kind.name()
        );
        assert!(
            ring_visible_on(&mut harness.visual, kind.selector()),
            "{} must show focus ring after Tab",
            kind.name()
        );

        press_key(&mut harness.visual, "space");
        assert_eq!(
            harness.activations.get(),
            1,
            "{} must activate on Space",
            kind.name()
        );
        assert_eq!(
            harness.focused(),
            Some(harness.control.clone()),
            "{} stays focused after being disabled by its own action",
            kind.name()
        );
        assert!(harness.last_input_was_keyboard());
        assert!(
            !ring_visible_on(&mut harness.visual, kind.selector()),
            "disabled {} must not draw its focus ring",
            kind.name()
        );
    }
}

#[gpui::test]
fn other_controls_without_handler_draw_focus_ring_except_switch(cx: &mut TestAppContext) {
    let table = [
        (ControlKind::Checkbox, true),
        (ControlKind::Switch, false),
        (ControlKind::RadioOption, true),
        (ControlKind::CustomControl, true),
    ];
    for (kind, shows_ring) in table {
        let mut harness = RingHarness::open(cx, kind, false, ActionEffect::None);
        press_key(&mut harness.visual, "tab");
        let control = harness.control.clone();
        harness
            .visual
            .update(|window, cx| window.focus(&control, cx));
        draw(&mut harness.visual);
        assert_eq!(
            harness.focused(),
            Some(control),
            "{} without handler must hold focus",
            kind.name()
        );
        assert!(harness.last_input_was_keyboard());
        assert_eq!(
            ring_visible_on(&mut harness.visual, kind.selector()),
            shows_ring,
            "{} without handler focus ring mismatch",
            kind.name()
        );
    }
}
