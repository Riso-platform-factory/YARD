#![cfg(feature = "dev")]
//! Lifecycle trace regression tests for superseded queued requests in
//! `yard_ui/spellcheck` (#78 part A): a group opens only for work that runs; a
//! request dropped before the worker reaches it opens no `spellcheck-check`
//! group and logs at `TRACE` only.
//!
//! Alone in this integration test binary because it installs a process-wide
//! tracing subscriber and diagnostic logger for the worker thread.
//!
//! Assumed seam on `SpellcheckBackend`: `pause_worker(&self) -> mpsc::Sender<()>`.

#[allow(dead_code)]
#[path = "support/spellcheck.rs"]
mod support;

use gpui::{TestAppContext, TestDispatcher};
use std::{
    collections::BTreeMap,
    fmt::Debug,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};
use support::*;
use tempfile::TempDir;
use tracing::{
    Event, Level, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
};
use tracing_subscriber::{Layer, layer::Context, prelude::*, registry::LookupSpan};
use yard_ui::{Spellcheck, SpellcheckBackend};

const CANARY_QUEUED: &str = "canaryqueued19f2";
const CANARY_SUPERSEDED: &str = "canarysuperseded28a3";
const CANARY_CANCELLED: &str = "canarycancelled37b4";

const ALL_CANARIES: [&str; 3] = [CANARY_QUEUED, CANARY_SUPERSEDED, CANARY_CANCELLED];

#[derive(Clone, Debug, Default)]
struct Fields {
    values: BTreeMap<String, String>,
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.values
            .insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.values
            .insert(field.name().to_owned(), format!("{value:?}"));
    }
}

#[derive(Clone, Debug)]
struct SpanRecord {
    id: Id,
    name: &'static str,
    #[allow(dead_code)]
    fields: Fields,
}

#[derive(Clone, Debug)]
struct EventRecord {
    target: &'static str,
    level: Level,
    #[allow(dead_code)]
    fields: Fields,
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    target: String,
    level: log::Level,
    #[allow(dead_code)]
    message: String,
}

#[derive(Clone, Debug, Default)]
struct Captured {
    spans: Vec<SpanRecord>,
    events: Vec<EventRecord>,
    diagnostics: Vec<DiagnosticRecord>,
}

impl Captured {
    fn groups(&self, name: &str) -> Vec<&SpanRecord> {
        self.spans.iter().filter(|span| span.name == name).collect()
    }

    fn ui_events(&self) -> impl Iterator<Item = &EventRecord> {
        self.events
            .iter()
            .filter(|event| event.target.starts_with("yard_ui"))
    }

    fn ui_diagnostics(&self) -> impl Iterator<Item = &DiagnosticRecord> {
        self.diagnostics
            .iter()
            .filter(|record| record.target.starts_with("yard_ui"))
    }

    fn assert_no_canaries(&self) {
        let dump = format!(
            "SPANS: {:?}\nEVENTS: {:?}\nDIAGNOSTICS: {:?}",
            self.spans, self.events, self.diagnostics
        );
        for canary in ALL_CANARIES {
            assert!(
                !dump.contains(canary),
                "planted user content {canary:?} leaked into logs:\n{dump}"
            );
        }
    }

    fn assert_no_warn_or_error(&self) {
        let bad_events: Vec<_> = self
            .ui_events()
            .filter(|event| matches!(event.level, Level::WARN | Level::ERROR))
            .collect();
        assert!(
            bad_events.is_empty(),
            "unexpected WARN/ERROR tracing events: {bad_events:#?}"
        );
        let bad_diags: Vec<_> = self
            .ui_diagnostics()
            .filter(|record| matches!(record.level, log::Level::Warn | log::Level::Error))
            .collect();
        assert!(
            bad_diags.is_empty(),
            "unexpected WARN/ERROR diagnostic logs: {bad_diags:#?}"
        );
    }
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

impl Trace {
    fn clear(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Captured::default();
    }

    fn take(&self) -> Captured {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl<S: Subscriber + for<'lookup> LookupSpan<'lookup>> Layer<S> for Trace {
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, _: Context<'_, S>) {
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .spans
            .push(SpanRecord {
                id: id.clone(),
                name: attrs.metadata().name(),
                fields,
            });
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, _: Context<'_, S>) {
        let mut data = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(span) = data.spans.iter_mut().rev().find(|span| span.id == *id) {
            values.record(&mut span.fields);
        }
    }

    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .events
            .push(EventRecord {
                target: event.metadata().target(),
                level: *event.metadata().level(),
                fields,
            });
    }
}

struct Diagnostics(Arc<Mutex<Captured>>);

impl log::Log for Diagnostics {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .diagnostics
            .push(DiagnosticRecord {
                target: record.target().to_owned(),
                level: record.level(),
                message: record.args().to_string(),
            });
    }

    fn flush(&self) {}
}

static LOGGER: OnceLock<Diagnostics> = OnceLock::new();
static TRACE: OnceLock<Trace> = OnceLock::new();
static CAPTURE: Mutex<()> = Mutex::new(());

fn capture() -> (MutexGuard<'static, ()>, &'static Trace) {
    let guard = CAPTURE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let trace = TRACE.get_or_init(|| {
        let trace = Trace::default();
        tracing::subscriber::set_global_default(tracing_subscriber::registry().with(trace.clone()))
            .expect("dedicated logging binary installs the global tracing subscriber");
        log::set_logger(LOGGER.get_or_init(|| Diagnostics(trace.0.clone())))
            .expect("dedicated logging binary installs the diagnostic logger");
        log::set_max_level(log::LevelFilter::Trace);
        trace
    });
    trace.clear();
    (guard, trace)
}

fn new_app(seed: u64, backend: &SpellcheckBackend, data_dir: &Path) -> TestAppContext {
    let mut cx = TestAppContext::build(TestDispatcher::new(seed), None);
    install(&mut cx, backend, data_dir);
    cx
}

#[test]
fn a_superseded_queued_check_opens_no_spellcheck_check_group() {
    let (_guard, trace) = capture();
    let data = TempDir::new().unwrap();
    let backend = memory(&["en-US"]);
    backend.misspell("en-US", CANARY_QUEUED, &[]);
    backend.misspell("en-US", CANARY_SUPERSEDED, &[]);

    {
        let mut cx = new_app(10, &backend, data.path());
        let field = ready_field(&mut cx, "en-US");
        trace.clear();

        // Hold the worker busy, queue a check, then invalidate it with newer text
        // before the worker ever reaches the queued job.
        let pause = backend.pause_worker();
        type_and_wait(&mut cx, &field, CANARY_QUEUED);
        set_text(&mut cx, &field, CANARY_SUPERSEDED);
        cx.run_until_parked();
        drop(pause);
        settle(&mut cx);

        assert!(
            checks(&backend).is_empty(),
            "the superseded queued check must never run on the backend"
        );
    }

    let captured = trace.take();
    assert!(
        captured.groups("spellcheck-check").is_empty(),
        "a check dropped before the worker runs must not open spellcheck-check: {:#?}",
        captured.spans
    );
    assert!(
        captured
            .ui_events()
            .any(|event| event.level == Level::TRACE),
        "a dropped queued check must log at TRACE: {:#?}",
        captured.events
    );
    captured.assert_no_warn_or_error();
    captured.assert_no_canaries();
}

#[test]
fn a_queued_check_cancelled_by_turning_off_opens_no_spellcheck_check_group() {
    let (_guard, trace) = capture();
    let data = TempDir::new().unwrap();
    let backend = memory(&["en-US"]);
    backend.misspell("en-US", CANARY_CANCELLED, &[]);

    {
        let mut cx = new_app(11, &backend, data.path());
        let field = ready_field(&mut cx, "en-US");
        trace.clear();

        let pause = backend.pause_worker();
        type_and_wait(&mut cx, &field, CANARY_CANCELLED);
        set_spellcheck(&mut cx, &field, Spellcheck::Off);
        cx.run_until_parked();
        drop(pause);
        settle(&mut cx);

        assert!(
            checks(&backend).is_empty(),
            "a check cancelled before the worker runs must never execute"
        );
    }

    let captured = trace.take();
    assert!(
        captured.groups("spellcheck-check").is_empty(),
        "a cancelled queued check must not open spellcheck-check: {:#?}",
        captured.spans
    );
    assert!(
        captured
            .ui_events()
            .any(|event| event.level == Level::TRACE),
        "a cancelled queued check must log at TRACE: {:#?}",
        captured.events
    );
    captured.assert_no_warn_or_error();
    captured.assert_no_canaries();
}
