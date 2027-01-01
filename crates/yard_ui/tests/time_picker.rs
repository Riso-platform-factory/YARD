//! Behavioral, clock, bounds, weekend-context, and controlled-ownership tests
//! for `TimePicker` (`docs/src/development/date-pickers.md`, part B).

#[allow(dead_code)]
#[path = "support/time_picker.rs"]
mod support;

use chrono::Timelike;
use gpui::{
    FocusHandle, TestAppContext,
    accesskit::{Action, Invalid, Live, Role},
    px, size,
};
use support::{
    Fixture, TimePickerConfig, focused_node, hm, hms, period_choices, radio_buttons, radio_groups,
    spin_buttons, status_nodes, ymd,
};
use yard_ui::TimeConstraints;

#[gpui::test]
fn segments_step_navigate_type_commit_and_cancel_in_12h_and_24h_clocks(cx: &mut TestAppContext) {
    // 1. English (12-hour): hour, minute, and AM/PM segments; left/right, up/down, digits, Enter, Escape, blur.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(hm(9, 15)), // 9:15 AM
                ..TimePickerConfig::default()
            },
        );

        let hour_sel = fixture.selector("segment/hour");
        let minute_sel = fixture.selector("segment/minute");
        let period_sel = fixture.selector("segment/period");
        assert!(fixture.try_bounds(&hour_sel).is_some());
        assert!(fixture.try_bounds(&minute_sel).is_some());
        assert!(
            fixture.try_bounds(&period_sel).is_some(),
            "en (12-hour) must render the AM/PM segment"
        );

        // Move across segments with Left/Right without wrapping past the ends.
        fixture.click("segment/hour");
        let hour_focus = fixture.focused().expect("hour segment focus");
        fixture.key("left");
        assert_eq!(
            fixture.focused(),
            Some(hour_focus.clone()),
            "Left on the first segment must stay on hour"
        );

        fixture.key("right");
        let minute_focus = fixture.focused().expect("minute segment focus");
        assert_ne!(minute_focus, hour_focus);

        fixture.key("right");
        let period_focus = fixture.focused().expect("period segment focus");
        assert_ne!(period_focus, minute_focus);
        fixture.key("right");
        assert_eq!(
            fixture.focused(),
            Some(period_focus.clone()),
            "Right on the last segment must stay on period"
        );

        fixture.key("left");
        assert_eq!(fixture.focused(), Some(minute_focus));
        fixture.key("left");
        assert_eq!(fixture.focused(), Some(hour_focus));

        // Up/Down step hour and minute, Enter commits once.
        fixture.key("up"); // 10:15 AM
        assert!(
            fixture.changes().is_empty(),
            "stepping alone must stay in draft until Enter"
        );
        fixture.key("right");
        fixture.key("down"); // 10:14 AM
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(hm(10, 14))]);

        // Step AM -> PM with keyboard on period segment, then Enter commits 22:14.
        fixture.clear_changes();
        fixture.key("right"); // period
        fixture.key("down"); // AM -> PM
        assert!(
            fixture.changes().is_empty(),
            "stepping AM/PM with keyboard must stay in draft until Enter"
        );
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(hm(22, 14))]);

        // Escape cancels an uncommitted draft without leaking Escape to the outer host.
        fixture.clear_changes();
        fixture.click("segment/hour");
        fixture.type_text("07");
        fixture.key("escape");
        assert!(fixture.changes().is_empty());
        assert_eq!(fixture.value(), Some(hm(22, 14)));
        assert_eq!(
            fixture.host_escapes(),
            0,
            "Escape cancelling a segment draft must not leak to the outer host"
        );
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(spin_buttons(&tree)[0].1.numeric_value(), Some(10.));

        // Leaving after Escape still commits nothing.
        fixture.click_raw("outside");
        assert!(
            fixture.changes().is_empty(),
            "leaving the field after Escape must commit nothing"
        );

        // Blur (clicking outside) commits a valid uncommitted draft once like Enter.
        fixture.click("segment/minute");
        fixture.type_text("45");
        assert!(
            fixture.changes().is_empty(),
            "typing alone must stay in draft until Enter or blur"
        );
        fixture.click_raw("outside");
        assert_eq!(
            fixture.changes(),
            vec![Some(hm(22, 45))],
            "blurring a valid uncommitted draft must commit it once"
        );
        assert_eq!(fixture.value(), Some(hm(22, 45)));
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(spin_buttons(&tree)[1].1.numeric_value(), Some(45.));
    }

    // 2. Vietnamese (24-hour): hour and minute only, no AM/PM segment.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(hm(13, 15)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("vi");

        let period_sel = fixture.selector("segment/period");
        assert!(
            fixture.try_bounds(&period_sel).is_none(),
            "vi (24-hour) must not render an AM/PM segment"
        );

        fixture.click("segment/hour");
        fixture.type_text("14");
        fixture.key("right");
        fixture.type_text("35");
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(hm(14, 35))]);

        // Escape cancels draft in 24-hour mode too.
        fixture.clear_changes();
        fixture.click("segment/hour");
        fixture.key("up");
        fixture.key("escape");
        assert!(fixture.changes().is_empty());
        assert_eq!(fixture.value(), Some(hm(14, 35)));
    }
}

#[gpui::test]
fn noon_midnight_and_12_and_24_hour_conversions_are_exact(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        TimePickerConfig {
            value: Some(hm(0, 0)), // Midnight: 12:00 AM / 00:00
            ..TimePickerConfig::default()
        },
    );

    // Midnight (00:00) in en (12h) is 12:00 AM.
    let tree = fixture.drawn_a11y_tree();
    let spins = spin_buttons(&tree);
    assert_eq!(spins.len(), 2);
    assert_eq!(spins[0].1.numeric_value(), Some(12.), "00:00 -> 12 AM hour");
    assert_eq!(spins[1].1.numeric_value(), Some(0.), "00:00 -> 00 minute");
    let (_, choices) = period_choices(&tree).expect("en AM/PM choices");
    assert_eq!(choices[0].1.is_selected(), Some(true), "00:00 must be AM");
    assert_eq!(choices[1].1.is_selected(), Some(false));

    // Midnight (00:00) in vi and fa-IR (24h) is 00:00 with no AM/PM control.
    for tag in ["vi", "fa-IR"] {
        fixture.set_locale(tag);
        let tree = fixture.drawn_a11y_tree();
        let spins = spin_buttons(&tree);
        assert_eq!(spins.len(), 2, "{tag}: 2 spin buttons");
        assert_eq!(
            spins[0].1.numeric_value(),
            Some(0.),
            "{tag}: 00:00 hour must be 0"
        );
        assert_eq!(
            spins[1].1.numeric_value(),
            Some(0.),
            "{tag}: 00:00 minute must be 0"
        );
        assert!(
            radio_groups(&tree).is_empty(),
            "{tag}: 24-hour locale must not expose AM/PM control"
        );
    }

    // Noon (12:00) in en (12h) is 12:00 PM; in vi (24h) is 12:00.
    fixture.set_locale("en");
    fixture.set_value(Some(hm(12, 0)));
    let tree = fixture.drawn_a11y_tree();
    let spins = spin_buttons(&tree);
    assert_eq!(spins[0].1.numeric_value(), Some(12.), "12:00 -> 12 PM hour");
    assert_eq!(spins[1].1.numeric_value(), Some(0.), "12:00 -> 00 minute");
    let (_, choices) = period_choices(&tree).expect("en AM/PM choices");
    assert_eq!(choices[0].1.is_selected(), Some(false));
    assert_eq!(choices[1].1.is_selected(), Some(true), "12:00 must be PM");

    // Switching 12:00 PM -> AM commits midnight (00:00); switching back AM -> PM commits noon (12:00).
    fixture.clear_changes();
    fixture.click("segment/period/am");
    assert_eq!(
        fixture.changes(),
        vec![Some(hm(0, 0))],
        "12:00 PM -> AM must commit midnight 00:00"
    );

    fixture.clear_changes();
    fixture.click("segment/period/pm");
    assert_eq!(
        fixture.changes(),
        vec![Some(hm(12, 0))],
        "12:00 AM -> PM must commit noon 12:00"
    );

    // Typing 12:00 AM from 13:15 commits 00:00; typing 12:00 PM commits 12:00.
    fixture.set_value(Some(hm(13, 15)));
    let tree = fixture.drawn_a11y_tree();
    assert_eq!(
        spin_buttons(&tree)[0].1.numeric_value(),
        Some(1.),
        "13:15 in 12h must show hour 1"
    );
    assert_eq!(
        period_choices(&tree).unwrap().1[1].1.is_selected(),
        Some(true),
        "13:15 must be PM"
    );

    fixture.clear_changes();
    fixture.click("segment/hour");
    fixture.type_text("12");
    fixture.key("right");
    fixture.type_text("00");
    fixture.key("right");
    fixture.key("up"); // PM -> AM
    fixture.key("enter");
    assert_eq!(
        fixture.changes(),
        vec![Some(hm(0, 0))],
        "typing 12:00 AM must commit 00:00"
    );

    fixture.clear_changes();
    fixture.click("segment/hour");
    fixture.type_text("12");
    fixture.key("right");
    fixture.type_text("00");
    fixture.key("right");
    fixture.key("down"); // AM -> PM
    fixture.key("enter");
    assert_eq!(
        fixture.changes(),
        vec![Some(hm(12, 0))],
        "typing 12:00 PM must commit 12:00"
    );

    // Round-trip key civil times across 12h (en) and 24h (vi).
    for (civil, expected_12h_hour, is_pm) in [
        (hm(0, 45), 12., false),
        (hm(1, 5), 1., false),
        (hm(11, 59), 11., false),
        (hm(12, 45), 12., true),
        (hm(13, 15), 1., true),
        (hm(23, 59), 11., true),
    ] {
        fixture.set_locale("en");
        fixture.set_value(Some(civil));
        let en_tree = fixture.drawn_a11y_tree();
        let en_spins = spin_buttons(&en_tree);
        assert_eq!(en_spins[0].1.numeric_value(), Some(expected_12h_hour));
        assert_eq!(
            en_spins[1].1.numeric_value(),
            Some(f64::from(civil.minute()))
        );
        let (_, en_choices) = period_choices(&en_tree).expect("en period choices");
        assert_eq!(en_choices[0].1.is_selected(), Some(!is_pm));
        assert_eq!(en_choices[1].1.is_selected(), Some(is_pm));

        fixture.set_locale("vi");
        let vi_tree = fixture.drawn_a11y_tree();
        let vi_spins = spin_buttons(&vi_tree);
        assert_eq!(vi_spins[0].1.numeric_value(), Some(f64::from(civil.hour())));
        assert_eq!(
            vi_spins[1].1.numeric_value(),
            Some(f64::from(civil.minute()))
        );
    }

    // Typing 00:00 and 23:59 in vi (24h).
    fixture.set_locale("vi");
    fixture.clear_changes();
    fixture.click("segment/hour");
    fixture.type_text("00");
    fixture.key("right");
    fixture.type_text("00");
    fixture.key("enter");
    assert_eq!(fixture.changes(), vec![Some(hm(0, 0))]);

    fixture.clear_changes();
    fixture.click("segment/hour");
    fixture.type_text("23");
    fixture.key("right");
    fixture.type_text("59");
    fixture.key("enter");
    assert_eq!(fixture.changes(), vec![Some(hm(23, 59))]);
}

#[gpui::test]
fn minutes_only_exposes_no_seconds_segment_and_commits_zero_seconds(cx: &mut TestAppContext) {
    let initial = hms(13, 15, 42);
    let mut fixture = Fixture::open(
        cx,
        TimePickerConfig {
            value: Some(initial),
            ..TimePickerConfig::default()
        },
    );

    for tag in ["en", "vi", "fa-IR"] {
        fixture.set_locale(tag);
        let second_sel = fixture.selector("segment/second");
        assert!(
            fixture.try_bounds(&second_sel).is_none(),
            "{tag}: TimePicker is minutes-only and must never draw a seconds segment"
        );
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(
            spin_buttons(&tree).len(),
            2,
            "{tag}: TimePicker must expose only hour and minute spin buttons"
        );
    }

    // Caller's value with seconds is never mutated on render.
    assert_eq!(fixture.value(), Some(initial));
    assert!(fixture.changes().is_empty());

    // Committing an edit always emits minute-precision NaiveTime (second == 0, nanosecond == 0).
    fixture.set_locale("vi");
    fixture.click("segment/minute");
    fixture.key("up");
    fixture.key("enter");
    assert_eq!(fixture.changes(), vec![Some(hm(13, 16))]);
    let committed = fixture.value().expect("committed time");
    assert_eq!(committed.second(), 0);
    assert_eq!(committed.nanosecond(), 0);
}

#[gpui::test]
fn stepping_at_clock_extremes_never_wraps_or_rolls_over(cx: &mut TestAppContext) {
    // 1. 24-hour extremes in vi: 23:59 never wraps to 00:00, 00:00 never wraps to 23:59,
    //    minute stepping never carries/borrows into the hour.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(hm(23, 59)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("vi");

        fixture.click("segment/hour");
        fixture.key("up");
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(
            spin_buttons(&tree)[0].1.numeric_value(),
            Some(23.),
            "24h hour 23 + Up must not wrap to 0"
        );

        fixture.click("segment/minute");
        fixture.key("up");
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(spin_buttons(&tree)[0].1.numeric_value(), Some(23.));
        assert_eq!(
            spin_buttons(&tree)[1].1.numeric_value(),
            Some(59.),
            "minute 59 + Up must not wrap to 00 or roll over midnight"
        );

        fixture.set_value(Some(hm(0, 0)));
        fixture.click("segment/hour");
        fixture.key("down");
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(
            spin_buttons(&tree)[0].1.numeric_value(),
            Some(0.),
            "24h hour 0 + Down must not wrap to 23"
        );

        fixture.click("segment/minute");
        fixture.key("down");
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(spin_buttons(&tree)[0].1.numeric_value(), Some(0.));
        assert_eq!(
            spin_buttons(&tree)[1].1.numeric_value(),
            Some(0.),
            "minute 0 + Down must not wrap to 59 or roll back"
        );

        fixture.set_value(Some(hm(10, 0)));
        fixture.click("segment/minute");
        fixture.key("down");
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(spin_buttons(&tree)[0].1.numeric_value(), Some(10.));
        assert_eq!(spin_buttons(&tree)[1].1.numeric_value(), Some(0.));
    }

    // 2. 12-hour extremes in en: hour 12 + Up never wraps to 1, hour 1 + Down never wraps to 12.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(hm(12, 59)), // 12:59 PM
                ..TimePickerConfig::default()
            },
        );
        fixture.click("segment/hour");
        fixture.key("up");
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(
            spin_buttons(&tree)[0].1.numeric_value(),
            Some(12.),
            "12h hour 12 + Up must not wrap to 1"
        );
        assert_eq!(
            period_choices(&tree).unwrap().1[1].1.is_selected(),
            Some(true),
            "stepping hour at 12 must not flip PM to AM"
        );

        fixture.click("segment/minute");
        fixture.key("up");
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(spin_buttons(&tree)[1].1.numeric_value(), Some(59.));

        fixture.set_value(Some(hm(1, 0))); // 1:00 AM
        fixture.click("segment/hour");
        fixture.key("down");
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(
            spin_buttons(&tree)[0].1.numeric_value(),
            Some(1.),
            "12h hour 1 + Down must not wrap to 12"
        );
        assert_eq!(
            period_choices(&tree).unwrap().1[0].1.is_selected(),
            Some(true),
            "stepping hour at 1 must not flip AM to PM"
        );
    }
}

#[gpui::test]
fn inclusive_bounds_and_impossible_times_refuse_with_message_never_wrapping_or_rounding(
    cx: &mut TestAppContext,
) {
    // 1. Inclusive min (09:00) and max (17:30) in vi (24h).
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(hm(13, 15)),
                constraints: TimeConstraints::new().min(hm(9, 0)).max(hm(17, 30)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("vi");
        let err_sel = fixture.selector("error");

        // Exact min (09:00) commits.
        fixture.click("segment/hour");
        fixture.type_text("09");
        fixture.key("right");
        fixture.type_text("00");
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(hm(9, 0))]);
        assert!(fixture.try_bounds(&err_sel).is_none());

        // Exact max (17:30) commits.
        fixture.clear_changes();
        fixture.click("segment/hour");
        fixture.type_text("17");
        fixture.key("right");
        fixture.type_text("30");
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(hm(17, 30))]);
        assert!(fixture.try_bounds(&err_sel).is_none());

        // Out-of-bounds below min (08:59) and above max (17:31) are refused, never rounded.
        for (h, m, label) in [
            ("08", "59", "below min 08:59"),
            ("17", "31", "above max 17:31"),
            ("24", "00", "impossible 24h hour 24:00"),
            ("99", "00", "impossible 24h hour 99:00"),
            ("12", "60", "impossible minute 12:60"),
            ("12", "99", "impossible minute 12:99"),
        ] {
            fixture.clear_changes();
            fixture.click("segment/hour");
            fixture.type_text(h);
            fixture.key("right");
            fixture.type_text(m);
            fixture.key("enter");
            assert!(
                fixture.changes().is_empty(),
                "{label}: must be refused, never rounded or wrapped"
            );
            assert_eq!(
                fixture.value(),
                Some(hm(17, 30)),
                "{label}: committed value must stay unchanged"
            );
            assert!(
                fixture.try_bounds(&err_sel).is_some(),
                "{label}: refusal must show an inline error message"
            );
            fixture.key("escape");
            assert!(
                fixture.try_bounds(&err_sel).is_none(),
                "{label}: Escape must cancel invalid draft and clear error"
            );
        }
    }

    // 2. 12-hour impossible hours (00, 13), impossible minutes (60), and out-of-bounds AM/PM switch.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(hm(10, 0)), // 10:00 AM
                constraints: TimeConstraints::new().min(hm(9, 0)).max(hm(17, 30)),
                ..TimePickerConfig::default()
            },
        );
        let err_sel = fixture.selector("error");

        // Switching 10:00 AM -> 10:00 PM (22:00 > 17:30) is refused, never clamped.
        fixture.click("segment/period/pm");
        assert!(
            fixture.changes().is_empty(),
            "10:00 PM is past 17:30 max and must be refused"
        );
        assert_eq!(fixture.value(), Some(hm(10, 0)));
        assert!(fixture.try_bounds(&err_sel).is_some());
        fixture.key("escape");

        for (h, m, label) in [
            ("00", "15", "impossible 12h hour 00"),
            ("13", "15", "impossible 12h hour 13"),
            ("10", "60", "impossible minute 60"),
        ] {
            fixture.clear_changes();
            fixture.click("segment/hour");
            fixture.type_text(h);
            fixture.key("right");
            fixture.type_text(m);
            fixture.key("enter");
            assert!(
                fixture.changes().is_empty(),
                "{label}: must be refused, never wrapped or rounded"
            );
            assert_eq!(fixture.value(), Some(hm(10, 0)));
            assert!(fixture.try_bounds(&err_sel).is_some());
            fixture.key("escape");
        }
    }

    // 3. Single-minute domain (min == max == 12:00) and incomplete draft from None.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: None,
                constraints: TimeConstraints::new().min(hm(12, 0)).max(hm(12, 0)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("vi");
        let err_sel = fixture.selector("error");

        // Incomplete draft (only hour typed, minute still None) is refused on Enter.
        fixture.click("segment/hour");
        fixture.type_text("12");
        fixture.key("enter");
        assert!(
            fixture.changes().is_empty(),
            "incomplete draft without minute must be refused"
        );
        assert!(fixture.try_bounds(&err_sel).is_some());

        // Completing minute to 11:59 or 12:01 is refused; 12:00 commits.
        fixture.key("escape");
        fixture.click("segment/hour");
        fixture.type_text("11");
        fixture.key("right");
        fixture.type_text("59");
        fixture.key("enter");
        assert!(fixture.changes().is_empty());

        fixture.click("segment/hour");
        fixture.type_text("12");
        fixture.key("right");
        fixture.type_text("00");
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(hm(12, 0))]);
        assert!(fixture.try_bounds(&err_sel).is_none());
    }
}

#[gpui::test]
fn reversed_bounds_and_out_of_bounds_value_report_invalid_without_mutating(
    cx: &mut TestAppContext,
) {
    // 1. Reversed bounds (min > max): never treated as an overnight window; shown invalid, value preserved, Clear works.
    {
        let mut app = cx.new_app();
        let initial = hm(12, 0);
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(initial),
                constraints: TimeConstraints::new().min(hm(17, 0)).max(hm(9, 0)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("vi");

        let err_sel = fixture.selector("error");
        assert!(
            fixture.try_bounds(&err_sel).is_some(),
            "reversed bounds must render an inline error reason"
        );
        let tree = fixture.drawn_a11y_tree();
        assert!(
            tree.nodes
                .iter()
                .any(|(_, node)| node.invalid() == Some(Invalid::True)),
            "reversed bounds must mark the picker invalid in accessibility"
        );
        assert_eq!(fixture.value(), Some(initial));
        assert!(
            fixture.changes().is_empty(),
            "reversed bounds must never silently coerce or emit a change"
        );

        // No time can be committed when bounds are reversed (including 09:00, 17:00, 22:00).
        for (h, m) in [("09", "00"), ("17", "00"), ("22", "00")] {
            fixture.click("segment/hour");
            fixture.type_text(h);
            fixture.key("right");
            fixture.type_text(m);
            fixture.key("enter");
            assert!(
                fixture.changes().is_empty(),
                "reversed bounds must refuse committing {h}:{m}"
            );
        }
        assert_eq!(fixture.value(), Some(initial));

        // Clear still works to drop the value.
        fixture.click("clear");
        assert_eq!(fixture.changes(), vec![None]);
        assert_eq!(fixture.value(), None);
    }

    // 2. Value outside valid bounds: shown invalid with reason, never coerced; repair and Clear both work.
    {
        let mut app = cx.new_app();
        let outside = hm(8, 0);
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(outside),
                constraints: TimeConstraints::new().min(hm(9, 0)).max(hm(17, 30)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("vi");

        let err_sel = fixture.selector("error");
        assert!(
            fixture.try_bounds(&err_sel).is_some(),
            "out-of-bounds value must display an invalid reason"
        );
        let tree = fixture.drawn_a11y_tree();
        assert!(
            tree.nodes
                .iter()
                .any(|(_, node)| node.invalid() == Some(Invalid::True))
        );
        assert_eq!(fixture.value(), Some(outside));
        assert!(fixture.changes().is_empty());

        // Repairing to an allowed time commits and clears the invalid state.
        fixture.click("segment/hour");
        fixture.type_text("10");
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(hm(10, 0))]);
        assert!(
            fixture.try_bounds(&err_sel).is_none(),
            "repairing an out-of-bounds value must clear the inline error"
        );

        // Setting value above max again shows invalid, and Clear drops it to None.
        fixture.clear_changes();
        fixture.set_value(Some(hm(18, 0)));
        assert!(fixture.try_bounds(&err_sel).is_some());
        assert!(fixture.changes().is_empty());
        fixture.click("clear");
        assert_eq!(fixture.changes(), vec![None]);
        assert_eq!(fixture.value(), None);
    }
}

#[gpui::test]
fn no_weekends_applies_only_with_its_date_and_has_no_effect_without_one(cx: &mut TestAppContext) {
    // 2024-03-01 is Friday, 2024-03-02 is Saturday, 2024-03-03 is Sunday.
    let fri = ymd(2024, 3, 1);
    let sat = ymd(2024, 3, 2);
    let sun = ymd(2024, 3, 3);

    // 1. no_weekends(true) WITHOUT on_date(...) has NO effect in any locale.
    for tag in ["en", "vi", "fa-IR"] {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(hm(13, 15)),
                constraints: TimeConstraints::new()
                    .min(hm(9, 0))
                    .max(hm(17, 30))
                    .no_weekends(true),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale(tag);

        let err_sel = fixture.selector("error");
        assert!(
            fixture.try_bounds(&err_sel).is_none(),
            "{tag}: no_weekends(true) without a date must have no effect"
        );
        let tree = fixture.drawn_a11y_tree();
        assert!(
            tree.nodes.iter().all(|(_, node)| node.invalid().is_none()),
            "{tag}: no_weekends(true) without a date must not mark picker invalid"
        );

        fixture.click("segment/minute");
        fixture.key("up");
        fixture.key("enter");
        assert_eq!(
            fixture.changes(),
            vec![Some(hm(13, 16))],
            "{tag}: edits must commit normally when no_weekends(true) has no date"
        );
    }

    // 2. no_weekends(true) WITH on_date(...) follows each locale's weekend:
    //    Sat/Sun in en & vi; Friday only in fa-IR.
    for (tag, weekend_dates, workday_dates) in [
        ("en", vec![sat, sun], vec![fri]),
        ("vi", vec![sat, sun], vec![fri]),
        ("fa-IR", vec![fri], vec![sat, sun]),
    ] {
        for &weekend in &weekend_dates {
            let mut app = cx.new_app();
            let initial = hm(13, 15);
            let mut fixture = Fixture::open(
                &mut app,
                TimePickerConfig {
                    value: Some(initial),
                    constraints: TimeConstraints::new()
                        .min(hm(9, 0))
                        .max(hm(17, 30))
                        .no_weekends(true)
                        .on_date(weekend),
                    ..TimePickerConfig::default()
                },
            );
            fixture.set_locale(tag);

            let err_sel = fixture.selector("error");
            assert!(
                fixture.try_bounds(&err_sel).is_some(),
                "{tag}/{weekend}: weekend context date with no_weekends(true) must show an explanation"
            );
            let tree = fixture.drawn_a11y_tree();
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, node)| node.invalid() == Some(Invalid::True)),
                "{tag}/{weekend}: weekend-blocked time picker must be invalid in accessibility"
            );
            assert_eq!(fixture.value(), Some(initial));
            assert!(fixture.changes().is_empty());

            // Keyboard and accessibility edits are refused while blocked by the weekend date.
            fixture.click("segment/minute");
            fixture.key("up");
            fixture.key("enter");
            for (id, _) in spin_buttons(&tree) {
                fixture.dispatch_a11y(id, Action::Increment, None);
            }
            assert!(
                fixture.changes().is_empty(),
                "{tag}/{weekend}: weekend-blocked time picker must refuse commits"
            );
            assert_eq!(fixture.value(), Some(initial));

            // Turning no_weekends(false) for the same Saturday clears the error and allows edits.
            fixture.set_constraints(
                TimeConstraints::new()
                    .min(hm(9, 0))
                    .max(hm(17, 30))
                    .no_weekends(false)
                    .on_date(weekend),
            );
            assert!(
                fixture.changes().is_empty(),
                "{tag}/{weekend}: disabling no_weekends must not emit on_change"
            );
            assert!(
                fixture.try_bounds(&err_sel).is_none(),
                "{tag}/{weekend}: disabling no_weekends must clear the weekend error"
            );
            fixture.click("segment/minute");
            fixture.key("up");
            fixture.key("enter");
            assert_eq!(fixture.changes(), vec![Some(hm(13, 16))]);
        }

        for &workday in &workday_dates {
            let mut app = cx.new_app();
            let mut fixture = Fixture::open(
                &mut app,
                TimePickerConfig {
                    value: Some(hm(13, 15)),
                    constraints: TimeConstraints::new()
                        .min(hm(9, 0))
                        .max(hm(17, 30))
                        .no_weekends(true)
                        .on_date(workday),
                    ..TimePickerConfig::default()
                },
            );
            fixture.set_locale(tag);
            let err_sel = fixture.selector("error");
            assert!(
                fixture.try_bounds(&err_sel).is_none(),
                "{tag}/{workday}: workday context date must allow edits"
            );
            fixture.click("segment/minute");
            fixture.key("up");
            fixture.key("enter");
            assert_eq!(fixture.changes(), vec![Some(hm(13, 16))]);
        }
    }

    // 3. Switching locale on Saturday 2024-03-02 with no_weekends(true): blocked in en, allowed in fa-IR.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(hm(13, 15)),
                constraints: TimeConstraints::new()
                    .min(hm(9, 0))
                    .max(hm(17, 30))
                    .no_weekends(true)
                    .on_date(sat),
                ..TimePickerConfig::default()
            },
        );
        let err_sel = fixture.selector("error");
        assert!(fixture.try_bounds(&err_sel).is_some());

        fixture.set_locale("fa-IR");
        assert!(
            fixture.try_bounds(&err_sel).is_none(),
            "Saturday is a workday in fa-IR, so switching locale must clear the weekend error"
        );
        assert!(fixture.changes().is_empty());
        fixture.click("segment/minute");
        fixture.key("up");
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(hm(13, 16))]);
    }
}

#[gpui::test]
fn constraint_changes_recompute_refusal_feedback_without_emitting_on_change(
    cx: &mut TestAppContext,
) {
    let initial = hm(10, 0);
    let mut fixture = Fixture::open(
        cx,
        TimePickerConfig {
            value: Some(initial),
            constraints: TimeConstraints::new().max(hm(17, 30)),
            ..TimePickerConfig::default()
        },
    );
    fixture.set_locale("vi");
    let err_sel = fixture.selector("error");

    // Refuse out-of-bounds draft 18:00.
    fixture.click("segment/hour");
    fixture.type_text("18");
    fixture.key("enter");
    assert!(fixture.changes().is_empty());
    assert!(fixture.try_bounds(&err_sel).is_some());
    let bounds_tree = fixture.drawn_a11y_tree();
    let (_, bounds_hour) = focused_node(&bounds_tree).expect("hour keeps focus on refusal");
    assert_eq!(bounds_hour.role(), Role::SpinButton);
    assert_eq!(bounds_hour.invalid(), Some(Invalid::True));
    let bounds_reason = bounds_hour
        .description()
        .expect("bounds refusal description")
        .to_owned();
    assert!(!bounds_reason.trim().is_empty());

    // Switch constraints directly to a weekend block on Saturday 2024-03-02: reason recomputes.
    fixture.set_constraints(
        TimeConstraints::new()
            .no_weekends(true)
            .on_date(ymd(2024, 3, 2)),
    );
    assert!(
        fixture.changes().is_empty(),
        "changing constraints must never fire on_change"
    );
    let weekend_tree = fixture.drawn_a11y_tree();
    let (_, weekend_hour) = focused_node(&weekend_tree).expect("hour keeps focus");
    let weekend_reason = weekend_hour
        .description()
        .expect("recomputed weekend description")
        .to_owned();
    assert_ne!(
        weekend_reason, bounds_reason,
        "changing constraints from bounds to weekend must recompute the refusal message"
    );

    // Relax constraints so 18:00 is allowed: refusal clears without calling on_change.
    fixture.set_constraints(TimeConstraints::new());
    assert!(
        fixture.changes().is_empty(),
        "relaxing constraints must never fire on_change"
    );
    assert!(
        fixture.try_bounds(&err_sel).is_none(),
        "relaxing constraints must clear the inline refusal message"
    );
    let relaxed_tree = fixture.drawn_a11y_tree();
    let (_, relaxed_hour) = focused_node(&relaxed_tree).expect("hour stays focused");
    assert_eq!(relaxed_hour.invalid(), None);

    // Tighten constraints below controlled value 10:00 (min 11:00): invalid appears without on_change.
    fixture.set_constraints(TimeConstraints::new().min(hm(11, 0)));
    assert!(fixture.changes().is_empty());
    assert_eq!(fixture.value(), Some(initial));
    assert!(fixture.try_bounds(&err_sel).is_some());
    let tightened_tree = fixture.drawn_a11y_tree();
    let (_, tightened_hour) = focused_node(&tightened_tree).expect("hour focused");
    assert_eq!(tightened_hour.invalid(), Some(Invalid::True));
}

#[gpui::test]
fn controlled_value_only_changes_through_on_change_and_disabled_refuses_all_input(
    cx: &mut TestAppContext,
) {
    // 1. Controlled: when the application ignores on_change, the displayed value stays owned.
    let owned = hm(9, 15);
    let mut fixture = Fixture::open(
        cx,
        TimePickerConfig {
            value: Some(owned),
            apply_changes: false,
            ..TimePickerConfig::default()
        },
    );
    fixture.click("segment/hour");
    fixture.key("up");
    fixture.key("enter");
    assert_eq!(fixture.changes(), vec![Some(hm(10, 15))]);
    assert_eq!(fixture.value(), Some(owned));
    let tree = fixture.drawn_a11y_tree();
    assert_eq!(
        spin_buttons(&tree)[0].1.numeric_value(),
        Some(9.),
        "when app ignores on_change, displayed hour must stay on app-owned value"
    );

    // Clicking PM reports 21:15 to on_change, but displayed period remains AM when ignored.
    fixture.clear_changes();
    fixture.click("segment/period/pm");
    assert_eq!(fixture.changes(), vec![Some(hm(21, 15))]);
    let tree = fixture.drawn_a11y_tree();
    assert_eq!(
        period_choices(&tree).unwrap().1[0].1.is_selected(),
        Some(true),
        "when app ignores on_change, displayed AM/PM must stay on app-owned value"
    );

    // External update from app updates UI without emitting on_change and cancels any draft.
    fixture.clear_changes();
    fixture.click("segment/minute");
    fixture.type_text("40");
    fixture.set_value(Some(hm(14, 25)));
    assert!(fixture.changes().is_empty());
    let tree = fixture.drawn_a11y_tree();
    let spins = spin_buttons(&tree);
    assert_eq!(spins[0].1.numeric_value(), Some(2.));
    assert_eq!(spins[1].1.numeric_value(), Some(25.));
    assert_eq!(
        period_choices(&tree).unwrap().1[1].1.is_selected(),
        Some(true)
    );

    // Clear emits None once; when already None, Clear is absent or no-op.
    fixture.state.borrow_mut().config.apply_changes = true;
    fixture.clear_changes();
    fixture.click("clear");
    assert_eq!(fixture.changes(), vec![None]);
    assert_eq!(fixture.value(), None);

    fixture.clear_changes();
    let clear_sel = fixture.selector("clear");
    if fixture.try_bounds(&clear_sel).is_some() {
        fixture.click("clear");
    }
    assert!(
        fixture.changes().is_empty(),
        "clearing when value is already None must not emit a redundant change"
    );

    // 2. Disabled picker refuses keyboard, pointer, Clear, and accessibility actions.
    fixture.set_value(Some(hm(14, 25)));
    fixture.clear_changes();
    fixture.set_disabled(true);
    fixture.click("segment/hour");
    fixture.key("up");
    fixture.type_text("10");
    fixture.key("enter");
    fixture.click("segment/period/am");
    if fixture.try_bounds(&clear_sel).is_some() {
        fixture.click("clear");
    }
    let tree = fixture.drawn_a11y_tree();
    for (id, node) in spin_buttons(&tree) {
        assert!(
            node.is_disabled(),
            "disabled picker spinbutton must be disabled"
        );
        fixture.dispatch_a11y(id, Action::Increment, None);
    }
    for (id, node) in radio_buttons(&tree) {
        assert!(
            node.is_disabled(),
            "disabled picker AM/PM choice must be disabled"
        );
        fixture.dispatch_a11y(id, Action::Click, None);
    }
    assert!(
        fixture.changes().is_empty(),
        "disabled picker must never emit on_change"
    );
}

fn assert_keyboard_step_refused(
    fixture: &mut Fixture,
    expected_focus: &FocusHandle,
    expected_value: chrono::NaiveTime,
    segment_index: usize,
    expected_segment_num: f64,
    context: &str,
) {
    assert!(
        fixture.changes().is_empty(),
        "{context}: refused step must emit zero on_change calls"
    );
    assert_eq!(
        fixture.value(),
        Some(expected_value),
        "{context}: refused step must leave owned value unchanged"
    );
    let err_sel = fixture.selector("error");
    assert!(
        fixture.try_bounds(&err_sel).is_some(),
        "{context}: refused step must show an inline refusal message"
    );
    assert_eq!(
        fixture.focused(),
        Some(expected_focus.clone()),
        "{context}: refused segment must keep real window focus"
    );

    let tree = fixture.drawn_a11y_tree();
    assert_eq!(
        spin_buttons(&tree)[segment_index].1.numeric_value(),
        Some(expected_segment_num),
        "{context}: segment numeric value must remain {expected_segment_num}"
    );
    let (_, focused) = focused_node(&tree)
        .unwrap_or_else(|| panic!("{context}: refused segment must remain focused in a11y tree"));
    assert_eq!(focused.role(), Role::SpinButton, "{context}");
    assert_eq!(
        focused.invalid(),
        Some(Invalid::True),
        "{context}: refused segment must be marked invalid"
    );
    let polite: Vec<_> = status_nodes(&tree)
        .into_iter()
        .filter(|(_, node)| node.live() == Some(Live::Polite))
        .collect();
    assert_eq!(
        polite.len(),
        1,
        "{context}: refused step must announce once via polite status"
    );
    let reason = polite[0]
        .1
        .label()
        .expect("polite status must expose refusal text");
    assert!(!reason.trim().is_empty(), "{context}");
    assert_eq!(
        polite[0].1.value(),
        Some(reason),
        "{context}: polite status name and value must match"
    );
    assert!(
        focused
            .description()
            .is_some_and(|desc| desc.contains(reason)),
        "{context}: refused segment description ({:?}) must carry refusal reason ({reason:?})",
        focused.description()
    );
}

#[gpui::test]
fn clock_edge_steps_and_invalid_typed_step_refuse_without_committing(cx: &mut TestAppContext) {
    // 1. 24-hour clock (vi): 23:59 minute Up, typing 99 + Up + Enter, 00:00 minute Down,
    //    and hour ends (23 Up, 0 Down).
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(hm(23, 59)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("vi");

        // At 23:59, Up on minute is refused with message, focus kept, polite status, zero on_change;
        // Enter afterwards submits nothing new.
        fixture.click("segment/minute");
        let minute_focus = fixture.focused().expect("minute focus");
        fixture.clear_changes();
        fixture.key("up");
        assert_keyboard_step_refused(
            &mut fixture,
            &minute_focus,
            hm(23, 59),
            1,
            59.,
            "vi 23:59 min+",
        );
        fixture.key("enter");
        assert!(
            fixture.changes().is_empty(),
            "vi 23:59 min+: Enter after refused step must submit nothing new"
        );
        assert_eq!(fixture.value(), Some(hm(23, 59)));

        // Typing 99 then Up then Enter is refused, not converted to 59.
        fixture.key("escape");
        fixture.click("segment/minute");
        let minute_focus = fixture.focused().expect("minute focus");
        fixture.clear_changes();
        fixture.type_text("99");
        fixture.key("up");
        assert_keyboard_step_refused(
            &mut fixture,
            &minute_focus,
            hm(23, 59),
            1,
            99.,
            "vi typed 99 + up",
        );
        fixture.key("enter");
        assert!(
            fixture.changes().is_empty(),
            "vi typed 99 + up + enter: must be refused, never converted to 59 and committed"
        );
        assert_eq!(fixture.value(), Some(hm(23, 59)));
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(
            spin_buttons(&tree)[1].1.numeric_value(),
            Some(99.),
            "vi typed 99 + up + enter: draft must stay 99, not be clamped to 59"
        );

        // 24h hour upper end: 23 + Up refused, Enter submits nothing new.
        fixture.key("escape");
        fixture.click("segment/hour");
        let hour_focus = fixture.focused().expect("hour focus");
        fixture.clear_changes();
        fixture.key("up");
        assert_keyboard_step_refused(
            &mut fixture,
            &hour_focus,
            hm(23, 59),
            0,
            23.,
            "vi 23:59 hour+",
        );
        fixture.key("enter");
        assert!(fixture.changes().is_empty());

        // 24h lower ends at 00:00: minute 0 + Down and hour 0 + Down refused.
        fixture.set_value(Some(hm(0, 0)));
        fixture.click("segment/minute");
        let minute_focus = fixture.focused().expect("minute focus");
        fixture.clear_changes();
        fixture.key("down");
        assert_keyboard_step_refused(
            &mut fixture,
            &minute_focus,
            hm(0, 0),
            1,
            0.,
            "vi 00:00 min-",
        );
        fixture.key("enter");
        assert!(fixture.changes().is_empty());

        fixture.key("escape");
        fixture.click("segment/hour");
        let hour_focus = fixture.focused().expect("hour focus");
        fixture.clear_changes();
        fixture.key("down");
        assert_keyboard_step_refused(&mut fixture, &hour_focus, hm(0, 0), 0, 0., "vi 00:00 hour-");
        fixture.key("enter");
        assert!(fixture.changes().is_empty());
    }

    // 2. 12-hour clock (en): hour ends (12 + Up in AM and PM, 1 + Down in AM and PM).
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(hm(12, 59)), // 12:59 PM
                ..TimePickerConfig::default()
            },
        );

        for (value, key, expected_hour, is_pm, label) in [
            (hm(12, 59), "up", 12., true, "en 12:59 PM hour+"),
            (hm(0, 59), "up", 12., false, "en 12:59 AM hour+"),
            (hm(1, 0), "down", 1., false, "en 1:00 AM hour-"),
            (hm(13, 0), "down", 1., true, "en 1:00 PM hour-"),
        ] {
            fixture.set_value(Some(value));
            fixture.click("segment/hour");
            let hour_focus = fixture.focused().expect("hour focus");
            fixture.clear_changes();
            fixture.key(key);
            assert_keyboard_step_refused(&mut fixture, &hour_focus, value, 0, expected_hour, label);
            let tree = fixture.drawn_a11y_tree();
            let (_, choices) = period_choices(&tree).expect("en AM/PM choices");
            assert_eq!(choices[0].1.is_selected(), Some(!is_pm), "{label}");
            assert_eq!(choices[1].1.is_selected(), Some(is_pm), "{label}");
            fixture.key("enter");
            assert!(
                fixture.changes().is_empty(),
                "{label}: Enter after refused hour step must submit nothing new"
            );
        }
    }
}

#[gpui::test]
fn keyboard_clear_focuses_first_segment_and_tabs_to_next_control(cx: &mut TestAppContext) {
    for (tag, expected_first_role) in [
        ("en", Role::SpinButton),
        ("vi", Role::SpinButton),
        ("ko", Role::RadioGroup),
    ] {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(hm(13, 15)),
                show_before: true,
                show_after: true,
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale(tag);

        let before = fixture.before.clone();
        let after = fixture.after.clone();
        fixture.focus_before();
        assert!(fixture.is_focused(&before), "{tag}: start on before");

        // Tab 1: land on the picker's first time segment.
        fixture.key("tab");
        let first_segment = fixture
            .focused()
            .unwrap_or_else(|| panic!("{tag}: Tab from before must focus first time segment"));
        assert!(!fixture.is_focused(&before), "{tag}");
        assert!(!fixture.is_focused(&after), "{tag}");
        let tree = fixture.drawn_a11y_tree();
        let (_, first_node) = focused_node(&tree)
            .unwrap_or_else(|| panic!("{tag}: first segment must be focused in a11y tree"));
        assert_eq!(first_node.role(), expected_first_role, "{tag}");

        // Tab 2: land on Clear.
        fixture.key("tab");
        let clear_focus = fixture
            .focused()
            .unwrap_or_else(|| panic!("{tag}: Tab from first segment must focus Clear"));
        assert_ne!(clear_focus, first_segment, "{tag}");
        assert!(!fixture.is_focused(&after), "{tag}");

        // Enter on Clear: owner gets None, Clear unmounts, focus lands on first time segment.
        fixture.clear_changes();
        fixture.key("enter");
        assert_eq!(
            fixture.changes(),
            vec![None],
            "{tag}: keyboard Enter on Clear must emit None to owner"
        );
        assert_eq!(fixture.value(), None, "{tag}");
        let clear_sel = fixture.selector("clear");
        assert!(
            fixture.try_bounds(&clear_sel).is_none(),
            "{tag}: Clear button must unmount once value is None"
        );
        assert_eq!(
            fixture.focused(),
            Some(first_segment.clone()),
            "{tag}: keyboard Clear must transfer focus to the first time segment"
        );
        let after_clear_tree = fixture.drawn_a11y_tree();
        let (_, cleared_focus_node) = focused_node(&after_clear_tree)
            .unwrap_or_else(|| panic!("{tag}: first segment must be focused after Clear"));
        assert_eq!(cleared_focus_node.role(), expected_first_role, "{tag}");

        // One Tab from the first time segment now reaches the control after the picker.
        fixture.key("tab");
        assert!(
            fixture.is_focused(&after),
            "{tag}: one Tab after keyboard Clear must reach the next control"
        );
    }
}

#[test]
fn single_digit_partial_entry_displays_and_commits_valid_hour_and_minute() {
    // 1. 24-hour clock (vi): typing one digit shows that digit and Enter commits it.
    {
        let (mut fixture, recorder) = Fixture::open_with_recording(
            size(px(800.), px(640.)),
            TimePickerConfig {
                value: Some(hm(14, 30)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("vi");

        fixture.click("segment/hour");
        recorder.clear_visual(&mut fixture.visual);
        fixture.type_text("7");
        assert!(
            fixture.changes().is_empty(),
            "vi: typing a single hour digit must remain in draft until Enter"
        );
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(spin_buttons(&tree)[0].1.value(), Some("7"));
        assert_eq!(spin_buttons(&tree)[0].1.numeric_value(), Some(7.));
        let shaped = recorder.snapshot();
        assert!(
            shaped.iter().any(|line| line == "7"),
            "vi: typing single hour digit must render \"7\": {shaped:?}"
        );
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(hm(7, 30))]);

        fixture.clear_changes();
        fixture.click("segment/minute");
        recorder.clear_visual(&mut fixture.visual);
        fixture.type_text("5");
        assert!(fixture.changes().is_empty());
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(spin_buttons(&tree)[1].1.value(), Some("5"));
        assert_eq!(spin_buttons(&tree)[1].1.numeric_value(), Some(5.));
        let shaped = recorder.snapshot();
        assert!(
            shaped.iter().any(|line| line == "5"),
            "vi: typing single minute digit must render \"5\": {shaped:?}"
        );
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(hm(7, 5))]);
    }

    // 2. 12-hour clock (en): single-digit hour and minute preserve AM/PM and commit on Enter.
    {
        let (mut fixture, recorder) = Fixture::open_with_recording(
            size(px(800.), px(640.)),
            TimePickerConfig {
                value: Some(hm(14, 30)), // 2:30 PM
                ..TimePickerConfig::default()
            },
        );

        fixture.click("segment/hour");
        recorder.clear_visual(&mut fixture.visual);
        fixture.type_text("9");
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(spin_buttons(&tree)[0].1.value(), Some("9"));
        assert_eq!(spin_buttons(&tree)[0].1.numeric_value(), Some(9.));
        let shaped = recorder.snapshot();
        assert!(
            shaped.iter().any(|line| line == "9"),
            "en: typing single hour digit must render \"9\": {shaped:?}"
        );
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(hm(21, 30))]);

        fixture.clear_changes();
        fixture.click("segment/minute");
        recorder.clear_visual(&mut fixture.visual);
        fixture.type_text("4");
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(spin_buttons(&tree)[1].1.value(), Some("4"));
        assert_eq!(spin_buttons(&tree)[1].1.numeric_value(), Some(4.));
        let shaped = recorder.snapshot();
        assert!(
            shaped.iter().any(|line| line == "4"),
            "en: typing single minute digit must render \"4\": {shaped:?}"
        );
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(hm(21, 4))]);
    }

    // 3. Starting from None (vi): single-digit hour and single-digit minute commit cleanly.
    {
        let (mut fixture, _) = Fixture::open_with_recording(
            size(px(800.), px(640.)),
            TimePickerConfig {
                value: None,
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("vi");

        fixture.click("segment/hour");
        fixture.type_text("8");
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(spin_buttons(&tree)[0].1.value(), Some("8"));
        fixture.key("right");
        fixture.type_text("5");
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(spin_buttons(&tree)[1].1.value(), Some("5"));
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(hm(8, 5))]);
    }
}

#[gpui::test]
fn tab_out_of_time_segments_commits_valid_draft_once(cx: &mut TestAppContext) {
    // 1. Populated 12-hour picker (en): Tab out of a segment commits once.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(hm(9, 15)),
                ..TimePickerConfig::default()
            },
        );

        fixture.click("segment/minute");
        let minute_focus = fixture.focused().expect("minute segment focus");
        fixture.type_text("45");
        assert!(
            fixture.changes().is_empty(),
            "typing alone must stay in draft until leaving the segments"
        );

        fixture.key("tab");
        assert_ne!(
            fixture.focused(),
            Some(minute_focus),
            "Tab must move focus out of the time segments"
        );
        assert_eq!(
            fixture.changes(),
            vec![Some(hm(9, 45))],
            "Tab out of time segments must commit a valid draft once"
        );
        assert_eq!(fixture.value(), Some(hm(9, 45)));
    }

    // 2. Empty 24-hour picker (vi): Tab goes straight to the next control and commits once.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: None,
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale("vi");
        let after = fixture.after.clone();

        fixture.click("segment/hour");
        fixture.type_text("14");
        fixture.key("right");
        fixture.type_text("20");
        assert!(fixture.changes().is_empty());

        fixture.key("tab");
        assert!(
            fixture.is_focused(&after),
            "Tab from an empty time picker must land on the next control"
        );
        assert_eq!(
            fixture.changes(),
            vec![Some(hm(14, 20))],
            "Tab to the next control must commit a valid draft once"
        );
        assert_eq!(fixture.value(), Some(hm(14, 20)));
    }
}

#[gpui::test]
fn refused_time_step_then_blur_commits_nothing(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        TimePickerConfig {
            value: Some(hm(23, 59)),
            ..TimePickerConfig::default()
        },
    );
    fixture.set_locale("vi");
    let outside = fixture.outside.clone();
    let err_sel = fixture.selector("error");

    fixture.click("segment/minute");
    fixture.key("up");
    assert!(
        fixture.changes().is_empty(),
        "step past minute 59 must be refused without on_change"
    );
    assert!(fixture.try_bounds(&err_sel).is_some());

    fixture.click_raw("outside");
    assert!(
        fixture.changes().is_empty(),
        "leaving after a refused step past a segment's end must commit nothing"
    );
    assert_eq!(fixture.value(), Some(hm(23, 59)));
    assert!(
        fixture.is_focused(&outside),
        "leaving after a refused step must keep focus on the outside control"
    );
}

#[gpui::test]
fn english_period_changed_by_key_commits_on_blur(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        TimePickerConfig {
            value: Some(hm(9, 15)), // 9:15 AM
            ..TimePickerConfig::default()
        },
    );

    // AM -> PM by key stays a draft until leaving via click outside.
    fixture.click("segment/hour");
    fixture.key("right");
    fixture.key("right");
    fixture.key("down");
    assert!(
        fixture.changes().is_empty(),
        "changing AM/PM with keys must remain a draft until leaving or Enter"
    );

    fixture.click_raw("outside");
    assert_eq!(
        fixture.changes(),
        vec![Some(hm(21, 15))],
        "leaving after changing AM/PM with keys must commit the new time"
    );
    assert_eq!(fixture.value(), Some(hm(21, 15)));

    // PM -> AM by key commits when tabbing out.
    fixture.clear_changes();
    fixture.click("segment/hour");
    fixture.key("right");
    fixture.key("right");
    fixture.key("up");
    assert!(fixture.changes().is_empty());

    fixture.key("tab");
    assert_eq!(
        fixture.changes(),
        vec![Some(hm(9, 15))],
        "tabbing out after changing AM/PM with keys must commit the new time"
    );
    assert_eq!(fixture.value(), Some(hm(9, 15)));
}

#[gpui::test]
fn invalid_time_draft_on_blur_keeps_focus_outside_and_shows_reason(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        TimePickerConfig {
            value: Some(hm(10, 0)),
            constraints: TimeConstraints::new().min(hm(9, 0)).max(hm(17, 30)),
            ..TimePickerConfig::default()
        },
    );
    fixture.set_locale("vi");
    let (hour_label, bounds_msg) = fixture.visual.read(|cx| {
        (
            yard_i18n::t(cx, "yard_ui.time_picker_hour"),
            yard_i18n::t(cx, "yard_ui.time_picker_bounds"),
        )
    });
    let outside = fixture.outside.clone();
    let err_sel = fixture.selector("error");

    fixture.click("segment/hour");
    fixture.type_text("18");
    fixture.click_raw("outside");

    assert!(
        fixture.changes().is_empty(),
        "out-of-bounds time draft on blur must be refused without on_change"
    );
    assert_eq!(fixture.value(), Some(hm(10, 0)));
    assert!(
        fixture.is_focused(&outside),
        "refusing an invalid time draft on blur must keep focus on the outside control"
    );
    assert!(
        fixture.try_bounds(&err_sel).is_some(),
        "refusing an invalid time draft on blur must show the inline error"
    );
    let tree = fixture.drawn_a11y_tree();
    let (_, hour_node) = spin_buttons(&tree)
        .into_iter()
        .find(|(_, node)| node.label() == Some(hour_label.as_str()))
        .expect("hour spin button");
    assert_eq!(hour_node.invalid(), Some(Invalid::True));
    assert!(
        hour_node
            .description()
            .is_some_and(|desc| desc.contains(bounds_msg.as_str())),
        "hour segment description must carry the bounds reason, got {:?}",
        hour_node.description()
    );
}

#[gpui::test]
fn moving_between_time_segments_commits_nothing(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        TimePickerConfig {
            value: Some(hm(10, 15)),
            ..TimePickerConfig::default()
        },
    );
    fixture.set_locale("vi");

    fixture.click("segment/hour");
    fixture.type_text("11");
    fixture.key("right");
    assert!(
        fixture.changes().is_empty(),
        "Right to another time segment must commit nothing"
    );
    fixture.key("left");
    assert!(
        fixture.changes().is_empty(),
        "Left to another time segment must commit nothing"
    );
    fixture.click("segment/minute");
    assert!(
        fixture.changes().is_empty(),
        "clicking another time segment must commit nothing"
    );
    assert_eq!(fixture.value(), Some(hm(10, 15)));
    let tree = fixture.drawn_a11y_tree();
    assert_eq!(spin_buttons(&tree)[0].1.numeric_value(), Some(11.));

    fixture.key("escape");
    assert!(fixture.changes().is_empty());
    let tree = fixture.drawn_a11y_tree();
    assert_eq!(spin_buttons(&tree)[0].1.numeric_value(), Some(10.));
}

#[gpui::test]
fn clear_with_open_time_draft_emits_single_none(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        TimePickerConfig {
            value: Some(hm(9, 15)),
            ..TimePickerConfig::default()
        },
    );

    fixture.click("segment/minute");
    fixture.type_text("45");
    assert!(fixture.changes().is_empty());

    fixture.click("clear");
    assert_eq!(
        fixture.changes(),
        vec![None],
        "clicking Clear with an open time draft must emit exactly one change to None"
    );
    assert_eq!(fixture.value(), None);
}
