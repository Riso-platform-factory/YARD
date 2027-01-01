#[allow(dead_code)]
#[path = "support/menu.rs"]
mod support;

use gpui::{
    AppContext, InteractiveElement, IntoElement, Modifiers, ParentElement, ScrollHandle,
    StatefulInteractiveElement, Styled, TestAppContext, VisualContext, div, point, px, size,
};
use std::{cell::Cell, rc::Rc};
use support::{Card, Fixture};
use yard_ui::{Button, ContextMenuExt, Popover};

fn draw_one_frame(fixture: &mut Fixture) {
    fixture.visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

#[gpui::test]
fn popover_follows_moved_trigger_in_same_frame(cx: &mut TestAppContext) {
    let left = Rc::new(Cell::new(px(24.)));
    let layout = left.clone();
    let mut fixture = Fixture::open(cx, move |_, _, _| {
        div()
            .absolute()
            .top(px(24.))
            .left(layout.get())
            .debug_selector(|| "moving-trigger".into())
            .child(Popover::new(
                "moving-popover",
                Button::new("moving-popover-btn", "Preview"),
                |_, cx| cx.new(|cx| Card(cx.focus_handle())),
            ))
            .into_any_element()
    });

    fixture.click("moving-trigger");
    let trigger_before = fixture.bounds("moving-trigger");
    let surface_before = fixture.bounds("popover-card");
    let offset = surface_before.left() - trigger_before.left();

    left.set(px(180.));
    fixture
        .root
        .update(&mut fixture.visual, |_, cx| cx.notify());
    draw_one_frame(&mut fixture);

    let trigger_after = fixture.bounds("moving-trigger");
    let surface_after = fixture.bounds("popover-card");
    assert_eq!(trigger_after.left(), px(180.));
    assert_eq!(
        surface_after.left() - trigger_after.left(),
        offset,
        "popover did not follow moved trigger in the same frame: before={surface_before:?}, after={surface_after:?}, trigger={trigger_after:?}"
    );
}

#[gpui::test]
fn popover_follows_trigger_scrolling_inside_scroll_area_in_same_frame(cx: &mut TestAppContext) {
    let scroll = ScrollHandle::new();
    let view_scroll = scroll.clone();
    let mut fixture =
        Fixture::open_sized(cx, size(px(430.), px(260.)), move |_, _, _| {
            div()
                .id("popover-scroll-area")
                .debug_selector(|| "popover-scroll-area".into())
                .absolute()
                .top(px(12.))
                .left(px(24.))
                .w(px(220.))
                .h(px(140.))
                .overflow_y_scroll()
                .track_scroll(&view_scroll)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().h(px(80.)).w_full())
                        .child(div().debug_selector(|| "scrolling-trigger".into()).child(
                            Popover::new(
                                "scrolling-popover",
                                Button::new("scrolling-popover-btn", "Preview"),
                                |_, cx| cx.new(|cx| Card(cx.focus_handle())),
                            ),
                        ))
                        .child(div().h(px(240.)).w_full()),
                )
                .into_any_element()
        });

    fixture.click("scrolling-trigger");
    let trigger_before = fixture.bounds("scrolling-trigger");
    let surface_before = fixture.bounds("popover-card");
    let gap = surface_before.top() - trigger_before.bottom();

    scroll.set_offset(point(px(0.), px(-60.)));
    fixture
        .root
        .update(&mut fixture.visual, |_, cx| cx.notify());
    draw_one_frame(&mut fixture);

    let trigger_after = fixture.bounds("scrolling-trigger");
    let surface_after = fixture.bounds("popover-card");
    assert!(
        trigger_after.top() < trigger_before.top(),
        "precondition: trigger should have scrolled up"
    );
    assert_eq!(
        surface_after.top() - trigger_after.bottom(),
        gap,
        "popover did not follow scrolled trigger in the same frame: before={surface_before:?}, after={surface_after:?}, trigger={trigger_after:?}"
    );
}

#[gpui::test]
fn popover_follows_and_flips_when_window_is_resized_in_same_frame(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open_sized(cx, size(px(430.), px(260.)), |_, _, _| {
        div()
            .absolute()
            .top(px(120.))
            .right(px(180.))
            .debug_selector(|| "resize-trigger".into())
            .child(Popover::new(
                "resize-popover",
                Button::new("resize-popover-btn", "Preview"),
                |_, cx| cx.new(|cx| Card(cx.focus_handle())),
            ))
            .into_any_element()
    });

    fixture.click("resize-trigger");
    let trigger_before = fixture.bounds("resize-trigger");
    let surface_before = fixture.bounds("popover-card");
    assert!(
        surface_before.top() >= trigger_before.bottom(),
        "precondition: popover opens below trigger at 430x260: {surface_before:?} vs {trigger_before:?}"
    );
    assert_eq!(
        surface_before.left(),
        trigger_before.left() + px(1.),
        "precondition: popover frame lines up with the trigger's left edge before resize"
    );

    let window = fixture.visual.window_handle();
    cx.simulate_window_resize(window, size(px(320.), px(200.)));
    draw_one_frame(&mut fixture);

    let trigger_after = fixture.bounds("resize-trigger");
    let surface_after = fixture.bounds("popover-card");
    assert!(
        trigger_after.left() < trigger_before.left(),
        "precondition: right-anchored trigger moved left on resize"
    );
    assert!(
        surface_after.bottom() <= trigger_after.top(),
        "popover must flip above trigger when resized to 320x200: surface={surface_after:?}, trigger={trigger_after:?}"
    );
    assert!(
        surface_after.right() <= px(312.) && surface_after.left() >= px(8.),
        "popover must stay within 8px margins after resize: {surface_after:?}"
    );
    assert_eq!(
        surface_after.left(),
        trigger_after.left() + px(1.),
        "popover frame must line up with the trigger in the same frame after resize: surface={surface_after:?}, trigger={trigger_after:?}"
    );
}

#[gpui::test]
fn removing_popover_trigger_closes_it_and_never_restores_removed_trigger(cx: &mut TestAppContext) {
    let show = Rc::new(Cell::new(true));
    let visible = show.clone();
    let trigger_focus: Rc<std::cell::RefCell<Option<gpui::FocusHandle>>> = Rc::default();
    let capture = trigger_focus.clone();
    let mut fixture = Fixture::open(cx, move |_, _, _| {
        let capture = capture.clone();
        div()
            .size_full()
            .relative()
            .children(visible.get().then(|| {
                let btn = Button::new("ephemeral-btn", "Preview");
                div()
                    .absolute()
                    .top(px(24.))
                    .left(px(40.))
                    .debug_selector(|| "ephemeral-trigger".into())
                    .child(Popover::new("ephemeral-popover", btn, move |_, cx| {
                        let _ = &capture;
                        cx.new(|cx| Card(cx.focus_handle()))
                    }))
            }))
            .into_any_element()
    });

    // Establish the trigger's focus handle before opening the popover.
    fixture.click("ephemeral-trigger");
    fixture.key("escape");
    let removed_trigger = fixture.focused().expect("trigger focused after escape");
    *trigger_focus.borrow_mut() = Some(removed_trigger.clone());

    fixture.click("ephemeral-trigger");
    let card_focus = fixture.focused().expect("popover card focused");
    assert_ne!(card_focus, removed_trigger);

    show.set(false);
    fixture
        .root
        .update(&mut fixture.visual, |_, cx| cx.notify());
    fixture.draw();
    fixture.draw();

    assert!(
        fixture.visual.debug_bounds("popover-card").is_none(),
        "popover must close when its trigger is removed"
    );
    assert_ne!(
        fixture.focused(),
        Some(removed_trigger),
        "focus must never return to a removed trigger"
    );

    // Focus moved elsewhere in the same update stays there.
    show.set(true);
    fixture
        .root
        .update(&mut fixture.visual, |_, cx| cx.notify());
    fixture.draw();
    fixture.click("ephemeral-trigger");
    fixture.bounds("popover-card");
    let outside = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.outside.clone());
    show.set(false);
    fixture.visual.update(|window, cx| {
        outside.focus(window, cx);
    });
    fixture
        .root
        .update(&mut fixture.visual, |_, cx| cx.notify());
    fixture.draw();
    fixture.draw();
    assert!(fixture.visual.debug_bounds("popover-card").is_none());
    assert_eq!(
        fixture.focused(),
        Some(outside),
        "focus placed elsewhere must stay there when trigger is removed"
    );
}

#[gpui::test]
fn replacing_popover_trigger_with_same_id_keeps_popover_open(cx: &mut TestAppContext) {
    let swapped = Rc::new(Cell::new(false));
    let flag = swapped.clone();
    let mut fixture = Fixture::open(cx, move |_, _, _| {
        let content = if flag.get() {
            div()
                .absolute()
                .top(px(40.))
                .left(px(140.))
                .debug_selector(|| "replaced-trigger".into())
                .child(Popover::new(
                    "shared-popover-id",
                    Button::new("replacement-btn", "Updated"),
                    |_, cx| cx.new(|cx| Card(cx.focus_handle())),
                ))
        } else {
            div()
                .absolute()
                .top(px(24.))
                .left(px(40.))
                .debug_selector(|| "initial-trigger".into())
                .child(Popover::new(
                    "shared-popover-id",
                    Button::new("initial-btn", "Preview"),
                    |_, cx| cx.new(|cx| Card(cx.focus_handle())),
                ))
        };
        div()
            .size_full()
            .relative()
            .child(content)
            .into_any_element()
    });

    fixture.click("initial-trigger");
    fixture.bounds("popover-card");

    swapped.set(true);
    fixture
        .root
        .update(&mut fixture.visual, |_, cx| cx.notify());
    fixture.draw();
    fixture.draw();

    let trigger = fixture.bounds("replaced-trigger");
    let surface = fixture.bounds("popover-card");
    assert!(
        surface.top() >= trigger.bottom(),
        "replaced trigger with same id must keep popover open and anchored to replacement: surface={surface:?}, trigger={trigger:?}"
    );
}

#[gpui::test]
fn clicking_moved_popover_trigger_closes_once_and_does_not_reopen(cx: &mut TestAppContext) {
    let left = Rc::new(Cell::new(px(24.)));
    let layout = left.clone();
    let mut fixture = Fixture::open(cx, move |_, _, _| {
        div()
            .absolute()
            .top(px(24.))
            .left(layout.get())
            .debug_selector(|| "moved-click-trigger".into())
            .child(Popover::new(
                "moved-click-popover",
                Button::new("moved-click-btn", "Preview"),
                |_, cx| cx.new(|cx| Card(cx.focus_handle())),
            ))
            .into_any_element()
    });

    fixture.click("moved-click-trigger");
    fixture.bounds("popover-card");

    left.set(px(200.));
    fixture
        .root
        .update(&mut fixture.visual, |_, cx| cx.notify());
    fixture.draw();

    let moved = fixture.bounds("moved-click-trigger");
    assert_eq!(moved.left(), px(200.));
    fixture
        .visual
        .simulate_click(moved.center(), Modifiers::default());
    fixture.draw();
    fixture.draw();

    assert!(
        fixture.visual.debug_bounds("popover-card").is_none(),
        "clicking the moved trigger must close the popover once and not reopen it"
    );
}

#[gpui::test]
fn context_menu_stays_at_opening_point_when_target_moves(cx: &mut TestAppContext) {
    let left = Rc::new(Cell::new(px(40.)));
    let layout = left.clone();
    let mut fixture = Fixture::open(cx, move |host, _, _| {
        div()
            .id("moving-context-target")
            .role(gpui::accesskit::Role::Button)
            .aria_label("Target")
            .debug_selector(|| "moving-context-target".into())
            .absolute()
            .top(px(55.))
            .left(layout.get())
            .w(px(120.))
            .h(px(34.))
            .track_focus(&host.target)
            .context_menu(|menu, _, _| menu.entry("Action", |_, _| {}))
            .child("Target")
            .into_any_element()
    });

    let at = fixture.bounds("moving-context-target").center();
    fixture.right_click(at, Modifiers::default());
    let before = fixture.bounds("menu-surface");

    left.set(px(220.));
    fixture
        .root
        .update(&mut fixture.visual, |_, cx| cx.notify());
    fixture.draw();

    let after = fixture.bounds("menu-surface");
    assert_eq!(
        after, before,
        "context menu must stay at the point where it was opened when its target moves"
    );
}
