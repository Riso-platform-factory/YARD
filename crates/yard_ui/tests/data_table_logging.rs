#[path = "support/data_table.rs"]
mod support;

use gpui::TestAppContext;
use std::{
    cell::Cell,
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Mutex},
};
use support::{
    COPY_KEY, Row, click, create, drag, draw, open_with_menu, press_key, reset, right_click, rows,
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_ui::{Column, SelectionMode, Space, TableSortChanged};

#[derive(Debug, Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.record_str(field, &format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }
}

#[derive(Debug)]
struct Group {
    name: &'static str,
    level: Level,
    fields: Fields,
}

#[derive(Debug)]
struct Line {
    group: Option<u64>,
    level: Level,
    target: &'static str,
    fields: Fields,
}

#[derive(Default, Debug)]
struct Capture {
    groups: Vec<Group>,
    entered: Vec<u64>,
    lines: Vec<Line>,
}

impl Capture {
    fn operations(&self, name: &str) -> impl Iterator<Item = (u64, &Group)> {
        self.groups
            .iter()
            .enumerate()
            .filter_map(move |(index, group)| {
                (group.name == name).then_some((index as u64 + 1, group))
            })
    }

    fn has_level(&self, group: u64, level: Level) -> bool {
        self.lines
            .iter()
            .any(|line| line.group == Some(group) && line.level == level)
    }
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Capture>>);

impl Subscriber for Trace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let mut capture = self.0.lock().unwrap();
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        capture.groups.push(Group {
            name: attributes.metadata().name(),
            level: *attributes.metadata().level(),
            fields,
        });
        Id::from_u64(capture.groups.len() as u64)
    }

    fn record(&self, span: &Id, values: &Record<'_>) {
        values.record(&mut self.0.lock().unwrap().groups[span.into_u64() as usize - 1].fields);
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut capture = self.0.lock().unwrap();
        let mut fields = Fields::default();
        event.record(&mut fields);
        let group = event
            .parent()
            .map(Id::into_u64)
            .or_else(|| capture.entered.last().copied());
        capture.lines.push(Line {
            group,
            level: *event.metadata().level(),
            target: event.metadata().target(),
            fields,
        });
    }

    fn enter(&self, span: &Id) {
        self.0.lock().unwrap().entered.push(span.into_u64());
    }

    fn exit(&self, span: &Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop(), Some(span.into_u64()));
    }
}

static DIAGNOSTICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&DiagnosticLogger).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct DiagnosticLogger;

impl log::Log for DiagnosticLogger {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        DIAGNOSTICS.lock().unwrap().push(format!(
            "{} {} {}",
            record.level(),
            record.target(),
            record.args()
        ));
    }

    fn flush(&self) {}
}

// Alone in this binary because it observes shared tracing callsites and installs
// a diagnostic logger. Run this target in a fresh process for each repetition.
#[gpui::test]
fn table_log_levels_fields_and_no_record_data(cx: &mut TestAppContext) {
    const SECRET_ID: u64 = 918_273_645_546;
    const SECRET_VALUE: &str = "private-customer-value";
    const SECRET_FORMATTED: &str = "private-clipboard-prefix";
    const SECRET_COLUMN: &str = "private-column-id";
    const SECRET_TITLE: &str = "private-column-title";

    let trace = Trace::default();
    let sort_events = Rc::new(Cell::new(0));
    tracing::subscriber::with_default(trace.clone(), || {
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

        let lines_before_empty = trace.0.lock().unwrap().lines.len();
        draw(&mut visual);
        {
            let capture = trace.0.lock().unwrap();
            let labels: Vec<_> = capture.lines[lines_before_empty..]
                .iter()
                .filter(|line| {
                    line.target == "yard_ui::text"
                        && line
                            .fields
                            .0
                            .get("message")
                            .is_some_and(|msg| msg == "rendering label")
                })
                .collect();
            assert!(
                labels.len() >= 2,
                "expected header and empty-state labels: {labels:?}"
            );
            assert!(
                labels.iter().all(|line| line
                    .fields
                    .0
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
        assert!(
            trace
                .0
                .lock()
                .unwrap()
                .operations("table-sort")
                .next()
                .is_none()
        );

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
    });

    let capture = trace.0.lock().unwrap();
    let applied = capture
        .operations("table-set-rows")
        .find(|(_, group)| group.fields.0.get("rows").is_some_and(|count| count == "3"))
        .expect("row replacement opens a table-set-rows group");
    assert_eq!(
        applied.1.fields.0.get("columns").map(String::as_str),
        Some("1")
    );
    assert!(capture.has_level(applied.0, Level::DEBUG), "{capture:?}");

    for (rows, columns) in [("1", "0"), ("2", "1"), ("4", "2"), ("5", "1")] {
        let (group_id, _) = capture
            .operations("table-set-rows")
            .find(|(_, group)| {
                group.fields.0.get("rows").map(String::as_str) == Some(rows)
                    && group.fields.0.get("columns").map(String::as_str) == Some(columns)
            })
            .unwrap_or_else(|| panic!("missing refusal for {rows} rows and {columns} columns"));
        assert!(capture.has_level(group_id, Level::WARN), "{capture:?}");
    }

    let resizes: Vec<_> = capture
        .operations("table-resize")
        .map(|(_, group)| {
            (
                group.fields.0.get("column").map(String::as_str),
                group.fields.0.get("via").map(String::as_str),
            )
        })
        .collect();
    assert_eq!(
        resizes,
        [(Some("0"), Some("drag")), (Some("0"), Some("reset"))]
    );
    assert_eq!(sort_events.get(), 3);
    let sorts: Vec<_> = capture.operations("table-sort").collect();
    assert_eq!(sorts.len(), 3);
    for ((id, group), direction) in sorts
        .into_iter()
        .zip(["ascending", "descending", "original"])
    {
        assert_eq!(group.fields.0.len(), 3);
        assert_eq!(group.fields.0.get("column").map(String::as_str), Some("0"));
        assert_eq!(group.fields.0.get("rows").map(String::as_str), Some("3"));
        assert_eq!(
            group.fields.0.get("direction").map(String::as_str),
            Some(direction)
        );
        assert!(capture.has_level(id, Level::DEBUG), "{capture:?}");
    }

    for action in ["table active cell moved", "table selection changed"] {
        let levels: Vec<_> = capture
            .lines
            .iter()
            .filter_map(|line| {
                (line.fields.0.get("message").map(String::as_str) == Some(action))
                    .then_some(line.level)
            })
            .collect();
        assert!(!levels.is_empty(), "missing {action}: {capture:?}");
        assert!(
            levels.iter().all(|level| *level == Level::TRACE),
            "{action}: {levels:?}"
        );
    }

    let copies: Vec<_> = capture.operations("table-copy").collect();
    assert_eq!(copies.len(), 2, "{copies:?}");
    for ((_, copy), via) in copies.into_iter().zip(["key", "menu"]) {
        assert_eq!(
            copy.fields.0,
            BTreeMap::from([
                ("rows".into(), "1".into()),
                ("columns".into(), "1".into()),
                ("via".into(), via.into()),
            ])
        );
    }

    let opens: Vec<_> = capture.operations("menu-open").collect();
    assert_eq!(opens.len(), 2, "{opens:?}");
    let menu_id = opens[0].1.fields.0.get("id").expect("menu-open id");
    assert!(!menu_id.is_empty());
    for ((_, open), via) in opens.into_iter().zip(["pointer", "keyboard"]) {
        assert_eq!(open.fields.0.len(), 2);
        assert_eq!(open.fields.0.get("id"), Some(menu_id));
        assert_eq!(open.fields.0.get("via").map(String::as_str), Some(via));
        assert_eq!(open.level, Level::INFO);
    }

    let runs: Vec<_> = capture.operations("menu-run").collect();
    assert_eq!(runs.len(), 1, "{runs:?}");
    let (_, run) = runs[0];
    assert_eq!(run.fields.0.len(), 2);
    assert_eq!(run.fields.0.get("id"), Some(menu_id));
    assert_eq!(run.fields.0.get("item").map(String::as_str), Some("0"));
    assert_eq!(run.level, Level::INFO);

    let logs = format!("{capture:?}\n{:?}", DIAGNOSTICS.lock().unwrap());
    for secret in [
        SECRET_ID.to_string(),
        SECRET_VALUE.into(),
        SECRET_FORMATTED.into(),
        SECRET_TITLE.into(),
        SECRET_COLUMN.into(),
    ] {
        assert!(
            !logs.contains(&secret),
            "a record identifier, value or column title leaked"
        );
    }
}
