yard_log_capture::install_before_main!();

#[path = "support/data_table.rs"]
mod support;

use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext};
use support::{Row, bounds, click, create, draw, open_with_menu, press_key, rows};
use tracing::Level;
use yard_ui::{Column, SelectionMode, Space};

#[gpui::test]
fn table_activate_logs_group_with_one_debug_line_and_no_record_data(cx: &mut TestAppContext) {
    const SECRET_ID: u64 = 918_273_645_546;
    const SECRET_VALUE: &str = "private-customer-value";
    const SECRET_FORMATTED: &str = "private-clipboard-prefix";
    const SECRET_COLUMN: &str = "private-column-id";
    const SECRET_TITLE: &str = "private-column-title";

    let column = Column::new(SECRET_COLUMN, SECRET_TITLE, |row: &Row| &row.name)
        .formatter(|name| format!("{SECRET_FORMATTED}:{name}").into())
        .comparator(String::cmp)
        .width(Space::S48, 4., 2.)
        .erase();
    let mut data = rows(2);
    data[0].id = SECRET_ID;
    data[0].name = SECRET_VALUE.into();
    let table = cx.update(|cx| {
        yard_ui::init(cx);
        create("table", data, vec![column], SelectionMode::Single, cx)
    });
    let mut visual = open_with_menu(cx, table, 360., 240.);
    draw(&mut visual);

    yard_log_capture::capture_logs(|trace| {
        click(
            &mut visual,
            "table/cell/0/private-column-id",
            Modifiers::default(),
        );
        press_key(&mut visual, "enter");

        let position = bounds(&mut visual, "table/cell/0/private-column-id").center();
        for count in [1, 2] {
            visual.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count: count,
                first_mouse: false,
            });
            visual.simulate_event(MouseUpEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count: count,
            });
            draw(&mut visual);
        }

        let groups = trace.groups();
        let activations: Vec<_> = groups
            .iter()
            .filter(|group| group.name == "table-activate")
            .collect();
        assert_eq!(
            activations.len(),
            2,
            "expected key and double-click spans: {activations:?}"
        );
        for group in &activations {
            assert_eq!(group.level, Level::INFO);
            assert_eq!(
                group.fields.get("column").map(String::as_str),
                Some("0"),
                "column field must be the numeric index: {group:?}"
            );
            assert!(
                group.fields.get("via").is_some_and(|via| !via.is_empty()),
                "via field must be present: {group:?}"
            );
            assert_eq!(group.fields.len(), 2, "unexpected fields: {group:?}");
            let lines = trace.lines_in(group);
            assert_eq!(
                lines.len(),
                1,
                "expected one line in table-activate: {lines:?}"
            );
            assert_eq!(lines[0].level, Level::DEBUG);
        }
        let all_lines = trace.lines();
        assert!(
            !all_lines.iter().any(|line| line.level <= Level::WARN),
            "unexpected WARN/ERROR tracing line: {all_lines:?}"
        );

        let diagnostics = trace.records();
        assert!(
            !diagnostics
                .iter()
                .any(|record| record.level <= log::Level::Warn),
            "unexpected WARN/ERROR diagnostic line: {diagnostics:?}"
        );

        let secret_id = SECRET_ID.to_string();
        trace.assert_absent(
            &[
                &secret_id,
                SECRET_VALUE,
                SECRET_FORMATTED,
                SECRET_TITLE,
                SECRET_COLUMN,
            ],
            "a row id, column name, or cell text leaked into logs",
        );
    });
}
