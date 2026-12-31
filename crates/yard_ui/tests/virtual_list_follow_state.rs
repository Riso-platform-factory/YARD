#[path = "support/virtual_list.rs"]
mod support;

use gpui::{
    AppContext, ElementId, Entity, Focusable, InteractiveElement, IntoElement, KeyBinding,
    ParentElement, Styled, Subscription, TestAppContext, VisualTestContext, div, px,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use support::{
    assert_near, bounds, draw, draw_once, init_scale_settings, mixed_height, open, open_list,
    set_scale, wheel,
};
use yard_ui::{VirtualList, VirtualListEvent, VirtualListRow, v_flex};

gpui::actions!(virtual_list_follow_state_test, [NextStop]);

type FollowFixture = (
    Entity<VirtualList>,
    Rc<RefCell<Vec<f32>>>,
    Rc<RefCell<Vec<bool>>>,
    Subscription,
);

fn make_list(cx: &mut TestAppContext, initial_heights: Vec<f32>) -> FollowFixture {
    let heights = Rc::new(RefCell::new(initial_heights));
    let events = Rc::new(RefCell::new(Vec::new()));
    let count = heights.borrow().len();
    let (list, sub) = cx.update(|cx| {
        yard_ui::init(cx);
        let render_heights = heights.clone();
        let list = cx.new(|cx| {
            VirtualList::new(
                "follow-state-list",
                "Follow state list",
                count,
                |index, _| ElementId::Integer(index as u64),
                move |index, _, _, _| {
                    let h = render_heights.borrow()[index];
                    VirtualListRow::new(
                        div()
                            .debug_selector(move || format!("ROW/{index}"))
                            .w_full()
                            .h(px(h)),
                    )
                },
                cx,
            )
        });
        let recorded = events.clone();
        let sub = cx.subscribe(&list, move |_, event: &VirtualListEvent, _| {
            if let VirtualListEvent::FollowChanged { following } = *event {
                recorded.borrow_mut().push(following);
            }
        });
        (list, sub)
    });
    (list, heights, events, sub)
}

#[cfg(feature = "test-support")]
fn assert_totals_match(visual: &mut VisualTestContext, list: &Entity<VirtualList>, step: &str) {
    let (yard, gpui) = visual.read(|cx| list.read(cx).debug_height_totals());
    assert_near(
        yard,
        gpui,
        0.5,
        &format!("{step}: YARD height total must match GPUI total"),
    );
}

#[cfg(feature = "test-support")]
#[gpui::test]
fn heights_and_gpui_totals_match_across_edits_and_remeasures(cx: &mut TestAppContext) {
    let base_heights = Rc::new(RefCell::new(
        (0..40).map(mixed_height).collect::<Vec<f32>>(),
    ));
    let width = Rc::new(Cell::new(320_f32));
    let count = base_heights.borrow().len();
    let (_scale_settings, list) = cx.update(|cx| {
        let settings = init_scale_settings(cx);
        let render_heights = base_heights.clone();
        let list = cx.new(|cx| {
            VirtualList::new(
                "drift-list",
                "Drift list",
                count,
                |index, _| ElementId::Integer(index as u64),
                move |index, _, window, _| {
                    let scale = f32::from(window.rem_size()) / 16.;
                    let h = render_heights.borrow()[index] * scale;
                    VirtualListRow::new(
                        div()
                            .debug_selector(move || format!("ROW/{index}"))
                            .w_full()
                            .h(px(h)),
                    )
                },
                cx,
            )
        });
        (settings, list)
    });

    let container_width = width.clone();
    let list_for_window = list.clone();
    let mut visual = open(cx, 400., 300., move |_, _| {
        v_flex()
            .size_full()
            .items_start()
            .child(
                div()
                    .debug_selector(|| "LIST".into())
                    .w(px(container_width.get()))
                    .h(px(240.))
                    .child(list_for_window.clone()),
            )
            .into_any_element()
    });
    set_scale(&mut visual, "default", 16.);
    draw(&mut visual);

    // Measure every row across the list so off-screen rows hold real heights.
    for index in (0..count).step_by(4) {
        visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(index, cx)));
        draw(&mut visual);
    }
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_end(cx)));
    draw(&mut visual);
    let (yard_initial, _) = visual.read(|cx| list.read(cx).debug_height_totals());
    assert!(
        yard_initial > px(240.),
        "fixture must overflow the viewport: {yard_initial:?}"
    );
    assert_totals_match(&mut visual, &list, "initial full sweep");

    // 1. Splice in the middle.
    base_heights.borrow_mut().splice(10..12, [48., 120., 36.]);
    visual.update(|_, cx| list.update(cx, |list, cx| list.splice(10..12, 3, cx).unwrap()));
    draw(&mut visual);
    assert_totals_match(&mut visual, &list, "splice in middle");

    // 2. Insert above with prepend_keeping_position.
    base_heights.borrow_mut().splice(0..0, [96., 32., 144.]);
    visual.update(|_, cx| list.update(cx, |list, cx| list.prepend_keeping_position(3, cx)));
    draw(&mut visual);
    assert_totals_match(&mut visual, &list, "prepend_keeping_position");

    // 3. remeasure_item of a measured row that is currently off screen.
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(5, cx)));
    draw(&mut visual);
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_end(cx)));
    draw(&mut visual);
    assert!(
        visual.debug_bounds("ROW/5").is_none(),
        "row 5 must be off screen before remeasure_item"
    );
    base_heights.borrow_mut()[5] = 200.;
    visual.update(|_, cx| list.update(cx, |list, cx| list.remeasure_item(5, cx)));
    assert_totals_match(
        &mut visual,
        &list,
        "remeasure_item off-screen (before frame)",
    );
    draw(&mut visual);
    assert_totals_match(
        &mut visual,
        &list,
        "remeasure_item off-screen (after frame)",
    );

    // 4. remeasure all rows.
    for (index, height) in base_heights.borrow_mut().iter_mut().enumerate() {
        *height = if index % 2 == 0 { 64. } else { 112. };
    }
    visual.update(|_, cx| list.update(cx, |list, cx| list.remeasure(cx)));
    assert_totals_match(&mut visual, &list, "remeasure (before frame)");
    draw(&mut visual);
    assert_totals_match(&mut visual, &list, "remeasure (after frame)");

    // 5. UI font size change (triggers remeasure inside render while off-screen rows wait).
    set_scale(&mut visual, "default", 24.);
    draw_once(&mut visual);
    assert_totals_match(&mut visual, &list, "ui font size change (after 1 frame)");
    draw(&mut visual);
    assert_totals_match(&mut visual, &list, "ui font size change (settled)");

    // 6. Viewport width change.
    width.set(220.);
    draw(&mut visual);
    assert_totals_match(&mut visual, &list, "width change");

    // 7. Reset to a new mixed-height list larger than a screen.
    let reset_heights: Vec<f32> = (0..35).map(|i| mixed_height(i + 1)).collect();
    let reset_count = reset_heights.len();
    *base_heights.borrow_mut() = reset_heights;
    visual.update(|_, cx| list.update(cx, |list, cx| list.reset(reset_count, cx)));
    draw(&mut visual);
    assert_totals_match(&mut visual, &list, "reset");
}

#[gpui::test]
fn pause_following_at_very_end_stays_paused_when_row_is_appended(cx: &mut TestAppContext) {
    let (list, heights, events, _sub) = make_list(cx, vec![30.; 40]);
    let mut visual = open_list(cx, list.clone(), 320., 240.);
    visual.update(|_, cx| list.update(cx, |list, cx| list.set_keep_at_bottom(true, cx)));
    draw(&mut visual);

    let area = bounds(&mut visual, "LIST");
    let row39_before = bounds(&mut visual, "ROW/39");
    assert_near(row39_before.bottom(), area.bottom(), 1.0, "starts at end");
    assert!(visual.read(|cx| list.read(cx).is_following_bottom()));
    events.borrow_mut().clear();

    visual.update(|_, cx| list.update(cx, |list, cx| list.pause_following(cx)));
    draw(&mut visual);
    assert!(!visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![false]);

    heights.borrow_mut().push(40.);
    visual.update(|_, cx| list.update(cx, |list, cx| list.push(1, cx)));
    draw(&mut visual);
    assert!(!visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![false]);
    assert_near(
        bounds(&mut visual, "ROW/39").top(),
        row39_before.top(),
        0.5,
        "view must not move when a row is appended while paused at the end",
    );
    assert!(
        visual.debug_bounds("ROW/40").is_none(),
        "appended row must stay below the paused viewport"
    );
}

#[gpui::test]
fn tall_last_row_revealed_from_keyboard_shows_top_then_append_returns_to_end(
    cx: &mut TestAppContext,
) {
    let mut initial = vec![30.; 10];
    initial.push(400.);
    let (list, heights, events, _sub) = make_list(cx, initial);
    let before = cx.update(|cx| {
        cx.bind_keys([KeyBinding::new("tab", NextStop, Some("Host"))]);
        cx.focus_handle().tab_index(0).tab_stop(true)
    });
    let list_for_window = list.clone();
    let before_for_window = before.clone();
    let mut visual = open(cx, 360., 260., move |_, _| {
        v_flex()
            .size_full()
            .key_context("Host")
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .child(
                div()
                    .id("before")
                    .track_focus(&before_for_window)
                    .h(px(16.)),
            )
            .child(
                div()
                    .debug_selector(|| "LIST".into())
                    .tab_index(1)
                    .tab_stop(false)
                    .tab_group()
                    .w(px(320.))
                    .h(px(200.))
                    .child(list_for_window.clone()),
            )
            .into_any_element()
    });
    visual.update(|_, cx| list.update(cx, |list, cx| list.set_keep_at_bottom(true, cx)));
    draw(&mut visual);

    let area = bounds(&mut visual, "LIST");
    let tall_initial = bounds(&mut visual, "ROW/10");
    assert_near(
        tall_initial.bottom(),
        area.bottom(),
        1.0,
        "tall last row starts pinned to bottom",
    );
    assert!(
        tall_initial.top() < area.top(),
        "tall last row top starts above viewport"
    );
    assert!(visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![true]);

    // Reveal the tall last row from the keyboard by tabbing into the list.
    visual.update(|window, cx| {
        window.activate_window();
        before.focus(window, cx);
    });
    draw(&mut visual);
    let os = visual.read(|cx| cx.platform_info().os);
    let tab = gpui::Keystroke::parse_with_os("tab", os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(tab.clone(), cx));
    visual.simulate_event(gpui::KeyUpEvent { keystroke: tab });
    draw(&mut visual);
    assert!(
        visual.update(|window, cx| list.read(cx).focus_handle(cx).is_focused(window)),
        "tab must move focus into the list before checking keyboard-entry reveal"
    );

    let tall_revealed = bounds(&mut visual, "ROW/10");
    assert_near(
        tall_revealed.top(),
        area.top(),
        1.0,
        "revealing a tall last row from the keyboard must show its top",
    );
    assert!(
        tall_revealed.bottom() > area.bottom(),
        "tall last row extends below the viewport when showing its top"
    );
    assert!(visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![true]);

    // Appending a row returns the view to the end and following continues.
    heights.borrow_mut().push(30.);
    visual.update(|_, cx| list.update(cx, |list, cx| list.push(1, cx)));
    draw(&mut visual);
    assert_near(
        bounds(&mut visual, "ROW/11").bottom(),
        area.bottom(),
        1.0,
        "appending a row must return the view to the end",
    );
    assert!(visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![true]);

    heights.borrow_mut().push(40.);
    visual.update(|_, cx| list.update(cx, |list, cx| list.push(1, cx)));
    draw(&mut visual);
    assert_near(
        bounds(&mut visual, "ROW/12").bottom(),
        area.bottom(),
        1.0,
        "following must continue on subsequent appends",
    );
    assert!(visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![true]);
}

#[gpui::test]
fn wheel_up_then_back_to_very_end_sends_follow_changed_once_each(cx: &mut TestAppContext) {
    let (list, _heights, events, _sub) = make_list(cx, vec![30.; 40]);
    let mut visual = open_list(cx, list.clone(), 320., 240.);
    visual.update(|_, cx| list.update(cx, |list, cx| list.set_keep_at_bottom(true, cx)));
    draw(&mut visual);

    let area = bounds(&mut visual, "LIST");
    assert!(visual.read(|cx| list.read(cx).is_following_bottom()));
    events.borrow_mut().clear();

    wheel(&mut visual, area.center(), 0., 90.);
    assert!(!visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![false]);

    wheel(&mut visual, area.center(), 0., -10_000.);
    assert!(visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![false, true]);
}
