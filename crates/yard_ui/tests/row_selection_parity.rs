#[path = "support/data_table.rs"]
mod table_support;

#[path = "support/tree_view_part_b.rs"]
mod tree_support;

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use gpui::{AppContext, Entity, IntoElement, Modifiers, TestAppContext, VisualTestContext};
use yard_ui::{
    Column, DataTable, SelectionMode, Space, TableColumn, TableSelectionChanged, TreeSelectionMode,
    TreeView, TreeViewEvent,
};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    id: u64,
    name: String,
    rank: u32,
}

type Table = DataTable<Row, u64>;
type Tree = TreeView<u64, ()>;

const INITIAL_IDS: &[u64] = &[1, 2, 3, 4, 5];

fn rank_of(id: u64) -> u32 {
    match id {
        1 => 30,
        2 => 10,
        3 => 50,
        4 => 20,
        5 => 40,
        _ => id as u32 * 10,
    }
}

fn table_rows(ids: &[u64]) -> Vec<Row> {
    ids.iter()
        .copied()
        .map(|id| Row {
            id,
            name: format!("Row {id}"),
            rank: rank_of(id),
        })
        .collect()
}

fn table_columns() -> Vec<TableColumn<Row>> {
    vec![
        Column::new("name", "Name", |row: &Row| &row.name)
            .formatter(|name| name.clone().into())
            .comparator(String::cmp)
            .width(Space::S48, 4., 2.)
            .erase(),
        Column::new("rank", "Rank", |row: &Row| &row.rank)
            .formatter(|rank| rank.to_string().into())
            .comparator(u32::cmp)
            .width(Space::S48, 4., 2.)
            .erase(),
    ]
}

fn tree_nodes(ids: &[u64]) -> Vec<yard_ui::TreeNode<u64, ()>> {
    ids.iter()
        .copied()
        .map(|id| yard_ui::TreeNode {
            id,
            label: format!("Row {id}").into(),
            data: (),
            children: yard_ui::TreeChildren::Leaf,
        })
        .collect()
}

fn set(ids: &[u64]) -> HashSet<u64> {
    ids.iter().copied().collect()
}

const NONE: Modifiers = Modifiers {
    control: false,
    alt: false,
    shift: false,
    platform: false,
    function: false,
};

const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..NONE
};

const TOGGLE: Modifiers = Modifiers {
    platform: cfg!(target_os = "macos"),
    control: !cfg!(target_os = "macos"),
    ..NONE
};

const SELECT_ALL: &str = if cfg!(target_os = "macos") {
    "cmd-a"
} else {
    "ctrl-a"
};

#[derive(Clone, Copy)]
enum Kind {
    Both,
    TableOnly,
    TreeOnly,
}

#[derive(Clone)]
enum Action {
    CheckState,
    Click(usize),
    ShiftClick(usize),
    ToggleClick(usize),
    ShiftDown,
    ShiftUp,
    Down,
    Space,
    SelectAll,
    ShiftLeft,
    ShiftRight,
    ShiftHome,
    ShiftEnd,
    ReplaceRows(&'static [u64]),
    CycleSortRank,
}

struct Step {
    name: &'static str,
    kind: Kind,
    action: Action,
    selected: &'static [u64],
    active: Option<u64>,
    events: usize,
}

fn steps() -> Vec<Step> {
    use Action::*;
    use Kind::*;

    vec![
        // Difference: DataTable::new initializes active_cell to the first row before focus.
        Step {
            name: "initial table active before interaction",
            kind: TableOnly,
            action: CheckState,
            selected: &[],
            active: Some(1),
            events: 0,
        },
        // Difference: TreeView::new leaves active_id as None until focus or interaction.
        Step {
            name: "initial tree active before interaction",
            kind: TreeOnly,
            action: CheckState,
            selected: &[],
            active: None,
            events: 0,
        },
        Step {
            name: "click row 1",
            kind: Both,
            action: Click(1),
            selected: &[2],
            active: Some(2),
            events: 1,
        },
        Step {
            name: "click row 1 again is silent",
            kind: Both,
            action: Click(1),
            selected: &[2],
            active: Some(2),
            events: 0,
        },
        Step {
            name: "shift-click forward to row 3",
            kind: Both,
            action: ShiftClick(3),
            selected: &[2, 3, 4],
            active: Some(4),
            events: 1,
        },
        Step {
            name: "shift-click shrinks range to row 2",
            kind: Both,
            action: ShiftClick(2),
            selected: &[2, 3],
            active: Some(3),
            events: 1,
        },
        Step {
            name: "shift-click turns around anchor to row 0",
            kind: Both,
            action: ShiftClick(0),
            selected: &[1, 2],
            active: Some(1),
            events: 1,
        },
        Step {
            name: "shift-click same range is silent",
            kind: Both,
            action: ShiftClick(0),
            selected: &[1, 2],
            active: Some(1),
            events: 0,
        },
        Step {
            name: "toggle-click adds row 3",
            kind: Both,
            action: ToggleClick(3),
            selected: &[1, 2, 4],
            active: Some(4),
            events: 1,
        },
        Step {
            name: "toggle-click removes row 1 and moves anchor to id 2",
            kind: Both,
            action: ToggleClick(1),
            selected: &[1, 4],
            active: Some(2),
            events: 1,
        },
        Step {
            name: "shift-down extends from anchor id 2 to row 2",
            kind: Both,
            action: ShiftDown,
            selected: &[2, 3],
            active: Some(3),
            events: 1,
        },
        Step {
            name: "shift-down extends to row 3",
            kind: Both,
            action: ShiftDown,
            selected: &[2, 3, 4],
            active: Some(4),
            events: 1,
        },
        Step {
            name: "shift-up shrinks back to row 2",
            kind: Both,
            action: ShiftUp,
            selected: &[2, 3],
            active: Some(3),
            events: 1,
        },
        Step {
            name: "down moves active without changing selection",
            kind: Both,
            action: Down,
            selected: &[2, 3],
            active: Some(4),
            events: 0,
        },
        Step {
            name: "replace removes anchor id 2 and selected id 2",
            kind: Both,
            action: ReplaceRows(&[1, 3, 4, 5]),
            selected: &[3],
            active: Some(4),
            events: 1,
        },
        Step {
            name: "shift-up falls back to active id 4 after anchor removal",
            kind: Both,
            action: ShiftUp,
            selected: &[3, 4],
            active: Some(3),
            events: 1,
        },
        Step {
            name: "replace removes active and anchor id 3",
            kind: Both,
            action: ReplaceRows(&[1, 4, 5]),
            selected: &[4],
            active: Some(4),
            events: 1,
        },
        Step {
            name: "space toggles active id 4 off while leaving it as anchor",
            kind: Both,
            action: Space,
            selected: &[],
            active: Some(4),
            events: 1,
        },
        Step {
            name: "replace removes unselected anchor id 4 without emitting selection event",
            kind: Both,
            action: ReplaceRows(&[1, 2, 5]),
            selected: &[],
            active: Some(2),
            events: 0,
        },
        Step {
            name: "shift-down after unselected anchor removal uses new active id 2",
            kind: Both,
            action: ShiftDown,
            selected: &[2, 5],
            active: Some(5),
            events: 1,
        },
        Step {
            name: "select all selects remaining rows",
            kind: Both,
            action: SelectAll,
            selected: &[1, 2, 5],
            active: Some(5),
            events: 1,
        },
        Step {
            name: "select all again is silent",
            kind: Both,
            action: SelectAll,
            selected: &[1, 2, 5],
            active: Some(5),
            events: 0,
        },
        Step {
            name: "replace restores all five rows",
            kind: Both,
            action: ReplaceRows(INITIAL_IDS),
            selected: &[1, 2, 5],
            active: Some(5),
            events: 0,
        },
        Step {
            name: "click row 0 before platform-specific steps",
            kind: Both,
            action: Click(0),
            selected: &[1],
            active: Some(1),
            events: 1,
        },
        Step {
            name: "shift-up at first row stays on row 0 without emitting",
            kind: Both,
            action: ShiftUp,
            selected: &[1],
            active: Some(1),
            events: 0,
        },
        // Difference: only DataTable has columns; shift-right/shift-left move active column without changing selection.
        Step {
            name: "table shift-right moves column without changing selection",
            kind: TableOnly,
            action: ShiftRight,
            selected: &[1],
            active: Some(1),
            events: 0,
        },
        Step {
            name: "table shift-left returns column without changing selection",
            kind: TableOnly,
            action: ShiftLeft,
            selected: &[1],
            active: Some(1),
            events: 0,
        },
        // Difference: only DataTable has sorting. Ranks: 1->30, 2->10, 3->50, 4->20, 5->40.
        // Ascending order is [2, 4, 1, 5, 3], so shift-down from id 1 selects {1, 5}.
        Step {
            name: "table sort ascending keeps selection by id",
            kind: TableOnly,
            action: CycleSortRank,
            selected: &[1],
            active: Some(1),
            events: 0,
        },
        Step {
            name: "table shift-down follows ascending sort order",
            kind: TableOnly,
            action: ShiftDown,
            selected: &[1, 5],
            active: Some(5),
            events: 1,
        },
        // Descending order is [3, 5, 1, 4, 2].
        Step {
            name: "table sort descending keeps selection by id",
            kind: TableOnly,
            action: CycleSortRank,
            selected: &[1, 5],
            active: Some(5),
            events: 0,
        },
        Step {
            name: "table shift-up follows descending sort order",
            kind: TableOnly,
            action: ShiftUp,
            selected: &[1, 3, 5],
            active: Some(3),
            events: 1,
        },
        // Back to unsorted [1, 2, 3, 4, 5].
        Step {
            name: "table sort none restores snapshot order",
            kind: TableOnly,
            action: CycleSortRank,
            selected: &[1, 3, 5],
            active: Some(3),
            events: 0,
        },
        // Difference: only TreeView binds shift-end and shift-home; DataTable has no bindings for them.
        Step {
            name: "tree shift-end extends to last row",
            kind: TreeOnly,
            action: ShiftEnd,
            selected: &[1, 2, 3, 4, 5],
            active: Some(5),
            events: 1,
        },
        Step {
            name: "tree shift-home collapses back to anchor id 1",
            kind: TreeOnly,
            action: ShiftHome,
            selected: &[1],
            active: Some(1),
            events: 1,
        },
    ]
}

fn table_selector(index: usize) -> &'static str {
    [
        "table/cell/0/name",
        "table/cell/1/name",
        "table/cell/2/name",
        "table/cell/3/name",
        "table/cell/4/name",
    ][index]
}

fn run_table_action(visual: &mut VisualTestContext, table: &Entity<Table>, action: &Action) {
    match action {
        Action::CheckState => {}
        Action::Click(index) => table_support::click(visual, table_selector(*index), NONE),
        Action::ShiftClick(index) => table_support::click(visual, table_selector(*index), SHIFT),
        Action::ToggleClick(index) => table_support::click(visual, table_selector(*index), TOGGLE),
        Action::ShiftDown => table_support::press_key(visual, "shift-down"),
        Action::ShiftUp => table_support::press_key(visual, "shift-up"),
        Action::Down => table_support::press_key(visual, "down"),
        Action::Space => table_support::press_key(visual, "space"),
        Action::SelectAll => table_support::press_key(visual, SELECT_ALL),
        Action::ShiftLeft => table_support::press_key(visual, "shift-left"),
        Action::ShiftRight => table_support::press_key(visual, "shift-right"),
        Action::ReplaceRows(ids) => {
            visual.update(|_, cx| {
                table.update(cx, |table, cx| table.set_rows(table_rows(ids), cx).unwrap())
            });
            table_support::draw(visual);
        }
        Action::CycleSortRank => {
            visual
                .update(|_, cx| table.update(cx, |table, cx| table.cycle_sort(&"rank".into(), cx)));
            table_support::draw(visual);
        }
        Action::ShiftHome | Action::ShiftEnd => unreachable!("table does not bind this key"),
    }
}

fn run_tree_action(visual: &mut VisualTestContext, tree: &Entity<Tree>, action: &Action) {
    match action {
        Action::CheckState => {}
        Action::Click(index) => tree_support::click(visual, *index, NONE),
        Action::ShiftClick(index) => tree_support::click(visual, *index, SHIFT),
        Action::ToggleClick(index) => tree_support::click(visual, *index, TOGGLE),
        Action::ShiftDown => tree_support::press_key(visual, "shift-down"),
        Action::ShiftUp => tree_support::press_key(visual, "shift-up"),
        Action::Down => tree_support::press_key(visual, "down"),
        Action::Space => tree_support::press_key(visual, "space"),
        Action::SelectAll => tree_support::press_key(visual, SELECT_ALL),
        Action::ShiftHome => tree_support::press_key(visual, "shift-home"),
        Action::ShiftEnd => tree_support::press_key(visual, "shift-end"),
        Action::ReplaceRows(ids) => {
            visual.update(|_, cx| {
                tree.update(cx, |tree, cx| tree.set_roots(tree_nodes(ids), cx).unwrap())
            });
            tree_support::draw(visual);
        }
        Action::ShiftLeft | Action::ShiftRight | Action::CycleSortRank => {
            unreachable!("tree does not have this action")
        }
    }
}

#[gpui::test]
fn table_and_tree_follow_the_same_row_selection_table(cx: &mut TestAppContext) {
    let table_events = Rc::new(RefCell::new(0usize));
    let (table, _table_sub) = cx.update(|cx| {
        yard_ui::init(cx);
        let table = cx.new(|cx| {
            DataTable::new(
                "table",
                "Records",
                table_rows(INITIAL_IDS),
                |row| row.id,
                table_columns(),
                SelectionMode::Multiple,
                cx,
            )
            .unwrap()
        });
        let count = table_events.clone();
        let sub = cx.subscribe(&table, move |_, _: &TableSelectionChanged<u64>, _| {
            *count.borrow_mut() += 1;
        });
        (table, sub)
    });
    let mut table_visual = table_support::open(cx, 600., 260., {
        let table = table.clone();
        move |_, _| table.clone().into_any_element()
    });
    table_support::draw(&mut table_visual);

    let mut tree_app = cx.new_app();
    let tree_events = Rc::new(RefCell::new(0usize));
    let (tree, _tree_sub) = tree_app.update(|cx| {
        yard_ui::init(cx);
        let tree = cx.new(|cx| {
            TreeView::new("tree", tree_nodes(INITIAL_IDS), cx)
                .unwrap()
                .with_selection_mode(TreeSelectionMode::Multiple)
        });
        let count = tree_events.clone();
        let sub = cx.subscribe(&tree, move |_, event: &TreeViewEvent<u64>, _| {
            if matches!(event, TreeViewEvent::SelectionChanged { .. }) {
                *count.borrow_mut() += 1;
            }
        });
        (tree, sub)
    });
    let mut tree_visual = tree_support::open(&mut tree_app, 320., 260., {
        let tree = tree.clone();
        move |_, _| tree.clone().into_any_element()
    });
    tree_support::draw(&mut tree_visual);

    for step in steps() {
        let expected_selected = set(step.selected);
        match step.kind {
            Kind::Both => {
                *table_events.borrow_mut() = 0;
                *tree_events.borrow_mut() = 0;

                run_table_action(&mut table_visual, &table, &step.action);
                run_tree_action(&mut tree_visual, &tree, &step.action);

                table_visual.read(|cx| {
                    let table = table.read(cx);
                    assert_eq!(
                        table.selected_rows(),
                        &expected_selected,
                        "table selected mismatch at: {}",
                        step.name
                    );
                    assert_eq!(
                        table.active_cell().and_then(|(row, _)| *row),
                        step.active,
                        "table active mismatch at: {}",
                        step.name
                    );
                });
                assert_eq!(
                    *table_events.borrow(),
                    step.events,
                    "table event count mismatch at: {}",
                    step.name
                );

                tree_visual.read(|cx| {
                    let tree = tree.read(cx);
                    assert_eq!(
                        tree.selected_ids(),
                        &expected_selected,
                        "tree selected mismatch at: {}",
                        step.name
                    );
                    assert_eq!(
                        tree.active_id().copied(),
                        step.active,
                        "tree active mismatch at: {}",
                        step.name
                    );
                });
                assert_eq!(
                    *tree_events.borrow(),
                    step.events,
                    "tree event count mismatch at: {}",
                    step.name
                );
            }
            Kind::TableOnly => {
                *table_events.borrow_mut() = 0;
                run_table_action(&mut table_visual, &table, &step.action);
                table_visual.read(|cx| {
                    let table = table.read(cx);
                    assert_eq!(
                        table.selected_rows(),
                        &expected_selected,
                        "table selected mismatch at: {}",
                        step.name
                    );
                    assert_eq!(
                        table.active_cell().and_then(|(row, _)| *row),
                        step.active,
                        "table active mismatch at: {}",
                        step.name
                    );
                });
                assert_eq!(
                    *table_events.borrow(),
                    step.events,
                    "table event count mismatch at: {}",
                    step.name
                );
            }
            Kind::TreeOnly => {
                *tree_events.borrow_mut() = 0;
                run_tree_action(&mut tree_visual, &tree, &step.action);
                tree_visual.read(|cx| {
                    let tree = tree.read(cx);
                    assert_eq!(
                        tree.selected_ids(),
                        &expected_selected,
                        "tree selected mismatch at: {}",
                        step.name
                    );
                    assert_eq!(
                        tree.active_id().copied(),
                        step.active,
                        "tree active mismatch at: {}",
                        step.name
                    );
                });
                assert_eq!(
                    *tree_events.borrow(),
                    step.events,
                    "tree event count mismatch at: {}",
                    step.name
                );
            }
        }
    }
}
