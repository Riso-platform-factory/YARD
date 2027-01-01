//! YARD#165 item 9: common hooks across form controls.
//!
//! Contract (`docs/src/development/form-controls.md`):
//! - `with_focus_handle(handle)` on `Checkbox`, `RadioGroup`, `Slider`, `Switch`,
//!   `Dropdown`, `Button`, and `IconButton` (public). Not `Tab` (its focus
//!   belongs to its bar).
//! - `field_accessibility(description, invalid)` on the same controls and `Tab`.
//! - `tooltip(builder)` on the same controls and `Tab`.
//! - A form that finds its first invalid control focuses it through the handle
//!   it gave.

#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;

use gpui::{
    AnyElement, AnyView, App, AppContext, Bounds, Context, FocusHandle, InteractiveElement,
    IntoElement, Modifiers, ParentElement, Pixels, Point, Render, SharedString, Styled,
    TestAppContext, VisualTestContext, Window,
    accesskit::{Invalid, Node, Role, TreeUpdate},
    div, point, px, size,
};
use std::time::Duration;
use yard_ui::{
    Button, CheckState, Checkbox, Dropdown, IconButton, IconName, RadioGroup, Slider, Switch, Tab,
    TabBar, Tooltip, debug_enable_production_a11y, debug_production_a11y_snapshot, v_flex,
};

// Comfortably past GPUI's 500 ms tooltip show delay.
const SHOWN_AFTER: Duration = Duration::from_millis(600);
const TIP: &str = "COMMON-HOOK-TOOLTIP";
const ERROR_TEXT: &str = "Required";
const TIP_TEXT: &str = "Helpful hint";

type ControlBuilder = Box<dyn Fn(&mut Window, &mut App) -> AnyElement>;

fn settle_frames(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..4 {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    }
}

fn draw_a_frame(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn center_of(visual: &mut VisualTestContext, selector: &'static str) -> Point<Pixels> {
    draw_a_frame(visual);
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector:?}"))
        .center()
}

fn shown_tip_over(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    let position = center_of(visual, selector);
    visual.simulate_mouse_move(position, None, Modifiers::default());
    visual.executor().advance_clock(SHOWN_AFTER);
    visual.run_until_parked();
    draw_a_frame(visual);
    visual
        .debug_bounds(TIP)
        .unwrap_or_else(|| panic!("tooltip did not show over {selector:?}"))
}

// Wraps a tooltip builder so the shown tooltip lands in `debug_bounds`.
struct MarkedTooltip {
    view: AnyView,
}

impl Render for MarkedTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().debug_selector(|| TIP.into()).child(self.view.clone())
    }
}

fn marked_tooltip(
    build: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| {
        let view = build(window, cx);
        cx.new(|_| MarkedTooltip { view }).into()
    }
}

struct Host {
    build: ControlBuilder,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .items_start()
            .child((self.build)(window, cx))
    }
}

fn open_host(
    cx: &mut TestAppContext,
    build: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
) -> VisualTestContext {
    cx.update(yard_ui::init);
    let build: ControlBuilder = Box::new(build);
    let window = cx.open_window(size(px(480.), px(360.)), move |_, _| Host { build });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        debug_enable_production_a11y(window, cx);
    });
    settle_frames(&mut visual);
    visual
}

fn snapshot(visual: &mut VisualTestContext) -> TreeUpdate {
    visual.update(|window, cx| debug_production_a11y_snapshot(window, cx))
}

fn find_node<'a>(update: &'a TreeUpdate, role: Role, label: &str) -> &'a Node {
    update
        .nodes
        .iter()
        .find_map(|(_, node)| (node.role() == role && node.label() == Some(label)).then_some(node))
        .unwrap_or_else(|| {
            let found: Vec<(Role, Option<&str>)> = update
                .nodes
                .iter()
                .map(|(_, node)| (node.role(), node.label()))
                .collect();
            panic!("missing node ({role:?}, {label:?}) in {found:?}")
        })
}

fn assert_node_field_accessibility(node: &Node, expected_role: Role, expected_label: &str) {
    assert_eq!(
        node.role(),
        expected_role,
        "{expected_label:?}: unexpected role"
    );
    assert_eq!(
        node.description(),
        Some(ERROR_TEXT),
        "{expected_role:?} {expected_label:?}: node must carry field_accessibility description"
    );
    assert_eq!(
        node.invalid(),
        Some(Invalid::True),
        "{expected_role:?} {expected_label:?}: node must be marked Invalid::True"
    );
}

fn assert_focus_handle_focuses_control(
    cx: &mut TestAppContext,
    expected_role: Role,
    expected_label: &'static str,
    build: impl Fn(FocusHandle) -> AnyElement + 'static,
) {
    let handle = cx.update(|cx| cx.focus_handle().tab_stop(true));
    let control_handle = handle.clone();
    let mut visual = open_host(cx, move |_, _| build(control_handle.clone()));

    visual.update(|window, cx| handle.focus(window, cx));
    settle_frames(&mut visual);

    let (is_focused, active_focus) =
        visual.update(|window, cx| (handle.is_focused(window), window.focused(cx)));
    assert!(
        is_focused,
        "{expected_role:?} {expected_label:?}: caller handle must report focused"
    );
    assert_eq!(
        active_focus,
        Some(handle),
        "{expected_role:?} {expected_label:?}: window.focused must equal caller handle"
    );
}

fn assert_field_accessibility(
    cx: &mut TestAppContext,
    expected_role: Role,
    expected_label: &'static str,
    build: impl Fn() -> AnyElement + 'static,
) {
    let mut visual = open_host(cx, move |_, _| build());
    let tree = snapshot(&mut visual);
    let node = find_node(&tree, expected_role, expected_label);
    assert_node_field_accessibility(node, expected_role, expected_label);
}

fn assert_tooltip_shows_on_hover(
    cx: &mut TestAppContext,
    selector: &'static str,
    build: impl Fn() -> AnyElement + 'static,
) {
    let mut visual = open_host(cx, move |_, _| {
        div()
            .debug_selector(move || selector.into())
            .child(build())
            .into_any_element()
    });
    let tip = shown_tip_over(&mut visual, selector);
    assert!(
        tip.size.width > px(0.) && tip.size.height > px(0.),
        "{selector}: tooltip must have positive bounds, got {tip:?}"
    );
    visual.simulate_mouse_move(point(px(4.), px(4.)), None, Modifiers::default());
    draw_a_frame(&mut visual);
    assert!(
        visual.debug_bounds(TIP).is_none(),
        "{selector}: tooltip must hide when the pointer leaves"
    );
}

// ---------------------------------------------------------------------------
// with_focus_handle (Checkbox, RadioGroup, Slider, Switch, Dropdown, Button,
// IconButton; not Tab)
// ---------------------------------------------------------------------------

#[gpui::test]
fn checkbox_with_focus_handle_focuses_the_control(cx: &mut TestAppContext) {
    assert_focus_handle_focuses_control(cx, Role::CheckBox, "Accept", |handle| {
        Checkbox::new("cb-focus", "Accept", CheckState::Unchecked)
            .on_change(|_, _, _| {})
            .with_focus_handle(handle)
            .into_any_element()
    });
}

#[gpui::test]
fn radio_group_with_focus_handle_focuses_the_control(cx: &mut TestAppContext) {
    assert_focus_handle_focuses_control(cx, Role::RadioButton, "Auto", |handle| {
        RadioGroup::new("rg-focus", "Mode")
            .option("rg-focus-auto", "Auto")
            .option("rg-focus-manual", "Manual")
            .selected(Some(0))
            .on_change(|_, _, _| {})
            .with_focus_handle(handle)
            .into_any_element()
    });
}

#[gpui::test]
fn slider_with_focus_handle_focuses_the_control(cx: &mut TestAppContext) {
    assert_focus_handle_focuses_control(cx, Role::Slider, "Volume", |handle| {
        Slider::new("sl-focus", "Volume", 50.)
            .on_change(|_, _, _| {})
            .with_focus_handle(handle)
            .into_any_element()
    });
}

#[gpui::test]
fn switch_with_focus_handle_focuses_the_control(cx: &mut TestAppContext) {
    assert_focus_handle_focuses_control(cx, Role::Switch, "Alerts", |handle| {
        Switch::new("sw-focus", "Alerts", false)
            .on_toggle(|_, _, _| {})
            .with_focus_handle(handle)
            .into_any_element()
    });
}

#[gpui::test]
fn dropdown_with_focus_handle_focuses_the_control(cx: &mut TestAppContext) {
    assert_focus_handle_focuses_control(cx, Role::ComboBox, "Sort", |handle| {
        Dropdown::new(
            "dd-focus",
            "Sort",
            vec!["Name".into(), "Date".into()],
            Some(0),
        )
        .on_select(|_, _, _| {})
        .with_focus_handle(handle)
        .into_any_element()
    });
}

#[gpui::test]
fn button_with_focus_handle_focuses_the_control(cx: &mut TestAppContext) {
    assert_focus_handle_focuses_control(cx, Role::Button, "Save", |handle| {
        Button::new("bt-focus", "Save")
            .on_click(|_, _| {})
            .with_focus_handle(handle)
            .into_any_element()
    });
}

#[gpui::test]
fn icon_button_with_focus_handle_focuses_the_control(cx: &mut TestAppContext) {
    assert_focus_handle_focuses_control(cx, Role::Button, "Copy", |handle| {
        IconButton::new("ib-focus", IconName::Copy)
            .aria_label("Copy")
            .on_click(|_, _| {})
            .with_focus_handle(handle)
            .into_any_element()
    });
}

// ---------------------------------------------------------------------------
// field_accessibility (Checkbox, RadioGroup, Slider, Switch, Dropdown, Button,
// IconButton, Tab)
// ---------------------------------------------------------------------------

#[gpui::test]
fn checkbox_field_accessibility_sets_description_and_invalid(cx: &mut TestAppContext) {
    let mut visual = open_host(cx, |_, _| {
        Checkbox::new("cb-a11y", "Accept", CheckState::Unchecked)
            .on_change(|_, _, _| {})
            .field_accessibility(Some(SharedString::from(ERROR_TEXT)), true)
            .into_any_element()
    });
    let tree = a11y::draw_tree(&mut visual);
    let (_, node) = a11y::find_in(&tree, a11y::root_id(&tree), Role::CheckBox, "Accept");
    assert_node_field_accessibility(node, Role::CheckBox, "Accept");
}

#[gpui::test]
fn radio_group_field_accessibility_sets_description_and_invalid(cx: &mut TestAppContext) {
    let mut visual = open_host(cx, |_, _| {
        RadioGroup::new("rg-a11y", "Mode")
            .option("rg-a11y-auto", "Auto")
            .option("rg-a11y-manual", "Manual")
            .selected(Some(0))
            .on_change(|_, _, _| {})
            .field_accessibility(Some(SharedString::from(ERROR_TEXT)), true)
            .into_any_element()
    });
    let tree = a11y::draw_tree(&mut visual);
    let (_, group) = a11y::find_in(&tree, a11y::root_id(&tree), Role::RadioGroup, "Mode");
    assert_node_field_accessibility(group, Role::RadioGroup, "Mode");
}

#[gpui::test]
fn slider_field_accessibility_sets_description_and_invalid(cx: &mut TestAppContext) {
    let mut visual = open_host(cx, |_, _| {
        Slider::new("sl-a11y", "Volume", 50.)
            .on_change(|_, _, _| {})
            .field_accessibility(Some(SharedString::from(ERROR_TEXT)), true)
            .into_any_element()
    });
    let tree = a11y::draw_tree(&mut visual);
    let (_, node) = a11y::find_in(&tree, a11y::root_id(&tree), Role::Slider, "Volume");
    assert_node_field_accessibility(node, Role::Slider, "Volume");
}

#[gpui::test]
fn switch_field_accessibility_sets_description_and_invalid(cx: &mut TestAppContext) {
    assert_field_accessibility(cx, Role::Switch, "Alerts", || {
        Switch::new("sw-a11y", "Alerts", false)
            .on_toggle(|_, _, _| {})
            .field_accessibility(Some(SharedString::from(ERROR_TEXT)), true)
            .into_any_element()
    });
}

#[gpui::test]
fn dropdown_field_accessibility_sets_description_and_invalid(cx: &mut TestAppContext) {
    assert_field_accessibility(cx, Role::ComboBox, "Sort", || {
        Dropdown::new(
            "dd-a11y",
            "Sort",
            vec!["Name".into(), "Date".into()],
            Some(0),
        )
        .on_select(|_, _, _| {})
        .field_accessibility(Some(SharedString::from(ERROR_TEXT)), true)
        .into_any_element()
    });
}

#[gpui::test]
fn button_field_accessibility_sets_description_and_invalid(cx: &mut TestAppContext) {
    assert_field_accessibility(cx, Role::Button, "Save", || {
        Button::new("bt-a11y", "Save")
            .on_click(|_, _| {})
            .field_accessibility(Some(SharedString::from(ERROR_TEXT)), true)
            .into_any_element()
    });
}

#[gpui::test]
fn icon_button_field_accessibility_sets_description_and_invalid(cx: &mut TestAppContext) {
    assert_field_accessibility(cx, Role::Button, "Copy", || {
        IconButton::new("ib-a11y", IconName::Copy)
            .aria_label("Copy")
            .on_click(|_, _| {})
            .field_accessibility(Some(SharedString::from(ERROR_TEXT)), true)
            .into_any_element()
    });
}

#[gpui::test]
fn tab_field_accessibility_sets_description_and_invalid(cx: &mut TestAppContext) {
    assert_field_accessibility(cx, Role::Tab, "General", || {
        TabBar::new("tabs-a11y")
            .tabs(vec![
                Tab::new("tab-general", "General")
                    .selected(true)
                    .on_click(|_, _| {})
                    .field_accessibility(Some(SharedString::from(ERROR_TEXT)), true),
            ])
            .into_any_element()
    });
}

// ---------------------------------------------------------------------------
// tooltip (Checkbox, RadioGroup, Slider, Switch, Dropdown, Button,
// IconButton, Tab)
// ---------------------------------------------------------------------------

#[gpui::test]
fn checkbox_tooltip_shows_on_hover(cx: &mut TestAppContext) {
    assert_tooltip_shows_on_hover(cx, "CB-TIP", || {
        Checkbox::new("cb-tip", "Accept", CheckState::Unchecked)
            .on_change(|_, _, _| {})
            .tooltip(marked_tooltip(Tooltip::text(TIP_TEXT)))
            .into_any_element()
    });
}

#[gpui::test]
fn radio_group_tooltip_shows_on_hover(cx: &mut TestAppContext) {
    assert_tooltip_shows_on_hover(cx, "RG-TIP", || {
        RadioGroup::new("rg-tip", "Mode")
            .show_label(false)
            .option("rg-tip-auto", "Auto")
            .selected(Some(0))
            .on_change(|_, _, _| {})
            .tooltip(marked_tooltip(Tooltip::text(TIP_TEXT)))
            .into_any_element()
    });
}

#[gpui::test]
fn slider_tooltip_shows_on_hover(cx: &mut TestAppContext) {
    assert_tooltip_shows_on_hover(cx, "SL-TIP", || {
        div()
            .w(px(240.))
            .child(
                Slider::new("sl-tip", "Volume", 50.)
                    .on_change(|_, _, _| {})
                    .tooltip(marked_tooltip(Tooltip::text(TIP_TEXT))),
            )
            .into_any_element()
    });
}

#[gpui::test]
fn switch_tooltip_shows_on_hover(cx: &mut TestAppContext) {
    assert_tooltip_shows_on_hover(cx, "SW-TIP", || {
        Switch::new("sw-tip", "Alerts", false)
            .on_toggle(|_, _, _| {})
            .tooltip(marked_tooltip(Tooltip::text(TIP_TEXT)))
            .into_any_element()
    });
}

#[gpui::test]
fn dropdown_tooltip_shows_on_hover(cx: &mut TestAppContext) {
    assert_tooltip_shows_on_hover(cx, "DD-TIP", || {
        Dropdown::new(
            "dd-tip",
            "Sort",
            vec!["Name".into(), "Date".into()],
            Some(0),
        )
        .on_select(|_, _, _| {})
        .tooltip(marked_tooltip(Tooltip::text(TIP_TEXT)))
        .into_any_element()
    });
}

#[gpui::test]
fn button_tooltip_shows_on_hover(cx: &mut TestAppContext) {
    assert_tooltip_shows_on_hover(cx, "BT-TIP", || {
        Button::new("bt-tip", "Save")
            .on_click(|_, _| {})
            .tooltip(marked_tooltip(Tooltip::text(TIP_TEXT)))
            .into_any_element()
    });
}

#[gpui::test]
fn icon_button_tooltip_shows_on_hover(cx: &mut TestAppContext) {
    assert_tooltip_shows_on_hover(cx, "IB-TIP", || {
        IconButton::new("ib-tip", IconName::Copy)
            .aria_label("Copy")
            .on_click(|_, _| {})
            .tooltip(marked_tooltip(Tooltip::text(TIP_TEXT)))
            .into_any_element()
    });
}

#[gpui::test]
fn tab_tooltip_shows_on_hover(cx: &mut TestAppContext) {
    let mut visual = open_host(cx, move |_, _| {
        TabBar::new("tabs-tip")
            .tabs(vec![
                Tab::new("tab-tip", "General")
                    .selected(true)
                    .debug_selectors("TAB-TIP", "TAB-TIP-CLOSE")
                    .on_click(|_, _| {})
                    .tooltip(marked_tooltip(Tooltip::text(TIP_TEXT))),
            ])
            .into_any_element()
    });
    let tip = shown_tip_over(&mut visual, "TAB-TIP");
    assert!(
        tip.size.width > px(0.) && tip.size.height > px(0.),
        "TAB-TIP: tooltip must have positive bounds, got {tip:?}"
    );
    visual.simulate_mouse_move(point(px(4.), px(4.)), None, Modifiers::default());
    draw_a_frame(&mut visual);
    assert!(
        visual.debug_bounds(TIP).is_none(),
        "TAB-TIP: tooltip must hide when the pointer leaves"
    );
}

// ---------------------------------------------------------------------------
// Form scenario
// ---------------------------------------------------------------------------

#[gpui::test]
fn a_form_focuses_its_first_invalid_control(cx: &mut TestAppContext) {
    let first = cx.update(|cx| cx.focus_handle().tab_stop(true));
    let second = cx.update(|cx| cx.focus_handle().tab_stop(true));
    let third = cx.update(|cx| cx.focus_handle().tab_stop(true));
    let fields = [
        (first.clone(), None::<SharedString>, false),
        (
            second.clone(),
            Some(SharedString::from("Pick a mode")),
            true,
        ),
        (third.clone(), Some(SharedString::from("Too high")), true),
    ];

    let (h1, h2, h3) = (first.clone(), second.clone(), third.clone());
    let (_, d2, _) = fields[1].clone();
    let (_, d3, _) = fields[2].clone();
    let mut visual = open_host(cx, move |_, _| {
        v_flex()
            .w(px(280.))
            .gap_3()
            .child(
                Checkbox::new("form-first", "Terms", CheckState::Checked)
                    .on_change(|_, _, _| {})
                    .with_focus_handle(h1.clone())
                    .field_accessibility(None, false),
            )
            .child(
                RadioGroup::new("form-second", "Mode")
                    .option("form-second-auto", "Auto")
                    .option("form-second-manual", "Manual")
                    .selected(Some(0))
                    .on_change(|_, _, _| {})
                    .with_focus_handle(h2.clone())
                    .field_accessibility(d2.clone(), true),
            )
            .child(
                Slider::new("form-third", "Volume", 100.)
                    .on_change(|_, _, _| {})
                    .with_focus_handle(h3.clone())
                    .field_accessibility(d3.clone(), true),
            )
            .into_any_element()
    });

    let first_invalid = fields
        .iter()
        .find_map(|(handle, _, invalid)| invalid.then_some(handle.clone()))
        .expect("form has invalid controls");
    visual.update(|window, cx| first_invalid.focus(window, cx));
    settle_frames(&mut visual);

    let (first_focused, second_focused, third_focused, active) = visual.update(|window, cx| {
        (
            first.is_focused(window),
            second.is_focused(window),
            third.is_focused(window),
            window.focused(cx),
        )
    });
    assert!(!first_focused, "valid first control must not be focused");
    assert!(
        second_focused,
        "second control (first invalid) must be focused"
    );
    assert!(!third_focused, "third invalid control must not be focused");
    assert_eq!(active, Some(second));

    let tree = a11y::draw_tree(&mut visual);
    let root = a11y::root_id(&tree);
    let (_, first_node) = a11y::find_in(&tree, root, Role::CheckBox, "Terms");
    let (_, second_node) = a11y::find_in(&tree, root, Role::RadioGroup, "Mode");
    let (_, third_node) = a11y::find_in(&tree, root, Role::Slider, "Volume");
    assert_eq!(first_node.invalid(), None);
    assert_eq!(second_node.invalid(), Some(Invalid::True));
    assert_eq!(second_node.description(), Some("Pick a mode"));
    assert_eq!(third_node.invalid(), Some(Invalid::True));
    assert_eq!(third_node.description(), Some("Too high"));
}
