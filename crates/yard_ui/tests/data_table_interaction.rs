#[path = "support/data_table.rs"]
mod support;

#[path = "support/quads.rs"]
mod quads;

use gpui::{
    Entity, Focusable, InteractiveElement, IntoElement, KeyBinding, Modifiers, MouseButton,
    ParentElement, SharedString, Styled, TestAppContext, VisualTestContext, div, px,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use support::{Row, bounds, click, columns, create, draw, open, press_key, rows};
use yard_ui::{
    Column, DataTable, SelectionMode, Space, TableSelectionChanged, TableSelectionGesture,
    TableSortChanged,
    TableSortDirection::{Ascending, Descending},
    v_flex,
};

gpui::actions!(data_table_test, [Next, Previous]);

type Table = DataTable<Row, u64>;

fn assert_active(table: &Table, row: Option<u64>, column: &str) {
    let (actual_row, actual_column) = table.active_cell().expect("active cell");
    assert_eq!(*actual_row, row);
    assert_eq!(actual_column.as_ref(), column);
}

fn assert_selected(table: &Table, ids: &[u64]) {
    assert_eq!(table.selected_rows(), &ids.iter().copied().collect());
}

fn order(table: &Table) -> Vec<u64> {
    (0..table.rows().len())
        .map(|index| *table.row_id_at(index).unwrap())
        .collect()
}

#[gpui::test]
fn model_selects_and_restores_by_id_across_a_sort_and_snapshot(cx: &mut TestAppContext) {
    use TableSelectionGesture::{Extend, Replace, Toggle};

    cx.update(|cx| {
        let data = rows(5);
        let [a, b, c, d, e] = [10000, 10001, 10002, 10003, 10004];
        let table = create(
            "table",
            data.clone(),
            columns(),
            SelectionMode::Multiple,
            cx,
        );
        table.update(cx, |table, cx| {
            let gestures: [(u64, TableSelectionGesture, &[u64]); 5] = [
                (b, Replace, &[b]),
                (d, Extend, &[b, c, d]),
                (c, Extend, &[b, c]),
                (e, Toggle, &[b, c, e]),
                (e, Toggle, &[b, c]),
            ];
            for (id, gesture, expected) in gestures {
                table.select_cell(&id, &"count".into(), gesture, cx);
                assert_active(table, Some(id), "count");
                assert_selected(table, expected);
            }
            table.select_cell(&b, &"count".into(), Replace, cx);
            assert_eq!(table.sort(), None);
            table.cycle_sort(&"status".into(), cx);
            assert_eq!(table.sort(), Some(("status".into(), Ascending)));
            assert_eq!(order(table), [b, d, a, c, e]);
            assert_active(table, Some(b), "count");
            assert_selected(table, &[b]);
            table.select_cell(&a, &"count".into(), Extend, cx);
            assert_selected(table, &[b, d, a]);
            table.cycle_sort(&"status".into(), cx);
            assert_eq!(table.sort(), Some(("status".into(), Descending)));
            assert_eq!(order(table), [a, c, e, b, d]);
            assert_active(table, Some(a), "count");
            assert_selected(table, &[a, b, d]);
            table.cycle_sort(&"status".into(), cx);
            assert_eq!(table.sort(), None);
            assert_eq!(order(table), [a, b, c, d, e]);

            let snapshot = vec![
                data[4].clone(),
                data[0].clone(),
                data[3].clone(),
                data[2].clone(),
            ];
            table.set_rows(snapshot.clone(), cx).unwrap();
            assert_active(table, Some(a), "count");
            assert_selected(table, &[a, d]);
            // The old position of a is now occupied by d.
            table
                .set_rows(
                    vec![
                        snapshot[0].clone(),
                        snapshot[2].clone(),
                        snapshot[3].clone(),
                    ],
                    cx,
                )
                .unwrap();
            assert_active(table, Some(d), "count");
            assert_selected(table, &[d]);
        });
    });
}

#[gpui::test]
fn model_moves_the_cursor_without_selection_and_extends_from_its_anchor(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let table = create("table", rows(4), columns(), SelectionMode::Multiple, cx);
        table.update(cx, |table, cx| {
            table.select_cell(&10000, &"name".into(), TableSelectionGesture::Replace, cx);
            table.move_active_row(1, false, cx);
            assert_active(table, Some(10001), "name");
            assert_selected(table, &[10000]);
            table.select_active_row(cx);
            assert_selected(table, &[10000, 10001]);
            table.move_active_row(1, true, cx);
            table.move_active_row(1, true, cx);
            assert_selected(table, &[10001, 10002, 10003]);
            table.move_active_row(-1, true, cx);
            assert_active(table, Some(10002), "name");
            assert_selected(table, &[10001, 10002]);
            table.select_all_rows(cx);
            assert_selected(table, &[10000, 10001, 10002, 10003]);
            table.select_active_row(cx);
            assert_selected(table, &[10000, 10001, 10003]);
        });
    });
}

#[gpui::test]
fn single_mode_model_keeps_at_most_one_row(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let table = create("table", rows(3), columns(), SelectionMode::Single, cx);
        table.update(cx, |table, cx| {
            for (id, gesture) in [
                (10000, TableSelectionGesture::Replace),
                (10002, TableSelectionGesture::Extend),
                (10001, TableSelectionGesture::Toggle),
            ] {
                table.select_cell(&id, &"name".into(), gesture, cx);
                assert_selected(table, &[id]);
            }
            table.move_active_row(1, false, cx);
            assert_active(table, Some(10002), "name");
            assert_selected(table, &[10001]);
            table.select_active_row(cx);
            assert_selected(table, &[10002]);
            table.select_all_rows(cx);
            assert_selected(table, &[10002]);
        });
    });
}

fn open_table(
    cx: &mut TestAppContext,
    table: Entity<Table>,
    width: f32,
    height: f32,
) -> VisualTestContext {
    open(cx, width, height, move |_, _| {
        table.clone().into_any_element()
    })
}

fn check(
    visual: &mut VisualTestContext,
    table: &Entity<Table>,
    row: Option<u64>,
    column: &str,
    selected: &[u64],
) {
    visual.read(|cx| {
        let table = table.read(cx);
        assert_active(table, row, column);
        assert_selected(table, selected);
    });
}

#[gpui::test]
fn keys_move_and_select_with_a_single_tab_stop(cx: &mut TestAppContext) {
    let (table, before, after) = cx.update(|cx| {
        yard_ui::init(cx);
        cx.bind_keys([
            KeyBinding::new("tab", Next, Some("Host")),
            KeyBinding::new("shift-tab", Previous, Some("Host")),
        ]);
        (
            create("table", rows(5), columns(), SelectionMode::Multiple, cx),
            cx.focus_handle().tab_index(0).tab_stop(true),
            cx.focus_handle().tab_index(2).tab_stop(true),
        )
    });
    let leaked = Rc::new(Cell::new(0));
    let mut visual = open(cx, 730., 350., {
        let (table, before, after, leaked) =
            (table.clone(), before.clone(), after.clone(), leaked.clone());
        move |_, _| {
            let leaked = leaked.clone();
            v_flex()
                .size_full()
                .key_context("Host")
                .on_action(|_: &Next, window, cx| window.focus_next(cx))
                .on_action(|_: &Previous, window, cx| window.focus_prev(cx))
                .on_key_down(move |_, _, _| leaked.set(leaked.get() + 1))
                .child(div().id("before").track_focus(&before).h(px(16.)))
                .child(
                    div()
                        .tab_index(1)
                        .tab_stop(false)
                        .tab_group()
                        .flex_1()
                        .min_h_0()
                        .child(table.clone()),
                )
                .child(div().id("after").track_focus(&after).h(px(16.)))
                .into_any_element()
        }
    });
    draw(&mut visual);
    visual.update(|window, cx| before.focus(window, cx));
    press_key(&mut visual, "tab");
    visual.update(|window, cx| assert!(table.read(cx).focus_handle(cx).is_focused(window)));
    check(&mut visual, &table, Some(10000), "name", &[]);
    for (key, row, column, selected) in [
        ("left", 10000, "name", &[][..]),
        ("right", 10000, "count", &[][..]),
        ("space", 10000, "count", &[10000][..]),
        ("shift-down", 10001, "count", &[10000, 10001][..]),
        ("shift-down", 10002, "count", &[10000, 10001, 10002][..]),
        ("shift-up", 10001, "count", &[10000, 10001][..]),
        ("down", 10002, "count", &[10000, 10001][..]),
        ("end", 10002, "status", &[10000, 10001][..]),
        ("right", 10002, "status", &[10000, 10001][..]),
        ("home", 10002, "name", &[10000, 10001][..]),
    ] {
        press_key(&mut visual, key);
        check(&mut visual, &table, Some(row), column, selected);
    }
    let select_all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    press_key(&mut visual, select_all);
    check(
        &mut visual,
        &table,
        Some(10002),
        "name",
        &[10000, 10001, 10002, 10003, 10004],
    );
    press_key(&mut visual, "space");
    check(
        &mut visual,
        &table,
        Some(10002),
        "name",
        &[10000, 10001, 10003, 10004],
    );
    assert_eq!(leaked.get(), 0, "handled keys must stop before the host");

    press_key(&mut visual, "tab");
    visual.update(|window, _| assert!(after.is_focused(window)));
    press_key(&mut visual, "shift-tab");
    visual.update(|window, cx| assert!(table.read(cx).focus_handle(cx).is_focused(window)));
    check(
        &mut visual,
        &table,
        Some(10002),
        "name",
        &[10000, 10001, 10003, 10004],
    );
    press_key(&mut visual, "shift-tab");
    visual.update(|window, _| assert!(before.is_focused(window)));
}

#[gpui::test]
fn page_and_document_keys_reveal_the_active_cell_on_both_axes(cx: &mut TestAppContext) {
    let table = cx.update(|cx| {
        yard_ui::init(cx);
        create("table", rows(100), columns(), SelectionMode::Single, cx)
    });
    let mut visual = open_table(cx, table.clone(), 235., 205.);
    draw(&mut visual);
    click(&mut visual, "table/cell/0/name", Modifiers::default());
    let body = bounds(&mut visual, "table/body");
    let height = bounds(&mut visual, "table/cell/0/name").size.height;
    let page = (f32::from(body.size.height) / f32::from(height)).floor() as u64;
    assert!(page > 1 && page < 100);
    press_key(&mut visual, "pagedown");
    check(&mut visual, &table, Some(10000 + page), "name", &[10000]);
    press_key(&mut visual, "pageup");
    check(&mut visual, &table, Some(10000), "name", &[10000]);

    press_key(&mut visual, "ctrl-end");
    check(&mut visual, &table, Some(10099), "status", &[10000]);
    press_key(&mut visual, "down");
    check(&mut visual, &table, Some(10099), "status", &[10000]);
    let cell = bounds(&mut visual, "table/cell/99/status");
    assert!(
        cell.left() >= body.left() && cell.right() <= body.right() + px(1.),
        "{cell:?} in {body:?}"
    );
    assert!(
        cell.top() >= body.top() && cell.bottom() <= body.bottom() + px(1.),
        "{cell:?} in {body:?}"
    );
    press_key(&mut visual, "space");
    check(&mut visual, &table, Some(10099), "status", &[10099]);
    press_key(&mut visual, "ctrl-home");
    check(&mut visual, &table, Some(10000), "name", &[10099]);

    #[cfg(target_os = "macos")]
    {
        press_key(&mut visual, "cmd-down");
        visual.read(|cx| assert_eq!(table.read(cx).active_cell().unwrap().0, Some(10099)));
        press_key(&mut visual, "cmd-up");
        visual.read(|cx| assert_eq!(table.read(cx).active_cell().unwrap().0, Some(10000)));
    }
}

#[gpui::test]
fn heading_keys_sort_and_empty_table_still_has_a_heading_cursor(cx: &mut TestAppContext) {
    let table = cx.update(|cx| {
        yard_ui::init(cx);
        create("table", rows(3), columns(), SelectionMode::Single, cx)
    });
    let mut visual = open_table(cx, table.clone(), 730., 270.);
    draw(&mut visual);
    click(&mut visual, "table/cell/0/count", Modifiers::default());
    press_key(&mut visual, "up");
    press_key(&mut visual, "up");
    check(&mut visual, &table, None, "count", &[10000]);
    press_key(&mut visual, "enter");
    visual.read(|cx| assert_eq!(order(table.read(cx)), [10000, 10001, 10002]));
    press_key(&mut visual, "space");
    visual.read(|cx| assert_eq!(order(table.read(cx)), [10002, 10001, 10000]));
    press_key(&mut visual, "enter");
    visual.read(|cx| assert_eq!(order(table.read(cx)), [10000, 10001, 10002]));
    visual.update(|_, cx| table.update(cx, |table, cx| table.set_rows(vec![], cx).unwrap()));
    press_key(&mut visual, "left");
    press_key(&mut visual, "down");
    check(&mut visual, &table, None, "name", &[]);
    press_key(&mut visual, "right");
    check(&mut visual, &table, None, "count", &[]);
}

#[gpui::test]
fn shift_horizontal_moves_the_cell_without_touching_selection(cx: &mut TestAppContext) {
    let table = cx.update(|cx| {
        yard_ui::init(cx);
        create("table", rows(4), columns(), SelectionMode::Multiple, cx)
    });
    let mut visual = open_table(cx, table.clone(), 730., 270.);
    draw(&mut visual);
    click(&mut visual, "table/cell/0/count", Modifiers::default());
    press_key(&mut visual, "down");
    press_key(&mut visual, "down");
    for (key, column) in [("shift-right", "status"), ("shift-left", "count")] {
        press_key(&mut visual, key);
        check(&mut visual, &table, Some(10002), column, &[10000]);
    }
    press_key(&mut visual, "shift-up");
    check(&mut visual, &table, Some(10001), "count", &[10000, 10001]);
}

#[gpui::test]
fn shift_up_stops_at_the_first_body_row(cx: &mut TestAppContext) {
    let table = cx.update(|cx| {
        yard_ui::init(cx);
        create("table", rows(4), columns(), SelectionMode::Multiple, cx)
    });
    let mut visual = open_table(cx, table.clone(), 730., 270.);
    draw(&mut visual);
    click(&mut visual, "table/cell/1/count", Modifiers::default());
    press_key(&mut visual, "shift-up");
    check(&mut visual, &table, Some(10000), "count", &[10000, 10001]);
    press_key(&mut visual, "shift-up");
    check(&mut visual, &table, Some(10000), "count", &[10000, 10001]);
    press_key(&mut visual, "up");
    check(&mut visual, &table, None, "count", &[10000, 10001]);
}

#[gpui::test]
fn header_sort_waits_for_release_inside_the_pressed_header(cx: &mut TestAppContext) {
    let table = cx.update(|cx| {
        yard_ui::init(cx);
        let mut data = rows(3);
        data.reverse();
        create("table", data, columns(), SelectionMode::Single, cx)
    });
    let mut visual = open_table(cx, table.clone(), 730., 270.);
    draw(&mut visual);
    let header = bounds(&mut visual, "table/header/count").center();
    let outside = bounds(&mut visual, "table/header/name").center();
    let none = Modifiers::default();
    visual.simulate_mouse_move(header, None, none);
    visual.simulate_mouse_down(header, MouseButton::Left, none);
    visual.read(|cx| assert_eq!(order(table.read(cx)), [10002, 10001, 10000]));
    visual.simulate_mouse_move(outside, Some(MouseButton::Left), none);
    visual.simulate_mouse_up(outside, MouseButton::Left, none);
    visual.read(|cx| assert_eq!(order(table.read(cx)), [10002, 10001, 10000]));

    visual.simulate_mouse_move(header, None, none);
    visual.simulate_mouse_down(header, MouseButton::Left, none);
    visual.read(|cx| assert_eq!(order(table.read(cx)), [10002, 10001, 10000]));
    visual.simulate_mouse_up(header, MouseButton::Left, none);
    visual.read(|cx| assert_eq!(order(table.read(cx)), [10000, 10001, 10002]));
}

#[gpui::test]
fn pointer_selection_and_sort_events_report_each_change_once(cx: &mut TestAppContext) {
    let selection = Rc::new(RefCell::new(Vec::new()));
    let sort = Rc::new(RefCell::new(Vec::new()));
    let (table, _selection_sub, _sort_sub) = cx.update(|cx| {
        yard_ui::init(cx);
        let mut schema = columns();
        schema[2] = Column::new("status", "Status", |row: &Row| &row.status)
            .formatter(|_| "Unsorted".into())
            .width(Space::S48, 4., 2.)
            .erase();
        let table = create("table", rows(4), schema, SelectionMode::Multiple, cx);
        let observed = selection.clone();
        let selection_sub =
            cx.subscribe(&table, move |_, event: &TableSelectionChanged<u64>, _| {
                let mut ids: Vec<_> = event.selected_ids.iter().copied().collect();
                ids.sort_unstable();
                observed.borrow_mut().push((ids, event.active_id));
            });
        let observed = sort.clone();
        let sort_sub = cx.subscribe(&table, move |_, event: &TableSortChanged, _| {
            observed.borrow_mut().push(event.clone())
        });
        (table, selection_sub, sort_sub)
    });
    let mut visual = open_table(cx, table.clone(), 730., 270.);
    draw(&mut visual);
    let none = Modifiers::default();
    click(&mut visual, "table/cell/0/name", none);
    click(&mut visual, "table/cell/0/name", none);
    click(
        &mut visual,
        "table/cell/2/name",
        Modifiers {
            shift: true,
            ..none
        },
    );
    let toggle = Modifiers {
        platform: cfg!(target_os = "macos"),
        control: cfg!(not(target_os = "macos")),
        ..none
    };
    click(&mut visual, "table/cell/1/name", toggle);
    check(&mut visual, &table, Some(10001), "name", &[10000, 10002]);
    press_key(&mut visual, "down");
    assert_eq!(
        *selection.borrow(),
        [
            (vec![10000], Some(10000)),
            (vec![10000, 10001, 10002], Some(10002)),
            (vec![10000, 10002], Some(10001)),
        ]
    );

    click(&mut visual, "table/divider/name", none);
    assert!(sort.borrow().is_empty());
    click(&mut visual, "table/header/count", none);
    click(&mut visual, "table/header/count", none);
    visual.read(|cx| assert_eq!(order(table.read(cx)), [10003, 10002, 10001, 10000]));
    click(&mut visual, "table/header/status", none);
    visual.read(|cx| assert_eq!(order(table.read(cx)), [10003, 10002, 10001, 10000]));
    click(&mut visual, "table/header/count", none);
    visual.read(|cx| assert_eq!(order(table.read(cx)), [10000, 10001, 10002, 10003]));
    assert_eq!(
        *sort.borrow(),
        [Some(Ascending), Some(Descending), None].map(|direction| TableSortChanged {
            column_id: SharedString::from("count"),
            direction,
        })
    );
    assert_eq!(selection.borrow().len(), 3);
}

#[gpui::test]
fn rendered_rows_and_keyboard_cursor_use_theme_tokens(cx: &mut TestAppContext) {
    let table = cx.update(|cx| {
        yard_ui::init(cx);
        create("table", rows(4), columns(), SelectionMode::Multiple, cx)
    });
    let mut visual = open_table(cx, table, 730., 270.);
    draw(&mut visual);
    click(&mut visual, "table/cell/0/name", Modifiers::default());
    let hover = bounds(&mut visual, "table/cell/1/name").center();
    visual.simulate_mouse_move(hover, None, Modifiers::default());
    press_key(&mut visual, "right");
    let selected = bounds(&mut visual, "table/row/0").center();
    let active = bounds(&mut visual, "table/cell/0/count");
    visual.update(|window, cx| {
        let scale = window.scale_factor();
        let quads = quads::reconstruct_quads(&window.painted_quads());
        let selected_color = yard_ui::color("ghost_element_selected", cx).unwrap();
        let hover_color = yard_ui::color("ghost_element_hover", cx).unwrap();
        let ring = yard_ui::palette(cx).border_focused;
        let in_pixels = |quad: &gpui::Quad| quad.bounds.map(|edge| px(edge.as_f32() / scale));
        for (color, position) in [(selected_color, selected), (hover_color, hover)] {
            assert!(
                quads.iter().any(|quad| {
                    quad.background.as_solid() == Some(color) && in_pixels(quad).contains(&position)
                }),
                "missing row paint for {color:?}"
            );
        }
        assert!(
            quads.iter().any(|quad| {
                let paint = in_pixels(quad);
                quad.border_color == ring
                    && quad.border_widths.top.as_f32() > 0.
                    && paint.left() >= active.left() - px(2.)
                    && paint.right() <= active.right() + px(2.)
                    && paint.top() >= active.top() - px(2.)
                    && paint.bottom() <= active.bottom() + px(2.)
                    && paint.contains(&active.center())
            }),
            "missing focused border around the active cell"
        );
    });
}

#[cfg(feature = "test-support")]
#[gpui::test]
fn sorted_header_paints_the_yard_icon_for_its_direction(cx: &mut TestAppContext) {
    use yard_ui::{IconId, IconName, clear_icon_draws_for_test, icon_draws_for_test};

    let table = cx.update(|cx| {
        yard_ui::init(cx);
        create("table", rows(4), columns(), SelectionMode::Single, cx)
    });
    let mut visual = open_table(cx, table, 730., 270.);
    draw(&mut visual);
    for expected in [Some(IconName::ArrowUp), Some(IconName::ArrowDown), None] {
        let header = bounds(&mut visual, "table/header/count").center();
        let modifiers = Modifiers::default();
        visual.simulate_mouse_move(header, None, modifiers);
        visual.simulate_mouse_down(header, MouseButton::Left, modifiers);
        visual.update(|_, cx| clear_icon_draws_for_test(cx));
        visual.simulate_mouse_up(header, MouseButton::Left, modifiers);
        draw(&mut visual);
        visual.read(|cx| {
            let draws = icon_draws_for_test(cx);
            for (icon, path) in [
                (IconName::ArrowUp, "icons/arrow_up.svg"),
                (IconName::ArrowDown, "icons/arrow_down.svg"),
            ] {
                assert_eq!(icon.path(), path);
                assert_eq!(
                    draws.iter().any(|draw| draw.id == IconId::from(icon)),
                    expected == Some(icon)
                );
            }
        });
    }
}
