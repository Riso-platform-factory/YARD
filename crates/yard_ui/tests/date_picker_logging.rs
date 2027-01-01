//! Lifecycle trace, diagnostic log, and privacy tests for `DatePicker`
//! (`docs/src/development/date-pickers.md`).

yard_log_capture::install_before_main!();

#[allow(dead_code)]
#[path = "support/date_picker.rs"]
mod support;

use gpui::{TestAppContext, accesskit::Action};
use support::{Fixture, PickerConfig, day_cell_for, ymd};
use tracing::Level;
use yard_log_capture::{DiagnosticRecord, TraceGroup, TraceLine};
use yard_ui::DateConstraints;

struct Capture {
    groups: Vec<TraceGroup>,
    lines: Vec<TraceLine>,
    diagnostics: Vec<DiagnosticRecord>,
}

impl Capture {
    fn has_group_with_debug(
        &self,
        span_name: &str,
        required_fields: &[(&str, &str)],
        require_non_empty_field: Option<&str>,
    ) -> bool {
        self.groups.iter().any(|span| {
            if span.name != span_name {
                return false;
            }
            let fields_match = required_fields.iter().all(|(key, expected)| {
                span.fields
                    .get(*key)
                    .is_some_and(|actual| actual.trim_matches('"') == *expected)
            });
            let extra_present = require_non_empty_field.is_none_or(|key| {
                span.fields
                    .get(key)
                    .is_some_and(|value| !value.trim_matches('"').is_empty())
            });
            fields_match
                && extra_present
                && self
                    .lines
                    .iter()
                    .any(|event| event.group == Some(span.id) && event.level == Level::DEBUG)
        })
    }

    fn all_rendered_lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        for span in &self.groups {
            out.push(format!(
                "SPAN {} {} {:?}",
                span.target, span.name, span.fields
            ));
        }
        for event in &self.lines {
            out.push(format!(
                "EVENT {} {:?} {} {:?}",
                event.target, event.level, event.message, event.fields
            ));
        }
        for diag in &self.diagnostics {
            out.push(format!(
                "LOG {:?} {} {}",
                diag.level, diag.target, diag.message
            ));
        }
        out
    }
}

fn capture_step<R>(body: impl FnOnce() -> R) -> (R, Capture) {
    yard_log_capture::capture_logs(|trace| {
        let result = body();
        let capture = Capture {
            groups: trace.groups(),
            lines: trace.lines(),
            diagnostics: trace.records(),
        };
        (result, capture)
    })
}

#[gpui::test]
fn date_picker_logs_open_commit_refuse_at_debug_navigation_at_trace_and_leaks_no_planted_data(
    cx: &mut TestAppContext,
) {
    const PLANTED_ID: &str = "planted-picker-id-91827";
    const PLANTED_LABEL: &str = "Planted Secret Passport Expiry";
    const PLANTED_HELP: &str = "Planted Confidential Renewal Window";

    let initial = ymd(2037, 11, 19); // Thursday
    let min = ymd(2037, 11, 15);
    let max = ymd(2037, 11, 25);
    let blackout = ymd(2037, 11, 20); // Friday (disabled)
    let weekend = ymd(2037, 11, 21); // Saturday (weekend)
    let today = ymd(2037, 11, 18);
    let chosen = ymd(2037, 11, 23); // Monday (enabled)

    let forbidden = [
        PLANTED_ID,
        PLANTED_LABEL,
        PLANTED_HELP,
        "2037",
        "2037-11-19",
        "2037-11-20",
        "2037-11-21",
        "2037-11-23",
        "2037-11-15",
        "2037-11-25",
        "2037-11-18",
        "November",
        "Tháng 11",
        "نوامبر",
        "۲۰۳۷",
    ];

    let mut all_captured = Vec::new();
    let mut record_step = |step: &str, capture: Capture| {
        assert!(
            capture.lines.iter().all(|e| e.level != Level::ERROR),
            "{step}: unexpected ERROR trace event: {:?}",
            capture.lines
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
            PickerConfig {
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
                ..PickerConfig::default()
            },
        )
    });
    record_step("setup", setup_capture);

    // 1. Open calendar: picker-open{kind = "date"} at DEBUG.
    let ((), open_capture) = capture_step(|| {
        fixture.open_calendar();
    });
    assert!(
        open_capture.has_group_with_debug("picker-open", &[("kind", "date")], None),
        "opening calendar must emit picker-open{{kind=\"date\"}} with DEBUG event: {:?}",
        open_capture.all_rendered_lines()
    );
    record_step("open", open_capture);

    // 2. Navigation only: TRACE only, no DEBUG/INFO/WARN/ERROR from yard_ui.
    let ((), nav_capture) = capture_step(|| {
        fixture.key("right"); // onto blackout 2037-11-20
        fixture.key("right"); // onto weekend 2037-11-21
        fixture.key("left"); // back to 2037-11-20
        fixture.key("home");
        fixture.key("end");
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
        "calendar navigation must emit TRACE events: {ui_nav_events:?}"
    );
    assert!(
        ui_nav_events
            .iter()
            .all(|event| event.level == Level::TRACE),
        "pure calendar navigation must log only at TRACE, never DEBUG/INFO/WARN/ERROR: {ui_nav_events:?}"
    );
    record_step("navigation", nav_capture);

    // 3. Refusal (disabled date + weekend): picker-refuse{kind = "date", reason = ...} at DEBUG.
    let ((), refuse_capture) = capture_step(|| {
        fixture.click_day(blackout);
        fixture.click_day(weekend);
        let tree = fixture.drawn_a11y_tree();
        if let Some((blackout_id, _)) = day_cell_for(&tree, "en", blackout) {
            fixture.dispatch_a11y(blackout_id, Action::Click, None);
        }
    });
    assert!(
        refuse_capture.has_group_with_debug("picker-refuse", &[("kind", "date")], Some("reason"),),
        "refusing disabled/weekend date must emit picker-refuse{{kind=\"date\", reason}} at DEBUG: {:?}",
        refuse_capture.all_rendered_lines()
    );
    record_step("refuse", refuse_capture);

    // 4. Commit (choosing enabled date): picker-commit{kind = "date", via = ...} at DEBUG.
    let ((), commit_capture) = capture_step(|| {
        fixture.click_day(chosen);
    });
    assert_eq!(fixture.value(), Some(chosen));
    assert!(
        commit_capture.has_group_with_debug("picker-commit", &[("kind", "date")], Some("via"),),
        "committing a date must emit picker-commit{{kind=\"date\", via}} at DEBUG: {:?}",
        commit_capture.all_rendered_lines()
    );
    record_step("commit", commit_capture);

    // 5. Clear commits None at DEBUG.
    let ((), clear_capture) = capture_step(|| {
        fixture.click("clear");
    });
    assert_eq!(fixture.value(), None);
    assert!(
        clear_capture.has_group_with_debug("picker-commit", &[("kind", "date")], Some("via"),),
        "clearing a date must emit picker-commit{{kind=\"date\", via}} at DEBUG: {:?}",
        clear_capture.all_rendered_lines()
    );
    record_step("clear", clear_capture);

    // 6. Dismiss via Escape logs picker-dismiss{kind = "date", reason = ...} at DEBUG.
    let ((), dismiss_capture) = capture_step(|| {
        fixture.open_calendar();
        fixture.key("escape");
    });
    assert!(
        dismiss_capture
            .has_group_with_debug("picker-dismiss", &[("kind", "date")], Some("reason"),),
        "dismissing calendar must emit picker-dismiss{{kind=\"date\", reason}} at DEBUG: {:?}",
        dismiss_capture.all_rendered_lines()
    );
    record_step("dismiss", dismiss_capture);

    // 7. Privacy check: no planted caller ID, label, help, date, year, or month name anywhere.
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
fn date_picker_tooltips_on_trigger_month_buttons_and_described_days_leak_no_text(
    cx: &mut TestAppContext,
) {
    let initial = ymd(2037, 11, 19); // Thursday
    let today = ymd(2037, 11, 18); // Wednesday (described: Today)
    let blackout = ymd(2037, 11, 20); // Friday (described: blackout)
    let weekend = ymd(2037, 11, 21); // Saturday (described: weekend)

    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            id: "tooltip-privacy-picker".into(),
            label: "Secret Audit Date".into(),
            value: Some(initial),
            today: Some(today),
            constraints: DateConstraints::new()
                .min(ymd(2037, 10, 1))
                .max(ymd(2037, 12, 31))
                .disabled_dates([blackout])
                .no_weekends(true),
            ..PickerConfig::default()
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
        "Secret Audit Date",
        "tooltip-privacy-picker",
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
            capture.lines.iter().all(|e| e.level != Level::ERROR),
            "{name}: unexpected ERROR trace event: {:?}",
            capture.lines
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
            .groups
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
                !span.fields.contains_key("title"),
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

    // 1. Trigger tooltip (calendar closed).
    let trigger_sel = fixture.selector("trigger");
    check_tooltip_hover(&mut fixture, &trigger_sel, &trigger_tip, "trigger");

    // 2. Open calendar and test month navigation buttons and described days.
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
fn leaving_date_field_with_valid_draft_logs_picker_commit_via_blur_and_leaks_no_data(
    cx: &mut TestAppContext,
) {
    const PLANTED_ID: &str = "planted-blur-date-id-51904";
    const PLANTED_LABEL: &str = "Planted Secret Blur Date Label";
    const PLANTED_HELP: &str = "Planted Secret Blur Date Help";

    let initial = ymd(2037, 11, 19);
    let chosen = ymd(2037, 11, 23);
    let forbidden = [
        PLANTED_ID,
        PLANTED_LABEL,
        PLANTED_HELP,
        "2037",
        "2037-11-19",
        "2037-11-23",
        "November",
        "Tháng 11",
        "نوامبر",
        "۲۰۳۷",
    ];

    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            id: PLANTED_ID.into(),
            label: PLANTED_LABEL.into(),
            help: Some(PLANTED_HELP.into()),
            value: Some(initial),
            ..PickerConfig::default()
        },
    );

    fixture.click("segment/day");
    fixture.type_text("23");
    let ((), commit_capture) = capture_step(|| {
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
            .diagnostics
            .iter()
            .all(|d| d.level != log::Level::Error),
        "unexpected ERROR diagnostic log: {:?}",
        commit_capture.diagnostics
    );
    assert!(
        commit_capture.has_group_with_debug(
            "picker-commit",
            &[("kind", "date"), ("via", "blur")],
            None,
        ),
        "leaving date field with a valid draft must emit picker-commit{{kind=\"date\", via=\"blur\"}} at DEBUG: {:?}",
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
