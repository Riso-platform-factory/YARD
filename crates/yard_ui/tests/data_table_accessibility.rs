#[path = "support/data_table.rs"]
mod support;

use gpui::{
    Entity, Focusable, InteractiveElement, IntoElement, KeyBinding, Modifiers, ParentElement, Role,
    Styled, TestAppContext, VisualTestContext,
    accesskit::{Node, NodeId, SortDirection, TreeUpdate},
    div, px,
};
use support::{Row, click, columns, create, draw, open, press_key, rows};
use yard_ui::{Column, DataTable, SelectionMode, Space, v_flex};

gpui::actions!(data_table_a11y_test, [NextFocus, PreviousFocus]);

type Table = DataTable<Row, u64>;

fn node(tree: &TreeUpdate, id: NodeId) -> &Node {
    &tree
        .nodes
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .unwrap()
        .1
}

fn grid(tree: &TreeUpdate) -> &Node {
    &tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Grid)
        .expect("grid node")
        .1
}

fn snapshot(visual: &mut VisualTestContext, table: &Entity<Table>) -> TreeUpdate {
    visual.update(|window, cx| table.read(cx).debug_a11y_snapshot(window, cx))
}

fn cell_id(tree: &TreeUpdate, row_index: usize, column_index: usize) -> NodeId {
    let row_id = grid(tree).children()[row_index];
    node(tree, row_id).children()[column_index]
}

fn is_focused(visual: &mut VisualTestContext, table: &Entity<Table>) -> bool {
    visual.update(|window, cx| table.read(cx).focus_handle(cx).is_focused(window))
}

fn open_two_tables(
    cx: &mut TestAppContext,
    first: Entity<Table>,
    second: Entity<Table>,
) -> (VisualTestContext, gpui::FocusHandle) {
    let host = cx.update(|cx| cx.focus_handle());
    let visual = open(cx, 730., 400., {
        let (host, first, second) = (host.clone(), first, second);
        move |_, _| {
            v_flex()
                .size_full()
                .id("two-tables-host")
                .track_focus(&host)
                .child(div().flex_1().min_h_0().child(first.clone()))
                .child(div().flex_1().min_h_0().child(second.clone()))
                .into_any_element()
        }
    });
    (visual, host)
}

#[gpui::test]
fn accesskit_nodes_follow_rendered_rows_and_keep_identity_across_sort(cx: &mut TestAppContext) {
    let table = cx.update(|cx| {
        yard_ui::init(cx);
        let mut schema = columns();
        schema[0] = Column::new("name", "Name", |row: &Row| &row.name)
            .formatter(|name| format!("Formatted {name}").into())
            .renderer(|_, _, _| div().child("Drawn text").into_any_element())
            .width(Space::S48, 4., 2.)
            .erase();
        create("table", rows(3), schema, SelectionMode::Multiple, cx)
    });
    let mut visual = open(cx, 730., 270., {
        let table = table.clone();
        move |_, _| div().size_full().child(table.clone()).into_any_element()
    });
    draw(&mut visual);
    click(&mut visual, "table/cell/0/name", Modifiers::default());

    // GPUI's test platform does not activate its native accessibility adapter.
    // This snapshot uses the same node properties and IDs as the rendered grid.
    let before = visual.update(|window, cx| table.read(cx).debug_a11y_snapshot(window, cx));
    let initial = grid(&before);
    assert_eq!(initial.label(), Some("Records"));
    assert_eq!(initial.row_count(), Some(4));
    assert_eq!(initial.column_count(), Some(3));
    assert!(initial.is_multiselectable());
    assert_eq!(initial.children().len(), 4);
    let header_id = initial.children()[0];
    let initial_header = node(&before, header_id);
    assert_eq!(initial_header.role(), Role::Row);
    assert_eq!(initial_header.row_index(), Some(0));
    assert_eq!(initial_header.children().len(), 3);
    for (index, (id, title)) in initial_header
        .children()
        .iter()
        .zip(["Name", "Count", "Status"])
        .enumerate()
    {
        let header = node(&before, *id);
        assert_eq!(header.role(), Role::ColumnHeader);
        assert_eq!(header.label(), Some(title));
        assert_eq!(header.column_index(), Some(index));
        assert_eq!(header.sort_direction(), None);
    }

    for (index, id) in initial.children().iter().skip(1).enumerate() {
        let row = node(&before, *id);
        assert_eq!(row.role(), Role::Row);
        assert_eq!(row.row_index(), Some(index + 1));
        assert_eq!(row.is_selected(), Some(index == 0));
        assert_eq!(row.children().len(), 3);
        for (column, (id, text)) in row
            .children()
            .iter()
            .zip([
                format!("Formatted Record {index}"),
                index.to_string(),
                if index % 2 == 0 { "Ready" } else { "Pending" }.to_string(),
            ])
            .enumerate()
        {
            let cell = node(&before, *id);
            assert_eq!(cell.role(), Role::GridCell);
            assert_eq!(cell.column_index(), Some(column));
            assert_eq!(cell.label(), Some(text.as_str()));
            assert_eq!(cell.is_selected(), Some(index == 0));
        }
    }
    let first_row = initial.children()[1];
    let first_cell = node(&before, first_row).children()[0];
    assert_eq!(initial.active_descendant(), Some(first_cell));

    // Apply sorting without replacing the active cell with the clicked heading.
    visual.update(|_, cx| {
        table.update(cx, |table, cx| {
            table.cycle_sort(&"count".into(), cx);
            table.cycle_sort(&"count".into(), cx);
        })
    });
    draw(&mut visual);
    let after = visual.update(|window, cx| table.read(cx).debug_a11y_snapshot(window, cx));
    let sorted = grid(&after);
    assert_eq!(
        sorted.children(),
        &[
            header_id,
            initial.children()[3],
            initial.children()[2],
            first_row
        ]
    );
    assert_eq!(node(&after, first_row).row_index(), Some(3));
    assert_eq!(
        node(&after, first_row).children(),
        node(&before, first_row).children()
    );
    assert_eq!(sorted.active_descendant(), Some(first_cell));
    for (index, &id) in node(&after, header_id).children().iter().enumerate() {
        assert_eq!(
            node(&after, id).sort_direction(),
            (index == 1).then_some(SortDirection::Descending)
        );
    }

    press_key(&mut visual, "right");
    let moved = visual.update(|window, cx| table.read(cx).debug_a11y_snapshot(window, cx));
    let active = node(&after, first_row).children()[1];
    assert_eq!(grid(&moved).active_descendant(), Some(active));
    let description = node(&moved, active)
        .description()
        .expect("spoken cell state")
        .to_lowercase();
    for phrase in ["row", "3", "column", "2", "selected"] {
        assert!(
            description.contains(phrase),
            "{phrase:?} missing from {description:?}"
        );
    }
    for sort_state in ["ascending", "descending", "sorted"] {
        assert!(
            !description.contains(sort_state),
            "unexpected sort state in {description:?}"
        );
    }
}

#[gpui::test]
fn each_header_describes_its_own_sort_state(cx: &mut TestAppContext) {
    let table = cx.update(|cx| {
        yard_ui::init(cx);
        let mut schema = columns();
        schema[2] = Column::new("status", "Status", |row: &Row| &row.status)
            .formatter(|_| "Ready".into())
            .width(Space::S48, 4., 2.)
            .erase();
        create("table", rows(3), schema, SelectionMode::Single, cx)
    });
    let mut visual = open(cx, 730., 270., {
        let table = table.clone();
        move |_, _| table.clone().into_any_element()
    });
    draw(&mut visual);
    for (step, expected) in ["not sorted", "ascending", "descending", "not sorted"]
        .into_iter()
        .enumerate()
    {
        if step != 0 {
            click(&mut visual, "table/header/count", Modifiers::default());
        }
        let tree = visual.update(|window, cx| table.read(cx).debug_a11y_snapshot(window, cx));
        let header = node(&tree, grid(&tree).children()[0]);
        for (index, state) in [Some("not sorted"), Some(expected), None]
            .into_iter()
            .enumerate()
        {
            let description = node(&tree, header.children()[index]).description();
            match state {
                Some(state) => assert!(
                    description.is_some_and(|value| value.to_lowercase().contains(state)),
                    "heading {index} should announce {state:?}, got {description:?}"
                ),
                None => assert!(
                    description.is_none_or(str::is_empty),
                    "unsortable heading has a description {description:?}"
                ),
            }
        }
    }
}

#[gpui::test]
fn virtual_grid_reports_logical_counts_with_only_built_rows(cx: &mut TestAppContext) {
    let table = cx.update(|cx| {
        yard_ui::init(cx);
        create("table", rows(1000), columns(), SelectionMode::Single, cx)
    });
    let mut visual = open(cx, 730., 200., {
        let table = table.clone();
        move |_, _| table.clone().into_any_element()
    });
    draw(&mut visual);
    let tree = visual.update(|window, cx| table.read(cx).debug_a11y_snapshot(window, cx));
    let grid = grid(&tree);
    assert_eq!(grid.row_count(), Some(1001));
    assert_eq!(grid.column_count(), Some(3));
    assert!(!grid.is_multiselectable());
    assert!((2..30).contains(&grid.children().len()));
    assert_eq!(node(&tree, grid.children()[0]).row_index(), Some(0));
    assert_eq!(node(&tree, grid.children()[1]).row_index(), Some(1));
}

#[gpui::test]
fn unfocused_tables_in_one_window_name_no_active_descendant(cx: &mut TestAppContext) {
    let (first, second) = cx.update(|cx| {
        yard_ui::init(cx);
        (
            create("first", rows(3), columns(), SelectionMode::Single, cx),
            create("second", rows(3), columns(), SelectionMode::Multiple, cx),
        )
    });
    let (mut visual, host) = open_two_tables(cx, first.clone(), second.clone());
    draw(&mut visual);

    assert!(!is_focused(&mut visual, &first));
    assert!(!is_focused(&mut visual, &second));
    assert_eq!(
        grid(&snapshot(&mut visual, &first)).active_descendant(),
        None
    );
    assert_eq!(
        grid(&snapshot(&mut visual, &second)).active_descendant(),
        None
    );

    // An ancestor holding focus (as in a tour card) must not make either unfocused table
    // claim an active descendant, whether its active cell is in the body or the header.
    visual.update(|window, cx| {
        host.focus(window, cx);
        first.update(cx, |table, cx| table.move_active_row(-1, false, cx));
        second.update(cx, |table, cx| table.set_rows(vec![], cx).unwrap());
    });
    draw(&mut visual);

    visual.read(|cx| {
        assert_eq!(first.read(cx).active_cell().unwrap().0, None);
        assert_eq!(second.read(cx).active_cell().unwrap().0, None);
    });
    assert!(!is_focused(&mut visual, &first));
    assert!(!is_focused(&mut visual, &second));
    assert_eq!(
        grid(&snapshot(&mut visual, &first)).active_descendant(),
        None
    );
    assert_eq!(
        grid(&snapshot(&mut visual, &second)).active_descendant(),
        None
    );
}

#[gpui::test]
fn only_the_focused_table_names_an_active_descendant(cx: &mut TestAppContext) {
    let (first, second) = cx.update(|cx| {
        yard_ui::init(cx);
        (
            create("first", rows(3), columns(), SelectionMode::Single, cx),
            create("second", rows(3), columns(), SelectionMode::Multiple, cx),
        )
    });
    let (mut visual, _) = open_two_tables(cx, first.clone(), second.clone());
    draw(&mut visual);

    click(&mut visual, "first/cell/1/count", Modifiers::default());
    assert!(is_focused(&mut visual, &first));
    assert!(!is_focused(&mut visual, &second));
    let first_tree = snapshot(&mut visual, &first);
    let first_cell = cell_id(&first_tree, 2, 1);
    assert_eq!(node(&first_tree, first_cell).role(), Role::GridCell);
    assert_eq!(grid(&first_tree).active_descendant(), Some(first_cell));
    assert_eq!(first_tree.focus, first_cell);
    assert_eq!(
        grid(&snapshot(&mut visual, &second)).active_descendant(),
        None
    );

    click(&mut visual, "second/cell/2/status", Modifiers::default());
    assert!(!is_focused(&mut visual, &first));
    assert!(is_focused(&mut visual, &second));
    assert_eq!(
        grid(&snapshot(&mut visual, &first)).active_descendant(),
        None
    );
    let second_tree = snapshot(&mut visual, &second);
    let second_cell = cell_id(&second_tree, 3, 2);
    assert_eq!(node(&second_tree, second_cell).role(), Role::GridCell);
    assert_eq!(grid(&second_tree).active_descendant(), Some(second_cell));
    assert_eq!(second_tree.focus, second_cell);
}

#[gpui::test]
fn focused_table_with_active_header_names_only_the_header_cell(cx: &mut TestAppContext) {
    let (first, second) = cx.update(|cx| {
        yard_ui::init(cx);
        (
            create("first", rows(3), columns(), SelectionMode::Single, cx),
            create("second", rows(3), columns(), SelectionMode::Single, cx),
        )
    });
    let (mut visual, _) = open_two_tables(cx, first.clone(), second.clone());
    draw(&mut visual);

    click(&mut visual, "first/cell/0/count", Modifiers::default());
    press_key(&mut visual, "up");
    visual.read(|cx| {
        assert_eq!(first.read(cx).active_cell(), Some(&(None, "count".into())));
    });
    assert!(is_focused(&mut visual, &first));
    assert!(!is_focused(&mut visual, &second));

    let first_tree = snapshot(&mut visual, &first);
    let header_cell = cell_id(&first_tree, 0, 1);
    assert_eq!(node(&first_tree, header_cell).role(), Role::ColumnHeader);
    assert_eq!(node(&first_tree, header_cell).label(), Some("Count"));
    assert_eq!(grid(&first_tree).active_descendant(), Some(header_cell));
    assert_eq!(first_tree.focus, header_cell);
    for &row_id in grid(&first_tree).children().iter().skip(1) {
        for &body_cell in node(&first_tree, row_id).children() {
            assert_eq!(node(&first_tree, body_cell).role(), Role::GridCell);
            assert_ne!(grid(&first_tree).active_descendant(), Some(body_cell));
        }
    }
    assert_eq!(
        grid(&snapshot(&mut visual, &second)).active_descendant(),
        None
    );

    // Moving focus away clears the header active descendant while keeping the header cell active.
    click(&mut visual, "second/cell/0/name", Modifiers::default());
    assert!(!is_focused(&mut visual, &first));
    assert!(is_focused(&mut visual, &second));
    visual.read(|cx| {
        assert_eq!(first.read(cx).active_cell(), Some(&(None, "count".into())));
    });
    assert_eq!(
        grid(&snapshot(&mut visual, &first)).active_descendant(),
        None
    );
}

#[gpui::test]
fn losing_focus_to_another_control_clears_active_descendant_and_restores_it(
    cx: &mut TestAppContext,
) {
    let (table, other) = cx.update(|cx| {
        yard_ui::init(cx);
        cx.bind_keys([
            KeyBinding::new("tab", NextFocus, Some("Host")),
            KeyBinding::new("shift-tab", PreviousFocus, Some("Host")),
        ]);
        (
            create("table", rows(4), columns(), SelectionMode::Multiple, cx),
            cx.focus_handle().tab_index(1).tab_stop(true),
        )
    });
    let mut visual = open(cx, 730., 300., {
        let (table, other) = (table.clone(), other.clone());
        move |_, _| {
            v_flex()
                .size_full()
                .key_context("Host")
                .on_action(|_: &NextFocus, window, cx| window.focus_next(cx))
                .on_action(|_: &PreviousFocus, window, cx| window.focus_prev(cx))
                .child(
                    div()
                        .tab_index(0)
                        .tab_stop(false)
                        .tab_group()
                        .flex_1()
                        .min_h_0()
                        .child(table.clone()),
                )
                .child(div().id("other").track_focus(&other).h(px(16.)))
                .into_any_element()
        }
    });
    draw(&mut visual);

    click(&mut visual, "table/cell/0/name", Modifiers::default());
    press_key(&mut visual, "down");
    press_key(&mut visual, "right");
    visual.read(|cx| {
        assert_eq!(
            table.read(cx).active_cell(),
            Some(&(Some(10_001), "count".into()))
        );
    });
    let focused_body = snapshot(&mut visual, &table);
    let expected_body = cell_id(&focused_body, 2, 1);
    assert_eq!(grid(&focused_body).active_descendant(), Some(expected_body));
    assert_eq!(focused_body.focus, expected_body);

    press_key(&mut visual, "tab");
    visual.update(|window, _| assert!(other.is_focused(window)));
    assert!(!is_focused(&mut visual, &table));
    visual.read(|cx| {
        assert_eq!(
            table.read(cx).active_cell(),
            Some(&(Some(10_001), "count".into()))
        );
    });
    assert_eq!(
        grid(&snapshot(&mut visual, &table)).active_descendant(),
        None
    );

    press_key(&mut visual, "shift-tab");
    assert!(is_focused(&mut visual, &table));
    visual.read(|cx| {
        assert_eq!(
            table.read(cx).active_cell(),
            Some(&(Some(10_001), "count".into()))
        );
    });
    let restored_body = snapshot(&mut visual, &table);
    assert_eq!(
        grid(&restored_body).active_descendant(),
        Some(expected_body)
    );
    assert_eq!(restored_body.focus, expected_body);

    // Same preservation and clearing when the active cell is in the header row.
    press_key(&mut visual, "up");
    press_key(&mut visual, "up");
    visual.read(|cx| {
        assert_eq!(table.read(cx).active_cell(), Some(&(None, "count".into())));
    });
    let focused_header = snapshot(&mut visual, &table);
    let expected_header = cell_id(&focused_header, 0, 1);
    assert_eq!(
        grid(&focused_header).active_descendant(),
        Some(expected_header)
    );

    press_key(&mut visual, "tab");
    visual.update(|window, _| assert!(other.is_focused(window)));
    assert!(!is_focused(&mut visual, &table));
    visual.read(|cx| {
        assert_eq!(table.read(cx).active_cell(), Some(&(None, "count".into())));
    });
    assert_eq!(
        grid(&snapshot(&mut visual, &table)).active_descendant(),
        None
    );

    press_key(&mut visual, "shift-tab");
    assert!(is_focused(&mut visual, &table));
    visual.read(|cx| {
        assert_eq!(table.read(cx).active_cell(), Some(&(None, "count".into())));
    });
    let restored_header = snapshot(&mut visual, &table);
    assert_eq!(
        grid(&restored_header).active_descendant(),
        Some(expected_header)
    );
    assert_eq!(restored_header.focus, expected_header);
}
