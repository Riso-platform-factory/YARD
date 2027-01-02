//! Lifecycle trace regression tests for superseded queued requests in
//! `yard_ui/spellcheck` (#78 part A): a group opens only for work that runs; a
//! request dropped before the worker reaches it opens no `spellcheck-check`
//! group and logs at `TRACE` only.
//!
//! Captures worker-thread work across all threads.
//!
//! Assumed seam on `SpellcheckBackend`: `pause_worker(&self) -> mpsc::Sender<()>`.

#[allow(dead_code)]
#[path = "support/spellcheck.rs"]
mod support;

use gpui::{TestAppContext, TestDispatcher};
use std::{collections::BTreeMap, path::Path};
use support::*;
use tempfile::TempDir;
use tracing::Level;
yard_log_capture::install_before_main!();
use yard_ui::{Spellcheck, SpellcheckBackend};

const CANARY_QUEUED: &str = "canaryqueued19f2";
const CANARY_SUPERSEDED: &str = "canarysuperseded28a3";
const CANARY_CANCELLED: &str = "canarycancelled37b4";

const ALL_CANARIES: [&str; 3] = [CANARY_QUEUED, CANARY_SUPERSEDED, CANARY_CANCELLED];

#[derive(Clone, Debug, Default)]
struct Fields {
    #[expect(dead_code, reason = "Fields are inspected by privacy debug dumps")]
    values: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct SpanRecord {
    name: String,
    #[allow(dead_code)]
    fields: Fields,
}

#[derive(Clone, Debug)]
struct EventRecord {
    target: String,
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

fn new_app(seed: u64, backend: &SpellcheckBackend, data_dir: &Path) -> TestAppContext {
    let mut cx = TestAppContext::build(TestDispatcher::new(seed), None);
    install(&mut cx, backend, data_dir);
    cx
}

#[test]
fn a_superseded_queued_check_opens_no_spellcheck_check_group() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let since = std::cell::Cell::new(0);
        let data = TempDir::new().unwrap();
        let backend = memory(&["en-US"]);
        backend.misspell("en-US", CANARY_QUEUED, &[]);
        backend.misspell("en-US", CANARY_SUPERSEDED, &[]);

        {
            let mut cx = new_app(10, &backend, data.path());
            let field = ready_field(&mut cx, "en-US");
            since.set(mark(trace));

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

        let captured = {
            let captured = snapshot(trace, since.get());
            since.set(mark(trace));
            captured
        };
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
        trace.assert_absent(&ALL_CANARIES, "spellcheck privacy");
    });
}

#[test]
fn a_queued_check_cancelled_by_turning_off_opens_no_spellcheck_check_group() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let since = std::cell::Cell::new(0);
        let data = TempDir::new().unwrap();
        let backend = memory(&["en-US"]);
        backend.misspell("en-US", CANARY_CANCELLED, &[]);

        {
            let mut cx = new_app(11, &backend, data.path());
            let field = ready_field(&mut cx, "en-US");
            since.set(mark(trace));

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

        let captured = {
            let captured = snapshot(trace, since.get());
            since.set(mark(trace));
            captured
        };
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
        trace.assert_absent(&ALL_CANARIES, "spellcheck privacy");
    });
}

fn snapshot(trace: &yard_log_capture::Trace, since: u64) -> Captured {
    trace.assert_absent(&ALL_CANARIES, "spellcheck privacy");
    let groups = trace.groups();
    Captured {
        spans: groups
            .iter()
            .filter(|g| g.order > since)
            .cloned()
            .map(|g| SpanRecord {
                name: g.name.clone(),
                fields: Fields { values: g.fields },
            })
            .collect(),
        events: trace
            .lines()
            .into_iter()
            .filter(|l| l.order > since)
            .map(|l| EventRecord {
                target: l.target,
                level: l.level,
                fields: Fields {
                    values: {
                        let mut fields = l.fields;
                        fields.insert("message".into(), l.message);
                        fields
                    },
                },
            })
            .collect(),
        diagnostics: trace
            .records()
            .into_iter()
            .filter(|r| r.order > since)
            .map(|r| DiagnosticRecord {
                target: r.target,
                level: r.level,
                message: r.message,
            })
            .collect(),
    }
}

fn mark(trace: &yard_log_capture::Trace) -> u64 {
    trace
        .groups()
        .iter()
        .map(|g| g.order)
        .chain(trace.lines().iter().map(|l| l.order))
        .chain(trace.records().iter().map(|r| r.order))
        .max()
        .unwrap_or(0)
}
