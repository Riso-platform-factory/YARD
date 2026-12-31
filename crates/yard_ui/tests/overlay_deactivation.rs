#[allow(dead_code)]
#[path = "support/menu.rs"]
mod support;

use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, Modifiers, ParentElement, Render, Styled, TestAppContext,
    VisualTestContext, Window, div, point, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use support::{Card, Fixture, button, popover, target};
use yard_ui::{Dropdown, Menu, Popover, TextInput};

const NORMAL_SIZE: gpui::Size<gpui::Pixels> = size(px(430.), px(260.));
const NO_ROOM_SIZE: gpui::Size<gpui::Pixels> = size(px(16.), px(16.));

struct InputCard {
    focus: FocusHandle,
    input: Entity<TextInput>,
}

impl EventEmitter<DismissEvent> for InputCard {}

impl Focusable for InputCard {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for InputCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("input-popover-card")
            .debug_selector(|| "input-popover-card".into())
            .track_focus(&self.focus)
            .p(px(8.))
            .w(px(220.))
            .child(self.input.clone())
    }
}

fn next_frame(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
}

fn settle_frames(visual: &mut VisualTestContext, count: usize) {
    for _ in 0..count {
        next_frame(visual);
    }
}

fn draw_only(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn is_active(visual: &mut VisualTestContext) -> bool {
    visual.update(|window, _| window.is_window_active())
}

fn focused(visual: &mut VisualTestContext) -> Option<FocusHandle> {
    visual.update(|window, cx| window.focused(cx))
}

fn activate(visual: &mut VisualTestContext) {
    visual.update(|window, _| window.activate_window());
    next_frame(visual);
}

fn init_with_text_keys(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
    });
}

fn open_input_popover_fixture(
    cx: &mut TestAppContext,
) -> (Fixture, Rc<RefCell<Option<Entity<InputCard>>>>) {
    init_with_text_keys(cx);
    let card_slot: Rc<RefCell<Option<Entity<InputCard>>>> = Rc::default();
    let captured = card_slot.clone();
    let fixture = Fixture::open(cx, move |host, _, _| {
        let captured = captured.clone();
        div()
            .size_full()
            .relative()
            .child(target(host, "Archive"))
            .child(
                div()
                    .absolute()
                    .top(px(12.))
                    .left(px(12.))
                    .debug_selector(|| "input-popover-trigger".into())
                    .child(Popover::new(
                        "input-popover",
                        yard_ui::Button::new("input-popover-button", "Preview"),
                        move |window, cx| {
                            let entity = cx.new(|cx| {
                                let input = cx.new(|cx| TextInput::new(window, cx));
                                let focus = input.focus_handle(cx);
                                focus.focus(window, cx);
                                InputCard {
                                    focus: cx.focus_handle(),
                                    input,
                                }
                            });
                            *captured.borrow_mut() = Some(entity.clone());
                            entity
                        },
                    )),
            )
            .into_any_element()
    });
    (fixture, card_slot)
}

fn open_dropdown_fixture(cx: &mut TestAppContext, chosen: Rc<Cell<Option<usize>>>) -> Fixture {
    Fixture::open(cx, move |host, _, _| {
        let chosen = chosen.clone();
        div()
            .size_full()
            .relative()
            .child(target(host, "Archive"))
            .child(
                div()
                    .absolute()
                    .top(px(12.))
                    .left(px(12.))
                    .debug_selector(|| "dropdown-host".into())
                    .child(
                        Dropdown::new(
                            "sort-dropdown",
                            "Sort",
                            vec!["Name".into(), "Date".into()],
                            Some(0),
                        )
                        .on_select(move |index, _, _| chosen.set(Some(index))),
                    ),
            )
            .into_any_element()
    })
}

#[gpui::test]
fn inactive_window_closes_context_menu_and_submenu_and_restores_focus(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |host, _, _| target(host, "Archive").into_any_element());
    let origin = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    assert!(is_active(&mut fixture.visual));

    fixture.key("shift-f10");
    fixture.key("end");
    fixture.key("up");
    fixture.key("right");
    fixture.bounds("menu-surface");
    fixture.bounds("menu-submenu");
    assert_ne!(focused(&mut fixture.visual), Some(origin.clone()));

    fixture.visual.deactivate_window();
    next_frame(&mut fixture.visual);

    assert!(
        !is_active(&mut fixture.visual),
        "closing the menu must not activate the window"
    );
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "context menu must close when its window becomes inactive"
    );
    assert!(
        fixture.visual.debug_bounds("menu-submenu").is_none(),
        "submenu must close when its window becomes inactive"
    );
    assert!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().is_empty()),
        "closing on deactivation must not run any menu item"
    );
    assert_eq!(
        focused(&mut fixture.visual),
        Some(origin),
        "focus must return to the element focused before the menu opened"
    );

    activate(&mut fixture.visual);
    assert!(is_active(&mut fixture.visual));
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "reactivating the window must not reopen the closed menu"
    );
    assert!(
        fixture.visual.debug_bounds("menu-submenu").is_none(),
        "reactivating the window must not reopen the closed submenu"
    );
    fixture.key("f2");
    assert_eq!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().clone()),
        ["rename"],
        "key pressed after reactivation must reach the restored target"
    );
}

#[gpui::test]
fn inactive_window_closes_menu_button_menu_and_restores_focus(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |host, _, _| {
        div()
            .size_full()
            .relative()
            .child(target(host, "Archive"))
            .child(button(host))
            .into_any_element()
    });
    let origin = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    assert_eq!(focused(&mut fixture.visual), Some(origin.clone()));

    fixture.click("menu-button-host");
    fixture.bounds("menu-surface");
    assert_ne!(focused(&mut fixture.visual), Some(origin.clone()));

    fixture.visual.deactivate_window();
    next_frame(&mut fixture.visual);

    assert!(
        !is_active(&mut fixture.visual),
        "closing the menu button menu must not activate the window"
    );
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "menu button menu must close when its window becomes inactive"
    );
    assert!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().is_empty()),
        "closing on deactivation must not run any menu button item"
    );
    assert_eq!(
        focused(&mut fixture.visual),
        Some(origin),
        "focus must return to the element focused before the menu button opened"
    );

    activate(&mut fixture.visual);
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "reactivating must not reopen the closed menu button menu"
    );
    fixture.key("f2");
    assert_eq!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().clone()),
        ["rename"],
        "key pressed after reactivation must reach the restored target"
    );
}

#[gpui::test]
fn inactive_window_closes_dropdown_and_restores_focus(cx: &mut TestAppContext) {
    let chosen = Rc::new(Cell::new(None));
    let mut fixture = open_dropdown_fixture(cx, chosen.clone());
    let origin = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    assert_eq!(focused(&mut fixture.visual), Some(origin.clone()));

    fixture.click("dropdown-host");
    settle_frames(&mut fixture.visual, 3);
    fixture.bounds("menu-surface");
    assert_ne!(focused(&mut fixture.visual), Some(origin.clone()));
    assert_eq!(chosen.get(), None);

    fixture.visual.deactivate_window();
    next_frame(&mut fixture.visual);

    assert!(
        !is_active(&mut fixture.visual),
        "closing the dropdown must not activate the window"
    );
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "dropdown must close when its window becomes inactive"
    );
    assert_eq!(
        chosen.get(),
        None,
        "closing the dropdown on deactivation must not select an option"
    );
    assert_eq!(
        focused(&mut fixture.visual),
        Some(origin),
        "focus must return to the element focused before the dropdown opened"
    );

    activate(&mut fixture.visual);
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "reactivating must not reopen the closed dropdown"
    );
    assert_eq!(chosen.get(), None);
    fixture.key("f2");
    assert_eq!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().clone()),
        ["rename"],
        "key pressed after reactivation must reach the restored target"
    );
}

#[gpui::test]
fn inactive_window_leaves_second_window_menu_untouched(cx: &mut TestAppContext) {
    let mut first = Fixture::open(cx, |host, _, _| target(host, "Archive").into_any_element());
    let second_window = cx.open_window(NORMAL_SIZE, |_, cx| {
        struct SecondHost {
            root: FocusHandle,
        }
        impl Render for SecondHost {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .relative()
                    .track_focus(&self.root)
                    .child(yard_ui::render_menu_overlay(&self.root, window, cx))
            }
        }
        SecondHost {
            root: cx.focus_handle(),
        }
    });
    let mut second = VisualTestContext::from_window(second_window.into(), cx);
    next_frame(&mut second);
    // Keep the first window active and open a menu in the second (inactive) window.
    activate(&mut first.visual);
    assert!(is_active(&mut first.visual));
    assert!(!is_active(&mut second));

    second.update(|window, cx| {
        Menu::new("second-window-menu")
            .entry("Still open", |_, _| {})
            .open(window, cx, point(px(40.), px(40.)));
    });
    next_frame(&mut second);
    second
        .debug_bounds("menu-surface")
        .expect("second window menu open");

    first.key("shift-f10");
    first.bounds("menu-surface");

    first.visual.deactivate_window();
    next_frame(&mut first.visual);
    next_frame(&mut second);

    assert!(
        first.visual.debug_bounds("menu-surface").is_none(),
        "first window menu must close when first window becomes inactive"
    );
    assert!(
        second.debug_bounds("menu-surface").is_some(),
        "second window menu must stay untouched when first window becomes inactive"
    );
}

#[gpui::test]
fn inactive_window_keeps_popover_with_typed_text_and_focus(cx: &mut TestAppContext) {
    let (mut fixture, card_slot) = open_input_popover_fixture(cx);
    fixture.click("input-popover-trigger");
    fixture.key("escape");
    let trigger_focus = focused(&mut fixture.visual).expect("popover trigger focused");

    fixture.click("input-popover-trigger");
    fixture.bounds("input-popover-card");
    let card = card_slot.borrow().clone().expect("input card created");
    let input = card.read_with(&fixture.visual, |card, _| card.input.clone());
    let input_focus = input.read_with(&fixture.visual, |input, cx| input.focus_handle(cx));
    assert_eq!(focused(&mut fixture.visual), Some(input_focus.clone()));

    fixture.visual.simulate_input("hello");
    next_frame(&mut fixture.visual);
    assert_eq!(
        input.read_with(&fixture.visual, |input, _| input.text().to_owned()),
        "hello"
    );

    fixture.visual.deactivate_window();
    next_frame(&mut fixture.visual);

    assert!(!is_active(&mut fixture.visual));
    assert!(
        fixture.visual.debug_bounds("input-popover-card").is_some(),
        "popover must stay open and drawn when its window becomes inactive"
    );
    assert_eq!(
        input.read_with(&fixture.visual, |input, _| input.text().to_owned()),
        "hello",
        "popover text field must keep its typed text while inactive"
    );
    assert_eq!(
        focused(&mut fixture.visual),
        Some(input_focus.clone()),
        "popover text field must keep its focus while inactive"
    );

    activate(&mut fixture.visual);
    fixture.visual.simulate_input(" world");
    next_frame(&mut fixture.visual);
    assert_eq!(
        input.read_with(&fixture.visual, |input, _| input.text().to_owned()),
        "hello world",
        "typing after reactivation must continue in the same field"
    );

    fixture.key("escape");
    assert!(
        fixture.visual.debug_bounds("input-popover-card").is_none(),
        "escape must close the popover after reactivation"
    );
    assert_eq!(
        focused(&mut fixture.visual),
        Some(trigger_focus),
        "escape must return focus to the popover trigger"
    );
}

#[gpui::test]
fn inactive_window_closes_context_menu_above_popover_but_keeps_popover_and_text_focus(
    cx: &mut TestAppContext,
) {
    let (mut fixture, card_slot) = open_input_popover_fixture(cx);
    fixture.click("input-popover-trigger");
    fixture.bounds("input-popover-card");
    let card = card_slot.borrow().clone().expect("input card created");
    let input = card.read_with(&fixture.visual, |card, _| card.input.clone());
    let input_focus = input.read_with(&fixture.visual, |input, cx| input.focus_handle(cx));
    fixture.visual.simulate_input("hello");
    next_frame(&mut fixture.visual);
    assert_eq!(focused(&mut fixture.visual), Some(input_focus.clone()));

    fixture.key("shift-f10");
    fixture.bounds("menu-surface");
    fixture.bounds("input-popover-card");

    fixture.visual.deactivate_window();
    next_frame(&mut fixture.visual);

    assert!(!is_active(&mut fixture.visual));
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "context menu above popover must close when window becomes inactive"
    );
    assert!(
        fixture.visual.debug_bounds("input-popover-card").is_some(),
        "popover under context menu must stay open when window becomes inactive"
    );
    assert_eq!(
        input.read_with(&fixture.visual, |input, _| input.text().to_owned()),
        "hello"
    );
    assert_eq!(
        focused(&mut fixture.visual),
        Some(input_focus),
        "focus must return into the popover text field"
    );
}

#[gpui::test]
fn menu_opened_while_inactive_stays_until_window_was_active_and_left(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |host, _, _| target(host, "Archive").into_any_element());
    fixture.visual.deactivate_window();
    next_frame(&mut fixture.visual);
    assert!(!is_active(&mut fixture.visual));

    fixture.visual.update(|window, cx| {
        Menu::new("inactive-menu").entry("Item", |_, _| {}).open(
            window,
            cx,
            point(px(40.), px(40.)),
        );
    });
    settle_frames(&mut fixture.visual, 3);
    assert!(!is_active(&mut fixture.visual));
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_some(),
        "menu opened while window is inactive must stay open until activated and left"
    );

    activate(&mut fixture.visual);
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_some(),
        "activating the window must keep the menu open"
    );

    fixture.visual.deactivate_window();
    next_frame(&mut fixture.visual);
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "deactivating after the window was active must close the menu"
    );
}

#[gpui::test]
fn popover_opened_while_inactive_stays_across_activation_and_deactivation(cx: &mut TestAppContext) {
    let card = Rc::new(RefCell::new(None));
    let mut fixture = Fixture::open(cx, move |_, _, _| popover(card.clone()).into_any_element());
    fixture.visual.deactivate_window();
    next_frame(&mut fixture.visual);
    assert!(!is_active(&mut fixture.visual));

    fixture.click("popover-trigger-host");
    assert!(!is_active(&mut fixture.visual));
    settle_frames(&mut fixture.visual, 3);
    assert!(
        fixture.visual.debug_bounds("popover-card").is_some(),
        "popover opened while inactive must stay open"
    );

    activate(&mut fixture.visual);
    assert!(
        fixture.visual.debug_bounds("popover-card").is_some(),
        "popover must stay open when activated"
    );

    fixture.visual.deactivate_window();
    next_frame(&mut fixture.visual);
    assert!(
        fixture.visual.debug_bounds("popover-card").is_some(),
        "popover must stay open when deactivated again"
    );
}

#[gpui::test]
fn focus_moving_elsewhere_closes_each_overlay_and_keeps_new_focus(cx: &mut TestAppContext) {
    let chosen = Rc::new(Cell::new(None));
    let card = Rc::new(RefCell::new(None));
    let mut fixture = Fixture::open(cx, move |host, _, _| {
        let chosen = chosen.clone();
        div()
            .size_full()
            .relative()
            .child(target(host, "Archive"))
            .child(button(host))
            .child(popover(card.clone()))
            .child(
                div()
                    .absolute()
                    .top(px(120.))
                    .left(px(35.))
                    .debug_selector(|| "dropdown-host".into())
                    .child(
                        Dropdown::new(
                            "sort-dropdown",
                            "Sort",
                            vec!["Name".into(), "Date".into()],
                            Some(0),
                        )
                        .on_select(move |index, _, _| chosen.set(Some(index))),
                    ),
            )
            .into_any_element()
    });
    let (target_focus, outside) = fixture.root.read_with(&fixture.visual, |host, _| {
        (host.target.clone(), host.outside.clone())
    });

    // Context menu
    fixture.focus(&target_focus);
    fixture.key("shift-f10");
    fixture.bounds("menu-surface");
    fixture.focus(&outside);
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "context menu must close when focus moves elsewhere"
    );
    assert_eq!(focused(&mut fixture.visual), Some(outside.clone()));

    // Menu button menu
    fixture.click("menu-button-host");
    fixture.bounds("menu-surface");
    fixture.focus(&outside);
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "menu button menu must close when focus moves elsewhere"
    );
    assert_eq!(focused(&mut fixture.visual), Some(outside.clone()));

    // Dropdown
    fixture.click("dropdown-host");
    settle_frames(&mut fixture.visual, 3);
    fixture.bounds("menu-surface");
    fixture.focus(&outside);
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "dropdown must close when focus moves elsewhere"
    );
    assert_eq!(focused(&mut fixture.visual), Some(outside.clone()));

    // Popover
    fixture.click("popover-trigger-host");
    fixture.bounds("popover-card");
    fixture.focus(&outside);
    assert!(
        fixture.visual.debug_bounds("popover-card").is_none(),
        "popover must close when focus moves elsewhere"
    );
    assert_eq!(focused(&mut fixture.visual), Some(outside));
}

#[gpui::test]
fn popover_stays_when_trigger_focused_by_pointer_or_context_menu_above(cx: &mut TestAppContext) {
    let (mut fixture, card_slot) = open_input_popover_fixture(cx);
    // Establish the trigger's focus handle via click + escape so pointer input state is recorded.
    fixture.click("input-popover-trigger");
    fixture.key("escape");
    let trigger_focus = focused(&mut fixture.visual).expect("popover trigger focused");

    // Pointer-focused trigger exception: popover stays open while trigger is focused by pointer.
    fixture.click("input-popover-trigger");
    fixture.bounds("input-popover-card");
    assert!(
        !fixture
            .visual
            .update(|window, _| window.last_input_was_keyboard()),
        "precondition: opening by click keeps pointer input state"
    );
    fixture.visual.update(|window, cx| {
        trigger_focus.focus(window, cx);
    });
    settle_frames(&mut fixture.visual, 3);
    assert_eq!(focused(&mut fixture.visual), Some(trigger_focus));
    assert!(
        fixture.visual.debug_bounds("input-popover-card").is_some(),
        "popover must stay open while its trigger is focused by pointer"
    );

    // Context menu above popover exception: popover stays open while menu holds focus.
    let card = card_slot.borrow().clone().expect("input card created");
    let input_focus = card.read_with(&fixture.visual, |card, cx| card.input.focus_handle(cx));
    fixture.focus(&input_focus);
    fixture.key("shift-f10");
    fixture.bounds("menu-surface");
    settle_frames(&mut fixture.visual, 2);
    assert!(
        fixture.visual.debug_bounds("input-popover-card").is_some(),
        "popover must stay open while a context menu is open above it"
    );
    assert_ne!(focused(&mut fixture.visual), Some(input_focus));
}

#[gpui::test]
fn same_update_focus_change_closes_overlay_after_first_frames(cx: &mut TestAppContext) {
    // 1. Menu
    let mut fixture = Fixture::open(cx, |host, _, _| target(host, "Archive").into_any_element());
    let outside = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.outside.clone());
    fixture.visual.update(|window, cx| {
        Menu::new("same-update-menu").entry("Item", |_, _| {}).open(
            window,
            cx,
            point(px(40.), px(40.)),
        );
        outside.focus(window, cx);
    });
    settle_frames(&mut fixture.visual, 2);
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "menu must close after its first frames when focus was taken in the same update"
    );
    assert_eq!(
        focused(&mut fixture.visual),
        Some(outside.clone()),
        "focus must stay with the element that took it"
    );

    // 2. Popover
    let mut fixture = Fixture::open(cx, move |host, _, _| {
        let outside = host.outside.clone();
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .absolute()
                    .top(px(12.))
                    .left(px(12.))
                    .debug_selector(|| "steal-popover-trigger".into())
                    .child(Popover::new(
                        "steal-popover",
                        yard_ui::Button::new("steal-popover-btn", "Preview"),
                        move |window, cx| {
                            let entity = cx.new(|cx| Card(cx.focus_handle()));
                            outside.focus(window, cx);
                            entity
                        },
                    )),
            )
            .into_any_element()
    });
    let outside = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.outside.clone());
    fixture.click("steal-popover-trigger");
    settle_frames(&mut fixture.visual, 2);
    assert!(
        fixture.visual.debug_bounds("popover-card").is_none(),
        "popover must close after its first frames when focus was taken in the same update"
    );
    assert_eq!(
        focused(&mut fixture.visual),
        Some(outside),
        "focus must stay with the element that took it from popover"
    );

    // 3. Dropdown
    let chosen = Rc::new(Cell::new(None));
    let mut fixture = open_dropdown_fixture(cx, chosen);
    let outside = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.outside.clone());
    let trigger = fixture.bounds("dropdown-host").center();
    fixture.visual.update(|window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                button: gpui::MouseButton::Left,
                position: trigger,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                button: gpui::MouseButton::Left,
                position: trigger,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
            cx,
        );
        outside.focus(window, cx);
    });
    settle_frames(&mut fixture.visual, 3);
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "dropdown must close after its first frames when focus was taken in the same update"
    );
    assert_eq!(
        focused(&mut fixture.visual),
        Some(outside),
        "focus must stay with the element that took it from dropdown"
    );
}

#[gpui::test]
fn no_room_closes_menu_popover_and_submenu_and_grow_does_not_reopen(cx: &mut TestAppContext) {
    // 1. Menu
    let ran = Rc::new(Cell::new(false));
    let ran_flag = ran.clone();
    let mut fixture = Fixture::open(cx, |host, _, _| target(host, "Archive").into_any_element());
    let origin = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    fixture.visual.update(move |window, cx| {
        let ran = ran_flag.clone();
        Menu::new("no-room-menu")
            .entry("Run me", move |_, _| ran.set(true))
            .open(window, cx, point(px(40.), px(40.)));
    });
    next_frame(&mut fixture.visual);
    fixture.bounds("menu-surface");

    fixture.visual.simulate_resize(NO_ROOM_SIZE);
    settle_frames(&mut fixture.visual, 2);
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "menu must close when window has no room"
    );
    assert_eq!(
        focused(&mut fixture.visual),
        Some(origin),
        "closing menu for no-room must restore focus as with escape"
    );
    fixture.key("enter");
    assert!(
        !ran.get(),
        "enter after no-room close must not run a row of the closed menu"
    );

    fixture.visual.simulate_resize(NORMAL_SIZE);
    settle_frames(&mut fixture.visual, 2);
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "growing the window back must not reopen the closed menu"
    );

    // 2. Popover
    let card = Rc::new(RefCell::new(None));
    let mut fixture = Fixture::open(cx, move |_, _, _| popover(card.clone()).into_any_element());
    fixture.click("popover-trigger-host");
    fixture.key("escape");
    let trigger_focus = focused(&mut fixture.visual).expect("popover trigger focused");

    fixture.click("popover-trigger-host");
    fixture.bounds("popover-card");
    fixture.visual.simulate_resize(NO_ROOM_SIZE);
    settle_frames(&mut fixture.visual, 2);
    assert!(
        fixture.visual.debug_bounds("popover-card").is_none(),
        "popover must close when window has no room"
    );
    assert_eq!(
        focused(&mut fixture.visual),
        Some(trigger_focus),
        "closing popover for no-room must restore focus to its trigger"
    );

    fixture.visual.simulate_resize(NORMAL_SIZE);
    settle_frames(&mut fixture.visual, 2);
    assert!(
        fixture.visual.debug_bounds("popover-card").is_none(),
        "growing the window back must not reopen the closed popover"
    );

    // 3. Menu with open submenu
    let mut fixture = Fixture::open(cx, |host, _, _| target(host, "Archive").into_any_element());
    let origin = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    fixture.key("shift-f10");
    fixture.key("end");
    fixture.key("up");
    fixture.key("right");
    fixture.bounds("menu-surface");
    fixture.bounds("menu-submenu");

    fixture.visual.simulate_resize(NO_ROOM_SIZE);
    settle_frames(&mut fixture.visual, 2);
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "menu with open submenu must close when window has no room"
    );
    assert!(
        fixture.visual.debug_bounds("menu-submenu").is_none(),
        "submenu must close when window has no room"
    );
    assert_eq!(
        focused(&mut fixture.visual),
        Some(origin),
        "closing menu with open submenu for no-room must restore focus as with escape"
    );
    fixture.key("enter");
    assert!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().is_empty()),
        "enter after no-room close must not run a submenu row"
    );

    fixture.visual.simulate_resize(NORMAL_SIZE);
    settle_frames(&mut fixture.visual, 2);
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "growing back must not reopen the menu"
    );
    assert!(
        fixture.visual.debug_bounds("menu-submenu").is_none(),
        "growing back must not reopen the submenu"
    );
}

#[gpui::test]
fn rendering_repeatedly_keeps_every_overlay_open(cx: &mut TestAppContext) {
    let chosen = Rc::new(Cell::new(None));
    let card = Rc::new(RefCell::new(None));
    let mut fixture = Fixture::open(cx, move |host, _, _| {
        let chosen = chosen.clone();
        div()
            .size_full()
            .relative()
            .child(target(host, "Archive"))
            .child(button(host))
            .child(popover(card.clone()))
            .child(
                div()
                    .absolute()
                    .top(px(120.))
                    .left(px(35.))
                    .debug_selector(|| "dropdown-host".into())
                    .child(
                        Dropdown::new(
                            "sort-dropdown",
                            "Sort",
                            vec!["Name".into(), "Date".into()],
                            Some(0),
                        )
                        .on_select(move |index, _, _| chosen.set(Some(index))),
                    ),
            )
            .into_any_element()
    });
    let target_focus = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());

    // Context menu with submenu
    fixture.focus(&target_focus);
    fixture.key("shift-f10");
    fixture.key("end");
    fixture.key("up");
    fixture.key("right");
    for _ in 0..5 {
        draw_only(&mut fixture.visual);
    }
    fixture.bounds("menu-surface");
    fixture.bounds("menu-submenu");
    fixture.key("escape");
    fixture.key("escape");

    // Menu button menu
    fixture.click("menu-button-host");
    for _ in 0..5 {
        draw_only(&mut fixture.visual);
    }
    fixture.bounds("menu-surface");
    fixture.key("escape");

    // Dropdown
    fixture.click("dropdown-host");
    settle_frames(&mut fixture.visual, 3);
    for _ in 0..5 {
        draw_only(&mut fixture.visual);
    }
    fixture.bounds("menu-surface");
    fixture.key("escape");

    // Popover
    fixture.click("popover-trigger-host");
    for _ in 0..5 {
        draw_only(&mut fixture.visual);
    }
    fixture.bounds("popover-card");
}
