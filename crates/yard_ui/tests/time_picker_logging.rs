//! Lifecycle trace, diagnostic log, and privacy tests for `TimePicker`
//! (`docs/src/development/date-pickers.md`, part B).
//!
//! Alone in this integration test binary because it installs a process-wide
//! diagnostic logger and captures `tracing` callsites under one shared lock.
//! Run 20 times to confirm zero flakiness.

#[allow(dead_code)]
#[path = "support/time_picker.rs"]
mod support;

use gpui::{
    TestAppContext,
    accesskit::{Action, ActionData},
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, Once},
};
use support::{Fixture, TimePickerConfig, hm, period_choices, spin_buttons, ymd};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_ui::TimeConstraints;

#[derive(Clone, Debug, Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    name: &'static str,
    target: &'static str,
    fields: Fields,
}

#[derive(Clone, Debug)]
struct EventRecord {
    group: Option<u64>,
    target: &'static str,
    level: Level,
    fields: Fields,
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    level: log::Level,
    line: String,
}

#[derive(Default)]
struct Capture {
    spans: Vec<SpanRecord>,
    entered: Vec<u64>,
    events: Vec<EventRecord>,
    diagnostics: Vec<DiagnosticRecord>,
}

impl Capture {
    fn has_group_with_debug(
        &self,
        span_name: &str,
        required_fields: &[(&str, &str)],
        require_non_empty_field: Option<&str>,
    ) -> bool {
        self.spans.iter().any(|span| {
            if span.name != span_name {
                return false;
            }
            let fields_match = required_fields.iter().all(|(key, expected)| {
                span.fields
                    .0
                    .get(*key)
                    .is_some_and(|actual| actual.trim_matches('"') == *expected)
            });
            let extra_present = require_non_empty_field.is_none_or(|key| {
                span.fields
                    .0
                    .get(key)
                    .is_some_and(|value| !value.trim_matches('"').is_empty())
            });
            fields_match
                && extra_present
                && self
                    .events
                    .iter()
                    .any(|event| event.group == Some(span.id) && event.level == Level::DEBUG)
        })
    }

    fn all_rendered_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for span in &self.spans {
            lines.push(format!(
                "SPAN {} {} {:?}",
                span.target, span.name, span.fields.0
            ));
        }
        for event in &self.events {
            lines.push(format!(
                "EVENT {} {:?} {:?}",
                event.target, event.level, event.fields.0
            ));
        }
        for diag in &self.diagnostics {
            lines.push(format!("LOG {:?} {}", diag.level, diag.line));
        }
        lines
    }
}

static LOGGING_LOCK: Mutex<()> = Mutex::new(());
static INIT_LOGGER: Once = Once::new();
static ACTIVE_CAPTURE: Mutex<Option<Arc<Mutex<Capture>>>> = Mutex::new(None);

struct DiagnosticLogger;

impl log::Log for DiagnosticLogger {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        let line = format!("{} {}", record.target(), record.args());
        if let Some(capture) = ACTIVE_CAPTURE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            capture
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .diagnostics
                .push(DiagnosticRecord {
                    level: record.level(),
                    line,
                });
        }
    }

    fn flush(&self) {}
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Capture>>);

impl Subscriber for Trace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let mut capture = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let id = capture.spans.len() as u64 + 1;
        capture.spans.push(SpanRecord {
            id,
            name: attributes.metadata().name(),
            target: attributes.metadata().target(),
            fields,
        });
        Id::from_u64(id)
    }

    fn record(&self, span: &Id, values: &Record<'_>) {
        let mut capture = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = capture.spans.get_mut(span.into_u64() as usize - 1) {
            values.record(&mut entry.fields);
        }
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut capture = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let group = event
            .parent()
            .map(Id::into_u64)
            .or_else(|| capture.entered.last().copied());
        capture.events.push(EventRecord {
            group,
            target: event.metadata().target(),
            level: *event.metadata().level(),
            fields,
        });
    }

    fn enter(&self, span: &Id) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entered
            .push(span.into_u64());
    }

    fn exit(&self, span: &Id) {
        let popped = self
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entered
            .pop();
        assert_eq!(popped, Some(span.into_u64()));
    }
}

fn lock_logging() -> MutexGuard<'static, ()> {
    let guard = LOGGING_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::default(), || {});
    INIT_LOGGER.call_once(|| {
        log::set_logger(&DiagnosticLogger).expect("install diagnostic logger");
        log::set_max_level(log::LevelFilter::Trace);
    });
    guard
}

fn capture_step<R>(body: impl FnOnce() -> R) -> (R, Capture) {
    let trace = Trace::default();
    *ACTIVE_CAPTURE.lock().unwrap_or_else(|e| e.into_inner()) = Some(trace.0.clone());
    let result = tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        body()
    });
    *ACTIVE_CAPTURE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let capture = Arc::try_unwrap(trace.0)
        .ok()
        .expect("sole capture handle")
        .into_inner()
        .unwrap_or_else(|e| e.into_inner());
    (result, capture)
}

#[gpui::test]
fn time_picker_logs_commit_and_refuse_at_debug_navigation_at_trace_and_leaks_no_planted_data(
    cx: &mut TestAppContext,
) {
    let _guard = lock_logging();

    const PLANTED_ID: &str = "planted-time-picker-id-73914";
    const PLANTED_LABEL: &str = "Planted Secret Medication Alarm";
    const PLANTED_HELP: &str = "Planted Confidential Shift Start";

    let initial = hm(14, 37); // 2:37 PM
    let min = hm(9, 13); // 9:13 AM
    let max = hm(17, 49); // 5:49 PM
    let weekend_date = ymd(2037, 11, 21); // Saturday

    let forbidden = [
        PLANTED_ID,
        PLANTED_LABEL,
        PLANTED_HELP,
        "14:37",
        "2:37",
        "15:28",
        "3:28",
        "16:28",
        "4:28",
        "09:13",
        "9:13",
        "17:49",
        "5:49",
        "18:52",
        "6:52",
        "25:67",
        "2037-11-21",
        "2037",
    ];

    let mut all_captured = Vec::new();
    let mut record_step = |step: &str, capture: Capture| {
        assert!(
            capture.events.iter().all(|e| e.level != Level::ERROR),
            "{step}: unexpected ERROR trace event: {:?}",
            capture.events
        );
        assert!(
            capture
                .diagnostics
                .iter()
                .all(|d| d.level != log::Level::Error),
            "{step}: unexpected ERROR diagnostic log: {:?}",
            capture.diagnostics
        );
        all_captured.extend(capture.all_rendered_lines());
    };

    let (mut fixture, setup_capture) = capture_step(|| {
        Fixture::open(
            cx,
            TimePickerConfig {
                id: PLANTED_ID.into(),
                label: PLANTED_LABEL.into(),
                help: Some(PLANTED_HELP.into()),
                value: Some(initial),
                constraints: TimeConstraints::new().min(min).max(max),
                ..TimePickerConfig::default()
            },
        )
    });
    record_step("setup", setup_capture);

    // 1. Segment navigation, stepping, and typing without commit: TRACE only from yard_ui.
    fixture.click("segment/hour");
    let ((), nav_capture) = capture_step(|| {
        fixture.key("right");
        fixture.key("right");
        fixture.key("left");
        fixture.key("up");
        fixture.key("down");
        fixture.type_text("28");
        fixture.key("escape");
    });
    let ui_nav_events: Vec<_> = nav_capture
        .events
        .iter()
        .filter(|event| event.target.starts_with("yard_ui"))
        .collect();
    assert!(
        ui_nav_events
            .iter()
            .any(|event| event.level == Level::TRACE),
        "segment navigation/editing must emit TRACE events: {ui_nav_events:?}"
    );
    assert!(
        ui_nav_events
            .iter()
            .all(|event| event.level == Level::TRACE),
        "pure segment navigation/editing must log only at TRACE, never DEBUG/INFO/WARN/ERROR: {ui_nav_events:?}"
    );
    record_step("navigation", nav_capture);

    // 2. Commit via keyboard Enter: picker-commit{kind = "time", via = ...} at DEBUG.
    fixture.click("segment/hour");
    fixture.type_text("03");
    fixture.key("right");
    fixture.type_text("28");
    let ((), commit_capture) = capture_step(|| {
        fixture.key("enter");
    });
    assert_eq!(fixture.value(), Some(hm(15, 28)));
    assert!(
        commit_capture.has_group_with_debug("picker-commit", &[("kind", "time")], Some("via")),
        "committing a time via Enter must emit picker-commit{{kind=\"time\", via}} at DEBUG: {:?}",
        commit_capture.all_rendered_lines()
    );
    record_step("commit-enter", commit_capture);

    // 3. Commit via accessibility Increment: picker-commit{kind = "time", via = ...} at DEBUG.
    let tree = fixture.a11y_snapshot();
    let (hour_id, _) = spin_buttons(&tree)[0];
    let ((), a11y_commit_capture) = capture_step(|| {
        assert!(fixture.dispatch_a11y(hour_id, Action::Increment, None));
    });
    assert_eq!(fixture.value(), Some(hm(16, 28)));
    assert!(
        a11y_commit_capture.has_group_with_debug("picker-commit", &[("kind", "time")], Some("via")),
        "committing a time via a11y must emit picker-commit{{kind=\"time\", via}} at DEBUG: {:?}",
        a11y_commit_capture.all_rendered_lines()
    );
    record_step("commit-a11y", a11y_commit_capture);

    // 4. Refusal (impossible minute 67): picker-refuse{kind = "time", reason = ...} at DEBUG.
    fixture.click("segment/minute");
    fixture.type_text("67");
    let ((), impossible_capture) = capture_step(|| {
        fixture.key("enter");
    });
    assert_eq!(fixture.value(), Some(hm(16, 28)));
    assert!(
        impossible_capture.has_group_with_debug(
            "picker-refuse",
            &[("kind", "time")],
            Some("reason"),
        ),
        "refusing impossible time must emit picker-refuse{{kind=\"time\", reason}} at DEBUG: {:?}",
        impossible_capture.all_rendered_lines()
    );
    record_step("refuse-impossible", impossible_capture);
    fixture.key("escape");

    // 5. Refusal (out-of-bounds 6:52 PM = 18:52 > 17:49): picker-refuse{kind = "time", reason = ...} at DEBUG.
    fixture.click("segment/hour");
    fixture.type_text("06");
    fixture.key("right");
    fixture.type_text("52");
    let ((), bounds_capture) = capture_step(|| {
        fixture.key("enter");
    });
    assert_eq!(fixture.value(), Some(hm(16, 28)));
    assert!(
        bounds_capture.has_group_with_debug("picker-refuse", &[("kind", "time")], Some("reason")),
        "refusing out-of-bounds time must emit picker-refuse{{kind=\"time\", reason}} at DEBUG: {:?}",
        bounds_capture.all_rendered_lines()
    );
    record_step("refuse-bounds", bounds_capture);
    fixture.key("escape");

    // 6. Refusal via accessibility AM click (16:28 -> 04:28 AM < 09:13 min) and out-of-bounds SetValue.
    let tree = fixture.a11y_snapshot();
    let am_id = period_choices(&tree).expect("en AM/PM choices").1[0].0;
    let ((), a11y_refuse_capture) = capture_step(|| {
        fixture.dispatch_a11y(am_id, Action::Click, None);
        fixture.dispatch_a11y(
            hour_id,
            Action::SetValue,
            Some(ActionData::NumericValue(13.)),
        );
    });
    assert!(
        a11y_refuse_capture.has_group_with_debug(
            "picker-refuse",
            &[("kind", "time")],
            Some("reason"),
        ),
        "refusing a11y time edit must emit picker-refuse{{kind=\"time\", reason}} at DEBUG: {:?}",
        a11y_refuse_capture.all_rendered_lines()
    );
    record_step("refuse-a11y", a11y_refuse_capture);

    // 7. Refusal under weekend-blocked date (2037-11-21 Saturday) does not leak the date.
    let ((), weekend_capture) = capture_step(|| {
        fixture.set_constraints(
            TimeConstraints::new()
                .min(min)
                .max(max)
                .no_weekends(true)
                .on_date(weekend_date),
        );
        fixture.click("segment/minute");
        fixture.key("up");
        fixture.key("enter");
    });
    assert!(
        weekend_capture.has_group_with_debug("picker-refuse", &[("kind", "time")], Some("reason"),),
        "refusing weekend-blocked time must emit picker-refuse{{kind=\"time\", reason}} at DEBUG: {:?}",
        weekend_capture.all_rendered_lines()
    );
    record_step("refuse-weekend", weekend_capture);

    // 8. Clear commits None at DEBUG.
    fixture.set_constraints(TimeConstraints::new().min(min).max(max));
    let ((), clear_capture) = capture_step(|| {
        fixture.click("clear");
    });
    assert_eq!(fixture.value(), None);
    assert!(
        clear_capture.has_group_with_debug("picker-commit", &[("kind", "time")], Some("via")),
        "clearing a time must emit picker-commit{{kind=\"time\", via}} at DEBUG: {:?}",
        clear_capture.all_rendered_lines()
    );
    record_step("clear", clear_capture);

    // 9. Privacy check: no planted caller ID, label, help, time, bound, or context date anywhere.
    for line in &all_captured {
        for secret in forbidden {
            assert!(
                !line.contains(secret),
                "planted sensitive token {secret:?} leaked into log/trace line: {line}"
            );
        }
    }
}

#[gpui::test]
fn clock_edge_refusals_log_picker_refuse_without_committing_or_leaking(cx: &mut TestAppContext) {
    let _guard = lock_logging();

    const PLANTED_ID: &str = "planted-edge-time-picker-88412";
    const PLANTED_LABEL: &str = "Planted Cutoff Time";
    const PLANTED_HELP: &str = "Planted Midnight Boundary Help";

    let forbidden = [
        PLANTED_ID,
        PLANTED_LABEL,
        PLANTED_HELP,
        "23:59",
        "00:00",
        "99",
    ];

    let mut all_captured = Vec::new();
    let mut check_clean = |step: &str, capture: &Capture| {
        assert!(
            capture.events.iter().all(|e| e.level != Level::ERROR),
            "{step}: unexpected ERROR trace event: {:?}",
            capture.events
        );
        assert!(
            capture
                .diagnostics
                .iter()
                .all(|d| d.level != log::Level::Error),
            "{step}: unexpected ERROR diagnostic log: {:?}",
            capture.diagnostics
        );
        assert!(
            !capture
                .spans
                .iter()
                .any(|span| span.name == "picker-commit"),
            "{step}: clock-edge refusal must never emit picker-commit: {:?}",
            capture.all_rendered_lines()
        );
        all_captured.extend(capture.all_rendered_lines());
    };

    let mut fixture = Fixture::open(
        cx,
        TimePickerConfig {
            id: PLANTED_ID.into(),
            label: PLANTED_LABEL.into(),
            help: Some(PLANTED_HELP.into()),
            value: Some(hm(23, 59)),
            ..TimePickerConfig::default()
        },
    );
    fixture.set_locale("vi");

    // 1. At 23:59 (vi), Up on minute emits picker-refuse and Enter afterwards emits no picker-commit.
    fixture.click("segment/minute");
    let ((), min_up) = capture_step(|| {
        fixture.key("up");
    });
    assert!(fixture.changes().is_empty());
    assert!(
        min_up.has_group_with_debug("picker-refuse", &[("kind", "time")], Some("reason")),
        "23:59 minute Up must emit picker-refuse{{kind=\"time\", reason}} at DEBUG: {:?}",
        min_up.all_rendered_lines()
    );
    check_clean("vi-23:59-min-up", &min_up);

    let ((), after_enter) = capture_step(|| {
        fixture.key("enter");
    });
    assert!(fixture.changes().is_empty());
    check_clean("vi-23:59-min-up-enter", &after_enter);

    // 2. Typing 99 then Up then Enter refuses with picker-refuse and never commits.
    fixture.key("escape");
    fixture.click("segment/minute");
    fixture.type_text("99");
    let ((), typed_up_enter) = capture_step(|| {
        fixture.key("up");
        fixture.key("enter");
    });
    assert!(fixture.changes().is_empty());
    assert!(
        typed_up_enter.has_group_with_debug("picker-refuse", &[("kind", "time")], Some("reason")),
        "typing 99 then Up must emit picker-refuse{{kind=\"time\", reason}} at DEBUG: {:?}",
        typed_up_enter.all_rendered_lines()
    );
    check_clean("vi-typed-99-up-enter", &typed_up_enter);
    fixture.key("escape");

    // 3. Accessibility Increment at 23:59 and Decrement at 00:00 emit picker-refuse at DEBUG.
    let tree = fixture.a11y_snapshot();
    let spins = spin_buttons(&tree);
    let (hour_id, _) = spins[0];
    let (minute_id, _) = spins[1];

    let ((), a11y_min_inc) = capture_step(|| {
        fixture.dispatch_a11y(minute_id, Action::Increment, None);
    });
    assert!(fixture.changes().is_empty());
    assert!(
        a11y_min_inc.has_group_with_debug("picker-refuse", &[("kind", "time")], Some("reason")),
        "a11y Increment at 23:59 minute must emit picker-refuse: {:?}",
        a11y_min_inc.all_rendered_lines()
    );
    check_clean("vi-a11y-min-inc", &a11y_min_inc);

    let ((), a11y_hour_inc) = capture_step(|| {
        fixture.dispatch_a11y(hour_id, Action::Increment, None);
    });
    assert!(fixture.changes().is_empty());
    assert!(
        a11y_hour_inc.has_group_with_debug("picker-refuse", &[("kind", "time")], Some("reason")),
        "a11y Increment at 23:59 hour must emit picker-refuse: {:?}",
        a11y_hour_inc.all_rendered_lines()
    );
    check_clean("vi-a11y-hour-inc", &a11y_hour_inc);

    fixture.set_value(Some(hm(0, 0)));
    let ((), a11y_min_dec) = capture_step(|| {
        fixture.dispatch_a11y(minute_id, Action::Decrement, None);
    });
    assert!(fixture.changes().is_empty());
    assert!(
        a11y_min_dec.has_group_with_debug("picker-refuse", &[("kind", "time")], Some("reason")),
        "a11y Decrement at 00:00 minute must emit picker-refuse: {:?}",
        a11y_min_dec.all_rendered_lines()
    );
    check_clean("vi-a11y-min-dec", &a11y_min_dec);

    let ((), a11y_hour_dec) = capture_step(|| {
        fixture.dispatch_a11y(hour_id, Action::Decrement, None);
    });
    assert!(fixture.changes().is_empty());
    assert!(
        a11y_hour_dec.has_group_with_debug("picker-refuse", &[("kind", "time")], Some("reason")),
        "a11y Decrement at 00:00 hour must emit picker-refuse: {:?}",
        a11y_hour_dec.all_rendered_lines()
    );
    check_clean("vi-a11y-hour-dec", &a11y_hour_dec);

    for line in &all_captured {
        for secret in forbidden {
            assert!(
                !line.contains(secret),
                "planted sensitive token {secret:?} leaked into log/trace line: {line}"
            );
        }
    }
}

#[gpui::test]
fn leaving_time_field_with_valid_draft_logs_picker_commit_via_blur_and_leaks_no_data(
    cx: &mut TestAppContext,
) {
    let _guard = lock_logging();

    const PLANTED_ID: &str = "planted-blur-time-id-62418";
    const PLANTED_LABEL: &str = "Planted Secret Blur Time Label";
    const PLANTED_HELP: &str = "Planted Secret Blur Time Help";

    let initial = hm(14, 37);
    let chosen = hm(14, 28);
    let forbidden = [
        PLANTED_ID,
        PLANTED_LABEL,
        PLANTED_HELP,
        "14:37",
        "2:37",
        "14:28",
        "2:28",
    ];

    let mut fixture = Fixture::open(
        cx,
        TimePickerConfig {
            id: PLANTED_ID.into(),
            label: PLANTED_LABEL.into(),
            help: Some(PLANTED_HELP.into()),
            value: Some(initial),
            ..TimePickerConfig::default()
        },
    );

    fixture.click("segment/minute");
    fixture.type_text("28");
    let ((), commit_capture) = capture_step(|| {
        fixture.click_raw("outside");
    });

    assert_eq!(fixture.changes(), vec![Some(chosen)]);
    assert_eq!(fixture.value(), Some(chosen));
    assert!(
        commit_capture
            .events
            .iter()
            .all(|e| e.level != Level::ERROR),
        "unexpected ERROR trace event: {:?}",
        commit_capture.events
    );
    assert!(
        commit_capture
            .diagnostics
            .iter()
            .all(|d| d.level != log::Level::Error),
        "unexpected ERROR diagnostic log: {:?}",
        commit_capture.diagnostics
    );
    assert!(
        commit_capture.has_group_with_debug(
            "picker-commit",
            &[("kind", "time"), ("via", "blur")],
            None,
        ),
        "leaving time field with a valid draft must emit picker-commit{{kind=\"time\", via=\"blur\"}} at DEBUG: {:?}",
        commit_capture.all_rendered_lines()
    );
    for line in commit_capture.all_rendered_lines() {
        for secret in forbidden {
            assert!(
                !line.contains(secret),
                "planted sensitive token {secret:?} leaked into log/trace line: {line}"
            );
        }
    }
}
