#[path = "support/virtual_list.rs"]
mod base;
#[path = "support/virtual_list_interaction.rs"]
mod interaction;

use base::{
    RecordedBounds, assert_near, bounds, drag_thumb, draw, open, open_list, painted_bounds,
    thumbs_at_right_edge, wheel,
};
use gpui::{
    AppContext, Bounds, ElementId, Entity, FocusHandle, InteractiveElement, IntoElement,
    KeyBinding, ParentElement, Pixels, Point, Styled, Subscription, TestAppContext,
    VisualTestContext, div, point, px,
};
use interaction::{click_point, focus_list, is_list_focused, press_key};
use std::{cell::RefCell, rc::Rc};
use yard_ui::{Reveal, Space, VirtualList, VirtualListEvent, VirtualListRow, v_flex};

gpui::actions!(virtual_list_reading_test, [NextStop, PreviousStop]);

type Heights = Rc<RefCell<Vec<f32>>>;
type RecordedEvents = Rc<RefCell<Vec<VirtualListEvent>>>;

struct ListFixture {
    list: Entity<VirtualList>,
    heights: Heights,
    events: RecordedEvents,
    recorded: RecordedBounds,
    _subscription: Subscription,
}

impl ListFixture {
    fn clear_events(&self) {
        self.events.borrow_mut().clear();
    }

    fn active_events(&self) -> Vec<Option<usize>> {
        self.events
            .borrow()
            .iter()
            .filter_map(|event| match *event {
                VirtualListEvent::ActiveChanged { index } => Some(index),
                _ => None,
            })
            .collect()
    }

    fn follow_events(&self) -> Vec<bool> {
        self.events
            .borrow()
            .iter()
            .filter_map(|event| match *event {
                VirtualListEvent::FollowChanged { following } => Some(following),
                _ => None,
            })
            .collect()
    }

    fn activated_events(&self) -> Vec<usize> {
        self.events
            .borrow()
            .iter()
            .filter_map(|event| match *event {
                VirtualListEvent::Activated { index } => Some(index),
                _ => None,
            })
            .collect()
    }
}

fn make_list(cx: &mut TestAppContext, initial_heights: Vec<f32>) -> ListFixture {
    let heights = Rc::new(RefCell::new(initial_heights));
    let events = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::new(RefCell::new(Vec::new()));
    let count = heights.borrow().len();
    let (list, subscription) = cx.update(|cx| {
        yard_ui::init(cx);
        let render_heights = heights.clone();
        let render_bounds = recorded.clone();
        let list = cx.new(|cx| {
            VirtualList::new(
                "reading-list",
                "Reading list",
                count,
                |index, _| ElementId::Integer(index as u64),
                move |index, _, _, _| {
                    let h = render_heights.borrow()[index];
                    VirtualListRow::new(base::BoundsProbe::new(
                        index,
                        render_bounds.clone(),
                        div().w_full().h(px(h)),
                    ))
                },
                cx,
            )
        });
        let recorded_events = events.clone();
        let subscription = cx.subscribe(&list, move |_, event: &VirtualListEvent, _| {
            recorded_events.borrow_mut().push(*event);
        });
        (list, subscription)
    });
    ListFixture {
        list,
        heights,
        events,
        recorded,
        _subscription: subscription,
    }
}

struct HostFixture {
    visual: VisualTestContext,
    before: FocusHandle,
    after: FocusHandle,
}

fn open_in_host(
    cx: &mut TestAppContext,
    list: Entity<VirtualList>,
    width: f32,
    height: f32,
) -> HostFixture {
    let (before, after) = cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("tab", NextStop, Some("ReadingHost")),
            KeyBinding::new("shift-tab", PreviousStop, Some("ReadingHost")),
        ]);
        (
            cx.focus_handle().tab_index(0).tab_stop(true),
            cx.focus_handle().tab_index(2).tab_stop(true),
        )
    });
    let visual = open(cx, width + 40., height + 80., {
        let (list, before, after) = (list.clone(), before.clone(), after.clone());
        move |_, _| {
            v_flex()
                .size_full()
                .key_context("ReadingHost")
                .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
                .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
                .child(div().id("before").track_focus(&before).h(px(16.)))
                .child(
                    div()
                        .debug_selector(|| "LIST".into())
                        .tab_index(1)
                        .tab_stop(false)
                        .tab_group()
                        .w(px(width))
                        .h(px(height))
                        .child(list.clone()),
                )
                .child(div().id("after").track_focus(&after).h(px(16.)))
                .into_any_element()
        }
    });
    HostFixture {
        visual,
        before,
        after,
    }
}

fn row_bounds(recorded: &RecordedBounds, index: usize) -> Option<Bounds<Pixels>> {
    recorded
        .borrow()
        .iter()
        .rev()
        .find_map(|&(ix, rect)| (ix == index).then_some(rect))
}

fn require_row_bounds(recorded: &RecordedBounds, index: usize) -> Bounds<Pixels> {
    row_bounds(recorded, index).unwrap_or_else(|| panic!("missing recorded bounds for row {index}"))
}

fn first_visible(
    visual: &mut VisualTestContext,
    fixture: &ListFixture,
    area: Bounds<Pixels>,
) -> (usize, Bounds<Pixels>) {
    let start = visual.read(|cx| fixture.list.read(cx).visible_range().start);
    let rect = require_row_bounds(&fixture.recorded, start);
    assert!(
        rect.bottom() > area.top() + px(0.5) && rect.top() < area.bottom() - px(0.5),
        "first visible row {start} must intersect viewport {area:?}: {rect:?}"
    );
    (start, rect)
}

fn visible_center(row: Bounds<Pixels>, area: Bounds<Pixels>) -> Point<Pixels> {
    let top = row.top().max(area.top() + px(1.));
    let bottom = row.bottom().min(area.bottom() - px(1.));
    assert!(
        bottom > top,
        "row {row:?} has no visible slice inside {area:?}"
    );
    point(area.center().x, (top + bottom) * 0.5)
}

fn line_step(visual: &mut VisualTestContext) -> Pixels {
    visual.update(|window, _| window.line_height() * 3.)
}

fn scrollbar_thumb(visual: &mut VisualTestContext, area: Bounds<Pixels>) -> Bounds<Pixels> {
    let painted = painted_bounds(visual);
    thumbs_at_right_edge(area, &painted)
        .first()
        .copied()
        .unwrap_or_else(|| panic!("expected vertical scrollbar thumb at right edge: {painted:?}"))
}

fn focus_before(host: &mut HostFixture) {
    host.visual.update(|window, cx| {
        window.activate_window();
        host.before.focus(window, cx);
    });
    draw(&mut host.visual);
}

fn wheel_clear(
    visual: &mut VisualTestContext,
    fixture: &ListFixture,
    pos: Point<Pixels>,
    dx: f32,
    dy: f32,
) {
    fixture.recorded.borrow_mut().clear();
    wheel(visual, pos, dx, dy);
}

fn key_clear(visual: &mut VisualTestContext, fixture: &ListFixture, key: &str) {
    fixture.recorded.borrow_mut().clear();
    press_key(visual, key);
}

fn parse_key(visual: &mut VisualTestContext, key: &str) -> gpui::Keystroke {
    let os = visual.read(|cx| cx.platform_info().os);
    gpui::Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime()
}

// Section 1: A remeasured row outside the built range changes neither the view nor the scrollbar.
#[gpui::test]
fn remeasuring_tall_row_outside_built_range_keeps_view_and_scrollbar_unchanged(
    cx: &mut TestAppContext,
) {
    const MIDDLE_ROWS: usize = 25;
    const COUNT: usize = MIDDLE_ROWS + 2;
    const LAST: usize = COUNT - 1;
    let mut initial = Vec::with_capacity(COUNT);
    initial.push(2_000.);
    initial.extend(std::iter::repeat_n(40., MIDDLE_ROWS));
    initial.push(2_000.);

    let fixture = make_list(cx, initial);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 500.);
    visual.update(|_, cx| cx.set_reduce_motion(true));
    draw(&mut visual);

    // Measure every row so both 2,000 px rows contribute to the scrollbar extent.
    for index in (0..COUNT).step_by(5) {
        visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.scroll_to_item(index, cx));
        });
        draw(&mut visual);
    }
    visual.update(|_, cx| {
        fixture.list.update(cx, |list, cx| list.scroll_to_end(cx));
    });
    draw(&mut visual);

    // Scroll to the middle so both row 0 and row LAST are outside the built range.
    fixture.recorded.borrow_mut().clear();
    visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.scroll_to_item(6, cx));
    });
    draw(&mut visual);
    fixture.clear_events();

    let area = bounds(&mut visual, "LIST");
    let built = visual.read(|cx| fixture.list.read(cx).built_range());
    assert!(
        !built.contains(&0) && !built.contains(&LAST),
        "rows 0 and {LAST} must be outside built range {built:?}"
    );
    let (first_before, rect_before) = first_visible(&mut visual, &fixture, area);
    let active_before = visual.read(|cx| fixture.list.read(cx).active_index());
    let thumb_before = scrollbar_thumb(&mut visual, area);
    assert!(
        thumb_before.size.height > px(30.),
        "thumb must not be clamped to the minimum size: {thumb_before:?}"
    );
    assert!(
        thumb_before.origin.y > area.top() + px(10.),
        "thumb must sit away from the top edge so offset changes are observable: {thumb_before:?}"
    );
    #[cfg(feature = "test-support")]
    let totals_before = visual.read(|cx| fixture.list.read(cx).debug_height_totals());

    // Remeasure the 2,000 px row above the built range after changing its height to 40 px.
    fixture.heights.borrow_mut()[0] = 40.;
    fixture.recorded.borrow_mut().clear();
    visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.remeasure_item(0, cx));
    });
    draw(&mut visual);
    let (first_after_above, rect_after_above) = first_visible(&mut visual, &fixture, area);
    let thumb_after_above = scrollbar_thumb(&mut visual, area);
    assert_eq!(first_after_above, first_before);
    assert_near(
        rect_after_above.top(),
        rect_before.top(),
        0.5,
        "remeasuring a 2,000 px row above the built range must not move the first visible row",
    );
    assert_near(
        thumb_after_above.origin.y,
        thumb_before.origin.y,
        0.5,
        "remeasuring above built range must not change scrollbar offset",
    );
    assert_near(
        thumb_after_above.size.height,
        thumb_before.size.height,
        0.5,
        "remeasuring above built range must not change scrollbar range",
    );
    #[cfg(feature = "test-support")]
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).debug_height_totals()),
        totals_before,
        "height totals must not change when remeasuring a row above the built range"
    );
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        active_before
    );
    assert!(fixture.active_events().is_empty());
    assert!(fixture.follow_events().is_empty());

    // Remeasure the 2,000 px row below the built range after changing its height to 40 px.
    fixture.heights.borrow_mut()[LAST] = 40.;
    fixture.recorded.borrow_mut().clear();
    visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.remeasure_item(LAST, cx));
    });
    draw(&mut visual);
    let (first_after_below, rect_after_below) = first_visible(&mut visual, &fixture, area);
    let thumb_after_below = scrollbar_thumb(&mut visual, area);
    assert_eq!(first_after_below, first_before);
    assert_near(
        rect_after_below.top(),
        rect_before.top(),
        0.5,
        "remeasuring a 2,000 px row below the built range must not move the first visible row",
    );
    assert_near(
        thumb_after_below.origin.y,
        thumb_before.origin.y,
        0.5,
        "remeasuring below built range must not change scrollbar offset",
    );
    assert_near(
        thumb_after_below.size.height,
        thumb_before.size.height,
        0.5,
        "remeasuring below built range must not change scrollbar range",
    );
    #[cfg(feature = "test-support")]
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).debug_height_totals()),
        totals_before,
        "height totals must not change when remeasuring a row below the built range"
    );
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        active_before
    );
    assert!(fixture.active_events().is_empty());
    assert!(fixture.follow_events().is_empty());
}

// Section 2: A huge wheel goes to the end when every row from the view's top to the last row is measured.
#[gpui::test]
fn huge_wheel_with_all_rows_to_end_measured_goes_to_end_and_resumes_following(
    cx: &mut TestAppContext,
) {
    let fixture = make_list(cx, vec![100.; 30]);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 240.);
    visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
    });
    draw(&mut visual);
    let area = bounds(&mut visual, "LIST");

    // Measure every row from 20..30 while leaving earlier rows unmeasured.
    for index in [20, 24, 28, 20] {
        visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.scroll_to_item(index, cx));
        });
        draw(&mut visual);
    }
    assert!(!visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).visible_range().start),
        20
    );
    fixture.clear_events();

    wheel_clear(&mut visual, &fixture, area.center(), 0., -10_000.);

    let last = require_row_bounds(&fixture.recorded, 29);
    assert_near(
        last.bottom(),
        area.bottom(),
        1.0,
        "huge wheel with every row to the end measured must reach the very end",
    );
    assert!(visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert_eq!(fixture.follow_events(), vec![true]);
    assert!(fixture.active_events().is_empty());
}

// Section 2: Without an estimate, a huge wheel over unmeasured tall rows does not skip to the end or resume.
#[gpui::test]
fn huge_wheel_over_unmeasured_tall_rows_without_estimate_does_not_skip_or_resume(
    cx: &mut TestAppContext,
) {
    let fixture = make_list(cx, vec![120.; 5]);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 240.);
    visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
    });
    draw(&mut visual);
    let area = bounds(&mut visual, "LIST");

    visual.update(|_, cx| {
        fixture.list.update(cx, |list, cx| {
            list.pause_following(cx);
            fixture
                .heights
                .borrow_mut()
                .extend(std::iter::repeat_n(120., 80));
            list.push(80, cx);
            list.scroll_to_item(0, cx);
        });
    });
    draw(&mut visual);
    assert!(!visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert!(
        !visual.read(|cx| fixture.list.read(cx).built_range().contains(&84)),
        "last row must remain unmeasured before the wheel"
    );
    let (first_before, _) = first_visible(&mut visual, &fixture, area);
    let active_before = visual.read(|cx| fixture.list.read(cx).active_index());
    fixture.clear_events();

    wheel_clear(&mut visual, &fixture, area.center(), 0., -10_000.);

    let (first_after, _) = first_visible(&mut visual, &fixture, area);
    let visible = visual.read(|cx| fixture.list.read(cx).visible_range());
    assert!(
        first_after > first_before,
        "huge wheel must advance forward: {first_before} -> {first_after}"
    );
    assert!(
        visible.end < 85 && row_bounds(&fixture.recorded, 84).is_none(),
        "huge wheel over unmeasured tall rows without estimate must not jump to the end: {visible:?}"
    );
    assert!(
        !visual.read(|cx| fixture.list.read(cx).is_following_bottom()),
        "paused list must stay paused when the wheel did not reach the measured end"
    );
    assert!(fixture.follow_events().is_empty());
    assert!(fixture.active_events().is_empty());
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        active_before
    );
}

// Section 2: With an estimate smaller than real height, a huge wheel over unmeasured rows does not skip or resume.
#[gpui::test]
fn huge_wheel_over_unmeasured_tall_rows_with_estimate_does_not_skip_or_resume(
    cx: &mut TestAppContext,
) {
    let fixture = make_list(cx, vec![160.; 5]);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 240.);
    visual.update(|_, cx| {
        fixture.list.update(cx, |list, cx| {
            list.set_estimated_item_height(Some((Space::S40, 1.)), cx);
            list.set_keep_at_bottom(true, cx);
        });
    });
    draw(&mut visual);
    let area = bounds(&mut visual, "LIST");

    visual.update(|_, cx| {
        fixture.list.update(cx, |list, cx| {
            list.pause_following(cx);
            fixture
                .heights
                .borrow_mut()
                .extend(std::iter::repeat_n(160., 80));
            list.push(80, cx);
            list.scroll_to_item(0, cx);
        });
    });
    draw(&mut visual);
    assert!(!visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert!(!visual.read(|cx| fixture.list.read(cx).built_range().contains(&84)));
    let (first_before, _) = first_visible(&mut visual, &fixture, area);
    let active_before = visual.read(|cx| fixture.list.read(cx).active_index());
    fixture.clear_events();

    wheel_clear(&mut visual, &fixture, area.center(), 0., -10_000.);

    let (first_after, _) = first_visible(&mut visual, &fixture, area);
    let visible = visual.read(|cx| fixture.list.read(cx).visible_range());
    assert!(
        first_after > first_before,
        "huge wheel must advance forward: {first_before} -> {first_after}"
    );
    assert!(
        visible.end < 85 && row_bounds(&fixture.recorded, 84).is_none(),
        "huge wheel over unmeasured tall rows with estimate must not jump to the end: {visible:?}"
    );
    assert!(!visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert!(fixture.follow_events().is_empty());
    assert!(fixture.active_events().is_empty());
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        active_before
    );
}

// Section 2: Repeating the same huge wheel reaches the end in bounded steps and never moves backward.
#[gpui::test]
fn repeated_huge_wheel_reaches_end_monotonically_in_bounded_steps(cx: &mut TestAppContext) {
    for (estimate, row_height, label) in [
        (None, 120., "without estimate"),
        (Some((Space::S40, 1.)), 160., "with estimate"),
    ] {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![row_height; 5]);
        let mut visual = open_list(&mut app, fixture.list.clone(), 320., 240.);
        visual.update(|_, cx| {
            fixture.list.update(cx, |list, cx| {
                if estimate.is_some() {
                    list.set_estimated_item_height(estimate, cx);
                }
                list.set_keep_at_bottom(true, cx);
            });
        });
        draw(&mut visual);
        let area = bounds(&mut visual, "LIST");

        visual.update(|_, cx| {
            fixture.list.update(cx, |list, cx| {
                list.pause_following(cx);
                fixture
                    .heights
                    .borrow_mut()
                    .extend(std::iter::repeat_n(row_height, 80));
                list.push(80, cx);
                list.scroll_to_item(0, cx);
            });
        });
        draw(&mut visual);
        fixture.clear_events();

        const MAX_STEPS: usize = 85;
        let mut steps = 0usize;
        let mut reached = false;
        let (mut prev_start, mut prev_rect) = first_visible(&mut visual, &fixture, area);

        for _ in 0..MAX_STEPS {
            steps += 1;
            wheel_clear(&mut visual, &fixture, area.center(), 0., -10_000.);
            let (next_start, next_rect) = first_visible(&mut visual, &fixture, area);
            assert!(
                next_start > prev_start
                    || (next_start == prev_start && next_rect.top() < prev_rect.top() - px(0.5)),
                "{label}: step {steps} must move forward (prev=({prev_start}, {:?}), next=({next_start}, {:?}))",
                prev_rect.top(),
                next_rect.top()
            );
            prev_start = next_start;
            prev_rect = next_rect;

            if visual.read(|cx| fixture.list.read(cx).is_following_bottom()) {
                reached = true;
                break;
            }
            assert!(
                fixture.follow_events().is_empty(),
                "{label}: follow state must not change before reaching the end (step {steps})"
            );
        }

        assert!(
            reached,
            "{label}: repeating huge wheel must reach the end within {MAX_STEPS} events"
        );
        assert!(
            steps >= 2,
            "{label}: first huge wheel must not skip unmeasured rows directly to the end (steps={steps})"
        );
        let last = require_row_bounds(&fixture.recorded, 84);
        assert_near(
            last.bottom(),
            area.bottom(),
            1.0,
            &format!("{label}: final step places last row flush at viewport bottom"),
        );
        assert_eq!(fixture.follow_events(), vec![true]);
        assert!(fixture.active_events().is_empty());
    }
}

// Section 2: If the layout after a wheel over unmeasured rows shows the last row's bottom, following resumes.
#[gpui::test]
fn wheel_over_unmeasured_rows_resumes_following_when_layout_shows_last_row_bottom(
    cx: &mut TestAppContext,
) {
    let fixture = make_list(cx, vec![20.; 20]);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 240.);
    visual.update(|_, cx| {
        fixture.list.update(cx, |list, cx| {
            list.set_estimated_item_height(Some((Space::S48, 1.)), cx);
            list.set_keep_at_bottom(true, cx);
        });
    });
    draw(&mut visual);
    let area = bounds(&mut visual, "LIST");

    // Scroll up to the top so a newly pushed tail row stays outside overdraw and unmeasured.
    wheel_clear(&mut visual, &fixture, area.center(), 0., 180.);
    assert!(!visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    fixture.heights.borrow_mut().push(20.);
    visual.update(|_, cx| fixture.list.update(cx, |list, cx| list.push(1, cx)));
    draw(&mut visual);
    assert!(
        !visual.read(|cx| fixture.list.read(cx).built_range().contains(&20)),
        "row 20 must remain unmeasured before the wheel"
    );
    fixture.clear_events();

    // The 48 px estimate overshoots the 20 px real height, so layout reveals row 20's bottom.
    wheel_clear(&mut visual, &fixture, area.center(), 0., -10_000.);

    let last = require_row_bounds(&fixture.recorded, 20);
    assert!(
        last.bottom() <= area.bottom() + px(1.0),
        "layout must show the bottom of the last row: {last:?} vs {area:?}"
    );
    assert!(
        visual.read(|cx| fixture.list.read(cx).is_following_bottom()),
        "showing the last row's bottom after a wheel must resume following"
    );
    assert_eq!(fixture.follow_events(), vec![true]);
    assert!(fixture.active_events().is_empty());
}

// Section 2: scroll_to_end, End, and dragging the scrollbar to its end still reach the end over unmeasured rows.
#[gpui::test]
fn scroll_to_end_end_key_and_scrollbar_drag_still_reach_end_over_unmeasured_rows(
    cx: &mut TestAppContext,
) {
    let fixture = make_list(cx, vec![120.; 5]);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 240.);
    visual.update(|_, cx| {
        cx.set_reduce_motion(true);
        fixture
            .list
            .update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
    });
    draw(&mut visual);
    focus_list(&mut visual, &fixture.list);
    let area = bounds(&mut visual, "LIST");

    let push_unmeasured_and_go_top = |visual: &mut VisualTestContext, fixture: &ListFixture| {
        fixture
            .heights
            .borrow_mut()
            .extend(std::iter::repeat_n(120., 80));
        visual.update(|_, cx| {
            fixture.list.update(cx, |list, cx| {
                list.pause_following(cx);
                list.push(80, cx);
                list.scroll_to_item(0, cx);
            });
        });
        draw(visual);
        fixture.clear_events();
        let last = fixture.heights.borrow().len() - 1;
        assert!(
            !visual.read(|cx| fixture.list.read(cx).built_range().contains(&last)),
            "row {last} must be unmeasured"
        );
        last
    };

    // 1. scroll_to_end()
    let last = push_unmeasured_and_go_top(&mut visual, &fixture);
    fixture.recorded.borrow_mut().clear();
    visual.update(|_, cx| {
        fixture.list.update(cx, |list, cx| list.scroll_to_end(cx));
    });
    draw(&mut visual);
    assert_near(
        require_row_bounds(&fixture.recorded, last).bottom(),
        area.bottom(),
        1.0,
        "scroll_to_end must reach the last unmeasured row",
    );
    assert!(visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert_eq!(fixture.follow_events(), vec![true]);

    // 2. `end` key
    let last = push_unmeasured_and_go_top(&mut visual, &fixture);
    key_clear(&mut visual, &fixture, "end");
    assert_near(
        require_row_bounds(&fixture.recorded, last).bottom(),
        area.bottom(),
        1.0,
        "end key must reach the last unmeasured row",
    );
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(last)
    );
    assert!(visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert_eq!(fixture.follow_events(), vec![true]);

    // 3. Dragging the scrollbar thumb to its end
    let last = push_unmeasured_and_go_top(&mut visual, &fixture);
    let thumb = scrollbar_thumb(&mut visual, area);
    let grab = thumb.center();
    fixture.recorded.borrow_mut().clear();
    drag_thumb(&mut visual, grab, point(grab.x, area.bottom() + px(10.)));
    assert_near(
        require_row_bounds(&fixture.recorded, last).bottom(),
        area.bottom(),
        1.0,
        "dragging the scrollbar to its end must reach the last unmeasured row",
    );
    assert!(visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert_eq!(fixture.follow_events(), vec![true]);
}

// Section 3: Tall first row reads with all four keys, stops at top, and advances at bottom.
#[gpui::test]
fn tall_first_row_reads_with_all_four_keys_and_stops_at_top_and_advances_at_bottom(
    cx: &mut TestAppContext,
) {
    let fixture = make_list(cx, vec![640., 40., 40.]);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 200.);
    draw(&mut visual);
    focus_list(&mut visual, &fixture.list);
    let area = bounds(&mut visual, "LIST");
    let step = line_step(&mut visual);
    let page = px(200. * 0.9);
    assert!(
        step < px(150.),
        "expected 3 line heights to be well below the tall row remainder: {step:?}"
    );
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );
    assert_near(
        require_row_bounds(&fixture.recorded, 0).top(),
        area.top(),
        0.5,
        "tall first row starts at top",
    );

    // `up` and `pageup` at the list's first row do nothing.
    fixture.clear_events();
    key_clear(&mut visual, &fixture, "up");
    assert_eq!(first_visible(&mut visual, &fixture, area).0, 0);
    assert_near(
        require_row_bounds(&fixture.recorded, 0).top(),
        area.top(),
        0.5,
        "up at first row top moves nothing",
    );
    key_clear(&mut visual, &fixture, "pageup");
    assert_eq!(first_visible(&mut visual, &fixture, area).0, 0);
    assert_near(
        require_row_bounds(&fixture.recorded, 0).top(),
        area.top(),
        0.5,
        "pageup at first row top moves nothing",
    );
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );
    assert!(fixture.active_events().is_empty());
    assert!(fixture.follow_events().is_empty());

    // `down` and `up` read by 3 line heights without changing active row.
    key_clear(&mut visual, &fixture, "down");
    assert_near(
        require_row_bounds(&fixture.recorded, 0).top(),
        area.top() - step,
        1.0,
        "down scrolls tall first row by 3 line heights",
    );
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );
    assert!(fixture.active_events().is_empty());

    key_clear(&mut visual, &fixture, "up");
    assert_near(
        require_row_bounds(&fixture.recorded, 0).top(),
        area.top(),
        1.0,
        "up scrolls tall first row back up by 3 line heights",
    );
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );
    assert!(fixture.active_events().is_empty());

    // `pagedown` and `pageup` read by 0.9 of the view height without changing active row.
    key_clear(&mut visual, &fixture, "pagedown");
    assert_near(
        require_row_bounds(&fixture.recorded, 0).top(),
        area.top() - page,
        1.0,
        "pagedown scrolls tall first row by 0.9 of viewport height",
    );
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );
    assert!(fixture.active_events().is_empty());

    key_clear(&mut visual, &fixture, "pageup");
    assert_near(
        require_row_bounds(&fixture.recorded, 0).top(),
        area.top(),
        1.0,
        "pageup scrolls tall first row back up by 0.9 of viewport height",
    );
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );
    assert!(fixture.active_events().is_empty());

    // `down` at the bottom edge of row 0 advances to row 1.
    wheel_clear(&mut visual, &fixture, area.center(), 0., -440.);
    assert_near(
        require_row_bounds(&fixture.recorded, 0).bottom(),
        area.bottom(),
        1.0,
        "row 0 sits at bottom edge",
    );
    fixture.clear_events();
    key_clear(&mut visual, &fixture, "down");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(1)
    );
    assert_eq!(fixture.active_events(), vec![Some(1)]);

    // Arriving back at row 0 from below shows its top; `pagedown` at its bottom edge advances to row 1.
    key_clear(&mut visual, &fixture, "up");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );
    assert_near(
        require_row_bounds(&fixture.recorded, 0).top(),
        area.top(),
        1.0,
        "arriving at tall row 0 from below shows its top",
    );
    wheel_clear(&mut visual, &fixture, area.center(), 0., -440.);
    fixture.clear_events();
    key_clear(&mut visual, &fixture, "pagedown");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(1)
    );
    assert_eq!(fixture.active_events(), vec![Some(1)]);
    assert!(!visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert!(fixture.follow_events().is_empty());
}

// Section 3: Tall middle row reads with all four keys, arrives top-aligned, and moves on at both edges.
#[gpui::test]
fn tall_middle_row_reads_with_all_four_keys_and_moves_on_at_both_edges(cx: &mut TestAppContext) {
    let fixture = make_list(cx, vec![40., 640., 40.]);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 200.);
    draw(&mut visual);
    focus_list(&mut visual, &fixture.list);
    let area = bounds(&mut visual, "LIST");
    let step = line_step(&mut visual);
    let page = px(200. * 0.9);

    // Arrive from above: shows row 1's top.
    key_clear(&mut visual, &fixture, "down");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(1)
    );
    assert_near(
        require_row_bounds(&fixture.recorded, 1).top(),
        area.top(),
        1.0,
        "arriving at tall middle row from above shows its top",
    );
    fixture.clear_events();

    // `down`, then `up`, then `up` at row 1's top edge moves to row 0.
    key_clear(&mut visual, &fixture, "down");
    assert_near(
        require_row_bounds(&fixture.recorded, 1).top(),
        area.top() - step,
        1.0,
        "down reads tall middle row by 3 line heights",
    );
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(1)
    );
    assert!(fixture.active_events().is_empty());

    key_clear(&mut visual, &fixture, "up");
    assert_near(
        require_row_bounds(&fixture.recorded, 1).top(),
        area.top(),
        1.0,
        "up returns tall middle row to its top",
    );
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(1)
    );
    assert!(fixture.active_events().is_empty());

    key_clear(&mut visual, &fixture, "up");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );
    assert_eq!(fixture.active_events(), vec![Some(0)]);
    assert_near(
        require_row_bounds(&fixture.recorded, 0).top(),
        area.top(),
        1.0,
        "up at tall middle row top moves to row 0",
    );

    // Arrive from below: shows row 1's top.
    key_clear(&mut visual, &fixture, "end");
    key_clear(&mut visual, &fixture, "up");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(1)
    );
    assert_near(
        require_row_bounds(&fixture.recorded, 1).top(),
        area.top(),
        1.0,
        "arriving at tall middle row from below shows its top",
    );
    fixture.clear_events();

    // `pagedown`, then `pageup`, then `pageup` at row 1's top edge moves to row 0.
    key_clear(&mut visual, &fixture, "pagedown");
    assert_near(
        require_row_bounds(&fixture.recorded, 1).top(),
        area.top() - page,
        1.0,
        "pagedown reads tall middle row by 0.9 of viewport height",
    );
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(1)
    );
    assert!(fixture.active_events().is_empty());

    key_clear(&mut visual, &fixture, "pageup");
    assert_near(
        require_row_bounds(&fixture.recorded, 1).top(),
        area.top(),
        1.0,
        "pageup returns tall middle row to its top",
    );
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(1)
    );
    assert!(fixture.active_events().is_empty());

    key_clear(&mut visual, &fixture, "pageup");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );
    assert_eq!(fixture.active_events(), vec![Some(0)]);

    // `down` and `pagedown` at row 1's bottom edge move to row 2.
    for key in ["down", "pagedown"] {
        key_clear(&mut visual, &fixture, "home");
        key_clear(&mut visual, &fixture, "down");
        wheel_clear(&mut visual, &fixture, area.center(), 0., -440.);
        assert_near(
            require_row_bounds(&fixture.recorded, 1).bottom(),
            area.bottom(),
            1.0,
            "row 1 sits at bottom edge",
        );
        fixture.clear_events();
        key_clear(&mut visual, &fixture, key);
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(2),
            "{key} at tall middle row bottom must advance to row 2"
        );
        assert_eq!(fixture.active_events(), vec![Some(2)]);
        assert_near(
            require_row_bounds(&fixture.recorded, 2).bottom(),
            area.bottom(),
            1.0,
            "row 2 is revealed at bottom",
        );
    }
    assert!(!visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert!(fixture.follow_events().is_empty());
}

// Section 3: Tall last row (following off) reads with all four keys and stops at list bottom.
#[gpui::test]
fn tall_last_row_reads_with_all_four_keys_and_stops_at_bottom_without_following(
    cx: &mut TestAppContext,
) {
    let fixture = make_list(cx, vec![40., 40., 640.]);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 200.);
    draw(&mut visual);
    focus_list(&mut visual, &fixture.list);
    let area = bounds(&mut visual, "LIST");
    let step = line_step(&mut visual);
    let page = px(200. * 0.9);

    key_clear(&mut visual, &fixture, "down");
    key_clear(&mut visual, &fixture, "down");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2)
    );
    assert_near(
        require_row_bounds(&fixture.recorded, 2).top(),
        area.top(),
        1.0,
        "arriving at tall last row from above shows its top",
    );
    fixture.clear_events();

    // `down` and `up` read inside row 2; `up` at row 2's top edge moves to row 1.
    key_clear(&mut visual, &fixture, "down");
    assert_near(
        require_row_bounds(&fixture.recorded, 2).top(),
        area.top() - step,
        1.0,
        "down reads tall last row by 3 line heights",
    );
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2)
    );
    assert!(fixture.active_events().is_empty());

    key_clear(&mut visual, &fixture, "up");
    assert_near(
        require_row_bounds(&fixture.recorded, 2).top(),
        area.top(),
        1.0,
        "up returns tall last row to its top",
    );
    key_clear(&mut visual, &fixture, "up");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(1)
    );
    assert_eq!(fixture.active_events(), vec![Some(1)]);

    // `pagedown` and `pageup` read inside row 2; `pageup` at row 2's top edge moves to row 1.
    key_clear(&mut visual, &fixture, "down");
    fixture.clear_events();
    key_clear(&mut visual, &fixture, "pagedown");
    assert_near(
        require_row_bounds(&fixture.recorded, 2).top(),
        area.top() - page,
        1.0,
        "pagedown reads tall last row by 0.9 of viewport height",
    );
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2)
    );
    assert!(fixture.active_events().is_empty());

    key_clear(&mut visual, &fixture, "pageup");
    assert_near(
        require_row_bounds(&fixture.recorded, 2).top(),
        area.top(),
        1.0,
        "pageup returns tall last row to its top",
    );
    key_clear(&mut visual, &fixture, "pageup");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(1)
    );
    assert_eq!(fixture.active_events(), vec![Some(1)]);

    // At the bottom of the last row, `down` and `pagedown` move nothing.
    key_clear(&mut visual, &fixture, "down");
    wheel_clear(&mut visual, &fixture, area.center(), 0., -440.);
    assert_near(
        require_row_bounds(&fixture.recorded, 2).bottom(),
        area.bottom(),
        1.0,
        "row 2 sits at bottom edge",
    );
    fixture.clear_events();
    for key in ["down", "pagedown"] {
        key_clear(&mut visual, &fixture, key);
        assert_near(
            require_row_bounds(&fixture.recorded, 2).bottom(),
            area.bottom(),
            1.0,
            &format!("{key} at list's last row bottom moves nothing"),
        );
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(2)
        );
    }
    assert!(fixture.active_events().is_empty());
    assert!(!visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert!(fixture.follow_events().is_empty());
}

// Section 3: A step larger than what remains in a tall row is cut short at the row's edge.
#[gpui::test]
fn tall_row_step_is_cut_short_at_top_and_bottom_edges(cx: &mut TestAppContext) {
    let fixture = make_list(cx, vec![40., 640., 40.]);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 200.);
    draw(&mut visual);
    focus_list(&mut visual, &fixture.list);
    let area = bounds(&mut visual, "LIST");
    let step = line_step(&mut visual);
    let short_line = (f32::from(step) * 0.4).max(1.);
    let short_page = 200. * 0.25;

    key_clear(&mut visual, &fixture, "down");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(1)
    );
    let cases = [
        ("down", -(440. - short_line), true),
        ("up", -short_line, false),
        ("pagedown", -(440. - short_page), true),
        ("pageup", -short_page, false),
    ];
    for (key, wheel_delta, to_bottom) in cases {
        key_clear(&mut visual, &fixture, "home");
        key_clear(&mut visual, &fixture, "down");
        wheel_clear(&mut visual, &fixture, area.center(), 0., wheel_delta);
        let row1_before = require_row_bounds(&fixture.recorded, 1);
        if to_bottom {
            assert_near(
                row1_before.bottom(),
                area.bottom() + px(440. + wheel_delta),
                1.0,
                &format!("{key} starts closer to bottom edge than a full step"),
            );
        } else {
            assert_near(
                row1_before.top(),
                area.top() + px(wheel_delta),
                1.0,
                &format!("{key} starts closer to top edge than a full step"),
            );
        }
        fixture.clear_events();

        key_clear(&mut visual, &fixture, key);

        let row1 = require_row_bounds(&fixture.recorded, 1);
        if to_bottom {
            assert_near(
                row1.bottom(),
                area.bottom(),
                1.0,
                &format!("{key} must stop at tall row's bottom edge without overshooting"),
            );
            assert!(
                row_bounds(&fixture.recorded, 2).is_none_or(|r| r.top() >= area.bottom() - px(1.0)),
                "{key} cut short at bottom must not reveal row 2"
            );
        } else {
            assert_near(
                row1.top(),
                area.top(),
                1.0,
                &format!("{key} must stop at tall row's top edge without overshooting"),
            );
            assert!(
                row_bounds(&fixture.recorded, 0).is_none_or(|r| r.bottom() <= area.top() + px(1.0)),
                "{key} cut short at top must not reveal row 0"
            );
        }
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(1),
            "{key} cut short at edge must keep active row on 1"
        );
        assert!(fixture.active_events().is_empty());
        assert!(fixture.follow_events().is_empty());
    }
}

// Section 3: home and end behave as today while reading inside a tall row.
#[gpui::test]
fn tall_row_home_and_end_jump_as_today(cx: &mut TestAppContext) {
    let fixture = make_list(cx, vec![40., 640., 40.]);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 200.);
    draw(&mut visual);
    focus_list(&mut visual, &fixture.list);
    let area = bounds(&mut visual, "LIST");

    key_clear(&mut visual, &fixture, "down");
    wheel_clear(&mut visual, &fixture, area.center(), 0., -150.);
    fixture.clear_events();

    key_clear(&mut visual, &fixture, "end");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2)
    );
    assert_eq!(fixture.active_events(), vec![Some(2)]);
    assert_near(
        require_row_bounds(&fixture.recorded, 2).bottom(),
        area.bottom(),
        1.0,
        "end jumps from inside tall row to last row",
    );

    key_clear(&mut visual, &fixture, "up");
    wheel_clear(&mut visual, &fixture, area.center(), 0., -150.);
    fixture.clear_events();

    key_clear(&mut visual, &fixture, "home");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );
    assert_eq!(fixture.active_events(), vec![Some(0)]);
    assert_near(
        require_row_bounds(&fixture.recorded, 0).top(),
        area.top(),
        1.0,
        "home jumps from inside tall row to first row",
    );
}

// Section 3: A row equal to the view height is not tall, and a tall active row wholly out of view moves as today.
#[gpui::test]
fn non_tall_row_and_tall_row_scrolled_wholly_out_of_view_behave_as_today(cx: &mut TestAppContext) {
    // Part A: row height equal to viewport height (200 px) is not tall.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![200., 200., 200.]);
        let mut visual = open_list(&mut app, fixture.list.clone(), 320., 200.);
        draw(&mut visual);
        focus_list(&mut visual, &fixture.list);
        fixture.clear_events();

        key_clear(&mut visual, &fixture, "down");
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(1)
        );
        key_clear(&mut visual, &fixture, "up");
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(0)
        );
        key_clear(&mut visual, &fixture, "pagedown");
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(1)
        );
        key_clear(&mut visual, &fixture, "pageup");
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(0)
        );
        assert_eq!(
            fixture.active_events(),
            vec![Some(1), Some(0), Some(1), Some(0)]
        );
    }

    // Part B: tall active row wheeled wholly above the viewport behaves as today on `down`.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![40., 640., 40., 40., 40., 40., 40., 40.]);
        let mut visual = open_list(&mut app, fixture.list.clone(), 320., 200.);
        draw(&mut visual);
        focus_list(&mut visual, &fixture.list);
        let area = bounds(&mut visual, "LIST");

        key_clear(&mut visual, &fixture, "down");
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(1)
        );
        const MAX_WHEELS: usize = 8;
        for _ in 0..MAX_WHEELS {
            wheel_clear(&mut visual, &fixture, area.center(), 0., -700.);
            if !visual.read(|cx| fixture.list.read(cx).visible_range().contains(&1)) {
                break;
            }
        }
        assert!(
            !visual.read(|cx| fixture.list.read(cx).visible_range().contains(&1)),
            "tall active row 1 must be wholly out of view above within {MAX_WHEELS} wheel events"
        );
        fixture.clear_events();

        key_clear(&mut visual, &fixture, "down");
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(2),
            "down on a tall active row wholly out of view must move to the next row"
        );
        assert_eq!(fixture.active_events(), vec![Some(2)]);
        assert_near(
            require_row_bounds(&fixture.recorded, 2).top(),
            area.top(),
            1.0,
            "moved-to row 2 is revealed at the top",
        );
    }

    // Part C: tall active row wheeled wholly below the viewport behaves as today on `up`.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![40., 40., 40., 40., 40., 40., 40., 640., 40.]);
        let mut visual = open_list(&mut app, fixture.list.clone(), 320., 200.);
        draw(&mut visual);
        focus_list(&mut visual, &fixture.list);
        let area = bounds(&mut visual, "LIST");

        visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.set_active(Some(7), Reveal::Nearest, cx));
        });
        draw(&mut visual);
        wheel_clear(&mut visual, &fixture, area.center(), 0., 700.);
        assert!(
            !visual.read(|cx| fixture.list.read(cx).visible_range().contains(&7)),
            "tall active row 7 must be wholly out of view below"
        );
        fixture.clear_events();

        key_clear(&mut visual, &fixture, "up");
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(6),
            "up on a tall active row wholly out of view must move to the previous row"
        );
        assert_eq!(fixture.active_events(), vec![Some(6)]);
        assert_near(
            require_row_bounds(&fixture.recorded, 6).bottom(),
            area.bottom(),
            1.0,
            "moved-to row 6 is revealed at the bottom",
        );
    }
}

// Section 3: Following transitions while reading a tall last row.
#[gpui::test]
fn tall_last_row_following_transitions_when_reading_up_and_down(cx: &mut TestAppContext) {
    let fixture = make_list(cx, vec![40., 40., 640.]);
    let mut host = open_in_host(cx, fixture.list.clone(), 320., 200.);
    host.visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
    });
    draw(&mut host.visual);
    focus_list(&mut host.visual, &fixture.list);
    let area = bounds(&mut host.visual, "LIST");
    let step = line_step(&mut host.visual);
    let page = px(200. * 0.9);

    assert!(
        host.visual
            .read(|cx| fixture.list.read(cx).is_following_bottom())
    );
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2)
    );
    assert_near(
        require_row_bounds(&fixture.recorded, 2).bottom(),
        area.bottom(),
        1.0,
        "tall last row starts at the very end",
    );
    assert_eq!(fixture.follow_events(), vec![true]);
    fixture.clear_events();

    // Case A: Reading up from the end pauses following.
    key_clear(&mut host.visual, &fixture, "up");
    assert_near(
        require_row_bounds(&fixture.recorded, 2).bottom(),
        area.bottom() + step,
        1.0,
        "up from the end reads up 3 line heights in the tall last row",
    );
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2)
    );
    assert!(
        !host
            .visual
            .read(|cx| fixture.list.read(cx).is_following_bottom())
    );
    assert_eq!(fixture.follow_events(), vec![false]);
    assert!(fixture.active_events().is_empty());

    // Case B: Reading down to the bottom of the last row resumes following.
    key_clear(&mut host.visual, &fixture, "down");
    assert_near(
        require_row_bounds(&fixture.recorded, 2).bottom(),
        area.bottom(),
        1.0,
        "down returns to the bottom of the tall last row",
    );
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2)
    );
    assert!(
        host.visual
            .read(|cx| fixture.list.read(cx).is_following_bottom())
    );
    assert_eq!(fixture.follow_events(), vec![false, true]);
    assert!(fixture.active_events().is_empty());

    // `pageup` from the end pauses; `pagedown` to the bottom resumes.
    key_clear(&mut host.visual, &fixture, "pageup");
    assert_near(
        require_row_bounds(&fixture.recorded, 2).bottom(),
        area.bottom() + page,
        1.0,
        "pageup from the end reads up 0.9 of viewport height",
    );
    assert!(
        !host
            .visual
            .read(|cx| fixture.list.read(cx).is_following_bottom())
    );
    assert_eq!(fixture.follow_events(), vec![false, true, false]);
    assert!(fixture.active_events().is_empty());

    key_clear(&mut host.visual, &fixture, "pagedown");
    assert_near(
        require_row_bounds(&fixture.recorded, 2).bottom(),
        area.bottom(),
        1.0,
        "pagedown reaches the bottom of the tall last row",
    );
    assert!(
        host.visual
            .read(|cx| fixture.list.read(cx).is_following_bottom())
    );
    assert_eq!(fixture.follow_events(), vec![false, true, false, true]);
    assert!(fixture.active_events().is_empty());

    // Reading down partway while paused stays paused until reaching the bottom.
    wheel_clear(&mut host.visual, &fixture, area.center(), 0., 300.);
    assert!(
        !host
            .visual
            .read(|cx| fixture.list.read(cx).is_following_bottom())
    );
    fixture.clear_events();

    key_clear(&mut host.visual, &fixture, "pagedown");
    assert_near(
        require_row_bounds(&fixture.recorded, 2).bottom(),
        area.bottom() + px(120.),
        1.0,
        "first pagedown stops 120 px above bottom",
    );
    assert!(
        !host
            .visual
            .read(|cx| fixture.list.read(cx).is_following_bottom())
    );
    assert!(fixture.follow_events().is_empty());
    assert!(fixture.active_events().is_empty());

    key_clear(&mut host.visual, &fixture, "pagedown");
    assert_near(
        require_row_bounds(&fixture.recorded, 2).bottom(),
        area.bottom(),
        1.0,
        "second pagedown reaches the bottom",
    );
    assert!(
        host.visual
            .read(|cx| fixture.list.read(cx).is_following_bottom())
    );
    assert_eq!(fixture.follow_events(), vec![true]);
    assert!(fixture.active_events().is_empty());

    // Case C: Tab shows top of tall last row while still following; reading down keeps following.
    focus_before(&mut host);
    fixture.clear_events();
    key_clear(&mut host.visual, &fixture, "tab");
    assert!(is_list_focused(&mut host.visual, &fixture.list));
    assert_near(
        require_row_bounds(&fixture.recorded, 2).top(),
        area.top(),
        1.0,
        "tab entry on a following list shows top of tall last row",
    );
    assert!(
        host.visual
            .read(|cx| fixture.list.read(cx).is_following_bottom())
    );
    assert!(fixture.follow_events().is_empty());
    assert!(fixture.active_events().is_empty());

    key_clear(&mut host.visual, &fixture, "down");
    assert_near(
        require_row_bounds(&fixture.recorded, 2).top(),
        area.top() - step,
        1.0,
        "down reads tall last row from its top",
    );
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2)
    );
    assert!(
        host.visual
            .read(|cx| fixture.list.read(cx).is_following_bottom())
    );
    assert!(fixture.follow_events().is_empty());
    assert!(fixture.active_events().is_empty());

    key_clear(&mut host.visual, &fixture, "pagedown");
    assert_near(
        require_row_bounds(&fixture.recorded, 2).top(),
        area.top() - step - page,
        1.0,
        "pagedown continues reading tall last row",
    );
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2)
    );
    assert!(
        host.visual
            .read(|cx| fixture.list.read(cx).is_following_bottom())
    );
    assert!(fixture.follow_events().is_empty());
    assert!(fixture.active_events().is_empty());
}

// Section 3: Clicking in a tall row that fills the view does not move the view.
#[gpui::test]
fn clicking_tall_row_that_fills_view_does_not_move_view(cx: &mut TestAppContext) {
    let fixture = make_list(cx, vec![40., 640., 40.]);
    let mut host = open_in_host(cx, fixture.list.clone(), 320., 200.);
    draw(&mut host.visual);
    let area = bounds(&mut host.visual, "LIST");

    // Scroll into the middle of row 1 so it fills the entire viewport.
    wheel_clear(&mut host.visual, &fixture, area.center(), 0., -260.);
    let row1_before = require_row_bounds(&fixture.recorded, 1);
    assert!(
        row1_before.top() < area.top() - px(100.)
            && row1_before.bottom() > area.bottom() + px(100.),
        "tall row 1 must fill the viewport before clicking: {row1_before:?} vs {area:?}"
    );
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );
    focus_before(&mut host);
    fixture.clear_events();

    // First click focuses the list, activates row 1, and leaves the scroll position unchanged.
    let target = visible_center(row1_before, area);
    fixture.recorded.borrow_mut().clear();
    click_point(&mut host.visual, target);
    let (first_after, row1_after) = first_visible(&mut host.visual, &fixture, area);
    assert_eq!(first_after, 1);
    assert_near(
        row1_after.top(),
        row1_before.top(),
        0.5,
        "clicking inside a tall row that fills the view must not jump to its top",
    );
    assert!(is_list_focused(&mut host.visual, &fixture.list));
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(1)
    );
    assert_eq!(fixture.active_events(), vec![Some(1)]);
    assert_eq!(fixture.activated_events(), vec![1]);
    assert!(fixture.follow_events().is_empty());

    // Clicking again while row 1 is already active keeps the view stationary too.
    fixture.recorded.borrow_mut().clear();
    click_point(&mut host.visual, target);
    assert_near(
        require_row_bounds(&fixture.recorded, 1).top(),
        row1_before.top(),
        0.5,
        "second click inside tall active row must not move the view",
    );
    assert_eq!(fixture.active_events(), vec![Some(1)]);
    assert_eq!(fixture.activated_events(), vec![1, 1]);
}

// Section 3: Tab returning to a tall active row that fills the view does not move it,
// except on a following list where the tall last row shows its top.
#[gpui::test]
fn tab_returning_to_tall_active_row_that_fills_view_does_not_move_it(cx: &mut TestAppContext) {
    // Part A: keep_at_bottom off, tall middle row fills the view.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![40., 640., 40.]);
        let mut host = open_in_host(&mut app, fixture.list.clone(), 320., 200.);
        draw(&mut host.visual);
        let area = bounds(&mut host.visual, "LIST");

        host.visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.set_active(Some(1), Reveal::Nearest, cx));
        });
        draw(&mut host.visual);
        wheel_clear(&mut host.visual, &fixture, area.center(), 0., -200.);
        let row1_before = require_row_bounds(&fixture.recorded, 1);
        assert!(
            row1_before.top() < area.top() - px(100.)
                && row1_before.bottom() > area.bottom() + px(100.),
            "tall row 1 must fill the view: {row1_before:?} vs {area:?}"
        );
        focus_before(&mut host);
        fixture.clear_events();

        key_clear(&mut host.visual, &fixture, "tab");
        assert!(is_list_focused(&mut host.visual, &fixture.list));
        assert_eq!(
            host.visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(1)
        );
        assert_near(
            require_row_bounds(&fixture.recorded, 1).top(),
            row1_before.top(),
            0.5,
            "tab returning to a tall active row filling the view must not move it",
        );
        assert!(fixture.active_events().is_empty());
        assert!(fixture.follow_events().is_empty());

        key_clear(&mut host.visual, &fixture, "tab");
        assert!(
            host.visual
                .update(|window, _| host.after.is_focused(window)),
            "tab must leave the list"
        );
        key_clear(&mut host.visual, &fixture, "shift-tab");
        assert!(is_list_focused(&mut host.visual, &fixture.list));
        assert_near(
            require_row_bounds(&fixture.recorded, 1).top(),
            row1_before.top(),
            0.5,
            "shift-tab returning to a tall active row filling the view must not move it",
        );
        assert!(fixture.active_events().is_empty());
        assert!(fixture.follow_events().is_empty());
    }

    // Part B: keep_at_bottom on, paused on a tall non-last row filling the view.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![40., 640., 40.]);
        let mut host = open_in_host(&mut app, fixture.list.clone(), 320., 200.);
        host.visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
        });
        draw(&mut host.visual);
        let area = bounds(&mut host.visual, "LIST");

        host.visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.set_active(Some(1), Reveal::Nearest, cx));
        });
        draw(&mut host.visual);
        assert!(
            !host
                .visual
                .read(|cx| fixture.list.read(cx).is_following_bottom())
        );
        wheel_clear(&mut host.visual, &fixture, area.center(), 0., -200.);
        let row1_before = require_row_bounds(&fixture.recorded, 1);
        focus_before(&mut host);
        fixture.clear_events();

        key_clear(&mut host.visual, &fixture, "tab");
        assert!(is_list_focused(&mut host.visual, &fixture.list));
        assert_near(
            require_row_bounds(&fixture.recorded, 1).top(),
            row1_before.top(),
            0.5,
            "tab returning to a paused tall non-last row filling the view must not move it",
        );
        assert!(
            !host
                .visual
                .read(|cx| fixture.list.read(cx).is_following_bottom())
        );
        assert!(fixture.active_events().is_empty());
        assert!(fixture.follow_events().is_empty());
    }

    // Part C: exception — on a following list, tab entering on the tall last row shows its top.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![40., 40., 640.]);
        let mut host = open_in_host(&mut app, fixture.list.clone(), 320., 200.);
        host.visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
        });
        draw(&mut host.visual);
        let area = bounds(&mut host.visual, "LIST");
        assert!(
            host.visual
                .read(|cx| fixture.list.read(cx).is_following_bottom())
        );
        assert_near(
            require_row_bounds(&fixture.recorded, 2).bottom(),
            area.bottom(),
            1.0,
            "tall last row starts pinned to bottom",
        );
        focus_before(&mut host);
        fixture.clear_events();

        key_clear(&mut host.visual, &fixture, "tab");
        assert!(is_list_focused(&mut host.visual, &fixture.list));
        assert_near(
            require_row_bounds(&fixture.recorded, 2).top(),
            area.top(),
            1.0,
            "on a following list, tab to the tall last row must still show its top",
        );
        assert!(
            host.visual
                .read(|cx| fixture.list.read(cx).is_following_bottom())
        );
        assert!(fixture.active_events().is_empty());
        assert!(fixture.follow_events().is_empty());
    }
}

// Step 1: Two keys in sequence without a frame drawn by the test — reaching the end and then `up` / `pageup`.
#[gpui::test]
fn consecutive_keys_reaching_end_then_up_read_up_from_end(cx: &mut TestAppContext) {
    for (keep_at_bottom, reach_key, back_key, wheel_up, expected_follow, label) in [
        (
            true,
            "down",
            "up",
            20.,
            vec![true, false],
            "following down then up",
        ),
        (
            true,
            "pagedown",
            "pageup",
            100.,
            vec![true, false],
            "following pagedown then pageup",
        ),
        (
            false,
            "down",
            "up",
            20.,
            vec![],
            "non-following down then up",
        ),
        (
            false,
            "pagedown",
            "pageup",
            100.,
            vec![],
            "non-following pagedown then pageup",
        ),
    ] {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![40., 40., 640.]);
        let mut visual = open_list(&mut app, fixture.list.clone(), 320., 200.);
        if keep_at_bottom {
            visual.update(|_, cx| {
                fixture
                    .list
                    .update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
            });
        } else {
            visual.update(|_, cx| {
                fixture
                    .list
                    .update(cx, |list, cx| list.set_active(Some(2), Reveal::Nearest, cx));
            });
        }
        draw(&mut visual);
        focus_list(&mut visual, &fixture.list);
        let area = bounds(&mut visual, "LIST");
        let step = line_step(&mut visual);
        let page = px(200. * 0.9);
        let back_distance = if back_key == "up" { step } else { page };
        assert!(
            px(wheel_up) < back_distance,
            "{label}: wheel_up must be smaller than step so {reach_key} reaches the end"
        );

        if keep_at_bottom {
            wheel_clear(&mut visual, &fixture, area.center(), 0., wheel_up);
            assert!(
                !visual.read(|cx| fixture.list.read(cx).is_following_bottom()),
                "{label}: list must be paused before the two keys"
            );
        } else {
            wheel_clear(&mut visual, &fixture, area.center(), 0., -(440. - wheel_up));
        }
        assert_near(
            require_row_bounds(&fixture.recorded, 2).bottom(),
            area.bottom() + px(wheel_up),
            0.5,
            &format!("{label}: starts {wheel_up} px above the end"),
        );

        let first_key = parse_key(&mut visual, reach_key);
        let second_key = parse_key(&mut visual, back_key);
        fixture.recorded.borrow_mut().clear();
        fixture.clear_events();
        visual.update(|window, cx| {
            window.dispatch_keystroke(first_key, cx);
            window.dispatch_keystroke(second_key, cx);
        });
        draw(&mut visual);

        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(2),
            "{label}: {back_key} after reaching end must stay on tall last row"
        );
        assert!(
            fixture.active_events().is_empty(),
            "{label}: unexpected ActiveChanged: {:?}",
            fixture.active_events()
        );
        assert_near(
            require_row_bounds(&fixture.recorded, 2).bottom(),
            area.bottom() + back_distance,
            1.0,
            &format!("{label}: {back_key} must read up from the end of the tall last row"),
        );
        assert!(
            !visual.read(|cx| fixture.list.read(cx).is_following_bottom()),
            "{label}: {back_key} from end must leave list not following"
        );
        assert_eq!(
            fixture.follow_events(),
            expected_follow,
            "{label}: FollowChanged events mismatch"
        );
    }
}

// Step 1: scroll_to_end() followed by `up` without a frame drawn by the test reads up from the end.
#[gpui::test]
fn scroll_to_end_then_up_reads_up_from_end(cx: &mut TestAppContext) {
    for (heights, keep_at_bottom, expected_follow, label) in [
        (
            vec![40., 40., 640.],
            true,
            vec![true, false],
            "following 3-row list",
        ),
        (
            vec![40., 40., 640.],
            false,
            vec![],
            "non-following 3-row list",
        ),
        (
            vec![640.],
            true,
            vec![true, false],
            "following single tall row",
        ),
    ] {
        let last = heights.len() - 1;
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, heights);
        let mut visual = open_list(&mut app, fixture.list.clone(), 320., 200.);
        if keep_at_bottom {
            visual.update(|_, cx| {
                fixture
                    .list
                    .update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
            });
            draw(&mut visual);
            visual.update(|_, cx| {
                fixture.list.update(cx, |list, cx| {
                    list.pause_following(cx);
                    list.scroll_to_item(last, cx);
                });
            });
        } else {
            visual.update(|_, cx| {
                fixture.list.update(cx, |list, cx| {
                    list.set_active(Some(last), Reveal::Nearest, cx);
                });
            });
        }
        draw(&mut visual);
        focus_list(&mut visual, &fixture.list);
        let area = bounds(&mut visual, "LIST");
        let step = line_step(&mut visual);
        assert!(
            !visual.read(|cx| fixture.list.read(cx).is_following_bottom()),
            "{label}: must start paused/off before scroll_to_end"
        );
        assert_near(
            require_row_bounds(&fixture.recorded, last).top(),
            area.top(),
            1.0,
            &format!("{label}: starts showing top of tall last row"),
        );

        let up_key = parse_key(&mut visual, "up");
        fixture.recorded.borrow_mut().clear();
        fixture.clear_events();
        visual.update(|window, cx| {
            fixture.list.update(cx, |list, cx| list.scroll_to_end(cx));
            window.dispatch_keystroke(up_key, cx);
        });
        draw(&mut visual);

        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(last),
            "{label}: up after scroll_to_end must stay on tall last row"
        );
        assert!(
            fixture.active_events().is_empty(),
            "{label}: unexpected ActiveChanged: {:?}",
            fixture.active_events()
        );
        assert_near(
            require_row_bounds(&fixture.recorded, last).bottom(),
            area.bottom() + step,
            1.0,
            &format!("{label}: up after scroll_to_end must read up from the end"),
        );
        assert!(
            !visual.read(|cx| fixture.list.read(cx).is_following_bottom()),
            "{label}: up must leave list not following"
        );
        assert_eq!(
            fixture.follow_events(),
            expected_follow,
            "{label}: FollowChanged events mismatch"
        );
    }
}

// Step 1: Two `down` keys in sequence in the middle of a tall row without a frame drawn by the test both count.
#[gpui::test]
fn two_down_keys_in_middle_of_tall_row_both_count(cx: &mut TestAppContext) {
    // Part A: non-following list, tall middle row 1.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![40., 640., 40.]);
        let mut visual = open_list(&mut app, fixture.list.clone(), 320., 200.);
        draw(&mut visual);
        focus_list(&mut visual, &fixture.list);
        let area = bounds(&mut visual, "LIST");
        let step = line_step(&mut visual);
        assert!(
            step * 2. < px(440.),
            "expected two steps to fit inside tall row: {step:?}"
        );

        key_clear(&mut visual, &fixture, "down");
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(1)
        );
        assert_near(
            require_row_bounds(&fixture.recorded, 1).top(),
            area.top(),
            1.0,
            "starts at top of tall middle row",
        );

        let down_1 = parse_key(&mut visual, "down");
        let down_2 = parse_key(&mut visual, "down");
        fixture.recorded.borrow_mut().clear();
        fixture.clear_events();
        visual.update(|window, cx| {
            window.dispatch_keystroke(down_1, cx);
            window.dispatch_keystroke(down_2, cx);
        });
        draw(&mut visual);

        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(1)
        );
        assert!(fixture.active_events().is_empty());
        assert!(fixture.follow_events().is_empty());
        assert!(!visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
        assert_near(
            require_row_bounds(&fixture.recorded, 1).top(),
            area.top() - step * 2.,
            1.0,
            "both down steps must accumulate",
        );
    }

    // Part B: following list entered with Tab on tall last row 2.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![40., 40., 640.]);
        let mut host = open_in_host(&mut app, fixture.list.clone(), 320., 200.);
        host.visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
        });
        draw(&mut host.visual);
        let area = bounds(&mut host.visual, "LIST");
        let step = line_step(&mut host.visual);
        focus_before(&mut host);
        key_clear(&mut host.visual, &fixture, "tab");
        assert_near(
            require_row_bounds(&fixture.recorded, 2).top(),
            area.top(),
            1.0,
            "tab shows top of tall last row on following list",
        );
        assert!(
            host.visual
                .read(|cx| fixture.list.read(cx).is_following_bottom())
        );

        let down_1 = parse_key(&mut host.visual, "down");
        let down_2 = parse_key(&mut host.visual, "down");
        fixture.recorded.borrow_mut().clear();
        fixture.clear_events();
        host.visual.update(|window, cx| {
            window.dispatch_keystroke(down_1, cx);
            window.dispatch_keystroke(down_2, cx);
        });
        draw(&mut host.visual);

        assert_eq!(
            host.visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(2)
        );
        assert!(fixture.active_events().is_empty());
        assert!(fixture.follow_events().is_empty());
        assert!(
            host.visual
                .read(|cx| fixture.list.read(cx).is_following_bottom())
        );
        assert_near(
            require_row_bounds(&fixture.recorded, 2).top(),
            area.top() - step * 2.,
            1.0,
            "both down steps must accumulate on following tall last row",
        );
    }
}

// Step 2: Clicking inside the tall last row at the end of a following list moves nothing and keeps following.
#[gpui::test]
fn clicking_tall_last_row_at_end_of_following_list_does_not_move_or_pause(cx: &mut TestAppContext) {
    let fixture = make_list(cx, vec![40., 40., 640.]);
    let mut host = open_in_host(cx, fixture.list.clone(), 320., 200.);
    host.visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
    });
    draw(&mut host.visual);
    let area = bounds(&mut host.visual, "LIST");
    let row2_before = require_row_bounds(&fixture.recorded, 2);
    assert_near(
        row2_before.bottom(),
        area.bottom(),
        1.0,
        "tall last row starts at the end",
    );
    assert!(
        row2_before.top() < area.top() - px(100.),
        "tall last row fills the viewport"
    );
    assert!(
        host.visual
            .read(|cx| fixture.list.read(cx).is_following_bottom())
    );
    focus_before(&mut host);
    fixture.clear_events();

    let target = visible_center(row2_before, area);
    fixture.recorded.borrow_mut().clear();
    click_point(&mut host.visual, target);

    let row2_after = require_row_bounds(&fixture.recorded, 2);
    assert_near(
        row2_after.top(),
        row2_before.top(),
        0.5,
        "clicking tall last row at end of following list must not move the view",
    );
    assert_near(
        row2_after.bottom(),
        area.bottom(),
        1.0,
        "tall last row must remain flush at bottom",
    );
    assert!(
        host.visual
            .read(|cx| fixture.list.read(cx).is_following_bottom()),
        "clicking tall last row at end must keep following"
    );
    assert!(fixture.follow_events().is_empty());
    assert!(fixture.active_events().is_empty());
    assert_eq!(fixture.activated_events(), vec![2]);
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2)
    );
    assert!(is_list_focused(&mut host.visual, &fixture.list));
}

// Step 2: Clicking a tall row that does not fill the view reveals its top by the rule of today.
#[gpui::test]
fn clicking_tall_row_that_does_not_fill_view_reveals_its_top(cx: &mut TestAppContext) {
    // Part A: row 0 is visible above tall row 1.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![40., 640., 40.]);
        let mut host = open_in_host(&mut app, fixture.list.clone(), 320., 200.);
        draw(&mut host.visual);
        let area = bounds(&mut host.visual, "LIST");
        let row1_before = require_row_bounds(&fixture.recorded, 1);
        assert!(
            row1_before.top() > area.top() + px(1.),
            "row 1 starts below viewport top so it does not fill the view: {row1_before:?}"
        );
        fixture.clear_events();

        let target = visible_center(row1_before, area);
        fixture.recorded.borrow_mut().clear();
        click_point(&mut host.visual, target);

        assert_near(
            require_row_bounds(&fixture.recorded, 1).top(),
            area.top(),
            1.0,
            "clicking a tall row with space above reveals its top",
        );
        assert_eq!(
            host.visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(1)
        );
        assert_eq!(fixture.active_events(), vec![Some(1)]);
        assert_eq!(fixture.activated_events(), vec![1]);
        assert!(fixture.follow_events().is_empty());
    }

    // Part B: row 2 is visible below tall row 1.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![40., 640., 40.]);
        let mut host = open_in_host(&mut app, fixture.list.clone(), 320., 200.);
        draw(&mut host.visual);
        let area = bounds(&mut host.visual, "LIST");
        wheel_clear(&mut host.visual, &fixture, area.center(), 0., -520.);
        let row1_before = require_row_bounds(&fixture.recorded, 1);
        assert!(
            row1_before.bottom() < area.bottom() - px(1.),
            "row 1 ends above viewport bottom so it does not fill the view: {row1_before:?}"
        );
        fixture.clear_events();

        let target = visible_center(row1_before, area);
        fixture.recorded.borrow_mut().clear();
        click_point(&mut host.visual, target);

        assert_near(
            require_row_bounds(&fixture.recorded, 1).top(),
            area.top(),
            1.0,
            "clicking a tall row with space below reveals its top",
        );
        assert_eq!(
            host.visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(1)
        );
        assert_eq!(fixture.active_events(), vec![Some(1)]);
        assert_eq!(fixture.activated_events(), vec![1]);
        assert!(fixture.follow_events().is_empty());
    }
}

// Step 3: Paused list half a pixel above the end resumes following on `down`, `pagedown`, and wheel down.
#[gpui::test]
fn paused_list_half_pixel_above_end_resumes_following_on_down_pagedown_and_wheel(
    cx: &mut TestAppContext,
) {
    for trigger in ["down", "pagedown", "wheel"] {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![40., 40., 640.]);
        let mut visual = open_list(&mut app, fixture.list.clone(), 320., 200.);
        visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
        });
        draw(&mut visual);
        focus_list(&mut visual, &fixture.list);
        let area = bounds(&mut visual, "LIST");

        wheel_clear(&mut visual, &fixture, area.center(), 0., 0.5);
        assert!(
            !visual.read(|cx| fixture.list.read(cx).is_following_bottom()),
            "{trigger}: wheel up 0.5 px must pause following"
        );
        assert_near(
            require_row_bounds(&fixture.recorded, 2).bottom(),
            area.bottom() + px(0.5),
            0.25,
            &format!("{trigger}: starts 0.5 px above the end"),
        );
        fixture.clear_events();

        if trigger == "wheel" {
            wheel_clear(&mut visual, &fixture, area.center(), 0., -10.);
        } else {
            key_clear(&mut visual, &fixture, trigger);
        }

        assert!(
            visual.read(|cx| fixture.list.read(cx).is_following_bottom()),
            "{trigger}: paused list 0.5 px above the end must follow again"
        );
        assert_eq!(
            fixture.follow_events(),
            vec![true],
            "{trigger}: must emit exactly one FollowChanged(true)"
        );
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(2),
            "{trigger}: active row must stay on the last row"
        );
        assert!(fixture.active_events().is_empty());
        assert_near(
            require_row_bounds(&fixture.recorded, 2).bottom(),
            area.bottom(),
            1.0,
            &format!("{trigger}: last row sits at bottom after resuming"),
        );
    }
}

// Step 3: Tall middle row half a pixel from its edge moves on with no wasted key press.
#[gpui::test]
fn tall_middle_row_half_pixel_from_edge_moves_to_adjacent_row(cx: &mut TestAppContext) {
    let fixture = make_list(cx, vec![40., 640., 40.]);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 200.);
    draw(&mut visual);
    focus_list(&mut visual, &fixture.list);
    let area = bounds(&mut visual, "LIST");

    // 0.5 px above row 1's bottom edge -> `down` advances directly to row 2.
    key_clear(&mut visual, &fixture, "down");
    wheel_clear(&mut visual, &fixture, area.center(), 0., -439.5);
    assert_near(
        require_row_bounds(&fixture.recorded, 1).bottom(),
        area.bottom() + px(0.5),
        0.25,
        "row 1 starts 0.5 px above its bottom edge",
    );
    fixture.clear_events();

    key_clear(&mut visual, &fixture, "down");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2),
        "down 0.5 px from bottom edge must go straight to the next row"
    );
    assert_eq!(fixture.active_events(), vec![Some(2)]);
    assert_near(
        require_row_bounds(&fixture.recorded, 2).bottom(),
        area.bottom(),
        1.0,
        "row 2 is revealed at bottom",
    );

    // 0.5 px below row 1's top edge -> `up` retreats directly to row 0.
    key_clear(&mut visual, &fixture, "up");
    wheel_clear(&mut visual, &fixture, area.center(), 0., -0.5);
    assert_near(
        require_row_bounds(&fixture.recorded, 1).top(),
        area.top() - px(0.5),
        0.25,
        "row 1 starts 0.5 px below its top edge",
    );
    fixture.clear_events();

    key_clear(&mut visual, &fixture, "up");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0),
        "up 0.5 px from top edge must go straight to the previous row"
    );
    assert_eq!(fixture.active_events(), vec![Some(0)]);
    assert_near(
        require_row_bounds(&fixture.recorded, 0).top(),
        area.top(),
        1.0,
        "row 0 is revealed at top",
    );
}

// Step 3: A row 0.5 px higher than the viewport is already at its edge.
#[gpui::test]
fn row_half_pixel_higher_than_view_is_at_edge_and_resumes_following(cx: &mut TestAppContext) {
    // Part A: middle row 200.5 px in 200 px viewport behaves as at edge on all four keys.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![40., 200.5, 40.]);
        let mut visual = open_list(&mut app, fixture.list.clone(), 320., 200.);
        draw(&mut visual);
        focus_list(&mut visual, &fixture.list);
        let area = bounds(&mut visual, "LIST");

        for (next_key, expected_active) in [("down", 2), ("pagedown", 2), ("up", 0), ("pageup", 0)]
        {
            visual.update(|_, cx| {
                fixture.list.update(cx, |list, cx| {
                    list.set_active(Some(1), Reveal::Nearest, cx);
                });
            });
            draw(&mut visual);
            assert_near(
                require_row_bounds(&fixture.recorded, 1).bottom(),
                area.bottom() + px(0.5),
                0.25,
                &format!("{next_key}: row 1 is 0.5 px taller than viewport"),
            );
            fixture.clear_events();

            key_clear(&mut visual, &fixture, next_key);
            assert_eq!(
                visual.read(|cx| fixture.list.read(cx).active_index()),
                Some(expected_active),
                "{next_key} on 200.5 px row in 200 px view must move straight to row {expected_active}"
            );
            assert_eq!(fixture.active_events(), vec![Some(expected_active)]);
        }
    }

    // Part B: following last row 200.5 px in 200 px viewport, paused at top, resumes on down/pagedown/wheel.
    {
        for trigger in ["down", "pagedown", "wheel"] {
            let mut app = cx.new_app();
            let fixture = make_list(&mut app, vec![40., 40., 200.5]);
            let mut visual = open_list(&mut app, fixture.list.clone(), 320., 200.);
            visual.update(|_, cx| {
                fixture
                    .list
                    .update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
            });
            draw(&mut visual);
            focus_list(&mut visual, &fixture.list);
            let area = bounds(&mut visual, "LIST");

            visual.update(|_, cx| {
                fixture.list.update(cx, |list, cx| {
                    list.pause_following(cx);
                    list.scroll_to_item(2, cx);
                });
            });
            draw(&mut visual);
            assert!(!visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
            assert_near(
                require_row_bounds(&fixture.recorded, 2).bottom(),
                area.bottom() + px(0.5),
                0.25,
                &format!("{trigger}: 200.5 px last row starts 0.5 px above end"),
            );
            fixture.clear_events();

            if trigger == "wheel" {
                wheel_clear(&mut visual, &fixture, area.center(), 0., -10.);
            } else {
                key_clear(&mut visual, &fixture, trigger);
            }

            assert!(
                visual.read(|cx| fixture.list.read(cx).is_following_bottom()),
                "{trigger}: paused 200.5 px last row must resume following"
            );
            assert_eq!(fixture.follow_events(), vec![true]);
            assert_eq!(
                visual.read(|cx| fixture.list.read(cx).active_index()),
                Some(2)
            );
            assert!(fixture.active_events().is_empty());
        }
    }
}

// Step 4: A list of one tall row, with following off and on, reads with all four keys.
#[gpui::test]
fn single_tall_row_reads_with_all_four_keys_with_following_off_and_on(cx: &mut TestAppContext) {
    // Part A: keep_at_bottom off.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![640.]);
        let mut visual = open_list(&mut app, fixture.list.clone(), 320., 200.);
        draw(&mut visual);
        focus_list(&mut visual, &fixture.list);
        let area = bounds(&mut visual, "LIST");
        let step = line_step(&mut visual);
        let page = px(200. * 0.9);
        fixture.clear_events();

        // At top: up and pageup move nothing.
        for key in ["up", "pageup"] {
            key_clear(&mut visual, &fixture, key);
            assert_near(
                require_row_bounds(&fixture.recorded, 0).top(),
                area.top(),
                0.5,
                &format!("off: {key} at top moves nothing"),
            );
        }

        // down / up / pagedown / pageup read inside the single row.
        key_clear(&mut visual, &fixture, "down");
        assert_near(
            require_row_bounds(&fixture.recorded, 0).top(),
            area.top() - step,
            1.0,
            "off: down scrolls down 3 line heights",
        );
        key_clear(&mut visual, &fixture, "up");
        assert_near(
            require_row_bounds(&fixture.recorded, 0).top(),
            area.top(),
            1.0,
            "off: up scrolls back to top",
        );
        key_clear(&mut visual, &fixture, "pagedown");
        assert_near(
            require_row_bounds(&fixture.recorded, 0).top(),
            area.top() - page,
            1.0,
            "off: pagedown scrolls down 0.9 of viewport",
        );
        key_clear(&mut visual, &fixture, "pageup");
        assert_near(
            require_row_bounds(&fixture.recorded, 0).top(),
            area.top(),
            1.0,
            "off: pageup scrolls back to top",
        );

        // At bottom: down and pagedown move nothing.
        wheel_clear(&mut visual, &fixture, area.center(), 0., -440.);
        for key in ["down", "pagedown"] {
            key_clear(&mut visual, &fixture, key);
            assert_near(
                require_row_bounds(&fixture.recorded, 0).bottom(),
                area.bottom(),
                1.0,
                &format!("off: {key} at bottom moves nothing"),
            );
        }
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(0)
        );
        assert!(fixture.active_events().is_empty());
        assert!(fixture.follow_events().is_empty());
        assert!(!visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    }

    // Part B: keep_at_bottom on.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![640.]);
        let mut host = open_in_host(&mut app, fixture.list.clone(), 320., 200.);
        host.visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
        });
        draw(&mut host.visual);
        focus_list(&mut host.visual, &fixture.list);
        let area = bounds(&mut host.visual, "LIST");
        let step = line_step(&mut host.visual);
        let page = px(200. * 0.9);
        assert_near(
            require_row_bounds(&fixture.recorded, 0).bottom(),
            area.bottom(),
            1.0,
            "on: starts at bottom",
        );
        assert!(
            host.visual
                .read(|cx| fixture.list.read(cx).is_following_bottom())
        );
        fixture.clear_events();

        // At bottom: down and pagedown keep following and move nothing.
        for key in ["down", "pagedown"] {
            key_clear(&mut host.visual, &fixture, key);
            assert_near(
                require_row_bounds(&fixture.recorded, 0).bottom(),
                area.bottom(),
                1.0,
                &format!("on: {key} at bottom moves nothing"),
            );
            assert!(
                host.visual
                    .read(|cx| fixture.list.read(cx).is_following_bottom())
            );
        }
        assert!(fixture.follow_events().is_empty());

        // up pauses; down returns to bottom and resumes.
        key_clear(&mut host.visual, &fixture, "up");
        assert_near(
            require_row_bounds(&fixture.recorded, 0).bottom(),
            area.bottom() + step,
            1.0,
            "on: up reads up 3 line heights",
        );
        assert!(
            !host
                .visual
                .read(|cx| fixture.list.read(cx).is_following_bottom())
        );
        assert_eq!(fixture.follow_events(), vec![false]);

        key_clear(&mut host.visual, &fixture, "down");
        assert_near(
            require_row_bounds(&fixture.recorded, 0).bottom(),
            area.bottom(),
            1.0,
            "on: down returns to bottom",
        );
        assert!(
            host.visual
                .read(|cx| fixture.list.read(cx).is_following_bottom())
        );
        assert_eq!(fixture.follow_events(), vec![false, true]);

        // pageup pauses; pagedown returns to bottom and resumes.
        key_clear(&mut host.visual, &fixture, "pageup");
        assert_near(
            require_row_bounds(&fixture.recorded, 0).bottom(),
            area.bottom() + page,
            1.0,
            "on: pageup reads up 0.9 of viewport",
        );
        assert!(
            !host
                .visual
                .read(|cx| fixture.list.read(cx).is_following_bottom())
        );
        assert_eq!(fixture.follow_events(), vec![false, true, false]);

        key_clear(&mut host.visual, &fixture, "pagedown");
        assert_near(
            require_row_bounds(&fixture.recorded, 0).bottom(),
            area.bottom(),
            1.0,
            "on: pagedown returns to bottom",
        );
        assert!(
            host.visual
                .read(|cx| fixture.list.read(cx).is_following_bottom())
        );
        assert_eq!(fixture.follow_events(), vec![false, true, false, true]);
        assert_eq!(
            host.visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(0)
        );
        assert!(fixture.active_events().is_empty());

        // tab shows top and stays following; down reads down keeping following.
        focus_before(&mut host);
        fixture.clear_events();
        key_clear(&mut host.visual, &fixture, "tab");
        assert_near(
            require_row_bounds(&fixture.recorded, 0).top(),
            area.top(),
            1.0,
            "on: tab shows top of single tall row",
        );
        assert!(
            host.visual
                .read(|cx| fixture.list.read(cx).is_following_bottom())
        );
        key_clear(&mut host.visual, &fixture, "down");
        assert_near(
            require_row_bounds(&fixture.recorded, 0).top(),
            area.top() - step,
            1.0,
            "on: down from top reads down inside single tall row",
        );
        assert!(
            host.visual
                .read(|cx| fixture.list.read(cx).is_following_bottom())
        );
        assert!(fixture.follow_events().is_empty());
        assert!(fixture.active_events().is_empty());
    }
}

// Step 5: Row 90,000 of 100,000 rows with uneven 40.3 px heights and one tall row reads accurately.
#[gpui::test]
fn tall_row_at_90000_of_100000_with_uneven_heights_reads_with_exact_presses_and_steps(
    cx: &mut TestAppContext,
) {
    const COUNT: usize = 100_000;
    const TALL: usize = 90_000;
    const OTHER_HEIGHT: f32 = 40.3;
    const TALL_HEIGHT: f32 = 640.;
    const VIEWPORT_HEIGHT: f32 = 200.;
    const SCROLLABLE: f64 = (TALL_HEIGHT - VIEWPORT_HEIGHT) as f64;

    let events = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::new(RefCell::new(Vec::new()));
    let (list, _sub) = cx.update(|cx| {
        yard_ui::init(cx);
        let render_bounds = recorded.clone();
        let list = cx.new(|cx| {
            VirtualList::new(
                "uneven-huge-list",
                "Uneven huge list",
                COUNT,
                |index, _| ElementId::Integer(index as u64),
                move |index, _, _, _| {
                    let h = if index == TALL {
                        TALL_HEIGHT
                    } else {
                        OTHER_HEIGHT
                    };
                    VirtualListRow::new(base::BoundsProbe::new(
                        index,
                        render_bounds.clone(),
                        div().w_full().h(px(h)),
                    ))
                },
                cx,
            )
        });
        let recorded_events = events.clone();
        let sub = cx.subscribe(&list, move |_, event: &VirtualListEvent, _| {
            recorded_events.borrow_mut().push(*event);
        });
        (list, sub)
    });

    let mut visual = open_list(cx, list.clone(), 320., VIEWPORT_HEIGHT);
    draw(&mut visual);
    focus_list(&mut visual, &list);
    let area = bounds(&mut visual, "LIST");
    let step = f64::from(line_step(&mut visual));
    let page = f64::from(VIEWPORT_HEIGHT * 0.9);

    let active_events = || -> Vec<Option<usize>> {
        events
            .borrow()
            .iter()
            .filter_map(|event| match *event {
                VirtualListEvent::ActiveChanged { index } => Some(index),
                _ => None,
            })
            .collect()
    };

    // Reading down with `down` takes the exact contract press count, each step accurate to 1 px.
    for (key, delta) in [("down", step), ("pagedown", page)] {
        visual.update(|_, cx| {
            list.update(cx, |list, cx| {
                list.set_active(Some(TALL), Reveal::Nearest, cx);
            });
        });
        recorded.borrow_mut().clear();
        draw(&mut visual);
        assert_eq!(visual.read(|cx| list.read(cx).active_index()), Some(TALL));
        assert_near(
            require_row_bounds(&recorded, TALL).top(),
            area.top(),
            1.0,
            &format!("{key}: starts at top of row {TALL}"),
        );
        events.borrow_mut().clear();

        let mut offset = 0.0_f64;
        let mut presses = 0usize;
        while SCROLLABLE - offset >= 1.0 {
            offset = (offset + delta).min(SCROLLABLE);
            presses += 1;
            recorded.borrow_mut().clear();
            press_key(&mut visual, key);
            assert_eq!(
                visual.read(|cx| list.read(cx).active_index()),
                Some(TALL),
                "{key} press {presses} must stay on row {TALL}"
            );
            assert!(
                active_events().is_empty(),
                "{key} press {presses} must emit no ActiveChanged"
            );
            assert_near(
                require_row_bounds(&recorded, TALL).top(),
                area.top() - px(offset as f32),
                1.0,
                &format!("{key} press {presses} must place row {TALL} at expected offset {offset}"),
            );
        }
        assert!(
            presses >= 2,
            "{key}: expected multiple presses to reach edge"
        );
        assert_near(
            require_row_bounds(&recorded, TALL).bottom(),
            area.bottom(),
            1.0,
            &format!("{key} reached row {TALL} bottom edge after {presses} presses"),
        );

        // Next press advances to row 90,001.
        recorded.borrow_mut().clear();
        press_key(&mut visual, key);
        assert_eq!(
            visual.read(|cx| list.read(cx).active_index()),
            Some(TALL + 1),
            "{key} press {} must advance to row {}",
            presses + 1,
            TALL + 1
        );
        assert_eq!(active_events(), vec![Some(TALL + 1)]);
        assert_near(
            require_row_bounds(&recorded, TALL + 1).bottom(),
            area.bottom(),
            1.0,
            &format!("{key}: row {} is revealed at bottom", TALL + 1),
        );
    }
}

// Step 6: Growing a tall row while reading continues down to its new bottom;
// growing a following tall last row returns the view to the end while keeping following.
#[gpui::test]
fn reading_tall_row_that_grows_continues_to_new_bottom(cx: &mut TestAppContext) {
    // Part A: non-following tall middle row grows at its bottom edge.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![40., 400., 40.]);
        let mut visual = open_list(&mut app, fixture.list.clone(), 320., 200.);
        draw(&mut visual);
        focus_list(&mut visual, &fixture.list);
        let area = bounds(&mut visual, "LIST");
        let step = line_step(&mut visual);

        key_clear(&mut visual, &fixture, "down");
        wheel_clear(&mut visual, &fixture, area.center(), 0., -200.);
        assert_near(
            require_row_bounds(&fixture.recorded, 1).bottom(),
            area.bottom(),
            1.0,
            "starts at old bottom of row 1",
        );

        fixture.heights.borrow_mut()[1] = 640.;
        fixture.recorded.borrow_mut().clear();
        visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.remeasure_item(1, cx));
        });
        draw(&mut visual);
        fixture.clear_events();

        key_clear(&mut visual, &fixture, "down");
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(1),
            "down after row grows must continue reading instead of leaving row 1"
        );
        assert!(fixture.active_events().is_empty());
        assert_near(
            require_row_bounds(&fixture.recorded, 1).top(),
            area.top() - px(200.) - step,
            1.0,
            "down scrolls into the newly grown portion of row 1",
        );
    }

    // Part B: following tall last row grows while being read from its top.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![40., 40., 400.]);
        let mut host = open_in_host(&mut app, fixture.list.clone(), 320., 200.);
        host.visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
        });
        draw(&mut host.visual);
        let area = bounds(&mut host.visual, "LIST");
        focus_before(&mut host);
        key_clear(&mut host.visual, &fixture, "tab");
        key_clear(&mut host.visual, &fixture, "down");
        assert!(
            host.visual
                .read(|cx| fixture.list.read(cx).is_following_bottom())
        );
        fixture.clear_events();

        fixture.heights.borrow_mut()[2] = 640.;
        fixture.recorded.borrow_mut().clear();
        host.visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.remeasure_item(2, cx));
        });
        draw(&mut host.visual);

        assert_near(
            require_row_bounds(&fixture.recorded, 2).bottom(),
            area.bottom(),
            1.0,
            "growing tall last row while reading keeps following and returns to end",
        );
        assert!(
            host.visual
                .read(|cx| fixture.list.read(cx).is_following_bottom())
        );
        assert!(fixture.follow_events().is_empty());
        assert_eq!(
            host.visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(2)
        );
    }
}

// Step 6: Shrinking a tall row below the view height while reading makes the next key move on.
#[gpui::test]
fn reading_tall_row_that_shrinks_below_viewport_moves_on_next_key(cx: &mut TestAppContext) {
    let fixture = make_list(cx, vec![40., 640., 40.]);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 200.);
    draw(&mut visual);
    focus_list(&mut visual, &fixture.list);

    key_clear(&mut visual, &fixture, "down");
    key_clear(&mut visual, &fixture, "down");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(1)
    );

    fixture.heights.borrow_mut()[1] = 120.;
    fixture.recorded.borrow_mut().clear();
    visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.remeasure_item(1, cx));
    });
    draw(&mut visual);
    fixture.clear_events();

    key_clear(&mut visual, &fixture, "down");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2),
        "down after tall row shrinks below viewport must move to row 2"
    );
    assert_eq!(fixture.active_events(), vec![Some(2)]);

    key_clear(&mut visual, &fixture, "up");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(1)
    );
    fixture.clear_events();
    key_clear(&mut visual, &fixture, "up");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0),
        "up after tall row shrinks below viewport must move to row 0"
    );
    assert_eq!(fixture.active_events(), vec![Some(0)]);
}

// Step 6: Inserting and removing rows above a tall row while reading keeps reading smoothly.
#[gpui::test]
fn reading_tall_row_survives_insert_and_remove_above_it(cx: &mut TestAppContext) {
    let fixture = make_list(cx, vec![40., 40., 640., 40.]);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 200.);
    draw(&mut visual);
    focus_list(&mut visual, &fixture.list);
    let area = bounds(&mut visual, "LIST");
    let step = line_step(&mut visual);

    key_clear(&mut visual, &fixture, "down");
    key_clear(&mut visual, &fixture, "down");
    key_clear(&mut visual, &fixture, "down");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2)
    );
    assert_near(
        require_row_bounds(&fixture.recorded, 2).top(),
        area.top() - step,
        1.0,
        "scrolled one step into row 2",
    );

    // Insert 3 rows above: tall row shifts 2 -> 5.
    fixture.heights.borrow_mut().splice(0..0, [40., 40., 40.]);
    fixture.recorded.borrow_mut().clear();
    visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.prepend_keeping_position(3, cx));
    });
    draw(&mut visual);
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(5)
    );
    assert_near(
        require_row_bounds(&fixture.recorded, 5).top(),
        area.top() - step,
        1.0,
        "inserting above keeps reading position in shifted tall row 5",
    );
    fixture.clear_events();

    key_clear(&mut visual, &fixture, "down");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(5)
    );
    assert!(fixture.active_events().is_empty());
    assert_near(
        require_row_bounds(&fixture.recorded, 5).top(),
        area.top() - step * 2.,
        1.0,
        "down continues reading shifted tall row 5",
    );

    // Remove 2 rows above: tall row shifts 5 -> 3.
    fixture.heights.borrow_mut().drain(0..2);
    fixture.recorded.borrow_mut().clear();
    visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.splice(0..2, 0, cx).unwrap());
    });
    draw(&mut visual);
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(3)
    );
    assert_near(
        require_row_bounds(&fixture.recorded, 3).top(),
        area.top() - step * 2.,
        1.0,
        "removing above keeps reading position in shifted tall row 3",
    );
    fixture.clear_events();

    key_clear(&mut visual, &fixture, "up");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(3)
    );
    assert!(fixture.active_events().is_empty());
    assert_near(
        require_row_bounds(&fixture.recorded, 3).top(),
        area.top() - step,
        1.0,
        "up continues reading shifted tall row 3",
    );
}

// Step 6: Changing the viewport height between two keys updates the page step and tall classification.
#[gpui::test]
fn reading_tall_row_uses_new_viewport_height_after_resize_between_keys(cx: &mut TestAppContext) {
    let fixture = make_list(cx, vec![40., 800., 40.]);
    let view_height = Rc::new(std::cell::Cell::new(200.0_f32));
    let height_for_window = view_height.clone();
    let list_for_window = fixture.list.clone();
    let mut visual = open(cx, 360., 960., move |_, _| {
        v_flex()
            .size_full()
            .items_start()
            .child(
                div()
                    .debug_selector(|| "LIST".into())
                    .w(px(320.))
                    .h(px(height_for_window.get()))
                    .child(list_for_window.clone()),
            )
            .into_any_element()
    });
    draw(&mut visual);
    focus_list(&mut visual, &fixture.list);
    let area_200 = bounds(&mut visual, "LIST");

    key_clear(&mut visual, &fixture, "down");
    key_clear(&mut visual, &fixture, "pagedown");
    assert_near(
        require_row_bounds(&fixture.recorded, 1).top(),
        area_200.top() - px(180.),
        1.0,
        "pagedown at 200 px height scrolls 180 px (0.9 * 200)",
    );

    // Resize viewport to 300 px: next pagedown scrolls 270 px (0.9 * 300).
    view_height.set(300.);
    fixture.recorded.borrow_mut().clear();
    draw(&mut visual);
    let area_300 = bounds(&mut visual, "LIST");
    fixture.clear_events();

    key_clear(&mut visual, &fixture, "pagedown");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(1)
    );
    assert!(fixture.active_events().is_empty());
    assert_near(
        require_row_bounds(&fixture.recorded, 1).top(),
        area_300.top() - px(450.),
        1.0,
        "pagedown at 300 px height scrolls 270 px more (total 450 px)",
    );

    // Resize viewport to 900 px (> 800 px row): row 1 is no longer tall, so pagedown moves on.
    view_height.set(900.);
    fixture.recorded.borrow_mut().clear();
    draw(&mut visual);
    fixture.clear_events();

    key_clear(&mut visual, &fixture, "pagedown");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2),
        "pagedown after viewport grows taller than row 1 must move to row 2"
    );
    assert_eq!(fixture.active_events(), vec![Some(2)]);
}
