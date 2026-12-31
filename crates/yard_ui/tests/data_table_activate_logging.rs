#[path = "support/data_table.rs"]
mod support;

use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use support::{Row, bounds, click, create, draw, open_with_menu, press_key, rows};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_ui::{Column, SelectionMode, Space};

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
fn table_activate_logs_group_with_one_debug_line_and_no_record_data(cx: &mut TestAppContext) {
    const SECRET_ID: u64 = 918_273_645_546;
    const SECRET_VALUE: &str = "private-customer-value";
    const SECRET_FORMATTED: &str = "private-clipboard-prefix";
    const SECRET_COLUMN: &str = "private-column-id";
    const SECRET_TITLE: &str = "private-column-title";

    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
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
        DIAGNOSTICS.lock().unwrap().clear();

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
    });

    let capture = trace.0.lock().unwrap();
    let activations: Vec<_> = capture.operations("table-activate").collect();
    assert_eq!(
        activations.len(),
        2,
        "expected key and double-click spans: {activations:?}"
    );
    for (group_id, group) in &activations {
        assert_eq!(group.level, Level::INFO);
        assert_eq!(
            group.fields.0.get("column").map(String::as_str),
            Some("0"),
            "column field must be the numeric index: {group:?}"
        );
        assert!(
            group.fields.0.get("via").is_some_and(|via| !via.is_empty()),
            "via field must be present: {group:?}"
        );
        assert_eq!(group.fields.0.len(), 2, "unexpected fields: {group:?}");
        let lines: Vec<_> = capture
            .lines
            .iter()
            .filter(|line| line.group == Some(*group_id))
            .collect();
        assert_eq!(
            lines.len(),
            1,
            "expected one line in table-activate: {lines:?}"
        );
        assert_eq!(lines[0].level, Level::DEBUG);
    }
    assert!(
        !capture.lines.iter().any(|line| line.level <= Level::WARN),
        "unexpected WARN/ERROR tracing line: {:?}",
        capture.lines
    );

    let diagnostics = DIAGNOSTICS.lock().unwrap();
    assert!(
        !diagnostics
            .iter()
            .any(|line| line.starts_with("WARN ") || line.starts_with("ERROR ")),
        "unexpected WARN/ERROR diagnostic line: {diagnostics:?}"
    );

    let logs = format!("{capture:?}\n{diagnostics:?}");
    let line_values: Vec<&str> = capture
        .lines
        .iter()
        .flat_map(|line| line.fields.0.values().map(String::as_str))
        .collect();
    for secret in [
        SECRET_ID.to_string(),
        SECRET_VALUE.into(),
        SECRET_FORMATTED.into(),
        SECRET_TITLE.into(),
        SECRET_COLUMN.into(),
    ] {
        assert!(
            !logs.contains(&secret) && !line_values.iter().any(|value| value.contains(&secret)),
            "a row id, column name, or cell text leaked into logs"
        );
    }
}
