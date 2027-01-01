//! Accessibility contract tests for `DatePicker` and its calendar
//! (`docs/src/development/date-pickers.md`, part A).

#[allow(dead_code)]
#[path = "support/date_picker.rs"]
mod support;

use chrono::Datelike;
use gpui::{
    TestAppContext,
    accesskit::{Action, ActionData, HasPopup, Invalid, Live, Role},
};
use support::{
    Fixture, PickerConfig, column_headers, day_cell_for, dialog_node, focused_node, grid_cells,
    grid_node, node_by_id, nodes_with_role, spin_buttons, status_nodes, ymd,
};
use yard_i18n::{
    DateLength, WeekdayLength, format_date_for, format_full_date_for, format_weekday_for,
    format_year_month_for, week_info_for,
};
use yard_ui::DateConstraints;

#[gpui::test]
fn trigger_and_non_modal_calendar_dialog_grid_headers_cells_and_focus_match_contract(
    cx: &mut TestAppContext,
) {
    let selected = ymd(2024, 2, 27);
    let today = ymd(2024, 2, 26);
    let blackout = ymd(2024, 2, 28);
    let weekend = ymd(2024, 3, 2);
    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            label: "Departure date".into(),
            value: Some(selected),
            today: Some(today),
            constraints: DateConstraints::new()
                .min(ymd(2024, 2, 23))
                .max(ymd(2024, 3, 5))
                .disabled_dates([blackout])
                .no_weekends(true),
            ..PickerConfig::default()
        },
    );

    // Closed trigger exposes label, formatted value, Dialog popup, and collapsed state.
    let closed = fixture.drawn_a11y_tree();
    assert!(
        dialog_node(&closed).is_none(),
        "calendar dialog must not exist while closed"
    );
    let (_, trigger) = nodes_with_role(&closed, Role::Button)
        .into_iter()
        .find(|(_, node)| node.has_popup() == Some(HasPopup::Dialog))
        .expect("picker must expose a Dialog-popup trigger button");
    assert!(
        trigger
            .label()
            .is_some_and(|label| label.contains("Departure date")),
        "trigger label must include picker label, got {:?}",
        trigger.label()
    );
    let expected_short = format_date_for("en", selected, DateLength::Short);
    assert_eq!(
        trigger.value(),
        Some(expected_short.as_str()),
        "trigger value must reflect formatted current date"
    );
    assert_eq!(trigger.is_expanded(), Some(false));

    // Open calendar: trigger is expanded and calendar is a named, non-modal Dialog.
    fixture.open_calendar();
    let open = fixture.drawn_a11y_tree();
    let (_, expanded_trigger) = nodes_with_role(&open, Role::Button)
        .into_iter()
        .find(|(_, node)| node.has_popup() == Some(HasPopup::Dialog))
        .expect("trigger button while open");
    assert_eq!(expanded_trigger.is_expanded(), Some(true));

    let (_, dialog) = dialog_node(&open).expect("open calendar must expose Role::Dialog");
    assert!(
        dialog.label().is_some_and(|label| !label.trim().is_empty()),
        "calendar dialog must be named"
    );
    assert!(
        !dialog.is_modal(),
        "calendar dialog must be non-modal (is_modal() == false)"
    );

    // Grid contains rows, 7 full-name weekday ColumnHeaders, and GridCells named by full date.
    let (_, grid) = grid_node(&open).expect("calendar must contain Role::Grid");
    assert!(!grid.children().is_empty());
    for &row_id in grid.children() {
        assert_eq!(
            node_by_id(&open, row_id).role(),
            Role::Row,
            "every direct child of the calendar grid must be Role::Row"
        );
    }

    let expected_headers: Vec<_> = week_info_for("en")
        .unwrap()
        .weekdays_in_order()
        .into_iter()
        .map(|day| format_weekday_for("en", day, WeekdayLength::Long).to_string())
        .collect();
    let headers: Vec<_> = column_headers(&open)
        .into_iter()
        .map(|(_, node)| node.label().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(
        headers, expected_headers,
        "column headers must expose full localized weekday names"
    );

    // Selected cell, today cell, blackout disabled cell, and focus on active day.
    let (selected_id, selected_cell) =
        day_cell_for(&open, "en", selected).expect("selected day GridCell");
    assert_eq!(selected_cell.role(), Role::GridCell);
    assert_eq!(selected_cell.is_selected(), Some(true));
    assert!(!selected_cell.is_disabled());
    assert_eq!(
        focused_node(&open).map(|(id, _)| id),
        Some(selected_id),
        "focus must be on the active day cell"
    );

    let (_, today_cell) = day_cell_for(&open, "en", today).expect("today GridCell");
    assert_eq!(today_cell.is_selected(), Some(false));
    assert!(
        today_cell
            .description()
            .is_some_and(|desc| !desc.trim().is_empty()),
        "today cell must expose a localized today description"
    );

    let (blackout_id, blackout_cell) =
        day_cell_for(&open, "en", blackout).expect("blackout GridCell");
    assert!(blackout_cell.is_disabled());
    assert_eq!(blackout_cell.is_selected(), Some(false));
    assert!(
        blackout_cell
            .description()
            .is_some_and(|desc| !desc.trim().is_empty()),
        "disabled day cell must expose its disabled reason"
    );

    // Moving right shifts tree.focus onto the disabled blackout cell.
    fixture.key("right");
    let moved = fixture.drawn_a11y_tree();
    let (moved_focus_id, moved_focus_node) = focused_node(&moved).expect("focused day cell");
    assert_eq!(moved_focus_id, blackout_id);
    assert_eq!(
        moved_focus_node.label(),
        Some(format_full_date_for("en", blackout).as_str())
    );
    assert!(moved_focus_node.is_disabled());

    // Advance to March and verify weekend cell is disabled with a reason.
    fixture.click("calendar/next-month");
    let march = fixture.drawn_a11y_tree();
    let (_, weekend_cell) = day_cell_for(&march, "en", weekend).expect("weekend GridCell");
    assert!(weekend_cell.is_disabled());
    assert!(
        weekend_cell
            .description()
            .is_some_and(|desc| !desc.trim().is_empty()),
        "weekend disabled cell must carry a disabled reason"
    );

    // Every rendered day cell in the grid has a non-empty full-date name.
    let cells = grid_cells(&march);
    assert!(cells.len() >= 28);
    for (_, cell) in cells {
        assert!(
            cell.label().is_some_and(|label| !label.trim().is_empty()),
            "every day GridCell must be named by its full date"
        );
    }
}

#[gpui::test]
fn segments_are_spin_buttons_with_bounds_and_increment_decrement_set_actions(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            value: Some(ymd(2024, 2, 27)),
            constraints: DateConstraints::new()
                .min(ymd(2024, 2, 1))
                .max(ymd(2024, 3, 31))
                .disabled_dates([ymd(2024, 2, 28)]),
            ..PickerConfig::default()
        },
    );

    // In en, segment order is Month (1..=12), Day (1..=31), Year (1..=9999).
    let tree = fixture.drawn_a11y_tree();
    let spins = spin_buttons(&tree);
    assert_eq!(spins.len(), 3, "date picker must expose 3 spin buttons");
    let expected = [
        (2., 1., 12., "month"),
        (27., 1., 31., "day"),
        (2024., 1., 9999., "year"),
    ];
    for ((_, node), (value, min, max, kind)) in spins.iter().zip(expected) {
        assert_eq!(node.role(), Role::SpinButton, "{kind}");
        assert!(
            node.label().is_some_and(|l| !l.trim().is_empty()),
            "{kind} spinbutton must have a label"
        );
        assert!(
            node.value().is_some_and(|v| !v.trim().is_empty()),
            "{kind} spinbutton must expose a string value"
        );
        assert_eq!(node.numeric_value(), Some(value), "{kind} numeric_value");
        assert_eq!(node.min_numeric_value(), Some(min), "{kind} min");
        assert!(
            node.max_numeric_value()
                .is_some_and(|actual| (28.0..=max).contains(&actual) || actual == max),
            "{kind} max must be bounded (expected <= {max}, got {:?})",
            node.max_numeric_value()
        );
        for action in [Action::Increment, Action::Decrement, Action::SetValue] {
            assert!(
                node.supports_action(action),
                "{kind} spinbutton must support {action:?}"
            );
        }
    }

    let (month_id, _) = spins[0];
    let (day_id, _) = spins[1];

    // Decrement day 27 -> 26 commits 2024-02-26.
    assert!(fixture.dispatch_a11y(day_id, Action::Decrement, None));
    assert_eq!(fixture.changes(), vec![Some(ymd(2024, 2, 26))]);

    // Increment month 2 -> 3 commits 2024-03-26.
    fixture.clear_changes();
    assert!(fixture.dispatch_a11y(month_id, Action::Increment, None));
    assert_eq!(fixture.changes(), vec![Some(ymd(2024, 3, 26))]);

    // SetValue with NumericValue sets day to 15 -> 2024-03-15.
    fixture.clear_changes();
    assert!(fixture.dispatch_a11y(
        day_id,
        Action::SetValue,
        Some(ActionData::NumericValue(15.)),
    ));
    assert_eq!(fixture.changes(), vec![Some(ymd(2024, 3, 15))]);

    // SetValue with string Value sets month to "2" -> 2024-02-15.
    fixture.clear_changes();
    assert!(fixture.dispatch_a11y(
        month_id,
        Action::SetValue,
        Some(ActionData::Value("2".into())),
    ));
    assert_eq!(fixture.changes(), vec![Some(ymd(2024, 2, 15))]);

    // Shared validation: setting day to disabled blackout date (28) refuses commit.
    fixture.clear_changes();
    fixture.dispatch_a11y(
        day_id,
        Action::SetValue,
        Some(ActionData::NumericValue(28.)),
    );
    assert!(
        fixture.changes().is_empty(),
        "accessible SetValue to disabled date must be refused"
    );
    assert_eq!(fixture.value(), Some(ymd(2024, 2, 15)));
}

#[gpui::test]
fn polite_status_announces_first_keyboard_hint_and_month_changes_as_both_name_and_value(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            value: Some(ymd(2024, 2, 27)),
            ..PickerConfig::default()
        },
    );
    fixture.open_calendar();

    let first_tree = fixture.drawn_a11y_tree();
    let statuses = status_nodes(&first_tree);
    assert!(
        !statuses.is_empty(),
        "open calendar must expose a polite Role::Status node"
    );
    let (_, initial_status) = statuses[0];
    assert_eq!(initial_status.live(), Some(Live::Polite));
    let initial_label = initial_status
        .label()
        .expect("polite status must expose name (label)");
    let initial_value = initial_status
        .value()
        .expect("polite status must expose value");
    assert!(
        !initial_label.trim().is_empty(),
        "first entry polite status must announce keyboard guidance"
    );
    assert_eq!(
        initial_label, initial_value,
        "polite status must expose identical text as both name and value"
    );

    // Navigating to the next month updates the polite status to announce the new month.
    fixture.key("pagedown");
    let march_tree = fixture.drawn_a11y_tree();
    let (_, march_status) = status_nodes(&march_tree)
        .into_iter()
        .next()
        .expect("polite status after month change");
    assert_eq!(march_status.live(), Some(Live::Polite));
    let march_label = march_status.label().expect("month status name");
    let march_value = march_status.value().expect("month status value");
    assert_eq!(
        march_label, march_value,
        "month announcement must match in both name and value"
    );
    let expected_march = format_year_month_for("en", 2024, 3);
    assert!(
        march_label.contains(expected_march.as_str()),
        "polite status must announce new month {expected_march:?}, got {march_label:?}"
    );
    assert_ne!(
        march_label, initial_label,
        "polite status text must change when moving to a new month"
    );
}

#[gpui::test]
fn accessible_day_click_commits_and_returns_focus_to_picker(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            value: Some(ymd(2024, 2, 27)),
            ..PickerConfig::default()
        },
    );
    fixture.open_calendar();
    let tree = fixture.drawn_a11y_tree();
    let (target_id, _) = day_cell_for(&tree, "en", ymd(2024, 2, 29)).expect("target GridCell");
    assert!(fixture.dispatch_a11y(target_id, Action::Click, None));
    assert_eq!(fixture.changes(), vec![Some(ymd(2024, 2, 29))]);
    assert!(
        !fixture.calendar_is_open(),
        "accessible Click on an enabled day must close the calendar"
    );
    let returned = fixture.focused().expect("focus returned after a11y commit");
    assert_ne!(returned, fixture.before);
    assert_ne!(returned, fixture.after);
}

#[gpui::test]
fn refused_segment_keeps_focus_exposes_reason_description_and_announces_politely_once(
    cx: &mut TestAppContext,
) {
    for help in [None, Some("Enter your travel date")] {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: Some(ymd(2024, 2, 28)),
                help: help.map(Into::into),
                ..PickerConfig::default()
            },
        );
        let impossible_msg = fixture
            .visual
            .read(|cx| yard_i18n::t(cx, "yard_ui.date_picker_impossible").to_string());

        fixture.click("segment/day");
        let day_focus = fixture.focused().expect("day segment focused");
        let before = fixture.drawn_a11y_tree();
        let (_, before_day) = focused_node(&before).expect("focused day spinbutton before edit");
        assert_eq!(before_day.role(), Role::SpinButton);
        assert_eq!(before_day.invalid(), None);
        assert!(
            status_nodes(&before)
                .into_iter()
                .all(|(_, node)| node.label() != Some(impossible_msg.as_str())),
            "help={help:?}: no refusal announcement should exist before entering Feb 30"
        );
        if let Some(help_text) = help {
            assert!(
                before_day
                    .description()
                    .is_some_and(|desc| desc.contains(help_text)),
                "resting segment should associate help text {help_text:?}, got {:?}",
                before_day.description()
            );
        }

        // Type February 30 and press Enter: refused, focus stays on Day segment.
        fixture.type_text("30");
        fixture.key("enter");
        assert!(
            fixture.changes().is_empty(),
            "help={help:?}: February 30 must be refused without emitting on_change"
        );
        assert_eq!(
            fixture.focused(),
            Some(day_focus.clone()),
            "help={help:?}: refused segment must retain real window focus"
        );

        let after = fixture.drawn_a11y_tree();
        let (_, focused_day) = focused_node(&after).expect("focused day spinbutton after refusal");
        assert_eq!(focused_day.role(), Role::SpinButton);
        assert_eq!(
            focused_day.label(),
            Some("Day"),
            "help={help:?}: rendered a11y focus must remain on the Day spin button"
        );
        assert_eq!(
            focused_day.invalid(),
            Some(Invalid::True),
            "help={help:?}: refused segment must be marked invalid"
        );
        let desc = focused_day
            .description()
            .expect("refused segment must carry accessible description");
        assert!(
            desc.contains(impossible_msg.as_str()),
            "help={help:?}: refused segment description must carry reason {impossible_msg:?}, got {desc:?}"
        );
        if let Some(help_text) = help {
            assert!(
                desc.contains(help_text),
                "help={help:?}: refused segment description should also keep help {help_text:?}, got {desc:?}"
            );
        }

        // Exactly one polite announcement carries the refusal as both name and value.
        let polite_announcements: Vec<_> = status_nodes(&after)
            .into_iter()
            .filter(|(_, node)| node.live() == Some(Live::Polite))
            .collect();
        assert_eq!(
            polite_announcements.len(),
            1,
            "help={help:?}: refused segment must emit exactly one polite status announcement, got {}",
            polite_announcements.len()
        );
        let (_, status) = polite_announcements[0];
        assert_eq!(status.label(), Some(impossible_msg.as_str()));
        assert_eq!(status.value(), Some(impossible_msg.as_str()));

        // Redrawing does not duplicate the polite announcement.
        fixture.step_frames(2);
        let redrawn = fixture.drawn_a11y_tree();
        let polite_after_redraw: Vec<_> = status_nodes(&redrawn)
            .into_iter()
            .filter(|(_, node)| node.live() == Some(Live::Polite))
            .collect();
        assert_eq!(
            polite_after_redraw.len(),
            1,
            "help={help:?}: redrawing must not duplicate the polite announcement"
        );

        // Escape cancels the invalid draft and clears the refusal status and invalid state.
        fixture.key("escape");
        let cleared = fixture.drawn_a11y_tree();
        let (_, cleared_day) = focused_node(&cleared).expect("day segment after escape");
        assert_eq!(cleared_day.invalid(), None);
        assert!(
            cleared_day
                .description()
                .is_none_or(|d| !d.contains(impossible_msg.as_str())),
            "help={help:?}: Escape must clear refusal from segment description"
        );
        assert!(
            status_nodes(&cleared).is_empty(),
            "help={help:?}: Escape must remove the polite refusal status"
        );
    }
}

#[gpui::test]
fn rendered_tree_tracks_real_focus_routes_actions_and_sets_grid_indexes_including_january_0001(
    cx: &mut TestAppContext,
) {
    // 1. Rendered tree reflects real window focus (never hardcoded model focus) and rendered actions.
    {
        let mut app = cx.new_app();
        let selected = ymd(2024, 2, 27);
        let blackout = ymd(2024, 2, 28);
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: Some(selected),
                constraints: DateConstraints::new()
                    .min(ymd(2024, 2, 1))
                    .max(ymd(2024, 3, 31))
                    .disabled_dates([blackout]),
                ..PickerConfig::default()
            },
        );

        // When focus is outside the picker (on `before`), the rendered tree must not claim
        // a segment or trigger is focused.
        fixture.focus_before();
        let unfocused = fixture.drawn_a11y_tree();
        assert!(
            !matches!(
                focused_node(&unfocused).map(|(_, n)| n.role()),
                Some(Role::SpinButton | Role::Button | Role::GridCell)
            ),
            "unfocused picker must not report an inner control as focused: {:?}",
            focused_node(&unfocused).map(|(_, n)| (n.role(), n.label()))
        );

        // Stepping across segments updates both real FocusHandle and rendered tree focus.
        fixture.click("segment/month");
        let month_focus = fixture.focused().expect("month focus handle");
        let month_tree = fixture.drawn_a11y_tree();
        let (_, month_node) = focused_node(&month_tree).expect("month a11y focus");
        assert_eq!(month_node.role(), Role::SpinButton);
        assert_eq!(month_node.label(), Some("Month"));
        assert!(
            month_node.bounds().is_some(),
            "rendered a11y nodes must include mounted layout bounds"
        );

        fixture.key("right");
        let day_focus = fixture.focused().expect("day focus handle");
        assert_ne!(day_focus, month_focus);
        let day_tree = fixture.drawn_a11y_tree();
        assert_eq!(
            focused_node(&day_tree).and_then(|(_, n)| n.label()),
            Some("Day")
        );

        // Open calendar via the trigger's rendered accessibility Click action.
        let (trigger_id, _) = nodes_with_role(&day_tree, Role::Button)
            .into_iter()
            .find(|(_, node)| node.has_popup() == Some(HasPopup::Dialog))
            .expect("trigger button in rendered tree");
        assert!(
            fixture.dispatch_a11y(trigger_id, Action::Click, None),
            "trigger must handle rendered a11y Click action"
        );
        assert!(
            fixture.calendar_is_open(),
            "trigger a11y Click must open the calendar"
        );

        // Open calendar has real focus on the active day cell, with real bounds.
        let day27_focus = fixture.focused().expect("active day focus handle");
        let open_tree = fixture.drawn_a11y_tree();
        let (day27_id, day27_node) = day_cell_for(&open_tree, "en", selected).expect("Feb 27 cell");
        assert_eq!(focused_node(&open_tree).map(|(id, _)| id), Some(day27_id));
        assert!(day27_node.bounds().is_some());

        // Arrow navigation moves real GPUI focus to a distinct FocusHandle on the next day.
        fixture.key("right");
        let day28_focus = fixture.focused().expect("next day focus handle");
        assert_ne!(
            day28_focus, day27_focus,
            "arrow navigation must move real GPUI focus to the next day cell"
        );
        let moved_tree = fixture.drawn_a11y_tree();
        let (day28_id, day28_node) =
            day_cell_for(&moved_tree, "en", blackout).expect("Feb 28 cell");
        assert_eq!(focused_node(&moved_tree).map(|(id, _)| id), Some(day28_id));
        assert!(day28_node.is_disabled());
        assert!(
            !day28_node.supports_action(Action::Click),
            "disabled day cell must not advertise Action::Click"
        );
        assert!(
            !fixture.dispatch_a11y(day28_id, Action::Click, None),
            "rendered a11y Click on disabled day must not be handled"
        );
        assert!(fixture.changes().is_empty());

        // Moving real window focus outside the calendar (before redraw closes the overlay)
        // must immediately stop the rendered snapshot from claiming a day cell is focused.
        let before_handle = fixture.before.clone();
        fixture
            .visual
            .update(|window, cx| window.focus(&before_handle, cx));
        let stolen_focus_tree = fixture.drawn_a11y_tree();
        assert_ne!(
            focused_node(&stolen_focus_tree).map(|(_, node)| node.role()),
            Some(Role::GridCell),
            "rendered a11y snapshot must reflect real window focus, not calendar.active"
        );

        // Reopen and exercise rendered actions on month arrows, day cell, and Clear button.
        fixture.step_frames(2);
        fixture.open_calendar();
        let cal_tree = fixture.drawn_a11y_tree();
        let (prev_id, prev_node) = nodes_with_role(&cal_tree, Role::Button)
            .into_iter()
            .find(|(_, node)| node.label() == Some("Previous month"))
            .expect("prev-month button");
        let (next_id, next_node) = nodes_with_role(&cal_tree, Role::Button)
            .into_iter()
            .find(|(_, node)| node.label() == Some("Next month"))
            .expect("next-month button");
        assert!(prev_node.is_disabled());
        assert!(!next_node.is_disabled());
        assert!(!fixture.dispatch_a11y(prev_id, Action::Click, None));
        assert!(fixture.dispatch_a11y(next_id, Action::Click, None));

        let march_tree = fixture.drawn_a11y_tree();
        let (mar5_id, _) = day_cell_for(&march_tree, "en", ymd(2024, 3, 5)).expect("Mar 5 cell");
        assert!(fixture.dispatch_a11y(mar5_id, Action::Click, None));
        assert_eq!(fixture.changes(), vec![Some(ymd(2024, 3, 5))]);
        assert!(!fixture.calendar_is_open());

        fixture.clear_changes();
        let closed_tree = fixture.drawn_a11y_tree();
        let (clear_id, _) = nodes_with_role(&closed_tree, Role::Button)
            .into_iter()
            .find(|(_, node)| node.label() == Some("Clear"))
            .expect("Clear button in rendered tree");
        assert!(fixture.dispatch_a11y(clear_id, Action::Click, None));
        assert_eq!(fixture.changes(), vec![None]);
        assert_eq!(fixture.value(), None);
    }

    // 2. Row and column indexes across the grid, including January 0001 in English (blank first cell).
    {
        let mut app = cx.new_app();
        let jan1 = ymd(1, 1, 1); // Monday in Gregorian calendar; Sunday col 0 is blank in en.
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: Some(jan1),
                ..PickerConfig::default()
            },
        );
        fixture.open_calendar();

        let tree = fixture.drawn_a11y_tree();
        let (_, grid) = grid_node(&tree).expect("calendar grid");
        assert_eq!(
            grid.row_count(),
            Some(7),
            "grid must expose 1 header + 6 week rows"
        );
        assert_eq!(
            grid.column_count(),
            Some(7),
            "grid must expose 7 weekday columns"
        );
        assert_eq!(grid.children().len(), 7);

        // Header row: row_index 0, columns 0..7.
        let header_row = node_by_id(&tree, grid.children()[0]);
        assert_eq!(header_row.role(), Role::Row);
        assert_eq!(header_row.row_index(), Some(0));
        let headers = column_headers(&tree);
        assert_eq!(headers.len(), 7);
        for (col, (_, header)) in headers.iter().enumerate() {
            assert_eq!(
                header.column_index(),
                Some(col),
                "column header {col} ({:?}) must expose column_index {col}",
                header.label()
            );
        }
        assert_eq!(headers[0].1.label(), Some("Sunday"));
        assert_eq!(headers[1].1.label(), Some("Monday"));

        // Week rows: row_index 1..=6.
        for (week_idx, &row_id) in grid.children().iter().skip(1).enumerate() {
            let row = node_by_id(&tree, row_id);
            assert_eq!(row.role(), Role::Row);
            assert_eq!(row.row_index(), Some(week_idx + 1));
        }

        // January 1, 0001 (Monday) must sit at row 1, column 1 (skipping blank Sunday column 0).
        let (_, jan1_cell) = day_cell_for(&tree, "en", jan1).expect("0001-01-01 cell");
        assert_eq!(jan1_cell.row_index(), Some(1));
        assert_eq!(
            jan1_cell.column_index(),
            Some(1),
            "Monday 0001-01-01 in English must have column_index 1 after the blank Sunday cell"
        );

        let (_, jan2_cell) = day_cell_for(&tree, "en", ymd(1, 1, 2)).expect("0001-01-02 cell");
        assert_eq!(jan2_cell.row_index(), Some(1));
        assert_eq!(jan2_cell.column_index(), Some(2));

        let (_, jan6_cell) = day_cell_for(&tree, "en", ymd(1, 1, 6)).expect("0001-01-06 cell");
        assert_eq!(jan6_cell.row_index(), Some(1));
        assert_eq!(jan6_cell.column_index(), Some(6));

        let (_, jan7_cell) = day_cell_for(&tree, "en", ymd(1, 1, 7)).expect("0001-01-07 cell");
        assert_eq!(jan7_cell.row_index(), Some(2));
        assert_eq!(
            jan7_cell.column_index(),
            Some(0),
            "Sunday 0001-01-07 in English must start week row 2 at column_index 0"
        );

        // Every cell across the month aligns its column_index with its Sunday-first weekday offset.
        for day in 1..=31 {
            let date = ymd(1, 1, day);
            let expected_col = date.weekday().num_days_from_sunday() as usize;
            let expected_row = (day as usize) / 7 + 1;
            let (_, cell) = day_cell_for(&tree, "en", date)
                .unwrap_or_else(|| panic!("missing cell for {date}"));
            assert_eq!(cell.row_index(), Some(expected_row), "{date} row_index");
            assert_eq!(
                cell.column_index(),
                Some(expected_col),
                "{date} column_index"
            );
        }

        // Visual alignment matches the accessibility column index: Jan 1 sits under Monday (col 1).
        let sun_header = fixture.bounds(&fixture.selector("calendar/weekday/0"));
        let mon_header = fixture.bounds(&fixture.selector("calendar/weekday/1"));
        let jan1_bounds = fixture.bounds(&fixture.day_selector(jan1));
        assert!(
            (f32::from(jan1_bounds.left()) - f32::from(mon_header.left())).abs() <= 1.0
                && jan1_bounds.left() > sun_header.left(),
            "0001-01-01 ({jan1_bounds:?}) must align visually under Monday ({mon_header:?}), after Sunday ({sun_header:?})"
        );
    }
}
