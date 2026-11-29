use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

// The diagnostic log's records are re-emitted as tracing events under this
// target, so one subscriber sees both logs, with the records' groups.
pub const PROBE: &str = "open_urls_probe";

static RECORDS: Mutex<Vec<(log::Level, String)>> = Mutex::new(Vec::new());

// The one process-wide diagnostic logger this file installs once; alone
// here, it cannot collide with another test's logger.
pub struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_shell")
    }
    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        RECORDS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push((record.level(), record.args().to_string()));
        match record.level() {
            log::Level::Error => tracing::error!(target: PROBE, "{}", record.args()),
            log::Level::Warn => tracing::warn!(target: PROBE, "{}", record.args()),
            log::Level::Info => tracing::info!(target: PROBE, "{}", record.args()),
            log::Level::Debug => tracing::debug!(target: PROBE, "{}", record.args()),
            log::Level::Trace => tracing::trace!(target: PROBE, "{}", record.args()),
        }
    }
    fn flush(&self) {}
}

pub fn records() -> Vec<(log::Level, String)> {
    RECORDS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

pub fn errors() -> Vec<String> {
    records()
        .into_iter()
        .filter(|(level, _)| *level == log::Level::Error)
        .map(|(_, message)| message)
        .collect()
}

#[derive(Default)]
struct Captured {
    spans: BTreeMap<u64, String>,
    entered: Vec<u64>,
    lines: Vec<String>,
    span_stacks: Vec<Vec<String>>,
    // The stack of entered groups for each line pushed into `lines`.
    event_stacks: Vec<Vec<String>>,
}

#[derive(Clone, Default)]
pub struct Trace(Arc<Mutex<Captured>>, bool);

#[derive(Default)]
struct Fields(String);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write;
        write!(self.0, " {}={value:?}", field.name()).unwrap();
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
        let mut captured = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let id = captured.spans.len() as u64 + 1;
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let label = format!("{}{}", attributes.metadata().name(), fields.0);
        if attributes.metadata().target().starts_with("yard_shell") {
            let mut stack: Vec<String> = captured
                .entered
                .iter()
                .map(|entered| captured.spans[entered].clone())
                .collect();
            stack.push(label.clone());
            captured.span_stacks.push(stack);
        }
        captured.spans.insert(id, label);
        tracing::span::Id::from_u64(id)
    }
    fn record(&self, id: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        if let Some(label) = self.0.lock().unwrap().spans.get_mut(&id.into_u64()) {
            label.push_str(&fields.0);
        }
    }
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let target = event.metadata().target();
        if !(target.starts_with("yard_shell") || target == PROBE)
            || (!self.1 && *event.metadata().level() == tracing::Level::TRACE)
        {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut captured = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let stack: Vec<String> = captured
            .entered
            .iter()
            .map(|id| captured.spans[id].clone())
            .collect();
        let group = stack.last().cloned().unwrap_or_else(|| "none".to_string());
        let line = format!("{group}: {}{}", event.metadata().level(), fields.0);
        captured.lines.push(line);
        captured.event_stacks.push(stack);
    }
    fn enter(&self, id: &tracing::span::Id) {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .entered
            .push(id.into_u64());
    }
    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(
            self.0
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .entered
                .pop(),
            Some(id.into_u64())
        );
    }
}

impl Trace {
    #[allow(dead_code)]
    pub fn including_trace_events() -> Self {
        Self(Default::default(), true)
    }

    pub fn mark(&self) -> usize {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .lines
            .len()
    }
    pub fn since(&self, mark: usize) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .lines[mark..]
            .iter()
            .map(|line| line.replace('"', ""))
            .collect()
    }
    pub fn stack_mark(&self) -> usize {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .span_stacks
            .len()
    }
    pub fn stacks_since(&self, mark: usize) -> Vec<Vec<String>> {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .span_stacks[mark..]
            .iter()
            .map(|stack| stack.iter().map(|label| label.replace('"', "")).collect())
            .collect()
    }
    // `(entered groups, line)` for each event since `mark`.
    pub fn events_since(&self, mark: usize) -> Vec<(Vec<String>, String)> {
        let captured = self.0.lock().unwrap_or_else(|error| error.into_inner());
        captured.event_stacks[mark..]
            .iter()
            .zip(captured.lines[mark..].iter())
            .map(|(stack, line)| {
                (
                    stack
                        .iter()
                        .map(|label| label.replace('"', ""))
                        .collect::<Vec<_>>(),
                    line.replace('"', ""),
                )
            })
            .collect()
    }
}

impl Trace {
    pub fn assert_private(&self, needles: &[&str]) {
        let captured = self.0.lock().unwrap();
        let diagnostics = records();
        let texts: Vec<_> = captured
            .lines
            .iter()
            .chain(captured.spans.values())
            .chain(captured.span_stacks.iter().flatten())
            .chain(captured.event_stacks.iter().flatten())
            .chain(diagnostics.iter().map(|(_, line)| line))
            .collect();
        for needle in needles {
            assert!(
                texts.iter().all(|text| !text.contains(needle)),
                "a captured line or group contains {needle:?}: {texts:#?}"
            );
        }
        assert!(captured.entered.is_empty());
    }
}
