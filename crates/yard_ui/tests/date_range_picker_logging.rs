#![cfg(feature = "dev")]

//! Lifecycle trace, diagnostic log, and privacy tests for `DateRangePicker`
//! (`docs/src/development/date-pickers.md`, part C).
//!
//! Alone in this integration test binary because it installs a process-wide
//! diagnostic logger and captures `tracing` callsites under one shared lock.
//! Run 20 times to confirm zero flakiness.

#[allow(dead_code)]
#[path = "support/date_range_picker.rs"]
mod support;

use gpui::{TestAppContext, accesskit::Action};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, Once},
};
use support::{Fixture, RangePickerConfig, active_day_matches, day_cell_for, range, ymd};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_ui::DateConstraints;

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
fn date_range_picker_logs_open_commit_refuse_dismiss_at_debug_navigation_at_trace_and_leaks_no_data(
    cx: &mut TestAppContext,
) {
    let _guard = lock_logging();

    const PLANTED_ID: &str = "planted-range-picker-id-64289";
    const PLANTED_LABEL: &str = "Planted Secret Audit Window";
    const PLANTED_HELP: &str = "Planted Confidential Fiscal Period";

    // November 2037 calendar:
    // Thu 12, Fri 13, Mon 16, Tue 17, Wed 18 (blackout), Thu 19, Fri 20,
    // Sat 21 (weekend), Sun 22 (weekend), Mon 23, Tue 24, Wed 25.
    let initial = range(ymd(2037, 11, 12), ymd(2037, 11, 13));
    let min = ymd(2037, 11, 10);
    let max = ymd(2037, 11, 28);
    let today = ymd(2037, 11, 12);
    let blackout = ymd(2037, 11, 18); // Wednesday
    let weekend = ymd(2037, 11, 21); // Saturday
    let chosen_start = ymd(2037, 11, 23); // Monday
    let chosen_end = ymd(2037, 11, 25); // Wednesday

    let forbidden = [
        PLANTED_ID,
        PLANTED_LABEL,
        PLANTED_HELP,
        "2037",
        "2037-11-10",
        "2037-11-12",
        "2037-11-13",
        "2037-11-17",
        "2037-11-18",
        "2037-11-19",
        "2037-11-20",
        "2037-11-21",
        "2037-11-23",
        "2037-11-25",
        "2037-11-28",
        "November",
        "Tháng 11",
        "نوامبر",
        "۲۰۳۷",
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
            RangePickerConfig {
                id: PLANTED_ID.into(),
                label: PLANTED_LABEL.into(),
                help: Some(PLANTED_HELP.into()),
                value: Some(initial),
                today: Some(today),
                constraints: DateConstraints::new()
                    .min(min)
                    .max(max)
                    .disabled_dates([blackout])
                    .no_weekends(true),
                ..RangePickerConfig::default()
            },
        )
    });
    record_step("setup", setup_capture);

    // 1. Open calendar: picker-open{kind = "range"} at DEBUG.
    let ((), open_capture) = capture_step(|| {
        fixture.open_calendar();
    });
    assert!(
        open_capture.has_group_with_debug("picker-open", &[("kind", "range")], None),
        "opening range calendar must emit picker-open{{kind=\"range\"}} with DEBUG event: {:?}",
        open_capture.all_rendered_lines()
    );
    record_step("open", open_capture);

    // 2. Navigation & hover preview only: TRACE only from yard_ui.
    let ((), nav_capture) = capture_step(|| {
        fixture.key("right");
        fixture.key("down");
        fixture.key("left");
        fixture.key("home");
        fixture.key("end");
        fixture.hover_day(chosen_end);
        fixture.leave_hover();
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
        "range calendar navigation must emit TRACE events: {ui_nav_events:?}"
    );
    assert!(
        ui_nav_events
            .iter()
            .all(|event| event.level == Level::TRACE),
        "pure range calendar navigation must log only at TRACE, never DEBUG/INFO/WARN/ERROR: {ui_nav_events:?}"
    );
    record_step("navigation", nav_capture);

    // 3a. Refusal on disabled blackout day directly: picker-refuse{kind="range", reason="blackout"} at DEBUG.
    let ((), blackout_day_capture) = capture_step(|| {
        fixture.click_day(blackout);
        let tree = fixture.a11y_snapshot();
        if let Some((blackout_id, _)) = day_cell_for(&tree, "en", blackout) {
            fixture.dispatch_a11y(blackout_id, Action::Click, None);
        }
    });
    assert!(
        blackout_day_capture.has_group_with_debug(
            "picker-refuse",
            &[("kind", "range"), ("reason", "blackout")],
            None,
        ),
        "refusing blackout day must emit picker-refuse{{kind=\"range\", reason=\"blackout\"}} at DEBUG: {:?}",
        blackout_day_capture.all_rendered_lines()
    );
    record_step("refuse-blackout-day", blackout_day_capture);

    // 3b. Refusal on span containing blackout day: picker-refuse{kind="range", reason="blackout"} at DEBUG.
    fixture.click_day(ymd(2037, 11, 17)); // Tuesday (valid start)
    let ((), blackout_span_capture) = capture_step(|| {
        fixture.click_day(ymd(2037, 11, 19)); // Thursday (crosses Wed Nov 18 blackout)
    });
    assert!(
        blackout_span_capture.has_group_with_debug(
            "picker-refuse",
            &[("kind", "range"), ("reason", "blackout")],
            None,
        ),
        "refusing span containing blackout day must emit picker-refuse{{kind=\"range\", reason=\"blackout\"}} at DEBUG: {:?}",
        blackout_span_capture.all_rendered_lines()
    );
    record_step("refuse-blackout-span", blackout_span_capture);

    // 4a. Refusal on excluded weekend day directly: picker-refuse{kind="range", reason="weekend"} at DEBUG.
    fixture.key("escape");
    fixture.open_calendar();
    let ((), weekend_day_capture) = capture_step(|| {
        fixture.click_day(weekend);
    });
    assert!(
        weekend_day_capture.has_group_with_debug(
            "picker-refuse",
            &[("kind", "range"), ("reason", "weekend")],
            None,
        ),
        "refusing weekend day must emit picker-refuse{{kind=\"range\", reason=\"weekend\"}} at DEBUG: {:?}",
        weekend_day_capture.all_rendered_lines()
    );
    record_step("refuse-weekend-day", weekend_day_capture);

    // 4b. Refusal on span containing excluded weekend: picker-refuse{kind="range", reason="weekend"} at DEBUG.
    fixture.click_day(ymd(2037, 11, 20)); // Friday (valid start)
    let ((), weekend_refuse_capture) = capture_step(|| {
        fixture.click_day(ymd(2037, 11, 23)); // Monday (crosses Sat/Sun weekend)
    });
    assert!(
        weekend_refuse_capture.has_group_with_debug(
            "picker-refuse",
            &[("kind", "range"), ("reason", "weekend")],
            None,
        ),
        "refusing span containing excluded weekend must emit picker-refuse{{kind=\"range\", reason=\"weekend\"}} at DEBUG: {:?}",
        weekend_refuse_capture.all_rendered_lines()
    );
    record_step("refuse-weekend-span", weekend_refuse_capture);

    // 5. Commit valid range via Apply: picker-commit{kind="range", via=...} at DEBUG.
    fixture.key("escape");
    fixture.open_calendar();
    fixture.click_day(chosen_start);
    fixture.click_day(chosen_end);
    let ((), commit_capture) = capture_step(|| {
        fixture.click("calendar/apply");
    });
    assert_eq!(fixture.value(), Some(range(chosen_start, chosen_end)));
    assert!(
        commit_capture.has_group_with_debug("picker-commit", &[("kind", "range")], Some("via")),
        "applying a range must emit picker-commit{{kind=\"range\", via}} at DEBUG: {:?}",
        commit_capture.all_rendered_lines()
    );
    record_step("commit-apply", commit_capture);

    // 6. Clear commits None at DEBUG: picker-commit{kind="range", via=...}.
    let ((), clear_capture) = capture_step(|| {
        fixture.click("clear");
    });
    assert_eq!(fixture.value(), None);
    assert!(
        clear_capture.has_group_with_debug("picker-commit", &[("kind", "range")], Some("via")),
        "clearing a range must emit picker-commit{{kind=\"range\", via}} at DEBUG: {:?}",
        clear_capture.all_rendered_lines()
    );
    record_step("commit-clear", clear_capture);

    // 7. Dismiss via Escape: picker-dismiss{kind="range", reason="escape"} at DEBUG.
    let ((), escape_capture) = capture_step(|| {
        fixture.open_calendar();
        fixture.click_day(chosen_start);
        fixture.key("escape");
    });
    assert!(
        escape_capture.has_group_with_debug(
            "picker-dismiss",
            &[("kind", "range"), ("reason", "escape")],
            None,
        ),
        "dismissing range calendar with Escape must emit picker-dismiss{{kind=\"range\", reason=\"escape\"}} at DEBUG: {:?}",
        escape_capture.all_rendered_lines()
    );
    record_step("dismiss-escape", escape_capture);

    // 8. Dismiss via Tab: picker-dismiss{kind="range", reason="tab"} at DEBUG.
    let ((), tab_capture) = capture_step(|| {
        fixture.open_calendar();
        fixture.click_day(chosen_start);
        fixture.key("tab");
    });
    assert!(
        tab_capture.has_group_with_debug(
            "picker-dismiss",
            &[("kind", "range"), ("reason", "tab")],
            None,
        ),
        "dismissing range calendar with Tab must emit picker-dismiss{{kind=\"range\", reason=\"tab\"}} at DEBUG: {:?}",
        tab_capture.all_rendered_lines()
    );
    record_step("dismiss-tab", tab_capture);

    // 9. Dismiss by clicking outside: picker-dismiss{kind="range", reason=...} at DEBUG.
    let ((), outside_capture) = capture_step(|| {
        fixture.open_calendar();
        fixture.click_day(chosen_start);
        fixture.click_raw("outside");
    });
    assert!(
        outside_capture.has_group_with_debug(
            "picker-dismiss",
            &[("kind", "range")],
            Some("reason")
        ),
        "dismissing range calendar by clicking outside must emit picker-dismiss{{kind=\"range\", reason}} at DEBUG: {:?}",
        outside_capture.all_rendered_lines()
    );
    record_step("dismiss-outside", outside_capture);

    // 10. Privacy check: no planted ID, label, help, date, year, or month name in any line.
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
fn date_range_picker_tooltips_on_trigger_month_buttons_and_described_days_leak_no_text(
    cx: &mut TestAppContext,
) {
    let _guard = lock_logging();

    let initial = range(ymd(2037, 11, 12), ymd(2037, 11, 13));
    let today = ymd(2037, 11, 12);
    let blackout = ymd(2037, 11, 18);
    let weekend = ymd(2037, 11, 21);

    let mut fixture = Fixture::open(
        cx,
        RangePickerConfig {
            id: "range-tooltip-privacy-picker".into(),
            label: "Secret Audit Range".into(),
            value: Some(initial),
            today: Some(today),
            constraints: DateConstraints::new()
                .min(ymd(2037, 10, 1))
                .max(ymd(2037, 12, 31))
                .disabled_dates([blackout])
                .no_weekends(true),
            ..RangePickerConfig::default()
        },
    );

    let (trigger_tip, prev_tip, next_tip, today_tip, blackout_tip, weekend_tip) =
        fixture.visual.read(|cx| {
            (
                yard_i18n::t(cx, "yard_ui.date_picker_calendar").to_string(),
                yard_i18n::t(cx, "yard_ui.date_picker_previous_month").to_string(),
                yard_i18n::t(cx, "yard_ui.date_picker_next_month").to_string(),
                yard_i18n::t(cx, "yard_ui.date_picker_today").to_string(),
                yard_i18n::t(cx, "yard_ui.date_picker_blackout").to_string(),
                yard_i18n::t(cx, "yard_ui.date_picker_weekend").to_string(),
            )
        });
    let forbidden_texts = [
        trigger_tip.as_str(),
        prev_tip.as_str(),
        next_tip.as_str(),
        today_tip.as_str(),
        blackout_tip.as_str(),
        weekend_tip.as_str(),
        "Secret Audit Range",
        "range-tooltip-privacy-picker",
        "2037",
    ];

    let check_tooltip_hover = |fixture: &mut Fixture,
                               selector: &str,
                               shown_text: &str,
                               name: &str| {
        fixture.leave_hover();
        let ((), capture) = capture_step(|| {
            fixture.hover_past_tooltip_delay(selector);
        });
        assert!(
            capture.events.iter().all(|e| e.level != Level::ERROR),
            "{name}: unexpected ERROR trace event: {:?}",
            capture.events
        );
        assert!(
            capture
                .diagnostics
                .iter()
                .all(|d| d.level != log::Level::Error),
            "{name}: unexpected ERROR diagnostic log: {:?}",
            capture.diagnostics
        );
        let tooltip_spans: Vec<_> = capture
            .spans
            .iter()
            .filter(|span| span.name == "tooltip-show")
            .collect();
        assert!(
            !tooltip_spans.is_empty(),
            "{name}: hovering past the tooltip delay must actually show a tooltip (expected tooltip-show span): {:?}",
            capture.all_rendered_lines()
        );
        for span in &tooltip_spans {
            assert!(
                !span.fields.0.contains_key("title"),
                "{name}: tooltip-show span must use private builder without title field: {span:?}"
            );
        }
        let lines = capture.all_rendered_lines();
        for line in &lines {
            assert!(
                !line.contains(shown_text),
                "{name}: tooltip display text {shown_text:?} leaked into captured line: {line}"
            );
            for forbidden in forbidden_texts {
                assert!(
                    !line.contains(forbidden),
                    "{name}: forbidden picker/tooltip text {forbidden:?} leaked into captured line: {line}"
                );
            }
        }
    };

    let trigger_sel = fixture.selector("trigger");
    check_tooltip_hover(&mut fixture, &trigger_sel, &trigger_tip, "trigger");

    fixture.open_calendar();
    let prev_sel = fixture.selector("calendar/prev-month");
    let next_sel = fixture.selector("calendar/next-month");
    let blackout_sel = fixture.day_selector(blackout);
    let weekend_sel = fixture.day_selector(weekend);
    let today_sel = fixture.day_selector(today);

    check_tooltip_hover(&mut fixture, &prev_sel, &prev_tip, "prev-month");
    check_tooltip_hover(&mut fixture, &next_sel, &next_tip, "next-month");
    check_tooltip_hover(&mut fixture, &blackout_sel, &blackout_tip, "blackout-day");
    check_tooltip_hover(&mut fixture, &weekend_sel, &weekend_tip, "weekend-day");
    check_tooltip_hover(&mut fixture, &today_sel, &today_tip, "today");
}

#[gpui::test]
fn choice_after_refused_end_emits_no_refusal_and_commits_new_range_once(cx: &mut TestAppContext) {
    let _guard = lock_logging();

    let feb7 = ymd(2028, 2, 7);
    let feb10 = ymd(2028, 2, 10);
    let feb11 = ymd(2028, 2, 11);
    let feb15 = ymd(2028, 2, 15);
    let feb17 = ymd(2028, 2, 17);

    let mut fixture = Fixture::open(
        cx,
        RangePickerConfig {
            value: None,
            today: Some(feb7),
            constraints: DateConstraints::new().disabled_dates([feb10]),
            ..RangePickerConfig::default()
        },
    );

    fixture.open_calendar();
    fixture.click_day(feb7);

    let ((), refuse_capture) = capture_step(|| {
        fixture.click_day(feb11);
    });
    assert!(
        refuse_capture.has_group_with_debug(
            "picker-refuse",
            &[("kind", "range"), ("reason", "blackout")],
            None,
        ),
        "choosing Feb 11 across disabled Feb 10 must emit picker-refuse{{kind=\"range\", reason=\"blackout\"}}: {:?}",
        refuse_capture.all_rendered_lines()
    );

    let ((), restart_capture) = capture_step(|| {
        fixture.click_day(feb15);
    });
    assert!(
        restart_capture
            .spans
            .iter()
            .all(|span| span.name != "picker-refuse"),
        "choosing Feb 15 after a refused end must start a new range without emitting picker-refuse: {:?}",
        restart_capture.spans
    );
    assert!(
        restart_capture
            .events
            .iter()
            .all(|event| event.level != Level::ERROR),
        "starting a new range on Feb 15 must not emit ERROR events: {:?}",
        restart_capture.events
    );

    fixture.click_day(feb17);
    let ((), commit_capture) = capture_step(|| {
        fixture.click("calendar/apply");
    });
    assert!(
        commit_capture.has_group_with_debug("picker-commit", &[("kind", "range")], Some("via")),
        "applying 15..=17 must emit picker-commit{{kind=\"range\", via}} at DEBUG: {:?}",
        commit_capture.all_rendered_lines()
    );
    assert_eq!(fixture.changes(), vec![Some(range(feb15, feb17))]);
}

#[gpui::test]
fn interior_range_refusals_keep_fixed_blackout_and_weekend_reasons_and_leak_no_dates(
    cx: &mut TestAppContext,
) {
    let _guard = lock_logging();

    const PLANTED_ID: &str = "planted-interior-refusal-id-91731";
    const PLANTED_LABEL: &str = "Planted Secret Interior Span";
    const PLANTED_HELP: &str = "Planted Confidential Refusal Help";

    // February 2038 calendar:
    // Mon 8, Tue 9, Wed 10 (blackout), Thu 11, Fri 12, Sat 13 (weekend), Sun 14 (weekend), Mon 15.
    let start_blackout = ymd(2038, 2, 8);
    let blackout = ymd(2038, 2, 10);
    let end_blackout = ymd(2038, 2, 11);
    let start_weekend = ymd(2038, 2, 12);
    let weekend_sat = ymd(2038, 2, 13);
    let end_weekend = ymd(2038, 2, 15);

    let forbidden = [
        PLANTED_ID,
        PLANTED_LABEL,
        PLANTED_HELP,
        "2038",
        "2038-02-08",
        "2038-02-10",
        "2038-02-11",
        "2038-02-12",
        "2038-02-13",
        "2038-02-14",
        "2038-02-15",
        "February",
        "Tháng 2",
        "The range includes an unavailable date.",
        "The range includes a weekend date.",
        "This date is unavailable.",
        "Weekend dates are unavailable.",
    ];

    let mut all_captured = Vec::new();
    let mut check_capture = |step: &str, capture: Capture, expected_reason: Option<&str>| {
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
        if let Some(expected) = expected_reason {
            assert!(
                capture.has_group_with_debug(
                    "picker-refuse",
                    &[("kind", "range"), ("reason", expected)],
                    None,
                ),
                "{step}: expected picker-refuse{{kind=\"range\", reason={expected:?}}} at DEBUG: {:?}",
                capture.all_rendered_lines()
            );
            for span in capture.spans.iter().filter(|s| s.name == "picker-refuse") {
                assert_eq!(
                    span.fields.0.get("reason").map(|v| v.trim_matches('"')),
                    Some(expected),
                    "{step}: picker-refuse must keep fixed reason kind {expected:?}, got {span:?}"
                );
            }
        }
        all_captured.extend(capture.all_rendered_lines());
    };

    let (mut fixture, setup_capture) = capture_step(|| {
        Fixture::open(
            cx,
            RangePickerConfig {
                id: PLANTED_ID.into(),
                label: PLANTED_LABEL.into(),
                help: Some(PLANTED_HELP.into()),
                value: None,
                today: Some(start_blackout),
                constraints: DateConstraints::new()
                    .disabled_dates([blackout])
                    .no_weekends(true),
                ..RangePickerConfig::default()
            },
        )
    });
    check_capture("setup", setup_capture, None);

    // 1. Interior blackout refusals (pointer, keys, a11y click) keep reason="blackout".
    for via in ["pointer", "keys", "a11y"] {
        fixture.open_calendar();
        let ((), capture) = capture_step(|| match via {
            "pointer" => {
                fixture.click_day(start_blackout);
                fixture.click_day(end_blackout);
            }
            "keys" => {
                assert!(active_day_matches(
                    &fixture.a11y_snapshot(),
                    "en",
                    start_blackout
                ));
                fixture.key("enter");
                for _ in 0..3 {
                    fixture.key("right");
                }
                assert!(active_day_matches(
                    &fixture.a11y_snapshot(),
                    "en",
                    end_blackout
                ));
                fixture.key("enter");
            }
            "a11y" => {
                let open_tree = fixture.a11y_snapshot();
                let (start_id, _) = day_cell_for(&open_tree, "en", start_blackout).expect("start");
                assert!(fixture.dispatch_a11y(start_id, Action::Click, None));
                let after_start = fixture.a11y_snapshot();
                let (end_id, _) = day_cell_for(&after_start, "en", end_blackout).expect("end");
                assert!(fixture.dispatch_a11y(end_id, Action::Click, None));
            }
            _ => unreachable!(),
        });
        check_capture(
            &format!("interior-blackout-{via}"),
            capture,
            Some("blackout"),
        );

        // Hovering the refused allowed end cell shows a private tooltip without leaking text or date.
        if via == "pointer" {
            let end_sel = fixture.day_selector(end_blackout);
            fixture.leave_hover();
            let ((), tip_capture) = capture_step(|| {
                fixture.hover_past_tooltip_delay(&end_sel);
            });
            let tooltip_spans: Vec<_> = tip_capture
                .spans
                .iter()
                .filter(|span| span.name == "tooltip-show")
                .collect();
            assert!(
                !tooltip_spans.is_empty(),
                "hovering refused allowed end cell must show its private tooltip"
            );
            for span in tooltip_spans {
                assert!(!span.fields.0.contains_key("title"));
            }
            check_capture("interior-blackout-tooltip", tip_capture, None);
        }

        fixture.key("escape");
    }

    // 2. Interior weekend refusals (pointer, keys, a11y click) keep reason="weekend".
    for via in ["pointer", "keys", "a11y"] {
        fixture.open_calendar();
        let ((), capture) = capture_step(|| match via {
            "pointer" => {
                fixture.click_day(start_weekend);
                fixture.click_day(end_weekend);
            }
            "keys" => {
                for _ in 0..4 {
                    fixture.key("right");
                }
                assert!(active_day_matches(
                    &fixture.a11y_snapshot(),
                    "en",
                    start_weekend
                ));
                fixture.key("enter");
                for _ in 0..3 {
                    fixture.key("right");
                }
                assert!(active_day_matches(
                    &fixture.a11y_snapshot(),
                    "en",
                    end_weekend
                ));
                fixture.key("enter");
            }
            "a11y" => {
                let open_tree = fixture.a11y_snapshot();
                let (start_id, _) = day_cell_for(&open_tree, "en", start_weekend).expect("start");
                assert!(fixture.dispatch_a11y(start_id, Action::Click, None));
                let after_start = fixture.a11y_snapshot();
                let (end_id, _) = day_cell_for(&after_start, "en", end_weekend).expect("end");
                assert!(fixture.dispatch_a11y(end_id, Action::Click, None));
            }
            _ => unreachable!(),
        });
        check_capture(&format!("interior-weekend-{via}"), capture, Some("weekend"));

        if via == "pointer" {
            let end_sel = fixture.day_selector(end_weekend);
            fixture.leave_hover();
            let ((), tip_capture) = capture_step(|| {
                fixture.hover_past_tooltip_delay(&end_sel);
            });
            let tooltip_spans: Vec<_> = tip_capture
                .spans
                .iter()
                .filter(|span| span.name == "tooltip-show")
                .collect();
            assert!(
                !tooltip_spans.is_empty(),
                "hovering refused weekday end cell must show its private tooltip"
            );
            for span in tooltip_spans {
                assert!(!span.fields.0.contains_key("title"));
            }
            check_capture("interior-weekend-tooltip", tip_capture, None);
        }

        fixture.key("escape");
    }

    // 3. Disabled blackout end and excluded weekend end also keep fixed reasons "blackout" / "weekend".
    fixture.open_calendar();
    fixture.click_day(start_blackout);
    let ((), disabled_end_capture) = capture_step(|| {
        fixture.click_day(blackout);
    });
    check_capture("disabled-end", disabled_end_capture, Some("blackout"));
    fixture.key("escape");

    fixture.open_calendar();
    fixture.click_day(start_weekend);
    let ((), weekend_end_capture) = capture_step(|| {
        fixture.click_day(weekend_sat);
    });
    check_capture("weekend-end", weekend_end_capture, Some("weekend"));
    fixture.key("escape");

    // 4. Privacy check across all captured spans, events, and diagnostics.
    for line in &all_captured {
        for secret in forbidden {
            assert!(
                !line.contains(secret),
                "sensitive token {secret:?} leaked into log/trace line: {line}"
            );
        }
    }
}
