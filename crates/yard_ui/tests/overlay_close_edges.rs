//! Edge-case lifecycle tests for closing menus, dropdowns, and popovers in `yard_ui`.

#[allow(dead_code)]
#[path = "support/menu.rs"]
mod support;

use gpui::{
    App, AppContext, Context, DismissEvent, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, Keystroke, ParentElement, Render, Role,
    StatefulInteractiveElement, Styled, TestAppContext, VisualTestContext, Window, div, point, px,
    size,
};
use std::{
    cell::Cell,
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Mutex},
};
use support::{Card, Fixture, popover, target};
use tracing::{
    Level, Metadata, Subscriber,
    field::{Field, Visit},
    span,
    subscriber::Interest,
};
use yard_ui::{Button, Dropdown, Menu, Popover};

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

#[derive(Clone, Default)]
struct CloseTrace(Arc<Mutex<Vec<(String, String)>>>);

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
        if *event.metadata().level() != Level::DEBUG
            || !event.metadata().target().starts_with("yard_ui")
        {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let message = fields
            .0
            .get("message")
            .map(|v| v.trim_matches('"').to_owned())
            .unwrap_or_default();
        if matches!(message.as_str(), "closed menu" | "closed popover") {
            let reason = fields
                .0
                .get("reason")
                .map(|v| v.trim_matches('"').to_owned())
                .unwrap_or_default();
            self.0.lock().unwrap().push((message, reason));
        }
    }
}

impl CloseTrace {
    fn take(&self) -> Vec<(String, String)> {
        self.0.lock().unwrap().drain(..).collect()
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

fn open_small_popover(cx: &mut TestAppContext) -> Fixture {
    let card = Rc::new(std::cell::RefCell::new(None));
    let mut fixture = Fixture::open_sized(cx, size(px(90.), px(90.)), move |_, _, _| {
        div()
            .absolute()
            .top(px(8.))
            .left(px(8.))
            .debug_selector(|| "small-popover-trigger".into())
            .child(Popover::new(
                "small-popover",
                Button::new("small-popover-btn", "P"),
                {
                    let card = card.clone();
                    move |_, cx| {
                        let entity = cx.new(|cx| Card(cx.focus_handle()));
                        *card.borrow_mut() = Some(entity.clone());
                        entity
                    }
                },
            ))
            .into_any_element()
    });
    fixture
        .visual
        .update(|window, _| window.set_rem_size(px(16.)));
    next_frame(&mut fixture.visual);
    fixture
}

// An open submenu that is not drawn yet, or has no room, while focus moves
// to another drawn control in the same update closes the whole menu with `focus-out`
// and leaves focus on that control. If focus did not move, only the submenu closes
// and the parent menu keeps focus.
#[gpui::test]
fn unrendered_submenu_closes_whole_menu_on_focus_out_but_collapses_when_focus_stays(
    cx: &mut TestAppContext,
) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    tracing::callsite::rebuild_interest_cache();

    // Case A: Focus moves to `outside` in the same update that opens the submenu.
    let mut fixture = Fixture::open(cx, |host, _, _| target(host, "Archive").into_any_element());
    let outside = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.outside.clone());
    fixture.key("shift-f10");
    fixture.key("end");
    fixture.key("up");
    fixture.bounds("menu-surface");
    assert!(fixture.visual.debug_bounds("menu-submenu").is_none());

    let trace = CloseTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        let right = Keystroke::parse("right").unwrap();
        let outside = outside.clone();
        fixture.visual.update(|window, cx| {
            window.dispatch_keystroke(right, cx);
            outside.focus(window, cx);
        });
        settle_frames(&mut fixture.visual, 3);
    });
    let events = trace.take();
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "whole menu must close when focus moved to outside while submenu was unrendered (events: {events:?})"
    );
    assert!(
        fixture.visual.debug_bounds("menu-submenu").is_none(),
        "submenu must be closed"
    );
    assert_eq!(
        focused(&mut fixture.visual),
        Some(outside),
        "focus must stay on outside control instead of returning to parent menu"
    );
    assert!(
        events
            .iter()
            .any(|(msg, reason)| msg == "closed menu" && reason == "focus-out"),
        "expected closed menu with focus-out, got {events:?}"
    );

    // Case B: Submenu has no room and focus did not move -> submenu closes, parent keeps focus.
    let mut fixture = Fixture::open_sized(cx, size(px(220.), px(44.)), |host, _, _| {
        target(host, "Archive").into_any_element()
    });
    fixture.visual.update(|window, cx| {
        Menu::new("narrow-submenu")
            .submenu("More", |menu| menu.entry("Child", |_, _| {}))
            .open(window, cx, point(px(10.), px(10.)));
    });
    next_frame(&mut fixture.visual);
    fixture.bounds("menu-surface");
    let parent_focus = focused(&mut fixture.visual).expect("parent menu focused");

    fixture.key("right");
    settle_frames(&mut fixture.visual, 3);
    assert!(
        fixture.visual.debug_bounds("menu-submenu").is_none(),
        "submenu without room must close"
    );
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_some(),
        "parent menu must stay open when focus did not move"
    );
    assert_eq!(
        focused(&mut fixture.visual),
        Some(parent_focus),
        "parent menu must keep focus"
    );
}

// Moving focus to another drawn control and shrinking the window below any room
// in one update closes the menu or popover and keeps focus on that control.
#[gpui::test]
fn focus_move_and_shrink_below_room_in_one_update_keeps_new_focus(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    // Menu
    let mut fixture = Fixture::open(cx, |host, _, _| target(host, "Archive").into_any_element());
    let outside = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.outside.clone());
    fixture.key("shift-f10");
    fixture.bounds("menu-surface");

    fixture.visual.update(|window, cx| {
        outside.focus(window, cx);
        window.resize(size(px(16.), px(16.)));
    });
    fixture.visual.simulate_resize(size(px(16.), px(16.)));
    settle_frames(&mut fixture.visual, 3);
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "menu must close"
    );
    assert_eq!(
        focused(&mut fixture.visual),
        Some(outside),
        "menu closing for no-room must not steal focus back from outside control"
    );

    // Popover
    let card = Rc::new(std::cell::RefCell::new(None));
    let mut fixture = Fixture::open(cx, move |_, _, _| popover(card.clone()).into_any_element());
    let outside = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.outside.clone());
    fixture.click("popover-trigger-host");
    fixture.bounds("popover-card");

    fixture.visual.update(|window, cx| {
        outside.focus(window, cx);
        window.resize(size(px(16.), px(16.)));
    });
    fixture.visual.simulate_resize(size(px(16.), px(16.)));
    settle_frames(&mut fixture.visual, 3);
    assert!(
        fixture.visual.debug_bounds("popover-card").is_none(),
        "popover must close"
    );
    assert_eq!(
        focused(&mut fixture.visual),
        Some(outside),
        "popover closing for no-room must not steal focus back from outside control"
    );
}

#[gpui::test]
fn ui_font_size_growth_closes_menu_with_no_room(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    tracing::callsite::rebuild_interest_cache();

    let mut fixture = Fixture::open_sized(cx, size(px(90.), px(90.)), |host, _, _| {
        target(host, "Archive").into_any_element()
    });
    fixture.visual.update(|window, cx| {
        window.set_rem_size(px(16.));
        Menu::new("font-size-menu").entry("Item", |_, _| {}).open(
            window,
            cx,
            point(px(12.), px(12.)),
        );
    });
    next_frame(&mut fixture.visual);
    fixture.bounds("menu-surface");
    let trace = CloseTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        fixture.visual.update(|window, _| {
            window.set_rem_size(px(100.));
        });
        settle_frames(&mut fixture.visual, 3);
    });
    let events = trace.take();
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "menu must close when font size leaves no room"
    );
    assert!(
        events
            .iter()
            .any(|(msg, reason)| msg == "closed menu" && reason == "no-room"),
        "menu expected no-room close, got {events:?}"
    );
    fixture.visual.update(|window, _| {
        window.set_rem_size(px(16.));
    });
    settle_frames(&mut fixture.visual, 2);
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "shrinking font size back must not reopen menu"
    );
}

#[gpui::test]
fn ui_font_size_growth_closes_active_popover_with_no_room(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    tracing::callsite::rebuild_interest_cache();

    let mut fixture = open_small_popover(cx);
    fixture.click("small-popover-trigger");
    fixture.key("escape");
    let trigger_focus = focused(&mut fixture.visual).expect("trigger focus");

    fixture.click("small-popover-trigger");
    fixture.bounds("popover-card");
    fixture
        .visual
        .update(|window, cx| trigger_focus.focus(window, cx));
    next_frame(&mut fixture.visual);
    fixture.bounds("popover-card");

    let trace = CloseTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        fixture
            .visual
            .update(|window, _| window.set_rem_size(px(100.)));
        settle_frames(&mut fixture.visual, 3);
    });
    let events = trace.take();
    assert!(
        fixture.visual.debug_bounds("popover-card").is_none(),
        "active popover with pointer-focused trigger must close when font size leaves no room"
    );
    assert!(
        events
            .iter()
            .any(|(msg, reason)| msg == "closed popover" && reason == "no-room"),
        "active popover expected no-room close, got {events:?}"
    );
    fixture
        .visual
        .update(|window, _| window.set_rem_size(px(16.)));
    settle_frames(&mut fixture.visual, 2);
    assert!(
        fixture.visual.debug_bounds("popover-card").is_none(),
        "shrinking font size back must not reopen active popover"
    );
}

#[gpui::test]
fn ui_font_size_growth_closes_inactive_popover_with_no_room(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    tracing::callsite::rebuild_interest_cache();

    let mut fixture = open_small_popover(cx);
    fixture.click("small-popover-trigger");
    fixture.bounds("popover-card");
    fixture.visual.deactivate_window();
    next_frame(&mut fixture.visual);
    fixture.bounds("popover-card");

    let trace = CloseTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        fixture.visual.update(|window, _| {
            window.set_rem_size(px(100.));
        });
        settle_frames(&mut fixture.visual, 3);
    });
    let events = trace.take();
    assert!(
        fixture.visual.debug_bounds("popover-card").is_none(),
        "inactive popover must close when font size leaves no room"
    );
    assert!(
        events
            .iter()
            .any(|(msg, reason)| msg == "closed popover" && reason == "no-room"),
        "inactive popover expected no-room close, got {events:?}"
    );
    fixture
        .visual
        .update(|window, _| window.set_rem_size(px(16.)));
    settle_frames(&mut fixture.visual, 2);
    assert!(
        fixture.visual.debug_bounds("popover-card").is_none(),
        "shrinking font size back must not reopen inactive popover"
    );
}

// A dropdown whose window is deactivated during its opening pending frames closes.
#[gpui::test]
fn dropdown_deactivated_during_opening_frames_closes(cx: &mut TestAppContext) {
    let chosen = Rc::new(Cell::new(None));
    let mut fixture = Fixture::open(cx, move |host, _, _| {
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
                    .debug_selector(|| "opening-dropdown".into())
                    .child(
                        Dropdown::new(
                            "opening-sort",
                            "Sort",
                            vec!["Name".into(), "Date".into()],
                            Some(0),
                        )
                        .on_select(move |i, _, _| chosen.set(Some(i))),
                    ),
            )
            .into_any_element()
    });
    let at = fixture.bounds("opening-dropdown").center();
    fixture
        .visual
        .simulate_click(at, gpui::Modifiers::default());
    // Deactivate before the dropdown's two pending frames finish.
    fixture.visual.deactivate_window();
    settle_frames(&mut fixture.visual, 4);
    assert!(
        !fixture.visual.update(|window, _| window.is_window_active()),
        "window remains inactive"
    );
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "dropdown deactivated during opening frames must close"
    );
}

// A dropdown deactivated while still opening gives focus back to the control
// that had focus before the trigger was activated, matching post-open deactivation.
#[gpui::test]
fn dropdown_deactivated_during_opening_frames_restores_previous_focus(cx: &mut TestAppContext) {
    let chosen = Rc::new(Cell::new(None));
    let mut fixture = Fixture::open(cx, move |host, _, _| {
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
                    .debug_selector(|| "opening-dropdown".into())
                    .child(
                        Dropdown::new(
                            "opening-sort-focus",
                            "Sort",
                            vec!["Name".into(), "Date".into()],
                            Some(0),
                        )
                        .on_select(move |i, _, _| chosen.set(Some(i))),
                    ),
            )
            .into_any_element()
    });
    let previous = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    fixture.focus(&previous);
    assert_eq!(focused(&mut fixture.visual), Some(previous.clone()));

    let at = fixture.bounds("opening-dropdown").center();
    fixture
        .visual
        .simulate_click(at, gpui::Modifiers::default());
    // Deactivate before the dropdown's two pending frames finish.
    fixture.visual.deactivate_window();
    settle_frames(&mut fixture.visual, 4);
    assert!(
        !fixture.visual.update(|window, _| window.is_window_active()),
        "window remains inactive"
    );
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "dropdown deactivated during opening frames must close"
    );
    assert_eq!(
        focused(&mut fixture.visual),
        Some(previous),
        "dropdown deactivated while opening must restore focus to the control before the trigger"
    );
}

// Moving focus to another control inside a sibling's paint callback during the
// same draw as the overlay (with nothing else requesting a frame) still closes
// the overlay and keeps focus where it moved.
#[gpui::test]
fn overlay_closes_when_sibling_paint_moves_focus_in_same_draw(cx: &mut TestAppContext) {
    let armed = Rc::new(Cell::new(false));
    let armed_in_paint = armed.clone();
    let mut fixture = Fixture::open(cx, move |host, _, _| {
        let armed = armed_in_paint.clone();
        let outside = host.outside.clone();
        div()
            .size_full()
            .relative()
            .child(target(host, "Archive"))
            .child(
                gpui::canvas(
                    |_, _, _| {},
                    move |_, (), window, cx| {
                        if armed.replace(false) {
                            outside.focus(window, cx);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element()
    });
    let outside = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.outside.clone());

    fixture.key("shift-f10");
    fixture.bounds("menu-surface");

    armed.set(true);
    fixture.visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    fixture.visual.run_until_parked();

    assert_eq!(
        focused(&mut fixture.visual),
        Some(outside),
        "focus moved by sibling paint callback must stay where it went"
    );
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "overlay must close when a sibling paint callback moves focus in the same draw"
    );
}

struct MainCard(FocusHandle);
impl EventEmitter<DismissEvent> for MainCard {}
impl Focusable for MainCard {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}
impl Render for MainCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("nested-open-popover-card")
            .debug_selector(|| "nested-open-popover-card".into())
            .role(Role::Group)
            .track_focus(&self.0)
            .w(px(160.))
            .h(px(70.))
            .child("Main")
    }
}

type OpenCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type SharedOpen = Rc<std::cell::RefCell<Option<OpenCallback>>>;

struct CapturingTrigger {
    inner: Button,
    open: SharedOpen,
}

impl IntoElement for CapturingTrigger {
    type Element = <Button as IntoElement>::Element;

    fn into_element(self) -> Self::Element {
        self.inner.into_element()
    }
}

impl yard_ui::PopoverTrigger for CapturingTrigger {
    fn popover_label(&self) -> gpui::SharedString {
        self.inner.popover_label()
    }

    fn popover_focus(&self, window: &mut Window, cx: &mut App) -> FocusHandle {
        self.inner.popover_focus(window, cx)
    }

    fn render_popover_trigger(
        self,
        expanded: bool,
        open: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let open = Rc::new(open);
        *self.open.borrow_mut() = Some(open.clone());
        self.inner
            .render_popover_trigger(expanded, move |w, cx| open(w, cx), window, cx)
    }
}

// A popover whose content opens another popover while being built still closes
// when it loses focus.
#[gpui::test]
fn popover_opening_another_popover_during_build_still_closes_on_focus_out(cx: &mut TestAppContext) {
    let sibling_open: SharedOpen = Rc::default();
    let open_for_trigger = sibling_open.clone();
    let open_for_build = sibling_open.clone();
    let sibling_builds = Rc::new(Cell::new(0usize));
    let builds_for_sibling = sibling_builds.clone();
    let builds_check = sibling_builds.clone();
    let mut fixture = Fixture::open(cx, move |_, _, _| {
        let open_for_trigger = open_for_trigger.clone();
        let open_for_build = open_for_build.clone();
        let builds_for_sibling = builds_for_sibling.clone();
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .absolute()
                    .top(px(12.))
                    .left(px(12.))
                    .debug_selector(|| "nested-open-sibling-trigger".into())
                    .child(Popover::new(
                        "nested-open-sibling-popover",
                        CapturingTrigger {
                            inner: Button::new("nested-open-sibling-btn", "Sibling"),
                            open: open_for_trigger,
                        },
                        move |_, cx| {
                            builds_for_sibling.set(builds_for_sibling.get() + 1);
                            cx.new(|cx| Card(cx.focus_handle()))
                        },
                    )),
            )
            .child(
                div()
                    .absolute()
                    .top(px(12.))
                    .left(px(180.))
                    .debug_selector(|| "nested-open-main-trigger".into())
                    .child(Popover::new(
                        "nested-open-main-popover",
                        Button::new("nested-open-main-btn", "Main"),
                        move |window, cx| {
                            if let Some(open) = open_for_build.borrow().clone() {
                                open(window, cx);
                            }
                            cx.new(|cx| MainCard(cx.focus_handle()))
                        },
                    )),
            )
            .into_any_element()
    });
    let outside = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.outside.clone());

    assert!(sibling_open.borrow().is_some(), "sibling open captured");
    let builds_before = builds_check.get();

    // Open main popover; its build() opens sibling popover while constructing.
    fixture.click("nested-open-main-trigger");
    settle_frames(&mut fixture.visual, 2);
    fixture.bounds("nested-open-popover-card");
    assert_eq!(
        builds_check.get(),
        builds_before + 1,
        "precondition: build() actually opened the sibling popover"
    );

    // Moving focus outside must still close the main popover.
    fixture.focus(&outside);
    settle_frames(&mut fixture.visual, 2);
    assert!(
        fixture
            .visual
            .debug_bounds("nested-open-popover-card")
            .is_none(),
        "main popover must still close on focus-out after build() opened another popover"
    );
    assert_eq!(focused(&mut fixture.visual), Some(outside));
}
