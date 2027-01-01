#[path = "support/data_table.rs"]
mod support;

use gpui::{
    ClipboardItem, Entity, Focusable, IntoElement, Keystroke, ParentElement, ScrollDelta,
    ScrollEvent, TestAppContext, VisualTestContext, accesskit::Role, div, point, px,
};
use support::{
    COPY_KEY, Row, bounds, click, columns, create, draw, open_with_menu, press_key, right_click,
    rows,
};
use yard_ui::{
    Column, DataTable, Menu, SelectionMode, Space,
    TableSelectionGesture::{Replace, Toggle},
};

fn clipboard(visual: &VisualTestContext) -> Option<String> {
    visual.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

fn seed_clipboard(visual: &mut VisualTestContext) {
    visual.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("previous clipboard".into()))
    });
}

fn assert_copy_item(visual: &mut VisualTestContext, label: &str, disabled: bool) {
    let (_, menu, items) = visual
        .update(|window, cx| Menu::a11y_nodes(window, cx))
        .expect("table context menu should be open");
    assert_eq!(menu.role(), Role::Menu);
    assert_eq!(items.len(), 1);
    let item = &items[0].1;
    assert_eq!(item.role(), Role::MenuItem);
    assert_eq!(item.label(), Some(label));
    assert_eq!(item.is_disabled(), disabled);
}

fn assert_table_restored(
    visual: &mut VisualTestContext,
    table: &Entity<DataTable<Row, u64>>,
    row: u64,
    column: &str,
) {
    visual.update(|window, cx| {
        assert!(Menu::a11y_nodes(window, cx).is_none());
        let table = table.read(cx);
        assert!(table.focus_handle(cx).is_focused(window));
        let (active_row, active_column) = table.active_cell().expect("active cell");
        assert_eq!(*active_row, Some(row));
        assert_eq!(active_column.as_ref(), column);
    });
}

fn init(cx: &mut gpui::App) {
    yard_settings::init(cx);
    yard_i18n::init(cx);
    yard_ui::init(cx);
    yard_i18n::set_system_locale_for_tests(cx, Some("en"));
}

#[gpui::test]
fn key_and_menu_copy_exact_formatter_tsv_in_display_order(cx: &mut TestAppContext) {
    let table = cx.update(|cx| {
        init(cx);
        let mut data = rows(100);
        data[99].name = "a\tb".into();
        data[30].name = "CR\rLF\n\"quotes\"".into();
        data[9].name = "CR only\r".into();
        data[79].name = "quote \"only\"".into();
        data[61].name = "LF only\n".into();
        data[0].name = "Tiếng Việt 🐈".into();
        let mut schema = columns();
        schema[0] = Column::new("name", "Name", |row: &Row| &row.name)
            .formatter(|name| name.clone().into())
            .renderer(|_, _, _| div().child("different renderer text").into_any_element())
            .width(Space::S48, 4., 2.)
            .erase();
        schema.push(
            Column::new("empty", "Always empty", |row: &Row| &row.name)
                .formatter(|_| "".into())
                .width(Space::S48, 4., 2.)
                .erase(),
        );
        create("table", data, schema, SelectionMode::Multiple, cx)
    });
    let mut visual = open_with_menu(cx, table.clone(), 540., 270.);
    draw(&mut visual);
    visual.update(|window, cx| {
        table.read(cx).focus_handle(cx).focus(window, cx);
        table.update(cx, |table, cx| {
            table.cycle_sort(&"count".into(), cx);
            table.cycle_sort(&"count".into(), cx);
            for (id, gesture) in [
                (10000, Replace),
                (10030, Toggle),
                (10009, Toggle),
                (10079, Toggle),
                (10061, Toggle),
                (10099, Toggle),
            ] {
                table.select_cell(&id, &"count".into(), gesture, cx);
            }
            table.scroll_to_row(0, cx);
        });
    });
    draw(&mut visual);
    bounds(&mut visual, "table/cell/0/count");
    for offscreen in [
        "table/row/20",
        "table/row/38",
        "table/row/69",
        "table/row/90",
        "table/row/99",
    ] {
        assert!(
            visual.debug_bounds(offscreen).is_none(),
            "{offscreen} must be virtualized"
        );
    }

    let tsv = concat!(
        "\"a\tb\"\t99\tPending\t\n",
        "\"quote \"\"only\"\"\"\t79\tPending\t\n",
        "\"LF only\n\"\t61\tPending\t\n",
        "\"CR\rLF\n\"\"quotes\"\"\"\t30\tReady\t\n",
        "\"CR only\r\"\t9\tPending\t\n",
        "Tiếng Việt 🐈\t0\tReady\t",
    );
    seed_clipboard(&mut visual);
    press_key(&mut visual, COPY_KEY);
    assert_eq!(clipboard(&visual).as_deref(), Some(tsv));

    seed_clipboard(&mut visual);
    press_key(&mut visual, "shift-f10");
    assert_copy_item(&mut visual, "Copy", false);
    click(&mut visual, "menu-row-0", Default::default());
    assert_eq!(clipboard(&visual).as_deref(), Some(tsv));
    assert_table_restored(&mut visual, &table, 10099, "count");
}

#[gpui::test]
fn copy_without_selection_is_disabled_and_preserves_the_clipboard(cx: &mut TestAppContext) {
    let table = cx.update(|cx| {
        init(cx);
        create("table", rows(3), columns(), SelectionMode::Multiple, cx)
    });
    let mut visual = open_with_menu(cx, table.clone(), 720., 320.);
    draw(&mut visual);
    visual.update(|window, cx| table.read(cx).focus_handle(cx).focus(window, cx));
    draw(&mut visual);
    seed_clipboard(&mut visual);
    press_key(&mut visual, COPY_KEY);
    assert_eq!(clipboard(&visual).as_deref(), Some("previous clipboard"));

    press_key(&mut visual, "shift-f10");
    assert_copy_item(&mut visual, "Copy", true);
    press_key(&mut visual, "enter");
    click(&mut visual, "menu-row-0", Default::default());
    assert_copy_item(&mut visual, "Copy", true);
    assert_eq!(clipboard(&visual).as_deref(), Some("previous clipboard"));
    press_key(&mut visual, "escape");
    assert_table_restored(&mut visual, &table, 10000, "name");
    visual.read(|cx| assert!(table.read(cx).selected_rows().is_empty()));
}

#[gpui::test]
fn context_menu_uses_row_selection_active_cell_and_shared_locale(cx: &mut TestAppContext) {
    let table = cx.update(|cx| {
        init(cx);
        create("table", rows(5), columns(), SelectionMode::Multiple, cx)
    });
    let mut visual = open_with_menu(cx, table.clone(), 820., 420.);
    draw(&mut visual);
    click(&mut visual, "table/cell/0/count", Default::default());
    press_key(&mut visual, "shift-down");
    right_click(&mut visual, "table/cell/1/count");
    assert_copy_item(&mut visual, "Copy", false);
    visual.update(|window, cx| {
        assert!(!table.read(cx).focus_handle(cx).is_focused(window));
        assert_eq!(
            table.read(cx).selected_rows(),
            &[10000, 10001].into_iter().collect()
        );
    });
    press_key(&mut visual, "escape");
    assert_table_restored(&mut visual, &table, 10001, "count");

    right_click(&mut visual, "table/cell/3/count");
    assert_copy_item(&mut visual, "Copy", false);
    visual.read(|cx| {
        assert_eq!(
            table.read(cx).selected_rows(),
            &[10003].into_iter().collect()
        )
    });
    press_key(&mut visual, "down");
    press_key(&mut visual, "enter");
    assert_eq!(clipboard(&visual).as_deref(), Some("Record 3\t3\tPending"));
    assert_table_restored(&mut visual, &table, 10003, "count");

    visual.update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some("vi")));
    draw(&mut visual);
    let cell = bounds(&mut visual, "table/cell/3/count");
    let keys = ["shift-f10", "menu"];
    for key in keys
        .into_iter()
        .take(if cfg!(target_os = "macos") { 1 } else { 2 })
    {
        press_key(&mut visual, key);
        assert_copy_item(&mut visual, "Sao chép", false);
        let menu = bounds(&mut visual, "menu-surface");
        assert!(
            (menu.left() - cell.left()).abs() <= px(8.),
            "cell={cell:?}, menu={menu:?}"
        );
        assert!(
            (menu.top() - cell.bottom()).abs() <= px(8.),
            "cell={cell:?}, menu={menu:?}"
        );
        press_key(&mut visual, "escape");
        assert_table_restored(&mut visual, &table, 10003, "count");
    }
}

#[gpui::test]
fn copy_menu_item_exposes_the_bound_keyboard_shortcut(cx: &mut TestAppContext) {
    let table = cx.update(|cx| {
        init(cx);
        create("table", rows(3), columns(), SelectionMode::Single, cx)
    });
    let mut visual = open_with_menu(cx, table, 720., 320.);
    draw(&mut visual);
    click(&mut visual, "table/cell/0/name", Default::default());
    press_key(&mut visual, "shift-f10");
    let (_, _, items) = visual
        .update(|window, cx| Menu::a11y_nodes(window, cx))
        .expect("Copy menu is open");
    let os = visual.read(|cx| cx.platform_info().os);
    let hint = Keystroke::parse_with_os(COPY_KEY, os)
        .unwrap()
        .display(os)
        .to_string();
    assert_eq!(items[0].1.keyboard_shortcut(), Some(hint.as_str()));
}

#[gpui::test]
fn keyboard_context_menu_reveals_a_vertically_hidden_cell(cx: &mut TestAppContext) {
    assert_keyboard_menu_reveals_cell(cx, ScrollAxis::Vertical);
}

#[gpui::test]
fn keyboard_context_menu_reveals_a_horizontally_hidden_cell(cx: &mut TestAppContext) {
    assert_keyboard_menu_reveals_cell(cx, ScrollAxis::Horizontal);
}

#[derive(Clone, Copy)]
enum ScrollAxis {
    Vertical,
    Horizontal,
}

fn assert_keyboard_menu_reveals_cell(cx: &mut TestAppContext, axis: ScrollAxis) {
    let table = cx.update(|cx| {
        init(cx);
        create("table", rows(100), columns(), SelectionMode::Single, cx)
    });
    let mut visual = open_with_menu(cx, table.clone(), 320., 320.);
    draw(&mut visual);
    let active = "table/cell/0/name";
    click(&mut visual, active, Default::default());

    let keys: &[&str] = if cfg!(target_os = "macos") {
        &["shift-f10"]
    } else {
        &["shift-f10", "menu"]
    };
    for &key in keys {
        let body = bounds(&mut visual, "table/body");
        match axis {
            ScrollAxis::Vertical => {
                visual.update(|_, cx| table.update(cx, |table, cx| table.scroll_to_row(99, cx)));
            }
            ScrollAxis::Horizontal => {
                visual.simulate_event(ScrollEvent {
                    position: body.center(),
                    delta: ScrollDelta::Pixels(point(px(-2000.), px(0.))),
                    ..Default::default()
                });
            }
        }
        draw(&mut visual);
        let hidden = visual.debug_bounds(active);
        match axis {
            ScrollAxis::Vertical => {
                assert!(hidden.is_none_or(|cell| cell.bottom() <= body.top()));
            }
            ScrollAxis::Horizontal => {
                assert!(
                    hidden.is_some_and(|cell| cell.right() <= body.left()),
                    "{hidden:?} in {body:?}"
                );
            }
        }
        press_key(&mut visual, key);
        let cell = bounds(&mut visual, active);
        assert!(
            cell.left() >= body.left() - px(1.) && cell.right() <= body.right() + px(1.),
            "active cell {cell:?} must be revealed inside {body:?}"
        );
        assert!(cell.top() >= body.top() - px(1.) && cell.bottom() <= body.bottom() + px(1.));
        let menu = bounds(&mut visual, "menu-surface");
        assert!(
            (menu.left() - cell.left()).abs() <= px(8.),
            "cell={cell:?}, menu={menu:?}"
        );
        assert!(
            (menu.top() - cell.bottom()).abs() <= px(8.),
            "cell={cell:?}, menu={menu:?}"
        );
        press_key(&mut visual, "escape");
        assert_table_restored(&mut visual, &table, 10000, "name");
    }
}
