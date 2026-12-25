// Alone in this binary: captures tracing output and installs a diagnostic
// logger, which would race with any other test reaching the same log lines.
// Run this target in a fresh process for each repetition.

#[path = "support/virtual_list.rs"]
mod base;
#[path = "support/virtual_list_interaction.rs"]
mod interaction;

use base::open_list;
use gpui::{
    AppContext, ElementId, InteractiveElement, ParentElement, Styled, TestAppContext, div, px,
};
use interaction::{click_selector, draw, focus_list, press_key};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_ui::{Label, VirtualList, VirtualListRow};

#[derive(Debug, Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.record_str(field, &format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }
}

#[allow(dead_code)]
#[derive(Debug)]
struct Group {
    name: &'static str,
    target: &'static str,
    level: Level,
    fields: Fields,
}

#[allow(dead_code)]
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
            target: attributes.metadata().target(),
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

#[gpui::test]
fn virtual_list_activation_and_movement_logging_with_no_leaks(cx: &mut TestAppContext) {
    const SECRET_LIST_ID: &str = "secret-vlist-c-id";
    const SECRET_LIST_NAME: &str = "secret-vlist-c-name";
    const SECRET_ITEM_ID: &str = "secret-vlist-c-item-id";
    const SECRET_ROW_TEXT: &str = "secret-vlist-c-row-text";
    const SECRET_ARIA_LABEL: &str = "secret-vlist-c-aria-label";

    let trace = Trace::default();
    let mut move_group_range = 0..0;
    let mut move_line_range = 0..0;

    tracing::subscriber::with_default(trace.clone(), || {
        let list = cx.update(|cx| {
            yard_ui::init(cx);
            cx.new(|cx| {
                VirtualList::new(
                    SECRET_LIST_ID,
                    SECRET_LIST_NAME,
                    8,
                    |index, _| ElementId::Name(format!("{SECRET_ITEM_ID}-{index}").into()),
                    |index, _, _, _| {
                        VirtualListRow::new(
                            div()
                                .debug_selector(move || format!("ROW/{index}"))
                                .w_full()
                                .h(px(30.))
                                .child(Label::new(format!("{SECRET_ROW_TEXT} {index}"))),
                        )
                        .aria_label(format!("{SECRET_ARIA_LABEL} {index}"))
                    },
                    cx,
                )
            })
        });
        let mut visual = open_list(cx, list.clone(), 320., 260.);
        draw(&mut visual);
        focus_list(&mut visual, &list);

        // 1. Active row movement logs at TRACE only, with no lifecycle group opened.
        let groups_before_move = trace.0.lock().unwrap().groups.len();
        let lines_before_move = trace.0.lock().unwrap().lines.len();
        press_key(&mut visual, "down");
        press_key(&mut visual, "down");
        press_key(&mut visual, "up");
        move_group_range = groups_before_move..trace.0.lock().unwrap().groups.len();
        move_line_range = lines_before_move..trace.0.lock().unwrap().lines.len();

        // 2. Keyboard activation via Enter (row 1) and Space (row 2).
        press_key(&mut visual, "enter");
        press_key(&mut visual, "down");
        press_key(&mut visual, "space");

        // 3. Pointer click activation on row 4.
        click_selector(&mut visual, "ROW/4");
    });

    let capture = trace.0.lock().unwrap();

    // Active movement must open no virtual-list-* groups and must emit TRACE lines only.
    let move_groups: Vec<_> = capture.groups[move_group_range]
        .iter()
        .filter(|group| group.name.starts_with("virtual-list"))
        .collect();
    assert!(
        move_groups.is_empty(),
        "active movement must not open virtual-list groups: {move_groups:?}"
    );
    let move_lines: Vec<_> = capture.lines[move_line_range]
        .iter()
        .filter(|line| line.target.contains("virtual_list"))
        .collect();
    assert!(
        !move_lines.is_empty(),
        "active movement must emit TRACE events from virtual_list"
    );
    assert!(
        move_lines
            .iter()
            .all(|line| line.level == Level::TRACE && line.group.is_none()),
        "active movement logs must be TRACE outside any group: {move_lines:?}"
    );
    // Specifically verify at least one TRACE line reflects active movement (not just row drawing).
    let active_move_lines: Vec<_> = move_lines
        .iter()
        .filter(|line| {
            line.fields
                .0
                .get("message")
                .is_some_and(|msg| msg.to_lowercase().contains("active"))
        })
        .collect();
    assert!(
        active_move_lines.len() >= 3,
        "expected active movement TRACE log for each arrow move (down, down, up): {move_lines:?}"
    );

    // virtual-list-activate{index, via}: Enter (1, key), Space (2, key), Click (4, click).
    let activations: Vec<_> = capture.operations("virtual-list-activate").collect();
    assert_eq!(
        activations.len(),
        3,
        "expected 3 virtual-list-activate groups (enter, space, click): {activations:?}"
    );
    let expected = [("1", "key"), ("2", "key"), ("4", "click")];
    for ((id, group), (index, via)) in activations.into_iter().zip(expected) {
        assert_eq!(group.level, Level::INFO);
        assert_eq!(
            group.fields.0,
            BTreeMap::from([("index".into(), index.into()), ("via".into(), via.into()),]),
            "unexpected fields on virtual-list-activate group: {group:?}"
        );
        assert!(
            capture.has_level(id, Level::DEBUG),
            "virtual-list-activate must log at DEBUG inside its group: {capture:?}"
        );
        assert!(
            !capture.has_level(id, Level::WARN) && !capture.has_level(id, Level::ERROR),
            "virtual-list-activate must not warn or error: {capture:?}"
        );
    }

    // No ERROR events in tracing or diagnostics.
    let diagnostics = DIAGNOSTICS.lock().unwrap();
    let yard_errors: Vec<_> = capture
        .lines
        .iter()
        .filter(|line| line.target.starts_with("yard_ui") && line.level == Level::ERROR)
        .collect();
    assert!(yard_errors.is_empty(), "unexpected ERRORs: {yard_errors:?}");
    assert!(
        diagnostics
            .iter()
            .all(|record| !(record.starts_with("ERROR ") && record.contains("yard_ui"))),
        "unexpected diagnostic ERRORs: {diagnostics:?}"
    );

    // No row text, aria_label, list id/name, or item id appears in any log line.
    let serialized = format!("{capture:?}\n{diagnostics:?}");
    for secret in [
        SECRET_LIST_ID,
        SECRET_LIST_NAME,
        SECRET_ITEM_ID,
        SECRET_ROW_TEXT,
        SECRET_ARIA_LABEL,
    ] {
        assert!(
            !serialized.contains(secret),
            "secret {secret:?} leaked into logs: {serialized}"
        );
    }
}
