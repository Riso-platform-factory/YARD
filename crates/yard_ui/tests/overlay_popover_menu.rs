//! Popover + child menu lifecycle tests for `c5-overlay-close`.
//!
//! Contract (`docs/src/development/context-menu.md` and `stack-6`):
//! - Context menu and Dropdown opened inside a popover sit ABOVE the popover (`underlay`).
//!   - Item runs and moves focus outside: menu closes with `run`, popover closes with `focus-out`
//!     once, focus stays on the target control.
//!   - Item runs and leaves focus alone: menu closes with `run`, popover stays and has focus.
//!   - Tab: menu closes with `tab`, focus returns inside popover, popover stays and has focus.
//!   - Click outside menu, inside popover: menu closes with `outside`, focus stays inside popover,
//!     popover stays and has focus.
//!   - Click outside both: both close (menu with `outside`, popover with `outside`), focus moves to
//!     the clicked control (or away if unfocusable).
//! - MenuButton inside a popover (`context-menu.md:106`, `stack-6:menu.rs:566`, existing test
//!   `menu_button_inside_popover_restores_popover_origin_on_escape`): REPLACES the popover with its
//!   menu (`replaced`) rather than layering above it; closing the menu afterwards restores focus to
//!   the popover's trigger (or keeps focus where the action/click moved it).

#[allow(dead_code)]
#[path = "support/menu.rs"]
mod support;

use gpui::{
    App, AppContext, Context, DismissEvent, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, Modifiers, ParentElement, Render, Role,
    StatefulInteractiveElement, Styled, TestAppContext, VisualTestContext, Window, div, point, px,
    size,
};
use std::{
    cell::Cell,
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Mutex},
};
use support::Fixture;
use tracing::{
    Level, Metadata, Subscriber,
    field::{Field, Visit},
    span,
    subscriber::Interest,
};
use yard_ui::{Button, ContextMenuExt, Dropdown, Menu, MenuButton, Popover};

static TRACE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }
}

#[derive(Debug, Clone)]
struct CloseRecord {
    message: String,
    reason: String,
}

#[derive(Clone, Default)]
struct CloseTrace(Arc<Mutex<Vec<CloseRecord>>>);

impl Subscriber for CloseTrace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }
    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
    fn enter(&self, _: &span::Id) {}
    fn exit(&self, _: &span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        if *event.metadata().level() != Level::DEBUG {
            return;
        }
        let target = event.metadata().target();
        if !target.starts_with("yard_ui") {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let message = fields.0.get("message").cloned().unwrap_or_default();
        let message = message.trim_matches('"').to_owned();
        if matches!(message.as_str(), "closed menu" | "closed popover") {
            let reason = fields
                .0
                .get("reason")
                .map(|v| v.trim_matches('"').to_owned())
                .unwrap_or_default();
            self.0.lock().unwrap().push(CloseRecord { message, reason });
        }
    }
}

impl CloseTrace {
    fn take(&self) -> Vec<(String, String)> {
        self.0
            .lock()
            .unwrap()
            .drain(..)
            .map(|r| (r.message, r.reason))
            .collect()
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

fn focused(visual: &mut VisualTestContext) -> Option<FocusHandle> {
    visual.update(|window, cx| window.focused(cx))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuWay {
    ContextMenu,
    Dropdown,
    MenuButton,
}

struct PopoverContent {
    focus: FocusHandle,
    target_focus: FocusHandle,
    outside: FocusHandle,
    way: MenuWay,
    moves_focus_outside: bool,
    ran: Rc<Cell<usize>>,
}

impl EventEmitter<DismissEvent> for PopoverContent {}

impl Focusable for PopoverContent {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PopoverContent {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let outside = self.outside.clone();
        let moves = self.moves_focus_outside;
        let ran = self.ran.clone();
        let run_action = move |window: &mut Window, cx: &mut App| {
            ran.set(ran.get() + 1);
            if moves {
                outside.focus(window, cx);
            }
        };
        let control = match self.way {
            MenuWay::ContextMenu => {
                let run_action = run_action.clone();
                div()
                    .id("popover-ctx-target")
                    .debug_selector(|| "popover-ctx-target".into())
                    .role(Role::Button)
                    .track_focus(&self.target_focus)
                    .w(px(140.))
                    .h(px(28.))
                    .context_menu(move |menu, _, _| {
                        let run = run_action.clone();
                        menu.entry("Run", move |w, cx| run(w, cx))
                    })
                    .child("Context target")
                    .into_any_element()
            }
            MenuWay::Dropdown => {
                let run_action = run_action.clone();
                div()
                    .debug_selector(|| "popover-dropdown-host".into())
                    .child(
                        Dropdown::new(
                            "popover-dropdown",
                            "Choice",
                            vec!["Run".into(), "Other".into()],
                            Some(0),
                        )
                        .on_select(move |_, w, cx| run_action(w, cx)),
                    )
                    .into_any_element()
            }
            MenuWay::MenuButton => {
                let run_action = run_action.clone();
                div()
                    .debug_selector(|| "popover-menu-button-host".into())
                    .child(
                        MenuButton::new("popover-menu-btn", "Actions").menu(move |_, _| {
                            let run = run_action.clone();
                            Menu::new("popover-btn-menu").entry("Run", move |w, cx| run(w, cx))
                        }),
                    )
                    .into_any_element()
            }
        };
        div()
            .id("popover-menu-card")
            .debug_selector(|| "popover-menu-card".into())
            .track_focus(&self.focus)
            .w(px(260.))
            .h(px(120.))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(control)
            .child(
                div()
                    .id("popover-empty-inside")
                    .debug_selector(|| "popover-empty-inside".into())
                    .flex_1()
                    .w_full()
                    .child("Inside popover"),
            )
    }
}

struct CaseFixture {
    fixture: Fixture,
    card_focus: Rc<std::cell::RefCell<Option<FocusHandle>>>,
    outside: FocusHandle,
    trigger_focus: FocusHandle,
    ran: Rc<Cell<usize>>,
}

fn open_case(cx: &mut TestAppContext, way: MenuWay, moves_focus_outside: bool) -> CaseFixture {
    let ran = Rc::new(Cell::new(0));
    let ran_for_card = ran.clone();
    let card_focus: Rc<std::cell::RefCell<Option<FocusHandle>>> = Rc::default();
    let card_focus_slot = card_focus.clone();
    let mut fixture = Fixture::open_sized(cx, size(px(640.), px(420.)), move |host, _, _| {
        let outside = host.outside.clone();
        let ran = ran_for_card.clone();
        let card_focus_slot = card_focus_slot.clone();
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .absolute()
                    .top(px(16.))
                    .left(px(16.))
                    .debug_selector(|| "case-popover-trigger".into())
                    .child(Popover::new(
                        "case-popover",
                        Button::new("case-popover-button", "Open"),
                        move |window, cx| {
                            let outside = outside.clone();
                            let ran = ran.clone();
                            let entity = cx.new(|cx| {
                                let focus = cx.focus_handle();
                                let target_focus = cx.focus_handle().tab_stop(true);
                                if way == MenuWay::ContextMenu {
                                    target_focus.focus(window, cx);
                                }
                                PopoverContent {
                                    focus,
                                    target_focus,
                                    outside,
                                    way,
                                    moves_focus_outside,
                                    ran,
                                }
                            });
                            *card_focus_slot.borrow_mut() = Some(entity.read(cx).focus.clone());
                            entity
                        },
                    )),
            )
            .into_any_element()
    });
    fixture.click("case-popover-trigger");
    fixture.key("escape");
    let trigger_focus = focused(&mut fixture.visual).expect("popover trigger focus");
    let outside = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.outside.clone());
    fixture.click("case-popover-trigger");
    fixture.bounds("popover-menu-card");
    CaseFixture {
        fixture,
        card_focus,
        outside,
        trigger_focus,
        ran,
    }
}

fn open_child_menu(case: &mut CaseFixture, way: MenuWay) {
    match way {
        MenuWay::ContextMenu => {
            case.fixture.key("shift-f10");
        }
        MenuWay::Dropdown => {
            case.fixture.click("popover-dropdown-host");
            settle_frames(&mut case.fixture.visual, 3);
        }
        MenuWay::MenuButton => {
            case.fixture.click("popover-menu-button-host");
            settle_frames(&mut case.fixture.visual, 2);
        }
    }
    case.fixture.bounds("menu-surface");
}

fn popover_has_focus(case: &mut CaseFixture) -> bool {
    let card = case.card_focus.borrow().clone().expect("card focus");
    case.fixture
        .visual
        .update(|window, cx| card.contains_focused(window, cx))
}

fn assert_child_menu_move_focus_outside(cx: &mut TestAppContext, way: MenuWay) {
    let mut case = open_case(cx, way, true);
    open_child_menu(&mut case, way);
    case.fixture.bounds("popover-menu-card");

    let trace = CloseTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        case.fixture.key("enter");
        settle_frames(&mut case.fixture.visual, 2);
    });
    let events = trace.take();
    assert_eq!(case.ran.get(), 1, "{way:?}: menu item should have run");
    assert!(
        case.fixture.visual.debug_bounds("menu-surface").is_none(),
        "{way:?}: child menu should be closed"
    );
    assert!(
        case.fixture
            .visual
            .debug_bounds("popover-menu-card")
            .is_none(),
        "{way:?}: popover should be closed after focus moved outside"
    );
    assert_eq!(
        focused(&mut case.fixture.visual),
        Some(case.outside.clone()),
        "{way:?}: focus must stay on the control outside the popover"
    );
    let popover_closes: Vec<_> = events
        .iter()
        .filter(|(msg, _)| msg == "closed popover")
        .collect();
    assert_eq!(
        popover_closes.len(),
        1,
        "{way:?}: expected exactly one popover close, got {events:?}"
    );
    assert_eq!(
        popover_closes[0].1, "focus-out",
        "{way:?}: expected popover close reason focus-out, got {events:?}"
    );
}

#[gpui::test]
fn popover_context_menu_item_moving_focus_outside_closes_popover_with_focus_out(
    cx: &mut TestAppContext,
) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    tracing::callsite::rebuild_interest_cache();
    assert_child_menu_move_focus_outside(cx, MenuWay::ContextMenu);
}

#[gpui::test]
fn popover_dropdown_item_moving_focus_outside_closes_popover_with_focus_out(
    cx: &mut TestAppContext,
) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    tracing::callsite::rebuild_interest_cache();
    assert_child_menu_move_focus_outside(cx, MenuWay::Dropdown);
}

#[gpui::test]
fn popover_menu_button_replaces_popover_and_item_moving_focus_outside_keeps_focus(
    cx: &mut TestAppContext,
) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    tracing::callsite::rebuild_interest_cache();
    // MenuButton per contract (context-menu.md:106, stack-6:menu.rs:566):
    // opening it replaces the popover with `replaced` before the item runs.
    let mut case = open_case(cx, MenuWay::MenuButton, true);
    let trace = CloseTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        open_child_menu(&mut case, MenuWay::MenuButton);
    });
    let open_events = trace.take();
    assert!(
        case.fixture
            .visual
            .debug_bounds("popover-menu-card")
            .is_none(),
        "MenuButton inside popover replaces the popover per context-menu.md"
    );
    assert!(
        open_events
            .iter()
            .any(|(msg, reason)| msg == "closed popover" && reason == "replaced"),
        "expected popover close reason replaced on MenuButton open, got {open_events:?}"
    );
    case.fixture.key("down");
    case.fixture.key("enter");
    settle_frames(&mut case.fixture.visual, 2);
    assert_eq!(case.ran.get(), 1);
    assert!(case.fixture.visual.debug_bounds("menu-surface").is_none());
    assert_eq!(
        focused(&mut case.fixture.visual),
        Some(case.outside),
        "MenuButton item moving focus outside must keep focus on that control"
    );
}

#[gpui::test]
fn popover_child_menu_item_leaving_focus_alone_keeps_popover_focused(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for way in [MenuWay::ContextMenu, MenuWay::Dropdown] {
        let mut case = open_case(cx, way, false);
        open_child_menu(&mut case, way);
        case.fixture.key("enter");
        settle_frames(&mut case.fixture.visual, 2);
        assert_eq!(case.ran.get(), 1, "{way:?}: item should have run");
        assert!(
            case.fixture.visual.debug_bounds("menu-surface").is_none(),
            "{way:?}: child menu should be closed"
        );
        assert!(
            case.fixture
                .visual
                .debug_bounds("popover-menu-card")
                .is_some(),
            "{way:?}: popover should stay open when item leaves focus alone"
        );
        assert!(
            popover_has_focus(&mut case),
            "{way:?}: popover should have the focus after child menu item runs"
        );
    }

    // MenuButton replaces the popover; running its item restores focus to the popover's trigger.
    let mut case = open_case(cx, MenuWay::MenuButton, false);
    open_child_menu(&mut case, MenuWay::MenuButton);
    assert!(
        case.fixture
            .visual
            .debug_bounds("popover-menu-card")
            .is_none(),
        "MenuButton inside popover replaces the popover per context-menu.md"
    );
    case.fixture.key("down");
    case.fixture.key("enter");
    settle_frames(&mut case.fixture.visual, 2);
    assert_eq!(case.ran.get(), 1);
    assert!(case.fixture.visual.debug_bounds("menu-surface").is_none());
    assert_eq!(
        focused(&mut case.fixture.visual),
        Some(case.trigger_focus),
        "MenuButton item leaving focus alone restores focus to the popover trigger"
    );
}

#[gpui::test]
fn popover_child_menu_closed_by_tab_stays_open_for_layered_menus(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for way in [MenuWay::ContextMenu, MenuWay::Dropdown] {
        let mut case = open_case(cx, way, false);
        open_child_menu(&mut case, way);
        case.fixture.key("tab");
        settle_frames(&mut case.fixture.visual, 2);
        assert!(
            case.fixture.visual.debug_bounds("menu-surface").is_none(),
            "{way:?}: child menu should close on Tab"
        );
        assert!(
            case.fixture
                .visual
                .debug_bounds("popover-menu-card")
                .is_some(),
            "{way:?}: popover should stay open when layered child menu closes on Tab"
        );
        assert!(
            popover_has_focus(&mut case),
            "{way:?}: popover should have the focus after Tab closes child menu"
        );
    }

    // MenuButton replaced the popover; Tab returns focus to the popover trigger.
    let mut case = open_case(cx, MenuWay::MenuButton, false);
    open_child_menu(&mut case, MenuWay::MenuButton);
    case.fixture.key("tab");
    settle_frames(&mut case.fixture.visual, 2);
    assert!(case.fixture.visual.debug_bounds("menu-surface").is_none());
    assert!(
        case.fixture
            .visual
            .debug_bounds("popover-menu-card")
            .is_none()
    );
    assert_eq!(focused(&mut case.fixture.visual), Some(case.trigger_focus));
}

#[gpui::test]
fn popover_child_menu_closed_by_click_inside_popover_keeps_popover_open(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for way in [MenuWay::ContextMenu, MenuWay::Dropdown] {
        let mut case = open_case(cx, way, false);
        open_child_menu(&mut case, way);
        let inside = case.fixture.bounds("popover-empty-inside");
        let menu = case.fixture.bounds("menu-surface");
        let click_at = point(inside.right() - px(8.), inside.bottom() - px(8.));
        assert!(
            !menu.contains(&click_at),
            "{way:?}: click point must be outside the menu ({menu:?})"
        );
        case.fixture
            .visual
            .simulate_click(click_at, Modifiers::default());
        settle_frames(&mut case.fixture.visual, 2);
        assert!(
            case.fixture.visual.debug_bounds("menu-surface").is_none(),
            "{way:?}: child menu should close on click inside popover"
        );
        assert!(
            case.fixture
                .visual
                .debug_bounds("popover-menu-card")
                .is_some(),
            "{way:?}: popover should stay open when clicking inside it outside the menu"
        );
        assert!(
            popover_has_focus(&mut case),
            "{way:?}: popover should keep focus when clicking inside it outside the menu"
        );
    }
}

#[gpui::test]
fn popover_child_menu_closed_by_click_outside_both_closes_both(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for way in [MenuWay::ContextMenu, MenuWay::Dropdown, MenuWay::MenuButton] {
        let mut case = open_case(cx, way, false);
        open_child_menu(&mut case, way);
        let outside_pt = case.fixture.bounds("outside").center();
        let trace = CloseTrace::default();
        tracing::subscriber::with_default(trace.clone(), || {
            tracing::callsite::rebuild_interest_cache();
            case.fixture
                .visual
                .simulate_click(outside_pt, Modifiers::default());
            settle_frames(&mut case.fixture.visual, 2);
        });
        let events = trace.take();
        assert!(
            case.fixture.visual.debug_bounds("menu-surface").is_none(),
            "{way:?}: menu should close on click outside both"
        );
        assert!(
            case.fixture
                .visual
                .debug_bounds("popover-menu-card")
                .is_none(),
            "{way:?}: popover should close on click outside both"
        );
        assert_eq!(
            focused(&mut case.fixture.visual),
            Some(case.outside),
            "{way:?}: click outside both must leave focus on the clicked control (events: {events:?})"
        );
    }
}
