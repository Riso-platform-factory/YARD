//! Locale contract tests for `TimePicker` and the assumed `yard_i18n/formats`
//! time-field helpers (`en`, `vi`, `fa-IR`, `en-GB`, `ar-EG`, and `ko`).
//!
//! Assumed `yard_i18n/formats` additions (production change to `yard_i18n/formats`):
//! - `HourCycle { H11, H12, H23, H24 }`
//! - `hour_cycle(cx: &App) -> HourCycle` / `hour_cycle_for(locale: &str) -> HourCycle`
//! - `TimeField { Hour, Minute, DayPeriod }`
//! - `TimeFieldPart { Field(TimeField), Literal(SharedString) }`
//! - `time_field_parts(cx: &App) -> Vec<TimeFieldPart>` / `time_field_parts_for(locale: &str) -> Vec<TimeFieldPart>`
//! - `day_period_labels(cx: &App) -> [SharedString; 2]` / `day_period_labels_for(locale: &str) -> [SharedString; 2]`

#[allow(dead_code)]
#[path = "support/time_picker.rs"]
mod support;

use gpui::{
    TestAppContext,
    accesskit::{Action, Invalid, Live},
    px, size,
};
use support::{
    Fixture, TimePickerConfig, focused_node, hm, period_choices, radio_groups, spin_buttons,
    status_nodes, ymd,
};
use yard_i18n::{
    HourCycle, TimeField, TimeFieldPart, day_period_labels, day_period_labels_for, hour_cycle,
    hour_cycle_for, set_formatter_provider_failure_for_tests, time_field_parts,
    time_field_parts_for, week_info,
};
use yard_ui::TimeConstraints;

fn field_order(parts: &[TimeFieldPart]) -> Vec<TimeField> {
    parts
        .iter()
        .filter_map(|part| match part {
            TimeFieldPart::Field(field) => Some(*field),
            TimeFieldPart::Literal(_) => None,
        })
        .collect()
}

#[test]
fn i18n_time_field_parts_hour_cycle_and_day_period_labels_for_en_vi_fa_ir_and_more() {
    use TimeField::{DayPeriod, Hour, Minute};
    use TimeFieldPart::{Field, Literal};

    // Hour cycle comes from CLDR via ICU4X: H12 for en/ar-EG/ko, H23 for vi/fa-IR/en-GB.
    assert_eq!(hour_cycle_for("en"), HourCycle::H12);
    assert_eq!(hour_cycle_for("vi"), HourCycle::H23);
    assert_eq!(hour_cycle_for("fa-IR"), HourCycle::H23);
    assert_eq!(hour_cycle_for("en-GB"), HourCycle::H23);
    assert_eq!(hour_cycle_for("ar-EG"), HourCycle::H12);
    assert_eq!(hour_cycle_for("ko"), HourCycle::H12);

    // Exact ICU short-time field order and literal separators (minutes only, no seconds).
    assert_eq!(
        time_field_parts_for("en"),
        vec![
            Field(Hour),
            Literal(":".into()),
            Field(Minute),
            Literal("\u{202f}".into()),
            Field(DayPeriod),
        ]
    );
    assert_eq!(
        time_field_parts_for("vi"),
        vec![Field(Hour), Literal(":".into()), Field(Minute)]
    );
    assert_eq!(
        time_field_parts_for("fa-IR"),
        vec![Field(Hour), Literal(":".into()), Field(Minute)]
    );
    assert_eq!(
        time_field_parts_for("en-GB"),
        vec![Field(Hour), Literal(":".into()), Field(Minute)]
    );
    assert_eq!(
        field_order(&time_field_parts_for("ar-EG")),
        [Hour, Minute, DayPeriod]
    );
    assert_eq!(
        field_order(&time_field_parts_for("ko")),
        [DayPeriod, Hour, Minute]
    );

    // Day-period labels (AM, PM) come from ICU4X rather than hardcoded English strings.
    let [en_am, en_pm] = day_period_labels_for("en");
    assert_eq!(en_am.as_str(), "AM");
    assert_eq!(en_pm.as_str(), "PM");

    for tag in ["ar-EG", "ko"] {
        let [am, pm] = day_period_labels_for(tag);
        assert!(
            !am.trim().is_empty() && !pm.trim().is_empty() && am != pm,
            "{tag}: day_period_labels_for must return distinct non-empty AM/PM labels: [{am:?}, {pm:?}]"
        );
        assert!(
            am.as_str() != "AM" && pm.as_str() != "PM",
            "{tag}: day_period_labels_for must be localized, not hardcoded English: [{am:?}, {pm:?}]"
        );
    }
}

#[gpui::test]
fn app_context_time_helpers_follow_resolved_language_and_match_explicit_forms(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(cx, TimePickerConfig::default());

    for tag in ["en", "vi", "fa-IR", "en-GB", "ar-EG", "ko"] {
        fixture.set_locale(tag);
        fixture.visual.read(|cx| {
            assert_eq!(hour_cycle(cx), hour_cycle_for(tag), "hour_cycle({tag})");
            assert_eq!(
                time_field_parts(cx),
                time_field_parts_for(tag),
                "time_field_parts({tag})"
            );
            assert_eq!(
                day_period_labels(cx),
                day_period_labels_for(tag),
                "day_period_labels({tag})"
            );
        });
    }
}

#[test]
fn segment_presence_visual_order_and_rendered_digits_follow_en_vi_fa_ir_and_ko() {
    // 1. en (12h): hour < minute < period, renders ":" and AM/PM.
    {
        let (mut fixture, recorder) = Fixture::open_with_recording(
            size(px(800.), px(640.)),
            TimePickerConfig {
                value: Some(hm(14, 5)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("en");
        recorder.clear_visual(&mut fixture.visual);
        fixture.draw();

        let hour = fixture.bounds(&fixture.selector("segment/hour")).left();
        let minute = fixture.bounds(&fixture.selector("segment/minute")).left();
        let period = fixture.bounds(&fixture.selector("segment/period")).left();
        assert!(
            hour < minute && minute < period,
            "en segments must lay out left-to-right as hour < minute < period: {hour:?}, {minute:?}, {period:?}"
        );
        let shaped = recorder.snapshot();
        assert!(
            shaped.iter().any(|line| line == ":"),
            "en must render ':' literal separator: {shaped:?}"
        );
        assert!(
            shaped.iter().any(|line| line == "PM"),
            "en must render PM day-period label: {shaped:?}"
        );
    }

    // 2. vi (24h): hour < minute, no AM/PM segment, renders "14", ":", "05".
    {
        let (mut fixture, recorder) = Fixture::open_with_recording(
            size(px(800.), px(640.)),
            TimePickerConfig {
                value: Some(hm(14, 5)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("vi");
        recorder.clear_visual(&mut fixture.visual);
        fixture.draw();

        let hour = fixture.bounds(&fixture.selector("segment/hour")).left();
        let minute = fixture.bounds(&fixture.selector("segment/minute")).left();
        assert!(hour < minute);
        assert!(
            fixture
                .try_bounds(&fixture.selector("segment/period"))
                .is_none(),
            "vi must not draw an AM/PM segment"
        );
        let shaped = recorder.snapshot();
        assert!(
            shaped.iter().any(|line| line == "14")
                && shaped.iter().any(|line| line == ":")
                && shaped.iter().any(|line| line == "05"),
            "vi must render 24-hour time 14:05: {shaped:?}"
        );
    }

    // 3. fa-IR (24h per ICU4X): hour < minute, no AM/PM segment, renders Persian digits "۱۴" and "۰۵".
    {
        let (mut fixture, recorder) = Fixture::open_with_recording(
            size(px(800.), px(640.)),
            TimePickerConfig {
                value: Some(hm(14, 5)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("fa-IR");
        recorder.clear_visual(&mut fixture.visual);
        fixture.draw();

        let hour = fixture.bounds(&fixture.selector("segment/hour")).left();
        let minute = fixture.bounds(&fixture.selector("segment/minute")).left();
        assert!(hour < minute);
        assert!(
            fixture
                .try_bounds(&fixture.selector("segment/period"))
                .is_none(),
            "fa-IR uses a 24-hour clock in CLDR/ICU4X and must not draw an AM/PM segment"
        );
        let shaped = recorder.snapshot();
        assert!(
            shaped.iter().any(|line| line == "۱۴") && shaped.iter().any(|line| line == "۰۵"),
            "fa-IR segments must render Persian digits (۱۴, ۰۵): {shaped:?}"
        );
        let tree = fixture.drawn_a11y_tree();
        for (_, spin) in spin_buttons(&tree) {
            let val = spin.value().expect("fa-IR spinbutton string value");
            assert!(
                !val.chars().any(|ch| ch.is_ascii_digit()),
                "fa-IR spinbutton value must use Persian digits, got {val:?}"
            );
        }
    }

    // 4. ko (12h with DayPeriod first): period < hour < minute.
    {
        let (mut fixture, _) = Fixture::open_with_recording(
            size(px(800.), px(640.)),
            TimePickerConfig {
                value: Some(hm(14, 5)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("ko");

        let period = fixture.bounds(&fixture.selector("segment/period")).left();
        let hour = fixture.bounds(&fixture.selector("segment/hour")).left();
        let minute = fixture.bounds(&fixture.selector("segment/minute")).left();
        assert!(
            period < hour && hour < minute,
            "ko segments must follow ICU order period < hour < minute: {period:?}, {hour:?}, {minute:?}"
        );
    }
}

#[test]
fn typing_locale_digits_and_ascii_digits_into_segments_commits_in_fa_ir_ar_eg_en_and_vi() {
    // 1. Persian digits and ASCII digits in fa-IR (24-hour).
    {
        let (mut fixture, _) = Fixture::open_with_recording(
            size(px(800.), px(640.)),
            TimePickerConfig {
                value: Some(hm(8, 10)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("fa-IR");

        fixture.click("segment/hour");
        fixture.type_text("۱۴");
        fixture.click("segment/minute");
        fixture.type_text("۳۵");
        fixture.key("enter");
        assert_eq!(
            fixture.changes(),
            vec![Some(hm(14, 35))],
            "typing Persian digits into fa-IR segments must commit 14:35"
        );

        // ASCII digits also remain accepted in fa-IR.
        fixture.clear_changes();
        fixture.click("segment/hour");
        fixture.type_text("09");
        fixture.click("segment/minute");
        fixture.type_text("05");
        fixture.key("enter");
        assert_eq!(
            fixture.changes(),
            vec![Some(hm(9, 5))],
            "typing ASCII digits into fa-IR segments must also commit"
        );
    }

    // 2. Arabic-Indic digits and ASCII digits in ar-EG (12-hour).
    {
        let (mut fixture, _) = Fixture::open_with_recording(
            size(px(800.), px(640.)),
            TimePickerConfig {
                value: Some(hm(9, 0)), // 9:00 AM
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("ar-EG");

        fixture.click("segment/hour");
        fixture.type_text("٠٢");
        fixture.click("segment/minute");
        fixture.type_text("٤٥");
        fixture.key("enter");
        assert_eq!(
            fixture.changes(),
            vec![Some(hm(2, 45))],
            "typing Arabic-Indic digits into ar-EG 12h segments must commit 02:45"
        );

        fixture.clear_changes();
        fixture.click("segment/period/pm");
        assert_eq!(
            fixture.changes(),
            vec![Some(hm(14, 45))],
            "switching ar-EG to PM must commit 14:45"
        );
    }

    // 3. ASCII digits in en (12h) and vi (24h).
    for (tag, hour, minute, expected) in [
        ("en", "09", "30", hm(9, 30)),
        ("vi", "21", "45", hm(21, 45)),
    ] {
        let (mut fixture, _) = Fixture::open_with_recording(
            size(px(800.), px(640.)),
            TimePickerConfig {
                value: Some(hm(8, 0)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale(tag);
        fixture.click("segment/hour");
        fixture.type_text(hour);
        fixture.click("segment/minute");
        fixture.type_text(minute);
        fixture.key("enter");
        assert_eq!(
            fixture.changes(),
            vec![Some(expected)],
            "{tag}: typing ASCII digits must commit {expected}"
        );
    }
}

#[gpui::test]
fn runtime_language_change_discards_draft_and_switches_clock_without_on_change(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(
        cx,
        TimePickerConfig {
            value: Some(hm(13, 15)),
            ..TimePickerConfig::default()
        },
    );

    // Start typing an uncommitted draft in en (12h), then switch to vi (24h).
    fixture.click("segment/hour");
    fixture.type_text("08");
    fixture.set_locale("vi");
    assert!(
        fixture.changes().is_empty(),
        "language change must discard draft without emitting on_change"
    );
    assert!(
        fixture
            .try_bounds(&fixture.selector("segment/period"))
            .is_none(),
        "switching to vi must remove AM/PM segment"
    );
    let vi_tree = fixture.drawn_a11y_tree();
    assert_eq!(spin_buttons(&vi_tree)[0].1.numeric_value(), Some(13.));
    assert_eq!(spin_buttons(&vi_tree)[1].1.numeric_value(), Some(15.));
    assert!(radio_groups(&vi_tree).is_empty());

    // Switch to fa-IR (24h, Persian digits) then back to en (12h, AM/PM).
    fixture.set_locale("fa-IR");
    assert!(fixture.changes().is_empty());
    let fa_tree = fixture.drawn_a11y_tree();
    assert_eq!(spin_buttons(&fa_tree)[0].1.numeric_value(), Some(13.));
    assert!(radio_groups(&fa_tree).is_empty());

    fixture.set_locale("en");
    assert!(fixture.changes().is_empty());
    assert!(
        fixture
            .try_bounds(&fixture.selector("segment/period"))
            .is_some(),
        "switching back to en must restore AM/PM segment"
    );
    let en_tree = fixture.drawn_a11y_tree();
    assert_eq!(spin_buttons(&en_tree)[0].1.numeric_value(), Some(1.));
    assert_eq!(spin_buttons(&en_tree)[1].1.numeric_value(), Some(15.));
    assert_eq!(
        period_choices(&en_tree).unwrap().1[1].1.is_selected(),
        Some(true)
    );
}

#[gpui::test]
fn provider_failure_blocks_weekend_only_with_date_and_falls_back_cleanly_otherwise(
    cx: &mut TestAppContext,
) {
    // 1. With no_weekends(true) AND on_date(...): missing week info surfaces an error and refuses edits.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(hm(13, 15)),
                constraints: TimeConstraints::new()
                    .no_weekends(true)
                    .on_date(ymd(2024, 3, 1)),
                ..TimePickerConfig::default()
            },
        );
        fixture.visual.update(|_, cx| {
            set_formatter_provider_failure_for_tests(cx, Some(Box::new(|_, _| true)));
            assert_eq!(week_info(cx), None);
        });
        fixture.step_frames(2);
        let err_sel = fixture.selector("error");
        assert!(
            fixture.try_bounds(&err_sel).is_some(),
            "missing week info under no_weekends(true) + on_date must explain why selection is unavailable"
        );
        fixture.click("segment/minute");
        fixture.key("up");
        fixture.key("enter");
        assert!(
            fixture.changes().is_empty(),
            "missing week info under no_weekends(true) + on_date must refuse commits"
        );
    }

    // 2. With no_weekends(true) WITHOUT on_date: provider failure has NO weekend effect and falls back to 24h.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(hm(13, 15)),
                constraints: TimeConstraints::new().no_weekends(true),
                ..TimePickerConfig::default()
            },
        );
        fixture.visual.update(|_, cx| {
            set_formatter_provider_failure_for_tests(cx, Some(Box::new(|_, _| true)));
            assert_eq!(hour_cycle(cx), HourCycle::H23);
        });
        fixture.step_frames(2);
        let err_sel = fixture.selector("error");
        assert!(
            fixture.try_bounds(&err_sel).is_none(),
            "no_weekends(true) without on_date must not fail when week info is unavailable"
        );
        fixture.click("segment/minute");
        fixture.key("up");
        fixture.key("enter");
        assert_eq!(
            fixture.changes(),
            vec![Some(hm(13, 16))],
            "fallback time picker without date-bound weekend rule must still commit edits"
        );
    }
}

fn assert_hour_edge_refused(fixture: &mut Fixture, expected_hour: f64, context: &str) {
    assert!(
        fixture.changes().is_empty(),
        "{context}: hour edge step must emit zero on_change calls"
    );
    let err_sel = fixture.selector("error");
    assert!(
        fixture.try_bounds(&err_sel).is_some(),
        "{context}: hour edge step must display an inline refusal message"
    );
    let tree = fixture.drawn_a11y_tree();
    assert_eq!(
        spin_buttons(&tree)[0].1.numeric_value(),
        Some(expected_hour),
        "{context}: hour value must stay at {expected_hour}"
    );
    let (_, focused) = focused_node(&tree)
        .unwrap_or_else(|| panic!("{context}: hour segment must keep focus on refusal"));
    assert_eq!(focused.invalid(), Some(Invalid::True), "{context}");
    let polite: Vec<_> = status_nodes(&tree)
        .into_iter()
        .filter(|(_, node)| node.live() == Some(Live::Polite))
        .collect();
    assert_eq!(
        polite.len(),
        1,
        "{context}: hour edge refusal must emit one polite status"
    );
    let reason = polite[0].1.label().expect("polite status label");
    assert_eq!(polite[0].1.value(), Some(reason), "{context}");
    assert!(
        focused
            .description()
            .is_some_and(|desc| desc.contains(reason)),
        "{context}: hour description must carry refusal reason"
    );
}

#[test]
fn h11_h12_and_h23_hour_cycles_drive_display_spin_range_typing_and_edge_refusals() {
    // 1. Explicit h11 catalog (`en-u-hc-h11`): 0..=11 with AM/PM, midnight 0 AM, noon 0 PM,
    //    typing 0 works, typing 12 refused, edges 0- and 11+ refused.
    assert_eq!(hour_cycle_for("en-u-hc-h11"), HourCycle::H11);
    {
        let (mut fixture, recorder) = Fixture::open_with_recording(
            size(px(800.), px(640.)),
            TimePickerConfig {
                value: Some(hm(0, 5)), // Midnight
                ..TimePickerConfig::default()
            },
        );
        fixture.register_locale("en-u-hc-h11");
        fixture.set_locale("en-u-hc-h11");
        fixture
            .visual
            .read(|cx| assert_eq!(hour_cycle(cx), HourCycle::H11));

        // Midnight shows hour 0 with AM, spin range 0..=11.
        recorder.clear_visual(&mut fixture.visual);
        fixture.draw();
        let tree = fixture.drawn_a11y_tree();
        let spins = spin_buttons(&tree);
        assert_eq!(spins.len(), 2);
        assert_eq!(spins[0].1.numeric_value(), Some(0.), "h11 midnight hour");
        assert_eq!(spins[0].1.value(), Some("0"), "h11 midnight display");
        assert_eq!(spins[0].1.min_numeric_value(), Some(0.), "h11 hour min");
        assert_eq!(spins[0].1.max_numeric_value(), Some(11.), "h11 hour max");
        assert_eq!(spins[1].1.numeric_value(), Some(5.));
        let (_, choices) = period_choices(&tree).expect("h11 must expose AM/PM");
        assert_eq!(choices[0].1.is_selected(), Some(true), "h11 00:05 is AM");
        assert_eq!(choices[1].1.is_selected(), Some(false));
        let shaped = recorder.snapshot();
        assert!(
            shaped.iter().any(|line| line == "0")
                && shaped.iter().any(|line| line == "05")
                && shaped.iter().any(|line| line == "AM"),
            "h11 midnight must render 0, 05, AM: {shaped:?}"
        );

        // Noon shows hour 0 with PM.
        fixture.set_value(Some(hm(12, 5)));
        recorder.clear_visual(&mut fixture.visual);
        fixture.draw();
        let tree = fixture.drawn_a11y_tree();
        let spins = spin_buttons(&tree);
        assert_eq!(spins[0].1.numeric_value(), Some(0.), "h11 noon hour");
        assert_eq!(spins[0].1.value(), Some("0"), "h11 noon display");
        let (_, choices) = period_choices(&tree).expect("h11 AM/PM at noon");
        assert_eq!(choices[0].1.is_selected(), Some(false));
        assert_eq!(choices[1].1.is_selected(), Some(true), "h11 12:05 is PM");
        let shaped = recorder.snapshot();
        assert!(
            shaped.iter().any(|line| line == "0")
                && shaped.iter().any(|line| line == "05")
                && shaped.iter().any(|line| line == "PM"),
            "h11 noon must render 0, 05, PM: {shaped:?}"
        );

        // Switching period at noon (0:05 PM -> AM) commits midnight 00:05, and back commits 12:05.
        fixture.clear_changes();
        fixture.click("segment/period/am");
        assert_eq!(fixture.changes(), vec![Some(hm(0, 5))]);
        fixture.clear_changes();
        fixture.click("segment/period/pm");
        assert_eq!(fixture.changes(), vec![Some(hm(12, 5))]);

        // Typing `0` works in AM (commits 00:15) and PM (commits 12:15).
        fixture.set_value(Some(hm(3, 15)));
        fixture.clear_changes();
        fixture.click("segment/hour");
        fixture.type_text("0");
        fixture.key("enter");
        assert_eq!(
            fixture.changes(),
            vec![Some(hm(0, 15))],
            "h11: typing 0 in AM must commit 00:15"
        );

        fixture.set_value(Some(hm(15, 15)));
        fixture.clear_changes();
        fixture.click("segment/hour");
        fixture.type_text("0");
        fixture.key("enter");
        assert_eq!(
            fixture.changes(),
            vec![Some(hm(12, 15))],
            "h11: typing 0 in PM must commit 12:15"
        );

        // Typing `11` commits 23:15 (PM); typing `12` is outside 0..=11 and refused.
        fixture.clear_changes();
        fixture.click("segment/hour");
        fixture.type_text("11");
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(hm(23, 15))]);

        fixture.clear_changes();
        fixture.click("segment/hour");
        fixture.type_text("12");
        fixture.key("enter");
        assert!(
            fixture.changes().is_empty(),
            "h11: hour 12 is outside 0..=11 and must be refused"
        );
        let err_sel = fixture.selector("error");
        assert!(fixture.try_bounds(&err_sel).is_some());
        fixture.key("escape");

        // Edges refused in h11: hour 0 + Down (keyboard & a11y), hour 11 + Up (keyboard & a11y).
        fixture.set_value(Some(hm(0, 15)));
        let hour_id = spin_buttons(&fixture.drawn_a11y_tree())[0].0;
        fixture.click("segment/hour");
        fixture.clear_changes();
        fixture.key("down");
        assert_hour_edge_refused(&mut fixture, 0., "h11 0:15 AM hour-");
        fixture.key("enter");
        assert!(fixture.changes().is_empty());

        fixture.key("escape");
        fixture.clear_changes();
        fixture.dispatch_a11y(hour_id, Action::Decrement, None);
        assert_hour_edge_refused(&mut fixture, 0., "h11 0:15 AM a11y hour-");

        fixture.set_value(Some(hm(23, 15))); // 11:15 PM
        fixture.click("segment/hour");
        fixture.clear_changes();
        fixture.key("up");
        assert_hour_edge_refused(&mut fixture, 11., "h11 11:15 PM hour+");
        fixture.key("enter");
        assert!(fixture.changes().is_empty());

        fixture.key("escape");
        fixture.clear_changes();
        fixture.dispatch_a11y(hour_id, Action::Increment, None);
        assert_hour_edge_refused(&mut fixture, 11., "h11 11:15 PM a11y hour+");
    }

    // 2. Explicit h23 pattern case (`vi`): 0..=23, no AM/PM, midnight 0, noon 12, edges refused.
    assert_eq!(hour_cycle_for("vi"), HourCycle::H23);
    {
        let (mut fixture, _) = Fixture::open_with_recording(
            size(px(800.), px(640.)),
            TimePickerConfig {
                value: Some(hm(0, 5)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("vi");
        fixture
            .visual
            .read(|cx| assert_eq!(hour_cycle(cx), HourCycle::H23));

        let tree = fixture.drawn_a11y_tree();
        let spins = spin_buttons(&tree);
        assert_eq!(spins[0].1.numeric_value(), Some(0.), "h23 midnight hour");
        assert_eq!(spins[0].1.min_numeric_value(), Some(0.), "h23 hour min");
        assert_eq!(spins[0].1.max_numeric_value(), Some(23.), "h23 hour max");
        assert!(radio_groups(&tree).is_empty(), "h23 has no AM/PM control");

        fixture.set_value(Some(hm(12, 5)));
        assert_eq!(
            spin_buttons(&fixture.drawn_a11y_tree())[0]
                .1
                .numeric_value(),
            Some(12.)
        );

        // Typing 0 and 23 work; typing 24 is refused.
        fixture.clear_changes();
        fixture.click("segment/hour");
        fixture.type_text("0");
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(hm(0, 5))]);

        fixture.clear_changes();
        fixture.click("segment/hour");
        fixture.type_text("23");
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(hm(23, 5))]);

        fixture.clear_changes();
        fixture.click("segment/hour");
        fixture.type_text("24");
        fixture.key("enter");
        assert!(fixture.changes().is_empty(), "h23: 24 must be refused");
        fixture.key("escape");

        // Edges 23+ and 0- refused.
        fixture.click("segment/hour");
        fixture.clear_changes();
        fixture.key("up");
        assert_hour_edge_refused(&mut fixture, 23., "h23 23:05 hour+");
        fixture.key("enter");
        assert!(fixture.changes().is_empty());

        fixture.set_value(Some(hm(0, 5)));
        fixture.click("segment/hour");
        fixture.clear_changes();
        fixture.key("down");
        assert_hour_edge_refused(&mut fixture, 0., "h23 00:05 hour-");
        fixture.key("enter");
        assert!(fixture.changes().is_empty());
    }

    // 3. Explicit h12 pattern case (`en`): 1..=12 with AM/PM, midnight 12 AM, noon 12 PM,
    //    typing 0 refused, edges 1- and 12+ refused.
    assert_eq!(hour_cycle_for("en"), HourCycle::H12);
    {
        let (mut fixture, _) = Fixture::open_with_recording(
            size(px(800.), px(640.)),
            TimePickerConfig {
                value: Some(hm(0, 5)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("en");
        fixture
            .visual
            .read(|cx| assert_eq!(hour_cycle(cx), HourCycle::H12));

        let tree = fixture.drawn_a11y_tree();
        let spins = spin_buttons(&tree);
        assert_eq!(spins[0].1.numeric_value(), Some(12.), "h12 midnight hour");
        assert_eq!(spins[0].1.min_numeric_value(), Some(1.), "h12 hour min");
        assert_eq!(spins[0].1.max_numeric_value(), Some(12.), "h12 hour max");
        assert_eq!(
            period_choices(&tree).unwrap().1[0].1.is_selected(),
            Some(true)
        );

        fixture.set_value(Some(hm(12, 5)));
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(spin_buttons(&tree)[0].1.numeric_value(), Some(12.));
        assert_eq!(
            period_choices(&tree).unwrap().1[1].1.is_selected(),
            Some(true)
        );

        // Typing 0 is refused in h12; typing 1 commits 13:05 (PM); typing 13 is refused.
        fixture.clear_changes();
        fixture.click("segment/hour");
        fixture.type_text("0");
        fixture.key("enter");
        assert!(fixture.changes().is_empty(), "h12: 0 must be refused");
        fixture.key("escape");

        fixture.clear_changes();
        fixture.click("segment/hour");
        fixture.type_text("1");
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(hm(13, 5))]);

        fixture.clear_changes();
        fixture.click("segment/hour");
        fixture.type_text("13");
        fixture.key("enter");
        assert!(fixture.changes().is_empty(), "h12: 13 must be refused");
        fixture.key("escape");

        // Edges 1- and 12+ refused.
        fixture.click("segment/hour");
        fixture.clear_changes();
        fixture.key("down");
        assert_hour_edge_refused(&mut fixture, 1., "h12 1:05 PM hour-");
        fixture.key("enter");
        assert!(fixture.changes().is_empty());

        fixture.set_value(Some(hm(12, 5)));
        fixture.click("segment/hour");
        fixture.clear_changes();
        fixture.key("up");
        assert_hour_edge_refused(&mut fixture, 12., "h12 12:05 PM hour+");
        fixture.key("enter");
        assert!(fixture.changes().is_empty());
    }
}
