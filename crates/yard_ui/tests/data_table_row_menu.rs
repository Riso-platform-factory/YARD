#[path = "support/data_table.rs"]
mod support;

use gpui::{
    App, AppContext, Bounds, ClipboardItem, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, Modifiers, MouseButton, ParentElement, Pixels, Point, ScrollDelta, ScrollEvent,
    Styled, Subscription, TestAppContext, VisualTestContext, accesskit::Role, div, point, px,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
};
use support::{
    Row, bounds, click, columns, create, draw, open, open_with_menu, press_key, right_click, rows,
};
use yard_ui::{
    DataTable, Menu, SelectionMode, TableRowActivated, TableSelectionChanged,
    TableSelectionGesture::{Replace, Toggle},
    close_window_overlay, render_menu_overlay, show_context_menu_for_element,
};

type TableEntity = Entity<DataTable<Row, u64>>;
type SelectionEvents = Rc<RefCell<Vec<TableSelectionChanged<u64>>>>;
type ActivationEvents = Rc<RefCell<Vec<TableRowActivated<u64>>>>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct BuilderCall {
    row: u64,
    rows: HashSet<u64>,
    focused: bool,
    active_row: Option<u64>,
    selected: HashSet<u64>,
}

type Calls = Rc<RefCell<Vec<BuilderCall>>>;

fn init(cx: &mut App) {
    yard_settings::init(cx);
    yard_i18n::init(cx);
    yard_ui::init(cx);
    yard_i18n::set_system_locale_for_tests(cx, Some("en"));
}

fn set_of(ids: impl IntoIterator<Item = u64>) -> HashSet<u64> {
    ids.into_iter().collect()
}

fn open_keys() -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        &["shift-f10"]
    } else {
        &["shift-f10", "menu"]
    }
}

fn clipboard(visual: &VisualTestContext) -> Option<String> {
    visual.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

fn seed_clipboard(visual: &mut VisualTestContext) {
    visual.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("previous clipboard".into()))
    });
}

fn subscribe(
    cx: &mut TestAppContext,
    table: &TableEntity,
) -> (SelectionEvents, ActivationEvents, [Subscription; 2]) {
    cx.update(|cx| {
        let selection: SelectionEvents = Rc::default();
        let activation: ActivationEvents = Rc::default();
        let sel = selection.clone();
        let act = activation.clone();
        let sub_sel = cx.subscribe(table, move |_, event: &TableSelectionChanged<u64>, _| {
            sel.borrow_mut().push(event.clone());
        });
        let sub_act = cx.subscribe(table, move |_, event: &TableRowActivated<u64>, _| {
            act.borrow_mut().push(event.clone());
        });
        (selection, activation, [sub_sel, sub_act])
    })
}

fn table_with_appended_menu(
    cx: &mut TestAppContext,
    data: Vec<Row>,
    mode: SelectionMode,
) -> (
    TableEntity,
    Calls,
    SelectionEvents,
    ActivationEvents,
    [Subscription; 2],
) {
    let calls: Calls = Rc::default();
    let recorded = calls.clone();
    let table = cx.update(|cx| {
        init(cx);
        cx.new(|cx| {
            let weak = cx.weak_entity();
            DataTable::new("table", "Records", data, |row| row.id, columns(), mode, cx)
                .unwrap()
                .with_row_menu(move |menu, target, window, cx| {
                    let entity = weak.upgrade().expect("table still alive");
                    let snapshot = {
                        let table = entity.read(cx);
                        BuilderCall {
                            row: target.row,
                            rows: target.rows.iter().copied().collect(),
                            focused: table.focus_handle(cx).is_focused(window),
                            active_row: table.active_cell().and_then(|(row, _)| *row),
                            selected: table.selected_rows().clone(),
                        }
                    };
                    recorded.borrow_mut().push(snapshot);
                    menu.separator().entry("Inspect", |_, _| {})
                })
        })
    });
    let (selection, activation, subs) = subscribe(cx, &table);
    (table, calls, selection, activation, subs)
}

fn menu_items(visual: &mut VisualTestContext) -> Vec<(Role, Option<String>, bool)> {
    let (_, menu, items) = visual
        .update(|window, cx| Menu::a11y_nodes(window, cx))
        .expect("table context menu should be open");
    assert_eq!(menu.role(), Role::Menu);
    items
        .into_iter()
        .map(|(_, node)| {
            (
                node.role(),
                node.label().map(str::to_owned),
                node.is_disabled(),
            )
        })
        .collect()
}

fn assert_menu_closed(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        assert!(
            Menu::a11y_nodes(window, cx).is_none(),
            "menu should stay closed"
        );
    });
    assert!(
        visual.debug_bounds("menu-surface").is_none(),
        "menu surface should not be rendered"
    );
}

fn assert_menu_at_pointer(visual: &mut VisualTestContext, pointer: Point<Pixels>) {
    let menu = bounds(visual, "menu-surface");
    assert!(
        (menu.left() - pointer.x).abs() <= px(8.),
        "pointer={pointer:?}, menu={menu:?}"
    );
    assert!(
        (menu.top() - pointer.y).abs() <= px(8.),
        "pointer={pointer:?}, menu={menu:?}"
    );
}

fn assert_menu_at_cell(visual: &mut VisualTestContext, cell: Bounds<Pixels>) {
    let menu = bounds(visual, "menu-surface");
    assert!(
        (menu.left() - cell.left()).abs() <= px(8.),
        "cell={cell:?}, menu={menu:?}"
    );
    assert!(
        (menu.top() - cell.bottom()).abs() <= px(8.),
        "cell={cell:?}, menu={menu:?}"
    );
}

fn open_via_a11y(visual: &mut VisualTestContext, table: &TableEntity) {
    visual.update(|window, cx| {
        let focus = table.read(cx).focus_handle(cx);
        show_context_menu_for_element(&focus, window, cx);
    });
    draw(visual);
}

fn is_focused(visual: &mut VisualTestContext, table: &TableEntity) -> bool {
    visual.update(|window, cx| table.read(cx).focus_handle(cx).is_focused(window))
}

#[cfg(target_os = "macos")]
fn ctrl_click(visual: &mut VisualTestContext, selector: &'static str) {
    let position = bounds(visual, selector).center();
    let modifiers = Modifiers {
        control: true,
        ..Modifiers::default()
    };
    visual.simulate_mouse_move(position, None, modifiers);
    visual.simulate_mouse_down(position, MouseButton::Left, modifiers);
    visual.simulate_mouse_up(position, MouseButton::Left, modifiers);
    draw(visual);
}

#[gpui::test]
fn pointer_right_click_passes_copy_menu_focuses_updates_selection_and_opens_at_pointer(
    cx: &mut TestAppContext,
) {
    let (table, calls, selection, activation, _subs) =
        table_with_appended_menu(cx, rows(5), SelectionMode::Multiple);
    let mut visual = open_with_menu(cx, table.clone(), 820., 420.);
    draw(&mut visual);

    let pointer = bounds(&mut visual, "table/cell/2/count").center();
    right_click(&mut visual, "table/cell/2/count");

    assert_eq!(
        menu_items(&mut visual),
        vec![
            (Role::MenuItem, Some("Copy".into()), false),
            (Role::Splitter, None, false),
            (Role::MenuItem, Some("Inspect".into()), false),
        ]
    );
    assert_menu_at_pointer(&mut visual, pointer);
    assert!(!is_focused(&mut visual, &table));
    visual.read(|cx| {
        let table = table.read(cx);
        let (row, column) = table.active_cell().expect("active cell");
        assert_eq!(*row, Some(10002));
        assert_eq!(column.as_ref(), "count");
        assert_eq!(table.selected_rows(), &set_of([10002]));
    });
    assert_eq!(
        calls.borrow().as_slice(),
        &[BuilderCall {
            row: 10002,
            rows: set_of([10002]),
            focused: true,
            active_row: Some(10002),
            selected: set_of([10002]),
        }]
    );
    assert_eq!(
        selection.borrow().as_slice(),
        &[TableSelectionChanged {
            selected_ids: set_of([10002]),
            active_id: Some(10002),
        }]
    );
    assert!(activation.borrow().is_empty());

    press_key(&mut visual, "escape");
    assert!(is_focused(&mut visual, &table));

    #[cfg(target_os = "macos")]
    {
        calls.borrow_mut().clear();
        selection.borrow_mut().clear();
        activation.borrow_mut().clear();
        let ctrl_pos = bounds(&mut visual, "table/cell/3/name").center();
        ctrl_click(&mut visual, "table/cell/3/name");
        assert_eq!(
            menu_items(&mut visual),
            vec![
                (Role::MenuItem, Some("Copy".into()), false),
                (Role::Splitter, None, false),
                (Role::MenuItem, Some("Inspect".into()), false),
            ]
        );
        assert_menu_at_pointer(&mut visual, ctrl_pos);
        assert_eq!(
            calls.borrow().as_slice(),
            &[BuilderCall {
                row: 10003,
                rows: set_of([10003]),
                focused: true,
                active_row: Some(10003),
                selected: set_of([10003]),
            }]
        );
        assert!(activation.borrow().is_empty());
    }
}

#[gpui::test]
fn builder_can_omit_copy_item_from_menu(cx: &mut TestAppContext) {
    let calls: Calls = Rc::default();
    let recorded = calls.clone();
    let table = cx.update(|cx| {
        init(cx);
        cx.new(|cx| {
            let weak = cx.weak_entity();
            DataTable::new(
                "table",
                "Records",
                rows(4),
                |row| row.id,
                columns(),
                SelectionMode::Multiple,
                cx,
            )
            .unwrap()
            .with_row_menu(move |_menu, target, window, cx| {
                let entity = weak.upgrade().expect("table still alive");
                let table = entity.read(cx);
                recorded.borrow_mut().push(BuilderCall {
                    row: target.row,
                    rows: target.rows.iter().copied().collect(),
                    focused: table.focus_handle(cx).is_focused(window),
                    active_row: table.active_cell().and_then(|(row, _)| *row),
                    selected: table.selected_rows().clone(),
                });
                Menu::new("custom-row-menu").entry("Only mine", |_, _| {})
            })
        })
    });
    let mut visual = open_with_menu(cx, table.clone(), 820., 420.);
    draw(&mut visual);

    right_click(&mut visual, "table/cell/1/name");
    assert_eq!(
        menu_items(&mut visual),
        vec![(Role::MenuItem, Some("Only mine".into()), false)]
    );
    assert_eq!(calls.borrow().len(), 1);
    assert_eq!(calls.borrow()[0].row, 10001);
    assert_eq!(calls.borrow()[0].rows, set_of([10001]));

    press_key(&mut visual, "escape");
    press_key(&mut visual, "down");
    calls.borrow_mut().clear();
    press_key(&mut visual, "shift-f10");
    assert_eq!(
        menu_items(&mut visual),
        vec![(Role::MenuItem, Some("Only mine".into()), false)]
    );
    assert_eq!(calls.borrow().len(), 1);
    assert_eq!(calls.borrow()[0].row, 10002);
    assert_eq!(calls.borrow()[0].rows, set_of([10002]));
}

#[gpui::test]
fn pointer_open_inside_and_outside_multi_selection_preserves_or_replaces(cx: &mut TestAppContext) {
    let (table, calls, selection, _activation, _subs) =
        table_with_appended_menu(cx, rows(5), SelectionMode::Multiple);
    let mut visual = open_with_menu(cx, table.clone(), 820., 420.);
    draw(&mut visual);

    visual.update(|_, cx| {
        table.update(cx, |table, cx| {
            table.select_cell(&10000, &"name".into(), Replace, cx);
            table.select_cell(&10001, &"name".into(), Toggle, cx);
            table.select_cell(&10002, &"name".into(), Toggle, cx);
        });
    });
    draw(&mut visual);
    calls.borrow_mut().clear();
    selection.borrow_mut().clear();

    // Right-click inside multi-selection.
    right_click(&mut visual, "table/cell/1/count");
    assert_eq!(
        menu_items(&mut visual),
        vec![
            (Role::MenuItem, Some("Copy".into()), false),
            (Role::Splitter, None, false),
            (Role::MenuItem, Some("Inspect".into()), false),
        ]
    );
    visual.read(|cx| {
        let table = table.read(cx);
        assert_eq!(table.selected_rows(), &set_of([10000, 10001, 10002]));
        let (row, col) = table.active_cell().expect("active cell");
        assert_eq!(*row, Some(10001));
        assert_eq!(col.as_ref(), "count");
    });
    assert!(selection.borrow().is_empty());
    assert_eq!(
        calls.borrow().as_slice(),
        &[BuilderCall {
            row: 10001,
            rows: set_of([10000, 10001, 10002]),
            focused: true,
            active_row: Some(10001),
            selected: set_of([10000, 10001, 10002]),
        }]
    );

    press_key(&mut visual, "escape");
    calls.borrow_mut().clear();
    selection.borrow_mut().clear();

    // Right-click outside multi-selection.
    right_click(&mut visual, "table/cell/4/status");
    visual.read(|cx| {
        let table = table.read(cx);
        assert_eq!(table.selected_rows(), &set_of([10004]));
        let (row, col) = table.active_cell().expect("active cell");
        assert_eq!(*row, Some(10004));
        assert_eq!(col.as_ref(), "status");
    });
    assert_eq!(
        selection.borrow().as_slice(),
        &[TableSelectionChanged {
            selected_ids: set_of([10004]),
            active_id: Some(10004),
        }]
    );
    assert_eq!(
        calls.borrow().as_slice(),
        &[BuilderCall {
            row: 10004,
            rows: set_of([10004]),
            focused: true,
            active_row: Some(10004),
            selected: set_of([10004]),
        }]
    );

    // Single selection mode always replaces.
    let mut single_app = cx.new_app();
    let (single, single_calls, _, _, _single_subs) =
        table_with_appended_menu(&mut single_app, rows(4), SelectionMode::Single);
    let mut single_visual = open_with_menu(&mut single_app, single.clone(), 820., 420.);
    draw(&mut single_visual);
    right_click(&mut single_visual, "table/cell/0/name");
    press_key(&mut single_visual, "escape");
    single_calls.borrow_mut().clear();
    right_click(&mut single_visual, "table/cell/2/name");
    assert_eq!(
        single_visual.read(|cx| single.read(cx).selected_rows().clone()),
        set_of([10002])
    );
    assert_eq!(single_calls.borrow().len(), 1);
    assert_eq!(single_calls.borrow()[0].row, 10002);
    assert_eq!(single_calls.borrow()[0].rows, set_of([10002]));
}

#[gpui::test]
fn pointer_open_keeps_scroll_offset_for_fully_visible_row_and_does_not_activate(
    cx: &mut TestAppContext,
) {
    let (table, calls, _selection, activation, _subs) =
        table_with_appended_menu(cx, rows(100), SelectionMode::Multiple);
    let mut visual = open_with_menu(cx, table.clone(), 820., 320.);
    draw(&mut visual);
    visual.update(|_, cx| table.update(cx, |table, cx| table.scroll_to_row(30, cx)));
    draw(&mut visual);

    let before = bounds(&mut visual, "table/row/30");
    right_click(&mut visual, "table/cell/30/name");
    let after = bounds(&mut visual, "table/row/30");
    assert_eq!(before, after);
    assert_eq!(calls.borrow().len(), 1);
    assert!(activation.borrow().is_empty());
}

#[gpui::test]
fn keyboard_and_a11y_open_select_row_match_copy_and_position_at_active_cell(
    cx: &mut TestAppContext,
) {
    let (table, calls, selection, _activation, _subs) =
        table_with_appended_menu(cx, rows(5), SelectionMode::Multiple);
    let mut visual = open_with_menu(cx, table.clone(), 820., 420.);
    draw(&mut visual);
    visual.update(|window, cx| table.read(cx).focus_handle(cx).focus(window, cx));
    draw(&mut visual);

    // Initially no row is selected; active cell is (Some(10000), "name").
    let cell0 = bounds(&mut visual, "table/cell/0/name");
    for &key in open_keys() {
        calls.borrow_mut().clear();
        press_key(&mut visual, key);
        assert_eq!(
            menu_items(&mut visual),
            vec![
                (Role::MenuItem, Some("Copy".into()), false),
                (Role::Splitter, None, false),
                (Role::MenuItem, Some("Inspect".into()), false),
            ]
        );
        assert_menu_at_cell(&mut visual, cell0);
        assert_eq!(
            calls.borrow().as_slice(),
            &[BuilderCall {
                row: 10000,
                rows: set_of([10000]),
                focused: true,
                active_row: Some(10000),
                selected: set_of([10000]),
            }]
        );
        seed_clipboard(&mut visual);
        press_key(&mut visual, "enter");
        assert_eq!(clipboard(&visual).as_deref(), Some("Record 0\t0\tReady"));
        assert!(is_focused(&mut visual, &table));
    }
    assert_eq!(
        selection.borrow().as_slice(),
        &[TableSelectionChanged {
            selected_ids: set_of([10000]),
            active_id: Some(10000),
        }]
    );

    // Active row inside multi-selection keeps all selected rows.
    press_key(&mut visual, "shift-down");
    visual.read(|cx| assert_eq!(table.read(cx).selected_rows(), &set_of([10000, 10001])));
    calls.borrow_mut().clear();
    selection.borrow_mut().clear();
    let cell1 = bounds(&mut visual, "table/cell/1/name");
    open_via_a11y(&mut visual, &table);
    assert_menu_at_cell(&mut visual, cell1);
    assert!(selection.borrow().is_empty());
    assert_eq!(
        calls.borrow().as_slice(),
        &[BuilderCall {
            row: 10001,
            rows: set_of([10000, 10001]),
            focused: true,
            active_row: Some(10001),
            selected: set_of([10000, 10001]),
        }]
    );
    press_key(&mut visual, "escape");

    // Toggle row 1 off so active row 10001 is outside selection {10000}.
    press_key(&mut visual, "space");
    visual.read(|cx| assert_eq!(table.read(cx).selected_rows(), &set_of([10000])));
    calls.borrow_mut().clear();
    selection.borrow_mut().clear();
    press_key(&mut visual, "shift-f10");
    assert_eq!(
        calls.borrow().as_slice(),
        &[BuilderCall {
            row: 10001,
            rows: set_of([10001]),
            focused: true,
            active_row: Some(10001),
            selected: set_of([10001]),
        }]
    );
    assert_eq!(
        selection.borrow().as_slice(),
        &[TableSelectionChanged {
            selected_ids: set_of([10001]),
            active_id: Some(10001),
        }]
    );
    seed_clipboard(&mut visual);
    press_key(&mut visual, "enter");
    assert_eq!(clipboard(&visual).as_deref(), Some("Record 1\t1\tPending"));
}

#[gpui::test]
fn keyboard_open_reveals_active_cell_scrolled_out_of_view_with_least_scroll(
    cx: &mut TestAppContext,
) {
    let (table, calls, _selection, _activation, _subs) =
        table_with_appended_menu(cx, rows(100), SelectionMode::Single);
    // Keep the table shorter than the window so a row revealed at the bottom still has room
    // underneath for the context menu.
    let root = cx.update(|cx| cx.focus_handle());
    let rendered = table.clone();
    let mut visual = open(cx, 320., 460., move |window, cx| {
        div()
            .size_full()
            .relative()
            .track_focus(&root)
            .child(div().w(px(320.)).h(px(260.)).child(rendered.clone()))
            .child(render_menu_overlay(&root, window, cx))
            .into_any_element()
    });
    draw(&mut visual);
    let body = bounds(&mut visual, "table/body");

    // Vertically hidden above.
    click(&mut visual, "table/cell/0/name", Modifiers::default());
    visual.update(|_, cx| table.update(cx, |table, cx| table.scroll_to_row(99, cx)));
    draw(&mut visual);
    assert!(
        visual
            .debug_bounds("table/cell/0/name")
            .is_none_or(|cell| cell.bottom() <= body.top())
    );
    for &key in open_keys() {
        calls.borrow_mut().clear();
        press_key(&mut visual, key);
        let cell = bounds(&mut visual, "table/cell/0/name");
        assert!(
            (cell.top() - body.top()).abs() <= px(1.),
            "expected least scroll to top edge: cell={cell:?}, body={body:?}"
        );
        assert_menu_at_cell(&mut visual, cell);
        assert_eq!(calls.borrow()[0].row, 10000);
        press_key(&mut visual, "escape");
        visual.update(|_, cx| table.update(cx, |table, cx| table.scroll_to_row(99, cx)));
        draw(&mut visual);
    }

    // Vertically hidden below, opened via accessibility action.
    visual.update(|_, cx| {
        table.update(cx, |table, cx| {
            table.select_cell(&10099, &"name".into(), Replace, cx);
            table.scroll_to_row(0, cx);
        });
    });
    draw(&mut visual);
    assert!(
        visual
            .debug_bounds("table/cell/99/name")
            .is_none_or(|cell| cell.top() >= body.bottom())
    );
    calls.borrow_mut().clear();
    open_via_a11y(&mut visual, &table);
    let cell = bounds(&mut visual, "table/cell/99/name");
    assert!(
        (cell.bottom() - body.bottom()).abs() <= px(1.),
        "expected least scroll to bottom edge: cell={cell:?}, body={body:?}"
    );
    assert_menu_at_cell(&mut visual, cell);
    assert_eq!(calls.borrow()[0].row, 10099);
    press_key(&mut visual, "escape");

    // Horizontally hidden to the left.
    visual.update(|_, cx| {
        table.update(cx, |table, cx| {
            table.select_cell(&10000, &"name".into(), Replace, cx);
            table.scroll_to_row(0, cx);
        });
    });
    draw(&mut visual);
    visual.simulate_event(ScrollEvent {
        position: body.center(),
        delta: ScrollDelta::Pixels(point(px(-2000.), px(0.))),
        ..Default::default()
    });
    draw(&mut visual);
    assert!(bounds(&mut visual, "table/cell/0/name").right() <= body.left());
    calls.borrow_mut().clear();
    press_key(&mut visual, "shift-f10");
    let cell = bounds(&mut visual, "table/cell/0/name");
    assert!(
        (cell.left() - body.left()).abs() <= px(1.),
        "expected least horizontal scroll: cell={cell:?}, body={body:?}"
    );
    assert_menu_at_cell(&mut visual, cell);
    press_key(&mut visual, "escape");

    // Already visible cell does not move.
    let stable = bounds(&mut visual, "table/cell/0/name");
    press_key(&mut visual, "shift-f10");
    assert_eq!(bounds(&mut visual, "table/cell/0/name"), stable);
}

#[gpui::test]
fn header_active_shows_copy_only_without_calling_builder(cx: &mut TestAppContext) {
    let (table, calls, _selection, _activation, _subs) =
        table_with_appended_menu(cx, rows(2), SelectionMode::Multiple);
    let mut visual = open_with_menu(cx, table.clone(), 820., 360.);
    draw(&mut visual);

    // Header right-click and empty body right-click do not open the menu.
    let header_pos = bounds(&mut visual, "table/header/name").center();
    visual.simulate_mouse_move(header_pos, None, Modifiers::default());
    visual.simulate_mouse_down(header_pos, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(header_pos, MouseButton::Right, Modifiers::default());
    draw(&mut visual);
    assert_menu_closed(&mut visual);
    assert!(calls.borrow().is_empty());

    let body = bounds(&mut visual, "table/body");
    let empty_pos = point(body.center().x, body.bottom() - px(40.));
    visual.simulate_mouse_move(empty_pos, None, Modifiers::default());
    visual.simulate_mouse_down(empty_pos, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(empty_pos, MouseButton::Right, Modifiers::default());
    draw(&mut visual);
    assert_menu_closed(&mut visual);
    assert!(calls.borrow().is_empty());

    // Activate header via click; keyboard and a11y show Copy alone without calling builder.
    click(&mut visual, "table/header/name", Modifiers::default());
    visual.read(|cx| assert_eq!(table.read(cx).active_cell().unwrap().0, None));
    calls.borrow_mut().clear();

    for &key in open_keys() {
        press_key(&mut visual, key);
        assert_eq!(
            menu_items(&mut visual),
            vec![(Role::MenuItem, Some("Copy".into()), true)]
        );
        assert!(calls.borrow().is_empty());
        press_key(&mut visual, "escape");
    }

    open_via_a11y(&mut visual, &table);
    assert_eq!(
        menu_items(&mut visual),
        vec![(Role::MenuItem, Some("Copy".into()), true)]
    );
    assert!(calls.borrow().is_empty());
}

#[gpui::test]
fn empty_table_shows_copy_only_without_calling_builder(cx: &mut TestAppContext) {
    let (table, calls, _selection, _activation, _subs) =
        table_with_appended_menu(cx, vec![], SelectionMode::Multiple);
    let mut visual = open_with_menu(cx, table.clone(), 820., 360.);
    draw(&mut visual);

    let body = bounds(&mut visual, "table/body").center();
    visual.simulate_mouse_move(body, None, Modifiers::default());
    visual.simulate_mouse_down(body, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(body, MouseButton::Right, Modifiers::default());
    draw(&mut visual);
    assert_menu_closed(&mut visual);
    assert!(calls.borrow().is_empty());

    visual.update(|window, cx| table.read(cx).focus_handle(cx).focus(window, cx));
    draw(&mut visual);
    for &key in open_keys() {
        press_key(&mut visual, key);
        assert_eq!(
            menu_items(&mut visual),
            vec![(Role::MenuItem, Some("Copy".into()), true)]
        );
        assert!(calls.borrow().is_empty());
        press_key(&mut visual, "escape");
    }
    open_via_a11y(&mut visual, &table);
    assert_eq!(
        menu_items(&mut visual),
        vec![(Role::MenuItem, Some("Copy".into()), true)]
    );
    assert!(calls.borrow().is_empty());
}

#[gpui::test]
fn builder_can_read_and_update_table_and_runs_once_per_open(cx: &mut TestAppContext) {
    let run_count = Rc::new(Cell::new(0usize));
    let seen_sorts = Rc::new(RefCell::new(Vec::new()));
    let counter = run_count.clone();
    let sorts = seen_sorts.clone();
    let table = cx.update(|cx| {
        init(cx);
        cx.new(|cx| {
            let weak = cx.weak_entity();
            DataTable::new(
                "table",
                "Records",
                rows(4),
                |row| row.id,
                columns(),
                SelectionMode::Multiple,
                cx,
            )
            .unwrap()
            .with_row_menu(move |menu, target, window, cx| {
                let count = counter.get() + 1;
                counter.set(count);
                let entity = weak.upgrade().expect("table still alive");
                {
                    let table = entity.read(cx);
                    assert!(table.focus_handle(cx).is_focused(window));
                    assert_eq!(
                        table.active_cell().and_then(|(row, _)| *row),
                        Some(target.row)
                    );
                    assert_eq!(
                        table.selected_rows(),
                        &target.rows.iter().copied().collect::<HashSet<_>>()
                    );
                    sorts.borrow_mut().push(table.sort().map(|(_, dir)| dir));
                }
                if count == 1 {
                    entity.update(cx, |table, cx| table.cycle_sort(&"count".into(), cx));
                }
                menu.separator().entry("Inspect", |_, _| {})
            })
        })
    });
    let mut visual = open_with_menu(cx, table.clone(), 820., 420.);
    draw(&mut visual);

    right_click(&mut visual, "table/cell/0/name");
    assert_eq!(run_count.get(), 1);
    assert!(visual.read(|cx| table.read(cx).sort().is_some()));
    assert_eq!(*seen_sorts.borrow(), vec![None]);

    press_key(&mut visual, "escape");
    right_click(&mut visual, "table/cell/0/name");
    assert_eq!(run_count.get(), 2);
    assert_eq!(
        *seen_sorts.borrow(),
        vec![None, Some(yard_ui::TableSortDirection::Ascending)]
    );
}

#[gpui::test]
fn builder_returning_empty_menu_opens_nothing(cx: &mut TestAppContext) {
    let calls: Calls = Rc::default();
    let recorded = calls.clone();
    let table = cx.update(|cx| {
        init(cx);
        cx.new(|cx| {
            let weak = cx.weak_entity();
            DataTable::new(
                "table",
                "Records",
                rows(4),
                |row| row.id,
                columns(),
                SelectionMode::Multiple,
                cx,
            )
            .unwrap()
            .with_row_menu(move |_menu, target, window, cx| {
                let entity = weak.upgrade().expect("table still alive");
                let table = entity.read(cx);
                recorded.borrow_mut().push(BuilderCall {
                    row: target.row,
                    rows: target.rows.iter().copied().collect(),
                    focused: table.focus_handle(cx).is_focused(window),
                    active_row: table.active_cell().and_then(|(row, _)| *row),
                    selected: table.selected_rows().clone(),
                });
                Menu::new("empty-row-menu")
            })
        })
    });
    let mut visual = open_with_menu(cx, table.clone(), 820., 420.);
    draw(&mut visual);

    right_click(&mut visual, "table/cell/1/name");
    assert_menu_closed(&mut visual);
    assert!(is_focused(&mut visual, &table));
    visual.read(|cx| assert_eq!(table.read(cx).selected_rows(), &set_of([10001])));
    assert_eq!(calls.borrow().len(), 1);
    assert_eq!(calls.borrow()[0].row, 10001);

    // Move active to unselected row 2 and open by key and accessibility.
    press_key(&mut visual, "down");
    calls.borrow_mut().clear();
    press_key(&mut visual, "shift-f10");
    assert_menu_closed(&mut visual);
    assert!(is_focused(&mut visual, &table));
    visual.read(|cx| assert_eq!(table.read(cx).selected_rows(), &set_of([10002])));
    assert_eq!(calls.borrow().len(), 1);
    assert_eq!(calls.borrow()[0].row, 10002);

    calls.borrow_mut().clear();
    open_via_a11y(&mut visual, &table);
    assert_menu_closed(&mut visual);
    assert_eq!(calls.borrow().len(), 1);
}

#[gpui::test]
fn table_without_hook_keeps_existing_behavior(cx: &mut TestAppContext) {
    let table = cx.update(|cx| {
        init(cx);
        create("table", rows(4), columns(), SelectionMode::Multiple, cx)
    });
    let mut visual = open_with_menu(cx, table.clone(), 820., 420.);
    draw(&mut visual);
    visual.update(|window, cx| table.read(cx).focus_handle(cx).focus(window, cx));
    draw(&mut visual);

    // Without hook, keyboard open selects nothing and shows disabled Copy alone.
    press_key(&mut visual, "shift-f10");
    assert_eq!(
        menu_items(&mut visual),
        vec![(Role::MenuItem, Some("Copy".into()), true)]
    );
    visual.read(|cx| assert!(table.read(cx).selected_rows().is_empty()));
    press_key(&mut visual, "escape");

    // Accessibility action likewise selects nothing.
    open_via_a11y(&mut visual, &table);
    assert_eq!(
        menu_items(&mut visual),
        vec![(Role::MenuItem, Some("Copy".into()), true)]
    );
    visual.read(|cx| assert!(table.read(cx).selected_rows().is_empty()));
    press_key(&mut visual, "escape");

    // Pointer right-click selects the row and shows enabled Copy alone.
    right_click(&mut visual, "table/cell/2/name");
    assert_eq!(
        menu_items(&mut visual),
        vec![(Role::MenuItem, Some("Copy".into()), false)]
    );
    visual.read(|cx| assert_eq!(table.read(cx).selected_rows(), &set_of([10002])));
}

#[gpui::test]
fn closing_menu_restores_focus_except_when_item_moves_focus(cx: &mut TestAppContext) {
    let other_focus: FocusHandle = cx.update(|cx| cx.focus_handle().tab_stop(true));
    let moved_target = other_focus.clone();
    let stayed_count = Rc::new(Cell::new(0usize));
    let moved_count = Rc::new(Cell::new(0usize));
    let stayed = stayed_count.clone();
    let moved = moved_count.clone();
    let table = cx.update(|cx| {
        init(cx);
        cx.new(|cx| {
            DataTable::new(
                "table",
                "Records",
                rows(3),
                |row| row.id,
                columns(),
                SelectionMode::Multiple,
                cx,
            )
            .unwrap()
            .with_row_menu(move |menu, _, _, _| {
                let stayed = stayed.clone();
                let moved = moved.clone();
                let moved_target = moved_target.clone();
                menu.separator()
                    .entry("Stay", move |_, _| stayed.set(stayed.get() + 1))
                    .entry("Focus other", move |window, cx| {
                        moved.set(moved.get() + 1);
                        moved_target.focus(window, cx);
                    })
            })
        })
    });
    let root = cx.update(|cx| cx.focus_handle());
    let rendered_table = table.clone();
    let rendered_other = other_focus.clone();
    let mut visual = open(cx, 820., 420., move |window, cx| {
        div()
            .size_full()
            .relative()
            .track_focus(&root)
            .child(div().h(px(280.)).child(rendered_table.clone()))
            .child(
                div()
                    .id("other-target")
                    .debug_selector(|| "OTHER_TARGET".into())
                    .h(px(24.))
                    .track_focus(&rendered_other),
            )
            .child(render_menu_overlay(&root, window, cx))
            .into_any_element()
    });
    draw(&mut visual);

    // Escape restores focus.
    right_click(&mut visual, "table/cell/0/name");
    press_key(&mut visual, "escape");
    assert!(is_focused(&mut visual, &table));

    // Tab restores focus.
    press_key(&mut visual, "shift-f10");
    press_key(&mut visual, "tab");
    assert!(is_focused(&mut visual, &table));

    // Programmatic overlay close restores focus.
    press_key(&mut visual, "shift-f10");
    visual
        .update(|window, cx| close_window_overlay(window, cx, yard_ui::OverlayCloseReason::Escape));
    draw(&mut visual);
    assert!(is_focused(&mut visual, &table));

    // Choosing an item that keeps focus restores focus to the table.
    // Index 0 is Copy, index 1 is separator, index 2 is Stay, index 3 is Focus other.
    press_key(&mut visual, "shift-f10");
    click(&mut visual, "menu-row-2", Modifiers::default());
    assert_eq!(stayed_count.get(), 1);
    assert!(is_focused(&mut visual, &table));

    // Choosing an item that moves focus leaves the new target focused.
    press_key(&mut visual, "shift-f10");
    click(&mut visual, "menu-row-3", Modifiers::default());
    assert_eq!(moved_count.get(), 1);
    assert!(visual.update(|window, _| other_focus.is_focused(window)));
    assert!(!is_focused(&mut visual, &table));
}

#[gpui::test]
fn keyboard_open_places_menu_at_new_cell_after_builder_sorts(cx: &mut TestAppContext) {
    let run_count = Rc::new(Cell::new(0usize));
    let counter = run_count.clone();
    let table = cx.update(|cx| {
        init(cx);
        cx.new(|cx| {
            let weak = cx.weak_entity();
            DataTable::new(
                "table",
                "Records",
                rows(6),
                |row| row.id,
                columns(),
                SelectionMode::Multiple,
                cx,
            )
            .unwrap()
            .with_row_menu(move |menu, _, _, cx| {
                let count = counter.get() + 1;
                counter.set(count);
                let entity = weak.upgrade().expect("table still alive");
                entity.update(cx, |table, cx| {
                    if count == 1 {
                        // Snapshot order -> ascending -> descending moves row 10000 from 0 to 5.
                        table.cycle_sort(&"count".into(), cx);
                        table.cycle_sort(&"count".into(), cx);
                    } else {
                        // Descending -> original order moves row 10000 back from 5 to 0.
                        table.cycle_sort(&"count".into(), cx);
                    }
                });
                menu.separator().entry("Inspect", |_, _| {})
            })
        })
    });
    let mut visual = open_with_menu(cx, table.clone(), 820., 420.);
    draw(&mut visual);
    click(&mut visual, "table/cell/0/name", Modifiers::default());
    let old_cell = bounds(&mut visual, "table/cell/0/name");

    // Keyboard open: builder sorts descending, moving active row 10000 to index 5.
    press_key(&mut visual, "shift-f10");
    assert_eq!(run_count.get(), 1);
    visual.read(|cx| {
        let table = table.read(cx);
        assert_eq!(table.row_id_at(5), Some(&10000));
        assert_eq!(table.active_cell().and_then(|(row, _)| *row), Some(10000));
    });
    let moved_cell = bounds(&mut visual, "table/cell/5/name");
    assert_ne!(moved_cell.top(), old_cell.top());
    assert_menu_at_cell(&mut visual, moved_cell);
    press_key(&mut visual, "escape");

    // Accessibility open: builder clears sort, moving active row 10000 back to index 0.
    open_via_a11y(&mut visual, &table);
    assert_eq!(run_count.get(), 2);
    visual.read(|cx| {
        let table = table.read(cx);
        assert_eq!(table.row_id_at(0), Some(&10000));
        assert_eq!(table.active_cell().and_then(|(row, _)| *row), Some(10000));
    });
    let returned_cell = bounds(&mut visual, "table/cell/0/name");
    assert_ne!(returned_cell.top(), moved_cell.top());
    assert_menu_at_cell(&mut visual, returned_cell);
}

#[gpui::test]
fn menu_open_keeps_anchor_inside_selection_and_moves_it_outside(cx: &mut TestAppContext) {
    let (table, calls, _selection, _activation, _subs) =
        table_with_appended_menu(cx, rows(7), SelectionMode::Multiple);
    let mut visual = open_with_menu(cx, table.clone(), 820., 420.);
    draw(&mut visual);
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };

    // Anchor at 10001, extend selection to {10001, 10002, 10003}.
    click(&mut visual, "table/cell/1/name", Modifiers::default());
    click(&mut visual, "table/cell/3/name", shift);
    visual.read(|cx| {
        assert_eq!(
            table.read(cx).selected_rows(),
            &set_of([10001, 10002, 10003])
        );
    });

    // Pointer menu inside selection keeps the anchor at 10001.
    right_click(&mut visual, "table/cell/2/name");
    assert_eq!(calls.borrow().last().unwrap().row, 10002);
    press_key(&mut visual, "escape");
    click(&mut visual, "table/cell/4/name", shift);
    visual.read(|cx| {
        assert_eq!(
            table.read(cx).selected_rows(),
            &set_of([10001, 10002, 10003, 10004])
        );
    });

    // Pointer menu outside selection moves the anchor to 10006.
    right_click(&mut visual, "table/cell/6/name");
    assert_eq!(calls.borrow().last().unwrap().row, 10006);
    press_key(&mut visual, "escape");
    click(&mut visual, "table/cell/4/name", shift);
    visual.read(|cx| {
        assert_eq!(
            table.read(cx).selected_rows(),
            &set_of([10004, 10005, 10006])
        );
    });

    // Keyboard menu inside selection keeps the anchor at 10006.
    press_key(&mut visual, "down");
    press_key(&mut visual, "shift-f10");
    assert_eq!(calls.borrow().last().unwrap().row, 10005);
    press_key(&mut visual, "escape");
    click(&mut visual, "table/cell/3/name", shift);
    visual.read(|cx| {
        assert_eq!(
            table.read(cx).selected_rows(),
            &set_of([10003, 10004, 10005, 10006])
        );
    });
}
