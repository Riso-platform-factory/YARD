#[path = "support/virtual_list.rs"]
mod support;
#[path = "support/text_area_text_system.rs"]
#[allow(dead_code)]
mod text_system;

use gpui::{
    AnyElement, App, AppContext, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    InteractiveElement, IntoElement, LayoutId, ParentElement, Pixels, Styled, TestAppContext,
    Window, div, point, px, size,
};
use serde_json::json;
use std::{
    cell::RefCell,
    collections::BTreeSet,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use support::{
    BoundsProbe, IdProbe, RecordedBounds, StateProbe, assert_near, bounds, drag_thumb, draw,
    draw_once, init_scale_settings, mixed_height, open, open_list, painted_bounds, set_scale,
    thumbs_at_right_edge, wheel,
};
use yard_settings::WriteOutcome;
use yard_ui::{CardScroll, Label, Space, VirtualList, VirtualListRow, v_flex};

#[gpui::test]
fn zero_and_one_row_lists_build_exact_expected_items(cx: &mut TestAppContext) {
    // 0 rows: builder and item_id are never called.
    {
        let mut app = cx.new_app();
        let built = Rc::new(RefCell::new(Vec::new()));
        let ids_queried = Rc::new(RefCell::new(Vec::new()));
        let list = app.update(|cx| {
            yard_ui::init(cx);
            let built = built.clone();
            let ids_queried = ids_queried.clone();
            cx.new(|cx| {
                VirtualList::new(
                    "empty-list",
                    "Empty list",
                    0,
                    move |index, _| {
                        ids_queried.borrow_mut().push(index);
                        ElementId::Name(format!("item-{index}").into())
                    },
                    move |index, _, _, _| {
                        built.borrow_mut().push(index);
                        VirtualListRow::new(div().h(px(24.)))
                    },
                    cx,
                )
            })
        });
        assert_eq!(app.read(|cx| list.read(cx).count()), 0);
        let mut visual = open_list(&mut app, list, 320., 240.);
        draw(&mut visual);
        assert!(built.borrow().is_empty(), "0-row list must build no rows");
        assert!(
            ids_queried.borrow().is_empty(),
            "0-row list must query no item ids"
        );
    }

    // 1 row: only index 0 is built and carries the ElementId returned by item_id.
    {
        let mut app = cx.new_app();
        let built = Rc::new(RefCell::new(Vec::new()));
        let ids_queried = Rc::new(RefCell::new(Vec::new()));
        let probed_paths = Rc::new(RefCell::new(Vec::new()));
        let expected_id = ElementId::Name("single-row-id".into());
        let list = app.update(|cx| {
            yard_ui::init(cx);
            let built = built.clone();
            let ids_queried = ids_queried.clone();
            let probed_paths = probed_paths.clone();
            let row_id = expected_id.clone();
            cx.new(|cx| {
                VirtualList::new(
                    "one-row-list",
                    "One row list",
                    1,
                    move |index, _| {
                        ids_queried.borrow_mut().push(index);
                        row_id.clone()
                    },
                    move |index, _, _, _| {
                        built.borrow_mut().push(index);
                        VirtualListRow::new(IdProbe::new(
                            index,
                            probed_paths.clone(),
                            div()
                                .debug_selector(move || format!("ROW/{index}"))
                                .w_full()
                                .h(px(36.))
                                .child(Label::new("Only row")),
                        ))
                    },
                    cx,
                )
            })
        });
        assert_eq!(app.read(|cx| list.read(cx).count()), 1);
        let mut visual = open_list(&mut app, list, 320., 240.);
        draw(&mut visual);

        assert_eq!(
            built.borrow().iter().copied().collect::<BTreeSet<_>>(),
            BTreeSet::from([0]),
            "1-row list builds only row 0: {:?}",
            built.borrow()
        );
        assert!(
            ids_queried.borrow().iter().all(|&ix| ix == 0) && !ids_queried.borrow().is_empty(),
            "1-row list queries item_id only for row 0: {:?}",
            ids_queried.borrow()
        );
        let list_bounds = bounds(&mut visual, "LIST");
        let row_bounds = bounds(&mut visual, "ROW/0");
        assert_near(
            row_bounds.top(),
            list_bounds.top(),
            0.5,
            "single row starts at list top",
        );
        assert_near(row_bounds.size.height, px(36.), 0.5, "single row height");
        let paths = probed_paths.borrow();
        assert!(!paths.is_empty(), "single row was prepainted");
        assert!(
            paths
                .iter()
                .all(|(ix, path)| *ix == 0 && path.contains(&expected_id)),
            "built row must carry the ElementId from item_id: {paths:?}"
        );
    }
}

#[gpui::test]
fn hundred_thousand_mixed_height_rows_build_only_visible_plus_bounded_margin(
    cx: &mut TestAppContext,
) {
    const COUNT: usize = 100_000;
    const MAX_BUILT_PER_FRAME: usize = 80;

    let built = Rc::new(RefCell::new(Vec::new()));
    let ids_queried = Rc::new(RefCell::new(Vec::new()));
    let probed_paths = Rc::new(RefCell::new(Vec::new()));

    let list = cx.update(|cx| {
        yard_ui::init(cx);
        let built = built.clone();
        let ids_queried = ids_queried.clone();
        let probed_paths = probed_paths.clone();
        cx.new(|cx| {
            VirtualList::new(
                "big-list",
                "Big list",
                COUNT,
                move |index, _| {
                    ids_queried.borrow_mut().push(index);
                    ElementId::Name(format!("stable-row-{index}").into())
                },
                move |index, _, _, _| {
                    built.borrow_mut().push(index);
                    let height = mixed_height(index);
                    let content = if index.is_multiple_of(5) {
                        v_flex()
                            .debug_selector(move || format!("ROW/{index}"))
                            .w_full()
                            .h(px(height))
                            .child(Label::new(format!("Tall row {index}")))
                    } else if index.is_multiple_of(3) {
                        v_flex()
                            .debug_selector(move || format!("ROW/{index}"))
                            .w_full()
                            .h(px(height))
                            .child(Label::new(format!("Line 1 of {index}")))
                            .child(Label::new("Line 2"))
                            .child(Label::new("Line 3"))
                    } else {
                        v_flex()
                            .debug_selector(move || format!("ROW/{index}"))
                            .w_full()
                            .h(px(height))
                            .child(Label::new(format!("One line {index}")))
                    };
                    VirtualListRow::new(IdProbe::new(index, probed_paths.clone(), content))
                },
                cx,
            )
        })
    });
    assert_eq!(cx.read(|cx| list.read(cx).count()), COUNT);
    let mut visual = open_list(cx, list.clone(), 360., 240.);

    // 1. Initial frame at the top of 100,000 mixed-height rows (`open_list` draws frame 1
    //    synchronously; verify it stayed bounded, then measure one clean draw frame).
    assert!(
        built.borrow().len() <= MAX_BUILT_PER_FRAME,
        "opening frame built too many rows ({} > {MAX_BUILT_PER_FRAME}): {:?}",
        built.borrow().len(),
        built.borrow()
    );
    assert!(
        ids_queried.borrow().len() <= MAX_BUILT_PER_FRAME,
        "opening frame queried too many item ids: {}",
        ids_queried.borrow().len()
    );
    built.borrow_mut().clear();
    ids_queried.borrow_mut().clear();
    probed_paths.borrow_mut().clear();
    draw(&mut visual);
    let list_bounds = bounds(&mut visual, "LIST");
    {
        let built = built.borrow();
        let unique: BTreeSet<_> = built.iter().copied().collect();
        assert!(unique.contains(&0), "row 0 built at top: {built:?}");
        assert!(
            built.len() <= MAX_BUILT_PER_FRAME,
            "top frame built too many rows ({} > {MAX_BUILT_PER_FRAME}): {built:?}",
            built.len()
        );
        assert!(
            ids_queried.borrow().len() <= MAX_BUILT_PER_FRAME,
            "top frame queried too many item ids: {}",
            ids_queried.borrow().len()
        );
    }
    let row0 = bounds(&mut visual, "ROW/0");
    let row1 = bounds(&mut visual, "ROW/1");
    assert_near(row0.size.height, px(180.), 0.5, "row 0 is tall (180px)");
    assert_near(row1.size.height, px(24.), 0.5, "row 1 is one-line (24px)");
    assert_near(row1.top(), row0.bottom(), 0.5, "row 1 stacks below row 0");
    for &(index, ref path) in probed_paths.borrow().iter() {
        let expected = ElementId::Name(format!("stable-row-{index}").into());
        assert!(
            path.contains(&expected),
            "row {index} missing item_id {expected:?} in path {path:?}"
        );
    }

    // 2. Jump to the middle (50,000).
    built.borrow_mut().clear();
    ids_queried.borrow_mut().clear();
    probed_paths.borrow_mut().clear();
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(50_000, cx)));
    draw(&mut visual);
    {
        let built = built.borrow();
        assert!(
            built.contains(&50_000),
            "row 50,000 must be built after jumping to middle: {built:?}"
        );
        assert!(
            built.len() <= MAX_BUILT_PER_FRAME,
            "middle jump built too many rows ({} > {MAX_BUILT_PER_FRAME})",
            built.len()
        );
        assert!(
            ids_queried.borrow().len() <= MAX_BUILT_PER_FRAME,
            "middle jump queried too many item ids: {}",
            ids_queried.borrow().len()
        );
    }
    let mid = bounds(&mut visual, "ROW/50000");
    assert!(
        mid.top() >= list_bounds.top() - px(0.5) && mid.bottom() <= list_bounds.bottom() + px(0.5),
        "row 50,000 is visible inside the viewport: {mid:?} vs {list_bounds:?}"
    );
    assert!(
        probed_paths.borrow().iter().any(|(ix, path)| {
            *ix == 50_000 && path.contains(&ElementId::Name("stable-row-50000".into()))
        }),
        "middle row carries its ElementId from item_id"
    );

    // 3. Jump to the end (99,999).
    built.borrow_mut().clear();
    ids_queried.borrow_mut().clear();
    probed_paths.borrow_mut().clear();
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_end(cx)));
    draw(&mut visual);
    {
        let built = built.borrow();
        assert!(
            built.contains(&(COUNT - 1)),
            "last row must be built after scroll_to_end: {built:?}"
        );
        assert!(
            built.len() <= MAX_BUILT_PER_FRAME,
            "end jump built too many rows ({} > {MAX_BUILT_PER_FRAME})",
            built.len()
        );
        assert!(
            ids_queried.borrow().len() <= MAX_BUILT_PER_FRAME,
            "end jump queried too many item ids: {}",
            ids_queried.borrow().len()
        );
    }
    let last = bounds(&mut visual, "ROW/99999");
    assert_near(
        last.bottom(),
        list_bounds.bottom(),
        1.0,
        "last row sits flush at the bottom of the viewport",
    );
    assert!(
        probed_paths.borrow().iter().any(|(ix, path)| {
            *ix == COUNT - 1 && path.contains(&ElementId::Name("stable-row-99999".into()))
        }),
        "last row carries its ElementId from item_id"
    );
}

#[gpui::test]
fn row_element_ids_preserve_child_element_state_across_splice(cx: &mut TestAppContext) {
    let ids = Rc::new(RefCell::new(vec![100u64, 101, 102, 103]));
    let frame = Rc::new(RefCell::new(0u64));
    let observed = Rc::new(RefCell::new(Vec::new()));

    let list = cx.update(|cx| {
        yard_ui::init(cx);
        let ids_for_id = ids.clone();
        let ids_for_render = ids.clone();
        let frame = frame.clone();
        let observed = observed.clone();
        cx.new(|cx| {
            VirtualList::new(
                "stateful-ids",
                "Stateful IDs",
                4,
                move |index, _| ElementId::Integer(ids_for_id.borrow()[index]),
                move |index, _, _, _| {
                    let stable_id = ids_for_render.borrow()[index];
                    let initial_token = if *frame.borrow() == 0 {
                        10_000 + stable_id
                    } else {
                        99_999
                    };
                    VirtualListRow::new(StateProbe::new(
                        index,
                        initial_token,
                        observed.clone(),
                        div().w_full().h(px(30.)),
                    ))
                },
                cx,
            )
        })
    });
    let mut visual = open_list(cx, list.clone(), 300., 240.);
    // `open_list` draws frame 1 synchronously, initializing per-row element state.
    assert_eq!(
        *observed.borrow(),
        vec![(0, 10_100), (1, 10_101), (2, 10_102), (3, 10_103)],
        "opening frame initializes per-row element state"
    );

    // Subsequent frames pass a different initial_token (99_999); surviving rows keep
    // their stored state across both steady-state redraws and index-shifting splices.
    *frame.borrow_mut() = 1;
    observed.borrow_mut().clear();
    draw_once(&mut visual);
    assert_eq!(
        *observed.borrow(),
        vec![(0, 10_100), (1, 10_101), (2, 10_102), (3, 10_103)],
        "steady-state redraw preserves per-row element state keyed by item_id"
    );

    // Prepend two new rows: stable IDs 100..103 shift from indices 0..4 to 2..6.
    {
        let mut data = ids.borrow_mut();
        data.splice(0..0, [200, 201]);
    }
    visual.update(|_, cx| {
        list.update(cx, |list, cx| list.splice(0..0, 2, cx).unwrap());
    });
    // Settle any splice-triggered redraws, then inspect one clean frame.
    draw(&mut visual);
    observed.borrow_mut().clear();
    draw_once(&mut visual);
    assert_eq!(
        *observed.borrow(),
        vec![
            (0, 99_999),
            (1, 99_999),
            (2, 10_100),
            (3, 10_101),
            (4, 10_102),
            (5, 10_103),
        ],
        "surviving rows must retain GPUI element state keyed by item_id across index shifts"
    );
}

#[gpui::test]
fn splice_push_prepend_and_reset_update_count_and_rows(cx: &mut TestAppContext) {
    let items = Rc::new(RefCell::new(vec![10u64, 20, 30]));
    let list = cx.update(|cx| {
        yard_ui::init(cx);
        let id_items = items.clone();
        let render_items = items.clone();
        cx.new(|cx| {
            VirtualList::new(
                "changes-list",
                "Changes",
                3,
                move |index, _| ElementId::Integer(id_items.borrow()[index]),
                move |index, _, _, _| {
                    let id = render_items.borrow()[index];
                    VirtualListRow::new(
                        div()
                            .debug_selector(move || format!("ITEM/{id}"))
                            .w_full()
                            .h(px(30.)),
                    )
                },
                cx,
            )
        })
    });
    let mut visual = open_list(cx, list.clone(), 300., 240.);
    draw(&mut visual);
    assert_eq!(visual.read(|cx| list.read(cx).count()), 3);
    assert!(visual.debug_bounds("ITEM/10").is_some());
    assert!(visual.debug_bounds("ITEM/30").is_some());

    // push(2)
    items.borrow_mut().extend([40, 50]);
    visual.update(|_, cx| list.update(cx, |list, cx| list.push(2, cx)));
    draw(&mut visual);
    assert_eq!(visual.read(|cx| list.read(cx).count()), 5);
    assert!(visual.debug_bounds("ITEM/50").is_some());

    // splice(1..3, 1): replace [20, 30] with [25]
    items.borrow_mut().splice(1..3, [25]);
    visual.update(|_, cx| {
        list.update(cx, |list, cx| list.splice(1..3, 1, cx).unwrap());
    });
    draw(&mut visual);
    assert_eq!(visual.read(|cx| list.read(cx).count()), 4);
    assert!(visual.debug_bounds("ITEM/25").is_some());
    assert!(visual.debug_bounds("ITEM/20").is_none());
    assert!(visual.debug_bounds("ITEM/30").is_none());

    // prepend_keeping_position(2): prepend [1, 2] before [10, 25, 40, 50]
    items.borrow_mut().splice(0..0, [1, 2]);
    visual.update(|_, cx| list.update(cx, |list, cx| list.prepend_keeping_position(2, cx)));
    draw(&mut visual);
    assert_eq!(visual.read(|cx| list.read(cx).count()), 6);
    assert!(visual.debug_bounds("ITEM/10").is_some());

    // reset(2)
    *items.borrow_mut() = vec![700, 800];
    visual.update(|_, cx| list.update(cx, |list, cx| list.reset(2, cx)));
    draw(&mut visual);
    assert_eq!(visual.read(|cx| list.read(cx).count()), 2);
    assert!(visual.debug_bounds("ITEM/700").is_some());
    assert!(visual.debug_bounds("ITEM/800").is_some());
    assert!(visual.debug_bounds("ITEM/10").is_none());

    // reset(0)
    items.borrow_mut().clear();
    visual.update(|_, cx| list.update(cx, |list, cx| list.reset(0, cx)));
    draw(&mut visual);
    assert_eq!(visual.read(|cx| list.read(cx).count()), 0);
    assert!(visual.debug_bounds("ITEM/700").is_none());
}

#[gpui::test]
fn splice_refuses_out_of_bounds_and_reversed_ranges_keeping_previous_state(
    cx: &mut TestAppContext,
) {
    let list = cx.update(|cx| {
        yard_ui::init(cx);
        cx.new(|cx| {
            VirtualList::new(
                "refusal-list",
                "Refusal",
                10,
                |index, _| ElementId::Integer(index as u64),
                |index, _, _, _| {
                    VirtualListRow::new(
                        div()
                            .debug_selector(move || format!("ROW/{index}"))
                            .w_full()
                            .h(px(40.)),
                    )
                },
                cx,
            )
        })
    });
    let mut visual = open_list(cx, list.clone(), 300., 160.);
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(4, cx)));
    draw(&mut visual);
    let anchor_before = bounds(&mut visual, "ROW/4");

    // Ranges outside 0..=10 or reversed must be refused with previous state intact.
    #[allow(clippy::reversed_empty_ranges)]
    let invalid = [11..11, 0..11, 10..12, 6..3, usize::MAX..usize::MAX];
    for range in invalid {
        let result =
            visual.update(|_, cx| list.update(cx, |list, cx| list.splice(range.clone(), 3, cx)));
        assert!(
            result.is_err(),
            "range {range:?} outside count 10 must be refused"
        );
        assert_eq!(
            visual.read(|cx| list.read(cx).count()),
            10,
            "refused range {range:?} must keep previous count"
        );
        draw(&mut visual);
        assert_eq!(
            bounds(&mut visual, "ROW/4"),
            anchor_before,
            "refused range {range:?} must keep scroll position and rendered rows unchanged"
        );
    }
}

#[gpui::test]
fn remeasure_item_and_remeasure_items_update_layout_when_rows_grow(cx: &mut TestAppContext) {
    let heights = Rc::new(RefCell::new(vec![30.0_f32; 20]));
    let list = cx.update(|cx| {
        yard_ui::init(cx);
        let heights = heights.clone();
        cx.new(|cx| {
            VirtualList::new(
                "remeasure-list",
                "Remeasure",
                20,
                |index, _| ElementId::Integer(index as u64),
                move |index, _, _, _| {
                    let h = heights.borrow()[index];
                    VirtualListRow::new(
                        div()
                            .debug_selector(move || format!("ROW/{index}"))
                            .w_full()
                            .h(px(h)),
                    )
                },
                cx,
            )
        })
    });
    let mut visual = open_list(cx, list.clone(), 300., 400.);
    draw(&mut visual);

    let r1_before = bounds(&mut visual, "ROW/1");
    let r2_before = bounds(&mut visual, "ROW/2");
    assert_near(r1_before.size.height, px(30.), 0.5, "row 1 initial height");
    assert_near(
        r2_before.top(),
        r1_before.bottom(),
        0.5,
        "row 2 below row 1",
    );

    // Grow single row 1 from 30px -> 110px and call remeasure_item(1).
    heights.borrow_mut()[1] = 110.;
    visual.update(|_, cx| list.update(cx, |list, cx| list.remeasure_item(1, cx)));
    draw(&mut visual);

    let r1_after = bounds(&mut visual, "ROW/1");
    let r2_after = bounds(&mut visual, "ROW/2");
    assert_near(r1_after.size.height, px(110.), 0.5, "row 1 grew to 110px");
    assert_near(
        r2_after.top(),
        r1_after.bottom(),
        0.5,
        "row 2 shifted down by +80px without overlap",
    );
    assert_near(
        r2_after.top() - r2_before.top(),
        px(80.),
        0.5,
        "exact vertical shift after remeasure_item",
    );

    // Grow range 2..4 from 30px -> (70px, 90px) and call remeasure_items(2..4).
    {
        let mut h = heights.borrow_mut();
        h[2] = 70.;
        h[3] = 90.;
    }
    visual.update(|_, cx| list.update(cx, |list, cx| list.remeasure_items(2..4, cx)));
    draw(&mut visual);

    let r2 = bounds(&mut visual, "ROW/2");
    let r3 = bounds(&mut visual, "ROW/3");
    let r4 = bounds(&mut visual, "ROW/4");
    assert_near(r2.size.height, px(70.), 0.5, "row 2 grew to 70px");
    assert_near(r3.size.height, px(90.), 0.5, "row 3 grew to 90px");
    assert_near(
        r3.top(),
        r2.bottom(),
        0.5,
        "row 3 stacks cleanly below row 2",
    );
    assert_near(
        r4.top(),
        r3.bottom(),
        0.5,
        "row 4 stacks cleanly below row 3",
    );
}

#[gpui::test]
fn ui_font_size_and_density_changes_remeasure_every_row(cx: &mut TestAppContext) {
    let (_scale_settings, list) = cx.update(|cx| {
        let settings = init_scale_settings(cx);
        let list = cx.new(|cx| {
            VirtualList::new(
                "scale-list",
                "Scale list",
                40,
                |index, _| ElementId::Integer(index as u64),
                |index, _, window, cx| {
                    let row_height = Space::S24.px(window, cx);
                    VirtualListRow::new(
                        v_flex()
                            .debug_selector(move || format!("ROW/{index}"))
                            .w_full()
                            .h(row_height)
                            .child(Label::new(format!("Row {index}"))),
                    )
                },
                cx,
            )
        });
        (settings, list)
    });
    let mut visual = open_list(cx, list, 320., 320.);
    set_scale(&mut visual, "default", 16.);
    draw(&mut visual);

    let row0_default_16 = bounds(&mut visual, "ROW/0");
    let row1_default_16 = bounds(&mut visual, "ROW/1");
    assert_near(
        row1_default_16.top(),
        row0_default_16.bottom(),
        0.5,
        "rows stack at default 16px",
    );

    // Increase UI font size without manually calling remeasure(): list remeasures automatically.
    set_scale(&mut visual, "default", 24.);
    draw(&mut visual);
    let row0_default_24 = bounds(&mut visual, "ROW/0");
    let row1_default_24 = bounds(&mut visual, "ROW/1");
    assert!(
        row0_default_24.size.height > row0_default_16.size.height + px(4.),
        "font size increase must remeasure rows taller: {row0_default_16:?} -> {row0_default_24:?}"
    );
    assert_near(
        row1_default_24.top(),
        row0_default_24.bottom(),
        0.5,
        "rows must not overlap after font size change",
    );

    // Change UI density from compact to comfortable without manually calling remeasure().
    set_scale(&mut visual, "compact", 16.);
    draw(&mut visual);
    let row0_compact = bounds(&mut visual, "ROW/0");
    let row1_compact = bounds(&mut visual, "ROW/1");
    assert_near(
        row1_compact.top(),
        row0_compact.bottom(),
        0.5,
        "rows stack cleanly at compact density",
    );

    set_scale(&mut visual, "comfortable", 16.);
    draw(&mut visual);
    let row0_comfortable = bounds(&mut visual, "ROW/0");
    let row1_comfortable = bounds(&mut visual, "ROW/1");
    assert!(
        row0_comfortable.size.height > row0_compact.size.height + px(1.),
        "density change from compact to comfortable must remeasure rows taller: {row0_compact:?} -> {row0_comfortable:?}"
    );
    assert_near(
        row1_comfortable.top(),
        row0_comfortable.bottom(),
        0.5,
        "rows must not overlap after density change",
    );
}

#[gpui::test]
fn set_estimated_item_height_makes_scrollbar_proportional_before_measuring(
    cx: &mut TestAppContext,
) {
    // Compare first-frame thumb size with and without an estimated height for 1,000 rows,
    // and check proportionality between 30 rows and 60 rows before off-screen rows are measured.
    let measure_first_frame_thumb = |parent_cx: &mut TestAppContext,
                                     count: usize,
                                     estimated: Option<(Space, f32)>|
     -> (gpui::Pixels, usize, usize) {
        let mut app = parent_cx.new_app();
        let built = Rc::new(RefCell::new(Vec::new()));
        let list = app.update(|cx| {
            yard_ui::init(cx);
            cx.set_reduce_motion(true);
            let built = built.clone();
            cx.new(|cx| {
                let mut list = VirtualList::new(
                    "est-list",
                    "Estimated",
                    count,
                    |index, _| ElementId::Integer(index as u64),
                    move |index, _, window, cx| {
                        built.borrow_mut().push(index);
                        VirtualListRow::new(div().w_full().h(Space::S40.px(window, cx)))
                    },
                    cx,
                );
                if estimated.is_some() {
                    list.set_estimated_item_height(estimated, cx);
                }
                list
            })
        });
        let mut visual = open_list(&mut app, list, 320., 400.);
        let frame1_rows = std::mem::take(&mut *built.borrow_mut());
        draw(&mut visual);
        let frame2_rows = std::mem::take(&mut *built.borrow_mut());
        let max_per_frame = frame1_rows.len().max(frame2_rows.len());
        let unique_built: BTreeSet<usize> = frame1_rows.into_iter().chain(frame2_rows).collect();
        let area = bounds(&mut visual, "LIST");
        let painted = painted_bounds(&mut visual);
        let thumbs = thumbs_at_right_edge(area, &painted);
        let thumb = thumbs.first().unwrap_or_else(|| {
            panic!("expected a vertical scrollbar thumb for {count} rows: {painted:?}")
        });
        (thumb.size.height, unique_built.len(), max_per_frame)
    };

    let (unestimated_1000, unique_unestimated, per_frame_unestimated) =
        measure_first_frame_thumb(cx, 1_000, None);
    let (estimated_1000, unique_estimated, per_frame_estimated) =
        measure_first_frame_thumb(cx, 1_000, Some((Space::S40, 1.)));
    assert!(
        unique_unestimated <= 80
            && per_frame_unestimated <= 80
            && unique_estimated <= 80
            && per_frame_estimated <= 80,
        "neither list should measure all 1,000 rows: unestimated=(unique={unique_unestimated}, per_frame={per_frame_unestimated}), estimated=(unique={unique_estimated}, per_frame={per_frame_estimated})"
    );
    assert!(
        estimated_1000 < unestimated_1000 * 0.5,
        "estimated height must make the 1,000-row thumb much smaller before measuring: estimated={estimated_1000:?} vs unestimated={unestimated_1000:?}"
    );

    // 30 rows (1,200px) vs 60 rows (2,400px) in a 400px viewport: both are above Zed's
    // 25px minimum thumb size, so the 60-row thumb should be roughly half the 30-row thumb
    // on frame 1 while off-screen rows remain unmeasured.
    let (thumb_30, unique_30, per_frame_30) =
        measure_first_frame_thumb(cx, 30, Some((Space::S40, 1.)));
    let (thumb_60, unique_60, per_frame_60) =
        measure_first_frame_thumb(cx, 60, Some((Space::S40, 1.)));
    assert!(
        unique_60 < 40 && per_frame_60 < 40,
        "60-row estimated list should not measure all rows up front: 60-row=(unique={unique_60}, per_frame={per_frame_60}), 30-row=(unique={unique_30}, per_frame={per_frame_30})"
    );
    let ratio = f32::from(thumb_30) / f32::from(thumb_60);
    assert!(
        (1.6..=2.4).contains(&ratio),
        "thumb height should scale proportionally with row count before measuring: 30-row={thumb_30:?}, 60-row={thumb_60:?}, ratio={ratio:.2}"
    );
}

#[gpui::test]
fn inserting_or_removing_rows_above_viewport_keeps_first_visible_row_stationary(
    cx: &mut TestAppContext,
) {
    let items = Rc::new(RefCell::new((1_000u64..1_060).collect::<Vec<_>>()));
    let list = cx.update(|cx| {
        yard_ui::init(cx);
        let id_items = items.clone();
        let render_items = items.clone();
        cx.new(|cx| {
            VirtualList::new(
                "anchor-splice",
                "Anchor splice",
                60,
                move |index, _| ElementId::Integer(id_items.borrow()[index]),
                move |index, _, _, _| {
                    let id = render_items.borrow()[index];
                    let height = if id % 2 == 0 { 36. } else { 52. };
                    VirtualListRow::new(
                        div()
                            .debug_selector(move || format!("ITEM/{id}"))
                            .w_full()
                            .h(px(height)),
                    )
                },
                cx,
            )
        })
    });
    let mut visual = open_list(cx, list.clone(), 320., 220.);
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(25, cx)));
    draw(&mut visual);
    let area = bounds(&mut visual, "LIST");
    // Nudge slightly into item 1025 so we test anchoring with a non-zero intra-row offset too.
    wheel(&mut visual, area.center(), 0., -14.);

    let anchor_before = bounds(&mut visual, "ITEM/1025");

    // Insert 10 rows above the viewport (at index 0): item 1025 moves to index 35.
    items.borrow_mut().splice(0..0, 500u64..510);
    visual.update(|_, cx| {
        list.update(cx, |list, cx| list.splice(0..0, 10, cx).unwrap());
    });
    draw(&mut visual);
    let anchor_after_insert = bounds(&mut visual, "ITEM/1025");
    assert_near(
        anchor_after_insert.top(),
        anchor_before.top(),
        0.5,
        "inserting rows above viewport must not move the first visible row",
    );

    // Remove 6 rows above the viewport (0..6): item 1025 moves to index 29.
    items.borrow_mut().splice(0..6, std::iter::empty());
    visual.update(|_, cx| {
        list.update(cx, |list, cx| list.splice(0..6, 0, cx).unwrap());
    });
    draw(&mut visual);
    let anchor_after_remove = bounds(&mut visual, "ITEM/1025");
    assert_near(
        anchor_after_remove.top(),
        anchor_before.top(),
        0.5,
        "removing rows above viewport must not move the first visible row",
    );
}

#[gpui::test]
fn height_change_above_viewport_keeps_first_visible_row_stationary(cx: &mut TestAppContext) {
    let heights = Rc::new(RefCell::new(vec![32.0_f32; 60]));
    let list = cx.update(|cx| {
        yard_ui::init(cx);
        let heights = heights.clone();
        cx.new(|cx| {
            VirtualList::new(
                "anchor-height",
                "Anchor height",
                60,
                |index, _| ElementId::Integer(index as u64),
                move |index, _, _, _| {
                    let h = heights.borrow()[index];
                    VirtualListRow::new(
                        div()
                            .debug_selector(move || format!("ROW/{index}"))
                            .w_full()
                            .h(px(h)),
                    )
                },
                cx,
            )
        })
    });
    let mut visual = open_list(cx, list.clone(), 320., 220.);
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(25, cx)));
    draw(&mut visual);
    let anchor_before = bounds(&mut visual, "ROW/25");

    // Grow a single row above the viewport and remeasure it.
    heights.borrow_mut()[5] = 200.;
    visual.update(|_, cx| list.update(cx, |list, cx| list.remeasure_item(5, cx)));
    draw(&mut visual);
    assert_near(
        bounds(&mut visual, "ROW/25").top(),
        anchor_before.top(),
        0.5,
        "growing a row above viewport must not shift the first visible row",
    );

    // Grow a range of rows above the viewport and remeasure them.
    for h in &mut heights.borrow_mut()[0..10] {
        *h += 50.;
    }
    visual.update(|_, cx| list.update(cx, |list, cx| list.remeasure_items(0..10, cx)));
    draw(&mut visual);
    assert_near(
        bounds(&mut visual, "ROW/25").top(),
        anchor_before.top(),
        0.5,
        "growing multiple rows above viewport must not shift the first visible row",
    );
}

#[gpui::test]
fn prepend_keeping_position_anchors_first_visible_row_even_at_very_top(cx: &mut TestAppContext) {
    let items = Rc::new(RefCell::new((1_000u64..1_030).collect::<Vec<_>>()));
    let list = cx.update(|cx| {
        yard_ui::init(cx);
        let id_items = items.clone();
        let render_items = items.clone();
        cx.new(|cx| {
            VirtualList::new(
                "prepend-anchor",
                "Prepend anchor",
                30,
                move |index, _| ElementId::Integer(id_items.borrow()[index]),
                move |index, _, _, _| {
                    let id = render_items.borrow()[index];
                    VirtualListRow::new(
                        div()
                            .debug_selector(move || format!("ITEM/{id}"))
                            .w_full()
                            .h(px(36.)),
                    )
                },
                cx,
            )
        })
    });
    let mut visual = open_list(cx, list.clone(), 320., 220.);
    draw(&mut visual);

    // At the very top (never scrolled): ITEM/1000 sits at LIST.top().
    let area = bounds(&mut visual, "LIST");
    let first_before = bounds(&mut visual, "ITEM/1000");
    assert_near(
        first_before.top(),
        area.top(),
        0.5,
        "list starts at the very top",
    );

    // Prepend 12 older items: ITEM/1000 must stay stationary at LIST.top().
    items.borrow_mut().splice(0..0, 988u64..1_000);
    visual.update(|_, cx| list.update(cx, |list, cx| list.prepend_keeping_position(12, cx)));
    draw(&mut visual);

    let first_after = bounds(&mut visual, "ITEM/1000");
    assert_near(
        first_after.top(),
        first_before.top(),
        0.5,
        "prepend_keeping_position must keep the first visible row in place even at the very top",
    );

    // Scrolling up reveals the newly prepended rows above ITEM/1000.
    wheel(&mut visual, area.center(), 0., 72.);
    assert!(
        visual.debug_bounds("ITEM/999").is_some(),
        "scrolling up after prepend reveals the newly prepended item above the previous top"
    );

    // Also works when scrolled partway into the list.
    let anchor_mid = bounds(&mut visual, "ITEM/999");
    items.borrow_mut().splice(0..0, 980u64..988);
    visual.update(|_, cx| list.update(cx, |list, cx| list.prepend_keeping_position(8, cx)));
    draw(&mut visual);
    assert_near(
        bounds(&mut visual, "ITEM/999").top(),
        anchor_mid.top(),
        0.5,
        "prepend_keeping_position also preserves position when scrolled down",
    );
}

#[gpui::test]
fn scroll_to_item_shows_unmeasured_far_row_in_one_frame(cx: &mut TestAppContext) {
    const COUNT: usize = 100_000;
    const TALL_INDEX: usize = 75_000;

    let list = cx.update(|cx| {
        yard_ui::init(cx);
        cx.new(|cx| {
            VirtualList::new(
                "jump-list",
                "Jump list",
                COUNT,
                |index, _| ElementId::Integer(index as u64),
                |index, _, _, _| {
                    let h = if index == TALL_INDEX {
                        280.
                    } else {
                        mixed_height(index)
                    };
                    VirtualListRow::new(
                        div()
                            .debug_selector(move || format!("ROW/{index}"))
                            .w_full()
                            .h(px(h)),
                    )
                },
                cx,
            )
        })
    });
    let mut visual = open_list(cx, list.clone(), 360., 240.);
    draw_once(&mut visual);
    let area = bounds(&mut visual, "LIST");
    assert!(
        visual.debug_bounds("ROW/50000").is_none(),
        "far row starts off-screen and unmeasured"
    );

    // Jump to unmeasured row 50,000: visible in ONE frame.
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(50_000, cx)));
    draw_once(&mut visual);
    let far = bounds(&mut visual, "ROW/50000");
    assert!(
        far.top() >= area.top() - px(0.5) && far.bottom() <= area.bottom() + px(0.5),
        "unmeasured row 50,000 must be visible in one frame: {far:?} vs {area:?}"
    );

    // Jump to an unmeasured row taller than the viewport (280px in 240px): its top is shown in ONE frame.
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(TALL_INDEX, cx)));
    draw_once(&mut visual);
    let tall = bounds(&mut visual, "ROW/75000");
    assert!(
        tall.top() >= area.top() - px(0.5) && tall.top() < area.bottom(),
        "tall unmeasured row must show its top in one frame: {tall:?} vs {area:?}"
    );

    // Jump backward to an unmeasured earlier row (12,345) in ONE frame.
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(12_345, cx)));
    draw_once(&mut visual);
    let earlier = bounds(&mut visual, "ROW/12345");
    assert!(
        earlier.top() >= area.top() - px(0.5) && earlier.bottom() <= area.bottom() + px(0.5),
        "earlier unmeasured row 12,345 must be visible in one frame: {earlier:?} vs {area:?}"
    );
}

#[gpui::test]
fn wheel_inside_card_scroll_does_not_scroll_card_until_list_edges(cx: &mut TestAppContext) {
    struct NestedListCard {
        list: gpui::Entity<VirtualList>,
    }

    impl gpui::Render for NestedListCard {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            v_flex()
                .w_full()
                .items_start()
                .child(div().h(px(100.)))
                .child(
                    div()
                        .debug_selector(|| "INNER_LIST".into())
                        .w(px(220.))
                        .h(px(120.))
                        .child(self.list.clone()),
                )
                .child(div().h(px(700.)))
        }
    }

    let card = cx.update(|cx| {
        yard_ui::init(cx);
        let list = cx.new(|cx| {
            VirtualList::new(
                "nested-vlist",
                "Nested list",
                20,
                |index, _| ElementId::Integer(index as u64),
                |index, _, _, _| {
                    VirtualListRow::new(
                        div()
                            .debug_selector(move || format!("ROW/{index}"))
                            .w_full()
                            .h(px(30.)),
                    )
                },
                cx,
            )
        });
        cx.new(|_| NestedListCard { list })
    });
    let window = cx.open_window(size(px(400.), px(400.)), |_, _| CardScroll::new(card));
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    draw(&mut visual);

    let initial = bounds(&mut visual, "INNER_LIST");
    let row0_before = bounds(&mut visual, "ROW/0");

    // 1. Downward wheel consumed by the list does NOT scroll CardScroll.
    wheel(&mut visual, initial.center(), 0., -60.);
    let after_step = bounds(&mut visual, "INNER_LIST");
    assert_near(
        after_step.origin.y,
        initial.origin.y,
        0.5,
        "CardScroll must stay put while VirtualList consumes downward wheel",
    );
    assert!(
        visual
            .debug_bounds("ROW/0")
            .is_none_or(|r| r.top() < row0_before.top() - px(10.)),
        "VirtualList itself scrolled down"
    );

    // 2. Reaching the list's bottom edge is still consumed by the list (CardScroll stays put).
    let mut reached = false;
    for _ in 0..20 {
        wheel(&mut visual, after_step.center(), 0., -10_000.);
        let current = bounds(&mut visual, "INNER_LIST");
        assert_near(
            current.origin.y,
            initial.origin.y,
            0.5,
            "wheel step moving toward or reaching the list's bottom edge must not also scroll CardScroll",
        );
        if let Some(last_row) = visual.debug_bounds("ROW/19")
            && (f32::from(last_row.bottom()) - f32::from(current.bottom())).abs() <= 1.0
        {
            reached = true;
            break;
        }
    }
    assert!(
        reached,
        "repeating downward wheel must reach the list's bottom edge within 20 events"
    );
    let at_bottom = bounds(&mut visual, "INNER_LIST");
    let last_row = bounds(&mut visual, "ROW/19");
    assert_near(
        last_row.bottom(),
        at_bottom.bottom(),
        1.0,
        "list reached its bottom edge",
    );

    // 3. Already at the bottom edge: next downward wheel chains to CardScroll.
    wheel(&mut visual, at_bottom.center(), 0., -80.);
    let scrolled_card = bounds(&mut visual, "INNER_LIST");
    assert!(
        scrolled_card.origin.y < initial.origin.y - px(10.),
        "at VirtualList's bottom edge, downward wheel must scroll CardScroll: {initial:?} -> {scrolled_card:?}"
    );

    // 4. Upward wheel is consumed by the list first (CardScroll stays put).
    wheel(&mut visual, scrolled_card.center(), 0., 60.);
    let after_up = bounds(&mut visual, "INNER_LIST");
    assert_near(
        after_up.origin.y,
        scrolled_card.origin.y,
        0.5,
        "CardScroll must stay put while VirtualList scrolls back up",
    );

    // 5. Reaching the list's top edge is consumed by the list.
    wheel(&mut visual, after_up.center(), 0., 10_000.);
    let at_top = bounds(&mut visual, "INNER_LIST");
    assert_near(
        at_top.origin.y,
        scrolled_card.origin.y,
        0.5,
        "wheel step reaching the list's top edge must not also scroll CardScroll",
    );
    let first_row = bounds(&mut visual, "ROW/0");
    assert_near(
        first_row.top(),
        at_top.top(),
        1.0,
        "list reached its top edge",
    );

    // 6. Already at the top edge: next upward wheel chains back to CardScroll.
    wheel(&mut visual, at_top.center(), 0., 80.);
    let restored = bounds(&mut visual, "INNER_LIST");
    assert!(
        restored.origin.y > scrolled_card.origin.y + px(10.),
        "at VirtualList's top edge, upward wheel must scroll CardScroll back up: {scrolled_card:?} -> {restored:?}"
    );
}

#[gpui::test]
fn empty_list_shows_localized_message_in_en_and_vi_and_supports_custom_text(
    cx: &mut TestAppContext,
) {
    static DIR_COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "yard-vlist-i18n-{}-{}",
        std::process::id(),
        DIR_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let settings_path = dir.join("settings.json");
    std::fs::write(&settings_path, "{}\n").unwrap();

    let shaped = Arc::new(Mutex::new(Vec::new()));
    let mut app = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(text_system::TestTextSystem::RecordShaping(shaped.clone())),
    );
    let list = app.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, None);
        yard_ui::init(cx);
        cx.new(|cx| {
            VirtualList::new(
                "empty-i18n",
                "Empty localized",
                0,
                |index, _| ElementId::Integer(index as u64),
                |index, _, _, _| {
                    VirtualListRow::new(
                        div()
                            .w_full()
                            .h(px(28.))
                            .child(Label::new(format!("Row {index}"))),
                    )
                },
                cx,
            )
        })
    });
    let rendered = list.clone();
    let mut visual = open(&mut app, 320., 240., move |_, _| {
        rendered.clone().into_any_element()
    });

    // English default empty message from yard_ui.no_items.
    let expected_en = visual.read(|cx| yard_i18n::t(cx, "yard_ui.no_items"));
    assert_eq!(expected_en.as_ref(), "No items");
    draw(&mut visual);
    assert!(
        shaped
            .lock()
            .unwrap()
            .iter()
            .any(|line| line == expected_en.as_ref()),
        "empty list in English must shape {expected_en:?}: {:?}",
        shaped.lock().unwrap()
    );

    // Switch locale to Vietnamese: empty text updates dynamically.
    let task =
        visual.update(|_, cx| yard_settings::write_value(cx, "language", "locale", json!("vi")));
    let outcome = {
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        visual.update(|_, cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        visual.run_until_parked();
        slot.borrow_mut().take().expect("task did not complete")
    };
    assert_eq!(outcome, WriteOutcome::Written);
    let expected_vi = visual.read(|cx| {
        assert_eq!(yard_i18n::locale(cx).as_str(), "vi");
        yard_i18n::t(cx, "yard_ui.no_items")
    });
    assert_ne!(expected_vi, expected_en);
    shaped.lock().unwrap().clear();
    visual.update(|_, cx| cx.text_system().add_fonts(vec![]).unwrap());
    draw(&mut visual);
    assert!(
        shaped
            .lock()
            .unwrap()
            .iter()
            .any(|line| line == expected_vi.as_ref()),
        "empty list in Vietnamese must shape {expected_vi:?}: {:?}",
        shaped.lock().unwrap()
    );

    // Application replaces the empty text.
    shaped.lock().unwrap().clear();
    visual.update(|_, cx| {
        list.update(cx, |list, cx| list.set_empty_text("No messages yet", cx));
        cx.text_system().add_fonts(vec![]).unwrap();
    });
    draw(&mut visual);
    assert!(
        shaped
            .lock()
            .unwrap()
            .iter()
            .any(|line| line == "No messages yet"),
        "custom empty text must replace the default message: {:?}",
        shaped.lock().unwrap()
    );

    // Pushing a row hides the empty message; resetting back to 0 shows it again.
    shaped.lock().unwrap().clear();
    visual.update(|_, cx| {
        list.update(cx, |list, cx| list.push(1, cx));
        cx.text_system().add_fonts(vec![]).unwrap();
    });
    draw(&mut visual);
    assert!(
        !shaped
            .lock()
            .unwrap()
            .iter()
            .any(|line| line == "No messages yet"),
        "empty text must disappear once the list has rows: {:?}",
        shaped.lock().unwrap()
    );

    shaped.lock().unwrap().clear();
    visual.update(|_, cx| {
        list.update(cx, |list, cx| list.reset(0, cx));
        cx.text_system().add_fonts(vec![]).unwrap();
    });
    draw(&mut visual);
    assert!(
        shaped
            .lock()
            .unwrap()
            .iter()
            .any(|line| line == "No messages yet"),
        "custom empty text must return when reset to 0 rows: {:?}",
        shaped.lock().unwrap()
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[gpui::test]
fn push_with_estimate_does_not_remeasure_existing_rows_and_estimates_inserted_rows(
    cx: &mut TestAppContext,
) {
    // Part 1: On a 100,000-row list with an estimate set, `push(1)` (and an off-screen `splice`)
    // must not walk the whole list or demote already-measured rows back to unmeasured.
    // Observable without timing: on a steady-state frame GPUI only calls `render_item` for visible
    // rows and reuses cached `Measured` sizes for leading/trailing overdraw rows; calling
    // `with_uniform_item_height` across the whole list turns those overdraw rows back into
    // `Unmeasured`, forcing `render_item` to rebuild them on the next frame.
    const COUNT: usize = 100_000;
    const MEASURED_HEIGHT: f32 = 80.;

    {
        let mut app = cx.new_app();
        let built = Rc::new(RefCell::new(Vec::new()));
        let list = app.update(|cx| {
            yard_ui::init(cx);
            let built = built.clone();
            cx.new(|cx| {
                let mut list = VirtualList::new(
                    "est-push-cost",
                    "Estimated push cost",
                    COUNT,
                    |index, _| ElementId::Integer(index as u64),
                    move |index, _, _, _| {
                        built.borrow_mut().push(index);
                        VirtualListRow::new(
                            div()
                                .debug_selector(move || format!("ROW/{index}"))
                                .w_full()
                                .h(px(MEASURED_HEIGHT)),
                        )
                    },
                    cx,
                );
                list.set_estimated_item_height(Some((Space::S40, 1.)), cx);
                list
            })
        });
        let mut visual = open_list(&mut app, list.clone(), 360., 240.);
        built.borrow_mut().clear();
        visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(50_000, cx)));
        draw(&mut visual);
        let jump_built: BTreeSet<usize> = built.borrow().iter().copied().collect();
        assert!(
            jump_built.contains(&49_999) && jump_built.contains(&50_003),
            "jumping to 50,000 should measure leading and trailing overdraw rows: {jump_built:?}"
        );
        let row50000_before = bounds(&mut visual, "ROW/50000");
        assert_near(
            row50000_before.size.height,
            px(MEASURED_HEIGHT),
            0.5,
            "measured row height before push",
        );

        // Clean steady-state frame: only visible rows are rebuilt; overdraw rows stay cached.
        built.borrow_mut().clear();
        draw_once(&mut visual);
        let steady_built: BTreeSet<usize> = built.borrow().iter().copied().collect();
        assert!(
            steady_built.contains(&50_000),
            "steady frame builds visible row 50,000: {steady_built:?}"
        );
        assert!(
            !steady_built.contains(&49_999) && !steady_built.contains(&50_003),
            "steady frame reuses cached measurements for overdraw rows: {steady_built:?}"
        );

        // `push(1)` far off-screen at index 100,000 must not demote already-measured rows.
        built.borrow_mut().clear();
        visual.update(|_, cx| list.update(cx, |list, cx| list.push(1, cx)));
        draw_once(&mut visual);
        let after_push: BTreeSet<usize> = built.borrow().iter().copied().collect();
        assert_eq!(
            after_push, steady_built,
            "push(1) on a 100,000-row estimated list must not re-apply the estimate across already-measured rows (overdraw rows were rebuilt)"
        );
        assert_near(
            bounds(&mut visual, "ROW/50000").size.height,
            px(MEASURED_HEIGHT),
            0.5,
            "measured row height must stay unchanged after push(1)",
        );

        // Off-screen `splice` near the end must likewise leave already-measured rows intact.
        built.borrow_mut().clear();
        visual.update(|_, cx| {
            list.update(cx, |list, cx| list.splice(99_990..99_991, 2, cx).unwrap());
        });
        draw_once(&mut visual);
        let after_splice: BTreeSet<usize> = built.borrow().iter().copied().collect();
        assert_eq!(
            after_splice, steady_built,
            "off-screen splice on a 100,000-row estimated list must not demote already-measured rows"
        );
    }

    // Part 2: Newly pushed rows still receive the estimate without being built, so the scrollbar
    // thumb scales proportionally as off-screen rows are appended.
    {
        let mut app = cx.new_app();
        let built = Rc::new(RefCell::new(Vec::new()));
        let list = app.update(|cx| {
            yard_ui::init(cx);
            cx.set_reduce_motion(true);
            let built = built.clone();
            cx.new(|cx| {
                let mut list = VirtualList::new(
                    "est-push-thumb",
                    "Estimated push thumb",
                    30,
                    |index, _| ElementId::Integer(index as u64),
                    move |index, _, window, cx| {
                        built.borrow_mut().push(index);
                        VirtualListRow::new(div().w_full().h(Space::S40.px(window, cx)))
                    },
                    cx,
                );
                list.set_estimated_item_height(Some((Space::S40, 1.)), cx);
                list
            })
        });
        let mut visual = open_list(&mut app, list.clone(), 320., 400.);
        draw(&mut visual);
        let area = bounds(&mut visual, "LIST");
        let thumb_30 = thumbs_at_right_edge(area, &painted_bounds(&mut visual))
            .first()
            .copied()
            .expect("vertical scrollbar thumb for 30 rows")
            .size
            .height;

        built.borrow_mut().clear();
        visual.update(|_, cx| list.update(cx, |list, cx| list.push(30, cx)));
        draw(&mut visual);
        assert!(
            built.borrow().iter().all(|&ix| ix < 30),
            "pushed off-screen rows must not be built just to size the scrollbar: {:?}",
            built.borrow()
        );
        let thumb_60 = thumbs_at_right_edge(area, &painted_bounds(&mut visual))
            .first()
            .copied()
            .expect("vertical scrollbar thumb after pushing 30 rows")
            .size
            .height;
        let ratio = f32::from(thumb_30) / f32::from(thumb_60);
        assert!(
            (1.6..=2.4).contains(&ratio),
            "pushed rows must receive the estimate so thumb shrinks proportionally: 30-row={thumb_30:?}, 60-row={thumb_60:?}, ratio={ratio:.2}"
        );
    }
}

#[gpui::test]
fn empty_row_builder_bounds_built_rows_and_enforces_minimum_row_height(cx: &mut TestAppContext) {
    const COUNT: usize = 100_000;
    const MAX_BUILT_PER_FRAME: usize = 80;

    let built = Rc::new(RefCell::new(Vec::new()));
    let list = cx.update(|cx| {
        yard_ui::init(cx);
        let built = built.clone();
        cx.new(|cx| {
            VirtualList::new(
                "empty-rows-list",
                "Empty rows list",
                COUNT,
                |index, _| ElementId::Integer(index as u64),
                move |index, _, _, _| {
                    built.borrow_mut().push(index);
                    VirtualListRow::new(div().debug_selector(move || format!("ROW/{index}")))
                },
                cx,
            )
        })
    });

    let mut visual = open_list(cx, list, 360., 240.);
    assert!(
        !built.borrow().is_empty() && built.borrow().len() <= MAX_BUILT_PER_FRAME,
        "opening frame with empty-element rows must stay bounded (built {} > {MAX_BUILT_PER_FRAME})",
        built.borrow().len()
    );

    built.borrow_mut().clear();
    draw(&mut visual);
    assert!(
        built.borrow().contains(&0) && built.borrow().len() <= MAX_BUILT_PER_FRAME,
        "steady frame with empty-element rows must stay bounded (built {} > {MAX_BUILT_PER_FRAME})",
        built.borrow().len()
    );

    let min_step = visual.update(|window, cx| Space::S2.px(window, cx));
    let row0 = bounds(&mut visual, "ROW/0");
    let row1 = bounds(&mut visual, "ROW/1");
    let row2 = bounds(&mut visual, "ROW/2");
    assert!(
        row1.top() - row0.top() >= min_step - px(0.5),
        "row 0 must be at least one spacing step ({min_step:?}) tall: row0={row0:?}, row1={row1:?}"
    );
    assert!(
        row2.top() - row1.top() >= min_step - px(0.5),
        "row 1 must be at least one spacing step ({min_step:?}) tall: row1={row1:?}, row2={row2:?}"
    );
}

#[gpui::test]
fn wheeling_down_from_middle_of_unestimated_list_does_not_skip_unmeasured_rows(
    cx: &mut TestAppContext,
) {
    type RecordedBounds = Rc<RefCell<Vec<(usize, Bounds<Pixels>)>>>;

    struct BoundsProbe {
        index: usize,
        recorded: RecordedBounds,
        child: AnyElement,
    }

    impl Element for BoundsProbe {
        type RequestLayoutState = ();
        type PrepaintState = ();

        fn id(&self) -> Option<ElementId> {
            None
        }

        fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
            None
        }

        fn request_layout(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            window: &mut Window,
            cx: &mut App,
        ) -> (LayoutId, ()) {
            (self.child.request_layout(window, cx), ())
        }

        fn prepaint(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            bounds: Bounds<Pixels>,
            _: &mut (),
            window: &mut Window,
            cx: &mut App,
        ) {
            self.recorded.borrow_mut().push((self.index, bounds));
            self.child.prepaint(window, cx);
        }

        fn paint(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            _: Bounds<Pixels>,
            _: &mut (),
            _: &mut (),
            window: &mut Window,
            cx: &mut App,
        ) {
            self.child.paint(window, cx);
        }
    }

    const COUNT: usize = 100_000;
    const ROW_HEIGHT: f32 = 48.;
    const VIEWPORT_HEIGHT: f32 = 240.;
    const WHEEL_DOWN: f32 = 480.;

    let prepainted = Rc::new(RefCell::new(Vec::new()));
    let list = cx.update(|cx| {
        yard_ui::init(cx);
        let prepainted = prepainted.clone();
        cx.new(|cx| {
            VirtualList::new(
                "no-skip-unmeasured",
                "No skip unmeasured",
                COUNT,
                |index, _| ElementId::Integer(index as u64),
                move |index, _, _, _| {
                    VirtualListRow::new(BoundsProbe {
                        index,
                        recorded: prepainted.clone(),
                        child: div()
                            .debug_selector(move || format!("ROW/{index}"))
                            .w_full()
                            .h(px(ROW_HEIGHT))
                            .into_any_element(),
                    })
                },
                cx,
            )
        })
    });

    let mut visual = open_list(cx, list.clone(), 360., VIEWPORT_HEIGHT);
    draw(&mut visual);
    let area = bounds(&mut visual, "LIST");

    // Visit the bottom first so the tail rows are measured while the middle stays unmeasured.
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_end(cx)));
    draw(&mut visual);
    assert!(
        visual.debug_bounds("ROW/99999").is_some(),
        "bottom rows must be measured before jumping to the middle"
    );

    // Jump to the middle (50,000), leaving rows between the middle and the bottom unmeasured.
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(50_000, cx)));
    draw(&mut visual);
    assert_near(
        bounds(&mut visual, "ROW/50000").top(),
        area.top(),
        0.5,
        "row 50,000 starts at viewport top",
    );
    assert!(visual.debug_bounds("ROW/99999").is_none());

    // Wheel down by more than the visible height (and past the measured trailing overdraw).
    let min_step = visual.update(|window, cx| Space::S2.px(window, cx));
    prepainted.borrow_mut().clear();
    wheel(&mut visual, area.center(), 0., -WHEEL_DOWN);

    let visible: BTreeSet<usize> = prepainted
        .borrow()
        .iter()
        .filter_map(|&(index, row)| {
            (row.bottom() > area.top() + px(0.5) && row.top() < area.bottom() - px(0.5))
                .then_some(index)
        })
        .collect();
    let first_visible = *visible
        .iter()
        .next()
        .expect("at least one row must be visible after wheeling down");

    let min_expected = 50_000 + (WHEEL_DOWN / ROW_HEIGHT) as usize - 1;
    let max_expected = 50_000 + (WHEEL_DOWN / f32::from(min_step)).ceil() as usize;
    assert!(
        visual.debug_bounds("ROW/99999").is_none() && first_visible < 90_000,
        "wheeling down from 50,000 must not skip unmeasured rows into the bottom region: first_visible={first_visible}, visible={visible:?}"
    );
    assert!(
        (min_expected..=max_expected).contains(&first_visible),
        "wheeling down {WHEEL_DOWN}px from row 50,000 must advance about that distance counting unmeasured rows at least as {min_step:?}: expected {min_expected}..={max_expected}, got first_visible={first_visible} (visible={visible:?})"
    );
    assert!(
        visual.debug_bounds("ROW/50000").is_none(),
        "row 50,000 must have scrolled above the viewport"
    );
}

#[gpui::test]
fn landing_inside_unmeasured_row_with_large_estimate_shows_row_from_top_and_stays_bounded(
    cx: &mut TestAppContext,
) {
    const COUNT: usize = 10_000;
    const ROW_HEIGHT: f32 = 8.;
    const VIEWPORT_HEIGHT: f32 = 160.;
    const ESTIMATE: (Space, f32) = (Space::S48, 10.);
    const MAX_BUILT_PER_FRAME: usize = 80;

    let built = Rc::new(RefCell::new(Vec::new()));
    let prepainted = Rc::new(RefCell::new(Vec::new()));
    let list = cx.update(|cx| {
        yard_ui::init(cx);
        let built = built.clone();
        let prepainted = prepainted.clone();
        cx.new(|cx| {
            let mut list = VirtualList::new(
                "large-estimate-short-rows",
                "Large estimate short rows",
                COUNT,
                |index, _| ElementId::Integer(index as u64),
                move |index, _, _, _| {
                    built.borrow_mut().push(index);
                    VirtualListRow::new(BoundsProbe::new(
                        index,
                        prepainted.clone(),
                        div()
                            .debug_selector(move || format!("ROW/{index}"))
                            .w_full()
                            .h(px(ROW_HEIGHT)),
                    ))
                },
                cx,
            );
            list.set_estimated_item_height(Some(ESTIMATE), cx);
            list
        })
    });

    let mut visual = open_list(cx, list.clone(), 360., VIEWPORT_HEIGHT);
    draw(&mut visual);
    let area = bounds(&mut visual, "LIST");
    assert_near(
        bounds(&mut visual, "ROW/0").size.height,
        px(ROW_HEIGHT),
        0.5,
        "real row height matches short row height",
    );

    let estimate_px = f32::from(visual.update(|window, cx| ESTIMATE.0.px(window, cx) * ESTIMATE.1));
    assert!(
        estimate_px >= 400.,
        "expected a large estimate (~480px from scale), got {estimate_px}"
    );

    let measured: BTreeSet<usize> = built.borrow().iter().copied().collect();
    let measured_count = *measured
        .iter()
        .next_back()
        .expect("opening frame must measure top rows")
        + 1;
    assert_eq!(
        measured.len(),
        measured_count,
        "opening frame should measure a contiguous prefix 0..{measured_count}: {measured:?}"
    );

    // 1. Wheel down to land deep inside an unmeasured row (85% through its 480px estimate,
    //    well past its 10px real height): the landed row must be shown from its top and the
    //    rows built in that frame must stay within the usual bound.
    let target_ix = measured_count + 5;
    let target_row_top = measured_count as f32 * ROW_HEIGHT + 5. * estimate_px;
    let wheel_down = target_row_top + estimate_px * 0.85;

    built.borrow_mut().clear();
    prepainted.borrow_mut().clear();
    wheel(&mut visual, area.center(), 0., -wheel_down);

    let built_on_wheel = built.borrow().clone();
    let landed = prepainted
        .borrow()
        .iter()
        .rev()
        .find_map(|&(index, row)| (index == target_ix).then_some(row))
        .unwrap_or_else(|| {
            panic!(
                "unmeasured row {target_ix} must be prepainted when wheeling into it (built {} rows: {built_on_wheel:?})",
                built_on_wheel.len()
            )
        });
    assert_near(
        landed.top(),
        area.top(),
        0.5,
        "wheeling into an unmeasured row must show that row from its top",
    );
    assert!(
        built_on_wheel.len() <= MAX_BUILT_PER_FRAME,
        "wheeling into an unmeasured row built too many rows ({} > {MAX_BUILT_PER_FRAME})",
        built_on_wheel.len()
    );

    // 2. `scroll_to_item` into an unmeasured row also shows it from its top and stays bounded.
    built.borrow_mut().clear();
    prepainted.borrow_mut().clear();
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(5_000, cx)));
    draw_once(&mut visual);

    let built_on_jump = built.borrow().clone();
    let jumped = bounds(&mut visual, "ROW/5000");
    assert_near(
        jumped.top(),
        area.top(),
        0.5,
        "scroll_to_item into an unmeasured row must show that row from its top",
    );
    assert!(
        built_on_jump.len() <= MAX_BUILT_PER_FRAME,
        "scroll_to_item into an unmeasured row built too many rows ({} > {MAX_BUILT_PER_FRAME})",
        built_on_jump.len()
    );
}

#[gpui::test]
fn scrollbar_drag_over_unmeasured_rows_moves_proportionally_without_skipping(
    cx: &mut TestAppContext,
) {
    const COUNT: usize = 100_000;
    const ROW_HEIGHT: f32 = 24.;
    const VIEWPORT_HEIGHT: f32 = 480.;
    const SMALL_DRAG: f32 = 48.;

    let prepainted = Rc::new(RefCell::new(Vec::new()));
    let list = cx.update(|cx| {
        yard_ui::init(cx);
        cx.set_reduce_motion(true);
        let prepainted = prepainted.clone();
        cx.new(|cx| {
            VirtualList::new(
                "scrollbar-unmeasured",
                "Scrollbar unmeasured",
                COUNT,
                |index, _| ElementId::Integer(index as u64),
                move |index, _, _, _| {
                    VirtualListRow::new(BoundsProbe::new(
                        index,
                        prepainted.clone(),
                        div()
                            .debug_selector(move || format!("ROW/{index}"))
                            .w_full()
                            .h(px(ROW_HEIGHT)),
                    ))
                },
                cx,
            )
        })
    });

    let mut visual = open_list(cx, list.clone(), 360., VIEWPORT_HEIGHT);
    draw(&mut visual);
    let area = bounds(&mut visual, "LIST");
    assert!(
        visual.debug_bounds("ROW/0").is_some(),
        "top rows must be measured"
    );

    // Visit the bottom so tail rows are measured too.
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_end(cx)));
    draw(&mut visual);
    assert!(
        visual.debug_bounds("ROW/99999").is_some(),
        "bottom rows must be measured"
    );

    // Visit the middle (50,000), leaving large unmeasured regions above and below.
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(50_000, cx)));
    draw(&mut visual);
    assert_near(
        bounds(&mut visual, "ROW/50000").top(),
        area.top(),
        0.5,
        "row 50,000 starts at viewport top",
    );

    let first_visible_row = |visual: &mut gpui::VisualTestContext,
                             prepainted: &RecordedBounds|
     -> (usize, BTreeSet<usize>) {
        prepainted.borrow_mut().clear();
        draw_once(visual);
        let visible: BTreeSet<usize> = prepainted
            .borrow()
            .iter()
            .filter_map(|&(index, row)| {
                (row.bottom() > area.top() + px(0.5) && row.top() < area.bottom() - px(0.5))
                    .then_some(index)
            })
            .collect();
        let first = *visible
            .iter()
            .next()
            .expect("at least one row must be visible after dragging the scrollbar");
        (first, visible)
    };

    // Drag the vertical scrollbar thumb UP by a small amount (~10% of the viewport).
    let painted = painted_bounds(&mut visual);
    let thumb = thumbs_at_right_edge(area, &painted)
        .first()
        .copied()
        .unwrap_or_else(|| panic!("expected vertical scrollbar thumb at right edge: {painted:?}"));
    let grab = thumb.center();
    drag_thumb(&mut visual, grab, point(grab.x, grab.y - px(SMALL_DRAG)));

    let (first_after_up, visible_up) = first_visible_row(&mut visual, &prepainted);
    assert!(
        visual.debug_bounds("ROW/0").is_none() && (25_000..=48_000).contains(&first_after_up),
        "dragging the thumb up {SMALL_DRAG}px (~10% of track) from row 50,000 must move up by a proportionally small number of rows without crossing the unmeasured region at once: first_visible={first_after_up}, visible={visible_up:?}"
    );

    // Return to the middle and drag the thumb DOWN by the same small amount.
    visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(50_000, cx)));
    draw(&mut visual);
    let painted_mid = painted_bounds(&mut visual);
    let thumb_mid = thumbs_at_right_edge(area, &painted_mid)
        .first()
        .copied()
        .unwrap_or_else(|| {
            panic!("expected vertical scrollbar thumb after returning to middle: {painted_mid:?}")
        });
    let grab_mid = thumb_mid.center();
    drag_thumb(
        &mut visual,
        grab_mid,
        point(grab_mid.x, grab_mid.y + px(SMALL_DRAG)),
    );

    let (first_after_down, visible_down) = first_visible_row(&mut visual, &prepainted);
    assert!(
        visual.debug_bounds("ROW/99999").is_none() && (52_000..=75_000).contains(&first_after_down),
        "dragging the thumb down {SMALL_DRAG}px (~10% of track) from row 50,000 must move down by a proportionally small number of rows without crossing the unmeasured region at once: first_visible={first_after_down}, visible={visible_down:?}"
    );
}
