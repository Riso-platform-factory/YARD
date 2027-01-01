//! Behavioral and controlled-ownership tests for `DatePicker` and its calendar
//! (`docs/src/development/date-pickers.md`, part A).

#[allow(dead_code)]
#[path = "support/date_picker.rs"]
mod support;

use gpui::{
    TestAppContext,
    accesskit::{Action, Invalid, Role},
};
use support::{
    Fixture, PickerConfig, active_day_label, day_cell_for, focused_node, nodes_with_role,
    spin_buttons, status_nodes, ymd,
};
use yard_i18n::format_full_date_for;
use yard_ui::DateConstraints;

#[gpui::test]
fn calendar_opens_on_value_else_today_else_first_allowed_day(cx: &mut TestAppContext) {
    // 1. Opens on the current value when present.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: Some(ymd(2024, 2, 29)),
                today: Some(ymd(2024, 2, 27)),
                constraints: DateConstraints::new()
                    .min(ymd(2024, 2, 23))
                    .max(ymd(2024, 3, 5)),
                ..PickerConfig::default()
            },
        );
        fixture.open_calendar();
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(
            active_day_label(&tree).as_deref(),
            Some(format_full_date_for("en", ymd(2024, 2, 29)).as_str()),
            "must open on value when set"
        );
    }

    // 2. Opens on today when value is None and today is within constraints.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: None,
                today: Some(ymd(2024, 2, 27)),
                constraints: DateConstraints::new()
                    .min(ymd(2024, 2, 23))
                    .max(ymd(2024, 3, 5)),
                ..PickerConfig::default()
            },
        );
        fixture.open_calendar();
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(
            active_day_label(&tree).as_deref(),
            Some(format_full_date_for("en", ymd(2024, 2, 27)).as_str()),
            "must open on today when value is None and today is allowed"
        );
    }

    // 3. Opens on the first allowed day when value is None and today is omitted or disallowed.
    for today in [None, Some(ymd(2024, 1, 10)), Some(ymd(2024, 3, 2))] {
        let mut app = cx.new_app();
        // min is Sat 2024-03-02 with no_weekends(true) and Mon 2024-03-04 explicitly disabled:
        // first allowed day is Tue 2024-03-05.
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: None,
                today,
                constraints: DateConstraints::new()
                    .min(ymd(2024, 3, 2))
                    .max(ymd(2024, 3, 10))
                    .disabled_dates([ymd(2024, 3, 4)])
                    .no_weekends(true),
                ..PickerConfig::default()
            },
        );
        fixture.open_calendar();
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(
            active_day_label(&tree).as_deref(),
            Some(format_full_date_for("en", ymd(2024, 3, 5)).as_str()),
            "today={today:?}: must open on first allowed day 2024-03-05"
        );
    }
}

#[gpui::test]
fn calendar_keyboard_navigation_covers_arrows_disabled_days_home_end_and_page_clamping(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            value: Some(ymd(2024, 1, 31)), // Wednesday
            constraints: DateConstraints::new().disabled_dates([ymd(2024, 2, 1)]),
            ..PickerConfig::default()
        },
    );
    fixture.open_calendar();

    let assert_active = |fixture: &mut Fixture, expected: chrono::NaiveDate, step: &str| {
        let tree = fixture.drawn_a11y_tree();
        assert_eq!(
            active_day_label(&tree).as_deref(),
            Some(format_full_date_for("en", expected).as_str()),
            "{step}: expected active day {expected}"
        );
    };

    assert_active(&mut fixture, ymd(2024, 1, 31), "initial");

    // Right moves +1 day across month boundary onto a disabled day.
    fixture.key("right");
    assert_active(&mut fixture, ymd(2024, 2, 1), "right onto disabled day");

    // Left moves -1 day back to Jan 31.
    fixture.key("left");
    assert_active(&mut fixture, ymd(2024, 1, 31), "left back to Jan 31");

    // Down moves +7 days (Feb 7); Up moves -7 days (Jan 31).
    fixture.key("down");
    assert_active(&mut fixture, ymd(2024, 2, 7), "down +1 week");
    fixture.key("up");
    assert_active(&mut fixture, ymd(2024, 1, 31), "up -1 week");

    // Home / End move to first (Sunday) and last (Saturday) day of the week in en.
    fixture.key("home");
    assert_active(&mut fixture, ymd(2024, 1, 28), "home to Sunday");
    fixture.key("end");
    assert_active(&mut fixture, ymd(2024, 2, 3), "end to Saturday");

    // Return to Jan 31 and verify PageDown / PageUp keep the day number within the month.
    fixture.key("left");
    fixture.key("left");
    fixture.key("left");
    assert_active(&mut fixture, ymd(2024, 1, 31), "back on Jan 31");

    fixture.key("pagedown");
    assert_active(
        &mut fixture,
        ymd(2024, 2, 29),
        "pagedown Jan 31 -> leap Feb 29",
    );

    // Shift+PageDown / Shift+PageUp move by year, clamping leap day Feb 29 -> Feb 28.
    fixture.key("shift-pagedown");
    assert_active(
        &mut fixture,
        ymd(2025, 2, 28),
        "shift-pagedown 2024-02-29 -> 2025-02-28",
    );
    fixture.key("shift-pageup");
    assert_active(
        &mut fixture,
        ymd(2024, 2, 28),
        "shift-pageup 2025-02-28 -> 2024-02-28",
    );

    // PageUp from Mar 31 clamps to Feb 29 (2024) and Feb 28 (2025).
    fixture.key("right");
    assert_active(&mut fixture, ymd(2024, 2, 29), "on 2024-02-29");
    fixture.key("shift-pageup");
    assert_active(
        &mut fixture,
        ymd(2023, 2, 28),
        "shift-pageup 2024-02-29 -> 2023-02-28",
    );
    fixture.key("pagedown");
    assert_active(&mut fixture, ymd(2023, 3, 28), "pagedown to Mar 28");
    fixture.key("right");
    fixture.key("right");
    fixture.key("right");
    assert_active(&mut fixture, ymd(2023, 3, 31), "on 2023-03-31");
    fixture.key("pageup");
    assert_active(
        &mut fixture,
        ymd(2023, 2, 28),
        "pageup Mar 31 -> non-leap Feb 28",
    );
    assert!(
        fixture.changes().is_empty(),
        "navigation alone must never commit"
    );
}

#[gpui::test]
fn prev_and_next_month_buttons_navigate_and_stop_at_bounds(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            value: Some(ymd(2024, 2, 27)),
            constraints: DateConstraints::new()
                .min(ymd(2024, 2, 23))
                .max(ymd(2024, 3, 5)),
            ..PickerConfig::default()
        },
    );
    fixture.open_calendar();

    let button_disabled = |fixture: &mut Fixture, name_fragment: &str| {
        let tree = fixture.drawn_a11y_tree();
        nodes_with_role(&tree, Role::Button)
            .into_iter()
            .find(|(_, node)| {
                node.label()
                    .is_some_and(|label| label.to_lowercase().contains(name_fragment))
            })
            .map(|(_, node)| node.is_disabled())
            .unwrap_or_else(|| panic!("missing calendar button matching {name_fragment:?}"))
    };

    // In February 2024 (min month): prev-month is disabled, next-month is enabled.
    assert!(
        button_disabled(&mut fixture, "previous"),
        "prev-month must be disabled at min month"
    );
    assert!(
        !button_disabled(&mut fixture, "next"),
        "next-month must be enabled before max month"
    );

    // Clicking disabled prev-month keeps February 2024 visible.
    fixture.click("calendar/prev-month");
    let feb_day = fixture.day_selector(ymd(2024, 2, 27));
    assert!(fixture.try_bounds(&feb_day).is_some());

    // Clicking enabled next-month moves to March 2024 (max month).
    fixture.click("calendar/next-month");
    let mar_day = fixture.day_selector(ymd(2024, 3, 5));
    assert!(
        fixture.try_bounds(&mar_day).is_some(),
        "next-month must advance to March 2024"
    );
    assert!(
        !button_disabled(&mut fixture, "previous"),
        "prev-month must be enabled in March 2024"
    );
    assert!(
        button_disabled(&mut fixture, "next"),
        "next-month must be disabled at max month"
    );

    // Clicking disabled next-month stops at March 2024.
    fixture.click("calendar/next-month");
    assert!(fixture.try_bounds(&mar_day).is_some());
}

#[gpui::test]
fn disabled_dates_and_weekends_explain_themselves_and_refuse_commit(cx: &mut TestAppContext) {
    let blackout = ymd(2024, 2, 28);
    let weekend = ymd(2024, 3, 2);
    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            value: Some(ymd(2024, 2, 27)),
            constraints: DateConstraints::new()
                .min(ymd(2024, 2, 23))
                .max(ymd(2024, 3, 5))
                .disabled_dates([blackout])
                .no_weekends(true),
            ..PickerConfig::default()
        },
    );
    fixture.open_calendar();

    // Move onto explicit blackout day via right arrow.
    fixture.key("right");
    let tree = fixture.drawn_a11y_tree();
    let (blackout_id, blackout_cell) = day_cell_for(&tree, "en", blackout).expect("blackout cell");
    assert_eq!(focused_node(&tree).map(|(id, _)| id), Some(blackout_id));
    assert!(blackout_cell.is_disabled());
    assert!(
        blackout_cell
            .description()
            .is_some_and(|desc| !desc.trim().is_empty()),
        "blackout date must explain why it is unavailable"
    );

    // Enter, Space, click, and accessible Click all refuse to commit.
    fixture.key("enter");
    fixture.key("space");
    fixture.click_day(blackout);
    fixture.dispatch_a11y(blackout_id, Action::Click, None);
    assert!(
        fixture.changes().is_empty(),
        "blackout date must never commit via keyboard, click, or a11y"
    );
    assert!(fixture.calendar_is_open());

    // Navigate onto weekend Saturday 2024-03-02 and verify the same refusal + reason.
    fixture.key("right"); // Feb 29
    fixture.key("right"); // Mar 1
    fixture.key("right"); // Mar 2 (Sat)
    let tree = fixture.drawn_a11y_tree();
    let (weekend_id, weekend_cell) = day_cell_for(&tree, "en", weekend).expect("weekend cell");
    assert_eq!(focused_node(&tree).map(|(id, _)| id), Some(weekend_id));
    assert!(weekend_cell.is_disabled());
    assert!(
        weekend_cell
            .description()
            .is_some_and(|desc| !desc.trim().is_empty()),
        "weekend date must explain why it is unavailable"
    );
    fixture.key("enter");
    fixture.key("space");
    fixture.click_day(weekend);
    fixture.dispatch_a11y(weekend_id, Action::Click, None);
    assert!(
        fixture.changes().is_empty(),
        "weekend date must never commit under no_weekends(true)"
    );
    assert!(fixture.calendar_is_open());
}

#[gpui::test]
fn choosing_enabled_day_commits_once_closes_and_returns_focus_and_clear_emits_none(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            value: Some(ymd(2024, 2, 27)),
            ..PickerConfig::default()
        },
    );

    // Commit via Enter on an enabled day.
    fixture.open_calendar();
    fixture.key("right"); // 2024-02-28
    fixture.key("enter");
    assert_eq!(fixture.changes(), vec![Some(ymd(2024, 2, 28))]);
    assert!(!fixture.calendar_is_open(), "commit must close calendar");
    let before = fixture.before.clone();
    let after = fixture.after.clone();
    assert!(
        !fixture.is_focused(&before) && !fixture.is_focused(&after),
        "focus must return to the picker field after commit"
    );

    // Commit via Space on an enabled day.
    fixture.clear_changes();
    fixture.open_calendar();
    fixture.key("right"); // 2024-02-29
    fixture.key("space");
    assert_eq!(fixture.changes(), vec![Some(ymd(2024, 2, 29))]);
    assert!(!fixture.calendar_is_open());

    // Commit via pointer click on an enabled day.
    fixture.clear_changes();
    fixture.open_calendar();
    fixture.click_day(ymd(2024, 2, 26));
    assert_eq!(fixture.changes(), vec![Some(ymd(2024, 2, 26))]);
    assert!(!fixture.calendar_is_open());

    // Clear sets no value (None).
    fixture.clear_changes();
    fixture.click("clear");
    assert_eq!(fixture.changes(), vec![None]);
    assert_eq!(fixture.value(), None);

    // When value is already None, Clear is absent or disabled and emits nothing.
    fixture.clear_changes();
    let clear_selector = fixture.selector("clear");
    if fixture.try_bounds(&clear_selector).is_some() {
        fixture.click("clear");
    }
    assert!(
        fixture.changes().is_empty(),
        "clearing when value is already None must not emit a redundant change"
    );
}

#[gpui::test]
fn escape_returns_focus_without_leaking_and_tab_leaves_non_modal_calendar(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            value: Some(ymd(2024, 2, 27)),
            ..PickerConfig::default()
        },
    );

    // Escape closes the calendar, returns focus to the field/opener, and does not propagate.
    fixture.open_calendar();
    fixture.key("right");
    fixture.key("escape");
    assert!(!fixture.calendar_is_open());
    assert!(fixture.changes().is_empty());
    assert_eq!(
        fixture.host_escapes(),
        0,
        "Escape inside open calendar must not leak to outer host"
    );
    let returned_focus = fixture.focused().expect("focus returned to picker");
    assert_ne!(returned_focus, fixture.before);
    assert_ne!(returned_focus, fixture.after);

    // Tab leaves the non-modal calendar and reaches the surrounding form control.
    fixture.open_calendar();
    let after = fixture.after.clone();
    let mut reached_after = false;
    for _ in 0..8 {
        fixture.key("tab");
        if fixture.is_focused(&after) {
            reached_after = true;
            break;
        }
    }
    assert!(
        reached_after,
        "Tab must leave the non-modal calendar and reach the following form control"
    );
    assert!(
        !fixture.calendar_is_open(),
        "leaving the non-modal calendar with Tab must dismiss it"
    );
    assert!(fixture.changes().is_empty());

    // Clicking outside dismisses the calendar without committing.
    fixture.open_calendar();
    fixture.click_raw("outside");
    assert!(!fixture.calendar_is_open());
    assert!(fixture.changes().is_empty());
}

#[gpui::test]
fn reversed_bounds_out_of_domain_value_and_empty_domain_report_invalid_and_never_mutate(
    cx: &mut TestAppContext,
) {
    // 1. Reversed bounds (min > max): shown invalid with a reason, value preserved, never emitted.
    {
        let mut app = cx.new_app();
        let initial = ymd(2024, 2, 27);
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: Some(initial),
                constraints: DateConstraints::new()
                    .min(ymd(2024, 3, 10))
                    .max(ymd(2024, 3, 1)),
                ..PickerConfig::default()
            },
        );
        let err_selector = fixture.selector("error");
        assert!(
            fixture.try_bounds(&err_selector).is_some(),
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
    }

    // 2. Value outside valid bounds: shown invalid with reason, never silently coerced, repair/clear works.
    {
        let mut app = cx.new_app();
        let outside = ymd(2024, 1, 15);
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: Some(outside),
                constraints: DateConstraints::new()
                    .min(ymd(2024, 2, 1))
                    .max(ymd(2024, 2, 29)),
                ..PickerConfig::default()
            },
        );
        let err_selector = fixture.selector("error");
        assert!(
            fixture.try_bounds(&err_selector).is_some(),
            "out-of-bounds value must show an invalid reason"
        );
        assert_eq!(fixture.value(), Some(outside));
        assert!(fixture.changes().is_empty());

        // Clear still works on an out-of-bounds value.
        fixture.click("clear");
        assert_eq!(fixture.changes(), vec![None]);
        assert_eq!(fixture.value(), None);
    }

    // 3. Domain with nothing to choose (weekend-only range with no_weekends(true)).
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: Some(ymd(2024, 3, 2)),
                constraints: DateConstraints::new()
                    .min(ymd(2024, 3, 2)) // Saturday
                    .max(ymd(2024, 3, 3)) // Sunday
                    .no_weekends(true),
                ..PickerConfig::default()
            },
        );
        fixture.open_calendar();
        let empty_selector = fixture.selector("calendar/empty");
        let err_selector = fixture.selector("error");
        assert!(
            fixture.try_bounds(&empty_selector).is_some()
                || fixture.try_bounds(&err_selector).is_some(),
            "domain with no selectable dates must explain that nothing can be chosen"
        );
        fixture.click_day(ymd(2024, 3, 2));
        fixture.click_day(ymd(2024, 3, 3));
        assert!(fixture.changes().is_empty());

        // Clear remains available to drop the invalid value.
        fixture.key("escape");
        fixture.click("clear");
        assert_eq!(fixture.changes(), vec![None]);
    }
}

#[gpui::test]
fn years_1_and_9999_clamp_cleanly_at_calendar_extremes(cx: &mut TestAppContext) {
    // Year 1 minimum boundary: 0001-01-01.
    {
        let mut app = cx.new_app();
        let min_date = ymd(1, 1, 1);
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: Some(min_date),
                ..PickerConfig::default()
            },
        );
        fixture.open_calendar();
        for key in ["left", "up", "pageup", "shift-pageup"] {
            fixture.key(key);
            let tree = fixture.drawn_a11y_tree();
            assert_eq!(
                active_day_label(&tree).as_deref(),
                Some(format_full_date_for("en", min_date).as_str()),
                "{key} at 0001-01-01 must clamp cleanly without underflow"
            );
        }
        fixture.click("calendar/prev-month");
        assert!(
            fixture
                .try_bounds(&fixture.day_selector(min_date))
                .is_some()
        );
        fixture.key("right");
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(ymd(1, 1, 2))]);
    }

    // Year 9999 maximum boundary: 9999-12-31.
    {
        let mut app = cx.new_app();
        let max_date = ymd(9999, 12, 31);
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: Some(max_date),
                ..PickerConfig::default()
            },
        );
        fixture.open_calendar();
        for key in ["right", "down", "pagedown", "shift-pagedown"] {
            fixture.key(key);
            let tree = fixture.drawn_a11y_tree();
            assert_eq!(
                active_day_label(&tree).as_deref(),
                Some(format_full_date_for("en", max_date).as_str()),
                "{key} at 9999-12-31 must clamp cleanly without overflow"
            );
        }
        fixture.click("calendar/next-month");
        assert!(
            fixture
                .try_bounds(&fixture.day_selector(max_date))
                .is_some()
        );
        fixture.key("left");
        fixture.key("enter");
        assert_eq!(fixture.changes(), vec![Some(ymd(9999, 12, 30))]);
    }
}

#[gpui::test]
fn segments_step_type_refuse_impossible_dates_cancel_on_escape_and_commit_on_blur(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            value: Some(ymd(2024, 2, 28)),
            constraints: DateConstraints::new()
                .min(ymd(2024, 2, 1))
                .max(ymd(2024, 3, 31)),
            ..PickerConfig::default()
        },
    );

    // Up/Down step the active segment; Enter commits.
    fixture.click("segment/day");
    fixture.key("up");
    fixture.key("enter");
    assert_eq!(fixture.changes(), vec![Some(ymd(2024, 2, 29))]);

    // Impossible date (Feb 30) is refused with an inline reason and never rolled over to Mar 1.
    fixture.clear_changes();
    fixture.click("segment/day");
    fixture.type_text("30");
    fixture.key("enter");
    assert!(
        fixture.changes().is_empty(),
        "impossible date Feb 30 must be refused, never rolled over"
    );
    let err_selector = fixture.selector("error");
    assert!(
        fixture.try_bounds(&err_selector).is_some(),
        "impossible date refusal must show an inline message"
    );

    // Escape cancels the invalid draft and restores the committed value; leaving afterwards commits nothing.
    fixture.key("escape");
    assert_eq!(fixture.value(), Some(ymd(2024, 2, 29)));
    assert!(fixture.changes().is_empty());
    fixture.click_raw("outside");
    assert!(
        fixture.changes().is_empty(),
        "leaving the field after Escape must commit nothing"
    );

    // Blur commits a valid uncommitted segment draft once like Enter.
    fixture.click("segment/day");
    fixture.type_text("15");
    assert!(
        fixture.changes().is_empty(),
        "typing alone must stay in draft until Enter or blur"
    );
    fixture.click_raw("outside");
    assert_eq!(
        fixture.changes(),
        vec![Some(ymd(2024, 2, 15))],
        "blurring a valid segment draft must commit it once"
    );
    assert_eq!(fixture.value(), Some(ymd(2024, 2, 15)));
    let tree = fixture.drawn_a11y_tree();
    let day_spin = spin_buttons(&tree)
        .into_iter()
        .find(|(_, node)| node.numeric_value() == Some(15.));
    assert!(
        day_spin.is_some(),
        "committed segment draft must show day 15"
    );
}

#[gpui::test]
fn tab_out_of_date_segments_commits_valid_draft_once(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            value: Some(ymd(2024, 2, 27)),
            constraints: DateConstraints::new()
                .min(ymd(2024, 2, 1))
                .max(ymd(2024, 3, 31)),
            ..PickerConfig::default()
        },
    );

    fixture.click("segment/day");
    let day_focus = fixture.focused().expect("day segment focus");
    fixture.type_text("15");
    assert!(
        fixture.changes().is_empty(),
        "typing alone must stay in draft until leaving the segments"
    );

    fixture.key("tab");
    assert_ne!(
        fixture.focused(),
        Some(day_focus),
        "Tab must move focus out of the segments"
    );
    assert_eq!(
        fixture.changes(),
        vec![Some(ymd(2024, 2, 15))],
        "Tab out of date segments must commit a valid draft once"
    );
    assert_eq!(fixture.value(), Some(ymd(2024, 2, 15)));

    let after = fixture.after.clone();
    for _ in 0..4 {
        if fixture.is_focused(&after) {
            break;
        }
        fixture.key("tab");
    }
    assert!(
        fixture.is_focused(&after),
        "subsequent Tabs must reach the next control after the picker"
    );
    assert_eq!(
        fixture.changes(),
        vec![Some(ymd(2024, 2, 15))],
        "continuing to Tab after leaving segments must not emit a duplicate change"
    );
}

#[gpui::test]
fn invalid_date_draft_on_blur_keeps_focus_outside_and_shows_reason(cx: &mut TestAppContext) {
    // 1. Impossible date (Feb 30) refused on blur keeps focus on the outside control.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: Some(ymd(2024, 2, 28)),
                constraints: DateConstraints::new()
                    .min(ymd(2024, 2, 1))
                    .max(ymd(2024, 3, 31)),
                ..PickerConfig::default()
            },
        );
        let (day_label, impossible_msg) = fixture.visual.read(|cx| {
            (
                yard_i18n::t(cx, "yard_ui.date_picker_day"),
                yard_i18n::t(cx, "yard_ui.date_picker_impossible"),
            )
        });
        let outside = fixture.outside.clone();
        let err_selector = fixture.selector("error");

        fixture.click("segment/day");
        fixture.type_text("30");
        fixture.click_raw("outside");

        assert!(
            fixture.changes().is_empty(),
            "impossible date Feb 30 on blur must be refused without on_change"
        );
        assert_eq!(fixture.value(), Some(ymd(2024, 2, 28)));
        assert!(
            fixture.is_focused(&outside),
            "refusing an invalid draft on blur must keep focus on the outside control"
        );
        assert!(
            fixture.try_bounds(&err_selector).is_some(),
            "refusing an invalid draft on blur must show the inline error"
        );
        let tree = fixture.drawn_a11y_tree();
        let (_, day_node) = spin_buttons(&tree)
            .into_iter()
            .find(|(_, node)| node.label() == Some(day_label.as_str()))
            .expect("day spin button");
        assert_eq!(day_node.invalid(), Some(Invalid::True));
        assert!(
            day_node
                .description()
                .is_some_and(|desc| desc.contains(impossible_msg.as_str())),
            "day segment description must carry the impossible-date reason, got {:?}",
            day_node.description()
        );
    }

    // 2. Out-of-bounds date refused on blur keeps focus on the outside control.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: Some(ymd(2024, 2, 20)),
                constraints: DateConstraints::new()
                    .min(ymd(2024, 2, 10))
                    .max(ymd(2024, 2, 28)),
                ..PickerConfig::default()
            },
        );
        let (day_label, bounds_msg) = fixture.visual.read(|cx| {
            (
                yard_i18n::t(cx, "yard_ui.date_picker_day"),
                yard_i18n::t(cx, "yard_ui.date_picker_bounds"),
            )
        });
        let outside = fixture.outside.clone();
        let err_selector = fixture.selector("error");

        fixture.click("segment/day");
        fixture.type_text("05");
        fixture.click_raw("outside");

        assert!(
            fixture.changes().is_empty(),
            "out-of-bounds date on blur must be refused without on_change"
        );
        assert_eq!(fixture.value(), Some(ymd(2024, 2, 20)));
        assert!(
            fixture.is_focused(&outside),
            "refusing an out-of-bounds draft on blur must keep focus on the outside control"
        );
        assert!(
            fixture.try_bounds(&err_selector).is_some(),
            "refusing an out-of-bounds draft on blur must show the inline error"
        );
        let tree = fixture.drawn_a11y_tree();
        let (_, day_node) = spin_buttons(&tree)
            .into_iter()
            .find(|(_, node)| node.label() == Some(day_label.as_str()))
            .expect("day spin button");
        assert_eq!(day_node.invalid(), Some(Invalid::True));
        assert!(
            day_node
                .description()
                .is_some_and(|desc| desc.contains(bounds_msg.as_str())),
            "day segment description must carry the bounds reason, got {:?}",
            day_node.description()
        );
    }
}

#[gpui::test]
fn moving_between_date_segments_commits_nothing(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            value: Some(ymd(2024, 2, 28)),
            ..PickerConfig::default()
        },
    );
    let day_label = fixture
        .visual
        .read(|cx| yard_i18n::t(cx, "yard_ui.date_picker_day"));

    fixture.click("segment/day");
    fixture.type_text("15");
    fixture.key("left");
    assert!(
        fixture.changes().is_empty(),
        "Left to another segment in the same field must commit nothing"
    );
    fixture.key("right");
    assert!(
        fixture.changes().is_empty(),
        "Right to another segment in the same field must commit nothing"
    );
    fixture.click("segment/year");
    assert!(
        fixture.changes().is_empty(),
        "clicking another segment in the same field must commit nothing"
    );
    assert_eq!(fixture.value(), Some(ymd(2024, 2, 28)));
    let tree = fixture.drawn_a11y_tree();
    let (_, day_node) = spin_buttons(&tree)
        .into_iter()
        .find(|(_, node)| node.label() == Some(day_label.as_str()))
        .expect("day spin button");
    assert_eq!(
        day_node.numeric_value(),
        Some(15.),
        "draft must remain uncommitted while moving between segments"
    );

    fixture.key("escape");
    assert!(fixture.changes().is_empty());
    let tree = fixture.drawn_a11y_tree();
    let (_, day_node) = spin_buttons(&tree)
        .into_iter()
        .find(|(_, node)| node.label() == Some(day_label.as_str()))
        .expect("day spin button");
    assert_eq!(day_node.numeric_value(), Some(28.));
}

#[gpui::test]
fn opening_calendar_discards_date_draft_and_escape_commits_nothing(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            value: Some(ymd(2024, 2, 28)),
            ..PickerConfig::default()
        },
    );
    let day_label = fixture
        .visual
        .read(|cx| yard_i18n::t(cx, "yard_ui.date_picker_day"));

    fixture.click("segment/day");
    fixture.type_text("15");
    assert!(fixture.changes().is_empty());

    fixture.open_calendar();
    assert!(
        fixture.changes().is_empty(),
        "opening the calendar must discard the draft and commit nothing"
    );
    assert_eq!(fixture.value(), Some(ymd(2024, 2, 28)));

    fixture.key("escape");
    assert!(!fixture.calendar_is_open());
    assert!(
        fixture.changes().is_empty(),
        "closing the calendar with Escape must commit nothing"
    );
    let tree = fixture.drawn_a11y_tree();
    let (_, day_node) = spin_buttons(&tree)
        .into_iter()
        .find(|(_, node)| node.label() == Some(day_label.as_str()))
        .expect("day spin button");
    assert_eq!(
        day_node.numeric_value(),
        Some(28.),
        "opening the calendar must discard the uncommitted day draft"
    );

    fixture.click_raw("outside");
    assert!(
        fixture.changes().is_empty(),
        "leaving the field after closing the calendar must commit nothing"
    );
}

#[gpui::test]
fn clear_with_open_date_draft_emits_single_none(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            value: Some(ymd(2024, 2, 28)),
            ..PickerConfig::default()
        },
    );

    fixture.click("segment/day");
    fixture.type_text("15");
    assert!(fixture.changes().is_empty());

    fixture.click("clear");
    assert_eq!(
        fixture.changes(),
        vec![None],
        "clicking Clear with an open draft must emit exactly one change to None"
    );
    assert_eq!(fixture.value(), None);
}

#[gpui::test]
fn controlled_value_only_changes_through_on_change_and_disabled_picker_refuses_all_input(
    cx: &mut TestAppContext,
) {
    // 1. Controlled: when the application ignores on_change, the displayed value never mutates.
    let owned = ymd(2024, 2, 27);
    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            value: Some(owned),
            apply_changes: false,
            ..PickerConfig::default()
        },
    );
    fixture.open_calendar();
    fixture.click_day(ymd(2024, 2, 29));
    assert_eq!(fixture.changes(), vec![Some(ymd(2024, 2, 29))]);
    assert_eq!(fixture.value(), Some(owned));

    // Reopening shows the app-owned value (Feb 27), not the ignored choice (Feb 29).
    fixture.open_calendar();
    let tree = fixture.drawn_a11y_tree();
    let (_, owned_cell) = day_cell_for(&tree, "en", owned).expect("owned day cell");
    let (_, ignored_cell) = day_cell_for(&tree, "en", ymd(2024, 2, 29)).expect("ignored day cell");
    assert_eq!(owned_cell.is_selected(), Some(true));
    assert_eq!(ignored_cell.is_selected(), Some(false));
    fixture.key("escape");

    // External update from the app updates the UI without emitting on_change.
    fixture.clear_changes();
    let external = ymd(2024, 3, 4);
    fixture.set_value(Some(external));
    assert!(fixture.changes().is_empty());
    fixture.open_calendar();
    let tree = fixture.drawn_a11y_tree();
    let (_, external_cell) = day_cell_for(&tree, "en", external).expect("external day cell");
    assert_eq!(external_cell.is_selected(), Some(true));
    fixture.key("escape");

    // 2. Disabled picker refuses opening, segment edits, clear, and a11y actions.
    fixture.clear_changes();
    fixture.set_disabled(true);
    fixture.click("trigger");
    assert!(
        !fixture.calendar_is_open(),
        "disabled picker must not open its calendar"
    );
    fixture.click("segment/day");
    fixture.key("up");
    fixture.type_text("12");
    fixture.key("enter");
    let clear_selector = fixture.selector("clear");
    if fixture.try_bounds(&clear_selector).is_some() {
        fixture.click("clear");
    }
    let tree = fixture.drawn_a11y_tree();
    for (id, node) in spin_buttons(&tree) {
        assert!(
            node.is_disabled(),
            "disabled picker segments must be disabled"
        );
        fixture.dispatch_a11y(id, Action::Increment, None);
    }
    assert!(
        fixture.changes().is_empty(),
        "disabled picker must never emit on_change"
    );
}

#[gpui::test]
fn single_tab_and_shift_tab_from_open_calendar_leave_to_adjacent_control_at_form_ends(
    cx: &mut TestAppContext,
) {
    #[derive(Clone, Copy)]
    enum Expected {
        Before,
        After,
    }

    let cases = [
        // Picker first in form: Tab -> after, Shift-Tab wraps -> after.
        (
            "first-empty",
            false,
            true,
            None,
            Expected::After,
            Expected::After,
        ),
        (
            "first-populated",
            false,
            true,
            Some(ymd(2024, 2, 27)),
            Expected::After,
            Expected::After,
        ),
        // Picker last in form: Tab wraps -> before, Shift-Tab -> before.
        (
            "last-empty",
            true,
            false,
            None,
            Expected::Before,
            Expected::Before,
        ),
        (
            "last-populated",
            true,
            false,
            Some(ymd(2024, 2, 27)),
            Expected::Before,
            Expected::Before,
        ),
        // Picker in middle: Tab -> after, Shift-Tab -> before.
        (
            "middle-empty",
            true,
            true,
            None,
            Expected::After,
            Expected::Before,
        ),
        (
            "middle-populated",
            true,
            true,
            Some(ymd(2024, 2, 27)),
            Expected::After,
            Expected::Before,
        ),
    ];

    for (name, show_before, show_after, value, tab_target, shift_tab_target) in cases {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value,
                today: Some(ymd(2024, 2, 27)),
                show_before,
                show_after,
                ..PickerConfig::default()
            },
        );
        let target_handle = |expected: Expected, fixture: &Fixture| match expected {
            Expected::Before => fixture.before.clone(),
            Expected::After => fixture.after.clone(),
        };

        for (key, expected) in [("tab", tab_target), ("shift-tab", shift_tab_target)] {
            fixture.open_calendar();
            let day_focus = fixture.focused().expect("open calendar focuses active day");
            let open_tree = fixture.drawn_a11y_tree();
            assert_eq!(
                focused_node(&open_tree).map(|(_, node)| node.role()),
                Some(Role::GridCell),
                "{name}/{key}: active day must be focused before leaving calendar"
            );

            // Exactly one keystroke must dismiss the calendar and focus the adjacent control.
            fixture.key(key);
            assert!(
                !fixture.calendar_is_open(),
                "{name}/{key}: single {key} must dismiss the open calendar"
            );
            assert_ne!(
                fixture.focused(),
                Some(day_focus),
                "{name}/{key}: focus must never remain on a day of the closed calendar"
            );
            let expected_handle = target_handle(expected, &fixture);
            assert!(
                fixture.is_focused(&expected_handle),
                "{name}/{key}: single {key} must land directly on the expected form control"
            );
            assert!(
                fixture.changes().is_empty(),
                "{name}/{key}: leaving calendar with {key} must not emit on_change"
            );
        }
    }
}

#[gpui::test]
fn constraint_changes_recompute_refusal_feedback_for_open_calendar_and_segment_without_on_change(
    cx: &mut TestAppContext,
) {
    // 1. Open calendar: refuse blacked-out day, relax constraints, then tighten constraints.
    {
        let mut app = cx.new_app();
        let day = ymd(2024, 2, 27);
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: Some(day),
                constraints: DateConstraints::new().disabled_dates([day]),
                ..PickerConfig::default()
            },
        );
        let (blackout_msg, bounds_msg) = fixture.visual.read(|cx| {
            (
                yard_i18n::t(cx, "yard_ui.date_picker_blackout"),
                yard_i18n::t(cx, "yard_ui.date_picker_bounds"),
            )
        });

        fixture.open_calendar();
        fixture.key("enter");
        assert!(fixture.calendar_is_open());
        assert!(fixture.changes().is_empty());

        let refused_tree = fixture.drawn_a11y_tree();
        let (_, refused_cell) = day_cell_for(&refused_tree, "en", day).expect("blackout day");
        assert!(refused_cell.is_disabled());
        assert_eq!(refused_cell.description(), Some(blackout_msg.as_str()));
        let refused_status = status_nodes(&refused_tree)
            .into_iter()
            .next()
            .and_then(|(_, node)| node.label().map(str::to_owned))
            .expect("calendar status after refusal");
        assert!(
            refused_status.contains(blackout_msg.as_str()),
            "status must report blackout refusal, got {refused_status:?}"
        );

        // Relax constraints while the calendar stays open: cell enables and refusal clears.
        fixture.set_constraints(DateConstraints::new());
        assert!(
            fixture.calendar_is_open(),
            "relaxing constraints must keep the calendar open"
        );
        assert!(
            fixture.changes().is_empty(),
            "relaxing constraints must never fire on_change"
        );
        let relaxed_tree = fixture.drawn_a11y_tree();
        let (_, relaxed_cell) = day_cell_for(&relaxed_tree, "en", day).expect("relaxed day");
        assert!(
            !relaxed_cell.is_disabled(),
            "removing blackout must enable the day cell"
        );
        let relaxed_status = status_nodes(&relaxed_tree)
            .into_iter()
            .next()
            .and_then(|(_, node)| node.label().map(str::to_owned))
            .expect("calendar status after relax");
        assert!(
            !relaxed_status.contains(blackout_msg.as_str()),
            "relaxing constraints must clear stale blackout status, got {relaxed_status:?}"
        );

        // Tighten constraints while the calendar stays open: status updates to the new reason.
        fixture.set_constraints(DateConstraints::new().min(ymd(2024, 3, 1)));
        assert!(
            fixture.calendar_is_open(),
            "tightening constraints must keep the calendar open"
        );
        assert!(
            fixture.changes().is_empty(),
            "tightening constraints must never fire on_change"
        );
        let tightened_tree = fixture.drawn_a11y_tree();
        let (_, tightened_cell) = day_cell_for(&tightened_tree, "en", day).expect("bounded day");
        assert!(tightened_cell.is_disabled());
        assert_eq!(tightened_cell.description(), Some(bounds_msg.as_str()));
        let tightened_status = status_nodes(&tightened_tree)
            .into_iter()
            .next()
            .and_then(|(_, node)| node.label().map(str::to_owned))
            .expect("calendar status after tighten");
        assert!(
            tightened_status.contains(bounds_msg.as_str())
                && !tightened_status.contains(blackout_msg.as_str()),
            "tightening constraints must update status to bounds reason, got {tightened_status:?}"
        );

        // Refuse a different blacked-out day, then tighten directly to bounds without relaxing first.
        let other = ymd(2024, 2, 28);
        fixture.set_constraints(DateConstraints::new().disabled_dates([other]));
        fixture.click_day(other);
        let direct_refused = fixture.drawn_a11y_tree();
        let direct_status = status_nodes(&direct_refused)
            .into_iter()
            .next()
            .and_then(|(_, node)| node.label().map(str::to_owned))
            .expect("status after clicking blacked-out day");
        assert!(
            direct_status.contains(blackout_msg.as_str()),
            "clicking blacked-out day must report blackout reason, got {direct_status:?}"
        );
        fixture.set_constraints(DateConstraints::new().min(ymd(2024, 3, 1)));
        let switched = fixture.drawn_a11y_tree();
        let switched_status = status_nodes(&switched)
            .into_iter()
            .next()
            .and_then(|(_, node)| node.label().map(str::to_owned))
            .expect("status after replacing blackout with min bound");
        assert!(
            switched_status.contains(bounds_msg.as_str())
                && !switched_status.contains(blackout_msg.as_str()),
            "tightening directly from blackout to bounds must replace refusal text, got {switched_status:?}"
        );
        assert!(
            fixture.changes().is_empty(),
            "calendar constraint changes must never emit on_change"
        );
    }

    // 2. Refused segment: refuse blacked-out draft, tighten to bounds, relax, then tighten again.
    {
        let mut app = cx.new_app();
        let initial = ymd(2024, 2, 26);
        let blocked = ymd(2024, 2, 27);
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: Some(initial),
                constraints: DateConstraints::new().disabled_dates([blocked]),
                ..PickerConfig::default()
            },
        );
        let (blackout_msg, bounds_msg) = fixture.visual.read(|cx| {
            (
                yard_i18n::t(cx, "yard_ui.date_picker_blackout"),
                yard_i18n::t(cx, "yard_ui.date_picker_bounds"),
            )
        });

        fixture.click("segment/day");
        fixture.type_text("27");
        fixture.key("enter");
        assert!(fixture.changes().is_empty());
        assert_eq!(fixture.value(), Some(initial));

        let err_selector = fixture.selector("error");
        assert!(
            fixture.try_bounds(&err_selector).is_some(),
            "refused blacked-out segment must show inline error"
        );
        let refused_tree = fixture.drawn_a11y_tree();
        let (_, focused_day) = focused_node(&refused_tree).expect("focused day segment");
        assert_eq!(focused_day.role(), Role::SpinButton);
        assert!(
            focused_day
                .description()
                .is_some_and(|desc| desc.contains(blackout_msg.as_str())),
            "refused segment description must carry blackout reason, got {:?}",
            focused_day.description()
        );

        // Tighten directly from blackout to max(2024-02-26): committed value 26 is valid,
        // while the refused draft 27 is now out of bounds rather than blacked out.
        fixture.set_constraints(DateConstraints::new().max(initial));
        assert!(
            fixture.changes().is_empty(),
            "tightening constraints on a refused segment must not emit on_change"
        );
        let tightened_draft = fixture.drawn_a11y_tree();
        let (_, tightened_day) = focused_node(&tightened_draft).expect("day keeps focus");
        assert!(
            tightened_day
                .description()
                .is_some_and(|desc| desc.contains(bounds_msg.as_str())
                    && !desc.contains(blackout_msg.as_str())),
            "recomputed segment refusal must switch from blackout to bounds, got {:?}",
            tightened_day.description()
        );

        // Relax constraints so 27 is allowed: refusal clears without emitting on_change.
        fixture.set_constraints(DateConstraints::new());
        assert!(
            fixture.changes().is_empty(),
            "relaxing constraints on a refused segment must not emit on_change"
        );
        assert!(
            fixture.try_bounds(&err_selector).is_none(),
            "relaxing constraints must clear the inline segment error"
        );
        let relaxed_tree = fixture.drawn_a11y_tree();
        let (_, relaxed_day) = focused_node(&relaxed_tree).expect("day remains focused");
        assert_eq!(relaxed_day.invalid(), None);
        assert!(
            relaxed_day
                .description()
                .is_none_or(|desc| !desc.contains(blackout_msg.as_str())
                    && !desc.contains(bounds_msg.as_str())),
            "relaxing constraints must clear refusal from segment description, got {:?}",
            relaxed_day.description()
        );

        // Tighten constraints so the controlled value itself is out of bounds: error updates, no on_change.
        fixture.set_constraints(DateConstraints::new().min(ymd(2024, 3, 1)));
        assert!(
            fixture.changes().is_empty(),
            "tightening constraints after relax must not emit on_change"
        );
        assert!(
            fixture.try_bounds(&err_selector).is_some(),
            "tightening constraints below min must show inline bounds error"
        );
        let re_tightened = fixture.drawn_a11y_tree();
        let (_, re_tightened_day) = focused_node(&re_tightened).expect("focused day segment");
        assert_eq!(re_tightened_day.invalid(), Some(Invalid::True));
        assert!(
            re_tightened_day
                .description()
                .is_some_and(|desc| desc.contains(bounds_msg.as_str())),
            "tightening constraints must expose bounds reason on segment, got {:?}",
            re_tightened_day.description()
        );
        assert_eq!(fixture.value(), Some(initial));
    }
}
