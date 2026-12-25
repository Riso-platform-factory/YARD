#[path = "support/groups.rs"]
mod support;
use gpui::TestAppContext;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use support::*;

// This is the only test in its binary: no other thread can prime these callsites.
#[gpui::test]
fn page_selection_and_advanced_log_levels_fields_and_no_private_text(cx: &mut TestAppContext) {
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        let mut f = fixture(cx, r#"{"sample":{"greeting":"S44_VALUE_SECRET_814"}}"#);
        f.open();
        click(&mut f, "settings-nav:appearance");
        click(&mut f, "settings-advanced:appearance.advanced");
        click(&mut f, "settings-advanced:appearance.advanced");
        f.search("S44_SEARCH_SECRET_273");
        f.search("");
        click(&mut f, "settings-nav:app:sample");
        f.edit("field:sample.greeting", "S44_UPDATED_SECRET_903");
    });
    let captured = trace.0.lock().unwrap();
    let selected: Vec<_> = captured
        .spans
        .values()
        .filter(|s| s.name == "settings-page-select")
        .collect();
    assert!(
        !selected.is_empty(),
        "S44 missing settings-page-select INFO group"
    );
    for page in ["appearance", "sample"] {
        assert!(
            selected.iter().any(|s| s.level == tracing::Level::INFO
                && s.entered
                && s.fields.get("page").is_some_and(|p| p == page)),
            "entered INFO page select for {page}: {selected:?}"
        );
    }
    for expanded in ["true", "false"] {
        assert!(
            captured
                .events
                .iter()
                .any(|e| e.level == tracing::Level::DEBUG
                    && e.fields.get("page").is_some_and(|p| p == "appearance")
                    && e.fields.get("expanded").is_some_and(|v| v == expanded)),
            "Advanced DEBUG page and expanded={expanded}"
        );
    }
    let all = format!(
        "{:?} {:?} {:?}",
        captured.spans,
        captured.events,
        DIAGNOSTICS.lock().unwrap()
    );
    for secret in [
        "S44_VALUE_SECRET_814",
        "S44_UPDATED_SECRET_903",
        "S44_SEARCH_SECRET_273",
    ] {
        assert!(!all.contains(secret), "private text logged: {secret}");
    }
    // Read the full records, including parentage, so diagnostic additions remain observable.
    for span in captured.spans.values() {
        assert!(span.id > 0);
        let _ = span.parent;
    }
    for event in &captured.events {
        let _ = (&event.stack, event.target, &event.message);
    }
}

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    parent: Option<u64>,
    entered: bool,
    level: tracing::Level,
    name: &'static str,
    fields: BTreeMap<&'static str, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    stack: Vec<u64>,
    level: tracing::Level,
    target: &'static str,
    message: Option<String>,
    fields: BTreeMap<&'static str, String>,
}

#[derive(Default)]
struct Captured {
    spans: BTreeMap<u64, SpanRecord>,
    entered: Vec<u64>,
    events: Vec<EventRecord>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

#[derive(Default)]
struct Fields {
    message: Option<String>,
    values: BTreeMap<&'static str, String>,
}

impl Fields {
    fn insert(&mut self, field: &tracing::field::Field, value: String) {
        if field.name() == "message" {
            self.message = Some(value);
        } else {
            self.values.insert(field.name(), value);
        }
    }
}

impl tracing::field::Visit for Fields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.insert(field, value.to_owned());
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.insert(field, value.to_string());
    }

    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.insert(field, value.to_string());
    }

    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.insert(field, value.to_string());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.insert(field, format!("{value:?}"));
    }
}

impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let mut captured = self.0.lock().unwrap();
        let id = captured.spans.len() as u64 + 1;
        let parent = captured.entered.last().copied();
        captured.spans.insert(
            id,
            SpanRecord {
                id,
                parent,
                entered: false,
                level: *attributes.metadata().level(),
                name: attributes.metadata().name(),
                fields: fields.values,
            },
        );
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, span: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        if let Some(record) = self.0.lock().unwrap().spans.get_mut(&span.into_u64()) {
            record.fields.extend(fields.values);
        }
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut captured = self.0.lock().unwrap();
        let stack = captured.entered.clone();
        captured.events.push(EventRecord {
            stack,
            level: *event.metadata().level(),
            target: event.metadata().target(),
            message: fields.message,
            fields: fields.values,
        });
    }

    fn enter(&self, id: &tracing::span::Id) {
        let id = id.into_u64();
        let mut captured = self.0.lock().unwrap();
        if let Some(span) = captured.spans.get_mut(&id) {
            span.entered = true;
        }
        captured.entered.push(id);
    }

    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop(), Some(id.into_u64()));
    }
}

static DIAGNOSTICS: Mutex<Vec<(log::Level, String)>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard") || metadata.target().starts_with("settings_editor")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            DIAGNOSTICS
                .lock()
                .unwrap()
                .push((record.level(), record.args().to_string()));
        }
    }

    fn flush(&self) {}
}
