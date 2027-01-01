//! YARD#165 item 6a: logging of `ToggleButtonGroup`
//! (`docs/src/development/form-controls.md`, `### ToggleButtonGroup`).
//!
//! Both tests capture `tracing` with `with_default` and take one shared lock, so
//! neither reaches the group's log lines while the other listens
//! (`AGENTS.md`, logging tests).

#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[allow(dead_code)]
#[path = "support/form_controls.rs"]
mod support;

use gpui::{IntoElement, TestAppContext, accesskit::Role};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard},
};
use support::Form;
use tracing::{Level, Metadata, Subscriber, field::Visit, span, subscriber::Interest};
use yard_ui::{IconName, ToggleButtonGroup};

type Fields = BTreeMap<String, String>;

static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Default)]
struct Values(Fields);

impl Visit for Values {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

#[derive(Debug)]
struct Entry {
    name: &'static str,
    target: &'static str,
    level: Level,
    fields: Fields,
    parents: Vec<u64>,
}

impl Entry {
    fn new(metadata: &Metadata<'static>, fields: Values, parents: Vec<u64>) -> Self {
        Self {
            name: metadata.name(),
            target: metadata.target(),
            level: *metadata.level(),
            fields: fields.0,
            parents,
        }
    }

    fn field(&self, name: &str) -> Option<&str> {
        self.fields.get(name).map(|value| value.trim_matches('"'))
    }
}

#[derive(Default)]
struct Captured {
    spans: BTreeMap<u64, Entry>,
    entered: Vec<u64>,
    events: Vec<Entry>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

impl Subscriber for Trace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &span::Attributes<'_>) -> span::Id {
        let mut values = Values::default();
        attributes.record(&mut values);
        let mut data = self.0.lock().unwrap();
        let id = data.spans.len() as u64 + 1;
        let parents = data.entered.clone();
        data.spans
            .insert(id, Entry::new(attributes.metadata(), values, parents));
        span::Id::from_u64(id)
    }

    fn record(&self, id: &span::Id, values: &span::Record<'_>) {
        let mut fields = Values::default();
        values.record(&mut fields);
        if let Some(span) = self.0.lock().unwrap().spans.get_mut(&id.into_u64()) {
            span.fields.extend(fields.0);
        }
    }

    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Values::default();
        event.record(&mut fields);
        let mut data = self.0.lock().unwrap();
        let parents = data.entered.clone();
        data.events
            .push(Entry::new(event.metadata(), fields, parents));
    }

    fn enter(&self, id: &span::Id) {
        self.0.lock().unwrap().entered.push(id.into_u64());
    }

    fn exit(&self, id: &span::Id) {
        let mut data = self.0.lock().unwrap();
        if let Some(position) = data
            .entered
            .iter()
            .rposition(|entered| *entered == id.into_u64())
        {
            data.entered.remove(position);
        }
    }
}

const ID: &str = "logging-toggle";
const OPTIONS: [(&str, &str); 3] = [
    ("logging-toggle-list", "List"),
    ("logging-toggle-grid", "Grid"),
    ("logging-toggle-tree", "Tree"),
];

#[gpui::test]
fn a_change_logs_form_control_change_with_the_toggle_group_control(cx: &mut TestAppContext) {
    let _lock = lock();
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        let selected = std::rc::Rc::new(std::cell::Cell::new(0));
        let mut form = Form::open(cx, {
            let selected = selected.clone();
            move || {
                let next = selected.clone();
                ToggleButtonGroup::new(ID, "View")
                    .option(OPTIONS[0].0, OPTIONS[0].1)
                    .option(OPTIONS[1].0, OPTIONS[1].1)
                    .option(OPTIONS[2].0, OPTIONS[2].1)
                    .selected(selected.get())
                    .on_change(move |index, window, _| {
                        next.set(index);
                        window.refresh();
                    })
                    .into_any_element()
            }
        });
        // One change by click, one by an arrow, and a click on the selected option.
        form.click(OPTIONS[2].0);
        form.visual
            .update(|window, cx| window.focus(&form.before, cx));
        form.key("tab");
        form.key("left");
        form.click(OPTIONS[1].0);
        assert_eq!(selected.get(), 1);
    });

    let captured = trace.0.lock().unwrap();
    let changes: Vec<_> = captured
        .spans
        .iter()
        .filter(|(_, span)| span.name == "form-control-change")
        .collect();
    assert_eq!(
        changes.len(),
        2,
        "one form-control-change per change, none for the selected option: {changes:#?}"
    );
    for (span_id, span) in changes {
        assert!(span.target.starts_with("yard_ui"), "{span:?}");
        assert_eq!(
            span.level,
            Level::DEBUG,
            "a change is logged at debug: {span:?}"
        );
        assert_eq!(
            span.field("control"),
            Some("toggle_button_group"),
            "{span:?}"
        );
        assert_eq!(span.field("id"), Some(ID), "{span:?}");
        let lines: Vec<_> = captured
            .events
            .iter()
            .filter(|event| event.parents.contains(span_id))
            .collect();
        assert!(
            lines.iter().any(|event| event.level == Level::DEBUG),
            "the change group holds a debug line: {lines:?}"
        );
        assert!(
            lines
                .iter()
                .all(|event| event.level != Level::WARN && event.level != Level::ERROR),
            "a change is not a warning: {lines:?}"
        );
    }
}

#[gpui::test]
fn an_option_without_a_label_warns_once(cx: &mut TestAppContext) {
    let _lock = lock();
    let unnamed = || {
        ToggleButtonGroup::new("unnamed-toggle", "View")
            .option("unnamed-toggle-list", "List")
            .icon_option("unnamed-toggle-tree", IconName::ListTree, "")
            .selected(0)
            .on_change(|_, _, _| {})
    };
    let trace = Trace::default();
    let tree = tracing::subscriber::with_default(trace.clone(), || {
        let mut form = Form::open(cx, move || unnamed().into_any_element());
        form.draw();
        form.draw();
        form.key("tab");
        form.key("right");
        a11y::draw_tree(&mut form.visual)
    });

    let captured = trace.0.lock().unwrap();
    let warnings: Vec<_> = captured
        .events
        .iter()
        .filter(|event| event.target.starts_with("yard_ui") && event.level == Level::WARN)
        .collect();
    assert_eq!(
        warnings.len(),
        1,
        "an option with an empty label warns once, not on every draw: {warnings:#?}"
    );
    drop(captured);

    let (group_id, _) = a11y::find_in(&tree, a11y::root_id(&tree), Role::RadioGroup, "View");
    let options: Vec<_> = a11y::descendants(&tree, group_id)
        .into_iter()
        .filter(|(_, option)| option.role() == Role::RadioButton)
        .collect();
    assert_eq!(options.len(), 2);
    assert!(
        options[1].1.label().is_none_or(str::is_empty),
        "the option is drawn without a name: {:?}",
        options[1].1.label()
    );
    assert_eq!(options[0].1.label(), Some("List"));
}
