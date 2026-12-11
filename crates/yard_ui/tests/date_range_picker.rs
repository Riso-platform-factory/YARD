#![cfg(feature = "dev")]

//! Behavioral and controlled-ownership tests for `DateRangePicker` and `DateRange`
//! (`docs/src/development/date-pickers.md`, part C).

#[allow(dead_code)]
#[path = "support/date_range_picker.rs"]
mod support;

use gpui::{
    Hsla, Quad, TestAppContext,
    accesskit::{Action, HasPopup, Invalid, Role},
};
use support::{
    Fixture, RangePickerConfig, active_day_matches, apply_button, button_by_label_fragment,
    date_role_marker, day_cell_for, focused_node, mentions_date, nodes_with_role, range,
    status_nodes, ymd,
};
use yard_ui::{DateConstraints, DateRange};

#[derive(Clone, Debug, PartialEq)]
struct CellStyle {
    fills: Vec<Hsla>,
    borders: Vec<(Hsla, u32)>,
}

fn cell_style(quads: &[Quad]) -> CellStyle {
    let fills = quads
        .iter()
        .filter_map(|quad| {
            let color = quad.background.as_solid()?;
            (color.a > 0.0).then_some(color)
        })
        .collect();
    let borders = quads
        .iter()
        .filter_map(|quad| {
            let width = quad
                .border_widths
                .top
                .as_f32()
                .max(quad.border_widths.right.as_f32())
                .max(quad.border_widths.bottom.as_f32())
                .max(quad.border_widths.left.as_f32());
            (width > 0.0 && quad.border_color.a > 0.0)
                .then_some((quad.border_color, (width * 100.).round() as u32))
        })
        .collect();
    CellStyle { fills, borders }
}

fn apply_is_enabled(fixture: &mut Fixture) -> bool {
    let tree = fixture.a11y_snapshot();
    let (_, node) = apply_button(&tree).expect("open range calendar must expose Apply button");
    !node.is_disabled()
}

fn calendar_status_text(fixture: &mut Fixture) -> String {
    let tree = fixture.a11y_snapshot();
    status_nodes(&tree)
        .into_iter()
        .next()
        .and_then(|(_, node)| node.label().map(str::to_owned))
        .expect("open range calendar must expose a polite status")
}

#[gpui::test]
fn range_calendar_opens_on_current_value_start_else_today_else_first_allowed_day(
    cx: &mut TestAppContext,
) {
    // 1. Opens on the current range's start date when value is present.
    {
        let mut app = cx.new_app();
        let current = range(ymd(2024, 2, 26), ymd(2024, 2, 29));
        let mut fixture = Fixture::open(
            &mut app,
            RangePickerConfig {
                value: Some(current),
                today: Some(ymd(2024, 2, 24)),
                constraints: DateConstraints::new()
                    .min(ymd(2024, 2, 23))
                    .max(ymd(2024, 3, 5)),
                ..RangePickerConfig::default()
            },
        );
        fixture.open_calendar();
        let tree = fixture.a11y_snapshot();
        assert!(
            active_day_matches(&tree, "en", current.start()),
            "must open on current value's start date 2024-02-26"
        );
    }

    // 2. Opens on today when value is None and today is allowed.
    {
        let mut app = cx.new_app();
        let today = ymd(2024, 2, 27);
        let mut fixture = Fixture::open(
            &mut app,
            RangePickerConfig {
                value: None,
                today: Some(today),
                constraints: DateConstraints::new()
                    .min(ymd(2024, 2, 23))
                    .max(ymd(2024, 3, 5)),
                ..RangePickerConfig::default()
            },
        );
        fixture.open_calendar();
        let tree = fixture.a11y_snapshot();
        assert!(
            active_day_matches(&tree, "en", today),
            "must open on today when value is None and today is allowed"
        );
    }

    // 3. Opens on the first allowed day when value is None and today is omitted or disallowed.
    for today in [None, Some(ymd(2024, 1, 10)), Some(ymd(2024, 3, 2))] {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            RangePickerConfig {
                value: None,
                today,
                constraints: DateConstraints::new()
                    .min(ymd(2024, 3, 2))
                    .max(ymd(2024, 3, 10))
                    .disabled_dates([ymd(2024, 3, 4)])
                    .no_weekends(true),
                ..RangePickerConfig::default()
            },
        );
        fixture.open_calendar();
        let tree = fixture.a11y_snapshot();
        assert!(
            active_day_matches(&tree, "en", ymd(2024, 3, 5)),
            "today={today:?}: must open on first allowed day 2024-03-05"
        );
    }
}

#[gpui::test]
fn first_choice_is_start_second_is_end_one_day_range_and_earlier_second_choice_restarts(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(
        cx,
        RangePickerConfig {
            value: None,
            today: Some(ymd(2024, 2, 12)),
            ..RangePickerConfig::default()
        },
    );

    // 1. Multi-day range via pointer: first choice = start, second (>= start) = end, Apply commits once.
    fixture.open_calendar();
    assert!(
        !apply_is_enabled(&mut fixture),
        "Apply must be disabled before any range is chosen"
    );

    fixture.click_day(ymd(2024, 2, 12));
    assert!(
        !apply_is_enabled(&mut fixture),
        "Apply must stay disabled when only the start date has been chosen"
    );
    assert!(
        fixture.changes().is_empty(),
        "choosing start must not emit on_change"
    );

    fixture.click_day(ymd(2024, 2, 15));
    assert!(
        apply_is_enabled(&mut fixture),
        "Apply must be enabled once a valid start and end are chosen"
    );
    assert!(
        fixture.changes().is_empty(),
        "choosing end must wait for Apply before emitting on_change"
    );
    assert!(
        fixture.calendar_is_open(),
        "calendar must remain open until Apply"
    );

    fixture.click("calendar/apply");
    let expected = range(ymd(2024, 2, 12), ymd(2024, 2, 15));
    assert_eq!(expected.start(), ymd(2024, 2, 12));
    assert_eq!(expected.end(), ymd(2024, 2, 15));
    assert_eq!(
        fixture.changes(),
        vec![Some(expected)],
        "Apply must emit exactly one on_change with the inclusive DateRange"
    );
    assert!(!fixture.calendar_is_open(), "Apply must close the calendar");
    let returned = fixture.focused().expect("focus returned to picker");
    assert_ne!(returned, fixture.before);
    assert_ne!(returned, fixture.after);

    // 2. Earlier second choice starts over (pointer): Feb 20 -> Feb 14 (restarts at 14) -> Feb 18.
    fixture.clear_changes();
    fixture.open_calendar();
    fixture.click_day(ymd(2024, 2, 20));
    assert!(!apply_is_enabled(&mut fixture));

    fixture.click_day(ymd(2024, 2, 14));
    assert!(
        !apply_is_enabled(&mut fixture),
        "an earlier second choice must start over rather than completing a reversed range"
    );
    assert!(fixture.changes().is_empty());

    fixture.click_day(ymd(2024, 2, 18));
    assert!(
        apply_is_enabled(&mut fixture),
        "choosing a day on or after the restarted start must complete the range"
    );
    fixture.click("calendar/apply");
    assert_eq!(
        fixture.changes(),
        vec![Some(range(ymd(2024, 2, 14), ymd(2024, 2, 18)))]
    );

    // 3. One-day range (start == end) via pointer.
    fixture.clear_changes();
    fixture.open_calendar();
    fixture.click_day(ymd(2024, 2, 22));
    assert!(!apply_is_enabled(&mut fixture));
    fixture.click_day(ymd(2024, 2, 22));
    assert!(
        apply_is_enabled(&mut fixture),
        "choosing the same day twice must form a valid one-day range"
    );
    fixture.click("calendar/apply");
    let one_day = range(ymd(2024, 2, 22), ymd(2024, 2, 22));
    assert_eq!(one_day.start(), one_day.end());
    assert_eq!(fixture.changes(), vec![Some(one_day)]);

    // 4. Keyboard selection (Enter/Space): start, restart on earlier day, then end + Apply.
    fixture.clear_changes();
    fixture.open_calendar(); // opens on 2024-02-22
    fixture.key("enter"); // start = Feb 22
    assert!(!apply_is_enabled(&mut fixture));
    fixture.key("left"); // Feb 21
    fixture.key("left"); // Feb 20
    fixture.key("space"); // earlier second choice -> restarts start = Feb 20
    assert!(
        !apply_is_enabled(&mut fixture),
        "keyboard earlier second choice must start over with Apply disabled"
    );
    fixture.key("right"); // Feb 21
    fixture.key("right"); // Feb 22
    fixture.key("right"); // Feb 23
    fixture.key("enter"); // end = Feb 23
    assert!(apply_is_enabled(&mut fixture));
    assert!(fixture.changes().is_empty());
    fixture.click("calendar/apply");
    assert_eq!(
        fixture.changes(),
        vec![Some(range(ymd(2024, 2, 20), ymd(2024, 2, 23)))]
    );

    // 5. One-day range via keyboard (Enter twice on the same day).
    fixture.clear_changes();
    fixture.open_calendar(); // opens on 2024-02-20
    fixture.key("enter");
    assert!(!apply_is_enabled(&mut fixture));
    fixture.key("space");
    assert!(apply_is_enabled(&mut fixture));
    fixture.click("calendar/apply");
    assert_eq!(
        fixture.changes(),
        vec![Some(range(ymd(2024, 2, 20), ymd(2024, 2, 20)))]
    );
}

#[gpui::test]
fn span_is_highlighted_while_moving_by_keys_and_hover_without_committing(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        RangePickerConfig {
            value: None,
            today: Some(ymd(2024, 2, 12)),
            ..RangePickerConfig::default()
        },
    );

    fixture.open_calendar();
    let resting_sel = fixture.day_selector(ymd(2024, 2, 5));
    let before_start_sel = fixture.day_selector(ymd(2024, 2, 10));
    let mid_13_sel = fixture.day_selector(ymd(2024, 2, 13));
    let mid_14_sel = fixture.day_selector(ymd(2024, 2, 14));
    let end_15_sel = fixture.day_selector(ymd(2024, 2, 15));
    let end_16_sel = fixture.day_selector(ymd(2024, 2, 16));

    // Pick start = Feb 12 via keyboard.
    fixture.key("enter");
    assert!(!apply_is_enabled(&mut fixture));
    let resting_style = cell_style(&fixture.painted_quads_in(&resting_sel));

    // Move forward by keys to Feb 15: interior days Feb 13 & Feb 14 are highlighted as preview span.
    fixture.key("right"); // Feb 13
    fixture.key("right"); // Feb 14
    fixture.key("right"); // Feb 15
    assert!(fixture.changes().is_empty());
    assert!(!apply_is_enabled(&mut fixture));

    let mid_13_preview = cell_style(&fixture.painted_quads_in(&mid_13_sel));
    let mid_14_preview = cell_style(&fixture.painted_quads_in(&mid_14_sel));
    assert_ne!(
        mid_13_preview, resting_style,
        "keyboard movement after start must highlight interior day Feb 13"
    );
    assert_ne!(
        mid_14_preview, resting_style,
        "keyboard movement after start must highlight interior day Feb 14"
    );

    // Moving back to Feb 13 shrinks the preview so Feb 14 is no longer highlighted.
    fixture.key("left"); // Feb 14
    fixture.key("left"); // Feb 13
    let mid_14_after_shrink = cell_style(&fixture.painted_quads_in(&mid_14_sel));
    assert_eq!(
        mid_14_after_shrink, resting_style,
        "shrinking keyboard preview must clear highlight on Feb 14"
    );

    // Moving before start (Feb 10) must not highlight a backwards span on Feb 11.
    fixture.key("left"); // Feb 12
    fixture.key("left"); // Feb 11
    fixture.key("left"); // Feb 10
    let feb_11_backwards =
        cell_style(&fixture.painted_quads_in(&fixture.day_selector(ymd(2024, 2, 11))));
    assert_eq!(
        feb_11_backwards, resting_style,
        "moving before start must not highlight a reversed span"
    );

    // Hover preview: hovering Feb 16 highlights interior days Feb 13..=15 and hovered Feb 16.
    fixture.hover_day(ymd(2024, 2, 16));
    assert!(fixture.changes().is_empty());
    assert!(!apply_is_enabled(&mut fixture));

    let hover_mid_13 = cell_style(&fixture.painted_quads_in(&mid_13_sel));
    let hover_mid_14 = cell_style(&fixture.painted_quads_in(&mid_14_sel));
    let hover_mid_15 = cell_style(&fixture.painted_quads_in(&end_15_sel));
    let hover_end_16 = cell_style(&fixture.painted_quads_in(&end_16_sel));
    let before_start_style = cell_style(&fixture.painted_quads_in(&before_start_sel));
    assert_ne!(
        hover_mid_13, resting_style,
        "hovering Feb 16 after start Feb 12 must highlight interior Feb 13"
    );
    assert_ne!(
        hover_mid_14, resting_style,
        "hovering Feb 16 after start Feb 12 must highlight interior Feb 14"
    );
    assert_ne!(
        hover_mid_15, resting_style,
        "hovering Feb 16 after start Feb 12 must highlight interior Feb 15"
    );
    assert_ne!(
        hover_end_16, resting_style,
        "hovered preview end Feb 16 must look distinct from resting"
    );
    // Days outside the span stay resting (note: Feb 10 still has keyboard focus, so check Feb 5).
    assert_eq!(
        cell_style(&fixture.painted_quads_in(&resting_sel)),
        resting_style
    );
    assert_ne!(before_start_style, hover_mid_14);

    // Leaving hover clears the hover preview highlight.
    fixture.leave_hover();
    assert_eq!(
        cell_style(&fixture.painted_quads_in(&mid_14_sel)),
        resting_style,
        "leaving hover must clear hover preview interior highlight"
    );
    assert_eq!(
        cell_style(&fixture.painted_quads_in(&end_15_sel)),
        resting_style,
        "leaving hover must clear hover preview on Feb 15"
    );
}

#[gpui::test]
fn range_containing_disabled_day_or_excluded_weekend_is_refused_with_reason_and_recomputes(
    cx: &mut TestAppContext,
) {
    let blackout = ymd(2024, 2, 14); // Wednesday
    let weekend_sat = ymd(2024, 2, 17); // Saturday
    let mut fixture = Fixture::open(
        cx,
        RangePickerConfig {
            value: None,
            today: Some(ymd(2024, 2, 12)),
            constraints: DateConstraints::new()
                .min(ymd(2024, 2, 1))
                .max(ymd(2024, 2, 29))
                .disabled_dates([blackout])
                .no_weekends(true),
            ..RangePickerConfig::default()
        },
    );

    fixture.open_calendar();

    // 1. Clicking a disabled day as the first choice is refused; Apply remains disabled.
    fixture.click_day(blackout);
    assert!(!apply_is_enabled(&mut fixture));
    assert!(fixture.changes().is_empty());
    assert!(fixture.calendar_is_open());

    // 2. Span containing a blackout day (Feb 12 ..= Feb 15 crosses Wed Feb 14) is refused with reason.
    fixture.click_day(ymd(2024, 2, 12)); // valid start
    let prompt_status = calendar_status_text(&mut fixture);
    assert!(!apply_is_enabled(&mut fixture));

    fixture.click_day(ymd(2024, 2, 15)); // crosses blackout Feb 14
    assert!(
        !apply_is_enabled(&mut fixture),
        "range spanning a disabled day must keep Apply disabled"
    );
    let blackout_status = calendar_status_text(&mut fixture);
    assert!(
        !blackout_status.trim().is_empty() && blackout_status != prompt_status,
        "refused blackout span must announce its reason in status: before={prompt_status:?}, after={blackout_status:?}"
    );
    fixture.click("calendar/apply");
    assert!(
        fixture.changes().is_empty(),
        "clicking disabled Apply after blackout refusal must not emit on_change"
    );
    assert!(fixture.calendar_is_open());

    // 3. Span containing an excluded weekend (Fri Feb 16 ..= Mon Feb 19 crosses Sat/Sun) is refused.
    // Start a fresh draft on Fri Feb 16 (by clicking an enabled day after refusing, or reopening).
    fixture.key("escape");
    fixture.open_calendar();
    fixture.click_day(ymd(2024, 2, 16)); // Friday (valid)
    let prompt_for_fri = calendar_status_text(&mut fixture);
    fixture.click_day(ymd(2024, 2, 19)); // Monday (crosses Sat Feb 17 & Sun Feb 18)
    assert!(
        !apply_is_enabled(&mut fixture),
        "range spanning an excluded weekend must keep Apply disabled"
    );
    let weekend_status = calendar_status_text(&mut fixture);
    assert!(
        !weekend_status.trim().is_empty() && weekend_status != prompt_for_fri,
        "refused weekend span must announce its reason in status: {weekend_status:?}"
    );
    assert_ne!(
        weekend_status, blackout_status,
        "blackout refusal and weekend refusal must give distinct reasons"
    );
    fixture.click("calendar/apply");
    assert!(fixture.changes().is_empty());

    // Restart on Friday. Choosing a disabled weekend day directly as end is also refused.
    fixture.click_day(ymd(2024, 2, 16));
    fixture.click_day(weekend_sat);
    assert!(!apply_is_enabled(&mut fixture));
    assert!(fixture.changes().is_empty());

    // 4. Choosing Fri Feb 16 clears the refusal and starts over. Choosing it again makes a one-day range.
    fixture.click_day(ymd(2024, 2, 16));
    assert!(!apply_is_enabled(&mut fixture));
    fixture.click_day(ymd(2024, 2, 16));
    assert!(apply_is_enabled(&mut fixture));
    fixture.click("calendar/apply");
    assert_eq!(
        fixture.changes(),
        vec![Some(range(ymd(2024, 2, 16), ymd(2024, 2, 16)))]
    );

    // 5. Locale-specific weekend (fa-IR: Friday is weekend; Saturday & Sunday are weekdays).
    fixture.clear_changes();
    fixture.set_locale("fa-IR");
    fixture.open_calendar();
    // Thu Feb 15 ..= Sat Feb 17 crosses Friday Feb 16 -> refused in fa-IR!
    fixture.click_day(ymd(2024, 2, 15));
    fixture.click_day(ymd(2024, 2, 17));
    assert!(
        !apply_is_enabled(&mut fixture),
        "fa-IR: range spanning Friday must be refused under no_weekends(true)"
    );
    assert!(fixture.changes().is_empty());

    // Sat Feb 17 ..= Mon Feb 19 does not cross Friday -> allowed in fa-IR!
    fixture.key("escape");
    fixture.open_calendar();
    fixture.click_day(ymd(2024, 2, 17));
    fixture.click_day(ymd(2024, 2, 19));
    assert!(
        apply_is_enabled(&mut fixture),
        "fa-IR: Saturday through Monday has no Friday weekend and must be allowed"
    );
    fixture.click("calendar/apply");
    assert_eq!(
        fixture.changes(),
        vec![Some(range(ymd(2024, 2, 17), ymd(2024, 2, 19)))]
    );

    // 6. Constraint changes while open recompute refusal & Apply validity without on_change.
    fixture.set_locale("en");
    fixture.clear_changes();
    fixture.set_constraints(DateConstraints::new().disabled_dates([blackout]));
    fixture.open_calendar();
    fixture.click_day(ymd(2024, 2, 12));
    fixture.click_day(ymd(2024, 2, 15)); // refused because Feb 14 is blacked out
    assert!(!apply_is_enabled(&mut fixture));
    let refused_text = calendar_status_text(&mut fixture);

    // Relax constraints while open: refusal clears without firing on_change,
    // retaining the chosen start (Feb 12) while keeping Apply disabled until an end is chosen.
    fixture.set_constraints(DateConstraints::new());
    assert!(fixture.calendar_is_open());
    assert!(fixture.changes().is_empty());
    assert!(
        !apply_is_enabled(&mut fixture),
        "relaxing constraints after a refusal must keep Apply disabled until an end is explicitly chosen"
    );
    let relaxed_tree = fixture.a11y_snapshot();
    assert_eq!(
        day_cell_for(&relaxed_tree, "en", ymd(2024, 2, 12))
            .expect("Feb 12 cell")
            .1
            .is_selected(),
        Some(true),
        "relaxing constraints must keep the chosen start date Feb 12"
    );
    assert_eq!(
        day_cell_for(&relaxed_tree, "en", ymd(2024, 2, 15))
            .expect("Feb 15 cell")
            .1
            .is_selected(),
        Some(false),
        "relaxing constraints must not auto-complete the previously refused end Feb 15"
    );
    let relaxed_text = calendar_status_text(&mut fixture);
    assert_ne!(
        relaxed_text, refused_text,
        "relaxing constraints while open must clear stale refusal feedback"
    );

    // Explicitly choose end Feb 15 to complete Feb 12..=15 (Apply enabled), then tighten constraints
    // to black out Feb 14: Apply must become disabled immediately without firing on_change.
    fixture.click_day(ymd(2024, 2, 15));
    assert!(
        apply_is_enabled(&mut fixture),
        "choosing Feb 15 after relaxation must complete [Feb 12, Feb 15] using the kept start"
    );

    fixture.set_constraints(DateConstraints::new().disabled_dates([blackout]));
    assert!(fixture.calendar_is_open());
    assert!(fixture.changes().is_empty());
    assert!(
        !apply_is_enabled(&mut fixture),
        "tightening constraints to block a drafted interior day must disable Apply"
    );
    fixture.click("calendar/apply");
    assert!(
        fixture.changes().is_empty(),
        "disabled Apply after tightening constraints must not emit an invalid range"
    );
}

#[gpui::test]
fn escape_click_away_tab_and_locale_change_discard_draft_without_on_change(
    cx: &mut TestAppContext,
) {
    let committed = range(ymd(2024, 2, 10), ymd(2024, 2, 12));
    let mut fixture = Fixture::open(
        cx,
        RangePickerConfig {
            value: Some(committed),
            ..RangePickerConfig::default()
        },
    );

    // Helper: draft a valid complete range (Feb 20..=22) without clicking Apply.
    let draft_complete = |fixture: &mut Fixture| {
        fixture.open_calendar();
        fixture.click_day(ymd(2024, 2, 20));
        fixture.click_day(ymd(2024, 2, 22));
        assert!(apply_is_enabled(fixture));
        assert!(fixture.changes().is_empty());
    };

    // 1. Escape discards a complete unapplied draft, returns focus to picker, and never leaks.
    draft_complete(&mut fixture);
    fixture.key("escape");
    assert!(!fixture.calendar_is_open());
    assert!(fixture.changes().is_empty());
    assert_eq!(fixture.value(), Some(committed));
    assert_eq!(
        fixture.host_escapes(),
        0,
        "Escape inside open range calendar must not leak to outer host"
    );
    let returned = fixture.focused().expect("focus returned to picker");
    assert_ne!(returned, fixture.before);
    assert_ne!(returned, fixture.after);

    // Reopening shows the committed value (opens on Feb 10), not the discarded Feb 20..=22 draft.
    fixture.open_calendar();
    let reopen_tree = fixture.a11y_snapshot();
    assert!(active_day_matches(&reopen_tree, "en", committed.start()));
    let (_, discarded_start) = day_cell_for(&reopen_tree, "en", ymd(2024, 2, 20)).unwrap();
    assert_eq!(
        discarded_start.is_selected(),
        Some(false),
        "discarded draft start must not persist after reopening"
    );
    fixture.key("escape");

    // 2. Escape also discards a partial draft (start only).
    fixture.open_calendar();
    fixture.click_day(ymd(2024, 2, 20));
    assert!(!apply_is_enabled(&mut fixture));
    fixture.key("escape");
    assert!(!fixture.calendar_is_open());
    assert!(fixture.changes().is_empty());
    assert_eq!(fixture.value(), Some(committed));

    // 3. Clicking away discards a complete unapplied draft without on_change.
    draft_complete(&mut fixture);
    fixture.click_raw("outside");
    assert!(!fixture.calendar_is_open());
    assert!(fixture.changes().is_empty());
    assert_eq!(fixture.value(), Some(committed));

    // 4. Leaving with Tab discards a partial draft in one Tab and lands on `after`.
    fixture.open_calendar();
    fixture.click_day(ymd(2024, 2, 20)); // partial draft, Apply disabled
    let day_focus = fixture.focused().expect("active day focused");
    let after = fixture.after.clone();
    fixture.key("tab");
    assert!(
        !fixture.calendar_is_open(),
        "Tab when Apply is disabled must dismiss the range calendar"
    );
    assert_ne!(
        fixture.focused(),
        Some(day_focus),
        "focus must never remain on a day of the closed calendar"
    );
    assert!(
        fixture.is_focused(&after),
        "Tab must leave the non-modal calendar for the next form control"
    );
    assert!(fixture.changes().is_empty());
    assert_eq!(fixture.value(), Some(committed));

    // 5. Leaving with Tab from a complete unapplied draft:
    //    first Tab focuses enabled Apply, Shift-Tab returns to active day, second Tab discards to `after`.
    draft_complete(&mut fixture);
    fixture.key("tab");
    assert!(
        fixture.calendar_is_open(),
        "first Tab with enabled Apply must keep calendar open and focus Apply"
    );
    assert!(
        !fixture.is_focused(&after),
        "first Tab with enabled Apply must not skip Apply to `after`"
    );
    {
        let tree = fixture.a11y_snapshot();
        let (apply_id, _) = apply_button(&tree).expect("Apply button while open");
        assert_eq!(
            focused_node(&tree).map(|(id, _)| id),
            Some(apply_id),
            "first Tab must move focus from active day to enabled Apply"
        );
    }

    fixture.key("shift-tab");
    assert!(
        fixture.calendar_is_open(),
        "Shift-Tab from Apply must keep calendar open and return to active day"
    );
    assert!(
        active_day_matches(&fixture.a11y_snapshot(), "en", ymd(2024, 2, 22)),
        "Shift-Tab from Apply must return focus to the active day Feb 22"
    );

    fixture.key("tab");
    {
        let tree = fixture.a11y_snapshot();
        let (apply_id, _) = apply_button(&tree).expect("Apply button on second visit");
        assert_eq!(
            focused_node(&tree).map(|(id, _)| id),
            Some(apply_id),
            "Tab from active day must focus Apply again"
        );
    }

    fixture.key("tab");
    assert!(
        !fixture.calendar_is_open(),
        "second forward Tab (from Apply) must close the calendar"
    );
    assert!(
        fixture.is_focused(&after),
        "second forward Tab (from Apply) must land on `after`"
    );
    assert!(
        fixture.changes().is_empty(),
        "leaving with Tab must discard the drafted range without on_change"
    );
    assert_eq!(fixture.value(), Some(committed));

    // 6. Leaving with Shift-Tab from the grid discards the draft and lands on `before`.
    draft_complete(&mut fixture);
    let before = fixture.before.clone();
    fixture.key("shift-tab");
    assert!(!fixture.calendar_is_open());
    assert!(
        fixture.is_focused(&before),
        "Shift-Tab from the grid must leave to the control before the picker"
    );
    assert!(fixture.changes().is_empty());
    assert_eq!(fixture.value(), Some(committed));

    // 7. Language change closes an open calendar and discards any draft without on_change.
    draft_complete(&mut fixture);
    fixture.set_locale("vi");
    assert!(
        !fixture.calendar_is_open(),
        "changing the application language must close an open range calendar"
    );
    assert!(fixture.changes().is_empty());
    assert_eq!(fixture.value(), Some(committed));
}

#[gpui::test]
fn month_navigation_keeps_draft_and_bounds_and_calendar_keys_match_part_a(cx: &mut TestAppContext) {
    // 1. Cross-month range via next-month / prev-month buttons keeps draft intact.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            RangePickerConfig {
                value: None,
                today: Some(ymd(2024, 2, 27)),
                constraints: DateConstraints::new()
                    .min(ymd(2024, 2, 23))
                    .max(ymd(2024, 3, 10)),
                ..RangePickerConfig::default()
            },
        );
        fixture.open_calendar();

        let button_disabled = |fixture: &mut Fixture, fragment: &str| {
            let tree = fixture.a11y_snapshot();
            button_by_label_fragment(&tree, fragment)
                .map(|(_, node)| node.is_disabled())
                .unwrap_or_else(|| panic!("missing calendar button matching {fragment:?}"))
        };

        // At min month (Feb 2024): prev-month disabled, next-month enabled.
        assert!(button_disabled(&mut fixture, "previous"));
        assert!(!button_disabled(&mut fixture, "next"));
        fixture.click("calendar/prev-month");
        assert!(
            fixture
                .try_bounds(&fixture.day_selector(ymd(2024, 2, 27)))
                .is_some()
        );

        // Pick start = Feb 27, navigate to March, pick end = Mar 4.
        fixture.click_day(ymd(2024, 2, 27));
        assert!(!apply_is_enabled(&mut fixture));
        fixture.click("calendar/next-month");
        assert!(
            fixture
                .try_bounds(&fixture.day_selector(ymd(2024, 3, 4)))
                .is_some(),
            "next-month must advance to March 2024"
        );
        // At max month (Mar 2024): prev-month enabled, next-month disabled.
        assert!(!button_disabled(&mut fixture, "previous"));
        assert!(button_disabled(&mut fixture, "next"));
        fixture.click("calendar/next-month");
        assert!(
            fixture
                .try_bounds(&fixture.day_selector(ymd(2024, 3, 4)))
                .is_some()
        );

        // Draft start (Feb 27) is preserved across month change: clicking Mar 4 completes the range!
        fixture.click_day(ymd(2024, 3, 4));
        assert!(
            apply_is_enabled(&mut fixture),
            "month navigation must preserve draft start so Mar 4 completes [Feb 27, Mar 4]"
        );

        // Navigating back to February before Apply keeps the complete draft intact.
        fixture.click("calendar/prev-month");
        assert!(
            apply_is_enabled(&mut fixture),
            "navigating back to start month must keep drafted range and Apply enabled"
        );
        let feb_tree = fixture.a11y_snapshot();
        let (_, feb27) = day_cell_for(&feb_tree, "en", ymd(2024, 2, 27)).expect("Feb 27 cell");
        assert_eq!(feb27.is_selected(), Some(true));

        fixture.click("calendar/apply");
        assert_eq!(
            fixture.changes(),
            vec![Some(range(ymd(2024, 2, 27), ymd(2024, 3, 4)))]
        );
    }

    // 2. Cross-month range via keyboard PageDown with a blackout day in the start month is refused.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            RangePickerConfig {
                value: None,
                today: Some(ymd(2024, 2, 27)),
                constraints: DateConstraints::new().disabled_dates([ymd(2024, 2, 29)]),
                ..RangePickerConfig::default()
            },
        );
        fixture.open_calendar();
        fixture.key("enter"); // start = Feb 27
        fixture.key("pagedown"); // moves to Mar 27 while keeping draft start Feb 27
        fixture.key("enter"); // tries to end at Mar 27 -> crosses blackout Feb 29!
        assert!(
            !apply_is_enabled(&mut fixture),
            "cross-month range spanning a blackout day in the previous month must be refused"
        );
        assert!(fixture.changes().is_empty());
    }

    // 3. Calendar keys from Part A (arrows onto disabled days, Home/End, PageUp/PageDown, Shift+PageUp/Down).
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            RangePickerConfig {
                value: Some(range(ymd(2024, 1, 31), ymd(2024, 1, 31))),
                constraints: DateConstraints::new().disabled_dates([ymd(2024, 2, 1)]),
                ..RangePickerConfig::default()
            },
        );
        fixture.open_calendar();

        let assert_active = |fixture: &mut Fixture, expected: chrono::NaiveDate, step: &str| {
            let tree = fixture.a11y_snapshot();
            assert!(
                active_day_matches(&tree, "en", expected),
                "{step}: expected active day {expected}, got {:?}",
                focused_node(&tree).and_then(|(_, n)| n.label())
            );
        };

        assert_active(&mut fixture, ymd(2024, 1, 31), "initial");
        fixture.key("right");
        assert_active(&mut fixture, ymd(2024, 2, 1), "right onto disabled day");
        fixture.key("left");
        assert_active(&mut fixture, ymd(2024, 1, 31), "left back to Jan 31");
        fixture.key("down");
        assert_active(&mut fixture, ymd(2024, 2, 7), "down +1 week");
        fixture.key("up");
        assert_active(&mut fixture, ymd(2024, 1, 31), "up -1 week");
        fixture.key("home");
        assert_active(&mut fixture, ymd(2024, 1, 28), "home to Sunday");
        fixture.key("end");
        assert_active(&mut fixture, ymd(2024, 2, 3), "end to Saturday");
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
        fixture.key("shift-pagedown");
        assert_active(
            &mut fixture,
            ymd(2025, 2, 28),
            "shift-pagedown clamps leap day",
        );
        fixture.key("shift-pageup");
        assert_active(
            &mut fixture,
            ymd(2024, 2, 28),
            "shift-pageup back to 2024-02-28",
        );
        fixture.key("pageup");
        assert_active(&mut fixture, ymd(2024, 1, 28), "pageup to 2024-01-28");
        assert!(fixture.changes().is_empty());
    }

    // 4. Civil extremes: years 1 (0001-01-01) and 9999 (9999-12-31) clamp cleanly.
    {
        let mut app = cx.new_app();
        let min_date = ymd(1, 1, 1);
        let mut fixture = Fixture::open(
            &mut app,
            RangePickerConfig {
                value: Some(range(min_date, min_date)),
                ..RangePickerConfig::default()
            },
        );
        fixture.open_calendar();
        for key in ["left", "up", "pageup", "shift-pageup"] {
            fixture.key(key);
            let tree = fixture.a11y_snapshot();
            assert!(
                active_day_matches(&tree, "en", min_date),
                "{key} at 0001-01-01 must clamp cleanly"
            );
        }
        fixture.key("enter"); // start = 0001-01-01
        fixture.key("right"); // 0001-01-02
        fixture.key("enter"); // end = 0001-01-02
        fixture.click("calendar/apply");
        assert_eq!(fixture.changes(), vec![Some(range(min_date, ymd(1, 1, 2)))]);
    }
    {
        let mut app = cx.new_app();
        let max_date = ymd(9999, 12, 31);
        let mut fixture = Fixture::open(
            &mut app,
            RangePickerConfig {
                value: Some(range(max_date, max_date)),
                ..RangePickerConfig::default()
            },
        );
        fixture.open_calendar();
        for key in ["right", "down", "pagedown", "shift-pagedown"] {
            fixture.key(key);
            let tree = fixture.a11y_snapshot();
            assert!(
                active_day_matches(&tree, "en", max_date),
                "{key} at 9999-12-31 must clamp cleanly"
            );
        }
        fixture.key("left"); // 9999-12-30
        fixture.key("enter"); // start = 9999-12-30
        fixture.key("right"); // 9999-12-31
        fixture.key("enter"); // end = 9999-12-31
        fixture.click("calendar/apply");
        assert_eq!(
            fixture.changes(),
            vec![Some(range(ymd(9999, 12, 30), max_date))]
        );
    }
}

#[gpui::test]
fn invalid_constraints_out_of_domain_range_and_empty_domain_report_invalid_without_mutating(
    cx: &mut TestAppContext,
) {
    // 1. Reversed bounds (min > max): shown invalid, value preserved, never emitted.
    let reversed_constraints_desc = {
        let mut app = cx.new_app();
        let initial = range(ymd(2024, 2, 26), ymd(2024, 2, 28));
        let mut fixture = Fixture::open(
            &mut app,
            RangePickerConfig {
                value: Some(initial),
                constraints: DateConstraints::new()
                    .min(ymd(2024, 3, 10))
                    .max(ymd(2024, 3, 1)),
                ..RangePickerConfig::default()
            },
        );
        assert!(
            fixture.try_bounds(&fixture.selector("error")).is_some(),
            "reversed bounds must show an inline error reason"
        );
        let tree = fixture.a11y_snapshot();
        let (_, group) = nodes_with_role(&tree, Role::Group)
            .into_iter()
            .next()
            .expect("picker group");
        assert_eq!(
            group.invalid(),
            Some(Invalid::True),
            "reversed bounds must mark the picker invalid in accessibility"
        );
        assert_eq!(fixture.value(), Some(initial));
        assert!(fixture.changes().is_empty());
        group
            .description()
            .expect("reversed bounds must expose an error description")
            .to_owned()
    };

    // 1b. Reversed DateRange (start > end) under valid bounds: shown invalid, never swapped, distinct reason.
    let reversed_range_desc = {
        let mut app = cx.new_app();
        let reversed = range(ymd(2024, 2, 15), ymd(2024, 2, 12));
        assert_eq!(reversed.start(), ymd(2024, 2, 15));
        assert_eq!(reversed.end(), ymd(2024, 2, 12));
        let mut fixture = Fixture::open(
            &mut app,
            RangePickerConfig {
                value: Some(reversed),
                constraints: DateConstraints::new()
                    .min(ymd(2024, 2, 1))
                    .max(ymd(2024, 2, 29)),
                ..RangePickerConfig::default()
            },
        );
        assert!(
            fixture.try_bounds(&fixture.selector("error")).is_some(),
            "reversed DateRange must show an inline error reason"
        );
        let tree = fixture.a11y_snapshot();
        let (_, group) = nodes_with_role(&tree, Role::Group)
            .into_iter()
            .next()
            .expect("picker group");
        assert_eq!(group.invalid(), Some(Invalid::True));
        assert_eq!(fixture.value(), Some(reversed));
        assert!(fixture.changes().is_empty());
        group
            .description()
            .expect("reversed DateRange must expose an error description")
            .to_owned()
    };

    // 1c. Ordered DateRange outside bounds: shown invalid, value preserved, distinct from both reversed cases.
    let out_of_bounds_desc = {
        let mut app = cx.new_app();
        let outside = range(ymd(2024, 1, 25), ymd(2024, 1, 28));
        let mut fixture = Fixture::open(
            &mut app,
            RangePickerConfig {
                value: Some(outside),
                constraints: DateConstraints::new()
                    .min(ymd(2024, 2, 1))
                    .max(ymd(2024, 2, 29)),
                ..RangePickerConfig::default()
            },
        );
        assert!(
            fixture.try_bounds(&fixture.selector("error")).is_some(),
            "ordered DateRange outside bounds must show an inline error reason"
        );
        let tree = fixture.a11y_snapshot();
        let (_, group) = nodes_with_role(&tree, Role::Group)
            .into_iter()
            .next()
            .expect("picker group");
        assert_eq!(group.invalid(), Some(Invalid::True));
        assert_eq!(fixture.value(), Some(outside));
        assert!(fixture.changes().is_empty());
        group
            .description()
            .expect("out-of-bounds DateRange must expose an error description")
            .to_owned()
    };

    assert_ne!(
        reversed_range_desc, reversed_constraints_desc,
        "reversed DateRange reason must differ from reversed constraints reason"
    );
    assert_ne!(
        out_of_bounds_desc, reversed_constraints_desc,
        "out-of-bounds DateRange reason must differ from reversed constraints reason"
    );
    assert_ne!(
        reversed_range_desc, out_of_bounds_desc,
        "reversed DateRange reason must differ from out-of-bounds DateRange reason"
    );

    // 2. Controlled range spanning a blackout day: shown invalid, never coerced, Clear works.
    {
        let mut app = cx.new_app();
        let blocked = range(ymd(2024, 2, 12), ymd(2024, 2, 15));
        let mut fixture = Fixture::open(
            &mut app,
            RangePickerConfig {
                value: Some(blocked),
                constraints: DateConstraints::new().disabled_dates([ymd(2024, 2, 14)]),
                ..RangePickerConfig::default()
            },
        );
        assert!(
            fixture.try_bounds(&fixture.selector("error")).is_some(),
            "controlled range spanning a disabled day must show an invalid reason"
        );
        assert_eq!(fixture.value(), Some(blocked));
        assert!(fixture.changes().is_empty());

        fixture.click("clear");
        assert_eq!(fixture.changes(), vec![None]);
        assert_eq!(fixture.value(), None);
    }

    // 3. Empty domain (weekend-only range under no_weekends): explains nothing to choose, Apply disabled.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            RangePickerConfig {
                value: Some(range(ymd(2024, 3, 2), ymd(2024, 3, 3))),
                constraints: DateConstraints::new()
                    .min(ymd(2024, 3, 2))
                    .max(ymd(2024, 3, 3))
                    .no_weekends(true),
                ..RangePickerConfig::default()
            },
        );
        fixture.open_calendar();
        assert!(
            fixture
                .try_bounds(&fixture.selector("calendar/empty"))
                .is_some()
                || fixture.try_bounds(&fixture.selector("error")).is_some(),
            "empty domain must explain that nothing can be chosen"
        );
        assert!(!apply_is_enabled(&mut fixture));
        fixture.click_day(ymd(2024, 3, 2));
        fixture.click_day(ymd(2024, 3, 3));
        assert!(!apply_is_enabled(&mut fixture));
        assert!(fixture.changes().is_empty());

        fixture.key("escape");
        fixture.click("clear");
        assert_eq!(fixture.changes(), vec![None]);
    }
}

#[gpui::test]
fn controlled_value_clear_and_disabled_picker_follow_contract(cx: &mut TestAppContext) {
    // 1. Controlled: when the application ignores on_change, the displayed range never mutates.
    let owned = range(ymd(2024, 2, 10), ymd(2024, 2, 12));
    let mut fixture = Fixture::open(
        cx,
        RangePickerConfig {
            value: Some(owned),
            apply_changes: false,
            ..RangePickerConfig::default()
        },
    );
    fixture.open_calendar();
    fixture.click_day(ymd(2024, 2, 20));
    fixture.click_day(ymd(2024, 2, 22));
    fixture.click("calendar/apply");
    assert_eq!(
        fixture.changes(),
        vec![Some(range(ymd(2024, 2, 20), ymd(2024, 2, 22)))]
    );
    assert_eq!(fixture.value(), Some(owned));
    assert!(!fixture.calendar_is_open());

    // Reopening shows the app-owned range (Feb 10..=12), not the ignored proposal (Feb 20..=22).
    fixture.open_calendar();
    let tree = fixture.a11y_snapshot();
    assert!(active_day_matches(&tree, "en", owned.start()));
    let (_, owned_start) = day_cell_for(&tree, "en", ymd(2024, 2, 10)).expect("owned start");
    let (_, owned_end) = day_cell_for(&tree, "en", ymd(2024, 2, 12)).expect("owned end");
    let (_, ignored_start) = day_cell_for(&tree, "en", ymd(2024, 2, 20)).expect("ignored start");
    assert_eq!(owned_start.is_selected(), Some(true));
    assert_eq!(owned_end.is_selected(), Some(true));
    assert_eq!(ignored_start.is_selected(), Some(false));
    fixture.key("escape");

    // 2. External update from the app updates the picker without emitting on_change,
    //    and reselecting the owned span keeps Apply disabled with zero callbacks.
    fixture.clear_changes();
    let external = range(ymd(2024, 3, 4), ymd(2024, 3, 7));
    fixture.set_value(Some(external));
    assert!(fixture.changes().is_empty());
    fixture.open_calendar();
    let tree = fixture.a11y_snapshot();
    assert!(active_day_matches(&tree, "en", external.start()));
    let (_, ext_start) = day_cell_for(&tree, "en", external.start()).expect("external start");
    let (_, ext_end) = day_cell_for(&tree, "en", external.end()).expect("external end");
    assert_eq!(ext_start.is_selected(), Some(true));
    assert_eq!(ext_end.is_selected(), Some(true));
    assert!(
        !apply_is_enabled(&mut fixture),
        "Apply must be disabled when draft matches the externally owned value"
    );
    fixture.click_day(external.start());
    fixture.click_day(external.end());
    assert!(
        !apply_is_enabled(&mut fixture),
        "reselecting the exact owned span must keep Apply disabled"
    );
    fixture.click("calendar/apply");
    assert!(
        fixture.calendar_is_open(),
        "clicking disabled Apply after reselecting the owned span must keep calendar open"
    );
    assert!(
        fixture.changes().is_empty(),
        "reselecting the exact owned span must emit zero callbacks"
    );
    fixture.key("escape");

    // 3. Clear emits None once; when value is already None, Clear is absent or no-op.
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

    // 4. Disabled picker refuses opening, Clear, and a11y trigger click, and closes if disabled while open.
    fixture.set_value(Some(external));
    fixture.clear_changes();
    fixture.open_calendar();
    fixture.set_disabled(true);
    assert!(
        !fixture.calendar_is_open(),
        "disabling the picker while open must dismiss the calendar"
    );
    assert!(fixture.changes().is_empty());

    fixture.click("trigger");
    assert!(
        !fixture.calendar_is_open(),
        "disabled range picker must not open its calendar"
    );
    if fixture.try_bounds(&clear_sel).is_some() {
        fixture.click("clear");
    }
    let tree = fixture.a11y_snapshot();
    let (trigger_id, trigger) = nodes_with_role(&tree, Role::Button)
        .into_iter()
        .find(|(_, node)| node.has_popup() == Some(HasPopup::Dialog))
        .expect("disabled trigger");
    assert!(trigger.is_disabled());
    assert!(!fixture.dispatch_a11y(trigger_id, Action::Click, None));
    assert!(!fixture.calendar_is_open());
    assert!(
        fixture.changes().is_empty(),
        "disabled range picker must never emit on_change"
    );
}

#[gpui::test]
fn relaxing_blackout_after_refusal_and_move_keeps_start_disables_apply_and_requires_new_end(
    cx: &mut TestAppContext,
) {
    let blackout = ymd(2024, 2, 14);
    let mut fixture = Fixture::open(
        cx,
        RangePickerConfig {
            value: None,
            today: Some(ymd(2024, 2, 12)),
            constraints: DateConstraints::new().disabled_dates([blackout]),
            ..RangePickerConfig::default()
        },
    );

    fixture.open_calendar();
    // Pick start = Feb 12.
    fixture.click_day(ymd(2024, 2, 12));
    assert!(!apply_is_enabled(&mut fixture));
    assert!(fixture.changes().is_empty());

    // Try end = Feb 15 across blackout Feb 14 -> refused.
    fixture.click_day(ymd(2024, 2, 15));
    assert!(
        !apply_is_enabled(&mut fixture),
        "crossing blackout Feb 14 must refuse Feb 12..=15 and keep Apply disabled"
    );
    let refused_status = calendar_status_text(&mut fixture);
    assert!(fixture.changes().is_empty());

    // Move focus left to Feb 13.
    fixture.key("left"); // Feb 14
    fixture.key("left"); // Feb 13
    assert!(
        active_day_matches(&fixture.a11y_snapshot(), "en", ymd(2024, 2, 13)),
        "focus must sit on Feb 13 before relaxing constraints"
    );

    // Remove the blackout while open.
    fixture.set_constraints(DateConstraints::new());
    assert!(fixture.calendar_is_open());
    assert!(
        fixture.changes().is_empty(),
        "removing blackout must not emit on_change"
    );
    assert!(
        !apply_is_enabled(&mut fixture),
        "removing blackout after refusal and moving to Feb 13 must keep Apply disabled"
    );

    // Start stays on Feb 12, no chosen end (neither Feb 15 nor Feb 13 is selected).
    let relaxed = fixture.a11y_snapshot();
    assert!(active_day_matches(&relaxed, "en", ymd(2024, 2, 13)));
    let (_, feb12) = day_cell_for(&relaxed, "en", ymd(2024, 2, 12)).expect("Feb 12");
    let (_, feb13) = day_cell_for(&relaxed, "en", ymd(2024, 2, 13)).expect("Feb 13");
    let (_, feb15) = day_cell_for(&relaxed, "en", ymd(2024, 2, 15)).expect("Feb 15");
    assert_eq!(
        feb12.is_selected(),
        Some(true),
        "chosen start Feb 12 must remain marked after removing the blackout"
    );
    assert_eq!(
        feb13.is_selected(),
        Some(false),
        "focused preview day Feb 13 must not be selected as a chosen end"
    );
    assert_eq!(
        feb15.is_selected(),
        Some(false),
        "previously refused Feb 15 must not be promoted to a chosen end"
    );
    let relaxed_status = calendar_status_text(&mut fixture);
    assert_ne!(
        relaxed_status, refused_status,
        "refusal text must clear when the blackout is removed"
    );
    assert!(
        relaxed_status.to_lowercase().contains("end"),
        "status after removing blackout should return to choosing the end date, got {relaxed_status:?}"
    );

    // Clicking disabled Apply does nothing.
    fixture.click("calendar/apply");
    assert!(fixture.calendar_is_open());
    assert!(fixture.changes().is_empty());

    // Explicitly choosing Feb 13 as the end enables Apply and commits [Feb 12, Feb 13] once.
    fixture.key("enter");
    assert!(
        apply_is_enabled(&mut fixture),
        "choosing Feb 13 as end must enable Apply using retained start Feb 12"
    );
    assert!(fixture.changes().is_empty());
    fixture.click("calendar/apply");
    assert_eq!(
        fixture.changes(),
        vec![Some(range(ymd(2024, 2, 12), ymd(2024, 2, 13)))]
    );
    assert!(!fixture.calendar_is_open());
}

#[gpui::test]
fn tab_focuses_enabled_apply_shift_tab_returns_to_day_keyboard_apply_commits_once_and_same_span_is_noop(
    cx: &mut TestAppContext,
) {
    let initial = range(ymd(2024, 2, 10), ymd(2024, 2, 12));
    let mut fixture = Fixture::open(
        cx,
        RangePickerConfig {
            value: Some(initial),
            ..RangePickerConfig::default()
        },
    );
    let after = fixture.after.clone();

    // 1. First Tab focuses enabled Apply, Shift-Tab returns to active day, second Tab discards to `after`.
    fixture.open_calendar();
    fixture.key("right"); // Feb 11
    fixture.key("enter"); // start = Feb 11
    fixture.key("right"); // Feb 12
    fixture.key("right"); // Feb 13
    fixture.key("enter"); // end = Feb 13 -> Apply enabled
    assert!(apply_is_enabled(&mut fixture));

    fixture.key("tab");
    assert!(fixture.calendar_is_open());
    assert!(!fixture.is_focused(&after));
    {
        let tree = fixture.a11y_snapshot();
        let (apply_id, _) = apply_button(&tree).expect("Apply button");
        assert_eq!(
            focused_node(&tree).map(|(id, _)| id),
            Some(apply_id),
            "first Tab from active day must focus enabled Apply"
        );
    }

    fixture.key("shift-tab");
    assert!(fixture.calendar_is_open());
    assert!(
        active_day_matches(&fixture.a11y_snapshot(), "en", ymd(2024, 2, 13)),
        "Shift-Tab from Apply must return focus to the active day Feb 13"
    );

    fixture.key("tab");
    {
        let tree = fixture.a11y_snapshot();
        let (apply_id, _) = apply_button(&tree).expect("Apply button");
        assert_eq!(focused_node(&tree).map(|(id, _)| id), Some(apply_id));
    }

    fixture.key("tab");
    assert!(!fixture.calendar_is_open());
    assert!(fixture.is_focused(&after));
    assert!(fixture.changes().is_empty());
    assert_eq!(fixture.value(), Some(initial));

    // 2. Keyboard Apply via Enter commits once, closes calendar, and returns focus to picker.
    fixture.open_calendar();
    fixture.key("right"); // Feb 11
    fixture.key("enter"); // start = Feb 11
    fixture.key("right"); // Feb 12
    fixture.key("right"); // Feb 13
    fixture.key("enter"); // end = Feb 13
    fixture.key("tab"); // focus Apply
    {
        let tree = fixture.a11y_snapshot();
        let (apply_id, _) = apply_button(&tree).expect("Apply button");
        assert_eq!(focused_node(&tree).map(|(id, _)| id), Some(apply_id));
    }
    fixture.key("enter");
    let committed_enter = range(ymd(2024, 2, 11), ymd(2024, 2, 13));
    assert_eq!(
        fixture.changes(),
        vec![Some(committed_enter)],
        "keyboard Enter on focused Apply must emit on_change exactly once"
    );
    assert!(!fixture.calendar_is_open());
    let returned = fixture.focused().expect("focus returned after Enter Apply");
    assert_ne!(returned, fixture.before);
    assert_ne!(returned, fixture.after);

    // 3. Keyboard Apply via Space commits once too.
    fixture.clear_changes();
    fixture.open_calendar(); // opens on Feb 11
    fixture.key("enter"); // start = Feb 11
    fixture.key("right"); // Feb 12
    fixture.key("enter"); // end = Feb 12
    fixture.key("tab"); // focus Apply
    fixture.key("space");
    let committed_space = range(ymd(2024, 2, 11), ymd(2024, 2, 12));
    assert_eq!(
        fixture.changes(),
        vec![Some(committed_space)],
        "keyboard Space on focused Apply must emit on_change exactly once"
    );
    assert!(!fixture.calendar_is_open());

    // 4. Reselecting the owned span (both via pointer and via keyboard) keeps Apply disabled
    //    and emits zero callbacks; Tab skips disabled Apply in one press.
    fixture.clear_changes();
    fixture.open_calendar(); // opens on owned span Feb 11..=12
    assert!(!apply_is_enabled(&mut fixture));
    fixture.click_day(ymd(2024, 2, 11));
    fixture.click_day(ymd(2024, 2, 12));
    assert!(
        !apply_is_enabled(&mut fixture),
        "reselecting the owned span via pointer must keep Apply disabled"
    );
    fixture.click("calendar/apply");
    assert!(fixture.calendar_is_open());
    assert!(fixture.changes().is_empty());

    // Keyboard reselection of the same owned span.
    fixture.key("left"); // Feb 11
    fixture.key("enter"); // start = Feb 11
    fixture.key("right"); // Feb 12
    fixture.key("enter"); // end = Feb 12 (matches owned span)
    assert!(
        !apply_is_enabled(&mut fixture),
        "reselecting the owned span via keyboard must keep Apply disabled"
    );
    fixture.key("tab");
    assert!(
        !fixture.calendar_is_open(),
        "when Apply is disabled for unchanged span, single Tab must leave calendar"
    );
    assert!(fixture.is_focused(&after));
    assert!(
        fixture.changes().is_empty(),
        "reselecting the owned span must never trigger on_change"
    );
}

#[gpui::test]
fn reversed_date_range_and_ordered_out_of_bounds_range_are_distinguished_from_reversed_constraints(
    cx: &mut TestAppContext,
) {
    let measure_invalid = |locale: &str, value: DateRange, constraints: DateConstraints| {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            RangePickerConfig {
                value: Some(value),
                constraints,
                ..RangePickerConfig::default()
            },
        );
        if locale != "en" {
            fixture.set_locale(locale);
        }
        assert!(
            fixture.try_bounds(&fixture.selector("error")).is_some(),
            "{locale}: invalid case must render inline error"
        );
        let tree = fixture.a11y_snapshot();
        let (_, group) = nodes_with_role(&tree, Role::Group)
            .into_iter()
            .next()
            .expect("picker group");
        assert_eq!(group.invalid(), Some(Invalid::True));
        assert_eq!(
            fixture.value(),
            Some(value),
            "{locale}: invalid value must never be mutated or swapped"
        );
        assert!(fixture.changes().is_empty());
        group
            .description()
            .expect("invalid group must expose its error reason")
            .to_owned()
    };

    for locale in ["en", "vi"] {
        let reversed_constraints = measure_invalid(
            locale,
            range(ymd(2024, 2, 12), ymd(2024, 2, 15)),
            DateConstraints::new()
                .min(ymd(2024, 3, 10))
                .max(ymd(2024, 3, 1)),
        );
        let reversed_range = measure_invalid(
            locale,
            range(ymd(2024, 2, 15), ymd(2024, 2, 12)),
            DateConstraints::new()
                .min(ymd(2024, 2, 1))
                .max(ymd(2024, 2, 29)),
        );
        let ordered_before_min = measure_invalid(
            locale,
            range(ymd(2024, 1, 25), ymd(2024, 1, 28)),
            DateConstraints::new()
                .min(ymd(2024, 2, 1))
                .max(ymd(2024, 2, 29)),
        );
        let ordered_crossing_max = measure_invalid(
            locale,
            range(ymd(2024, 2, 27), ymd(2024, 3, 2)),
            DateConstraints::new()
                .min(ymd(2024, 2, 1))
                .max(ymd(2024, 2, 29)),
        );

        assert_ne!(
            reversed_range, reversed_constraints,
            "{locale}: reversed DateRange ({reversed_range:?}) must differ from reversed constraints ({reversed_constraints:?})"
        );
        assert_ne!(
            ordered_before_min, reversed_constraints,
            "{locale}: ordered out-of-bounds range ({ordered_before_min:?}) must differ from reversed constraints ({reversed_constraints:?})"
        );
        assert_ne!(
            ordered_crossing_max, reversed_constraints,
            "{locale}: ordered range crossing max ({ordered_crossing_max:?}) must differ from reversed constraints ({reversed_constraints:?})"
        );
        assert_ne!(
            reversed_range, ordered_before_min,
            "{locale}: reversed DateRange ({reversed_range:?}) must differ from ordered out-of-bounds range ({ordered_before_min:?})"
        );
        assert_eq!(
            ordered_before_min, ordered_crossing_max,
            "{locale}: both out-of-bounds ordered ranges should report the bounds reason"
        );
    }
}

#[gpui::test]
fn choice_after_refused_end_starts_new_range_by_pointer(cx: &mut TestAppContext) {
    let feb7 = ymd(2028, 2, 7);
    let feb10 = ymd(2028, 2, 10);
    let feb11 = ymd(2028, 2, 11);
    let feb15 = ymd(2028, 2, 15);
    let feb16 = ymd(2028, 2, 16);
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
    let (choose_end, blackout_reason) = fixture.visual.read(|cx| {
        (
            yard_i18n::t(cx, "yard_ui.date_picker_range_choose_end").to_string(),
            yard_i18n::t(cx, "yard_ui.date_picker_blackout").to_string(),
        )
    });

    fixture.open_calendar();
    assert!(!apply_is_enabled(&mut fixture));

    // Choose Feb 7 as start.
    fixture.click_day(feb7);
    assert!(!apply_is_enabled(&mut fixture));
    assert!(fixture.changes().is_empty());
    let start_marker = {
        let tree = fixture.a11y_snapshot();
        let (_, cell) = day_cell_for(&tree, "en", feb7).expect("Feb 7 cell");
        assert_eq!(cell.is_selected(), Some(true));
        date_role_marker("en", feb7, cell.label().unwrap())
    };
    assert!(!start_marker.is_empty());

    // Choose Feb 11 across disabled Feb 10 -> refused, as today.
    fixture.click_day(feb11);
    assert!(
        !apply_is_enabled(&mut fixture),
        "pointer: choosing Feb 11 across disabled Feb 10 must keep Apply disabled"
    );
    assert!(fixture.changes().is_empty());
    assert!(fixture.calendar_is_open());
    let refused_status = calendar_status_text(&mut fixture);
    assert!(
        refused_status.contains(&blackout_reason),
        "pointer: refusing Feb 11 must announce blackout reason ({blackout_reason:?}), got {refused_status:?}"
    );

    // Next choice Feb 15 starts a new range from Feb 15 (no refusal, draft is a start only).
    fixture.click_day(feb15);
    assert!(fixture.calendar_is_open());
    assert!(fixture.changes().is_empty());
    assert!(
        !apply_is_enabled(&mut fixture),
        "pointer: choosing Feb 15 after refusal must leave draft as a start only with Apply disabled"
    );
    let after_restart_status = calendar_status_text(&mut fixture);
    assert!(
        !after_restart_status.contains(&blackout_reason),
        "pointer: choosing Feb 15 after refusal must not refuse; got {after_restart_status:?}"
    );
    assert!(
        after_restart_status.contains(&choose_end),
        "pointer: choosing Feb 15 after refusal must prompt to choose an end ({choose_end:?}), got {after_restart_status:?}"
    );
    {
        let tree = fixture.a11y_snapshot();
        let (_, feb7_cell) = day_cell_for(&tree, "en", feb7).expect("Feb 7 cell");
        let (_, feb11_cell) = day_cell_for(&tree, "en", feb11).expect("Feb 11 cell");
        let (_, feb15_cell) = day_cell_for(&tree, "en", feb15).expect("Feb 15 cell");
        let (_, feb17_cell) = day_cell_for(&tree, "en", feb17).expect("Feb 17 cell");
        assert_eq!(
            feb7_cell.is_selected(),
            Some(false),
            "pointer: previous start Feb 7 must be cleared when Feb 15 starts a new range"
        );
        assert!(
            date_role_marker("en", feb7, feb7_cell.label().unwrap()).is_empty(),
            "pointer: cleared Feb 7 must no longer carry a range role marker"
        );
        assert_eq!(feb11_cell.is_selected(), Some(false));
        assert_eq!(
            feb15_cell.is_selected(),
            Some(true),
            "pointer: Feb 15 must become the new chosen start"
        );
        assert_eq!(
            date_role_marker("en", feb15, feb15_cell.label().unwrap()),
            start_marker,
            "pointer: Feb 15 must carry the range-start role marker"
        );
        assert_eq!(feb17_cell.is_selected(), Some(false));
    }
    fixture.click("calendar/apply");
    assert!(fixture.calendar_is_open());
    assert!(fixture.changes().is_empty());

    // Choosing Feb 17 completes the valid 15..=17 range and enables Apply.
    fixture.click_day(feb17);
    assert!(
        apply_is_enabled(&mut fixture),
        "pointer: choosing Feb 17 after new start Feb 15 must enable Apply"
    );
    assert!(fixture.changes().is_empty());
    let ready_status = calendar_status_text(&mut fixture);
    assert!(
        mentions_date("en", &ready_status, feb15) && mentions_date("en", &ready_status, feb17),
        "pointer: status must describe the valid 15-17 range, got {ready_status:?}"
    );
    {
        let tree = fixture.a11y_snapshot();
        assert_eq!(
            day_cell_for(&tree, "en", feb15).unwrap().1.is_selected(),
            Some(true)
        );
        assert_eq!(
            day_cell_for(&tree, "en", feb16).unwrap().1.is_selected(),
            Some(true)
        );
        assert_eq!(
            day_cell_for(&tree, "en", feb17).unwrap().1.is_selected(),
            Some(true)
        );
        assert_eq!(
            day_cell_for(&tree, "en", feb7).unwrap().1.is_selected(),
            Some(false)
        );
    }

    // Apply commits 15..=17 once and closes the calendar.
    fixture.click("calendar/apply");
    let expected = range(feb15, feb17);
    assert_eq!(
        fixture.changes(),
        vec![Some(expected)],
        "pointer: Apply must commit 2028-02-15..=2028-02-17 exactly once"
    );
    assert_eq!(fixture.value(), Some(expected));
    assert!(!fixture.calendar_is_open());
}

#[gpui::test]
fn choice_after_refused_end_starts_new_range_by_keys(cx: &mut TestAppContext) {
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
    let (choose_end, blackout_reason) = fixture.visual.read(|cx| {
        (
            yard_i18n::t(cx, "yard_ui.date_picker_range_choose_end").to_string(),
            yard_i18n::t(cx, "yard_ui.date_picker_blackout").to_string(),
        )
    });

    fixture.open_calendar();
    assert!(active_day_matches(&fixture.a11y_snapshot(), "en", feb7));

    // Choose Feb 7 as start.
    fixture.key("enter");
    assert!(!apply_is_enabled(&mut fixture));
    let start_marker = {
        let tree = fixture.a11y_snapshot();
        let (_, cell) = day_cell_for(&tree, "en", feb7).expect("Feb 7 cell");
        assert_eq!(cell.is_selected(), Some(true));
        date_role_marker("en", feb7, cell.label().unwrap())
    };

    // Navigate right to Feb 11 (crossing disabled Feb 10) and press Enter -> refused.
    for _ in 0..4 {
        fixture.key("right");
    }
    assert!(active_day_matches(&fixture.a11y_snapshot(), "en", feb11));
    fixture.key("enter");
    assert!(!apply_is_enabled(&mut fixture));
    assert!(fixture.changes().is_empty());
    assert!(fixture.calendar_is_open());
    let refused_status = calendar_status_text(&mut fixture);
    assert!(
        refused_status.contains(&blackout_reason),
        "keys: refusing Feb 11 must announce blackout reason ({blackout_reason:?}), got {refused_status:?}"
    );

    // Navigate right to Feb 15 and press Enter -> Feb 15 becomes the new start (no refusal).
    for _ in 0..4 {
        fixture.key("right");
    }
    assert!(active_day_matches(&fixture.a11y_snapshot(), "en", feb15));
    fixture.key("enter");
    assert!(fixture.calendar_is_open());
    assert!(fixture.changes().is_empty());
    assert!(
        !apply_is_enabled(&mut fixture),
        "keys: choosing Feb 15 after refusal must leave draft as a start only with Apply disabled"
    );
    let after_restart_status = calendar_status_text(&mut fixture);
    assert!(
        !after_restart_status.contains(&blackout_reason),
        "keys: choosing Feb 15 after refusal must not refuse; got {after_restart_status:?}"
    );
    assert!(
        after_restart_status.contains(&choose_end),
        "keys: choosing Feb 15 after refusal must prompt to choose an end ({choose_end:?}), got {after_restart_status:?}"
    );
    {
        let tree = fixture.a11y_snapshot();
        let (_, feb7_cell) = day_cell_for(&tree, "en", feb7).expect("Feb 7 cell");
        let (_, feb15_cell) = day_cell_for(&tree, "en", feb15).expect("Feb 15 cell");
        assert_eq!(feb7_cell.is_selected(), Some(false));
        assert!(date_role_marker("en", feb7, feb7_cell.label().unwrap()).is_empty());
        assert_eq!(feb15_cell.is_selected(), Some(true));
        assert_eq!(
            date_role_marker("en", feb15, feb15_cell.label().unwrap()),
            start_marker
        );
    }

    // Navigate right to Feb 17 and press Enter -> valid 15..=17 range, Apply enables.
    fixture.key("right"); // Feb 16
    fixture.key("right"); // Feb 17
    assert!(active_day_matches(&fixture.a11y_snapshot(), "en", feb17));
    fixture.key("enter");
    assert!(
        apply_is_enabled(&mut fixture),
        "keys: choosing Feb 17 after new start Feb 15 must enable Apply"
    );
    assert!(fixture.changes().is_empty());

    // Tab to Apply and press Enter -> commits 15..=17 once.
    fixture.key("tab");
    {
        let tree = fixture.a11y_snapshot();
        let (apply_id, _) = apply_button(&tree).expect("enabled Apply");
        assert_eq!(
            focused_node(&tree).map(|(id, _)| id),
            Some(apply_id),
            "keys: Tab must move focus to enabled Apply"
        );
    }
    fixture.key("enter");
    let expected = range(feb15, feb17);
    assert_eq!(
        fixture.changes(),
        vec![Some(expected)],
        "keys: Apply must commit 2028-02-15..=2028-02-17 exactly once"
    );
    assert_eq!(fixture.value(), Some(expected));
    assert!(!fixture.calendar_is_open());
}
