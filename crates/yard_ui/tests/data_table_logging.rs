yard_log_capture::install_before_main!();

#[path = "support/data_table.rs"]
mod support;

use gpui::TestAppContext;
use std::{cell::Cell, collections::BTreeMap, rc::Rc};
use support::{
    COPY_KEY, Row, click, create, drag, draw, open_with_menu, press_key, reset, right_click, rows,
};
use tracing::Level;
use yard_ui::{Column, SelectionMode, Space, TableSortChanged};

#[gpui::test]
fn table_log_levels_fields_and_no_record_data(cx: &mut TestAppContext) {
    const SECRET_ID: u64 = 918_273_645_546;
    const SECRET_VALUE: &str = "private-customer-value";
    const SECRET_FORMATTED: &str = "private-clipboard-prefix";
    const SECRET_COLUMN: &str = "private-column-id";
    const SECRET_TITLE: &str = "private-column-title";

    let sort_events = Rc::new(Cell::new(0));
    yard_log_capture::capture_logs(|trace| {
        let column = || {
            Column::new(SECRET_COLUMN, SECRET_TITLE, |row: &Row| &row.name)
                .formatter(|name| format!("{SECRET_FORMATTED}:{name}").into())
                .comparator(String::cmp)
                .width(Space::S48, 4., 2.)
                .erase()
        };
        let (table, _subscription) = cx.update(|cx| {
            yard_ui::init(cx);
            let table = create("table", vec![], vec![column()], SelectionMode::Single, cx);
            let observed = sort_events.clone();
            let subscription = cx.subscribe(&table, move |_, _: &TableSortChanged, _| {
                observed.set(observed.get() + 1);
            });
            (table, subscription)
        });
        let mut visual = open_with_menu(cx, table.clone(), 360., 240.);

        let lines_before_empty = trace.lines().len();
        draw(&mut visual);
        {
            let lines = trace.lines();
            let labels: Vec<_> = lines[lines_before_empty..]
                .iter()
                .filter(|line| line.target == "yard_ui::text" && line.message == "rendering label")
                .collect();
            assert!(
                labels.len() >= 2,
                "expected header and empty-state labels: {labels:?}"
            );
            assert!(
                labels.iter().all(|line| line
                    .fields
                    .get("color")
                    .is_some_and(|color| color == "Muted")),
                "both labels use the muted role: {labels:?}"
            );
        }

        let mut data = rows(3);
        data[0].id = SECRET_ID;
        data[0].name = SECRET_VALUE.into();
        visual.update(|_, cx| {
            table.update(cx, |table, cx| {
                table.set_rows(data.clone(), cx).unwrap();
                let duplicate = vec![data[0].clone(), data[0].clone()];
                assert!(table.set_rows(duplicate, cx).is_err());
                assert_eq!(table.rows(), data.as_slice());
                let invalid_width = Column::new(SECRET_COLUMN, SECRET_TITLE, |row: &Row| &row.name)
                    .formatter(|name| name.clone().into())
                    .width(Space::S48, 1., 2.)
                    .erase();
                for (attempt, schema) in [
                    (rows(1), vec![]),
                    (rows(4), vec![column(), column()]),
                    (rows(5), vec![invalid_width]),
                ] {
                    assert!(table.set_snapshot(attempt, schema, cx).is_err());
                    assert_eq!(table.rows(), data.as_slice());
                }
            });
        });
        draw(&mut visual);
        drag(&mut visual, "table/divider/private-column-id", -40.);
        reset(&mut visual, "table/divider/private-column-id");
        assert_eq!(sort_events.get(), 0, "divider gestures must not sort");
        assert!(trace.group("table-sort").is_none());

        click(
            &mut visual,
            "table/cell/0/private-column-id",
            Default::default(),
        );
        press_key(&mut visual, "down");
        press_key(&mut visual, "space");
        for _ in 0..3 {
            click(
                &mut visual,
                "table/header/private-column-id",
                Default::default(),
            );
        }
        click(
            &mut visual,
            "table/cell/0/private-column-id",
            Default::default(),
        );
        press_key(&mut visual, COPY_KEY);
        right_click(&mut visual, "table/cell/0/private-column-id");
        press_key(&mut visual, "escape");
        press_key(&mut visual, "shift-f10");
        press_key(&mut visual, "enter");

        let groups = trace.groups();
        let applied = groups
            .iter()
            .find(|group| {
                group.name == "table-set-rows"
                    && group.fields.get("rows").is_some_and(|count| count == "3")
            })
            .expect("row replacement opens a table-set-rows group");
        assert_eq!(applied.fields.get("columns").map(String::as_str), Some("1"));
        assert!(
            trace
                .lines_in(applied)
                .iter()
                .any(|line| line.level == Level::DEBUG),
            "{:?}",
            trace.lines_in(applied)
        );

        for (rows, columns) in [("1", "0"), ("2", "1"), ("4", "2"), ("5", "1")] {
            let group = groups
                .iter()
                .find(|group| {
                    group.name == "table-set-rows"
                        && group.fields.get("rows").map(String::as_str) == Some(rows)
                        && group.fields.get("columns").map(String::as_str) == Some(columns)
                })
                .unwrap_or_else(|| panic!("missing refusal for {rows} rows and {columns} columns"));
            assert!(
                trace
                    .lines_in(group)
                    .iter()
                    .any(|line| line.level == Level::WARN),
                "{:?}",
                trace.lines_in(group)
            );
        }

        let resizes: Vec<_> = groups
            .iter()
            .filter(|group| group.name == "table-resize")
            .map(|group| {
                (
                    group.fields.get("column").map(String::as_str),
                    group.fields.get("via").map(String::as_str),
                )
            })
            .collect();
        assert_eq!(
            resizes,
            [(Some("0"), Some("drag")), (Some("0"), Some("reset"))]
        );
        assert_eq!(sort_events.get(), 3);
        let sorts: Vec<_> = groups
            .iter()
            .filter(|group| group.name == "table-sort")
            .collect();
        assert_eq!(sorts.len(), 3);
        for (group, direction) in sorts
            .into_iter()
            .zip(["ascending", "descending", "original"])
        {
            assert_eq!(group.fields.len(), 3);
            assert_eq!(group.fields.get("column").map(String::as_str), Some("0"));
            assert_eq!(group.fields.get("rows").map(String::as_str), Some("3"));
            assert_eq!(
                group.fields.get("direction").map(String::as_str),
                Some(direction)
            );
            assert!(
                trace
                    .lines_in(group)
                    .iter()
                    .any(|line| line.level == Level::DEBUG),
                "{:?}",
                trace.lines_in(group)
            );
        }

        let lines = trace.lines();
        for action in ["table active cell moved", "table selection changed"] {
            let levels: Vec<_> = lines
                .iter()
                .filter_map(|line| (line.message == action).then_some(line.level))
                .collect();
            assert!(!levels.is_empty(), "missing {action}: {lines:?}");
            assert!(
                levels.iter().all(|level| *level == Level::TRACE),
                "{action}: {levels:?}"
            );
        }

        let copies: Vec<_> = groups
            .iter()
            .filter(|group| group.name == "table-copy")
            .collect();
        assert_eq!(copies.len(), 2, "{copies:?}");
        for (copy, via) in copies.into_iter().zip(["key", "menu"]) {
            assert_eq!(
                copy.fields,
                BTreeMap::from([
                    ("rows".into(), "1".into()),
                    ("columns".into(), "1".into()),
                    ("via".into(), via.into()),
                ])
            );
        }

        let opens: Vec<_> = groups
            .iter()
            .filter(|group| group.name == "menu-open")
            .collect();
        assert_eq!(opens.len(), 2, "{opens:?}");
        let menu_id = opens[0].fields.get("id").expect("menu-open id");
        assert!(!menu_id.is_empty());
        for (open, via) in opens.into_iter().zip(["pointer", "keyboard"]) {
            assert_eq!(open.fields.len(), 2);
            assert_eq!(open.fields.get("id"), Some(menu_id));
            assert_eq!(open.fields.get("via").map(String::as_str), Some(via));
            assert_eq!(open.level, Level::INFO);
        }

        let runs: Vec<_> = groups
            .iter()
            .filter(|group| group.name == "menu-run")
            .collect();
        assert_eq!(runs.len(), 1, "{runs:?}");
        let run = runs[0];
        assert_eq!(run.fields.len(), 2);
        assert_eq!(run.fields.get("id"), Some(menu_id));
        assert_eq!(run.fields.get("item").map(String::as_str), Some("0"));
        assert_eq!(run.level, Level::INFO);

        let secret_id = SECRET_ID.to_string();
        trace.assert_absent(
            &[
                &secret_id,
                SECRET_VALUE,
                SECRET_FORMATTED,
                SECRET_TITLE,
                SECRET_COLUMN,
            ],
            "a record identifier, value or column title leaked",
        );
    });
}
