//! Production accessibility tests for `yard_ui::IconButton` compared directly
//! against `yard_ui::Button` (no `dev` feature required).

use gpui::{
    Context, FocusHandle, InteractiveElement, IntoElement, KeyBinding, KeyUpEvent, Keystroke,
    Modifiers, MouseButton, ParentElement, Render, Styled, TestAppContext, VisualTestContext,
    Window,
    accesskit::{Action, Node, Role, TreeUpdate},
    div, px, size,
};
use std::{cell::Cell, rc::Rc};
use yard_ui::{
    Button, IconButton, IconName, debug_enable_production_a11y, debug_production_a11y_snapshot,
    v_flex,
};

type Counter = Rc<Cell<u32>>;

gpui::actions!(icon_button_a11y_tests, [NextStop]);

const ALL_ACTIONS: [Action; 22] = [
    Action::Click,
    Action::Focus,
    Action::Blur,
    Action::Collapse,
    Action::Expand,
    Action::CustomAction,
    Action::Decrement,
    Action::Increment,
    Action::HideTooltip,
    Action::ShowTooltip,
    Action::ReplaceSelectedText,
    Action::ScrollDown,
    Action::ScrollLeft,
    Action::ScrollRight,
    Action::ScrollUp,
    Action::ScrollIntoView,
    Action::ScrollToPoint,
    Action::SetScrollOffset,
    Action::SetTextSelection,
    Action::SetSequentialFocusNavigationStartingPoint,
    Action::SetValue,
    Action::ShowContextMenu,
];

fn supported_actions(node: &Node) -> Vec<Action> {
    ALL_ACTIONS
        .into_iter()
        .filter(|&action| node.supports_action(action))
        .collect()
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

fn settle_scheduled(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..16 {
        let ran = visual.update(|window, cx| window.simulate_next_frame(cx));
        visual.run_until_parked();
        if ran == 0 {
            break;
        }
    }
}

fn init_app(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        cx.bind_keys([KeyBinding::new("tab", NextStop, Some("IconButtonA11yHost"))]);
    });
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap_or_else(|err| panic!("invalid keystroke {key:?}: {err}"))
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    settle_scheduled(visual);
}

struct ComparisonHost {
    root: FocusHandle,
    before: FocusHandle,
    after: FocusHandle,
    btn_clicks: Counter,
    icon_clicks: Counter,
    disabled_btn_clicks: Counter,
    disabled_icon_clicks: Counter,
}

impl Render for ComparisonHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let btn_clicks = self.btn_clicks.clone();
        let icon_clicks = self.icon_clicks.clone();
        let disabled_btn_clicks = self.disabled_btn_clicks.clone();
        let disabled_icon_clicks = self.disabled_icon_clicks.clone();
        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .items_start()
            .key_context("IconButtonA11yHost")
            .track_focus(&self.root)
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .child(div().id("before").track_focus(&self.before).h(px(12.)))
            .child(div().debug_selector(|| "enabled-btn".into()).child(
                Button::new("btn-enabled", "Save").on_click(move |_, _| {
                    btn_clicks.set(btn_clicks.get() + 1);
                }),
            ))
            .child(
                div().debug_selector(|| "enabled-icon".into()).child(
                    IconButton::new("icon-enabled", IconName::Copy)
                        .aria_label("Copy")
                        .on_click(move |_, _| {
                            icon_clicks.set(icon_clicks.get() + 1);
                        }),
                ),
            )
            .child(
                div().debug_selector(|| "disabled-btn".into()).child(
                    Button::new("btn-disabled", "Disabled save")
                        .disabled(true)
                        .on_click(move |_, _| {
                            disabled_btn_clicks.set(disabled_btn_clicks.get() + 1);
                        }),
                ),
            )
            .child(
                div().debug_selector(|| "disabled-icon".into()).child(
                    IconButton::new("icon-disabled", IconName::Copy)
                        .aria_label("Disabled copy")
                        .disabled(true)
                        .on_click(move |_, _| {
                            disabled_icon_clicks.set(disabled_icon_clicks.get() + 1);
                        }),
                ),
            )
            .child(Button::new("btn-plain", "Plain"))
            .child(IconButton::new("icon-plain", IconName::Info).aria_label("Plain icon"))
            .child(Button::new("btn-plain-disabled", "Disabled plain").disabled(true))
            .child(
                IconButton::new("icon-plain-disabled", IconName::Info)
                    .aria_label("Disabled plain icon")
                    .disabled(true),
            )
            .child(div().id("after").track_focus(&self.after).h(px(12.)))
    }
}

struct Fixture {
    visual: VisualTestContext,
    before: FocusHandle,
    after: FocusHandle,
    btn_clicks: Counter,
    icon_clicks: Counter,
    disabled_btn_clicks: Counter,
    disabled_icon_clicks: Counter,
}

impl Fixture {
    fn open(cx: &mut TestAppContext) -> Self {
        init_app(cx);
        let btn_clicks: Counter = Rc::new(Cell::new(0));
        let icon_clicks: Counter = Rc::new(Cell::new(0));
        let disabled_btn_clicks: Counter = Rc::new(Cell::new(0));
        let disabled_icon_clicks: Counter = Rc::new(Cell::new(0));
        let b_c = btn_clicks.clone();
        let i_c = icon_clicks.clone();
        let db_c = disabled_btn_clicks.clone();
        let di_c = disabled_icon_clicks.clone();

        let window = cx.open_window(size(px(480.), px(480.)), move |_, cx| ComparisonHost {
            root: cx.focus_handle(),
            before: cx.focus_handle().tab_stop(true),
            after: cx.focus_handle().tab_stop(true),
            btn_clicks: b_c,
            icon_clicks: i_c,
            disabled_btn_clicks: db_c,
            disabled_icon_clicks: di_c,
        });
        let host = window.root(cx).expect("comparison host");
        let (before, after) =
            host.read_with(cx, |host, _| (host.before.clone(), host.after.clone()));
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            debug_enable_production_a11y(window, cx);
        });
        settle_scheduled(&mut visual);
        Self {
            visual,
            before,
            after,
            btn_clicks,
            icon_clicks,
            disabled_btn_clicks,
            disabled_icon_clicks,
        }
    }

    fn snapshot(&mut self) -> TreeUpdate {
        self.visual
            .update(|window, cx| debug_production_a11y_snapshot(window, cx))
    }

    fn click(&mut self, selector: &'static str) {
        let center = self
            .visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing debug bounds for {selector:?}"))
            .center();
        self.visual
            .simulate_mouse_move(center, None, Modifiers::default());
        self.visual
            .simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
        self.visual
            .simulate_mouse_up(center, MouseButton::Left, Modifiers::default());
        settle_scheduled(&mut self.visual);
    }
}

#[gpui::test]
fn enabled_icon_button_with_on_click_publishes_same_actions_as_enabled_button(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(cx);
    let snap = fixture.snapshot();

    let button = find_button(&snap, "Save");
    let icon = find_button(&snap, "Copy");

    assert!(!button.is_disabled(), "enabled Button must not be disabled");
    assert!(
        !icon.is_disabled(),
        "enabled IconButton must not be disabled"
    );

    let button_actions = supported_actions(button);
    let icon_actions = supported_actions(icon);
    assert!(
        button_actions.contains(&Action::Click) && button_actions.contains(&Action::Focus),
        "enabled Button with on_click must publish Click and Focus: {button_actions:?}"
    );
    assert_eq!(
        icon_actions, button_actions,
        "enabled IconButton with on_click must publish the exact same AccessKit actions as enabled Button"
    );

    // Non-clickable enabled pair must also publish the same actions.
    let plain_button = find_button(&snap, "Plain");
    let plain_icon = find_button(&snap, "Plain icon");
    assert!(!plain_button.is_disabled());
    assert!(!plain_icon.is_disabled());
    assert_eq!(
        supported_actions(plain_icon),
        supported_actions(plain_button),
        "enabled IconButton without on_click must publish the same AccessKit actions as Button without on_click"
    );
}

#[gpui::test]
fn disabled_icon_button_matches_disabled_button_actions_and_keyboard_focus(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(cx);
    let snap = fixture.snapshot();

    // 1. Disabled pair with on_click: both marked disabled, neither supports Click,
    //    and both publish the exact same AccessKit action set.
    let disabled_button = find_button(&snap, "Disabled save");
    let disabled_icon = find_button(&snap, "Disabled copy");

    assert!(
        disabled_button.is_disabled(),
        "disabled Button must be marked disabled"
    );
    assert!(
        disabled_icon.is_disabled(),
        "disabled IconButton must be marked disabled"
    );
    assert!(
        !disabled_button.supports_action(Action::Click),
        "disabled Button must not advertise Action::Click"
    );
    assert!(
        !disabled_icon.supports_action(Action::Click),
        "disabled IconButton must not advertise Action::Click"
    );
    assert_eq!(
        supported_actions(disabled_icon),
        supported_actions(disabled_button),
        "disabled IconButton with on_click must publish the exact same AccessKit actions as disabled Button"
    );

    // 2. Disabled pair without on_click: same action parity and disabled state.
    let disabled_plain_button = find_button(&snap, "Disabled plain");
    let disabled_plain_icon = find_button(&snap, "Disabled plain icon");
    assert!(disabled_plain_button.is_disabled());
    assert!(disabled_plain_icon.is_disabled());
    assert_eq!(
        supported_actions(disabled_plain_icon),
        supported_actions(disabled_plain_button),
        "disabled IconButton without on_click must publish the exact same AccessKit actions as disabled Button"
    );

    // 3. Keyboard Tab navigation visits only the enabled Button and enabled IconButton,
    //    skipping both disabled controls (and non-clickable controls), and Enter/Space
    //    activates the enabled IconButton.
    let before = fixture.before.clone();
    fixture.visual.update(|window, cx| before.focus(window, cx));
    settle_scheduled(&mut fixture.visual);

    press_key(&mut fixture.visual, "tab");
    press_key(&mut fixture.visual, "enter");
    assert_eq!(
        fixture.btn_clicks.get(),
        1,
        "first Tab stop must be the enabled Button"
    );

    press_key(&mut fixture.visual, "tab");
    press_key(&mut fixture.visual, "enter");
    press_key(&mut fixture.visual, "space");
    assert_eq!(
        fixture.icon_clicks.get(),
        2,
        "second Tab stop must be the enabled IconButton handling Enter and Space"
    );

    press_key(&mut fixture.visual, "tab");
    assert_eq!(
        fixture.visual.update(|window, cx| window.focused(cx)),
        Some(fixture.after.clone()),
        "Tab must skip disabled Button, disabled IconButton, and non-clickable controls"
    );

    // 4. Clicking either disabled control must never fire on_click.
    fixture.click("disabled-btn");
    fixture.click("disabled-icon");
    assert_eq!(fixture.disabled_btn_clicks.get(), 0);
    assert_eq!(fixture.disabled_icon_clicks.get(), 0);
}
