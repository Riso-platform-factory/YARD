#[path = "support/virtual_list.rs"]
mod support;

use gpui::{
    AppContext, ElementId, Entity, InteractiveElement, PlatformInput, ScrollDelta, ScrollEvent,
    Styled, Subscription, TestAppContext, TouchPhase, div, point, px,
};
use std::{cell::RefCell, rc::Rc};
use support::{
    assert_near, bounds, drag_thumb, draw, open_list, painted_bounds, thumbs_at_right_edge, wheel,
};
use yard_ui::{VirtualList, VirtualListEvent, VirtualListRow};

type FollowFixture = (
    Entity<VirtualList>,
    Rc<RefCell<Vec<f32>>>,
    Rc<RefCell<Vec<bool>>>,
    Subscription,
);

fn make_follow_list(cx: &mut TestAppContext, initial_heights: Vec<f32>) -> FollowFixture {
    let heights = Rc::new(RefCell::new(initial_heights));
    let events = Rc::new(RefCell::new(Vec::new()));
    let count = heights.borrow().len();
    let (list, sub) = cx.update(|cx| {
        yard_ui::init(cx);
        let render_heights = heights.clone();
        let list = cx.new(|cx| {
            VirtualList::new(
                "follow-list",
                "Follow list",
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

#[gpui::test]
fn short_list_starts_at_top_and_appends_and_growing_last_row_keep_end_in_view(
    cx: &mut TestAppContext,
) {
    let (list, heights, events, _sub) = make_follow_list(cx, vec![30., 30.]);
    let mut visual = open_list(cx, list.clone(), 320., 240.);
    draw(&mut visual);

    assert!(!visual.read(|cx| list.read(cx).is_following_bottom()));
    assert!(events.borrow().is_empty());

    // Enable keep_at_bottom on a short list (60px total inside 240px viewport).
    visual.update(|_, cx| {
        list.update(cx, |list, cx| {
            list.set_keep_at_bottom(true, cx);
            // Calling again when already following must not emit a duplicate event.
            list.set_keep_at_bottom(true, cx);
        });
    });
    draw(&mut visual);

    assert!(visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![true]);

    let area = bounds(&mut visual, "LIST");
    let row0 = bounds(&mut visual, "ROW/0");
    assert_near(
        row0.top(),
        area.top(),
        0.5,
        "short list with keep_at_bottom(true) must start at the top",
    );

    // Push enough rows to overflow the viewport: the end stays in view.
    heights.borrow_mut().extend(std::iter::repeat_n(30., 12));
    visual.update(|_, cx| list.update(cx, |list, cx| list.push(12, cx)));
    draw(&mut visual);
    let row13 = bounds(&mut visual, "ROW/13");
    assert_near(
        row13.bottom(),
        area.bottom(),
        1.0,
        "after pushing past viewport height, last row sits at bottom",
    );
    assert!(visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(
        *events.borrow(),
        vec![true],
        "appending while already following emits no extra FollowChanged"
    );

    // Append one more row: still pinned to the new last row.
    heights.borrow_mut().push(40.);
    visual.update(|_, cx| list.update(cx, |list, cx| list.push(1, cx)));
    draw(&mut visual);
    let row14 = bounds(&mut visual, "ROW/14");
    assert_near(
        row14.bottom(),
        area.bottom(),
        1.0,
        "appended row stays flush with viewport bottom",
    );

    // Grow the last row twice (streaming message): its bottom stays flush with the viewport.
    for next_height in [110., 190.] {
        heights.borrow_mut()[14] = next_height;
        visual.update(|_, cx| list.update(cx, |list, cx| list.remeasure_item(14, cx)));
        draw(&mut visual);
        let grown = bounds(&mut visual, "ROW/14");
        assert_near(grown.size.height, px(next_height), 0.5, "last row grew");
        assert_near(
            grown.bottom(),
            area.bottom(),
            1.0,
            "growing last row keeps the end in view while following",
        );
        assert!(visual.read(|cx| list.read(cx).is_following_bottom()));
    }
    assert_eq!(*events.borrow(), vec![true]);

    // Turning off keep_at_bottom emits FollowChanged(false) once and is idempotent.
    visual.update(|_, cx| {
        list.update(cx, |list, cx| {
            list.set_keep_at_bottom(false, cx);
            list.set_keep_at_bottom(false, cx);
        });
    });
    draw(&mut visual);
    assert!(!visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![true, false]);
}

#[gpui::test]
fn upward_wheel_stops_following_and_scrolling_back_to_very_end_resumes(cx: &mut TestAppContext) {
    let (list, heights, events, _sub) = make_follow_list(cx, vec![30.; 40]);
    let mut visual = open_list(cx, list.clone(), 320., 240.);
    visual.update(|_, cx| list.update(cx, |list, cx| list.set_keep_at_bottom(true, cx)));
    draw(&mut visual);

    let area = bounds(&mut visual, "LIST");
    assert!(visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![true]);
    assert_near(
        bounds(&mut visual, "ROW/39").bottom(),
        area.bottom(),
        1.0,
        "starts at the end",
    );

    // Upward wheel stops following and emits FollowChanged(false) once.
    wheel(&mut visual, area.center(), 0., 90.);
    assert!(
        !visual.read(|cx| list.read(cx).is_following_bottom()),
        "upward wheel must stop following"
    );
    assert_eq!(*events.borrow(), vec![true, false]);

    // Another upward wheel while already not following emits no duplicate event.
    wheel(&mut visual, area.center(), 0., 60.);
    assert!(!visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![true, false]);

    // While not following, pushing rows and growing the last row must not snap back to the end.
    let stayed = bounds(&mut visual, "ROW/30");
    heights.borrow_mut().extend(std::iter::repeat_n(30., 5));
    visual.update(|_, cx| list.update(cx, |list, cx| list.push(5, cx)));
    draw(&mut visual);
    assert_near(
        bounds(&mut visual, "ROW/30").top(),
        stayed.top(),
        0.5,
        "push while not following leaves visible row stationary",
    );
    heights.borrow_mut()[44] = 120.;
    visual.update(|_, cx| list.update(cx, |list, cx| list.remeasure_item(44, cx)));
    draw(&mut visual);
    assert_near(
        bounds(&mut visual, "ROW/30").top(),
        stayed.top(),
        0.5,
        "growing last row while not following leaves visible row stationary",
    );
    assert!(!visual.read(|cx| list.read(cx).is_following_bottom()));

    // Partial downward wheel (not reaching the very end) does NOT resume following.
    wheel(&mut visual, area.center(), 0., -30.);
    assert!(
        !visual.read(|cx| list.read(cx).is_following_bottom()),
        "partial downward wheel must not resume following before reaching the very end"
    );
    assert_eq!(*events.borrow(), vec![true, false]);

    // Scrolling all the way back to the very end resumes following and emits FollowChanged(true).
    let mut reached = false;
    for _ in 0..10 {
        wheel(&mut visual, area.center(), 0., -10_000.);
        if visual.read(|cx| list.read(cx).is_following_bottom()) {
            reached = true;
            break;
        }
        assert_eq!(
            *events.borrow(),
            vec![true, false],
            "list must stay paused until the very end is reached"
        );
    }
    assert!(
        reached,
        "repeating downward wheel must reach the very end and resume following"
    );
    assert_eq!(*events.borrow(), vec![true, false, true]);
    assert_near(
        bounds(&mut visual, "ROW/44").bottom(),
        area.bottom(),
        1.0,
        "last row is at bottom after scrolling to end",
    );

    // Further downward wheel at the bottom emits no duplicate event.
    wheel(&mut visual, area.center(), 0., -120.);
    assert!(visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![true, false, true]);

    // Appending now follows the new end again.
    heights.borrow_mut().extend([30., 30.]);
    visual.update(|_, cx| list.update(cx, |list, cx| list.push(2, cx)));
    draw(&mut visual);
    assert_near(
        bounds(&mut visual, "ROW/46").bottom(),
        area.bottom(),
        1.0,
        "appends follow the end again after resuming",
    );
}

#[gpui::test]
fn scrollbar_drag_away_from_end_stops_following(cx: &mut TestAppContext) {
    let (list, heights, events, _sub) = make_follow_list(cx, vec![30.; 40]);
    let mut visual = open_list(cx, list.clone(), 320., 240.);
    visual.update(|_, cx| {
        cx.set_reduce_motion(true);
        list.update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
    });
    draw(&mut visual);

    let area = bounds(&mut visual, "LIST");
    assert!(visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![true]);

    let painted = painted_bounds(&mut visual);
    let thumbs = thumbs_at_right_edge(area, &painted);
    let thumb = thumbs
        .first()
        .copied()
        .unwrap_or_else(|| panic!("expected vertical scrollbar thumb at right edge: {painted:?}"));
    assert!(
        thumb.bottom() >= area.bottom() - px(12.),
        "thumb should sit near the bottom while following: {thumb:?} vs {area:?}"
    );

    // Drag the scrollbar thumb upward away from the end.
    let grab = thumb.center();
    let target = point(grab.x, area.top() + px(24.));
    drag_thumb(&mut visual, grab, target);

    assert!(
        !visual.read(|cx| list.read(cx).is_following_bottom()),
        "dragging the scrollbar away from the end must stop following"
    );
    assert_eq!(*events.borrow(), vec![true, false]);
    assert!(
        visual.debug_bounds("ROW/39").is_none(),
        "dragging away from the end moved the viewport up off the last row"
    );

    // New rows arriving after the drag do not snap back to the end.
    heights.borrow_mut().extend([30., 30., 30.]);
    visual.update(|_, cx| list.update(cx, |list, cx| list.push(3, cx)));
    draw(&mut visual);
    assert!(!visual.read(|cx| list.read(cx).is_following_bottom()));
    assert!(
        visual.debug_bounds("ROW/42").is_none(),
        "appends after scrollbar drag must not snap back to bottom"
    );
}

#[gpui::test]
fn scroll_to_item_before_last_and_pause_following_stop_and_scroll_to_end_resumes(
    cx: &mut TestAppContext,
) {
    let (list, heights, events, _sub) = make_follow_list(cx, vec![30.; 40]);
    let mut visual = open_list(cx, list.clone(), 320., 240.);
    visual.update(|_, cx| list.update(cx, |list, cx| list.set_keep_at_bottom(true, cx)));
    draw(&mut visual);

    let area = bounds(&mut visual, "LIST");
    assert!(visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![true]);

    // scroll_to_item(i) for i < last stops following.
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(10, cx)));
    draw(&mut visual);
    assert!(!visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![true, false]);
    let row10 = bounds(&mut visual, "ROW/10");
    assert!(
        row10.top() >= area.top() - px(0.5) && row10.bottom() <= area.bottom() + px(0.5),
        "row 10 is visible after scroll_to_item(10)"
    );

    // Another scroll_to_item while already not following emits no duplicate event.
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(5, cx)));
    draw(&mut visual);
    assert!(!visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![true, false]);

    // scroll_to_end() resumes following and brings the last row to the bottom.
    heights.borrow_mut().extend([30., 30.]);
    visual.update(|_, cx| list.update(cx, |list, cx| list.push(2, cx)));
    draw(&mut visual);
    assert!(
        visual.debug_bounds("ROW/41").is_none(),
        "push while stopped by scroll_to_item does not snap to bottom"
    );

    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_end(cx)));
    draw(&mut visual);
    assert!(visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![true, false, true]);
    assert_near(
        bounds(&mut visual, "ROW/41").bottom(),
        area.bottom(),
        1.0,
        "scroll_to_end brings the last row to the bottom",
    );

    // Calling scroll_to_end() when already following emits no duplicate FollowChanged.
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_end(cx)));
    draw(&mut visual);
    assert_eq!(*events.borrow(), vec![true, false, true]);

    // pause_following() stops following even while at the end, and is idempotent.
    let last_before_pause = bounds(&mut visual, "ROW/41");
    visual.update(|_, cx| {
        list.update(cx, |list, cx| {
            list.pause_following(cx);
            list.pause_following(cx);
        });
    });
    draw(&mut visual);
    assert!(!visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![true, false, true, false]);

    // Pushing new rows while paused keeps the previous view stationary instead of snapping.
    heights.borrow_mut().extend([30., 30., 30.]);
    visual.update(|_, cx| list.update(cx, |list, cx| list.push(3, cx)));
    draw(&mut visual);
    assert!(!visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_near(
        bounds(&mut visual, "ROW/41").top(),
        last_before_pause.top(),
        0.5,
        "pause_following freezes viewport when new rows arrive",
    );
    assert!(
        visual.debug_bounds("ROW/44").is_none(),
        "new rows appended while paused stay below the viewport"
    );

    // scroll_to_end() resumes following once more.
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_end(cx)));
    draw(&mut visual);
    assert!(visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![true, false, true, false, true]);
    assert_near(
        bounds(&mut visual, "ROW/44").bottom(),
        area.bottom(),
        1.0,
        "scroll_to_end after pause brings the new end into view",
    );
}

#[gpui::test]
fn scroll_to_end_without_keep_at_bottom_does_not_engage_following(cx: &mut TestAppContext) {
    let (list, heights, events, _sub) = make_follow_list(cx, vec![30.; 40]);
    let mut visual = open_list(cx, list.clone(), 320., 240.);
    draw(&mut visual);

    let area = bounds(&mut visual, "LIST");
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_end(cx)));
    draw(&mut visual);

    assert_near(
        bounds(&mut visual, "ROW/39").bottom(),
        area.bottom(),
        1.0,
        "scroll_to_end still jumps to the end when keep_at_bottom is off",
    );
    assert!(!visual.read(|cx| list.read(cx).is_following_bottom()));
    assert!(events.borrow().is_empty());

    let row39_before = bounds(&mut visual, "ROW/39");
    heights.borrow_mut().extend([30., 30., 30., 30., 30.]);
    visual.update(|_, cx| list.update(cx, |list, cx| list.push(5, cx)));
    draw(&mut visual);
    assert!(!visual.read(|cx| list.read(cx).is_following_bottom()));
    assert!(events.borrow().is_empty());
    assert_near(
        bounds(&mut visual, "ROW/39").top(),
        row39_before.top(),
        0.5,
        "without keep_at_bottom, appends do not auto-scroll to the new end",
    );
}

#[gpui::test]
fn mostly_horizontal_wheel_never_moves_list_or_poisons_following_vertical_wheel(
    cx: &mut TestAppContext,
) {
    let (list, _heights, events, _sub) = make_follow_list(cx, vec![30.; 40]);
    let mut visual = open_list(cx, list.clone(), 320., 240.);
    visual.update(|_, cx| list.update(cx, |list, cx| list.set_keep_at_bottom(true, cx)));
    draw(&mut visual);

    let area = bounds(&mut visual, "LIST");
    assert!(visual.read(|cx| list.read(cx).is_following_bottom()));

    // Scroll up 100 px so the list is paused exactly 100 px from the bottom.
    wheel(&mut visual, area.center(), 0., 100.);
    assert!(!visual.read(|cx| list.read(cx).is_following_bottom()));
    assert_eq!(*events.borrow(), vec![true, false]);
    assert!(
        visual.debug_bounds("ROW/39").is_none(),
        "last row must be 100px below the viewport"
    );
    let anchor_before = bounds(&mut visual, "ROW/32");

    // 1. A mostly horizontal wheel event alone never changes the scroll position.
    wheel(&mut visual, area.center(), 200., -120.);
    assert_near(
        bounds(&mut visual, "ROW/32").top(),
        anchor_before.top(),
        0.5,
        "mostly horizontal wheel alone must not change scroll position",
    );
    assert!(!visual.read(|cx| list.read(cx).is_following_bottom()));
    assert!(visual.debug_bounds("ROW/39").is_none());
    assert_eq!(*events.borrow(), vec![true, false]);

    // 2. A mostly horizontal event (200, -120) followed, before any repaint, by a vertical
    //    (0, -10): the list moves by exactly 10 px, does not jump to the end, and stays paused.
    visual.update(|window, cx| {
        window.dispatch_event(
            PlatformInput::Scroll(ScrollEvent {
                position: area.center(),
                delta: ScrollDelta::Pixels(point(px(200.), px(-120.))),
                touch_phase: TouchPhase::Moved,
                ..Default::default()
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::Scroll(ScrollEvent {
                position: area.center(),
                delta: ScrollDelta::Pixels(point(px(0.), px(-10.))),
                touch_phase: TouchPhase::Moved,
                ..Default::default()
            }),
            cx,
        );
    });
    draw(&mut visual);

    assert_near(
        bounds(&mut visual, "ROW/32").top(),
        anchor_before.top() - px(10.),
        0.5,
        "list must move by exactly the vertical event (10px) and ignore the preceding horizontal event",
    );
    assert!(
        visual.debug_bounds("ROW/39").is_none(),
        "list must stay 90px from the bottom and not jump to the end"
    );
    assert!(
        !visual.read(|cx| list.read(cx).is_following_bottom()),
        "list must not resume following after moving only 10px from 100px above the end"
    );
    assert_eq!(*events.borrow(), vec![true, false]);
}

#[gpui::test]
fn reveal_pauses_following_on_move_up_or_when_scrolling_end_out_of_view(cx: &mut TestAppContext) {
    // Moving forward from active row 1 to row 8 (far from the end) scrolls the end out of view,
    // so following must pause and a pushed row must not pull the viewport back to the bottom.
    {
        let mut app = cx.new_app();
        let (list, heights, events, _sub) = make_follow_list(&mut app, vec![30.; 40]);
        let mut visual = open_list(&mut app, list.clone(), 320., 240.);
        visual.update(|_, cx| {
            list.update(cx, |list, cx| {
                list.set_active(Some(1), yard_ui::Reveal::Keep, cx);
                list.set_keep_at_bottom(true, cx);
            });
        });
        draw(&mut visual);
        assert!(visual.read(|cx| list.read(cx).is_following_bottom()));

        visual.update(|_, cx| {
            list.update(cx, |list, cx| {
                list.set_active(Some(8), yard_ui::Reveal::Nearest, cx);
            });
        });
        draw(&mut visual);
        assert!(
            !visual.read(|cx| list.read(cx).is_following_bottom()),
            "revealing row 8 far from the end must pause following even when moving forward"
        );
        assert_eq!(*events.borrow(), vec![true, false]);

        heights.borrow_mut().push(30.);
        visual.update(|_, cx| list.update(cx, |list, cx| list.push(1, cx)));
        draw(&mut visual);
        assert!(visual.debug_bounds("ROW/8").is_some());
        assert!(
            visual.debug_bounds("ROW/40").is_none(),
            "after pausing on reveal, pushing a row must not jump back to the end"
        );
    }

    // Moving forward from active row 1 to row 35 (already in view with the end) leaves the end
    // in view, so following must stay active and a pushed row keeps the end flush at the bottom.
    {
        let mut app = cx.new_app();
        let (list, heights, events, _sub) = make_follow_list(&mut app, vec![30.; 40]);
        let mut visual = open_list(&mut app, list.clone(), 320., 240.);
        visual.update(|_, cx| {
            list.update(cx, |list, cx| {
                list.set_active(Some(1), yard_ui::Reveal::Keep, cx);
                list.set_keep_at_bottom(true, cx);
            });
        });
        draw(&mut visual);
        let area = bounds(&mut visual, "LIST");
        assert!(visual.read(|cx| list.read(cx).is_following_bottom()));

        visual.update(|_, cx| {
            list.update(cx, |list, cx| {
                list.set_active(Some(35), yard_ui::Reveal::Nearest, cx);
            });
        });
        draw(&mut visual);
        assert!(
            visual.read(|cx| list.read(cx).is_following_bottom()),
            "revealing row 35 in view with the end must keep following"
        );
        assert_eq!(*events.borrow(), vec![true]);

        heights.borrow_mut().push(30.);
        visual.update(|_, cx| list.update(cx, |list, cx| list.push(1, cx)));
        draw(&mut visual);
        assert_near(
            bounds(&mut visual, "ROW/40").bottom(),
            area.bottom(),
            1.0,
            "while still following, pushing a row keeps the last row at the bottom",
        );
    }

    // Moving backward from active row 39 to row 35 pauses following even though row 35 is
    // still in view with the end, and a pushed row must not move the viewport.
    {
        let mut app = cx.new_app();
        let (list, heights, events, _sub) = make_follow_list(&mut app, vec![30.; 40]);
        let mut visual = open_list(&mut app, list.clone(), 320., 240.);
        visual.update(|_, cx| {
            list.update(cx, |list, cx| {
                list.set_keep_at_bottom(true, cx);
            });
        });
        draw(&mut visual);
        assert!(visual.read(|cx| list.read(cx).is_following_bottom()));
        assert_eq!(visual.read(|cx| list.read(cx).active_index()), Some(39));

        visual.update(|_, cx| {
            list.update(cx, |list, cx| {
                list.set_active(Some(35), yard_ui::Reveal::Nearest, cx);
            });
        });
        draw(&mut visual);
        assert!(
            !visual.read(|cx| list.read(cx).is_following_bottom()),
            "moving the active row up must pause following even when row 35 stays in view with the end"
        );
        assert_eq!(*events.borrow(), vec![true, false]);
        let row35_before = bounds(&mut visual, "ROW/35");

        heights.borrow_mut().push(30.);
        visual.update(|_, cx| list.update(cx, |list, cx| list.push(1, cx)));
        draw(&mut visual);
        assert_near(
            bounds(&mut visual, "ROW/35").top(),
            row35_before.top(),
            0.5,
            "after pausing on move up, pushing a row must not move the viewport",
        );
        assert!(visual.debug_bounds("ROW/40").is_none());
    }
}
