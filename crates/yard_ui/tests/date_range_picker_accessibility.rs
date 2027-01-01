//! Accessibility contract tests for `DateRangePicker`
//! (`docs/src/development/date-pickers.md`, part C).

use support::a11y;
#[allow(dead_code)]
#[path = "support/date_range_picker.rs"]
mod support;

use chrono::Datelike;
use gpui::{
    Context, IntoElement, Render, TestAppContext, VisualTestContext, Window,
    accesskit::{Action, HasPopup, Invalid, Live, Node, Role, Toggled},
    px, size,
};
use support::{
    Fixture, RangePickerConfig, active_day_matches, apply_button, button_by_label_fragment,
    column_headers, date_role_marker, day_cell_for, dialog_node, focused_node, grid_cells,
    grid_node, mentions_date, node_by_id, nodes_with_role, range, status_nodes, ymd,
};
use yard_i18n::{
    WeekdayLength, format_full_date_for, format_weekday_for, format_year_month_for, week_info_for,
};
use yard_ui::{
    Button, ButtonStyle, DateConstraints,
    feedback::{Callout, Severity},
};

#[derive(Clone, Debug, PartialEq, Eq)]
struct CellA11yState {
    selected: Option<bool>,
    toggled: Option<Toggled>,
    value: Option<String>,
}

fn cell_a11y_state(node: &Node) -> CellA11yState {
    CellA11yState {
        selected: node.is_selected(),
        toggled: node.toggled(),
        value: node.value().map(str::to_owned),
    }
}

fn polite_status_text(fixture: &mut Fixture) -> String {
    let tree = fixture.drawn_a11y_tree();
    let (_, status) = status_nodes(&tree)
        .into_iter()
        .next()
        .expect("open range calendar must expose a polite Role::Status node");
    assert_eq!(status.live(), Some(Live::Polite));
    let label = status
        .label()
        .expect("polite status must expose name (label)");
    let value = status.value().expect("polite status must expose value");
    assert_eq!(
        label, value,
        "polite status must expose identical text as both name and value"
    );
    assert!(!label.trim().is_empty(), "polite status must be non-empty");
    label.to_owned()
}

#[gpui::test]
fn trigger_dialog_grid_headers_and_range_cell_states_and_names_match_contract(
    cx: &mut TestAppContext,
) {
    let start = ymd(2024, 2, 12);
    let interior = ymd(2024, 2, 13);
    let end = ymd(2024, 2, 15);
    let outside = ymd(2024, 2, 8);
    let today = ymd(2024, 2, 9);
    let blackout = ymd(2024, 2, 16);
    let weekend = ymd(2024, 2, 17);

    let mut fixture = Fixture::open(
        cx,
        RangePickerConfig {
            label: "Report period".into(),
            value: Some(range(start, end)),
            today: Some(today),
            constraints: DateConstraints::new()
                .min(ymd(2024, 2, 1))
                .max(ymd(2024, 3, 10))
                .disabled_dates([blackout])
                .no_weekends(true),
            ..RangePickerConfig::default()
        },
    );

    // Closed trigger exposes label, formatted range value, Dialog popup, and collapsed state.
    let closed = fixture.drawn_a11y_tree();
    assert!(
        dialog_node(&closed).is_none(),
        "calendar dialog must not exist while closed"
    );
    let (_, trigger) = nodes_with_role(&closed, Role::Button)
        .into_iter()
        .find(|(_, node)| node.has_popup() == Some(HasPopup::Dialog))
        .expect("range picker must expose a Dialog-popup trigger button");
    assert!(
        trigger
            .label()
            .is_some_and(|label| label.contains("Report period")),
        "trigger label must include picker label, got {:?}",
        trigger.label()
    );
    let trigger_value = trigger
        .value()
        .expect("trigger value must reflect formatted current range");
    assert!(
        mentions_date("en", trigger_value, start) && mentions_date("en", trigger_value, end),
        "trigger value must include formatted start and end dates, got {trigger_value:?}"
    );
    assert_eq!(trigger.is_expanded(), Some(false));

    // Open calendar: trigger is expanded, dialog is named & non-modal, grid has rows & full weekday headers.
    fixture.open_calendar();
    let open = fixture.drawn_a11y_tree();
    let (_, expanded_trigger) = nodes_with_role(&open, Role::Button)
        .into_iter()
        .find(|(_, node)| node.has_popup() == Some(HasPopup::Dialog))
        .expect("trigger button while open");
    assert_eq!(expanded_trigger.is_expanded(), Some(true));

    let (_, dialog) = dialog_node(&open).expect("open range calendar must expose Role::Dialog");
    assert!(
        dialog.label().is_some_and(|label| !label.trim().is_empty()),
        "range calendar dialog must be named"
    );
    assert!(
        !dialog.is_modal(),
        "range calendar dialog must be non-modal (is_modal() == false)"
    );

    let (_, grid) = grid_node(&open).expect("range calendar must contain Role::Grid");
    assert_eq!(grid.row_count(), Some(7));
    assert_eq!(grid.column_count(), Some(7));
    for &row_id in grid.children() {
        assert_eq!(node_by_id(&open, row_id).role(), Role::Row);
    }

    let expected_headers: Vec<_> = week_info_for("en")
        .unwrap()
        .weekdays_in_order()
        .into_iter()
        .map(|day| format_weekday_for("en", day, WeekdayLength::Long).to_string())
        .collect();
    let headers: Vec<_> = column_headers(&open)
        .into_iter()
        .enumerate()
        .map(|(col, (_, node))| {
            assert_eq!(node.column_index(), Some(col));
            node.label().unwrap_or_default().to_owned()
        })
        .collect();
    assert_eq!(
        headers, expected_headers,
        "column headers must expose full localized weekday names"
    );

    // Focus opens on the range's start date.
    let (start_id, start_cell) = day_cell_for(&open, "en", start).expect("start GridCell");
    assert_eq!(
        focused_node(&open).map(|(id, _)| id),
        Some(start_id),
        "focus must be on the active day (range start)"
    );

    // Range ends and interior cells have distinct accessible names and states.
    let (_, interior_cell) = day_cell_for(&open, "en", interior).expect("interior GridCell");
    let (_, end_cell) = day_cell_for(&open, "en", end).expect("end GridCell");
    let (_, outside_cell) = day_cell_for(&open, "en", outside).expect("outside GridCell");

    let start_label = start_cell.label().expect("start label");
    let interior_label = interior_cell.label().expect("interior label");
    let end_label = end_cell.label().expect("end label");
    let outside_label = outside_cell.label().expect("outside label");

    assert!(start_label.contains(format_full_date_for("en", start).as_str()));
    assert!(interior_label.contains(format_full_date_for("en", interior).as_str()));
    assert!(end_label.contains(format_full_date_for("en", end).as_str()));
    assert_eq!(outside_label, format_full_date_for("en", outside).as_str());

    let start_marker = date_role_marker("en", start, start_label);
    let interior_marker = date_role_marker("en", interior, interior_label);
    let end_marker = date_role_marker("en", end, end_label);
    let outside_marker = date_role_marker("en", outside, outside_label);

    assert!(
        outside_marker.is_empty(),
        "outside day should have no range role marker, got {outside_marker:?}"
    );
    assert!(
        !start_marker.is_empty(),
        "range start cell must distinguish itself in its accessible name: {start_label:?}"
    );
    assert!(
        !end_marker.is_empty(),
        "range end cell must distinguish itself in its accessible name: {end_label:?}"
    );
    assert!(
        !interior_marker.is_empty(),
        "range interior cell must distinguish itself in its accessible name: {interior_label:?}"
    );
    assert_ne!(
        start_marker, end_marker,
        "start and end cells must have distinct range role names: start={start_label:?}, end={end_label:?}"
    );
    assert_ne!(
        start_marker, interior_marker,
        "start and interior cells must have distinct range role names: start={start_label:?}, interior={interior_label:?}"
    );
    assert_ne!(
        end_marker, interior_marker,
        "end and interior cells must have distinct range role names: end={end_label:?}, interior={interior_label:?}"
    );

    assert_eq!(start_cell.is_selected(), Some(true));
    assert_eq!(end_cell.is_selected(), Some(true));
    assert_eq!(outside_cell.is_selected(), Some(false));

    let start_state = cell_a11y_state(start_cell);
    let end_state = cell_a11y_state(end_cell);
    let interior_state = cell_a11y_state(interior_cell);
    let outside_state = cell_a11y_state(outside_cell);
    assert_ne!(
        interior_state, outside_state,
        "interior cell must expose an accessible state distinct from an outside day: interior={interior_state:?}, outside={outside_state:?}"
    );
    assert_ne!(
        interior_state, start_state,
        "interior cell must expose an accessible state distinct from range start: interior={interior_state:?}, start={start_state:?}"
    );
    assert_ne!(
        interior_state, end_state,
        "interior cell must expose an accessible state distinct from range end: interior={interior_state:?}, end={end_state:?}"
    );

    // Today, blackout, and weekend cells carry descriptions; disabled cells refuse Action::Click.
    let (_, today_cell) = day_cell_for(&open, "en", today).expect("today cell");
    assert!(
        today_cell
            .description()
            .is_some_and(|desc| !desc.trim().is_empty()),
        "today cell must expose a localized today description"
    );

    let (blackout_id, blackout_cell) = day_cell_for(&open, "en", blackout).expect("blackout cell");
    assert!(blackout_cell.is_disabled());
    assert!(
        blackout_cell
            .description()
            .is_some_and(|desc| !desc.trim().is_empty()),
        "blackout cell must expose its disabled reason"
    );
    assert!(
        !blackout_cell.supports_action(Action::Click),
        "disabled day cell must not advertise Action::Click"
    );
    assert!(!fixture.dispatch_a11y(blackout_id, Action::Click, None));

    let (_, weekend_cell) = day_cell_for(&open, "en", weekend).expect("weekend cell");
    assert!(weekend_cell.is_disabled());
    assert!(
        weekend_cell
            .description()
            .is_some_and(|desc| !desc.trim().is_empty()),
        "weekend cell must expose its disabled reason"
    );

    // Every rendered day cell has non-empty label and valid column index.
    let cells = grid_cells(&open);
    assert!(cells.len() >= 28);
    for (_, cell) in cells {
        assert!(cell.label().is_some_and(|l| !l.trim().is_empty()));
        assert!(cell.row_index().is_some_and(|row| (1..=6).contains(&row)));
        assert!(cell.column_index().is_some_and(|col| col < 7));
    }

    // One-day range: single selected cell is selected and distinct from outside cells.
    fixture.click_day(ymd(2024, 2, 12));
    fixture.click_day(ymd(2024, 2, 12));
    let one_day_tree = fixture.drawn_a11y_tree();
    let (_, one_day_cell) = day_cell_for(&one_day_tree, "en", ymd(2024, 2, 12)).expect("one-day");
    assert_eq!(one_day_cell.is_selected(), Some(true));
    assert!(
        !date_role_marker("en", ymd(2024, 2, 12), one_day_cell.label().unwrap()).is_empty(),
        "one-day selected range cell must distinguish itself in its accessible name"
    );
}

#[gpui::test]
fn polite_status_states_range_progress_chosen_span_month_changes_and_refusals(
    cx: &mut TestAppContext,
) {
    let blackout = ymd(2024, 2, 14);
    let mut fixture = Fixture::open(
        cx,
        RangePickerConfig {
            value: None,
            today: Some(ymd(2024, 2, 12)),
            constraints: DateConstraints::new()
                .min(ymd(2024, 2, 1))
                .max(ymd(2024, 3, 31))
                .disabled_dates([blackout])
                .no_weekends(true),
            ..RangePickerConfig::default()
        },
    );

    // 1. Initial open announces keyboard/range guidance politely as both name and value.
    fixture.open_calendar();
    let initial_status = polite_status_text(&mut fixture);

    // 2. Navigating to the next month announces the new month politely.
    fixture.key("pagedown");
    let march_status = polite_status_text(&mut fixture);
    let expected_march = format_year_month_for("en", 2024, 3);
    assert!(
        march_status.contains(expected_march.as_str()),
        "polite status must announce new month {expected_march:?}, got {march_status:?}"
    );
    assert_ne!(march_status, initial_status);

    // Return to February 2024.
    fixture.key("pageup");

    // 3. First choice (start = Feb 12): polite status asks the user to choose the end.
    fixture.click_day(ymd(2024, 2, 12));
    let choose_end_status = polite_status_text(&mut fixture);
    assert_ne!(choose_end_status, initial_status);
    assert!(
        choose_end_status.to_lowercase().contains("end"),
        "polite status after first choice must state progress to choose the end, got {choose_end_status:?}"
    );

    // 4. Blocked end crossing blackout Feb 14 (Feb 15): polite status announces blackout refusal.
    fixture.click_day(ymd(2024, 2, 15));
    let blackout_refusal_status = polite_status_text(&mut fixture);
    assert_ne!(
        blackout_refusal_status, choose_end_status,
        "polite status must announce blackout refusal"
    );

    // 5. Restart on Feb 12 and choose Feb 13 as the end. Polite status states the chosen span.
    fixture.click_day(ymd(2024, 2, 12));
    assert_eq!(polite_status_text(&mut fixture), choose_end_status);
    fixture.click_day(ymd(2024, 2, 13));
    let chosen_span_status = polite_status_text(&mut fixture);
    assert_ne!(chosen_span_status, choose_end_status);
    assert_ne!(chosen_span_status, blackout_refusal_status);
    assert!(
        mentions_date("en", &chosen_span_status, ymd(2024, 2, 12))
            && mentions_date("en", &chosen_span_status, ymd(2024, 2, 13)),
        "polite status must state the chosen span (Feb 12 and Feb 13), got {chosen_span_status:?}"
    );

    // 6. Blocked end crossing excluded weekend (Fri Feb 16 ..= Mon Feb 19): distinct refusal reason.
    fixture.key("escape");
    fixture.open_calendar();
    fixture.click_day(ymd(2024, 2, 16));
    let fri_choose_end = polite_status_text(&mut fixture);
    assert!(fri_choose_end.to_lowercase().contains("end"));
    fixture.click_day(ymd(2024, 2, 19));
    let weekend_refusal_status = polite_status_text(&mut fixture);
    assert_ne!(weekend_refusal_status, fri_choose_end);
    assert_ne!(
        weekend_refusal_status, blackout_refusal_status,
        "weekend refusal status must differ from blackout refusal status"
    );

    // 7. Restart and choose Fri Feb 16 twice. Polite status states the chosen date.
    fixture.click_day(ymd(2024, 2, 16));
    assert_eq!(polite_status_text(&mut fixture), fri_choose_end);
    fixture.click_day(ymd(2024, 2, 16));
    let one_day_status = polite_status_text(&mut fixture);
    assert!(
        mentions_date("en", &one_day_status, ymd(2024, 2, 16)),
        "polite status for one-day range must state the chosen date, got {one_day_status:?}"
    );
}

#[gpui::test]
fn apply_button_exposes_enabled_state_and_commits_via_accessibility_with_focus_return(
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

    // Open calendar via trigger's rendered a11y Click action.
    let closed = fixture.drawn_a11y_tree();
    let (trigger_id, _) = nodes_with_role(&closed, Role::Button)
        .into_iter()
        .find(|(_, node)| node.has_popup() == Some(HasPopup::Dialog))
        .expect("trigger button");
    assert!(fixture.dispatch_a11y(trigger_id, Action::Click, None));
    assert!(fixture.calendar_is_open());

    // Initially empty: Apply is disabled and refuses a11y Click.
    let tree = fixture.drawn_a11y_tree();
    let (apply_id, apply_node) = apply_button(&tree).expect("Apply button");
    assert!(apply_node.is_disabled(), "Apply must start disabled");
    assert!(
        !apply_node.supports_action(Action::Click),
        "disabled Apply must not advertise Action::Click"
    );
    assert!(!fixture.dispatch_a11y(apply_id, Action::Click, None));
    assert!(fixture.changes().is_empty());

    // Choose start (Feb 15) via a11y Click: Apply remains disabled with no Click action.
    let (feb15_id, _) = day_cell_for(&tree, "en", ymd(2024, 2, 15)).expect("Feb 15 cell");
    assert!(fixture.dispatch_a11y(feb15_id, Action::Click, None));
    let after_start = fixture.drawn_a11y_tree();
    let (_, apply_after_start) = apply_button(&after_start).expect("Apply after start");
    assert!(
        apply_after_start.is_disabled(),
        "Apply must remain disabled with only start chosen"
    );
    assert!(
        !apply_after_start.supports_action(Action::Click),
        "disabled Apply with only start chosen must not advertise Action::Click"
    );

    // Choose earlier day (Feb 12) via a11y Click -> restarts start = Feb 12; Apply remains disabled.
    let (feb12_id, _) = day_cell_for(&after_start, "en", ymd(2024, 2, 12)).expect("Feb 12 cell");
    assert!(fixture.dispatch_a11y(feb12_id, Action::Click, None));
    let after_restart = fixture.drawn_a11y_tree();
    let (_, apply_after_restart) = apply_button(&after_restart).expect("Apply after restart");
    assert!(
        apply_after_restart.is_disabled(),
        "Apply must remain disabled after restarting on an earlier day"
    );
    assert!(
        !apply_after_restart.supports_action(Action::Click),
        "disabled Apply after restart must not advertise Action::Click"
    );

    // Choose blocked end (Feb 15, crosses blackout Feb 14) -> Apply remains disabled.
    let (feb15_id, _) = day_cell_for(&after_restart, "en", ymd(2024, 2, 15)).expect("Feb 15 cell");
    assert!(fixture.dispatch_a11y(feb15_id, Action::Click, None));
    let after_refuse = fixture.drawn_a11y_tree();
    let (apply_id, apply_refused) = apply_button(&after_refuse).expect("Apply after refusal");
    assert!(apply_refused.is_disabled());
    assert!(
        !apply_refused.supports_action(Action::Click),
        "disabled Apply after refusal must not advertise Action::Click"
    );
    assert!(!fixture.dispatch_a11y(apply_id, Action::Click, None));
    assert!(fixture.changes().is_empty());

    // Restart on Feb 12. Choosing Feb 13 as the end then enables Apply.
    let (feb12_id, _) = day_cell_for(&after_refuse, "en", ymd(2024, 2, 12)).expect("Feb 12 cell");
    assert!(fixture.dispatch_a11y(feb12_id, Action::Click, None));
    let new_start = fixture.drawn_a11y_tree();
    let (_, apply_after_start) = apply_button(&new_start).expect("Apply after new start");
    assert!(apply_after_start.is_disabled());
    let (feb13_id, _) = day_cell_for(&new_start, "en", ymd(2024, 2, 13)).expect("Feb 13 cell");
    assert!(fixture.dispatch_a11y(feb13_id, Action::Click, None));
    let ready = fixture.drawn_a11y_tree();
    let (apply_id, apply_ready) = apply_button(&ready).expect("enabled Apply");
    assert!(
        !apply_ready.is_disabled(),
        "Apply must become enabled for valid range [Feb 12, Feb 13]"
    );
    assert!(
        apply_ready.supports_action(Action::Click),
        "enabled Apply must support Action::Click"
    );

    // Activating Apply via a11y commits once, closes calendar, and returns focus to picker.
    assert!(fixture.dispatch_a11y(apply_id, Action::Click, None));
    assert_eq!(
        fixture.changes(),
        vec![Some(range(ymd(2024, 2, 12), ymd(2024, 2, 13)))]
    );
    assert!(!fixture.calendar_is_open());
    let returned = fixture.focused().expect("focus returned after a11y Apply");
    assert_ne!(returned, fixture.before);
    assert_ne!(returned, fixture.after);

    // Clear via rendered a11y Action::Click emits None once.
    fixture.clear_changes();
    let closed_after_apply = fixture.drawn_a11y_tree();
    let (clear_id, _) =
        button_by_label_fragment(&closed_after_apply, "clear").expect("Clear button");
    assert!(fixture.dispatch_a11y(clear_id, Action::Click, None));
    assert_eq!(fixture.changes(), vec![None]);
    assert_eq!(fixture.value(), None);
}

#[gpui::test]
fn rendered_tree_tracks_real_focus_grid_indexes_help_and_invalid_state(cx: &mut TestAppContext) {
    // 1. Real focus tracking, help, and invalid constraints exposure.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            RangePickerConfig {
                value: Some(range(ymd(2024, 2, 12), ymd(2024, 2, 15))),
                help: Some("Select an inclusive reporting span".into()),
                constraints: DateConstraints::new()
                    .min(ymd(2024, 2, 1))
                    .max(ymd(2024, 3, 31)),
                ..RangePickerConfig::default()
            },
        );

        // Unfocused picker must not report trigger or day cell as focused.
        fixture.focus_before();
        let unfocused = fixture.drawn_a11y_tree();
        assert!(
            !matches!(
                focused_node(&unfocused).map(|(_, n)| n.role()),
                Some(Role::Button | Role::GridCell)
            ),
            "unfocused picker must not report an inner control as focused"
        );
        let (_, group) = nodes_with_role(&unfocused, Role::Group)
            .into_iter()
            .next()
            .expect("picker group node");
        assert!(
            group
                .description()
                .is_some_and(|desc| desc.contains("Select an inclusive reporting span")),
            "picker group must expose help text as description, got {:?}",
            group.description()
        );

        // Open calendar: active day has real focus and layout bounds; arrow moves real focus handle.
        fixture.open_calendar();
        let day12_focus = fixture.focused().expect("active day focus");
        let open_tree = fixture.drawn_a11y_tree();
        let (_, day12_node) = day_cell_for(&open_tree, "en", ymd(2024, 2, 12)).expect("Feb 12");
        assert!(day12_node.bounds().is_some());
        assert!(active_day_matches(&open_tree, "en", ymd(2024, 2, 12)));

        fixture.key("right");
        let day13_focus = fixture.focused().expect("next day focus");
        assert_ne!(day13_focus, day12_focus);
        let moved_tree = fixture.drawn_a11y_tree();
        assert!(active_day_matches(&moved_tree, "en", ymd(2024, 2, 13)));

        // Moving real window focus outside immediately updates snapshot focus away from GridCell.
        let before = fixture.before.clone();
        fixture
            .visual
            .update(|window, cx| window.focus(&before, cx));
        let stolen = fixture.drawn_a11y_tree();
        assert_ne!(
            focused_node(&stolen).map(|(_, node)| node.role()),
            Some(Role::GridCell),
            "rendered a11y snapshot must reflect real window focus"
        );
        fixture.step_frames(2);

        // Reversing bounds marks picker invalid and keeps help in description.
        fixture.set_constraints(
            DateConstraints::new()
                .min(ymd(2024, 4, 1))
                .max(ymd(2024, 3, 1)),
        );
        let invalid_tree = fixture.drawn_a11y_tree();
        let (_, invalid_group) = nodes_with_role(&invalid_tree, Role::Group)
            .into_iter()
            .next()
            .expect("invalid picker group");
        assert_eq!(invalid_group.invalid(), Some(Invalid::True));
        assert!(
            invalid_group
                .description()
                .is_some_and(|desc| desc.contains("Select an inclusive reporting span")),
            "invalid group description should keep help alongside refusal reason"
        );
    }

    // 2. January 0001 row and column indexes align with Sunday-first English grid.
    {
        let mut app = cx.new_app();
        let jan1 = ymd(1, 1, 1);
        let mut fixture = Fixture::open(
            &mut app,
            RangePickerConfig {
                value: Some(range(jan1, ymd(1, 1, 3))),
                ..RangePickerConfig::default()
            },
        );
        fixture.open_calendar();
        let tree = fixture.drawn_a11y_tree();
        for day in 1..=31 {
            let date = ymd(1, 1, day);
            let expected_col = date.weekday().num_days_from_sunday() as usize;
            let expected_row = (day as usize) / 7 + 1;
            let (_, cell) = day_cell_for(&tree, "en", date).expect("Jan 0001 cell");
            assert_eq!(cell.row_index(), Some(expected_row));
            assert_eq!(cell.column_index(), Some(expected_col));
        }
    }
}

#[gpui::test]
fn apply_button_accessibility_tracks_empty_start_only_valid_and_invalidated_drafts(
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

    let assert_apply_disabled = |fixture: &mut Fixture, phase: &str| {
        let tree = fixture.drawn_a11y_tree();
        let (apply_id, apply) = apply_button(&tree).expect("Apply button node");
        assert_eq!(apply.role(), Role::Button, "{phase}: Apply role");
        assert_eq!(apply.label(), Some("Apply"), "{phase}: Apply label");
        assert!(
            apply.is_disabled(),
            "{phase}: Apply must expose disabled state"
        );
        assert!(
            !apply.supports_action(Action::Click),
            "{phase}: disabled Apply must not advertise Action::Click"
        );
        assert!(
            !fixture.dispatch_a11y(apply_id, Action::Click, None),
            "{phase}: disabled Apply must refuse Action::Click dispatch"
        );
        assert!(
            fixture.changes().is_empty(),
            "{phase}: disabled Apply must never emit on_change"
        );
    };

    let assert_apply_enabled = |fixture: &mut Fixture, phase: &str| {
        let tree = fixture.drawn_a11y_tree();
        let (apply_id, apply) = apply_button(&tree).expect("Apply button node");
        assert_eq!(apply.role(), Role::Button, "{phase}: Apply role");
        assert_eq!(apply.label(), Some("Apply"), "{phase}: Apply label");
        assert!(
            !apply.is_disabled(),
            "{phase}: Apply must be enabled for a valid different range"
        );
        assert!(
            apply.supports_action(Action::Click),
            "{phase}: enabled Apply must advertise Action::Click"
        );
        apply_id
    };

    // 1. Empty draft: disabled with no Click action.
    fixture.open_calendar();
    assert_apply_disabled(&mut fixture, "empty draft");

    // 2. Start only (Feb 12): disabled with no Click action.
    fixture.click_day(ymd(2024, 2, 12));
    assert_apply_disabled(&mut fixture, "start only");

    // 3. Valid different range (Feb 12..=15): enabled with Click action.
    fixture.click_day(ymd(2024, 2, 15));
    let _ = assert_apply_enabled(&mut fixture, "valid different range Feb 12..=15");

    // 4. Invalidated draft (tighten constraints to black out interior Feb 14):
    //    immediately becomes disabled with no Click action.
    fixture.set_constraints(DateConstraints::new().disabled_dates([ymd(2024, 2, 14)]));
    assert!(fixture.calendar_is_open());
    assert_apply_disabled(
        &mut fixture,
        "invalidated draft after tightening constraints",
    );

    // 5. Recover with a valid different range (Feb 12..=13): enabled with Click, commits once.
    fixture.click_day(ymd(2024, 2, 12));
    assert_apply_disabled(&mut fixture, "restarted start only");
    fixture.click_day(ymd(2024, 2, 13));
    let apply_id = assert_apply_enabled(&mut fixture, "valid different range Feb 12..=13");
    assert!(fixture.dispatch_a11y(apply_id, Action::Click, None));
    assert_eq!(
        fixture.changes(),
        vec![Some(range(ymd(2024, 2, 12), ymd(2024, 2, 13)))]
    );
    assert!(!fixture.calendar_is_open());

    // 6. Reopening on the owned range (unchanged draft): disabled with no Click action.
    fixture.clear_changes();
    fixture.open_calendar();
    assert_apply_disabled(&mut fixture, "unchanged owned range");
}

#[gpui::test]
fn preview_by_keys_and_hover_names_candidates_apart_from_chosen_range_and_never_selects_them(
    cx: &mut TestAppContext,
) {
    let blackout = ymd(2024, 2, 14);
    let valid_start = ymd(2024, 2, 19);
    let valid_mid = ymd(2024, 2, 20);
    let valid_mid_2 = ymd(2024, 2, 21);
    let valid_end = ymd(2024, 2, 22);
    let blocked_start = ymd(2024, 2, 12);
    let blocked_mid = ymd(2024, 2, 13);
    let blocked_end = ymd(2024, 2, 15);

    for locale in ["en", "vi"] {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            RangePickerConfig {
                value: Some(range(valid_start, valid_end)),
                constraints: DateConstraints::new().disabled_dates([blackout]),
                ..RangePickerConfig::default()
            },
        );
        if locale != "en" {
            fixture.set_locale(locale);
        }

        // Capture chosen-range role markers first for comparison.
        fixture.open_calendar();
        let chosen_tree = fixture.drawn_a11y_tree();
        let (_, chosen_start) = day_cell_for(&chosen_tree, locale, valid_start).expect("start");
        let (_, chosen_mid) = day_cell_for(&chosen_tree, locale, valid_mid).expect("interior");
        let (_, chosen_end) = day_cell_for(&chosen_tree, locale, valid_end).expect("end");
        assert_eq!(chosen_start.is_selected(), Some(true));
        assert_eq!(chosen_mid.is_selected(), Some(true));
        assert_eq!(chosen_end.is_selected(), Some(true));

        let chosen_start_marker =
            date_role_marker(locale, valid_start, chosen_start.label().unwrap());
        let chosen_interior_marker =
            date_role_marker(locale, valid_mid, chosen_mid.label().unwrap());
        let chosen_end_marker = date_role_marker(locale, valid_end, chosen_end.label().unwrap());

        let assert_valid_preview = |tree: &gpui::accesskit::TreeUpdate, mode: &str| {
            let (_, start_cell) = day_cell_for(tree, locale, valid_start).expect("preview start");
            let (_, mid_cell) = day_cell_for(tree, locale, valid_mid).expect("preview mid 1");
            let (_, mid2_cell) = day_cell_for(tree, locale, valid_mid_2).expect("preview mid 2");
            let (_, end_cell) = day_cell_for(tree, locale, valid_end).expect("preview end");

            // Start stays marked and selected.
            assert_eq!(
                start_cell.is_selected(),
                Some(true),
                "{locale}/{mode}: chosen start must remain selected during preview"
            );
            assert_eq!(
                date_role_marker(locale, valid_start, start_cell.label().unwrap()),
                chosen_start_marker,
                "{locale}/{mode}: chosen start must keep its start marker during preview"
            );

            // Preview interior and candidate end are NEVER selected, and are named apart from chosen range.
            for (day, cell) in [(valid_mid, mid_cell), (valid_mid_2, mid2_cell)] {
                assert_eq!(
                    cell.is_selected(),
                    Some(false),
                    "{locale}/{mode}: preview interior {day} must never be selected"
                );
                let marker = date_role_marker(locale, day, cell.label().unwrap());
                assert!(
                    !marker.is_empty(),
                    "{locale}/{mode}: preview interior {day} must carry a preview role name, got {:?}",
                    cell.label()
                );
                assert_ne!(
                    marker, chosen_interior_marker,
                    "{locale}/{mode}: preview interior {day} ({marker:?}) must be named apart from chosen interior ({chosen_interior_marker:?})"
                );
                assert_ne!(
                    marker, chosen_start_marker,
                    "{locale}/{mode}: preview interior must differ from start marker"
                );
                assert_ne!(
                    marker, chosen_end_marker,
                    "{locale}/{mode}: preview interior must differ from chosen end marker"
                );
            }

            assert_eq!(
                end_cell.is_selected(),
                Some(false),
                "{locale}/{mode}: candidate preview end must never be selected"
            );
            let preview_end_marker = date_role_marker(locale, valid_end, end_cell.label().unwrap());
            let preview_mid_marker = date_role_marker(locale, valid_mid, mid_cell.label().unwrap());
            assert!(
                !preview_end_marker.is_empty(),
                "{locale}/{mode}: candidate preview end must carry a preview role name, got {:?}",
                end_cell.label()
            );
            assert_ne!(
                preview_end_marker, chosen_end_marker,
                "{locale}/{mode}: preview end ({preview_end_marker:?}) must be named apart from chosen end ({chosen_end_marker:?})"
            );
            assert_ne!(
                preview_end_marker, preview_mid_marker,
                "{locale}/{mode}: preview end ({preview_end_marker:?}) must differ from preview interior ({preview_mid_marker:?})"
            );
            assert_ne!(
                preview_end_marker, chosen_start_marker,
                "{locale}/{mode}: preview end must differ from start marker"
            );
        };

        let assert_blocked_preview = |tree: &gpui::accesskit::TreeUpdate, mode: &str| {
            let (_, start_cell) =
                day_cell_for(tree, locale, blocked_start).expect("blocked preview start");
            let (_, mid_cell) =
                day_cell_for(tree, locale, blocked_mid).expect("blocked preview mid");
            let (_, blackout_cell) =
                day_cell_for(tree, locale, blackout).expect("blocked preview blackout");
            let (_, end_cell) =
                day_cell_for(tree, locale, blocked_end).expect("blocked preview end");

            // Start stays marked and selected.
            assert_eq!(
                start_cell.is_selected(),
                Some(true),
                "{locale}/{mode}: start must stay selected during blocked preview"
            );
            assert_eq!(
                date_role_marker(locale, blocked_start, start_cell.label().unwrap()),
                chosen_start_marker,
                "{locale}/{mode}: start must keep its start marker during blocked preview"
            );

            // Unblocked interior, blocked blackout interior, and candidate end are NEVER selected.
            assert_eq!(
                mid_cell.is_selected(),
                Some(false),
                "{locale}/{mode}: preview interior Feb 13 must never be selected"
            );
            let mid_marker = date_role_marker(locale, blocked_mid, mid_cell.label().unwrap());
            assert!(!mid_marker.is_empty());
            assert_ne!(mid_marker, chosen_interior_marker);

            assert!(
                blackout_cell.is_disabled(),
                "{locale}/{mode}: blackout Feb 14 must remain disabled during preview"
            );
            assert!(
                blackout_cell
                    .description()
                    .is_some_and(|desc| !desc.trim().is_empty()),
                "{locale}/{mode}: blackout Feb 14 must keep its disabled reason during preview"
            );
            assert_eq!(
                blackout_cell.is_selected(),
                Some(false),
                "{locale}/{mode}: disabled blackout Feb 14 inside preview must never be selected"
            );
            let blackout_marker =
                date_role_marker(locale, blackout, blackout_cell.label().unwrap());
            assert_ne!(
                blackout_marker, chosen_interior_marker,
                "{locale}/{mode}: blackout inside preview must not be announced as chosen interior"
            );

            assert_eq!(
                end_cell.is_selected(),
                Some(false),
                "{locale}/{mode}: candidate end Feb 15 across blackout must never be selected"
            );
            let end_marker = date_role_marker(locale, blocked_end, end_cell.label().unwrap());
            assert!(!end_marker.is_empty());
            assert_ne!(
                end_marker, chosen_end_marker,
                "{locale}/{mode}: candidate end across blackout must not be announced as chosen end"
            );
        };

        // 1. Keyboard preview toward a valid end (start = Feb 19, active = Feb 22).
        fixture.click_day(valid_start);
        fixture.key("right"); // Feb 20
        fixture.key("right"); // Feb 21
        fixture.key("right"); // Feb 22
        assert!(active_day_matches(
            &fixture.drawn_a11y_tree(),
            locale,
            valid_end
        ));
        assert_valid_preview(&fixture.drawn_a11y_tree(), "keys-valid");

        // 2. Hover preview toward a valid end (move focus back to Feb 19, hover Feb 22).
        fixture.key("left"); // Feb 21
        fixture.key("left"); // Feb 20
        fixture.key("left"); // Feb 19
        fixture.hover_day(valid_end);
        assert_valid_preview(&fixture.drawn_a11y_tree(), "hover-valid");
        fixture.leave_hover();

        // 3. Keyboard preview across blackout Feb 14 (start = Feb 12, active = Feb 15).
        fixture.click_day(blocked_start);
        fixture.key("right"); // Feb 13
        fixture.key("right"); // Feb 14 (blackout)
        fixture.key("right"); // Feb 15
        assert!(active_day_matches(
            &fixture.drawn_a11y_tree(),
            locale,
            blocked_end
        ));
        assert_blocked_preview(&fixture.drawn_a11y_tree(), "keys-blocked");

        // 4. Hover preview across blackout Feb 14 (move focus back to Feb 12, hover Feb 15).
        fixture.key("left"); // Feb 14
        fixture.key("left"); // Feb 13
        fixture.key("left"); // Feb 12
        fixture.hover_day(blocked_end);
        assert_blocked_preview(&fixture.drawn_a11y_tree(), "hover-blocked");
        fixture.leave_hover();
    }
}

#[gpui::test]
fn opening_status_announces_empty_valid_and_invalid_values_and_keeps_month_and_progress_in_en_and_vi(
    cx: &mut TestAppContext,
) {
    let valid_start = ymd(2024, 2, 12);
    let valid_end = ymd(2024, 2, 15);
    let blackout = ymd(2024, 2, 14);

    let mut opening_by_locale: Vec<(String, String, String, String)> = Vec::new();

    for locale in ["en", "vi"] {
        let read_catalog = |fixture: &Fixture| {
            fixture.visual.read(|cx| {
                (
                    yard_i18n::t(cx, "yard_ui.date_picker_keys").to_string(),
                    yard_i18n::t(cx, "yard_ui.date_picker_range_choose_start").to_string(),
                    yard_i18n::t(cx, "yard_ui.date_picker_range_choose_end").to_string(),
                    yard_i18n::t(cx, "yard_ui.date_picker_range_reversed").to_string(),
                )
            })
        };
        let range_blackout_reason = match locale {
            "en" => "The range includes an unavailable date.",
            "vi" => "Khoảng ngày có ngày không thể chọn.",
            other => unreachable!("unexpected locale {other}"),
        };

        let feb = format_year_month_for(locale, 2024, 2);
        let mar = format_year_month_for(locale, 2024, 3);
        let apr = format_year_month_for(locale, 2024, 4);

        // 1. Empty value: opening announces hint + choose-start; navigation keeps month + progress.
        let empty_open = {
            let mut app = cx.new_app();
            let mut fixture = Fixture::open(
                &mut app,
                RangePickerConfig {
                    value: None,
                    today: Some(valid_start),
                    ..RangePickerConfig::default()
                },
            );
            if locale != "en" {
                fixture.set_locale(locale);
            }
            let (keys_hint, choose_start, choose_end, _) = read_catalog(&fixture);
            fixture.open_calendar();

            let open_status = polite_status_text(&mut fixture);
            assert!(
                open_status.contains(&keys_hint) && open_status.contains(&choose_start),
                "{locale}: empty opening status must include keyboard hint ({keys_hint:?}) and start prompt ({choose_start:?}), got {open_status:?}"
            );

            // Navigate within February: status keeps February + start prompt.
            fixture.key("right");
            let nav_same_month = polite_status_text(&mut fixture);
            assert!(
                nav_same_month.contains(feb.as_str()) && nav_same_month.contains(&choose_start),
                "{locale}: navigating empty picker in Feb must keep month ({feb:?}) and progress ({choose_start:?}), got {nav_same_month:?}"
            );

            // Navigate to March: status updates month to March and keeps start prompt.
            fixture.key("pagedown");
            let nav_mar = polite_status_text(&mut fixture);
            assert!(
                nav_mar.contains(mar.as_str()) && nav_mar.contains(&choose_start),
                "{locale}: navigating empty picker to Mar must keep month ({mar:?}) and progress ({choose_start:?}), got {nav_mar:?}"
            );

            // Pick start in March, then navigate within March and into April: keeps month + choose-end.
            fixture.key("enter");
            let after_start = polite_status_text(&mut fixture);
            assert!(
                after_start.contains(mar.as_str()) && after_start.contains(&choose_end),
                "{locale}: after picking start in Mar, status must keep month ({mar:?}) and choose-end ({choose_end:?}), got {after_start:?}"
            );
            fixture.key("right");
            let nav_with_start = polite_status_text(&mut fixture);
            assert!(
                nav_with_start.contains(mar.as_str()) && nav_with_start.contains(&choose_end),
                "{locale}: moving with start chosen must keep month ({mar:?}) and choose-end ({choose_end:?}), got {nav_with_start:?}"
            );
            fixture.key("pagedown");
            let nav_apr_with_start = polite_status_text(&mut fixture);
            assert!(
                nav_apr_with_start.contains(apr.as_str())
                    && nav_apr_with_start.contains(&choose_end),
                "{locale}: paging to Apr with start chosen must keep month ({apr:?}) and choose-end ({choose_end:?}), got {nav_apr_with_start:?}"
            );
            open_status
        };

        // 2. Valid controlled range (Feb 12..=15, 2024): opening announces hint + current range;
        //    navigation keeps month + current range.
        let valid_open = {
            let mut app = cx.new_app();
            let mut fixture = Fixture::open(
                &mut app,
                RangePickerConfig {
                    value: Some(range(valid_start, valid_end)),
                    ..RangePickerConfig::default()
                },
            );
            if locale != "en" {
                fixture.set_locale(locale);
            }
            let (keys_hint, _, _, _) = read_catalog(&fixture);
            fixture.open_calendar();

            let open_status = polite_status_text(&mut fixture);
            assert!(
                open_status.contains(&keys_hint),
                "{locale}: valid opening status must include keyboard hint ({keys_hint:?}), got {open_status:?}"
            );
            assert!(
                mentions_date(locale, &open_status, valid_start)
                    && mentions_date(locale, &open_status, valid_end),
                "{locale}: valid opening status must announce current range Feb 12..=15, got {open_status:?}"
            );

            fixture.key("right");
            let nav_feb = polite_status_text(&mut fixture);
            assert!(
                nav_feb.contains(feb.as_str())
                    && mentions_date(locale, &nav_feb, valid_start)
                    && mentions_date(locale, &nav_feb, valid_end),
                "{locale}: navigating valid picker in Feb must keep month ({feb:?}) and chosen range, got {nav_feb:?}"
            );

            fixture.key("pagedown");
            let nav_mar = polite_status_text(&mut fixture);
            assert!(
                nav_mar.contains(mar.as_str())
                    && mentions_date(locale, &nav_mar, valid_start)
                    && mentions_date(locale, &nav_mar, valid_end),
                "{locale}: paging valid picker to Mar must keep month ({mar:?}) and chosen range, got {nav_mar:?}"
            );
            open_status
        };

        // 3. Invalid controlled range (reversed Feb 15..=12, start day Feb 15 is allowed):
        //    opening announces hint + reversed range reason; navigation keeps month + reason.
        let reversed_open = {
            let mut app = cx.new_app();
            let mut fixture = Fixture::open(
                &mut app,
                RangePickerConfig {
                    value: Some(range(valid_end, valid_start)),
                    ..RangePickerConfig::default()
                },
            );
            if locale != "en" {
                fixture.set_locale(locale);
            }
            let (keys_hint, _, _, reversed_reason) = read_catalog(&fixture);
            fixture.open_calendar();

            let open_status = polite_status_text(&mut fixture);
            assert!(
                open_status.contains(&keys_hint) && open_status.contains(&reversed_reason),
                "{locale}: reversed opening status must include hint ({keys_hint:?}) and reversed reason ({reversed_reason:?}), got {open_status:?}"
            );

            fixture.key("right");
            let nav_status = polite_status_text(&mut fixture);
            assert!(
                nav_status.contains(feb.as_str()) && nav_status.contains(&reversed_reason),
                "{locale}: navigating reversed picker must keep month ({feb:?}) and reason ({reversed_reason:?}), got {nav_status:?}"
            );
            open_status
        };

        // 4. Invalid controlled range (Feb 12..=15 crossing blackout Feb 14, start day Feb 12 is allowed):
        //    opening announces hint + blackout reason; navigation keeps month + reason.
        let blackout_open = {
            let mut app = cx.new_app();
            let mut fixture = Fixture::open(
                &mut app,
                RangePickerConfig {
                    value: Some(range(valid_start, valid_end)),
                    constraints: DateConstraints::new().disabled_dates([blackout]),
                    ..RangePickerConfig::default()
                },
            );
            if locale != "en" {
                fixture.set_locale(locale);
            }
            let (keys_hint, _, _, _) = read_catalog(&fixture);
            fixture.open_calendar();

            let open_status = polite_status_text(&mut fixture);
            assert!(
                open_status.contains(&keys_hint) && open_status.contains(range_blackout_reason),
                "{locale}: blackout opening status must include hint ({keys_hint:?}) and range blackout reason ({range_blackout_reason:?}), got {open_status:?}"
            );

            fixture.key("right");
            let nav_status = polite_status_text(&mut fixture);
            assert!(
                nav_status.contains(feb.as_str()) && nav_status.contains(range_blackout_reason),
                "{locale}: navigating blackout-invalid picker must keep month ({feb:?}) and reason ({range_blackout_reason:?}), got {nav_status:?}"
            );
            open_status
        };

        assert_ne!(reversed_open, blackout_open);
        opening_by_locale.push((empty_open, valid_open, reversed_open, blackout_open));
    }

    assert_ne!(
        opening_by_locale[0].0, opening_by_locale[1].0,
        "empty opening status must be localized in Vietnamese"
    );
    assert_ne!(
        opening_by_locale[0].1, opening_by_locale[1].1,
        "valid opening status must be localized in Vietnamese"
    );
    assert_ne!(
        opening_by_locale[0].2, opening_by_locale[1].2,
        "reversed opening status must be localized in Vietnamese"
    );
    assert_ne!(
        opening_by_locale[0].3, opening_by_locale[1].3,
        "blackout opening status must be localized in Vietnamese"
    );
}

#[gpui::test]
fn mounted_button_control_exposes_disabled_without_click_and_enabled_with_click(
    cx: &mut TestAppContext,
) {
    struct ButtonHost {
        enabled: bool,
    }

    impl Render for ButtonHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let button = Button::new("range-apply", "Apply")
                .style(ButtonStyle::Filled)
                .disabled(!self.enabled)
                .on_click(|_, _| {});
            Callout::new("apply-probe", Severity::Info, "Range actions").action(button)
        }
    }

    let inspect = |enabled: bool| {
        let mut app = cx.new_app();
        app.update(|cx| {
            yard_settings::init(cx);
            yard_i18n::init(cx);
            yard_ui::init(cx);
        });
        let window = app.open_window(size(px(400.), px(200.)), move |_, _| ButtonHost { enabled });
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let tree = a11y::draw_tree(&mut visual);
        let (_, node) = apply_button(&tree).expect("mounted Apply button node");
        (
            node.role(),
            node.label().map(str::to_owned),
            node.is_disabled(),
            node.supports_action(Action::Click),
        )
    };

    let (role, label, disabled, supports_click) = inspect(false);
    assert_eq!(role, Role::Button);
    assert_eq!(label.as_deref(), Some("Apply"));
    assert!(
        disabled,
        "mounted disabled Button control must expose AccessKit disabled flag"
    );
    assert!(
        !supports_click,
        "mounted disabled Button control must not advertise Action::Click"
    );

    let (role, label, disabled, supports_click) = inspect(true);
    assert_eq!(role, Role::Button);
    assert_eq!(label.as_deref(), Some("Apply"));
    assert!(
        !disabled,
        "mounted enabled Button control must not expose AccessKit disabled flag"
    );
    assert!(
        supports_click,
        "mounted enabled Button control must advertise Action::Click"
    );
}

#[gpui::test]
fn choice_after_refused_end_starts_new_range_via_accessibility_click(cx: &mut TestAppContext) {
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
    let choose_end = fixture
        .visual
        .read(|cx| yard_i18n::t(cx, "yard_ui.date_picker_range_choose_end").to_string());
    let blackout_reason = "The range includes an unavailable date.";

    // Open calendar via accessibility Click on the trigger button.
    let closed = fixture.drawn_a11y_tree();
    let (trigger_id, _) = nodes_with_role(&closed, Role::Button)
        .into_iter()
        .find(|(_, node)| node.has_popup() == Some(HasPopup::Dialog))
        .expect("trigger button");
    assert!(fixture.dispatch_a11y(trigger_id, Action::Click, None));
    assert!(fixture.calendar_is_open());

    // 1. Choose Feb 7 via a11y Click -> start only, Apply disabled.
    let tree = fixture.drawn_a11y_tree();
    let (feb7_id, _) = day_cell_for(&tree, "en", feb7).expect("Feb 7 cell");
    assert!(fixture.dispatch_a11y(feb7_id, Action::Click, None));
    let after_start = fixture.drawn_a11y_tree();
    let (_, feb7_node) = day_cell_for(&after_start, "en", feb7).expect("Feb 7 after start");
    assert_eq!(feb7_node.is_selected(), Some(true));
    let start_marker = date_role_marker("en", feb7, feb7_node.label().unwrap());
    assert!(!start_marker.is_empty());
    let (_, apply_node) = apply_button(&after_start).expect("Apply after start");
    assert!(apply_node.is_disabled());
    assert!(!apply_node.supports_action(Action::Click));

    // 2. Choose Feb 11 across disabled Feb 10 via a11y Click -> refused, Apply disabled.
    let (feb11_id, _) = day_cell_for(&after_start, "en", feb11).expect("Feb 11 cell");
    assert!(fixture.dispatch_a11y(feb11_id, Action::Click, None));
    let after_refuse = fixture.drawn_a11y_tree();
    let (apply_id, apply_refused) = apply_button(&after_refuse).expect("Apply after refusal");
    assert!(apply_refused.is_disabled());
    assert!(!apply_refused.supports_action(Action::Click));
    assert!(!fixture.dispatch_a11y(apply_id, Action::Click, None));
    assert!(fixture.changes().is_empty());
    let refused_status = polite_status_text(&mut fixture);
    assert!(
        refused_status.contains(blackout_reason),
        "a11y: refusing Feb 11 must announce range blackout reason ({blackout_reason:?}), got {refused_status:?}"
    );

    // 3. Choose Feb 15 via a11y Click -> becomes the new start (no refusal, draft is a start only).
    let before_restart = fixture.drawn_a11y_tree();
    let (feb15_id, _) = day_cell_for(&before_restart, "en", feb15).expect("Feb 15 cell");
    assert!(fixture.dispatch_a11y(feb15_id, Action::Click, None));
    assert!(fixture.calendar_is_open());
    assert!(fixture.changes().is_empty());

    let after_restart_status = polite_status_text(&mut fixture);
    assert!(
        !after_restart_status.contains(blackout_reason),
        "a11y: choosing Feb 15 after refusal must not refuse; got {after_restart_status:?}"
    );
    assert!(
        after_restart_status.contains(&choose_end),
        "a11y: choosing Feb 15 after refusal must prompt to choose an end ({choose_end:?}), got {after_restart_status:?}"
    );

    let after_restart = fixture.drawn_a11y_tree();
    let (apply_id, apply_after_restart) =
        apply_button(&after_restart).expect("Apply after new start");
    assert!(
        apply_after_restart.is_disabled(),
        "a11y: Apply must stay disabled when Feb 15 starts a new range"
    );
    assert!(!apply_after_restart.supports_action(Action::Click));
    assert!(!fixture.dispatch_a11y(apply_id, Action::Click, None));
    assert!(fixture.changes().is_empty());

    let (_, feb7_node) = day_cell_for(&after_restart, "en", feb7).expect("Feb 7 after restart");
    let (_, feb11_node) = day_cell_for(&after_restart, "en", feb11).expect("Feb 11 after restart");
    let (_, feb15_node) = day_cell_for(&after_restart, "en", feb15).expect("Feb 15 after restart");
    let (_, feb17_node) = day_cell_for(&after_restart, "en", feb17).expect("Feb 17 after restart");
    assert_eq!(feb7_node.is_selected(), Some(false));
    assert!(date_role_marker("en", feb7, feb7_node.label().unwrap()).is_empty());
    assert_eq!(feb11_node.is_selected(), Some(false));
    assert_eq!(feb15_node.is_selected(), Some(true));
    assert_eq!(
        date_role_marker("en", feb15, feb15_node.label().unwrap()),
        start_marker
    );
    assert_eq!(feb17_node.is_selected(), Some(false));

    // 4. Choose Feb 17 via a11y Click -> valid 15..=17 range, Apply enables and advertises Click.
    let (feb17_id, _) = day_cell_for(&after_restart, "en", feb17).expect("Feb 17 cell");
    assert!(fixture.dispatch_a11y(feb17_id, Action::Click, None));
    assert!(fixture.changes().is_empty());

    let ready_status = polite_status_text(&mut fixture);
    assert!(
        mentions_date("en", &ready_status, feb15) && mentions_date("en", &ready_status, feb17),
        "a11y: status must announce the valid 15-17 range, got {ready_status:?}"
    );
    let ready = fixture.drawn_a11y_tree();
    assert_eq!(
        day_cell_for(&ready, "en", feb15).unwrap().1.is_selected(),
        Some(true)
    );
    assert_eq!(
        day_cell_for(&ready, "en", feb16).unwrap().1.is_selected(),
        Some(true)
    );
    assert_eq!(
        day_cell_for(&ready, "en", feb17).unwrap().1.is_selected(),
        Some(true)
    );
    assert_eq!(
        day_cell_for(&ready, "en", feb7).unwrap().1.is_selected(),
        Some(false)
    );
    let (apply_id, apply_ready) = apply_button(&ready).expect("enabled Apply");
    assert!(
        !apply_ready.is_disabled(),
        "a11y: Apply must enable for valid 15-17 range"
    );
    assert!(
        apply_ready.supports_action(Action::Click),
        "a11y: enabled Apply must advertise Action::Click"
    );

    // 5. Activate Apply via a11y Click -> commits 15..=17 once and returns focus.
    assert!(fixture.dispatch_a11y(apply_id, Action::Click, None));
    let expected = range(feb15, feb17);
    assert_eq!(
        fixture.changes(),
        vec![Some(expected)],
        "a11y: Apply must commit 2028-02-15..=2028-02-17 exactly once"
    );
    assert_eq!(fixture.value(), Some(expected));
    assert!(!fixture.calendar_is_open());
    let returned = fixture.focused().expect("focus returned after a11y Apply");
    assert_ne!(returned, fixture.before);
    assert_ne!(returned, fixture.after);
}

fn apply_button_for<'a>(
    tree: &'a gpui::accesskit::TreeUpdate,
    locale: &str,
) -> Option<(gpui::accesskit::NodeId, &'a Node)> {
    let label = if locale == "vi" {
        "áp dụng"
    } else {
        "apply"
    };
    button_by_label_fragment(tree, label)
}

#[gpui::test]
fn interior_blackout_refusal_names_range_in_status_and_cell_description_in_en_and_vi_by_pointer_keys_and_a11y(
    cx: &mut TestAppContext,
) {
    let start = ymd(2028, 2, 8);
    let blackout = ymd(2028, 2, 10);
    let end = ymd(2028, 2, 11);

    let locales = [
        (
            "en",
            "The range includes an unavailable date.",
            "This date is unavailable.",
        ),
        (
            "vi",
            "Khoảng ngày có ngày không thể chọn.",
            "Không thể chọn ngày này.",
        ),
    ];

    for (locale, range_msg, day_msg) in locales {
        for via in ["pointer", "keys", "a11y"] {
            let mut app = cx.new_app();
            let mut fixture = Fixture::open(
                &mut app,
                RangePickerConfig {
                    value: None,
                    today: Some(start),
                    constraints: DateConstraints::new().disabled_dates([blackout]),
                    ..RangePickerConfig::default()
                },
            );
            if locale != "en" {
                fixture.set_locale(locale);
            }

            fixture.open_calendar();
            {
                let open_tree = fixture.drawn_a11y_tree();
                let (_, end_before) = day_cell_for(&open_tree, locale, end).expect("end cell");
                assert!(
                    !end_before.is_disabled(),
                    "{locale}/{via}: Feb 11 itself must be enabled"
                );
                assert_eq!(
                    end_before.description(),
                    None,
                    "{locale}/{via}: allowed end Feb 11 should have no refusal description before refusal"
                );
            }

            match via {
                "pointer" => {
                    fixture.click_day(start);
                    fixture.click_day(end);
                }
                "keys" => {
                    assert!(active_day_matches(
                        &fixture.drawn_a11y_tree(),
                        locale,
                        start
                    ));
                    fixture.key("enter");
                    for _ in 0..3 {
                        fixture.key("right");
                    }
                    assert!(active_day_matches(&fixture.drawn_a11y_tree(), locale, end));
                    fixture.key("enter");
                }
                "a11y" => {
                    let open_tree = fixture.drawn_a11y_tree();
                    let (start_id, _) = day_cell_for(&open_tree, locale, start).expect("start");
                    assert!(fixture.dispatch_a11y(start_id, Action::Click, None));
                    let after_start = fixture.drawn_a11y_tree();
                    let (end_id, _) = day_cell_for(&after_start, locale, end).expect("end");
                    assert!(fixture.dispatch_a11y(end_id, Action::Click, None));
                }
                _ => unreachable!(),
            }

            assert!(
                fixture.calendar_is_open(),
                "{locale}/{via}: calendar must stay open after interior blackout refusal"
            );
            assert!(
                fixture.changes().is_empty(),
                "{locale}/{via}: interior blackout refusal must never emit on_change"
            );

            let status = polite_status_text(&mut fixture);
            assert!(
                status.contains(range_msg),
                "{locale}/{via}: live status must announce range blackout reason ({range_msg:?}), got {status:?}"
            );
            assert!(
                !status.contains(day_msg),
                "{locale}/{via}: live status must not blame the allowed end day ({day_msg:?}), got {status:?}"
            );

            let tree = fixture.drawn_a11y_tree();
            let (_, apply) = apply_button_for(&tree, locale).expect("Apply button");
            assert!(
                apply.is_disabled(),
                "{locale}/{via}: Apply must remain disabled after interior blackout refusal"
            );
            assert!(
                !apply.supports_action(Action::Click),
                "{locale}/{via}: disabled Apply must not advertise Action::Click"
            );

            let (_, end_cell) = day_cell_for(&tree, locale, end).expect("refused end cell");
            assert!(
                !end_cell.is_disabled(),
                "{locale}/{via}: allowed end cell Feb 11 must remain enabled"
            );
            assert_eq!(
                end_cell.description(),
                Some(range_msg),
                "{locale}/{via}: refused allowed end cell must expose the range blackout reason as its accessible description"
            );

            let (_, blackout_cell) =
                day_cell_for(&tree, locale, blackout).expect("interior blackout cell");
            assert!(blackout_cell.is_disabled());
            assert_eq!(
                blackout_cell.description(),
                Some(day_msg),
                "{locale}/{via}: disabled interior day Feb 10 must keep its own day reason"
            );
        }
    }
}

#[gpui::test]
fn interior_weekend_refusal_names_range_in_status_and_cell_description_in_en_and_vi(
    cx: &mut TestAppContext,
) {
    let start = ymd(2028, 2, 11); // Friday
    let saturday = ymd(2028, 2, 12); // Saturday (excluded weekend)
    let end = ymd(2028, 2, 14); // Monday

    let locales = [
        (
            "en",
            "The range includes a weekend date.",
            "Weekend dates are unavailable.",
        ),
        (
            "vi",
            "Khoảng ngày có ngày cuối tuần.",
            "Không thể chọn ngày cuối tuần.",
        ),
    ];

    for (locale, range_msg, day_msg) in locales {
        for via in ["pointer", "keys", "a11y"] {
            let mut app = cx.new_app();
            let mut fixture = Fixture::open(
                &mut app,
                RangePickerConfig {
                    value: None,
                    today: Some(start),
                    constraints: DateConstraints::new().no_weekends(true),
                    ..RangePickerConfig::default()
                },
            );
            if locale != "en" {
                fixture.set_locale(locale);
            }

            fixture.open_calendar();

            match via {
                "pointer" => {
                    fixture.click_day(start);
                    fixture.click_day(end);
                }
                "keys" => {
                    assert!(active_day_matches(
                        &fixture.drawn_a11y_tree(),
                        locale,
                        start
                    ));
                    fixture.key("enter");
                    for _ in 0..3 {
                        fixture.key("right");
                    }
                    assert!(active_day_matches(&fixture.drawn_a11y_tree(), locale, end));
                    fixture.key("enter");
                }
                "a11y" => {
                    let open_tree = fixture.drawn_a11y_tree();
                    let (start_id, _) = day_cell_for(&open_tree, locale, start).expect("start");
                    assert!(fixture.dispatch_a11y(start_id, Action::Click, None));
                    let after_start = fixture.drawn_a11y_tree();
                    let (end_id, _) = day_cell_for(&after_start, locale, end).expect("end");
                    assert!(fixture.dispatch_a11y(end_id, Action::Click, None));
                }
                _ => unreachable!(),
            }

            assert!(
                fixture.calendar_is_open(),
                "{locale}/{via}: calendar must stay open after interior weekend refusal"
            );
            assert!(
                fixture.changes().is_empty(),
                "{locale}/{via}: interior weekend refusal must never emit on_change"
            );

            let status = polite_status_text(&mut fixture);
            assert!(
                status.contains(range_msg),
                "{locale}/{via}: live status must announce range weekend reason ({range_msg:?}), got {status:?}"
            );
            assert!(
                !status.contains(day_msg),
                "{locale}/{via}: live status must not blame the allowed weekday end ({day_msg:?}), got {status:?}"
            );

            let tree = fixture.drawn_a11y_tree();
            let (_, apply) = apply_button_for(&tree, locale).expect("Apply button");
            assert!(
                apply.is_disabled(),
                "{locale}/{via}: Apply must remain disabled after interior weekend refusal"
            );
            assert!(!apply.supports_action(Action::Click));

            let (_, end_cell) = day_cell_for(&tree, locale, end).expect("refused weekday end cell");
            assert!(
                !end_cell.is_disabled(),
                "{locale}/{via}: weekday end Feb 14 must remain enabled"
            );
            assert_eq!(
                end_cell.description(),
                Some(range_msg),
                "{locale}/{via}: refused weekday end cell must expose the range weekend reason as its accessible description"
            );

            let (_, sat_cell) = day_cell_for(&tree, locale, saturday).expect("Saturday cell");
            assert!(sat_cell.is_disabled());
            assert_eq!(
                sat_cell.description(),
                Some(day_msg),
                "{locale}/{via}: Saturday itself must keep the day weekend reason"
            );
        }
    }
}

#[gpui::test]
fn disabled_or_weekend_chosen_end_keeps_day_own_message_in_en_and_vi(cx: &mut TestAppContext) {
    let locales = [
        (
            "en",
            "This date is unavailable.",
            "The range includes an unavailable date.",
            "Weekend dates are unavailable.",
            "The range includes a weekend date.",
        ),
        (
            "vi",
            "Không thể chọn ngày này.",
            "Khoảng ngày có ngày không thể chọn.",
            "Không thể chọn ngày cuối tuần.",
            "Khoảng ngày có ngày cuối tuần.",
        ),
    ];

    for (locale, day_blackout, range_blackout, day_weekend, range_weekend) in locales {
        // 1. Chosen end is itself a disabled (blackout) date, with or without an interior blackout.
        let blackout_cases = [
            (
                "direct-blackout-end",
                ymd(2028, 2, 8),
                vec![ymd(2028, 2, 10)],
                ymd(2028, 2, 10),
                2usize,
            ),
            (
                "blackout-end-after-interior-blackout",
                ymd(2028, 2, 8),
                vec![ymd(2028, 2, 9), ymd(2028, 2, 10)],
                ymd(2028, 2, 10),
                2usize,
            ),
        ];

        for (case, start, disabled, end, steps) in blackout_cases {
            for via in ["pointer", "keys"] {
                let mut app = cx.new_app();
                let mut fixture = Fixture::open(
                    &mut app,
                    RangePickerConfig {
                        value: None,
                        today: Some(start),
                        constraints: DateConstraints::new().disabled_dates(disabled.clone()),
                        ..RangePickerConfig::default()
                    },
                );
                if locale != "en" {
                    fixture.set_locale(locale);
                }

                fixture.open_calendar();
                match via {
                    "pointer" => {
                        fixture.click_day(start);
                        fixture.click_day(end);
                    }
                    "keys" => {
                        fixture.key("enter");
                        for _ in 0..steps {
                            fixture.key("right");
                        }
                        assert!(active_day_matches(&fixture.drawn_a11y_tree(), locale, end));
                        fixture.key("enter");
                    }
                    _ => unreachable!(),
                }

                assert!(fixture.calendar_is_open());
                assert!(fixture.changes().is_empty());

                let status = polite_status_text(&mut fixture);
                assert!(
                    status.contains(day_blackout),
                    "{locale}/{case}/{via}: disabled end must keep day blackout reason ({day_blackout:?}), got {status:?}"
                );
                assert!(
                    !status.contains(range_blackout),
                    "{locale}/{case}/{via}: disabled end must not use interior range reason ({range_blackout:?}), got {status:?}"
                );

                let tree = fixture.drawn_a11y_tree();
                let (_, apply) = apply_button_for(&tree, locale).expect("Apply button");
                assert!(apply.is_disabled());
                let (_, end_cell) = day_cell_for(&tree, locale, end).expect("disabled end cell");
                assert!(end_cell.is_disabled());
                assert_eq!(
                    end_cell.description(),
                    Some(day_blackout),
                    "{locale}/{case}/{via}: disabled end cell must keep its own day blackout description"
                );
            }
        }

        // 2. Chosen end is itself an excluded weekend date (Saturday direct, Sunday after Saturday).
        let weekend_cases = [
            ("saturday-end", ymd(2028, 2, 11), ymd(2028, 2, 12), 1usize),
            ("sunday-end", ymd(2028, 2, 11), ymd(2028, 2, 13), 2usize),
        ];

        for (case, start, end, steps) in weekend_cases {
            for via in ["pointer", "keys"] {
                let mut app = cx.new_app();
                let mut fixture = Fixture::open(
                    &mut app,
                    RangePickerConfig {
                        value: None,
                        today: Some(start),
                        constraints: DateConstraints::new().no_weekends(true),
                        ..RangePickerConfig::default()
                    },
                );
                if locale != "en" {
                    fixture.set_locale(locale);
                }

                fixture.open_calendar();
                match via {
                    "pointer" => {
                        fixture.click_day(start);
                        fixture.click_day(end);
                    }
                    "keys" => {
                        fixture.key("enter");
                        for _ in 0..steps {
                            fixture.key("right");
                        }
                        assert!(active_day_matches(&fixture.drawn_a11y_tree(), locale, end));
                        fixture.key("enter");
                    }
                    _ => unreachable!(),
                }

                assert!(fixture.calendar_is_open());
                assert!(fixture.changes().is_empty());

                let status = polite_status_text(&mut fixture);
                assert!(
                    status.contains(day_weekend),
                    "{locale}/{case}/{via}: weekend end must keep day weekend reason ({day_weekend:?}), got {status:?}"
                );
                assert!(
                    !status.contains(range_weekend),
                    "{locale}/{case}/{via}: weekend end must not use interior range weekend reason ({range_weekend:?}), got {status:?}"
                );

                let tree = fixture.drawn_a11y_tree();
                let (_, apply) = apply_button_for(&tree, locale).expect("Apply button");
                assert!(apply.is_disabled());
                let (_, end_cell) = day_cell_for(&tree, locale, end).expect("weekend end cell");
                assert!(end_cell.is_disabled());
                assert_eq!(
                    end_cell.description(),
                    Some(day_weekend),
                    "{locale}/{case}/{via}: weekend end cell must keep its own day weekend description"
                );
            }
        }
    }
}

#[gpui::test]
fn opening_invalid_controlled_range_spanning_disabled_day_or_weekend_shows_range_message_with_hint(
    cx: &mut TestAppContext,
) {
    let locales = [
        (
            "en",
            "The range includes an unavailable date.",
            "This date is unavailable.",
            "The range includes a weekend date.",
            "Weekend dates are unavailable.",
        ),
        (
            "vi",
            "Khoảng ngày có ngày không thể chọn.",
            "Không thể chọn ngày này.",
            "Khoảng ngày có ngày cuối tuần.",
            "Không thể chọn ngày cuối tuần.",
        ),
    ];

    for (locale, range_blackout, day_blackout, range_weekend, day_weekend) in locales {
        let feb = format_year_month_for(locale, 2028, 2);

        // 1. Invalid controlled value spanning an interior disabled day (Feb 8..=11, Feb 10 disabled).
        {
            let mut app = cx.new_app();
            let value = range(ymd(2028, 2, 8), ymd(2028, 2, 11));
            let mut fixture = Fixture::open(
                &mut app,
                RangePickerConfig {
                    value: Some(value),
                    constraints: DateConstraints::new().disabled_dates([ymd(2028, 2, 10)]),
                    ..RangePickerConfig::default()
                },
            );
            if locale != "en" {
                fixture.set_locale(locale);
            }
            let keys_hint = fixture
                .visual
                .read(|cx| yard_i18n::t(cx, "yard_ui.date_picker_keys").to_string());

            fixture.open_calendar();
            let open_status = polite_status_text(&mut fixture);
            assert!(
                open_status.contains(&keys_hint) && open_status.contains(range_blackout),
                "{locale}: opening invalid controlled range spanning disabled day must show hint ({keys_hint:?}) and range reason ({range_blackout:?}), got {open_status:?}"
            );
            assert!(
                !open_status.contains(day_blackout),
                "{locale}: opening invalid controlled range spanning disabled day must not show day reason ({day_blackout:?}), got {open_status:?}"
            );
            let tree = fixture.drawn_a11y_tree();
            assert!(
                apply_button_for(&tree, locale)
                    .expect("Apply button")
                    .1
                    .is_disabled()
            );
            assert_eq!(fixture.value(), Some(value));
            assert!(fixture.changes().is_empty());

            fixture.key("right");
            let nav_status = polite_status_text(&mut fixture);
            assert!(
                nav_status.contains(feb.as_str()) && nav_status.contains(range_blackout),
                "{locale}: navigating invalid controlled range must keep month ({feb:?}) and range reason ({range_blackout:?}), got {nav_status:?}"
            );
            assert!(!nav_status.contains(day_blackout));
        }

        // 2. Invalid controlled value spanning an interior excluded weekend (Fri Feb 11..=Mon Feb 14).
        {
            let mut app = cx.new_app();
            let value = range(ymd(2028, 2, 11), ymd(2028, 2, 14));
            let mut fixture = Fixture::open(
                &mut app,
                RangePickerConfig {
                    value: Some(value),
                    constraints: DateConstraints::new().no_weekends(true),
                    ..RangePickerConfig::default()
                },
            );
            if locale != "en" {
                fixture.set_locale(locale);
            }
            let keys_hint = fixture
                .visual
                .read(|cx| yard_i18n::t(cx, "yard_ui.date_picker_keys").to_string());

            fixture.open_calendar();
            let open_status = polite_status_text(&mut fixture);
            assert!(
                open_status.contains(&keys_hint) && open_status.contains(range_weekend),
                "{locale}: opening invalid controlled range spanning weekend must show hint ({keys_hint:?}) and range weekend reason ({range_weekend:?}), got {open_status:?}"
            );
            assert!(
                !open_status.contains(day_weekend),
                "{locale}: opening invalid controlled range spanning weekend must not show day weekend reason ({day_weekend:?}), got {open_status:?}"
            );
            let tree = fixture.drawn_a11y_tree();
            assert!(
                apply_button_for(&tree, locale)
                    .expect("Apply button")
                    .1
                    .is_disabled()
            );
            assert_eq!(fixture.value(), Some(value));
            assert!(fixture.changes().is_empty());
        }

        // 3. Invalid controlled value whose end itself is disabled (Feb 8..=10, Feb 10 disabled)
        //    keeps the day's own reason with the opening hint.
        {
            let mut app = cx.new_app();
            let value = range(ymd(2028, 2, 8), ymd(2028, 2, 10));
            let mut fixture = Fixture::open(
                &mut app,
                RangePickerConfig {
                    value: Some(value),
                    constraints: DateConstraints::new().disabled_dates([ymd(2028, 2, 10)]),
                    ..RangePickerConfig::default()
                },
            );
            if locale != "en" {
                fixture.set_locale(locale);
            }
            let keys_hint = fixture
                .visual
                .read(|cx| yard_i18n::t(cx, "yard_ui.date_picker_keys").to_string());

            fixture.open_calendar();
            let open_status = polite_status_text(&mut fixture);
            assert!(
                open_status.contains(&keys_hint) && open_status.contains(day_blackout),
                "{locale}: opening controlled range with disabled end must keep day reason ({day_blackout:?}) with hint ({keys_hint:?}), got {open_status:?}"
            );
            assert!(
                !open_status.contains(range_blackout),
                "{locale}: opening controlled range with disabled end must not use interior range reason ({range_blackout:?}), got {open_status:?}"
            );
        }
    }
}
