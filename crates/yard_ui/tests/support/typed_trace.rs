use std::{
    collections::BTreeMap,
    fmt::Debug,
    sync::{Arc, Mutex, MutexGuard, Once, PoisonError},
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};

#[derive(Clone, Debug, Default)]
pub struct Fields {
    pub numeric: BTreeMap<String, u128>,
    pub non_numeric: BTreeMap<String, String>,
}

impl Visit for Fields {
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.numeric
            .insert(field.name().to_owned(), u128::from(value));
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        if let Ok(non_neg) = u128::try_from(value) {
            self.numeric.insert(field.name().to_owned(), non_neg);
        } else {
            self.non_numeric
                .insert(field.name().to_owned(), value.to_string());
        }
    }

    fn record_u128(&mut self, field: &Field, value: u128) {
        self.numeric.insert(field.name().to_owned(), value);
    }

    fn record_i128(&mut self, field: &Field, value: i128) {
        if let Ok(non_neg) = u128::try_from(value) {
            self.numeric.insert(field.name().to_owned(), non_neg);
        } else {
            self.non_numeric
                .insert(field.name().to_owned(), value.to_string());
        }
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        self.non_numeric
            .insert(field.name().to_owned(), value.to_string());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.non_numeric
            .insert(field.name().to_owned(), value.to_string());
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.non_numeric
            .insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.non_numeric
            .insert(field.name().to_owned(), format!("{value:?}"));
    }
}

#[derive(Clone, Debug)]
pub struct SpanRecord {
    pub id: u64,
    pub name: &'static str,
    pub target: &'static str,
    pub level: Level,
    pub fields: Fields,
    pub entered: bool,
}

#[derive(Clone, Debug)]
pub struct EventRecord {
    pub group: Option<u64>,
    pub target: &'static str,
    pub level: Level,
    pub fields: Fields,
}

#[derive(Clone, Debug)]
pub struct DiagnosticRecord {
    #[expect(
        dead_code,
        reason = "included in the debug dump for privacy assertions"
    )]
    pub level: log::Level,
    pub target: String,
    #[expect(
        dead_code,
        reason = "included in the debug dump for privacy assertions"
    )]
    pub line: String,
}

#[derive(Clone, Debug, Default)]
pub struct Captured {
    pub spans: Vec<SpanRecord>,
    entered_stack: Vec<u64>,
    pub events: Vec<EventRecord>,
    pub diagnostics: Vec<DiagnosticRecord>,
}

static LOGGING_LOCK: Mutex<()> = Mutex::new(());
static INIT_LOGGER: Once = Once::new();
static ACTIVE_CAPTURE: Mutex<Option<Arc<Mutex<Captured>>>> = Mutex::new(None);

struct DiagnosticLogger;

impl log::Log for DiagnosticLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard")
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        if let Some(capture) = ACTIVE_CAPTURE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            capture
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .diagnostics
                .push(DiagnosticRecord {
                    level: record.level(),
                    target: record.target().to_owned(),
                    line: format!("{} {} {}", record.level(), record.target(), record.args()),
                });
        }
    }

    fn flush(&self) {}
}

#[derive(Clone, Default)]
struct ScopedTrace(Arc<Mutex<Captured>>);

impl Subscriber for ScopedTrace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attrs: &Attributes<'_>) -> Id {
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        let mut captured = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let id = captured.spans.len() as u64 + 1;
        captured.spans.push(SpanRecord {
            id,
            name: attrs.metadata().name(),
            target: attrs.metadata().target(),
            level: *attrs.metadata().level(),
            fields,
            entered: false,
        });
        Id::from_u64(id)
    }

    fn record(&self, span: &Id, values: &Record<'_>) {
        let mut captured = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = captured.spans.get_mut(span.into_u64() as usize - 1) {
            values.record(&mut entry.fields);
        }
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut captured = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let group = event
            .parent()
            .map(Id::into_u64)
            .or_else(|| captured.entered_stack.last().copied());
        captured.events.push(EventRecord {
            group,
            target: event.metadata().target(),
            level: *event.metadata().level(),
            fields,
        });
    }

    fn enter(&self, span: &Id) {
        let mut captured = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let id = span.into_u64();
        if let Some(entry) = captured.spans.get_mut(id as usize - 1) {
            entry.entered = true;
        }
        captured.entered_stack.push(id);
    }

    fn exit(&self, span: &Id) {
        let mut captured = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let popped = captured.entered_stack.pop();
        assert_eq!(popped, Some(span.into_u64()));
    }
}

struct ClearActiveCapture;

impl Drop for ClearActiveCapture {
    fn drop(&mut self) {
        *ACTIVE_CAPTURE
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }
}

pub fn lock_logging() -> MutexGuard<'static, ()> {
    let guard = LOGGING_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    // Ensure tracing's optional `log` bridge does not echo trace records into
    // the diagnostic logger before the first scoped subscriber runs.
    tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::default(), || {});
    INIT_LOGGER.call_once(|| {
        log::set_logger(&DiagnosticLogger).expect("install diagnostic logger");
        log::set_max_level(log::LevelFilter::Trace);
    });
    guard
}

pub fn capture_scoped<R>(
    _guard: &MutexGuard<'static, ()>,
    body: impl FnOnce() -> R,
) -> (R, Captured) {
    let trace = ScopedTrace::default();
    *ACTIVE_CAPTURE
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(trace.0.clone());
    let _clear = ClearActiveCapture;
    let result = tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        body()
    });
    drop(_clear);
    let captured = trace
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    (result, captured)
}
