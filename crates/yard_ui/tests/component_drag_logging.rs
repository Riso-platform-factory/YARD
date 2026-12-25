#[path = "support/component_drag.rs"]
#[allow(
    dead_code,
    reason = "the behavior suite also inspects policy and accessibility"
)]
mod support;

use gpui::TestAppContext;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use support::{Fixture, ITEM_ID, KIND, PREVIEW_TEXT, TARGET_ID, TARGET_LABEL, outside_target};
use tracing::{Event, Level, Metadata, Subscriber, field, span};
static DIAGNOSTICS: Mutex<Vec<(log::Level, String)>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        DIAGNOSTICS.lock().unwrap().push((
            record.level(),
            format!("{} {}", record.target(), record.args()),
        ));
    }

    fn flush(&self) {}
}

#[derive(Default, Debug)]
struct Fields(BTreeMap<String, String>);

impl field::Visit for Fields {
    fn record_str(&mut self, field: &field::Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }

    fn record_debug(&mut self, field: &field::Field, value: &dyn std::fmt::Debug) {
        self.record_str(field, &format!("{value:?}"));
    }
}

#[derive(Debug)]
struct Group {
    name: String,
    target: String,
    level: Level,
    fields: Fields,
}

#[derive(Debug)]
struct Line {
    group: Option<span::Id>,
    target: String,
    level: Level,
    fields: Fields,
}

#[derive(Default)]
struct Captured {
    groups: Vec<Group>,
    entered: Vec<span::Id>,
    lines: Vec<Line>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

impl Subscriber for Trace {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attrs: &span::Attributes<'_>) -> span::Id {
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        let mut trace = self.0.lock().unwrap();
        let metadata = attrs.metadata();
        trace.groups.push(Group {
            name: metadata.name().into(),
            target: metadata.target().into(),
            level: *metadata.level(),
            fields,
        });
        span::Id::from_u64(trace.groups.len() as u64)
    }

    // The lifecycle trace snapshots fields when a group opens.
    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}

    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut trace = self.0.lock().unwrap();
        let group = event.parent().cloned().or_else(|| {
            if event.is_contextual() {
                trace.entered.last().cloned()
            } else {
                None
            }
        });
        trace.lines.push(Line {
            group,
            target: event.metadata().target().into(),
            level: *event.metadata().level(),
            fields,
        });
    }

    fn enter(&self, id: &span::Id) {
        self.0.lock().unwrap().entered.push(id.clone());
    }

    fn exit(&self, id: &span::Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop().as_ref(), Some(id));
    }
}

// This binary contains the only test that installs the diagnostic logger.
#[gpui::test]
fn component_drag_logs_terminal_results_and_trace_hover_without_application_data(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::new(cx, true);
    let target = fixture.target_point();

    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        fixture.start();
        let before_enter = hover_count(&trace);
        fixture.move_drag(target);
        let after_enter = hover_count(&trace);
        assert!(after_enter > before_enter, "hover entry must be logged");
        fixture.move_drag(outside_target());
        assert!(
            hover_count(&trace) > after_enter,
            "hover exit must be logged"
        );
        fixture.move_drag(target);
        fixture.release(target);

        fixture.start();
        fixture.move_drag(target);
        fixture.visual.simulate_keystrokes("escape");
        fixture.draw();
        fixture.release(target);

        fixture.start();
        fixture.move_drag(target);
        fixture.move_drag(outside_target());
        fixture.release(outside_target());
    });
    assert_eq!(fixture.deliveries.borrow().len(), 1);

    let capture = trace.0.lock().unwrap();
    let groups: Vec<_> = capture
        .groups
        .iter()
        .enumerate()
        .filter(|(_, group)| group.name == "component-drag")
        .collect();
    let expected = ["dropped", "cancelled", "cancelled"];
    assert_eq!(groups.len(), expected.len(), "one group per drag");
    for ((index, group), result) in groups.into_iter().zip(expected) {
        assert_eq!(group.level, Level::INFO);
        let id = span::Id::from_u64(index as u64 + 1);
        let end = capture
            .lines
            .iter()
            .rfind(|line| line.group.as_ref() == Some(&id))
            .expect("component-drag completion line");
        assert_eq!(end.level, Level::DEBUG);
        assert_eq!(end.fields.0.get("result").map(String::as_str), Some(result));
        assert_kind_if_present(&group.fields);
        for line in capture
            .lines
            .iter()
            .filter(|line| line.group.as_ref() == Some(&id))
        {
            assert_kind_if_present(&line.fields);
        }
    }

    for line in capture.lines.iter().filter(|line| is_hover(line)) {
        assert_eq!(line.level, Level::TRACE);
    }

    let check = |record: &str| {
        for sentinel in [ITEM_ID, TARGET_ID, PREVIEW_TEXT, TARGET_LABEL] {
            assert!(!record.contains(sentinel), "application data in log output");
        }
    };
    for group in &capture.groups {
        check(&format!(
            "{} {} {:?}",
            group.target, group.name, group.fields
        ));
    }
    for line in &capture.lines {
        check(&format!("{} {:?}", line.target, line.fields));
    }
    for (_, record) in DIAGNOSTICS.lock().unwrap().iter() {
        check(record);
    }
}

fn assert_kind_if_present(fields: &Fields) {
    if let Some(kind) = fields.0.get("kind") {
        assert_eq!(kind, KIND);
    }
}

fn is_hover(line: &Line) -> bool {
    line.target.starts_with("yard_ui")
        && line
            .fields
            .0
            .get("message")
            .is_some_and(|message| message.contains("hover"))
}

fn hover_count(trace: &Trace) -> usize {
    trace
        .0
        .lock()
        .unwrap()
        .lines
        .iter()
        .filter(|line| is_hover(line))
        .count()
}
