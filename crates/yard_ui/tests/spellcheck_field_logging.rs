//! Lifecycle trace, diagnostic log, and privacy tests for field-level
//! spellcheck (#78 part B): verifies logging is unchanged from part A when
//! spelling runs through `TextInput`, `TextArea`, and `TextField`, and that no
//! field text, password, placeholder, or IME preedit ever appears in any log.
//!
//! Captures worker-thread work across all threads and drops each app before release.
//!
//! Assumed API and seams are documented in `support/spellcheck_fields.rs`.

#[allow(dead_code)]
#[path = "support/spellcheck_fields.rs"]
mod support;

use gpui::{EntityInputHandler as _, TestAppContext, TestDispatcher};
use std::collections::BTreeMap;
use support::*;
use tracing::Level;
yard_log_capture::install_before_main!();
use yard_ui::{
    SPELLCHECK_DELAY, Spellcheck, SpellcheckUnavailable, TextArea, TextField, TextInput,
};

const CANARY_INPUT_TYPO: &str = "fieldcanaryinput11a2";
const CANARY_AREA_TYPO: &str = "fieldcanaryarea22b3";
const CANARY_FIELD_TYPO: &str = "fieldcanaryfield33c4";
const CANARY_SECRET: &str = "fieldcanarysecret44d5";
const CANARY_PLACEHOLDER: &str = "fieldcanaryplace55e6";
const CANARY_IME: &str = "fieldcanaryime66f7";
const CANARY_STALE: &str = "fieldcanarystale77a8";
const CANARY_FRESH: &str = "fieldcanaryfresh88b9";

const ALL_CANARIES: [&str; 8] = [
    CANARY_INPUT_TYPO,
    CANARY_AREA_TYPO,
    CANARY_FIELD_TYPO,
    CANARY_SECRET,
    CANARY_PLACEHOLDER,
    CANARY_IME,
    CANARY_STALE,
    CANARY_FRESH,
];

#[derive(Clone, Debug, Default)]
struct Fields {
    values: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    name: String,
    #[allow(dead_code)]
    target: String,
    level: Level,
    fields: Fields,
    entered: bool,
}

impl SpanRecord {
    fn field(&self, key: &str) -> Option<&str> {
        self.fields
            .values
            .get(key)
            .map(|value| value.trim_matches('"'))
    }
}

#[derive(Clone, Debug)]
struct EventRecord {
    target: String,
    level: Level,
    stack: Vec<u64>,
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

    fn events_in(&self, span: &SpanRecord) -> Vec<&EventRecord> {
        self.events
            .iter()
            .filter(|event| event.stack.contains(&span.id))
            .collect()
    }

    fn spellcheck_events(&self) -> impl Iterator<Item = &EventRecord> {
        self.events
            .iter()
            .filter(|event| event.target.contains("spellcheck"))
    }

    fn ui_warn_or_error_events(&self) -> Vec<&EventRecord> {
        self.events
            .iter()
            .filter(|event| {
                event.target.starts_with("yard_ui")
                    && matches!(event.level, Level::WARN | Level::ERROR)
            })
            .collect()
    }

    fn ui_warn_or_error_diagnostics(&self) -> Vec<&DiagnosticRecord> {
        self.diagnostics
            .iter()
            .filter(|record| {
                record.target.starts_with("yard_ui")
                    && matches!(record.level, log::Level::Warn | log::Level::Error)
            })
            .collect()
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
        let bad_events = self.ui_warn_or_error_events();
        assert!(
            bad_events.is_empty(),
            "unexpected WARN/ERROR tracing events: {bad_events:#?}"
        );
        let bad_diags = self.ui_warn_or_error_diagnostics();
        assert!(
            bad_diags.is_empty(),
            "unexpected WARN/ERROR diagnostic logs: {bad_diags:#?}"
        );
    }
}

fn has_count_field(fields: &Fields) -> bool {
    fields
        .values
        .iter()
        .any(|(key, value)| key != "message" && value.trim().parse::<u64>().is_ok())
}

#[test]
fn field_spellcheck_keeps_part_a_groups_and_never_logs_user_text() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let since = std::cell::Cell::new(0);
        let backend = memory(&["en-US"]);
        backend.misspell("en-US", CANARY_INPUT_TYPO, &[]);
        backend.misspell("en-US", CANARY_AREA_TYPO, &[]);
        backend.misspell("en-US", CANARY_FIELD_TYPO, &[]);
        backend.misspell("en-US", CANARY_SECRET, &[]);
        backend.misspell("en-US", CANARY_PLACEHOLDER, &[]);
        backend.misspell("en-US", CANARY_IME, &[]);

        {
            // TextInput: check + IME + turn off.
            let mut cx = TestAppContext::build(TestDispatcher::new(0), None);
            let mut h = FieldHarness::open(&mut cx, backend.clone(), 360., None, |window, cx| {
                TextInput::new(window, cx)
                    .placeholder(CANARY_PLACEHOLDER)
                    .spellcheck(language("en-US"))
            });
            wait_until_visual(&mut h.view, "TextInput ready", |view| {
                h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
            });
            h.update(|input, _, cx| input.set_text(CANARY_INPUT_TYPO, cx));
            advance_for_check(&mut h.view);
            wait_for_checks_visual(&mut h.view, &backend, 1);
            wait_until_visual(&mut h.view, "TextInput underline", |view| {
                wavy_underlines(view).len() == 1
            });
            h.update(|input, window, cx| {
                input.replace_and_mark_text_in_range(None, CANARY_IME, None, window, cx);
            });
            h.draw();
            h.update(|input, _, cx| input.set_spellcheck(Spellcheck::Off, cx));
            settle_visual(&mut h.view);
        }

        {
            // TextArea + masked TextField (secret must never be checked or logged).
            let mut cx = TestAppContext::build(TestDispatcher::new(1), None);
            let mut h = FieldHarness::open(&mut cx, backend.clone(), 360., None, |window, cx| {
                TextArea::new(window, cx)
                    .rows(3)
                    .placeholder(CANARY_PLACEHOLDER)
                    .spellcheck(language("en-US"))
            });
            wait_until_visual(&mut h.view, "TextArea ready", |view| {
                h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
            });
            h.update(|area, _, cx| area.set_text(CANARY_AREA_TYPO, cx));
            advance_for_check(&mut h.view);
            wait_for_checks_visual(&mut h.view, &backend, 2);
            wait_until_visual(&mut h.view, "TextArea underline", |view| {
                wavy_underlines(view).len() == 1
            });
            settle_visual(&mut h.view);
        }

        {
            // TextField with real typo, plus masked TextField with secret.
            let mut cx = TestAppContext::build(TestDispatcher::new(2), None);
            let mut h = FieldHarness::open(&mut cx, backend.clone(), 360., None, |window, cx| {
                TextField::new(window, cx)
                    .label("Field")
                    .spellcheck(language("en-US"))
            });
            wait_until_visual(&mut h.view, "TextField ready", |view| {
                h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
            });
            h.update(|field, _, cx| field.set_text(CANARY_FIELD_TYPO, cx));
            advance_for_check(&mut h.view);
            wait_for_checks_visual(&mut h.view, &backend, 3);
            wait_until_visual(&mut h.view, "TextField underline", |view| {
                wavy_underlines(view).len() == 1
            });

            // Mask the inner input and put a secret in it.
            let inner = h
                .entity
                .read_with(&h.view, |field, _| field.input().clone());
            h.view.update(|_, cx| {
                inner.update(cx, |input, cx| {
                    input.set_masked(true, cx);
                    input.set_text(CANARY_SECRET, cx);
                });
            });
            advance_for_check(&mut h.view);
            settle_visual(&mut h.view);
        }

        let captured = {
            let captured = snapshot(trace, since.get());
            since.set(mark(trace));
            captured
        };

        let discovers = captured.groups("spellcheck-discover");
        assert!(
            !discovers.is_empty(),
            "expected spellcheck-discover groups: {:#?}",
            captured.spans
        );
        for span in &discovers {
            assert_eq!(span.level, Level::INFO);
            assert!(span.entered);
            assert_eq!(span.field("backend"), Some("memory"));
        }

        let check_groups = captured.groups("spellcheck-check");
        assert_eq!(
            check_groups.len(),
            3,
            "expected exactly 3 spellcheck-check groups (one per enabled field, none for masked/IME): {check_groups:#?}"
        );
        for span in &check_groups {
            assert_eq!(span.level, Level::INFO);
            assert!(span.entered);
            assert_eq!(span.field("backend"), Some("memory"));
            let debug_events: Vec<_> = captured
                .events_in(span)
                .into_iter()
                .filter(|event| event.level == Level::DEBUG)
                .collect();
            assert!(
                debug_events
                    .iter()
                    .any(|event| has_count_field(&event.fields)),
                "spellcheck-check must log counts at DEBUG: {debug_events:#?}"
            );
        }

        captured.assert_no_warn_or_error();
        captured.assert_no_canaries();
        trace.assert_absent(&ALL_CANARIES, "spellcheck privacy");
    });
}

#[test]
fn field_unavailable_language_and_dropped_late_result_log_as_in_part_a() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let since = std::cell::Cell::new(0);
        let backend = memory(&["en-US"]);

        {
            let mut cx = TestAppContext::build(TestDispatcher::new(3), None);
            let mut h = FieldHarness::open(&mut cx, backend.clone(), 360., None, |window, cx| {
                TextField::new(window, cx)
                    .label("Vietnamese")
                    .spellcheck(language("vi-VN"))
            });
            wait_until_visual(&mut h.view, "unavailable status", |view| {
                h.entity.read_with(view, |e, cx| e.spellcheck_status(cx))
                    == unavailable(SpellcheckUnavailable::NoLanguage)
            });
            settle_visual(&mut h.view);
        }
        let unavailable_capture = {
            let captured = snapshot(trace, since.get());
            since.set(mark(trace));
            captured
        };

        assert!(
            unavailable_capture
                .spellcheck_events()
                .any(|event| event.level == Level::INFO),
            "unavailable language on a field must log at INFO: {:#?}",
            unavailable_capture.events
        );
        unavailable_capture.assert_no_warn_or_error();

        // Dropped late result on a TextArea logs at TRACE only, with no user text.
        let dropped_capture;
        {
            let backend = memory(&["en-US"]);
            backend.set_manual(true);
            let mut cx = TestAppContext::build(TestDispatcher::new(4), None);
            let mut h = FieldHarness::open(&mut cx, backend.clone(), 360., None, |window, cx| {
                TextArea::new(window, cx)
                    .rows(3)
                    .spellcheck(language("en-US"))
            });
            wait_until_visual(&mut h.view, "TextArea ready", |view| {
                h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
            });

            h.update(|area, _, cx| area.set_text(CANARY_STALE, cx));
            advance_for_check(&mut h.view);
            let stale = take_pending_visual(&mut h.view, &backend);

            h.update(|area, _, cx| area.set_text(CANARY_FRESH, cx));
            h.draw();

            since.set(mark(trace));
            stale.reply_utf16(std::iter::once(0..CANARY_STALE.len()).collect());
            settle_visual(&mut h.view);
            dropped_capture = {
                let captured = snapshot(trace, since.get());
                since.set(mark(trace));
                captured
            };

            // Drain the fresh check cleanly before teardown.
            h.view.executor().advance_clock(SPELLCHECK_DELAY);
            h.draw();
            if let Some(fresh) = backend.take_pending_check() {
                fresh.reply_utf16(Vec::new());
            }
            settle_visual(&mut h.view);
        }

        assert!(
            dropped_capture
                .spellcheck_events()
                .any(|event| event.level == Level::TRACE),
            "dropped late result in TextArea must log at TRACE: {:#?}",
            dropped_capture.events
        );
        dropped_capture.assert_no_warn_or_error();
        dropped_capture.assert_no_canaries();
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
                id: g.id,
                name: g.name.clone(),
                target: g.target.clone(),
                level: g.level,
                entered: g.entered,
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
                stack: ancestors(&groups, l.group),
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

fn ancestors(groups: &[yard_log_capture::TraceGroup], mut id: Option<u64>) -> Vec<u64> {
    let mut stack = Vec::new();
    while let Some(current) = id {
        stack.push(current);
        id = groups
            .iter()
            .find(|g| g.id == current)
            .and_then(|g| g.parent);
    }
    stack
}
