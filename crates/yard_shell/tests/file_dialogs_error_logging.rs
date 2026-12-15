//! Alone in this binary: installs the process-wide diagnostic logger and a
//! global tracing subscriber while running `Extension::choose_new_path` on a
//! stub platform that injects a native dialog error containing a planted
//! private path and raw error text.

#[path = "support/printing_platform.rs"]
mod platform;

use std::{
    cell::RefCell,
    collections::BTreeMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, Once},
};
use yard_shell::Extension;

static INIT_LOGGER: Once = Once::new();
static DIAGNOSTICS: Mutex<Vec<(log::Level, String)>> = Mutex::new(Vec::new());

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            DIAGNOSTICS
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push((record.level(), record.args().to_string()));
        }
    }

    fn flush(&self) {}
}

#[derive(Clone, Debug)]
struct SpanRecord {
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    level: tracing::Level,
    message: String,
    fields: BTreeMap<String, String>,
}

#[derive(Default)]
struct Captured {
    spans: BTreeMap<u64, SpanRecord>,
    events: Vec<EventRecord>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

#[derive(Default)]
struct FieldMap(BTreeMap<String, String>);

impl tracing::field::Visit for FieldMap {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(
            field.name().to_string(),
            format!("{value:?}").trim_matches('"').to_string(),
        );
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
        let mut fields = FieldMap::default();
        attributes.record(&mut fields);
        let mut captured = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let id = captured.spans.len() as u64 + 1;
        captured.spans.insert(id, SpanRecord { fields: fields.0 });
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, id: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = FieldMap::default();
        values.record(&mut fields);
        let mut captured = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(span) = captured.spans.get_mut(&id.into_u64()) {
            span.fields.extend(fields.0);
        }
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let target = event.metadata().target();
        if !target.starts_with("yard_shell") || *event.metadata().level() == tracing::Level::TRACE {
            return;
        }
        let mut fields = FieldMap::default();
        event.record(&mut fields);
        let message = fields.0.get("message").cloned().unwrap_or_default();
        let mut captured = self.0.lock().unwrap_or_else(|error| error.into_inner());
        captured.events.push(EventRecord {
            level: *event.metadata().level(),
            message,
            fields: fields.0,
        });
    }

    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

type SaveCallbackSink = Rc<RefCell<Vec<Option<PathBuf>>>>;

#[test]
fn native_file_dialog_error_logs_without_raw_message_or_private_path() {
    INIT_LOGGER.call_once(|| {
        log::set_logger(&Diagnostics).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
    });
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clear();

    let trace = Trace::default();
    let received: Arc<Mutex<Vec<Option<PathBuf>>>> = Arc::new(Mutex::new(Vec::new()));
    let received_for_app = received.clone();

    tracing::subscriber::with_default(trace.clone(), || {
        platform::run_with_real_worker(move |cx, control| {
            let ext = Extension::new(cx, "tour").unwrap();
            control.push_save_dialog_result(Err(std::io::Error::other(
                "native-raw-detail-41: failed opening /tmp/yard-private-41/failed-secret.txt",
            )
            .into()));

            let sink: SaveCallbackSink = Rc::new(RefCell::new(Vec::new()));
            let sink_cb = sink.clone();
            let done_control = control.clone();
            ext.choose_new_path(
                Path::new("/tmp/yard-private-41"),
                Some("failed-secret.txt"),
                cx,
                move |path, _| {
                    sink_cb.borrow_mut().push(path.clone());
                    received_for_app
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(path);
                    done_control.finish();
                },
            );
        });
    });

    assert_eq!(
        *received.lock().unwrap_or_else(|e| e.into_inner()),
        vec![None],
        "a native dialog error delivers None once"
    );

    let captured = trace.0.lock().unwrap_or_else(|error| error.into_inner());
    let diagnostics = DIAGNOSTICS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone();

    let logged_error = diagnostics
        .iter()
        .any(|(level, _)| *level == log::Level::Error)
        || captured
            .events
            .iter()
            .any(|event| event.level == tracing::Level::ERROR);
    assert!(
        logged_error,
        "a native dialog error must still be logged at ERROR level"
    );

    for needle in [
        "native-raw-detail-41",
        "yard-private-41",
        "failed-secret.txt",
    ] {
        assert!(
            diagnostics
                .iter()
                .all(|(_, message)| !message.contains(needle)),
            "diagnostic log leaked raw native error/path ({needle}): {diagnostics:#?}"
        );
        assert!(
            captured
                .spans
                .values()
                .all(|span| span.fields.values().all(|value| !value.contains(needle))),
            "lifecycle trace spans leaked raw native error/path ({needle}): {:#?}",
            captured.spans
        );
        assert!(
            captured.events.iter().all(|event| {
                !event.message.contains(needle)
                    && event.fields.values().all(|value| !value.contains(needle))
            }),
            "lifecycle trace events leaked raw native error/path ({needle}): {:#?}",
            captured.events
        );
    }
}
