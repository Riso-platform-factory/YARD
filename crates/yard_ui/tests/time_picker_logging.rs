//! Lifecycle trace, diagnostic log, and privacy tests for `TimePicker`.

yard_log_capture::install_before_main!();

#[allow(dead_code)]
#[path = "support/time_picker.rs"]
mod support;

use gpui::{
    TestAppContext,
    accesskit::{Action, ActionData},
};
use support::{Fixture, TimePickerConfig, hm, period_choices, spin_buttons, ymd};
use tracing::Level;
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine};
use yard_ui::TimeConstraints;

struct Capture {
    groups: Vec<TraceGroup>,
    lines: Vec<TraceLine>,
    records: Vec<DiagnosticRecord>,
}

impl Capture {
    fn from_trace(trace: &Trace) -> Self {
        Self {
            groups: trace.groups(),
            lines: trace.lines(),
            records: trace.records(),
        }
    }

    fn has_group_with_debug(
        &self,
        span_name: &str,
        required_fields: &[(&str, &str)],
        require_non_empty_field: Option<&str>,
    ) -> bool {
        self.groups.iter().any(|group| {
            if group.name != span_name {
                return false;
            }
            let fields_match = required_fields.iter().all(|(key, expected)| {
                group
                    .fields
                    .get(*key)
                    .is_some_and(|actual| actual.trim_matches('"') == *expected)
            });
            let extra_present = require_non_empty_field.is_none_or(|key| {
                group
                    .fields
                    .get(key)
                    .is_some_and(|value| !value.trim_matches('"').is_empty())
            });
            fields_match
                && extra_present
                && self
                    .lines
                    .iter()
                    .any(|line| line.group == Some(group.id) && line.level == Level::DEBUG)
        })
    }

    fn all_rendered_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for group in &self.groups {
            lines.push(format!(
                "SPAN {} {} {:?}",
                group.target, group.name, group.fields
            ));
        }
        for line in &self.lines {
            lines.push(format!(
                "EVENT {} {:?} {} {:?}",
                line.target, line.level, line.message, line.fields
            ));
        }
        for record in &self.records {
            lines.push(format!(
                "LOG {:?} {} {}",
                record.level, record.target, record.message
            ));
        }
        lines
    }
}

fn capture_step<R>(forbidden: &[&str], step: &str, body: impl FnOnce() -> R) -> (R, Capture) {
    yard_log_capture::capture_logs(|trace| {
        let result = body();
        trace.assert_absent(forbidden, step);
        (result, Capture::from_trace(trace))
    })
}

#[gpui::test]
fn time_picker_logs_commit_and_refuse_at_debug_navigation_at_trace_and_leaks_no_planted_data(
    cx: &mut TestAppContext,
) {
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

    let check_step = |step: &str, capture: &Capture| {
        assert!(
            capture.lines.iter().all(|e| e.level != Level::ERROR),
            "{step}: unexpected ERROR trace event: {:?}",
            capture.lines
        );
        assert!(
            capture.records.iter().all(|d| d.level != log::Level::Error),
            "{step}: unexpected ERROR diagnostic log: {:?}",
            capture.records
        );
    };

    let (mut fixture, setup_capture) = capture_step(&forbidden, "setup", || {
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
    check_step("setup", &setup_capture);

    // 1. Segment navigation, stepping, and typing without commit: TRACE only from yard_ui.
    fixture.click("segment/hour");
    let ((), nav_capture) = capture_step(&forbidden, "navigation", || {
        fixture.key("right");
        fixture.key("right");
        fixture.key("left");
        fixture.key("up");
        fixture.key("down");
        fixture.type_text("28");
        fixture.key("escape");
    });
    let ui_nav_events: Vec<_> = nav_capture
        .lines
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
    check_step("navigation", &nav_capture);

    // 2. Commit via keyboard Enter: picker-commit{kind = "time", via = ...} at DEBUG.
    fixture.click("segment/hour");
    fixture.type_text("03");
    fixture.key("right");
    fixture.type_text("28");
    let ((), commit_capture) = capture_step(&forbidden, "commit-enter", || {
        fixture.key("enter");
    });
    assert_eq!(fixture.value(), Some(hm(15, 28)));
    assert!(
        commit_capture.has_group_with_debug("picker-commit", &[("kind", "time")], Some("via")),
        "committing a time via Enter must emit picker-commit{{kind=\"time\", via}} at DEBUG: {:?}",
        commit_capture.all_rendered_lines()
    );
    check_step("commit-enter", &commit_capture);

    // 3. Commit via accessibility Increment: picker-commit{kind = "time", via = ...} at DEBUG.
    let tree = fixture.drawn_a11y_tree();
    let (hour_id, _) = spin_buttons(&tree)[0];
    let ((), a11y_commit_capture) = capture_step(&forbidden, "commit-a11y", || {
        assert!(fixture.dispatch_a11y(hour_id, Action::Increment, None));
    });
    assert_eq!(fixture.value(), Some(hm(16, 28)));
    assert!(
        a11y_commit_capture.has_group_with_debug("picker-commit", &[("kind", "time")], Some("via")),
        "committing a time via a11y must emit picker-commit{{kind=\"time\", via}} at DEBUG: {:?}",
        a11y_commit_capture.all_rendered_lines()
    );
    check_step("commit-a11y", &a11y_commit_capture);

    // 4. Refusal (impossible minute 67): picker-refuse{kind = "time", reason = ...} at DEBUG.
    fixture.click("segment/minute");
    fixture.type_text("67");
    let ((), impossible_capture) = capture_step(&forbidden, "refuse-impossible", || {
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
    check_step("refuse-impossible", &impossible_capture);
    fixture.key("escape");

    // 5. Refusal (out-of-bounds 6:52 PM = 18:52 > 17:49): picker-refuse{kind = "time", reason = ...} at DEBUG.
    fixture.click("segment/hour");
    fixture.type_text("06");
    fixture.key("right");
    fixture.type_text("52");
    let ((), bounds_capture) = capture_step(&forbidden, "refuse-bounds", || {
        fixture.key("enter");
    });
    assert_eq!(fixture.value(), Some(hm(16, 28)));
    assert!(
        bounds_capture.has_group_with_debug("picker-refuse", &[("kind", "time")], Some("reason")),
        "refusing out-of-bounds time must emit picker-refuse{{kind=\"time\", reason}} at DEBUG: {:?}",
        bounds_capture.all_rendered_lines()
    );
    check_step("refuse-bounds", &bounds_capture);
    fixture.key("escape");

    // 6. Refusal via accessibility AM click (16:28 -> 04:28 AM < 09:13 min) and out-of-bounds SetValue.
    let tree = fixture.drawn_a11y_tree();
    let am_id = period_choices(&tree).expect("en AM/PM choices").1[0].0;
    let ((), a11y_refuse_capture) = capture_step(&forbidden, "refuse-a11y", || {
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
    check_step("refuse-a11y", &a11y_refuse_capture);

    // 7. Refusal under weekend-blocked date (2037-11-21 Saturday) does not leak the date.
    let ((), weekend_capture) = capture_step(&forbidden, "refuse-weekend", || {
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
    check_step("refuse-weekend", &weekend_capture);

    // 8. Clear commits None at DEBUG.
    fixture.set_constraints(TimeConstraints::new().min(min).max(max));
    let ((), clear_capture) = capture_step(&forbidden, "clear", || {
        fixture.click("clear");
    });
    assert_eq!(fixture.value(), None);
    assert!(
        clear_capture.has_group_with_debug("picker-commit", &[("kind", "time")], Some("via")),
        "clearing a time must emit picker-commit{{kind=\"time\", via}} at DEBUG: {:?}",
        clear_capture.all_rendered_lines()
    );
    check_step("clear", &clear_capture);
}

#[gpui::test]
fn clock_edge_refusals_log_picker_refuse_without_committing_or_leaking(cx: &mut TestAppContext) {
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

    let check_clean = |step: &str, capture: &Capture| {
        assert!(
            capture.lines.iter().all(|e| e.level != Level::ERROR),
            "{step}: unexpected ERROR trace event: {:?}",
            capture.lines
        );
        assert!(
            capture.records.iter().all(|d| d.level != log::Level::Error),
            "{step}: unexpected ERROR diagnostic log: {:?}",
            capture.records
        );
        assert!(
            !capture
                .groups
                .iter()
                .any(|group| group.name == "picker-commit"),
            "{step}: clock-edge refusal must never emit picker-commit: {:?}",
            capture.all_rendered_lines()
        );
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
    let ((), min_up) = capture_step(&forbidden, "vi-23:59-min-up", || {
        fixture.key("up");
    });
    assert!(fixture.changes().is_empty());
    assert!(
        min_up.has_group_with_debug("picker-refuse", &[("kind", "time")], Some("reason")),
        "23:59 minute Up must emit picker-refuse{{kind=\"time\", reason}} at DEBUG: {:?}",
        min_up.all_rendered_lines()
    );
    check_clean("vi-23:59-min-up", &min_up);

    let ((), after_enter) = capture_step(&forbidden, "vi-23:59-min-up-enter", || {
        fixture.key("enter");
    });
    assert!(fixture.changes().is_empty());
    check_clean("vi-23:59-min-up-enter", &after_enter);

    // 2. Typing 99 then Up then Enter refuses with picker-refuse and never commits.
    fixture.key("escape");
    fixture.click("segment/minute");
    fixture.type_text("99");
    let ((), typed_up_enter) = capture_step(&forbidden, "vi-typed-99-up-enter", || {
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
    let tree = fixture.drawn_a11y_tree();
    let spins = spin_buttons(&tree);
    let (hour_id, _) = spins[0];
    let (minute_id, _) = spins[1];

    let ((), a11y_min_inc) = capture_step(&forbidden, "vi-a11y-min-inc", || {
        fixture.dispatch_a11y(minute_id, Action::Increment, None);
    });
    assert!(fixture.changes().is_empty());
    assert!(
        a11y_min_inc.has_group_with_debug("picker-refuse", &[("kind", "time")], Some("reason")),
        "a11y Increment at 23:59 minute must emit picker-refuse: {:?}",
        a11y_min_inc.all_rendered_lines()
    );
    check_clean("vi-a11y-min-inc", &a11y_min_inc);

    let ((), a11y_hour_inc) = capture_step(&forbidden, "vi-a11y-hour-inc", || {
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
    let ((), a11y_min_dec) = capture_step(&forbidden, "vi-a11y-min-dec", || {
        fixture.dispatch_a11y(minute_id, Action::Decrement, None);
    });
    assert!(fixture.changes().is_empty());
    assert!(
        a11y_min_dec.has_group_with_debug("picker-refuse", &[("kind", "time")], Some("reason")),
        "a11y Decrement at 00:00 minute must emit picker-refuse: {:?}",
        a11y_min_dec.all_rendered_lines()
    );
    check_clean("vi-a11y-min-dec", &a11y_min_dec);

    let ((), a11y_hour_dec) = capture_step(&forbidden, "vi-a11y-hour-dec", || {
        fixture.dispatch_a11y(hour_id, Action::Decrement, None);
    });
    assert!(fixture.changes().is_empty());
    assert!(
        a11y_hour_dec.has_group_with_debug("picker-refuse", &[("kind", "time")], Some("reason")),
        "a11y Decrement at 00:00 hour must emit picker-refuse: {:?}",
        a11y_hour_dec.all_rendered_lines()
    );
    check_clean("vi-a11y-hour-dec", &a11y_hour_dec);
}

#[gpui::test]
fn leaving_time_field_with_valid_draft_logs_picker_commit_via_blur_and_leaks_no_data(
    cx: &mut TestAppContext,
) {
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
    let ((), commit_capture) = capture_step(&forbidden, "blur-commit", || {
        fixture.click_raw("outside");
    });

    assert_eq!(fixture.changes(), vec![Some(chosen)]);
    assert_eq!(fixture.value(), Some(chosen));
    assert!(
        commit_capture.lines.iter().all(|e| e.level != Level::ERROR),
        "unexpected ERROR trace event: {:?}",
        commit_capture.lines
    );
    assert!(
        commit_capture
            .records
            .iter()
            .all(|d| d.level != log::Level::Error),
        "unexpected ERROR diagnostic log: {:?}",
        commit_capture.records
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
}
