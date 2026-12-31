#[path = "support/data_table.rs"]
mod table_support;
#[path = "support/tree_view_part_b.rs"]
mod tree_support;

use gpui::{
    AppContext, Bounds, ElementId, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyBinding, Modifiers, MouseButton, ParentElement, Pixels, Styled, Subscription,
    TestAppContext, VisualTestContext, div, point, px,
};
use std::{cell::RefCell, collections::HashSet, rc::Rc, time::Duration};
use table_support::{Row, Status, create as create_table, open as open_window, rows as table_rows};
use tree_support::{
    Event as TreeEvent, TestNode, TreeEntity, active as tree_active, advance, branch, draw,
    fixture as tree_fixture,
    input::{click_point, draw_once, focus_list, is_list_focused},
    lazy, leaf, press_key, scripted_loader, show as show_tree, viewport as tree_view,
    visual_support::{self as list_base, assert_near, open_list, wheel},
};
use yard_ui::{
    Column, DataTable, Label, Reveal, SelectionMode, Space, TableColumn, TreeSelectionMode,
    VirtualList, VirtualListEvent, VirtualListRow, v_flex,
};

gpui::actions!(reveal_test, [NextStop, PreviousStop]);

type Heights = Rc<RefCell<Vec<f32>>>;
type ListEvents = Rc<RefCell<Vec<VirtualListEvent>>>;
type Table = DataTable<Row, u64>;

struct ListFixture {
    list: Entity<VirtualList>,
    heights: Heights,
    events: ListEvents,
    _subscription: Subscription,
}

fn make_list(cx: &mut TestAppContext, initial_heights: Vec<f32>) -> ListFixture {
    let heights = Rc::new(RefCell::new(initial_heights));
    let events = Rc::new(RefCell::new(Vec::new()));
    let count = heights.borrow().len();
    let (list, subscription) = cx.update(|cx| {
        yard_ui::init(cx);
        let render_heights = heights.clone();
        let list = cx.new(|cx| {
            VirtualList::new(
                "reveal-list",
                "Reveal list",
                count,
                |index, _| ElementId::Integer(index as u64),
                move |index, _, _, _| {
                    let h = render_heights.borrow()[index];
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
        _subscription: subscription,
    }
}

fn static_selector(selector: &str) -> &'static str {
    thread_local! {
        static SELECTORS: RefCell<HashSet<&'static str>> = RefCell::new(HashSet::new());
    }
    SELECTORS.with(|cache| {
        if let Some(&existing) = cache.borrow().get(selector) {
            return existing;
        }
        let leaked: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        cache.borrow_mut().insert(leaked);
        leaked
    })
}

fn debug_rect(visual: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    let key = static_selector(selector);
    visual
        .debug_bounds(key)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector:?}"))
}

fn assert_rect_inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>, context: &str) {
    assert!(
        inner.top() >= outer.top() - px(1.) && inner.bottom() <= outer.bottom() + px(1.),
        "{context}: vertical bounds {inner:?} outside {outer:?}"
    );
    assert!(
        inner.left() >= outer.left() - px(1.) && inner.right() <= outer.right() + px(1.),
        "{context}: horizontal bounds {inner:?} outside {outer:?}"
    );
}

fn first_visible_row(
    visual: &mut VisualTestContext,
    viewport: Bounds<Pixels>,
    count: usize,
    prefix: &str,
) -> (usize, Bounds<Pixels>) {
    (0..count)
        .find_map(|index| {
            let selector = format!("{prefix}/{index}");
            let rect = visual.debug_bounds(static_selector(&selector))?;
            (rect.bottom() > viewport.top() + px(0.5) && rect.top() < viewport.bottom() - px(0.5))
                .then_some((index, rect))
        })
        .unwrap_or_else(|| panic!("no visible row with prefix {prefix:?} in {viewport:?}"))
}

fn wide_columns() -> Vec<TableColumn<Row>> {
    let mut columns = table_support::columns();
    for index in 0..8 {
        let id = format!("extra_{index}");
        let title = format!("Extra {index}");
        columns.push(
            Column::new(id, title, |row: &Row| &row.count)
                .formatter(|count| count.to_string().into())
                .comparator(u32::cmp)
                .width(Space::S48, 5., 2.)
                .erase(),
        );
    }
    columns
}

fn table_first_visible(
    visual: &mut VisualTestContext,
    table: &Entity<Table>,
    body: Bounds<Pixels>,
) -> (u64, Bounds<Pixels>) {
    let count = visual.read(|cx| table.read(cx).rows().len());
    let (index, rect) = first_visible_row(visual, body, count, "table/row");
    let id = visual.read(|cx| *table.read(cx).row_id_at(index).expect("row id"));
    (id, rect)
}

fn table_visible_cell_center(
    visual: &mut VisualTestContext,
    table: &Entity<Table>,
    row_index: usize,
    body: Bounds<Pixels>,
) -> gpui::Point<Pixels> {
    let column_ids = visual.read(|cx| table.read(cx).column_ids().to_vec());
    column_ids
        .into_iter()
        .find_map(|column_id| {
            let selector = format!("table/cell/{row_index}/{column_id}");
            let cell = visual.debug_bounds(static_selector(&selector))?;
            (cell.left() >= body.left() + px(1.) && cell.right() <= body.right() - px(1.))
                .then(|| cell.center())
        })
        .unwrap_or_else(|| panic!("no fully visible cell in row {row_index} inside {body:?}"))
}

fn tree_first_visible(
    visual: &mut VisualTestContext,
    tree: &TreeEntity,
    viewport: Bounds<Pixels>,
) -> (usize, Bounds<Pixels>) {
    let count = visual.read(|cx| tree.read(cx).visible_count());
    let (index, rect) = first_visible_row(visual, viewport, count, "tree/row");
    let id = visual.read(|cx| *tree.read(cx).visible_id_at(index).expect("node id"));
    (id, rect)
}

fn open_tree_in_host(
    cx: &mut TestAppContext,
    tree: &TreeEntity,
    height: f32,
) -> (VisualTestContext, FocusHandle) {
    let before = cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("tab", NextStop, Some("RevealTreeHost")),
            KeyBinding::new("shift-tab", PreviousStop, Some("RevealTreeHost")),
        ]);
        cx.focus_handle().tab_index(0).tab_stop(true)
    });
    let rendered = tree.clone();
    let first = before.clone();
    let visual = list_base::open(cx, 260., height + 50., move |_, _| {
        v_flex()
            .key_context("RevealTreeHost")
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
            .child(div().id("before").h(px(16.)).track_focus(&first))
            .child(
                div()
                    .tab_index(1)
                    .tab_stop(false)
                    .tab_group()
                    .child(tree_view(&rendered, height)),
            )
            .into_any_element()
    });
    (visual, before)
}

#[gpui::test]
fn virtual_list_set_active_respects_reveal_keep_and_nearest(cx: &mut TestAppContext) {
    let fixture = make_list(cx, vec![30.; 40]);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 180.);
    draw(&mut visual);
    let area = debug_rect(&mut visual, "LIST");
    let initial_top = debug_rect(&mut visual, "ROW/0").top();

    fixture.events.borrow_mut().clear();
    visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.set_active(Some(25), Reveal::Keep, cx));
    });
    draw(&mut visual);
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(25)
    );
    assert!(
        fixture
            .events
            .borrow()
            .iter()
            .any(|event| matches!(event, VirtualListEvent::ActiveChanged { index: Some(25) })),
        "set_active with Reveal::Keep must still emit ActiveChanged"
    );
    assert_near(
        debug_rect(&mut visual, "ROW/0").top(),
        initial_top,
        0.5,
        "set_active with Reveal::Keep must not move the viewport",
    );

    visual.update(|_, cx| {
        fixture.list.update(cx, |list, cx| {
            list.set_active(Some(25), Reveal::Nearest, cx)
        });
    });
    draw(&mut visual);
    assert_near(
        debug_rect(&mut visual, "ROW/25").bottom(),
        area.bottom(),
        1.0,
        "set_active with Reveal::Nearest from above must bottom-align the row",
    );
}

#[gpui::test]
fn virtual_list_minimal_reveal_covers_keys_click_tall_far_and_scroll_to_item(
    cx: &mut TestAppContext,
) {
    // 1. 30 px rows in a 180 px view (rows 0..=5 fit exactly).
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![30.; 30]);
        let mut visual = open_list(&mut app, fixture.list.clone(), 320., 180.);
        draw(&mut visual);
        focus_list(&mut visual, &fixture.list);
        let area = debug_rect(&mut visual, "LIST");

        // Down from the last fully visible row (5) grows the scroll offset by 30 px only.
        visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.set_active(Some(5), Reveal::Nearest, cx));
        });
        draw(&mut visual);
        press_key(&mut visual, "down");
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(6)
        );
        assert_near(
            debug_rect(&mut visual, "ROW/6").bottom(),
            area.bottom(),
            1.0,
            "down past last visible row must bottom-align row 6",
        );
        assert_near(
            debug_rect(&mut visual, "ROW/1").top(),
            area.top(),
            1.0,
            "down past last visible row must scroll by 30 px only, not a page",
        );

        // Up from the first visible row when scrolled shows the row above at the top.
        visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.scroll_to_item(3, cx));
            fixture
                .list
                .update(cx, |list, cx| list.set_active(Some(3), Reveal::Nearest, cx));
        });
        draw(&mut visual);
        assert_near(
            debug_rect(&mut visual, "ROW/3").top(),
            area.top(),
            1.0,
            "scroll_to_item must put row 3 at the top",
        );
        press_key(&mut visual, "up");
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(2)
        );
        assert_near(
            debug_rect(&mut visual, "ROW/2").top(),
            area.top(),
            1.0,
            "up from first visible row must show row 2 at the top",
        );

        // Click on a row partly visible at the bottom reveals only its missing part;
        // a second click at the same pointer position activates the same row.
        visual.update(|_, cx| {
            fixture
                .list
                .update(cx, |list, cx| list.scroll_to_item(0, cx));
        });
        draw(&mut visual);
        wheel(&mut visual, area.center(), 0., -10.);
        let partial_row6 = debug_rect(&mut visual, "ROW/6");
        assert!(
            partial_row6.top() < area.bottom() && partial_row6.bottom() > area.bottom(),
            "row 6 must be partly visible at the bottom before clicking: {partial_row6:?} vs {area:?}"
        );
        let pointer = point(area.center().x, area.bottom() - px(5.));
        click_point(&mut visual, pointer);
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(6)
        );
        assert_near(
            debug_rect(&mut visual, "ROW/6").bottom(),
            area.bottom(),
            1.0,
            "clicking partly visible bottom row must reveal only its missing part",
        );
        assert_near(
            debug_rect(&mut visual, "ROW/1").top(),
            area.top(),
            1.0,
            "clicking partly visible row 6 must leave row 1 at the top",
        );
        fixture.events.borrow_mut().clear();
        click_point(&mut visual, pointer);
        assert!(
            fixture
                .events
                .borrow()
                .iter()
                .any(|event| matches!(event, VirtualListEvent::Activated { index: 6 })),
            "second click at the same pointer position must activate row 6 again: {:?}",
            fixture.events.borrow()
        );
    }

    // 2. A row taller than the view is top-aligned.
    {
        let mut app = cx.new_app();
        let mut heights = vec![30.; 20];
        heights[10] = 420.;
        let fixture = make_list(&mut app, heights);
        let mut visual = open_list(&mut app, fixture.list.clone(), 320., 180.);
        draw(&mut visual);
        let area = debug_rect(&mut visual, "LIST");
        visual.update(|_, cx| {
            fixture.list.update(cx, |list, cx| {
                list.set_active(Some(10), Reveal::Nearest, cx)
            });
        });
        draw_once(&mut visual);
        assert_near(
            debug_rect(&mut visual, "ROW/10").top(),
            area.top(),
            1.5,
            "row taller than the view must be top-aligned",
        );
    }

    // 3. A far unmeasured row (5,000 of 10,000, all 30 px) revealed with Reveal::Nearest
    // from the top ends with its bottom at the view's bottom.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![30.; 10_000]);
        let mut visual = open_list(&mut app, fixture.list.clone(), 320., 180.);
        draw(&mut visual);
        let area = debug_rect(&mut visual, "LIST");
        visual.update(|_, cx| {
            fixture.list.update(cx, |list, cx| {
                list.set_active(Some(5_000), Reveal::Nearest, cx)
            });
        });
        draw_once(&mut visual);
        assert_near(
            debug_rect(&mut visual, "ROW/5000").bottom(),
            area.bottom(),
            1.5,
            "far unmeasured row 5,000 must end with its bottom at the view's bottom",
        );
        assert_near(
            debug_rect(&mut visual, "ROW/4995").top(),
            area.top(),
            1.5,
            "with uniform 30 px rows in a 180 px view, row 4,995 must sit at the top",
        );
    }
}

#[gpui::test]
fn virtual_list_splice_and_reset_keep_view_when_scrolled_away(cx: &mut TestAppContext) {
    let fixture = make_list(cx, vec![30.; 30]);
    let mut visual = open_list(cx, fixture.list.clone(), 320., 180.);
    draw(&mut visual);
    focus_list(&mut visual, &fixture.list);
    let area = debug_rect(&mut visual, "LIST");

    // Scroll to row 10 while active row is 25 (off screen below).
    visual.update(|_, cx| {
        fixture.list.update(cx, |list, cx| {
            list.set_active(Some(25), Reveal::Keep, cx);
            list.scroll_to_item(10, cx);
        });
    });
    draw(&mut visual);
    let top_before = debug_rect(&mut visual, "ROW/10").top();
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).visible_range().start),
        10
    );

    // Splice removing active row 25 keeps row 10 at the top and keeps focus.
    fixture.heights.borrow_mut().remove(25);
    visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.splice(25..26, 0, cx).unwrap());
    });
    draw(&mut visual);
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(25),
        "nearest remaining row becomes active"
    );
    assert!(is_list_focused(&mut visual, &fixture.list));
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).visible_range().start),
        10,
        "splice removing off-screen active row must leave the same first visible row"
    );
    assert_near(
        debug_rect(&mut visual, "ROW/10").top(),
        top_before,
        1.0,
        "first visible row must stay at the top after splice",
    );

    // Reset with the same count keeps the same first visible row and focus.
    let count = fixture.heights.borrow().len();
    visual.update(|_, cx| {
        fixture.list.update(cx, |list, cx| list.reset(count, cx));
    });
    draw(&mut visual);
    assert!(is_list_focused(&mut visual, &fixture.list));
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).visible_range().start),
        10,
        "reset with the same count must leave the same first visible row"
    );
    assert_near(
        debug_rect(&mut visual, "ROW/10").top(),
        area.top(),
        1.0,
        "first visible row must stay at the top after reset",
    );

    // Splice removing an active row above the viewport keeps the same logical row on screen.
    visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.set_active(Some(2), Reveal::Keep, cx));
    });
    draw(&mut visual);
    fixture.heights.borrow_mut().remove(2);
    visual.update(|_, cx| {
        fixture
            .list
            .update(cx, |list, cx| list.splice(2..3, 0, cx).unwrap());
    });
    draw(&mut visual);
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).active_index()),
        Some(2)
    );
    assert!(is_list_focused(&mut visual, &fixture.list));
    assert_eq!(
        visual.read(|cx| fixture.list.read(cx).visible_range().start),
        9,
        "removing row 2 shifts logical row 10 to index 9 without jumping to row 2"
    );
}

#[gpui::test]
fn data_table_set_rows_anchors_first_visible_row_and_keeps_horizontal_scroll(
    cx: &mut TestAppContext,
) {
    let initial = table_rows(1_000);
    let table = cx.update(|cx| {
        yard_ui::init(cx);
        create_table(
            "table",
            initial.clone(),
            wide_columns(),
            SelectionMode::Single,
            cx,
        )
    });
    let mut visual = open_window(cx, 320., 240., {
        let table = table.clone();
        move |_, _| table.clone().into_any_element()
    });
    draw(&mut visual);
    let body = debug_rect(&mut visual, "table/body");

    // Scroll to the middle and sideways while active row 10,000 is off screen.
    visual.update(|_, cx| table.update(cx, |table, cx| table.scroll_to_row(500, cx)));
    draw(&mut visual);
    wheel(&mut visual, body.center(), -260., 0.);
    let (first_id, first_rect) = table_first_visible(&mut visual, &table, body);
    let header_left = debug_rect(&mut visual, "table/header/name").left();
    assert_ne!(first_id, 10_000, "active row must be off screen");
    assert!(header_left < body.left(), "table must be scrolled sideways");

    // 1. Insert one new row at index 0.
    let mut with_top = Vec::with_capacity(initial.len() + 1);
    with_top.push(Row {
        id: 999_999,
        name: "Inserted top".into(),
        count: 0,
        status: Status::Ready,
    });
    with_top.extend(initial.clone());
    visual.update(|_, cx| table.update(cx, |table, cx| table.set_rows(with_top, cx).unwrap()));
    draw(&mut visual);
    let (after_insert_id, after_insert_rect) = table_first_visible(&mut visual, &table, body);
    assert_eq!(after_insert_id, first_id);
    assert_near(
        after_insert_rect.top(),
        first_rect.top(),
        1.0,
        "insert top keeps vertical anchor",
    );
    assert_near(
        debug_rect(&mut visual, "table/header/name").left(),
        header_left,
        1.0,
        "insert top keeps horizontal scroll",
    );

    // 2. Move active row (10,000) to another index while it is off screen.
    let mut moved_active = initial.clone();
    let active_row = moved_active.remove(0);
    moved_active.insert(10, active_row);
    visual.update(|_, cx| table.update(cx, |table, cx| table.set_rows(moved_active, cx).unwrap()));
    draw(&mut visual);
    let (after_move_id, after_move_rect) = table_first_visible(&mut visual, &table, body);
    assert_eq!(after_move_id, first_id);
    assert_near(
        after_move_rect.top(),
        first_rect.top(),
        1.0,
        "moving active row off screen keeps vertical anchor",
    );
    assert_near(
        debug_rect(&mut visual, "table/header/name").left(),
        header_left,
        1.0,
        "moving active row off screen keeps horizontal scroll",
    );
    assert_eq!(
        visual.read(|cx| table.read(cx).active_cell().unwrap().0),
        Some(10_000)
    );

    // 3. Remove the first visible row: the offset stays (clamped).
    let expected_next_id = first_id + 1;
    let without_first: Vec<Row> = initial
        .iter()
        .filter(|row| row.id != first_id)
        .cloned()
        .collect();
    visual.update(|_, cx| table.update(cx, |table, cx| table.set_rows(without_first, cx).unwrap()));
    draw(&mut visual);
    let (after_remove_id, after_remove_rect) = table_first_visible(&mut visual, &table, body);
    assert_eq!(after_remove_id, expected_next_id);
    assert_near(
        after_remove_rect.top(),
        first_rect.top(),
        1.0,
        "removing first visible row keeps offset",
    );
    assert_near(
        debug_rect(&mut visual, "table/header/name").left(),
        header_left,
        1.0,
        "removing first visible row keeps horizontal scroll",
    );

    // 4. Shrinking below the offset clamps cleanly.
    visual.update(|_, cx| table.update(cx, |table, cx| table.set_rows(table_rows(3), cx).unwrap()));
    draw(&mut visual);
    let (clamped_id, _) = table_first_visible(&mut visual, &table, body);
    assert_eq!(clamped_id, 10_000);
}

#[gpui::test]
fn data_table_cycle_sort_reveals_off_screen_active_row(cx: &mut TestAppContext) {
    let table = cx.update(|cx| {
        yard_ui::init(cx);
        create_table(
            "table",
            table_rows(1_000),
            wide_columns(),
            SelectionMode::Single,
            cx,
        )
    });
    let mut visual = open_window(cx, 320., 240., {
        let table = table.clone();
        move |_, _| table.clone().into_any_element()
    });
    draw(&mut visual);
    let body = debug_rect(&mut visual, "table/body");

    visual.update(|_, cx| table.update(cx, |table, cx| table.scroll_to_row(500, cx)));
    draw(&mut visual);
    assert!(
        visual.debug_bounds("table/row/0").is_none(),
        "active row 0 must start off screen"
    );

    visual.update(|_, cx| table.update(cx, |table, cx| table.cycle_sort(&"count".into(), cx)));
    draw(&mut visual);
    let active_display_index = visual.read(|cx| {
        let table = table.read(cx);
        let active_id = table.active_cell().unwrap().0.expect("active id");
        (0..table.rows().len())
            .find(|&ix| table.row_id_at(ix) == Some(&active_id))
            .expect("active row in display order")
    });
    let rect = debug_rect(&mut visual, &format!("table/row/{active_display_index}"));
    assert!(
        rect.top() >= body.top() - px(1.) && rect.bottom() <= body.bottom() + px(1.),
        "cycle_sort must reveal active row: {rect:?} in {body:?}"
    );
}

#[gpui::test]
fn tree_view_set_active_toggle_lazy_load_and_collapse_behave_per_contract(cx: &mut TestAppContext) {
    // 1. set_active with Reveal::Keep vs Reveal::Nearest, and toggling node 2 while node 80 is active.
    {
        let mut app = cx.new_app();
        let roots: Vec<TestNode> = (0..100)
            .map(|id| {
                if id == 2 {
                    branch(2, (200..210).map(leaf).collect())
                } else {
                    leaf(id)
                }
            })
            .collect();
        let (tree, events, _sub) = tree_fixture(&mut app, roots, TreeSelectionMode::Single, None);
        let mut visual = show_tree(&mut app, &tree, 180.);
        draw(&mut visual);
        let viewport = debug_rect(&mut visual, "TREE_VIEWPORT");
        let start_offset = visual.read(|cx| tree.read(cx).scroll_offset());
        let start_first = tree_first_visible(&mut visual, &tree, viewport);

        events.borrow_mut().clear();
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| tree.set_active(&80, Reveal::Keep, cx));
        });
        draw(&mut visual);
        assert_eq!(tree_active(&visual, &tree), Some(80));
        assert!(
            events
                .borrow()
                .iter()
                .any(|event| matches!(event, TreeEvent::ActiveChanged { id: Some(80) })),
            "TreeView::set_active with Reveal::Keep must emit ActiveChanged"
        );
        assert_eq!(
            visual.read(|cx| tree.read(cx).scroll_offset()),
            start_offset,
            "TreeView::set_active with Reveal::Keep must not scroll"
        );

        // Toggle node 2 open and close while node 80 is active and view is at the top.
        for expected_expanded in [true, false] {
            visual.update(|_, cx| tree.update(cx, |tree, cx| tree.toggle_expanded(&2, cx)));
            draw(&mut visual);
            assert_eq!(
                visual.read(|cx| tree.read(cx).is_expanded(&2)),
                expected_expanded
            );
            assert_eq!(tree_active(&visual, &tree), Some(80));
            assert_eq!(
                visual.read(|cx| tree.read(cx).scroll_offset()),
                start_offset,
                "toggling node 2 must not move the scroll offset"
            );
            let now_first = tree_first_visible(&mut visual, &tree, viewport);
            assert_eq!(now_first.0, start_first.0);
            assert_near(
                now_first.1.top(),
                start_first.1.top(),
                1.0,
                "first visible row stays",
            );
        }

        // Reveal::Nearest scrolls minimally to bring node 80 into view at the bottom.
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| tree.set_active(&80, Reveal::Nearest, cx));
        });
        draw(&mut visual);
        assert_near(
            debug_rect(&mut visual, "tree/row/80").bottom(),
            viewport.bottom(),
            1.0,
            "TreeView::set_active with Reveal::Nearest from top must bottom-align row 80",
        );

        // Collapse branch holding active row while scrolled away: parent becomes active and revealed.
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.expand(&2, cx);
                tree.set_active(&205, Reveal::Keep, cx);
                tree.scroll_to_row(80, cx);
            });
        });
        draw(&mut visual);
        assert!(
            visual
                .debug_bounds("tree/row/2")
                .is_none_or(|r| r.bottom() <= viewport.top()),
            "branch 2 must start off screen above"
        );
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.collapse(&2, cx)));
        draw(&mut visual);
        assert_eq!(tree_active(&visual, &tree), Some(2));
        let parent_rect = debug_rect(&mut visual, "tree/row/2");
        assert!(
            parent_rect.top() >= viewport.top() - px(1.)
                && parent_rect.bottom() <= viewport.bottom() + px(1.),
            "collapsing the branch holding the active row must reveal parent: {parent_rect:?} in {viewport:?}"
        );
    }

    // 2. Lazy branch above the view finishes loading while scrolled away from active row.
    {
        let mut app = cx.new_app();
        let delay = Duration::from_secs(1);
        let loaded_children = (1_000..1_010).map(leaf).collect();
        let (loader, _loads) = scripted_loader([(delay, Ok(loaded_children))]);
        let mut roots = vec![lazy(0)];
        roots.extend((1..100).map(leaf));
        let (tree, _events, _sub) =
            tree_fixture(&mut app, roots, TreeSelectionMode::Single, Some(loader));
        let mut visual = show_tree(&mut app, &tree, 180.);
        draw(&mut visual);
        let viewport = debug_rect(&mut visual, "TREE_VIEWPORT");

        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.set_active(&90, Reveal::Keep, cx);
                tree.expand(&0, cx);
            });
        });
        draw(&mut visual);
        wheel(&mut visual, viewport.center(), 0., -800.);
        let (first_id, first_rect) = tree_first_visible(&mut visual, &tree, viewport);
        assert!(
            first_id > 0 && first_id < 90,
            "scrolled to middle: {first_id}"
        );

        advance(&app, &mut visual, delay);
        let (after_id, after_rect) = tree_first_visible(&mut visual, &tree, viewport);
        assert_eq!(
            after_id, first_id,
            "lazy load above the viewport must keep the same first visible row"
        );
        assert_near(
            after_rect.top(),
            first_rect.top(),
            1.0,
            "first visible row must stay at the same y after lazy load above",
        );
    }
}

#[gpui::test]
fn mouse_focus_does_not_scroll_tree_table_or_list_and_tab_enters_tree_row_0(
    cx: &mut TestAppContext,
) {
    let modifiers = Modifiers::default();

    // 1. TreeView with no active row: mouse down + draw frame + mouse up keeps offset and selects pressed row.
    {
        let mut app = cx.new_app();
        let (tree, _events, _sub) = tree_fixture(
            &mut app,
            (0..80).map(leaf).collect(),
            TreeSelectionMode::Single,
            None,
        );
        let mut visual = show_tree(&mut app, &tree, 180.);
        draw(&mut visual);
        let viewport = debug_rect(&mut visual, "TREE_VIEWPORT");
        assert_eq!(tree_active(&visual, &tree), None);
        wheel(&mut visual, viewport.center(), 0., -480.);
        let before_offset = visual.read(|cx| tree.read(cx).scroll_offset());
        assert!(before_offset.y < px(0.), "tree must be scrolled down");

        let (target_id, target_rect) = tree_first_visible(&mut visual, &tree, viewport);
        let target_pos = target_rect.center();
        visual.simulate_mouse_move(target_pos, None, modifiers);
        visual.simulate_mouse_down(target_pos, MouseButton::Left, modifiers);
        draw_once(&mut visual);
        assert_eq!(
            visual.read(|cx| tree.read(cx).scroll_offset()),
            before_offset,
            "mouse down on scrolled TreeView with no active row must not jump between down and up"
        );
        visual.simulate_mouse_up(target_pos, MouseButton::Left, modifiers);
        draw(&mut visual);
        assert_eq!(
            visual.read(|cx| tree.read(cx).scroll_offset()),
            before_offset,
            "mouse up on scrolled TreeView must keep the scroll offset"
        );
        assert_eq!(tree_active(&visual, &tree), Some(target_id));
        assert!(visual.read(|cx| tree.read(cx).selected_ids().contains(&target_id)));
    }

    // 2. Tab into a TreeView with no active row activates row 0 and reveals it.
    {
        let mut app = cx.new_app();
        let (tree, _events, _sub) = tree_fixture(
            &mut app,
            (0..80).map(leaf).collect(),
            TreeSelectionMode::Single,
            None,
        );
        let (mut visual, before) = open_tree_in_host(&mut app, &tree, 180.);
        draw(&mut visual);
        let viewport = debug_rect(&mut visual, "TREE_VIEWPORT");
        wheel(&mut visual, viewport.center(), 0., -480.);
        assert_eq!(tree_active(&visual, &tree), None);
        visual.update(|window, cx| {
            window.activate_window();
            before.focus(window, cx);
        });
        draw(&mut visual);

        press_key(&mut visual, "tab");
        assert!(visual.update(|window, cx| tree.read(cx).focus_handle(cx).is_focused(window)));
        assert_eq!(tree_active(&visual, &tree), Some(0));
        let row0 = debug_rect(&mut visual, "tree/row/0");
        assert_rect_inside(row0, viewport, "tab into TreeView must reveal row 0");
    }

    // 3. DataTable mouse focus keeps vertical and horizontal offset and selects pressed row.
    {
        let mut app = cx.new_app();
        let table = app.update(|cx| {
            yard_ui::init(cx);
            create_table(
                "table",
                table_rows(100),
                wide_columns(),
                SelectionMode::Single,
                cx,
            )
        });
        let mut visual = open_window(&mut app, 320., 240., {
            let table = table.clone();
            move |_, _| table.clone().into_any_element()
        });
        draw(&mut visual);
        let body = debug_rect(&mut visual, "table/body");
        wheel(&mut visual, body.center(), 0., -480.);
        wheel(&mut visual, body.center(), -160., 0.);
        let (first_id, first_rect) = table_first_visible(&mut visual, &table, body);
        let header_left = debug_rect(&mut visual, "table/header/name").left();
        assert_ne!(first_id, 10_000);
        let target_index = visual.read(|cx| {
            let table = table.read(cx);
            (0..table.rows().len())
                .find(|&ix| table.row_id_at(ix) == Some(&first_id))
                .expect("target index")
        });
        let target_pos = table_visible_cell_center(&mut visual, &table, target_index, body);
        visual.simulate_mouse_move(target_pos, None, modifiers);
        visual.simulate_mouse_down(target_pos, MouseButton::Left, modifiers);
        draw_once(&mut visual);
        let (mid_id, mid_rect) = table_first_visible(&mut visual, &table, body);
        assert_eq!(
            mid_id, first_id,
            "DataTable mouse down must not scroll vertically"
        );
        assert_near(
            mid_rect.top(),
            first_rect.top(),
            1.0,
            "DataTable mouse down y",
        );
        assert_near(
            debug_rect(&mut visual, "table/header/name").left(),
            header_left,
            1.0,
            "DataTable mouse down must not scroll horizontally",
        );
        visual.simulate_mouse_up(target_pos, MouseButton::Left, modifiers);
        draw(&mut visual);
        assert_eq!(
            visual.read(|cx| table.read(cx).active_cell().unwrap().0),
            Some(first_id)
        );
        assert!(visual.read(|cx| table.read(cx).selected_rows().contains(&first_id)));
    }

    // 4. VirtualList mouse focus keeps view and activates pressed row.
    {
        let mut app = cx.new_app();
        let fixture = make_list(&mut app, vec![30.; 80]);
        let mut visual = open_list(&mut app, fixture.list.clone(), 320., 180.);
        draw(&mut visual);
        let area = debug_rect(&mut visual, "LIST");
        wheel(&mut visual, area.center(), 0., -360.);
        let start = visual.read(|cx| fixture.list.read(cx).visible_range().start);
        assert!(start > 0);
        let start_top = debug_rect(&mut visual, &format!("ROW/{start}")).top();
        let target_index = start + 2;
        let target_pos = debug_rect(&mut visual, &format!("ROW/{target_index}")).center();
        visual.simulate_mouse_move(target_pos, None, modifiers);
        visual.simulate_mouse_down(target_pos, MouseButton::Left, modifiers);
        draw_once(&mut visual);
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).visible_range().start),
            start,
            "VirtualList mouse down must not scroll"
        );
        assert_near(
            debug_rect(&mut visual, &format!("ROW/{start}")).top(),
            start_top,
            1.0,
            "VirtualList mouse down y",
        );
        visual.simulate_mouse_up(target_pos, MouseButton::Left, modifiers);
        draw(&mut visual);
        assert_eq!(
            visual.read(|cx| fixture.list.read(cx).active_index()),
            Some(target_index)
        );
    }
}
