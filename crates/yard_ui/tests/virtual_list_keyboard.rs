#[path = "support/virtual_list.rs"]
mod base;
#[path = "support/virtual_list_interaction.rs"]
mod interaction;

use base::{assert_near, bounds, mixed_height, open, open_list};
use gpui::{
    AppContext, Bounds, ElementId, Entity, FocusHandle, InteractiveElement, IntoElement,
    KeyBinding, ParentElement, Pixels, Styled, Subscription, TestAppContext, VisualTestContext,
    div, px,
};
use interaction::{
    click_selector, draw, draw_once, focus_list, is_list_focused, press_key, press_key_once,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use yard_ui::{
    Label, Reveal, VirtualList, VirtualListEvent, VirtualListItemContext, VirtualListRow, v_flex,
};

gpui::actions!(virtual_list_test, [NextStop, PreviousStop]);

type RecordedEvents = Rc<RefCell<Vec<VirtualListEvent>>>;
type RecordedContexts = Rc<RefCell<Vec<(usize, VirtualListItemContext)>>>;
type Heights = Rc<RefCell<Vec<f32>>>;

struct ListFixture {
    list: Entity<VirtualList>,
    heights: Heights,
    events: RecordedEvents,
    contexts: RecordedContexts,
    _subscription: Subscription,
}

fn make_list(cx: &mut TestAppContext, initial_heights: Vec<f32>) -> ListFixture {
    let heights = Rc::new(RefCell::new(initial_heights));
    let events = Rc::new(RefCell::new(Vec::new()));
    let contexts = Rc::new(RefCell::new(Vec::new()));
    let count = heights.borrow().len();
    let (list, subscription) = cx.update(|cx| {
        yard_ui::init(cx);
        let render_heights = heights.clone();
        let render_contexts = contexts.clone();
        let list = cx.new(|cx| {
            VirtualList::new(
                "keyboard-list",
                "Keyboard list",
                count,
                |index, _| ElementId::Integer(index as u64),
                move |index, item_cx, _, _| {
                    let h = render_heights.borrow()[index];
                    render_contexts.borrow_mut().push((index, item_cx));
                    VirtualListRow::new(
                        div()
                            .debug_selector(move || format!("ROW/{index}"))
                            .w_full()
                            .h(px(h))
                            .child(Label::new(format!("Row {index}"))),
                    )
                },
                cx,
            )
        });
        let recorded = events.clone();
        let subscription = cx.subscribe(&list, move |_, event: &VirtualListEvent, _| {
            recorded.borrow_mut().push(*event);
        });
        (list, subscription)
    });
    ListFixture {
        list,
        heights,
        events,
        contexts,
        _subscription: subscription,
    }
}

struct HostFixture {
    visual: VisualTestContext,
    before: FocusHandle,
    after: FocusHandle,
    leaked_keys: Rc<Cell<usize>>,
}

fn open_in_host(
    cx: &mut TestAppContext,
    list: Entity<VirtualList>,
    width: f32,
    height: f32,
) -> HostFixture {
    let (before, after) = cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("tab", NextStop, Some("Host")),
            KeyBinding::new("shift-tab", PreviousStop, Some("Host")),
        ]);
        (
            cx.focus_handle().tab_index(0).tab_stop(true),
            cx.focus_handle().tab_index(2).tab_stop(true),
        )
    });
    let leaked_keys = Rc::new(Cell::new(0));
    let visual = open(cx, width + 40., height + 80., {
        let (list, before, after, leaked_keys) = (
            list.clone(),
            before.clone(),
            after.clone(),
            leaked_keys.clone(),
        );
        move |_, _| {
            let leaked_keys = leaked_keys.clone();
            v_flex()
                .size_full()
                .key_context("Host")
                .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
                .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
                .on_key_down(move |_, _, _| leaked_keys.set(leaked_keys.get() + 1))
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
        leaked_keys,
    }
}

fn visible_row_indices(
    visual: &mut VisualTestContext,
    area: Bounds<Pixels>,
    selectors: &[&'static str],
) -> Vec<usize> {
    selectors
        .iter()
        .enumerate()
        .filter_map(|(index, &selector)| {
            visual
                .debug_bounds(selector)
                .is_some_and(|rect| rect.bottom() > area.top() && rect.top() < area.bottom())
                .then_some(index)
        })
        .collect()
}

#[gpui::test]
fn tab_enters_active_row_leaves_and_restores_as_one_tab_stop(cx: &mut TestAppContext) {
    // 1. Normal mode: tab enters on row 0, leaves in one tab, and coming back restores active row.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![30.; 10]);
        let mut host = open_in_host(&mut app, fixture.list.clone(), 320., 180.);
        draw(&mut host.visual);

        assert_eq!(
            host.visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(0)
        );

        host.visual.update(|window, cx| {
            window.activate_window();
            host.before.focus(window, cx);
        });
        draw(&mut host.visual);

        press_key(&mut host.visual, "tab");
        assert!(
            is_list_focused(&mut host.visual, &fixture.list),
            "Tab from before must enter the list as one tab stop"
        );
        assert_eq!(
            host.visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(0),
            "normal list enters on row 0"
        );

        // Active row receives is_active=true, is_focused=true and paints border_focused ring.
        fixture.contexts.borrow_mut().clear();
        draw(&mut host.visual);
        {
            let contexts = fixture.contexts.borrow();
            let row0 = contexts
                .iter()
                .rev()
                .find(|(ix, _)| *ix == 0)
                .expect("row 0 built")
                .1;
            let row1 = contexts
                .iter()
                .rev()
                .find(|(ix, _)| *ix == 1)
                .expect("row 1 built")
                .1;
            assert!(row0.is_active && row0.is_focused, "row 0 context: {row0:?}");
            assert!(
                !row1.is_active && row1.is_focused,
                "row 1 context: {row1:?}"
            );
        }
        let row0_bounds = bounds(&mut host.visual, "ROW/0");
        host.visual.update(|window, cx| {
            let ring = yard_ui::palette(cx).border_focused;
            let scale = window.scale_factor();
            let to_px = |v: gpui::ScaledPixels| px(v.as_f32() / scale);
            let has_ring = window.painted_quads().into_iter().any(|quad| {
                let rect = quad.bounds.map(to_px);
                quad.border_color == ring
                    && quad.border_widths.top.as_f32() > 0.
                    && rect.top() <= row0_bounds.top() + px(2.)
                    && rect.bottom() >= row0_bounds.bottom() - px(2.)
                    && rect.contains(&row0_bounds.center())
            });
            assert!(
                has_ring,
                "active row must paint border_focused ring when focused from keyboard"
            );
        });

        // Move active row to 3, then leave and return.
        for _ in 0..3 {
            press_key(&mut host.visual, "down");
        }
        assert_eq!(
            host.visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(3)
        );

        press_key(&mut host.visual, "tab");
        assert!(
            host.visual
                .update(|window, _| host.after.is_focused(window)),
            "one Tab must leave the list to the next stop"
        );
        assert!(!is_list_focused(&mut host.visual, &fixture.list));

        press_key(&mut host.visual, "shift-tab");
        assert!(
            is_list_focused(&mut host.visual, &fixture.list),
            "Shift-Tab from after must return focus to the list"
        );
        assert_eq!(
            host.visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(3),
            "returning to the list must restore the active row"
        );

        press_key(&mut host.visual, "shift-tab");
        assert!(
            host.visual
                .update(|window, _| host.before.is_focused(window)),
            "Shift-Tab from list must leave to the preceding stop"
        );
    }

    // 2. Keep-at-bottom mode: when the user has not moved, Tab enters on the last row.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![30.; 25]);
        app.update(|cx| {
            fixture
                .list
                .update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
        });
        let mut host = open_in_host(&mut app, fixture.list.clone(), 320., 180.);
        draw(&mut host.visual);

        host.visual.update(|window, cx| {
            window.activate_window();
            host.before.focus(window, cx);
        });
        draw(&mut host.visual);

        press_key(&mut host.visual, "tab");
        assert!(is_list_focused(&mut host.visual, &fixture.list));
        assert_eq!(
            host.visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(24),
            "keep_at_bottom list enters on the last row before user movement"
        );
        assert!(
            host.visual
                .read(|cx| fixture.list.read(cx).is_following_bottom()),
            "entering keep_at_bottom list on the last row must stay following"
        );
    }
}

#[gpui::test]
fn arrows_page_home_end_and_corner_keys_move_without_wrapping_or_leaking(cx: &mut TestAppContext) {
    // Mixed heights: 24px, 72px, 180px across 40 rows inside a 200px viewport.
    let heights: Vec<f32> = (0..40).map(mixed_height).collect();
    let fixture = make_list(cx, heights);
    let mut host = open_in_host(cx, fixture.list.clone(), 320., 200.);
    draw(&mut host.visual);
    focus_list(&mut host.visual, &fixture.list);
    let area = bounds(&mut host.visual, "LIST");

    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );

    // Up at row 0 does not wrap.
    press_key(&mut host.visual, "up");
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0),
        "up at row 0 must not wrap"
    );

    // Down advances by 1; up retreats by 1.
    press_key(&mut host.visual, "down");
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(1)
    );
    press_key(&mut host.visual, "up");
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );

    const SELECTORS: [&str; 40] = [
        "ROW/0", "ROW/1", "ROW/2", "ROW/3", "ROW/4", "ROW/5", "ROW/6", "ROW/7", "ROW/8", "ROW/9",
        "ROW/10", "ROW/11", "ROW/12", "ROW/13", "ROW/14", "ROW/15", "ROW/16", "ROW/17", "ROW/18",
        "ROW/19", "ROW/20", "ROW/21", "ROW/22", "ROW/23", "ROW/24", "ROW/25", "ROW/26", "ROW/27",
        "ROW/28", "ROW/29", "ROW/30", "ROW/31", "ROW/32", "ROW/33", "ROW/34", "ROW/35", "ROW/36",
        "ROW/37", "ROW/38", "ROW/39",
    ];
    // PageDown moves by the rows that were visible (at least one) with mixed heights.
    let visible_before = visible_row_indices(&mut host.visual, area, &SELECTORS);
    assert!(
        !visible_before.is_empty(),
        "expected visible rows before pagedown"
    );
    let before_active = host
        .visual
        .read(|cx| fixture.list.read(cx).active_index())
        .unwrap();
    press_key(&mut host.visual, "pagedown");
    let after_pd = host
        .visual
        .read(|cx| fixture.list.read(cx).active_index())
        .unwrap();
    assert!(
        after_pd > before_active,
        "pagedown must advance active row ({before_active} -> {after_pd})"
    );
    let max_visible_step = visible_before.len().max(1);
    let last_visible = *visible_before.last().unwrap();
    assert!(
        after_pd == last_visible || after_pd == (before_active + max_visible_step).min(39),
        "pagedown must move by the visible rows (visible={visible_before:?}, moved {before_active} -> {after_pd})"
    );

    // A second PageDown advances again by the newly visible rows.
    let visible_second = visible_row_indices(&mut host.visual, area, &SELECTORS);
    press_key(&mut host.visual, "pagedown");
    let after_pd2 = host
        .visual
        .read(|cx| fixture.list.read(cx).active_index())
        .unwrap();
    assert!(
        after_pd2 > after_pd,
        "second pagedown must advance further (visible={visible_second:?}, {after_pd} -> {after_pd2})"
    );

    // PageUp retreats by the rows that were visible (at least one).
    let visible_before_pu = visible_row_indices(&mut host.visual, area, &SELECTORS);
    press_key(&mut host.visual, "pageup");
    let after_pu = host
        .visual
        .read(|cx| fixture.list.read(cx).active_index())
        .unwrap();
    assert!(
        after_pu < after_pd2,
        "pageup must move upward (visible={visible_before_pu:?}, {after_pd2} -> {after_pu})"
    );

    // End, Down at end (no wrap), Home, Ctrl-End, Ctrl-Home.
    press_key(&mut host.visual, "end");
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(39)
    );
    press_key(&mut host.visual, "down");
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(39),
        "down at last row must not wrap"
    );
    press_key(&mut host.visual, "home");
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );
    press_key(&mut host.visual, "ctrl-end");
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(39)
    );
    press_key(&mut host.visual, "ctrl-home");
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );

    #[cfg(target_os = "macos")]
    {
        press_key(&mut host.visual, "cmd-down");
        assert_eq!(
            host.visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(39),
            "cmd-down must jump to last row on macOS"
        );
        press_key(&mut host.visual, "cmd-up");
        assert_eq!(
            host.visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(0),
            "cmd-up must jump to first row on macOS"
        );
    }

    // Activation keys also stay consumed by the list.
    press_key(&mut host.visual, "enter");
    press_key(&mut host.visual, "space");

    assert_eq!(
        host.leaked_keys.get(),
        0,
        "no key bound for YardVirtualList may leak to the enclosing window"
    );
}

#[gpui::test]
fn page_keys_read_row_taller_than_viewport_before_advancing(cx: &mut TestAppContext) {
    // Every row is taller than the 180px viewport (400px each); page step is 0.9 * 180 = 162px.
    let fixture = make_list(cx, vec![400.; 5]);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 180.);
    draw(&mut visual);
    focus_list(&mut visual, &fixture.list);
    let area = bounds(&mut visual, "LIST");

    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );
    press_key(&mut visual, "pagedown");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0),
        "pagedown inside a tall row scrolls the row before changing active row"
    );
    assert_near(
        bounds(&mut visual, "ROW/0").top(),
        area.top() - px(162.),
        1.0,
        "pagedown scrolls down by 0.9 of the viewport height",
    );
    press_key(&mut visual, "pagedown");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0),
        "pagedown cut short at the tall row's bottom stays on the same row"
    );
    assert_near(
        bounds(&mut visual, "ROW/0").bottom(),
        area.bottom(),
        1.0,
        "second pagedown stops flush with the tall row's bottom edge",
    );
    press_key(&mut visual, "pagedown");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(1),
        "pagedown at the tall row's bottom edge advances to the next row"
    );
    assert_near(
        bounds(&mut visual, "ROW/1").top(),
        area.top(),
        1.0,
        "arriving at the next tall row shows its top",
    );
    press_key(&mut visual, "pageup");
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0),
        "pageup at the tall row's top edge retreats to the previous row"
    );
    assert_near(
        bounds(&mut visual, "ROW/0").top(),
        area.top(),
        1.0,
        "arriving at the previous tall row shows its top",
    );
}

#[gpui::test]
fn keep_at_bottom_keys_stop_and_resume_following(cx: &mut TestAppContext) {
    let fixture = make_list(cx, vec![30.; 40]);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 180.);
    visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
    });
    draw(&mut visual);
    focus_list(&mut visual, &fixture.list);

    assert!(visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(39)
    );

    let follow_events = || -> Vec<bool> {
        fixture
            .events
            .borrow()
            .iter()
            .filter_map(|event| match *event {
                VirtualListEvent::FollowChanged { following } => Some(following),
                _ => None,
            })
            .collect()
    };
    assert_eq!(follow_events(), vec![true]);

    // Up stops following; End resumes following.
    press_key(&mut visual, "up");
    assert!(!visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(38)
    );
    assert_eq!(follow_events(), vec![true, false]);

    press_key(&mut visual, "end");
    assert!(visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(39)
    );
    assert_eq!(follow_events(), vec![true, false, true]);

    // PageUp stops following; Ctrl-End resumes following.
    press_key(&mut visual, "pageup");
    assert!(!visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert_eq!(follow_events(), vec![true, false, true, false]);

    press_key(&mut visual, "ctrl-end");
    assert!(visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(39)
    );
    assert_eq!(follow_events(), vec![true, false, true, false, true]);

    // Home stops following; End resumes following.
    press_key(&mut visual, "home");
    assert!(!visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );
    assert_eq!(follow_events(), vec![true, false, true, false, true, false]);

    press_key(&mut visual, "end");
    assert!(visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(39)
    );
    assert_eq!(
        follow_events(),
        vec![true, false, true, false, true, false, true]
    );

    #[cfg(target_os = "macos")]
    {
        press_key(&mut visual, "cmd-up");
        assert!(!visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(0)
        );
        press_key(&mut visual, "cmd-down");
        assert!(visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(39)
        );
    }
}

#[gpui::test]
fn reveal_brings_far_unmeasured_and_oversized_rows_into_view_in_same_frame(
    cx: &mut TestAppContext,
) {
    // 1. Far jump to unmeasured row 50,000 and 99,999 in a 100,000-row mixed-height list, in one frame.
    {
        let mut app = cx.new_app();
        let list = app.update(|cx| {
            yard_ui::init(cx);
            cx.new(|cx| {
                VirtualList::new(
                    "huge-reveal-list",
                    "Huge list",
                    100_000,
                    |index, _| ElementId::Integer(index as u64),
                    |index, _, _, _| {
                        let h = mixed_height(index);
                        VirtualListRow::new(
                            div()
                                .debug_selector(move || format!("ROW/{index}"))
                                .w_full()
                                .h(px(h))
                                .child(Label::new(format!("Row {index}"))),
                        )
                    },
                    cx,
                )
            })
        });
        let mut visual = open_list(&mut app, list.clone(), 320., 220.);
        draw(&mut visual);
        focus_list(&mut visual, &list);
        let area = bounds(&mut visual, "LIST");

        // Jump to unmeasured row 50,000 via set_active and draw a SINGLE frame.
        visual.update(|_, cx| {
            list.update(cx, |list, cx| {
                list.set_active(Some(50_000), Reveal::Nearest, cx)
            });
        });
        draw_once(&mut visual);
        let row_mid = bounds(&mut visual, "ROW/50000");
        assert!(
            row_mid.top() >= area.top() - px(1.) && row_mid.bottom() <= area.bottom() + px(1.),
            "far unmeasured row 50,000 must be brought into view in the same frame: row={row_mid:?}, area={area:?}"
        );

        // Jump to unmeasured row 99,999 via `end` key in a SINGLE frame.
        press_key_once(&mut visual, "end");
        let row_last = bounds(&mut visual, "ROW/99999");
        assert!(
            row_last.top() >= area.top() - px(1.) && row_last.bottom() <= area.bottom() + px(1.),
            "end key must reveal unmeasured row 99,999 in the same frame: row={row_last:?}, area={area:?}"
        );

        // Jump back to row 0 via `home` key in a SINGLE frame.
        press_key_once(&mut visual, "home");
        let row_first = bounds(&mut visual, "ROW/0");
        assert!(
            row_first.top() >= area.top() - px(1.) && row_first.bottom() <= area.bottom() + px(1.),
            "home key must reveal row 0 in the same frame: row={row_first:?}, area={area:?}"
        );
    }

    // 2. Row taller than the viewport: its top is shown in the same frame without oscillating.
    {
        let mut app = cx.new_app();
        let mut heights = vec![30.; 20];
        heights[10] = 420.;
        let fixture = make_list(&mut app, heights);
        let mut visual = open_list(&mut app, fixture.list.clone(), 320., 180.);
        draw(&mut visual);
        focus_list(&mut visual, &fixture.list);
        let area = bounds(&mut visual, "LIST");

        visual.update(|_, cx| {
            fixture.list.update(cx, |list, cx| {
                list.set_active(Some(10), Reveal::Nearest, cx)
            });
        });
        draw_once(&mut visual);
        let tall = bounds(&mut visual, "ROW/10");
        assert_near(
            tall.size.height,
            px(420.),
            0.5,
            "row 10 is taller than view",
        );
        assert_near(
            tall.top(),
            area.top(),
            1.5,
            "a row taller than the viewport must show its top in the same frame",
        );

        // A subsequent frame must not oscillate.
        draw_once(&mut visual);
        let tall_after = bounds(&mut visual, "ROW/10");
        assert_near(
            tall_after.top(),
            area.top(),
            1.5,
            "oversized active row must stay top-aligned without oscillating",
        );

        // Stepping down into an oversized row from the row above also aligns its top.
        visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.set_active(Some(9), Reveal::Nearest, cx));
        });
        draw(&mut visual);
        press_key_once(&mut visual, "down");
        let tall_from_down = bounds(&mut visual, "ROW/10");
        assert_near(
            tall_from_down.top(),
            area.top(),
            1.5,
            "moving down into an oversized row must show its top in the same frame",
        );
    }
}

#[gpui::test]
fn active_row_survives_removals_shifts_reset_and_empty_keeping_focus(cx: &mut TestAppContext) {
    let fixture = make_list(cx, vec![30.; 10]);
    let mut host = open_in_host(cx, fixture.list.clone(), 320., 180.);
    draw(&mut host.visual);
    focus_list(&mut host.visual, &fixture.list);

    let active_events = || -> Vec<Option<usize>> {
        fixture
            .events
            .borrow()
            .iter()
            .filter_map(|event| match *event {
                VirtualListEvent::ActiveChanged { index } => Some(index),
                _ => None,
            })
            .collect()
    };

    // set_active moves active row and emits ActiveChanged.
    host.visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.set_active(Some(5), Reveal::Nearest, cx));
    });
    draw(&mut host.visual);
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(5)
    );
    assert_eq!(active_events(), vec![Some(5)]);

    // Removing 2 rows above active (0..2) shifts active 5 -> 3.
    fixture.heights.borrow_mut().drain(0..2);
    host.visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.splice(0..2, 0, cx).unwrap());
    });
    draw(&mut host.visual);
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(3)
    );
    assert!(is_list_focused(&mut host.visual, &fixture.list));

    // Prepending 2 rows shifts active 3 -> 5.
    fixture.heights.borrow_mut().splice(0..0, [30., 30.]);
    host.visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.prepend_keeping_position(2, cx));
    });
    draw(&mut host.visual);
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(5)
    );
    assert!(is_list_focused(&mut host.visual, &fixture.list));

    // Removing the active row in the middle (5..6) activates nearest remaining row (index 5).
    fixture.heights.borrow_mut().remove(5);
    host.visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.splice(5..6, 0, cx).unwrap());
    });
    draw(&mut host.visual);
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(5)
    );
    assert!(
        is_list_focused(&mut host.visual, &fixture.list),
        "focus must stay on the list when the active row is removed"
    );

    // Removing the last row while it is active activates the new last row.
    let last = fixture.heights.borrow().len() - 1;
    host.visual.update(|_, cx| {
        fixture.list.update(cx, |list, cx| {
            list.set_active(Some(last), Reveal::Nearest, cx)
        });
    });
    draw(&mut host.visual);
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(last)
    );
    fixture.heights.borrow_mut().pop();
    host.visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.splice(last..last + 1, 0, cx).unwrap());
    });
    draw(&mut host.visual);
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(last - 1),
        "removing the last active row must activate the new last row"
    );
    assert!(is_list_focused(&mut host.visual, &fixture.list));

    // reset(3) clamps active to Some(2) and keeps focus.
    fixture.heights.borrow_mut().truncate(3);
    host.visual.update(|_, cx| {
        fixture.list.update(cx, |list, cx| list.reset(3, cx));
    });
    draw(&mut host.visual);
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2)
    );
    assert!(is_list_focused(&mut host.visual, &fixture.list));

    // set_active beyond end clamps to last row.
    host.visual.update(|_, cx| {
        fixture.list.update(cx, |list, cx| {
            list.set_active(Some(99), Reveal::Nearest, cx)
        });
    });
    draw(&mut host.visual);
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2)
    );

    // reset(0) sets active to None and keeps focus on the list.
    fixture.heights.borrow_mut().clear();
    host.visual.update(|_, cx| {
        fixture.list.update(cx, |list, cx| list.reset(0, cx));
    });
    draw(&mut host.visual);
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        None,
        "empty list has no active row"
    );
    assert!(
        is_list_focused(&mut host.visual, &fixture.list),
        "focus must stay on the list when it becomes empty"
    );

    // Keys on an empty focused list must not panic, activate, or leak.
    let events_before_empty_keys = fixture.events.borrow().len();
    for key in [
        "up", "down", "pageup", "pagedown", "home", "end", "enter", "space",
    ] {
        press_key(&mut host.visual, key);
    }
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        None
    );
    assert_eq!(fixture.events.borrow().len(), events_before_empty_keys);
    assert_eq!(
        host.leaked_keys.get(),
        0,
        "keys on an empty focused list must not leak"
    );
    assert!(is_list_focused(&mut host.visual, &fixture.list));

    // Pushing rows back into an empty list restores an active row.
    fixture.heights.borrow_mut().extend([30., 30., 30.]);
    host.visual.update(|_, cx| {
        fixture.list.update(cx, |list, cx| list.push(3, cx));
    });
    draw(&mut host.visual);
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );

    // Removing the sole remaining row via splice sets active to None and keeps focus.
    fixture.heights.borrow_mut().clear();
    host.visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.splice(0..3, 0, cx).unwrap());
    });
    draw(&mut host.visual);
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        None
    );
    assert!(is_list_focused(&mut host.visual, &fixture.list));
}

#[gpui::test]
fn enter_space_and_click_activate_and_click_focuses_and_sets_active(cx: &mut TestAppContext) {
    let fixture = make_list(cx, vec![30.; 6]);
    let mut host = open_in_host(cx, fixture.list.clone(), 320., 220.);
    draw(&mut host.visual);

    // Start with focus on `before`, outside the list.
    host.visual.update(|window, cx| {
        window.activate_window();
        host.before.focus(window, cx);
    });
    draw(&mut host.visual);
    assert!(!is_list_focused(&mut host.visual, &fixture.list));

    // Clicking row 2 focuses the list, makes row 2 active, and activates it.
    click_selector(&mut host.visual, "ROW/2");
    assert!(
        is_list_focused(&mut host.visual, &fixture.list),
        "clicking a row must focus the list"
    );
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2),
        "clicking a row must make it active"
    );
    assert_eq!(
        *fixture.events.borrow(),
        vec![
            VirtualListEvent::ActiveChanged { index: Some(2) },
            VirtualListEvent::Activated { index: 2 },
        ]
    );

    // Clicking the already-active row activates it again without a duplicate ActiveChanged.
    fixture.events.borrow_mut().clear();
    click_selector(&mut host.visual, "ROW/2");
    assert_eq!(
        *fixture.events.borrow(),
        vec![VirtualListEvent::Activated { index: 2 }]
    );

    // Moving down emits ActiveChanged only; Enter and Space each emit Activated.
    fixture.events.borrow_mut().clear();
    press_key(&mut host.visual, "down");
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(3)
    );
    assert_eq!(
        *fixture.events.borrow(),
        vec![VirtualListEvent::ActiveChanged { index: Some(3) }]
    );

    press_key(&mut host.visual, "enter");
    press_key(&mut host.visual, "space");
    assert_eq!(
        *fixture.events.borrow(),
        vec![
            VirtualListEvent::ActiveChanged { index: Some(3) },
            VirtualListEvent::Activated { index: 3 },
            VirtualListEvent::Activated { index: 3 },
        ]
    );
}

#[gpui::test]
fn following_after_end_tracks_appended_rows_across_tab_until_moved_up(cx: &mut TestAppContext) {
    let fixture = make_list(cx, vec![30.; 20]);
    let mut host = open_in_host(cx, fixture.list.clone(), 320., 180.);
    host.visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.set_keep_at_bottom(true, cx));
    });
    draw(&mut host.visual);
    assert!(
        host.visual
            .read(|cx| fixture.list.read(cx).is_following_bottom()),
        "keep_at_bottom list must start following the bottom"
    );

    // Focus the list via keyboard and press End.
    host.visual.update(|window, cx| {
        window.activate_window();
        host.before.focus(window, cx);
    });
    draw(&mut host.visual);
    press_key(&mut host.visual, "tab");
    assert!(is_list_focused(&mut host.visual, &fixture.list));

    press_key(&mut host.visual, "end");
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(19),
        "End must activate the last row"
    );
    assert!(
        host.visual
            .read(|cx| fixture.list.read(cx).is_following_bottom()),
        "End must keep following the bottom"
    );

    // Append several screens of rows (viewport is 180px = 6 rows): active stays on the last row.
    let area = bounds(&mut host.visual, "LIST");
    for (expected_last, selector) in [(34usize, "ROW/34"), (49, "ROW/49"), (64, "ROW/64")] {
        fixture.heights.borrow_mut().extend([30.; 15]);
        assert_eq!(fixture.heights.borrow().len() - 1, expected_last);
        host.visual
            .update(|_, cx| fixture.list.update(cx, |list, cx| list.push(15, cx)));
        draw(&mut host.visual);
        assert!(
            host.visual
                .read(|cx| fixture.list.read(cx).is_following_bottom()),
            "list must keep following after appending rows"
        );
        assert_eq!(
            host.visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(expected_last),
            "after End, active row must follow each appended last row"
        );
        let last_bounds = host
            .visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("expected last row {expected_last} to be visible"));
        assert!(
            last_bounds.bottom() <= area.bottom() + px(1.0),
            "appended last row must remain in view at the bottom: {last_bounds:?} vs {area:?}"
        );
    }

    // Enter activates the new last row (64).
    let last_after_appends = fixture.heights.borrow().len() - 1;
    fixture.events.borrow_mut().clear();
    press_key(&mut host.visual, "enter");
    assert_eq!(
        *fixture.events.borrow(),
        vec![VirtualListEvent::Activated {
            index: last_after_appends
        }],
        "Enter must activate the followed last row"
    );

    // Tab out, append another screen of rows, and Shift-Tab back: still following with last row active.
    press_key(&mut host.visual, "tab");
    assert!(
        host.visual
            .update(|window, _| host.after.is_focused(window)),
        "Tab must leave the list"
    );
    fixture.heights.borrow_mut().extend([30.; 15]);
    let expected_after_return = fixture.heights.borrow().len() - 1;
    host.visual
        .update(|_, cx| fixture.list.update(cx, |list, cx| list.push(15, cx)));
    draw(&mut host.visual);

    press_key(&mut host.visual, "shift-tab");
    assert!(
        is_list_focused(&mut host.visual, &fixture.list),
        "Shift-Tab must return focus to the list"
    );
    assert!(
        host.visual
            .read(|cx| fixture.list.read(cx).is_following_bottom()),
        "Tabbing out and back must keep is_following_bottom() true"
    );
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(expected_after_return),
        "returning to a following list must keep the last row active"
    );
    fixture.events.borrow_mut().clear();
    press_key(&mut host.visual, "enter");
    assert_eq!(
        *fixture.events.borrow(),
        vec![VirtualListEvent::Activated {
            index: expected_after_return
        }],
        "Enter after returning with Shift-Tab must activate the last row"
    );

    // Moving the active row up stops following, and further appends leave active stationary.
    press_key(&mut host.visual, "up");
    assert!(
        !host
            .visual
            .read(|cx| fixture.list.read(cx).is_following_bottom()),
        "moving active row up must stop following"
    );
    let stopped_at = expected_after_return - 1;
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(stopped_at)
    );
    fixture.heights.borrow_mut().extend([30.; 15]);
    host.visual
        .update(|_, cx| fixture.list.update(cx, |list, cx| list.push(15, cx)));
    draw(&mut host.visual);
    assert!(
        !host
            .visual
            .read(|cx| fixture.list.read(cx).is_following_bottom()),
        "appending after moving up must stay paused"
    );
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(stopped_at),
        "active row must not jump to the new end once following stopped"
    );

    // Pressing End again resumes following the last row on subsequent appends.
    press_key(&mut host.visual, "end");
    let resumed_last = fixture.heights.borrow().len() - 1;
    assert!(
        host.visual
            .read(|cx| fixture.list.read(cx).is_following_bottom()),
        "End after pausing must resume following"
    );
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(resumed_last)
    );
    fixture.heights.borrow_mut().extend([30.; 15]);
    let final_last = fixture.heights.borrow().len() - 1;
    host.visual
        .update(|_, cx| fixture.list.update(cx, |list, cx| list.push(15, cx)));
    draw(&mut host.visual);
    assert!(
        host.visual
            .read(|cx| fixture.list.read(cx).is_following_bottom())
    );
    assert_eq!(
        host.visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(final_last),
        "appending after resuming with End must follow the new last row"
    );
}

// YARD#37: First in the large tour calls set_active(Some(0)), not a key action.
#[gpui::test]
fn first_after_prepend_at_end_reveals_first_row(cx: &mut TestAppContext) {
    first_after_prepends(cx, 1, false);
}

#[gpui::test]
fn first_after_several_prepends_at_end_reveals_first_row(cx: &mut TestAppContext) {
    first_after_prepends(cx, 3, false);
}

#[gpui::test]
fn first_after_prepend_while_following_bottom_reveals_first_row(cx: &mut TestAppContext) {
    first_after_prepends(cx, 1, true);
}

fn first_after_prepends(cx: &mut TestAppContext, prepends: usize, keep_bottom: bool) {
    let fixture = make_list(cx, (0..100_000).map(mixed_height).collect());
    let mut visual = open_list(cx, fixture.list.clone(), 320., 220.);
    visual.update(|_, cx| {
        fixture.list.update(cx, |list, cx| {
            list.set_keep_at_bottom(keep_bottom, cx);
            list.set_active(Some(usize::MAX), Reveal::Nearest, cx);
        });
    });
    draw(&mut visual);
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(99_999)
    );
    bounds(&mut visual, "ROW/99999");
    for step in 1..=prepends {
        fixture.heights.borrow_mut().splice(0..0, [30.; 5]);
        visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.prepend_keeping_position(5, cx));
        });
        draw(&mut visual);
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).count()),
            100_000 + step * 5
        );
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(99_999 + step * 5)
        );
        let visible = visual.read(|cx| fixture.list.read(cx).visible_range());
        assert_eq!(
            visible.end,
            100_000 + step * 5,
            "prepend must retain the end viewport"
        );
    }
    if keep_bottom {
        assert!(visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    }
    visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.set_active(Some(0), Reveal::Nearest, cx));
    });
    draw(&mut visual);
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );
    let area = bounds(&mut visual, "LIST");
    let first = bounds(&mut visual, "ROW/0");
    assert!(
        first.top() >= area.top() - px(1.) && first.bottom() <= area.bottom() + px(1.),
        "First must reveal row 0: {first:?} vs {area:?}"
    );
    draw(&mut visual);
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(0)
    );
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).visible_range().start),
        0
    );
    if keep_bottom {
        assert!(!visual.read(|cx| fixture.list.read(cx).is_following_bottom()));
    }
}
