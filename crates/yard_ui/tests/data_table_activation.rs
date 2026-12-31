#[path = "support/data_table.rs"]
mod support;

use gpui::{
    Entity, IntoElement, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, SharedString,
    TestAppContext, VisualTestContext,
};
use std::{cell::RefCell, rc::Rc};
use support::{Row, bounds, click, columns, create, drag, draw, open, press_key, rows};
use yard_ui::{
    DataTable, SelectionMode, TableRowActivated, TableRowActivation, TableSortChanged,
    TableSortDirection::{Ascending, Descending},
};

type Table = DataTable<Row, u64>;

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

fn order(table: &Table) -> Vec<u64> {
    (0..table.rows().len())
        .map(|index| *table.row_id_at(index).unwrap())
        .collect()
}

fn click_count(
    visual: &mut VisualTestContext,
    selector: &'static str,
    modifiers: Modifiers,
    count: usize,
) {
    let position = bounds(visual, selector).center();
    visual.simulate_mouse_move(position, None, modifiers);
    visual.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers,
        click_count: count,
        first_mouse: false,
    });
    visual.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers,
        click_count: count,
    });
    draw(visual);
}

fn double_click(visual: &mut VisualTestContext, selector: &'static str, modifiers: Modifiers) {
    click_count(visual, selector, modifiers, 1);
    click_count(visual, selector, modifiers, 2);
}

#[gpui::test]
fn enter_and_double_click_after_sort_emit_one_activation_with_row_id_and_column(
    cx: &mut TestAppContext,
) {
    let activated = Rc::new(RefCell::new(Vec::new()));
    let (table, _sub) = cx.update(|cx| {
        yard_ui::init(cx);
        let table = create("table", rows(4), columns(), SelectionMode::Multiple, cx);
        let recorded = activated.clone();
        let sub = cx.subscribe(&table, move |_, event: &TableRowActivated<u64>, _| {
            recorded.borrow_mut().push(event.clone());
        });
        (table, sub)
    });
    let mut visual = open_table(cx, table.clone(), 730., 270.);
    draw(&mut visual);

    // Sort descending by count so display order differs from input order.
    click(&mut visual, "table/header/count", Modifiers::default());
    click(&mut visual, "table/header/count", Modifiers::default());
    visual.read(|cx| assert_eq!(order(table.read(cx)), [10003, 10002, 10001, 10000]));

    // Focus display row 0 (id 10003), move active cell to display row 1 (id 10002), column status.
    click(&mut visual, "table/cell/0/count", Modifiers::default());
    press_key(&mut visual, "down");
    press_key(&mut visual, "right");
    activated.borrow_mut().clear();

    press_key(&mut visual, "enter");
    assert_eq!(
        *activated.borrow(),
        vec![TableRowActivated {
            row_id: 10002,
            column_id: SharedString::from("status"),
            via: TableRowActivation::Key,
        }]
    );

    // Double click display row 2 (id 10001), column name: emits once and selects the row.
    activated.borrow_mut().clear();
    double_click(&mut visual, "table/cell/2/name", Modifiers::default());
    assert_eq!(
        *activated.borrow(),
        vec![TableRowActivated {
            row_id: 10001,
            column_id: SharedString::from("name"),
            via: TableRowActivation::DoubleClick,
        }]
    );
    visual.read(|cx| {
        let table = table.read(cx);
        assert_eq!(
            table.active_cell(),
            Some(&(Some(10001), SharedString::from("name")))
        );
        assert_eq!(
            table.selected_rows(),
            &[10001].into_iter().collect(),
            "double click must select the row as a click selects it"
        );
    });
}

#[gpui::test]
fn triple_click_and_modifier_double_click_emit_one_activation(cx: &mut TestAppContext) {
    let activated = Rc::new(RefCell::new(Vec::new()));
    let (table, _sub) = cx.update(|cx| {
        yard_ui::init(cx);
        let table = create("table", rows(4), columns(), SelectionMode::Multiple, cx);
        let recorded = activated.clone();
        let sub = cx.subscribe(&table, move |_, event: &TableRowActivated<u64>, _| {
            recorded.borrow_mut().push(event.clone());
        });
        (table, sub)
    });
    let mut visual = open_table(cx, table.clone(), 730., 270.);
    draw(&mut visual);

    // Triple click emits exactly one DoubleClick activation, not two.
    click_count(&mut visual, "table/cell/1/count", Modifiers::default(), 1);
    click_count(&mut visual, "table/cell/1/count", Modifiers::default(), 2);
    click_count(&mut visual, "table/cell/1/count", Modifiers::default(), 3);
    assert_eq!(
        *activated.borrow(),
        vec![TableRowActivated {
            row_id: 10001,
            column_id: SharedString::from("count"),
            via: TableRowActivation::DoubleClick,
        }]
    );

    // Double click with shift emits one activation.
    activated.borrow_mut().clear();
    click_count(
        &mut visual,
        "table/cell/2/status",
        Modifiers {
            shift: true,
            ..Default::default()
        },
        2,
    );
    assert_eq!(
        *activated.borrow(),
        vec![TableRowActivated {
            row_id: 10002,
            column_id: SharedString::from("status"),
            via: TableRowActivation::DoubleClick,
        }]
    );

    // Double click with the platform modifier emits one activation.
    activated.borrow_mut().clear();
    let platform = Modifiers {
        platform: cfg!(target_os = "macos"),
        control: cfg!(not(target_os = "macos")),
        ..Default::default()
    };
    click_count(&mut visual, "table/cell/0/name", platform, 2);
    assert_eq!(
        *activated.borrow(),
        vec![TableRowActivated {
            row_id: 10000,
            column_id: SharedString::from("name"),
            via: TableRowActivation::DoubleClick,
        }]
    );
}

#[gpui::test]
fn header_and_divider_interactions_and_empty_table_emit_no_activation(cx: &mut TestAppContext) {
    let activated = Rc::new(RefCell::new(Vec::new()));
    let sorts = Rc::new(RefCell::new(Vec::new()));
    let (table, _act_sub, _sort_sub) = cx.update(|cx| {
        yard_ui::init(cx);
        let table = create("table", rows(3), columns(), SelectionMode::Single, cx);
        let recorded = activated.clone();
        let act_sub = cx.subscribe(&table, move |_, event: &TableRowActivated<u64>, _| {
            recorded.borrow_mut().push(event.clone());
        });
        let recorded_sorts = sorts.clone();
        let sort_sub = cx.subscribe(&table, move |_, event: &TableSortChanged, _| {
            recorded_sorts.borrow_mut().push(event.clone());
        });
        (table, act_sub, sort_sub)
    });
    let mut visual = open_table(cx, table.clone(), 730., 270.);
    draw(&mut visual);

    // Move cursor to the header and press enter: cycles sort, emits no activation.
    click(&mut visual, "table/cell/0/count", Modifiers::default());
    press_key(&mut visual, "up");
    visual.read(|cx| {
        assert_eq!(
            table.read(cx).active_cell(),
            Some(&(None, SharedString::from("count")))
        )
    });
    sorts.borrow_mut().clear();
    activated.borrow_mut().clear();

    press_key(&mut visual, "enter");
    visual.read(|cx| assert_eq!(order(table.read(cx)), [10000, 10001, 10002]));
    press_key(&mut visual, "enter");
    visual.read(|cx| assert_eq!(order(table.read(cx)), [10002, 10001, 10000]));
    assert_eq!(
        *sorts.borrow(),
        vec![
            TableSortChanged {
                column_id: SharedString::from("count"),
                direction: Some(Ascending),
            },
            TableSortChanged {
                column_id: SharedString::from("count"),
                direction: Some(Descending),
            },
        ]
    );
    assert!(activated.borrow().is_empty());

    // Double click on a header emits no activation.
    double_click(&mut visual, "table/header/count", Modifiers::default());
    assert!(activated.borrow().is_empty());

    // Drag and double click on a column divider emit no activation.
    drag(&mut visual, "table/divider/name", 40.);
    click_count(&mut visual, "table/divider/name", Modifiers::default(), 2);
    assert!(activated.borrow().is_empty());

    // Empty table emits no activation on enter.
    visual.update(|_, cx| table.update(cx, |table, cx| table.set_rows(vec![], cx).unwrap()));
    draw(&mut visual);
    press_key(&mut visual, "enter");
    assert!(activated.borrow().is_empty());
}
