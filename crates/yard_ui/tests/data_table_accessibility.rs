#![cfg(feature = "dev")]

#[path = "support/data_table.rs"]
mod support;

use gpui::{
    IntoElement, Modifiers, ParentElement, Role, Styled, TestAppContext,
    accesskit::{Node, NodeId, SortDirection, TreeUpdate},
    div,
};
use support::{Row, click, columns, create, draw, open, press_key, rows};
use yard_ui::{Column, SelectionMode, Space};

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
