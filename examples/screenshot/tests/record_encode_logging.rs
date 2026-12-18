//! Dedicated logging test binary for GIF size-limit refusal.
//!
//! Kept in its own integration test file per `AGENTS.md` so no non-capturing
//! test runs in the same process and caches tracing callsites as disabled.
#![allow(unexpected_cfgs)]
#![cfg(feature = "record")]

#[path = "record_support/mod.rs"]
mod support;

use screenshot::record::{MAX_GIF_BYTES, write_gif};
use std::{
    collections::BTreeMap,
    fmt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use support::{extract_numbers, noisy_oversized_frames};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::with_default,
};

static LOG_TEST_LOCK: Mutex<()> = Mutex::new(());

type CapturedEventList = Arc<Mutex<Vec<CapturedEvent>>>;

#[derive(Debug, Clone)]
struct CapturedEvent {
    level: Level,
    fields: BTreeMap<String, String>,
}

#[derive(Default)]
struct FieldRecorder(BTreeMap<String, String>);

impl Visit for FieldRecorder {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }
}

struct EventCollector {
    events: CapturedEventList,
    next_id: AtomicU64,
}

impl EventCollector {
    fn new() -> (Self, CapturedEventList) {
        let events = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                events: Arc::clone(&events),
                next_id: AtomicU64::new(1),
            },
            events,
        )
    }
}

impl Subscriber for EventCollector {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        Id::from_u64(self.next_id.fetch_add(1, Ordering::Relaxed))
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut recorder = FieldRecorder::default();
        event.record(&mut recorder);
        self.events.lock().unwrap().push(CapturedEvent {
            level: *event.metadata().level(),
            fields: recorder.0,
        });
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}

#[test]
fn oversized_gif_refusal_logs_error_with_size_and_writes_no_file() {
    let _guard = LOG_TEST_LOCK.lock().unwrap();
    let (collector, events) = EventCollector::new();
    let folder = tempfile::tempdir().expect("tempdir creates");
    let out = folder.path().join("oversized.gif");
    let frames = noisy_oversized_frames();

    let result = with_default(collector, || {
        let _group = tracing::info_span!(
            "tour-record",
            tour = "recorder_fixture",
            case = "size-limit"
        )
        .entered();
        write_gif(&frames, &out)
    });

    let err = result.expect_err("oversized GIF must be refused");
    assert!(!out.exists(), "refused GIF must not create an output file");
    assert!(
        extract_numbers(&err)
            .into_iter()
            .any(|n| n > MAX_GIF_BYTES as u64),
        "error must name the oversized size, got: {err}"
    );

    let captured = events.lock().unwrap();
    let has_size_error = captured.iter().any(|ev| {
        if ev.level != Level::ERROR {
            return false;
        }
        ev.fields
            .values()
            .flat_map(|value| extract_numbers(value))
            .any(|n| n > MAX_GIF_BYTES as u64)
    });
    assert!(
        has_size_error,
        "expected an ERROR event naming the oversized byte count (> {MAX_GIF_BYTES}), captured: {captured:?}"
    );
}
