use gpui::{
    AppContext, Bounds, Entity, FocusHandle, Focusable, Hsla, InteractiveElement, IntoElement,
    KeyBinding, KeyUpEvent, Keystroke, Modifiers, ParentElement, Pixels, Quad, Styled,
    TestAppContext, VisualTestContext, div, point, px, size,
};
use std::{cell::Cell, rc::Rc};
use yard_ui::{
    Button, Dropdown, IconButton, IconName, Switch, TextInput, TextInputEvent,
    bind_text_input_keys, v_flex,
};

gpui::actions!(keyboard_nav_ui_test, [FocusNext, FocusPrevious]);

#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[allow(dead_code)]
#[path = "support/form_controls.rs"]
mod form_support;

#[gpui::test]
fn switch_label_is_opt_in_clickable_and_keeps_accessibility_description(cx: &mut TestAppContext) {
    use gpui::accesskit::{Role, Toggled};

    let show = Rc::new(Cell::new(false));
    let disabled = Rc::new(Cell::new(false));
    let changes = Rc::new(std::cell::RefCell::new(Vec::new()));
    let switch = {
        let (show, disabled, changes) = (show.clone(), disabled.clone(), changes.clone());
        move || {
            let changes = changes.clone();
            let control = Switch::new("labelled-switch", "Preview", false)
                .description("Show a live preview")
                .disabled(disabled.get())
                .on_toggle(move |next, _, _| changes.borrow_mut().push(next));
            if show.get() {
                control.show_label(true)
            } else {
                control
            }
        }
    };
    let render = switch.clone();
    let mut form = form_support::Form::open(cx, move || render().into_any_element());
    let tree = a11y::draw_tree(&mut form.visual);
    let (_, node) = a11y::find_in(&tree, a11y::root_id(&tree), Role::Switch, "Preview");
    assert_eq!(node.role(), Role::Switch);
    assert_eq!(node.label(), Some("Preview"));
    assert_eq!(node.description(), Some("Show a live preview"));
    assert_eq!(node.toggled(), Some(Toggled::False));
    assert!(!node.is_disabled());
    assert!(form.visual.debug_bounds("switch-label").is_none());
    show.set(true);
    form.draw();
    form.click("switch-label");
    assert_eq!(&*changes.borrow(), &[true]);
    disabled.set(true);
    let tree = a11y::draw_tree(&mut form.visual);
    let (_, node) = a11y::find_in(&tree, a11y::root_id(&tree), Role::Switch, "Preview");
    assert!(node.is_disabled());
    form.click("switch-label");
    assert_eq!(&*changes.borrow(), &[true]);
}

// `yard_ui` sits below `yard_test` in the crate graph (and `stages.rs` forbids cyclic dev
// features), so `yard_ui` tests cannot depend on `yard_test::press_key` directly. This mirrors
// its KeyDown + KeyUp behavior so GPUI's Space/Enter click activation runs in headless tests.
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

#[derive(Clone)]
struct Counters {
    button: Rc<Cell<usize>>,
    disabled_button: Rc<Cell<usize>>,
    icon: Rc<Cell<usize>>,
    disabled_icon: Rc<Cell<usize>>,
    switch_toggles: Rc<Cell<usize>>,
    switch_on: Rc<Cell<bool>>,
    dropdown_chosen: Rc<Cell<Option<usize>>>,
    input_confirmed: Rc<Cell<usize>>,
}

impl Default for Counters {
    fn default() -> Self {
        Self {
            button: Rc::new(Cell::new(0)),
            disabled_button: Rc::new(Cell::new(0)),
            icon: Rc::new(Cell::new(0)),
            disabled_icon: Rc::new(Cell::new(0)),
            switch_toggles: Rc::new(Cell::new(0)),
            switch_on: Rc::new(Cell::new(false)),
            dropdown_chosen: Rc::new(Cell::new(None)),
            input_confirmed: Rc::new(Cell::new(0)),
        }
    }
}

struct ControlsView {
    host_focus: FocusHandle,
    input: Entity<TextInput>,
    counters: Counters,
    _input_subscription: gpui::Subscription,
}

impl ControlsView {
    fn new(window: &mut gpui::Window, cx: &mut gpui::Context<Self>, counters: Counters) -> Self {
        let host_focus = cx.focus_handle();
        let input = cx.new(|cx| TextInput::new(window, cx).label("Name").placeholder("Type"));
        let confirmed = counters.input_confirmed.clone();
        let subscription = cx.subscribe(&input, move |_, _, event: &TextInputEvent, _| {
            if *event == TextInputEvent::Confirmed {
                confirmed.set(confirmed.get() + 1);
            }
        });
        Self {
            host_focus,
            input,
            counters,
            _input_subscription: subscription,
        }
    }
}

impl gpui::Render for ControlsView {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let button_clicks = self.counters.button.clone();
        let disabled_button_clicks = self.counters.disabled_button.clone();
        let icon_clicks = self.counters.icon.clone();
        let disabled_icon_clicks = self.counters.disabled_icon.clone();
        let switch_toggles = self.counters.switch_toggles.clone();
        let switch_on_cell = self.counters.switch_on.clone();
        let switch_on = self.counters.switch_on.get();
        let dropdown_chosen = self.counters.dropdown_chosen.clone();
        let selected = self.counters.dropdown_chosen.get().or(Some(1));
        let view = cx.weak_entity();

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
            .child(div().debug_selector(|| "WRAP-button".into()).child(
                Button::new("btn-run", "Run").on_click(move |_, _| {
                    button_clicks.set(button_clicks.get() + 1);
                }),
            ))
            .child(
                div()
                    .debug_selector(|| "WRAP-disabled-button".into())
                    .child(
                        Button::new("btn-disabled", "Disabled")
                            .disabled(true)
                            .on_click(move |_, _| {
                                disabled_button_clicks.set(disabled_button_clicks.get() + 1);
                            }),
                    ),
            )
            .child(
                div().debug_selector(|| "WRAP-icon".into()).child(
                    IconButton::new("icon-add", IconName::Plus)
                        .aria_label("Add")
                        .on_click(move |_, _| {
                            icon_clicks.set(icon_clicks.get() + 1);
                        }),
                ),
            )
            .child(
                div().debug_selector(|| "WRAP-disabled-icon".into()).child(
                    IconButton::new("icon-disabled", IconName::Close)
                        .aria_label("Disabled icon")
                        .disabled(true)
                        .on_click(move |_, _| {
                            disabled_icon_clicks.set(disabled_icon_clicks.get() + 1);
                        }),
                ),
            )
            .child(div().debug_selector(|| "WRAP-switch".into()).child(
                Switch::new("sw-preview", "Preview", switch_on).on_toggle(move |on, _, cx| {
                    switch_on_cell.set(on);
                    switch_toggles.set(switch_toggles.get() + 1);
                    let _ = view.update(cx, |_, cx| cx.notify());
                }),
            ))
            .child(
                div().debug_selector(|| "WRAP-dropdown".into()).child(
                    Dropdown::new(
                        "dd-sort",
                        "Sort order",
                        vec!["Alpha".into(), "Beta".into(), "Gamma".into()],
                        selected,
                    )
                    .on_select(move |index, _, _| {
                        dropdown_chosen.set(Some(index));
                    }),
                ),
            )
            .child(
                div()
                    .debug_selector(|| "WRAP-disabled-dropdown".into())
                    .child(Dropdown::new("dd-disabled", "Empty", Vec::new(), None)),
            )
            .child(
                div()
                    .debug_selector(|| "WRAP-input".into())
                    .w(px(200.))
                    .child(self.input.clone()),
            )
    }
}

struct Harness {
    host_focus: FocusHandle,
    input: Entity<TextInput>,
    counters: Counters,
}

fn open_controls(cx: &mut TestAppContext) -> (Harness, VisualTestContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_text_input_keys(cx);
        cx.bind_keys([
            KeyBinding::new("tab", FocusNext, Some("Host")),
            KeyBinding::new("shift-tab", FocusPrevious, Some("Host")),
        ]);
    });
    let counters = Counters::default();
    let counters_for_view = counters.clone();
    let window = cx.open_window(size(px(640.), px(600.)), move |window, cx| {
        ControlsView::new(window, cx, counters_for_view)
    });
    let (host_focus, input) = window
        .read_with(cx, |view, _| (view.host_focus.clone(), view.input.clone()))
        .expect("read controls view");
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);
    (
        Harness {
            host_focus,
            input,
            counters,
        },
        visual,
    )
}

fn focused_handle(visual: &mut VisualTestContext) -> Option<FocusHandle> {
    visual.update(|window, cx| window.focused(cx))
}

#[gpui::test]
fn tab_and_shift_tab_traverse_controls_in_order_wrapping_and_skipping_disabled(
    cx: &mut TestAppContext,
) {
    let (harness, mut visual) = open_controls(cx);
    visual.update(|window, cx| window.focus(&harness.host_focus, cx));
    step_frames(&mut visual, 1);

    // Walk forward across the five enabled controls: Button -> IconButton -> Switch -> Dropdown -> TextInput.
    let expected_wrappers = [
        "WRAP-button",
        "WRAP-icon",
        "WRAP-switch",
        "WRAP-dropdown",
        "WRAP-input",
    ];
    let mut visited = Vec::new();
    for wrapper in expected_wrappers {
        visual.simulate_keystrokes("tab");
        step_frames(&mut visual, 1);
        let handle = focused_handle(&mut visual)
            .unwrap_or_else(|| panic!("expected focus on {wrapper} after Tab"));
        assert!(
            ring_visible_on(&mut visual, wrapper),
            "Tab should focus {wrapper} (disabled controls must be skipped)"
        );
        visited.push(handle);
    }

    let input_focus = visual.read(|cx| harness.input.focus_handle(cx));
    assert_eq!(
        visited[4], input_focus,
        "fifth Tab stop must be the TextInput"
    );
    for i in 0..visited.len() {
        for j in (i + 1)..visited.len() {
            assert_ne!(
                visited[i], visited[j],
                "every enabled control must have a distinct FocusHandle"
            );
        }
    }

    // One more Tab wraps around from TextInput back to Button.
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_eq!(
        focused_handle(&mut visual),
        Some(visited[0].clone()),
        "Tab past the last control must wrap to the first"
    );

    // Shift+Tab from Button wraps backward to TextInput, then walks every stop in reverse.
    for (step, expected) in visited.iter().rev().enumerate() {
        visual.simulate_keystrokes("shift-tab");
        step_frames(&mut visual, 1);
        assert_eq!(
            focused_handle(&mut visual),
            Some(expected.clone()),
            "Shift+Tab step {step} must move in reverse order and skip disabled controls"
        );
    }

    assert_eq!(harness.counters.disabled_button.get(), 0);
    assert_eq!(harness.counters.disabled_icon.get(), 0);
}

#[gpui::test]
fn space_and_enter_activate_each_control(cx: &mut TestAppContext) {
    let (harness, mut visual) = open_controls(cx);
    visual.update(|window, cx| window.focus(&harness.host_focus, cx));
    step_frames(&mut visual, 1);

    // 1. Button
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    press_key(&mut visual, "space");
    step_frames(&mut visual, 1);
    assert_eq!(
        harness.counters.button.get(),
        1,
        "Space activates focused Button"
    );
    press_key(&mut visual, "enter");
    step_frames(&mut visual, 1);
    assert_eq!(
        harness.counters.button.get(),
        2,
        "Enter activates focused Button"
    );

    // 2. IconButton
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    press_key(&mut visual, "space");
    step_frames(&mut visual, 1);
    assert_eq!(
        harness.counters.icon.get(),
        1,
        "Space activates focused IconButton"
    );
    press_key(&mut visual, "enter");
    step_frames(&mut visual, 1);
    assert_eq!(
        harness.counters.icon.get(),
        2,
        "Enter activates focused IconButton"
    );

    // 3. Switch
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    press_key(&mut visual, "space");
    step_frames(&mut visual, 1);
    assert_eq!(harness.counters.switch_toggles.get(), 1);
    assert!(
        harness.counters.switch_on.get(),
        "Space toggles focused Switch on"
    );
    press_key(&mut visual, "enter");
    step_frames(&mut visual, 1);
    assert_eq!(harness.counters.switch_toggles.get(), 2);
    assert!(
        !harness.counters.switch_on.get(),
        "Enter toggles focused Switch off"
    );

    // 4. Dropdown trigger
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    press_key(&mut visual, "space");
    step_frames(&mut visual, 3);
    assert!(
        visual.debug_bounds("MENU_ITEM-Alpha").is_some(),
        "Space opens focused Dropdown menu"
    );
    visual.simulate_keystrokes("escape");
    step_frames(&mut visual, 2);
    assert!(visual.debug_bounds("MENU_ITEM-Alpha").is_none());

    press_key(&mut visual, "enter");
    step_frames(&mut visual, 3);
    assert!(
        visual.debug_bounds("MENU_ITEM-Alpha").is_some(),
        "Enter opens focused Dropdown menu"
    );
    visual.simulate_keystrokes("escape");
    step_frames(&mut visual, 2);
    assert!(visual.debug_bounds("MENU_ITEM-Alpha").is_none());

    // 5. TextInput: Space types a space, Enter confirms.
    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    visual.simulate_input("hi");
    press_key(&mut visual, "space");
    visual.simulate_input("ok");
    step_frames(&mut visual, 1);
    assert_eq!(
        harness.input.read_with(&visual, |i, _| i.text().to_owned()),
        "hi ok",
        "Space in TextInput inserts a space"
    );
    press_key(&mut visual, "enter");
    step_frames(&mut visual, 1);
    assert_eq!(
        harness.counters.input_confirmed.get(),
        1,
        "Enter in TextInput emits Confirmed"
    );
}

#[gpui::test]
fn tab_in_text_input_inserts_no_tab_and_moves_focus(cx: &mut TestAppContext) {
    let (harness, mut visual) = open_controls(cx);
    let input_focus = visual.read(|cx| harness.input.focus_handle(cx));
    visual.update(|window, cx| window.focus(&input_focus, cx));
    step_frames(&mut visual, 1);

    visual.simulate_input("hello");
    step_frames(&mut visual, 1);
    assert_eq!(
        harness.input.read_with(&visual, |i, _| i.text().to_owned()),
        "hello"
    );

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 1);
    assert_eq!(
        harness.input.read_with(&visual, |i, _| i.text().to_owned()),
        "hello",
        "Tab in TextInput must never insert a tab character"
    );
    assert_ne!(
        focused_handle(&mut visual),
        Some(input_focus.clone()),
        "Tab in TextInput must move focus away"
    );
    assert!(
        ring_visible_on(&mut visual, "WRAP-button"),
        "Tab past TextInput wraps focus to the first control"
    );

    // Shift+Tab back to TextInput, then Shift+Tab out: still no tab character inserted.
    visual.simulate_keystrokes("shift-tab");
    step_frames(&mut visual, 1);
    assert_eq!(focused_handle(&mut visual), Some(input_focus.clone()));
    visual.simulate_keystrokes("shift-tab");
    step_frames(&mut visual, 1);
    assert_eq!(
        harness.input.read_with(&visual, |i, _| i.text().to_owned()),
        "hello",
        "Shift+Tab in TextInput must never insert a tab character"
    );
    assert_ne!(
        focused_handle(&mut visual),
        Some(input_focus),
        "Shift+Tab in TextInput must move focus backward"
    );
}

#[gpui::test]
fn focus_ring_appears_after_tab_not_after_click_without_layout_shift(cx: &mut TestAppContext) {
    let (harness, mut visual) = open_controls(cx);
    let controls = [
        "WRAP-button",
        "WRAP-icon",
        "WRAP-switch",
        "WRAP-dropdown",
        "WRAP-input",
    ];

    // Record unfocused laid-out sizes and verify no control paints a focus ring initially.
    let unfocused_sizes: Vec<gpui::Size<Pixels>> = controls
        .iter()
        .map(|selector| {
            assert!(
                !ring_visible_on(&mut visual, selector),
                "{selector} must not draw a focus ring before keyboard focus"
            );
            visual
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("{selector} bounds"))
                .size
        })
        .collect();

    visual.update(|window, cx| window.focus(&harness.host_focus, cx));
    step_frames(&mut visual, 1);

    // Tab through every control: each shows a border_focused ring with unchanged laid-out size.
    for (index, selector) in controls.iter().enumerate() {
        visual.simulate_keystrokes("tab");
        step_frames(&mut visual, 1);
        assert!(
            visual.update(|window, _| window.last_input_was_keyboard()),
            "Tab sets keyboard input modality"
        );
        assert!(
            ring_visible_on(&mut visual, selector),
            "{selector} must draw a focus ring in border_focused after Tab"
        );
        for (other_index, other) in controls.iter().enumerate() {
            if other_index != index {
                assert!(
                    !ring_visible_on(&mut visual, other),
                    "only {selector} should draw a focus ring, not {other}"
                );
            }
        }
        let focused_size = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} bounds while focused"))
            .size;
        assert_eq!(
            focused_size, unfocused_sizes[index],
            "{selector} must not shift layout when its focus ring appears"
        );
    }

    // Clicking the TextInput focuses it via mouse: no focus ring is drawn and size stays unchanged.
    let input_bounds = visual
        .debug_bounds("WRAP-input")
        .expect("WRAP-input bounds");
    visual.simulate_click(input_bounds.center(), Modifiers::default());
    step_frames(&mut visual, 1);
    let input_focus = visual.read(|cx| harness.input.focus_handle(cx));
    assert_eq!(
        focused_handle(&mut visual),
        Some(input_focus.clone()),
        "clicking TextInput focuses it"
    );
    assert!(
        !visual.update(|window, _| window.last_input_was_keyboard()),
        "clicking clears keyboard input modality"
    );
    assert!(
        !ring_visible_on(&mut visual, "WRAP-input"),
        "clicking TextInput must not show a focus ring"
    );
    assert_eq!(
        visual.debug_bounds("WRAP-input").unwrap().size,
        unfocused_sizes[4],
        "TextInput size stays unchanged after mouse focus"
    );

    // Clicking a Button shows no focus ring and keeps focus on TextInput (prevent_default).
    let button_bounds = visual
        .debug_bounds("WRAP-button")
        .expect("WRAP-button bounds");
    visual.simulate_click(button_bounds.center(), Modifiers::default());
    step_frames(&mut visual, 1);
    assert_eq!(harness.counters.button.get(), 1);
    assert!(
        !ring_visible_on(&mut visual, "WRAP-button"),
        "clicking Button must not show a focus ring"
    );
    assert_eq!(
        focused_handle(&mut visual),
        Some(input_focus),
        "clicking Button keeps focus where it was"
    );

    // Clicking neutral space leaves no focus ring anywhere.
    visual.simulate_click(point(px(600.), px(580.)), Modifiers::default());
    step_frames(&mut visual, 1);
    for selector in controls {
        assert!(
            !ring_visible_on(&mut visual, selector),
            "no focus ring on {selector} after mouse click"
        );
    }
}

#[gpui::test]
fn open_dropdown_menu_handles_space_home_end_and_tab(cx: &mut TestAppContext) {
    let (harness, mut visual) = open_controls(cx);
    visual.update(|window, cx| window.focus(&harness.host_focus, cx));
    step_frames(&mut visual, 1);

    // Tab 4 times to land on Dropdown trigger (Button -> IconButton -> Switch -> Dropdown).
    for _ in 0..4 {
        visual.simulate_keystrokes("tab");
        step_frames(&mut visual, 1);
    }
    let trigger_focus = focused_handle(&mut visual).expect("dropdown trigger focused");
    assert!(ring_visible_on(&mut visual, "WRAP-dropdown"));

    // Open with Space, jump to End ("Gamma", index 2), choose with Space.
    press_key(&mut visual, "space");
    step_frames(&mut visual, 3);
    assert!(visual.debug_bounds("MENU_ITEM-Gamma").is_some());

    visual.simulate_keystrokes("end");
    step_frames(&mut visual, 1);
    press_key(&mut visual, "space");
    step_frames(&mut visual, 2);
    assert_eq!(
        harness.counters.dropdown_chosen.get(),
        Some(2),
        "End + Space must choose the last dropdown option"
    );
    assert!(visual.debug_bounds("MENU_ITEM-Gamma").is_none());
    assert_eq!(
        focused_handle(&mut visual),
        Some(trigger_focus.clone()),
        "choosing an option returns focus to the trigger"
    );

    // Reopen, jump to Home ("Alpha", index 0), choose with Space.
    press_key(&mut visual, "enter");
    step_frames(&mut visual, 3);
    assert!(visual.debug_bounds("MENU_ITEM-Alpha").is_some());

    visual.simulate_keystrokes("home");
    step_frames(&mut visual, 1);
    press_key(&mut visual, "space");
    step_frames(&mut visual, 2);
    assert_eq!(
        harness.counters.dropdown_chosen.get(),
        Some(0),
        "Home + Space must choose the first dropdown option"
    );
    assert!(visual.debug_bounds("MENU_ITEM-Alpha").is_none());

    // Reopen and press Tab: closes the menu without selecting, keeping focus on the trigger.
    harness.counters.dropdown_chosen.set(None);
    press_key(&mut visual, "space");
    step_frames(&mut visual, 3);
    assert!(visual.debug_bounds("MENU_ITEM-Alpha").is_some());

    visual.simulate_keystrokes("tab");
    step_frames(&mut visual, 2);
    assert!(
        visual.debug_bounds("MENU_ITEM-Alpha").is_none(),
        "Tab must close the open dropdown menu"
    );
    assert_eq!(
        harness.counters.dropdown_chosen.get(),
        None,
        "Tab closing the menu must not choose an option"
    );
    assert_eq!(
        focused_handle(&mut visual),
        Some(trigger_focus.clone()),
        "Tab closing the menu must keep focus on the trigger"
    );

    // Reopen and press Shift+Tab: also closes the menu and keeps focus on the trigger.
    press_key(&mut visual, "space");
    step_frames(&mut visual, 3);
    assert!(visual.debug_bounds("MENU_ITEM-Alpha").is_some());

    visual.simulate_keystrokes("shift-tab");
    step_frames(&mut visual, 2);
    assert!(
        visual.debug_bounds("MENU_ITEM-Alpha").is_none(),
        "Shift+Tab must close the open dropdown menu"
    );
    assert_eq!(
        harness.counters.dropdown_chosen.get(),
        None,
        "Shift+Tab closing the menu must not choose an option"
    );
    assert_eq!(
        focused_handle(&mut visual),
        Some(trigger_focus),
        "Shift+Tab closing the menu must keep focus on the trigger"
    );
}
