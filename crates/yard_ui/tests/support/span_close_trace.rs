use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, OnceLock},
};

#[derive(Default)]
struct FieldRecorder(BTreeMap<&'static str, String>);

impl tracing::field::Visit for FieldRecorder {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name(), value.to_owned());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name(), format!("{value:?}"));
    }
}

#[derive(Default)]
struct WriteEvents {
    next_id: u64,
    span_fields: BTreeMap<u64, String>,
    sequence: Vec<String>,
    chosen: usize,
}

static TRACE_LOCK: Mutex<()> = Mutex::new(());
static TRACING_INIT: OnceLock<()> = OnceLock::new();
static WRITE_EVENTS: Mutex<Option<WriteEvents>> = Mutex::new(None);

pub fn trace_lock() -> MutexGuard<'static, ()> {
    TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

struct OrderTrace;

impl tracing::Subscriber for OrderTrace {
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
        let mut guard = WRITE_EVENTS.lock().unwrap_or_else(|e| e.into_inner());
        let state = guard.as_mut().expect("trace state initialized");
        state.next_id += 1;
        let id = state.next_id;
        if attributes.metadata().name() == "settings-write" {
            let mut fields = FieldRecorder::default();
            attributes.record(&mut fields);
            if let Some(field) = fields.0.get("field") {
                state.span_fields.insert(id, field.clone());
                state.sequence.push(format!("open:{field}"));
            }
        }
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = FieldRecorder::default();
        event.record(&mut fields);
        if fields.0.get("message").map(String::as_str) == Some("theme chosen") {
            let mut guard = WRITE_EVENTS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(state) = guard.as_mut() {
                state.chosen += 1;
            }
        }
    }

    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}

    fn try_close(&self, id: tracing::span::Id) -> bool {
        let mut guard = WRITE_EVENTS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(state) = guard.as_mut()
            && let Some(field) = state.span_fields.remove(&id.into_u64())
        {
            state.sequence.push(format!("close:{field}"));
        }
        true
    }
}

pub fn with_write_trace<R>(f: impl FnOnce() -> R) -> (R, Vec<String>, usize) {
    TRACING_INIT.get_or_init(|| {
        tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::default(), || {});
    });
    *WRITE_EVENTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(WriteEvents::default());
    let out = tracing::subscriber::with_default(OrderTrace, || {
        tracing::callsite::rebuild_interest_cache();
        f()
    });
    let state = WRITE_EVENTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .unwrap();
    (out, state.sequence, state.chosen)
}
