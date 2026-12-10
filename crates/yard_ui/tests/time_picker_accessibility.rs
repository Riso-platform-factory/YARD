#![cfg(feature = "dev")]

//! Accessibility contract tests for `TimePicker`
//! (`docs/src/development/date-pickers.md`, part B).

#[allow(dead_code)]
#[path = "support/time_picker.rs"]
mod support;

use gpui::{
    TestAppContext,
    accesskit::{Action, ActionData, Invalid, Live, Role, Toggled},
};
use support::{
    Fixture, TimePickerConfig, focused_node, hm, nodes_with_role, period_choices, radio_buttons,
    radio_groups, spin_buttons, status_nodes,
};
use yard_i18n::day_period_labels_for;
use yard_ui::TimeConstraints;

#[gpui::test]
fn segments_are_spin_buttons_with_value_bounds_and_increment_decrement_set_actions(
    cx: &mut TestAppContext,
) {
    // 1. 12-hour clock (en): hour 1..=12, minute 0..=59.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                label: "Meeting time".into(),
                value: Some(hm(13, 15)), // 1:15 PM
                constraints: TimeConstraints::new().min(hm(9, 0)).max(hm(17, 30)),
                ..TimePickerConfig::default()
            },
        );

        let tree = fixture.a11y_snapshot();
        let groups = nodes_with_role(&tree, Role::Group);
        assert!(
            groups
                .iter()
                .any(|(_, node)| node.label() == Some("Meeting time")),
            "picker root group must carry the component label"
        );

        let spins = spin_buttons(&tree);
        assert_eq!(
            spins.len(),
            2,
            "time picker must expose exactly 2 spin buttons (hour and minute)"
        );
        let expected = [(1., 1., 12., "hour"), (15., 0., 59., "minute")];
        for ((_, node), (value, min, max, kind)) in spins.iter().zip(expected) {
            assert_eq!(node.role(), Role::SpinButton, "{kind}");
            assert!(
                node.label().is_some_and(|l| !l.trim().is_empty()),
                "{kind} spinbutton must have a localized label"
            );
            assert!(
                node.value().is_some_and(|v| !v.trim().is_empty()),
                "{kind} spinbutton must expose a string value"
            );
            assert_eq!(node.numeric_value(), Some(value), "{kind} numeric_value");
            assert_eq!(node.min_numeric_value(), Some(min), "{kind} min");
            assert_eq!(node.max_numeric_value(), Some(max), "{kind} max");
            assert_eq!(node.numeric_value_step(), Some(1.), "{kind} step");
            for action in [Action::Increment, Action::Decrement, Action::SetValue] {
                assert!(
                    node.supports_action(action),
                    "{kind} spinbutton must support {action:?}"
                );
            }
        }

        let (hour_id, _) = spins[0];
        let (minute_id, _) = spins[1];

        // Increment hour 1 PM -> 2 PM (14:15).
        assert!(fixture.dispatch_a11y(hour_id, Action::Increment, None));
        assert_eq!(fixture.changes(), vec![Some(hm(14, 15))]);

        // Decrement minute 15 -> 14 (14:14).
        fixture.clear_changes();
        assert!(fixture.dispatch_a11y(minute_id, Action::Decrement, None));
        assert_eq!(fixture.changes(), vec![Some(hm(14, 14))]);

        // SetValue with NumericValue sets hour to 5 PM (17:14).
        fixture.clear_changes();
        assert!(fixture.dispatch_a11y(
            hour_id,
            Action::SetValue,
            Some(ActionData::NumericValue(5.)),
        ));
        assert_eq!(fixture.changes(), vec![Some(hm(17, 14))]);

        // SetValue with string Value sets minute to "30" (17:30, inclusive max).
        fixture.clear_changes();
        assert!(fixture.dispatch_a11y(
            minute_id,
            Action::SetValue,
            Some(ActionData::Value("30".into())),
        ));
        assert_eq!(fixture.changes(), vec![Some(hm(17, 30))]);

        // Shared validation: Increment minute at max 17:30 -> 17:31 refused, never wrapped/clamped.
        fixture.clear_changes();
        fixture.dispatch_a11y(minute_id, Action::Increment, None);
        assert!(
            fixture.changes().is_empty(),
            "accessible Increment past max must be refused"
        );
        assert_eq!(fixture.value(), Some(hm(17, 30)));

        // Impossible SetValue inputs in 12h (hour 0, hour 13, minute 60, non-numeric) are refused.
        for (target, data, label) in [
            (hour_id, ActionData::NumericValue(0.), "12h hour 0"),
            (hour_id, ActionData::NumericValue(13.), "12h hour 13"),
            (minute_id, ActionData::NumericValue(60.), "minute 60"),
            (minute_id, ActionData::Value("abc".into()), "non-numeric"),
        ] {
            fixture.clear_changes();
            fixture.dispatch_a11y(target, Action::SetValue, Some(data));
            assert!(
                fixture.changes().is_empty(),
                "{label}: impossible accessible SetValue must be refused"
            );
            assert_eq!(fixture.value(), Some(hm(17, 30)));
        }
    }

    // 2. 24-hour clocks (vi and fa-IR): hour 0..=23, minute 0..=59; Persian digit SetValue in fa-IR.
    for tag in ["vi", "fa-IR"] {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(hm(13, 15)),
                constraints: TimeConstraints::new().min(hm(9, 0)).max(hm(17, 30)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale(tag);

        let tree = fixture.a11y_snapshot();
        let spins = spin_buttons(&tree);
        assert_eq!(spins.len(), 2, "{tag}: 2 spin buttons");
        assert_eq!(spins[0].1.numeric_value(), Some(13.), "{tag}: hour value");
        assert_eq!(spins[0].1.min_numeric_value(), Some(0.), "{tag}: hour min");
        assert_eq!(spins[0].1.max_numeric_value(), Some(23.), "{tag}: hour max");
        assert_eq!(spins[1].1.numeric_value(), Some(15.), "{tag}: minute value");
        assert_eq!(
            spins[1].1.min_numeric_value(),
            Some(0.),
            "{tag}: minute min"
        );
        assert_eq!(
            spins[1].1.max_numeric_value(),
            Some(59.),
            "{tag}: minute max"
        );

        let (hour_id, _) = spins[0];
        let hour_text = if tag == "fa-IR" { "۰۹" } else { "09" };
        assert!(fixture.dispatch_a11y(
            hour_id,
            Action::SetValue,
            Some(ActionData::Value(hour_text.into())),
        ));
        assert_eq!(
            fixture.changes(),
            vec![Some(hm(9, 15))],
            "{tag}: accessible SetValue({hour_text:?}) must commit 09:15"
        );

        // Out-of-bounds (08:15) and impossible (24:15) SetValue refused.
        fixture.clear_changes();
        fixture.dispatch_a11y(hour_id, Action::Decrement, None);
        assert!(
            fixture.changes().is_empty(),
            "{tag}: Decrement to 08:15 below min must be refused"
        );
        fixture.dispatch_a11y(
            hour_id,
            Action::SetValue,
            Some(ActionData::NumericValue(24.)),
        );
        assert!(
            fixture.changes().is_empty(),
            "{tag}: SetValue 24 in 24h clock must be refused"
        );
        assert_eq!(fixture.value(), Some(hm(9, 15)));
    }
}

#[gpui::test]
fn am_pm_is_a_named_two_choice_control_only_in_12_hour_locales(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        TimePickerConfig {
            value: Some(hm(9, 15)), // 9:15 AM
            constraints: TimeConstraints::new().min(hm(0, 0)).max(hm(23, 59)),
            ..TimePickerConfig::default()
        },
    );

    // 1. In en (12h): named RadioGroup with 2 RadioButtons (AM, PM).
    let tree = fixture.a11y_snapshot();
    let ((_, group), options) = period_choices(&tree).expect("en must expose AM/PM RadioGroup");
    assert_eq!(group.role(), Role::RadioGroup);
    assert!(
        group.label().is_some_and(|l| !l.trim().is_empty()),
        "AM/PM group must be named"
    );
    assert_eq!(group.size_of_set(), Some(2));
    assert_eq!(options.len(), 2, "AM/PM must be a two-choice control");

    let (am_id, am) = options[0];
    let (pm_id, pm) = options[1];
    assert_eq!(am.role(), Role::RadioButton);
    assert_eq!(pm.role(), Role::RadioButton);
    assert_eq!(am.label(), Some("AM"));
    assert_eq!(pm.label(), Some("PM"));
    assert_eq!(am.position_in_set(), Some(0));
    assert_eq!(pm.position_in_set(), Some(1));
    assert_eq!(am.size_of_set(), Some(2));
    assert_eq!(pm.size_of_set(), Some(2));
    assert_eq!(am.is_selected(), Some(true));
    assert_eq!(am.toggled(), Some(Toggled::True));
    assert_eq!(pm.is_selected(), Some(false));
    assert_eq!(pm.toggled(), Some(Toggled::False));
    assert!(am.supports_action(Action::Click));
    assert!(pm.supports_action(Action::Click));

    // Accessible Click on PM switches 9:15 AM -> 9:15 PM (21:15).
    assert!(fixture.dispatch_a11y(pm_id, Action::Click, None));
    assert_eq!(fixture.changes(), vec![Some(hm(21, 15))]);
    let after_pm = fixture.a11y_snapshot();
    let (_, after_options) = period_choices(&after_pm).expect("AM/PM after PM click");
    assert_eq!(after_options[0].1.is_selected(), Some(false));
    assert_eq!(after_options[0].1.toggled(), Some(Toggled::False));
    assert_eq!(after_options[1].1.is_selected(), Some(true));
    assert_eq!(after_options[1].1.toggled(), Some(Toggled::True));

    // Noon (12:00 PM) -> AM commits midnight (00:00); midnight -> PM commits noon (12:00).
    fixture.set_value(Some(hm(12, 0)));
    fixture.clear_changes();
    assert!(fixture.dispatch_a11y(am_id, Action::Click, None));
    assert_eq!(fixture.changes(), vec![Some(hm(0, 0))]);
    fixture.clear_changes();
    assert!(fixture.dispatch_a11y(pm_id, Action::Click, None));
    assert_eq!(fixture.changes(), vec![Some(hm(12, 0))]);

    // Shared validation: AM -> PM refuses when result is outside max (10:00 AM -> 22:00 > 17:30).
    fixture.set_value(Some(hm(10, 0)));
    fixture.set_constraints(TimeConstraints::new().min(hm(9, 0)).max(hm(17, 30)));
    fixture.clear_changes();
    fixture.dispatch_a11y(pm_id, Action::Click, None);
    assert!(
        fixture.changes().is_empty(),
        "accessible PM click past max must be refused"
    );
    assert_eq!(fixture.value(), Some(hm(10, 0)));

    // 2. In ar-EG (12h): two-choice control uses localized Arabic AM/PM labels.
    fixture.set_locale("ar-EG");
    let ar_tree = fixture.a11y_snapshot();
    let (_, ar_options) = period_choices(&ar_tree).expect("ar-EG must expose AM/PM RadioGroup");
    let [ar_am, ar_pm] = day_period_labels_for("ar-EG");
    assert_eq!(ar_options[0].1.label(), Some(ar_am.as_str()));
    assert_eq!(ar_options[1].1.label(), Some(ar_pm.as_str()));

    // 3. In vi and fa-IR (24h): no AM/PM RadioGroup or RadioButton exists.
    for tag in ["vi", "fa-IR"] {
        fixture.set_locale(tag);
        let tree = fixture.a11y_snapshot();
        assert!(
            radio_groups(&tree).is_empty(),
            "{tag}: 24-hour clock must not expose an AM/PM RadioGroup"
        );
        assert!(
            radio_buttons(&tree).is_empty(),
            "{tag}: 24-hour clock must not expose AM/PM RadioButtons"
        );
    }

    // 4. Disabled picker marks both AM/PM choices disabled and refuses Click.
    fixture.set_locale("en");
    fixture.set_disabled(true);
    fixture.clear_changes();
    let disabled_tree = fixture.a11y_snapshot();
    let (_, disabled_options) = period_choices(&disabled_tree).expect("disabled AM/PM choices");
    for (id, opt) in disabled_options {
        assert!(opt.is_disabled());
        assert!(!opt.supports_action(Action::Click));
        assert!(!fixture.dispatch_a11y(id, Action::Click, None));
    }
    assert!(fixture.changes().is_empty());
}

#[gpui::test]
fn refused_edit_keeps_focus_exposes_reason_description_and_announces_politely_once(
    cx: &mut TestAppContext,
) {
    for help in [None, Some("Enter a time during business hours")] {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(hm(10, 15)), // 10:15 AM
                constraints: TimeConstraints::new().min(hm(9, 0)).max(hm(17, 30)),
                help: help.map(Into::into),
                ..TimePickerConfig::default()
            },
        );

        // Focus minute segment and verify clean initial state.
        fixture.click("segment/minute");
        let minute_focus = fixture.focused().expect("minute segment focused");
        let before = fixture.a11y_snapshot();
        let (_, before_minute) = focused_node(&before).expect("focused minute spinbutton");
        assert_eq!(before_minute.role(), Role::SpinButton);
        assert_eq!(before_minute.invalid(), None);
        assert!(
            status_nodes(&before).is_empty(),
            "help={help:?}: no refusal status should exist before an invalid edit"
        );
        if let Some(help_text) = help {
            assert!(
                before_minute
                    .description()
                    .is_some_and(|desc| desc.contains(help_text)),
                "resting segment should associate help text {help_text:?}, got {:?}",
                before_minute.description()
            );
        }

        // 1. Type impossible minute "60" and press Enter: focus stays, invalid + description + 1 polite announcement.
        fixture.type_text("60");
        fixture.key("enter");
        assert!(fixture.changes().is_empty());
        assert_eq!(
            fixture.focused(),
            Some(minute_focus.clone()),
            "help={help:?}: refused minute segment must keep real window focus"
        );

        let after = fixture.a11y_snapshot();
        let (_, focused_minute) = focused_node(&after).expect("focused minute after refusal");
        assert_eq!(focused_minute.role(), Role::SpinButton);
        assert_eq!(focused_minute.invalid(), Some(Invalid::True));
        let desc = focused_minute
            .description()
            .expect("refused segment must carry accessible description");
        assert!(!desc.trim().is_empty());

        let polite: Vec<_> = status_nodes(&after)
            .into_iter()
            .filter(|(_, node)| node.live() == Some(Live::Polite))
            .collect();
        assert_eq!(
            polite.len(),
            1,
            "help={help:?}: refused edit must emit exactly one polite announcement, got {}",
            polite.len()
        );
        let (_, status) = polite[0];
        let reason = status
            .label()
            .expect("polite refusal status must expose name (label)");
        assert!(!reason.trim().is_empty());
        assert_eq!(
            status.value(),
            Some(reason),
            "polite refusal status must expose identical text as both name and value"
        );
        assert!(
            desc.contains(reason),
            "help={help:?}: refused segment description ({desc:?}) must carry refusal reason ({reason:?})"
        );
        if let Some(help_text) = help {
            assert!(
                desc.contains(help_text),
                "help={help:?}: refused segment description ({desc:?}) should preserve help text ({help_text:?})"
            );
        }

        // Redrawing does not duplicate the polite announcement.
        fixture.step_frames(2);
        let redrawn = fixture.a11y_snapshot();
        let polite_after_redraw: Vec<_> = status_nodes(&redrawn)
            .into_iter()
            .filter(|(_, node)| node.live() == Some(Live::Polite))
            .collect();
        assert_eq!(
            polite_after_redraw.len(),
            1,
            "help={help:?}: redrawing must not duplicate the polite announcement"
        );

        // Escape cancels the invalid draft and clears invalid, refusal description, and polite status.
        fixture.key("escape");
        let cleared = fixture.a11y_snapshot();
        let (_, cleared_minute) = focused_node(&cleared).expect("minute after Escape");
        assert_eq!(cleared_minute.invalid(), None);
        assert!(
            cleared_minute
                .description()
                .is_none_or(|d| !d.contains(reason)),
            "help={help:?}: Escape must remove refusal reason from description"
        );
        assert!(
            status_nodes(&cleared).is_empty(),
            "help={help:?}: Escape must remove the polite refusal status"
        );

        // 2. Out-of-bounds edit via AM/PM switch (10:15 AM -> 10:15 PM > 17:30) also keeps focus on period with reason & polite announcement.
        fixture.click("segment/hour");
        fixture.key("right"); // minute
        fixture.key("right"); // period
        let period_focus = fixture.focused().expect("period focus");
        fixture.key("down"); // AM -> PM
        fixture.key("enter");
        assert!(fixture.changes().is_empty());
        assert_eq!(
            fixture.focused(),
            Some(period_focus),
            "help={help:?}: refused AM/PM edit must keep focus on period control"
        );
        let period_refused = fixture.a11y_snapshot();
        let (_, focused_period) = focused_node(&period_refused).expect("focused period node");
        assert!(
            matches!(focused_period.role(), Role::RadioGroup | Role::RadioButton),
            "help={help:?}: focus must stay on AM/PM control, got {:?}",
            focused_period.role()
        );
        let period_polite: Vec<_> = status_nodes(&period_refused)
            .into_iter()
            .filter(|(_, node)| node.live() == Some(Live::Polite))
            .collect();
        assert_eq!(period_polite.len(), 1);
        let period_reason = period_polite[0].1.label().expect("period refusal reason");
        assert_eq!(period_polite[0].1.value(), Some(period_reason));
        let period_desc = focused_period
            .description()
            .or_else(|| {
                radio_groups(&period_refused)
                    .first()
                    .and_then(|(_, g)| g.description())
            })
            .expect("refused period control must carry refusal reason as description");
        assert!(
            period_desc.contains(period_reason),
            "help={help:?}: period description ({period_desc:?}) must carry refusal reason ({period_reason:?})"
        );
    }
}

#[gpui::test]
fn rendered_tree_tracks_real_focus_mounted_bounds_and_routes_clear_action(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        TimePickerConfig {
            value: Some(hm(13, 15)),
            ..TimePickerConfig::default()
        },
    );

    // When focus is outside the picker (on `before`), rendered tree must not claim an inner node is focused.
    fixture.focus_before();
    let unfocused = fixture.a11y_snapshot();
    assert!(
        !matches!(
            focused_node(&unfocused).map(|(_, n)| n.role()),
            Some(Role::SpinButton | Role::RadioGroup | Role::RadioButton | Role::Button)
        ),
        "unfocused picker must not report an inner control as focused: {:?}",
        focused_node(&unfocused).map(|(_, n)| (n.role(), n.label()))
    );

    // Stepping across hour -> minute -> period updates real FocusHandle and rendered tree focus with mounted bounds.
    fixture.click("segment/hour");
    let hour_focus = fixture.focused().expect("hour focus");
    let hour_tree = fixture.a11y_snapshot();
    let (hour_id, hour_node) = focused_node(&hour_tree).expect("hour a11y focus");
    assert_eq!(hour_node.role(), Role::SpinButton);
    assert!(hour_node.bounds().is_some());

    fixture.key("right");
    let minute_focus = fixture.focused().expect("minute focus");
    assert_ne!(minute_focus, hour_focus);
    let minute_tree = fixture.a11y_snapshot();
    let (minute_id, minute_node) = focused_node(&minute_tree).expect("minute a11y focus");
    assert_eq!(minute_node.role(), Role::SpinButton);
    assert_ne!(minute_id, hour_id);
    assert!(minute_node.bounds().is_some());

    fixture.key("right");
    let period_focus = fixture.focused().expect("period focus");
    assert_ne!(period_focus, minute_focus);
    let period_tree = fixture.a11y_snapshot();
    let (_, period_node) = focused_node(&period_tree).expect("period a11y focus");
    assert!(matches!(
        period_node.role(),
        Role::RadioGroup | Role::RadioButton
    ));
    assert!(period_node.bounds().is_some());

    // Moving window focus outside immediately updates the rendered tree snapshot.
    let before = fixture.before.clone();
    fixture
        .visual
        .update(|window, cx| window.focus(&before, cx));
    let stolen = fixture.a11y_snapshot();
    assert!(!matches!(
        focused_node(&stolen).map(|(_, n)| n.role()),
        Some(Role::SpinButton | Role::RadioGroup | Role::RadioButton)
    ));

    // Clear button in rendered tree routes Action::Click and emits None.
    let (clear_id, clear_node) = nodes_with_role(&period_tree, Role::Button)
        .into_iter()
        .find(|(_, node)| node.label() == Some("Clear"))
        .expect("Clear button in rendered tree");
    assert!(clear_node.bounds().is_some());
    assert!(fixture.dispatch_a11y(clear_id, Action::Click, None));
    assert_eq!(fixture.changes(), vec![None]);
    assert_eq!(fixture.value(), None);
}

fn assert_a11y_edge_refused(
    fixture: &mut Fixture,
    expected_segment_id: gpui::accesskit::NodeId,
    expected_value: chrono::NaiveTime,
    expected_segment_num: f64,
    segment_index: usize,
    context: &str,
) {
    assert!(
        fixture.changes().is_empty(),
        "{context}: clock-edge a11y step must emit zero on_change calls"
    );
    assert_eq!(
        fixture.value(),
        Some(expected_value),
        "{context}: clock-edge a11y step must preserve owned value"
    );
    let err_sel = fixture.selector("error");
    assert!(
        fixture.try_bounds(&err_sel).is_some(),
        "{context}: clock-edge a11y step must display an inline refusal message"
    );
    let tree = fixture.a11y_snapshot();
    assert_eq!(
        spin_buttons(&tree)[segment_index].1.numeric_value(),
        Some(expected_segment_num),
        "{context}: segment value must stay unchanged"
    );
    let (focused_id, focused) = focused_node(&tree)
        .unwrap_or_else(|| panic!("{context}: refused segment must keep accessible focus"));
    assert_eq!(
        focused_id, expected_segment_id,
        "{context}: focus must stay on the refused spinbutton"
    );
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
        "{context}: clock-edge refusal must expose one polite status"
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
        "{context}: refused segment description ({:?}) must carry reason ({reason:?})",
        focused.description()
    );
}

#[gpui::test]
fn clock_edge_a11y_increment_and_decrement_refuse_with_focus_description_and_polite_status(
    cx: &mut TestAppContext,
) {
    // 1. 24-hour clock (vi): 23:59 Increment and 00:00 Decrement on minute and hour.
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

        let tree = fixture.a11y_snapshot();
        let spins = spin_buttons(&tree);
        let (hour_id, _) = spins[0];
        let (minute_id, _) = spins[1];

        fixture.clear_changes();
        fixture.dispatch_a11y(minute_id, Action::Increment, None);
        assert_a11y_edge_refused(&mut fixture, minute_id, hm(23, 59), 59., 1, "vi 23:59 min+");
        fixture.key("enter");
        assert!(
            fixture.changes().is_empty(),
            "vi 23:59 min+: Enter after refused a11y Increment must submit nothing new"
        );

        fixture.clear_changes();
        fixture.dispatch_a11y(hour_id, Action::Increment, None);
        assert_a11y_edge_refused(&mut fixture, hour_id, hm(23, 59), 23., 0, "vi 23:59 hour+");
        fixture.key("enter");
        assert!(
            fixture.changes().is_empty(),
            "vi 23:59 hour+: Enter after refused a11y Increment must submit nothing new"
        );

        fixture.set_value(Some(hm(0, 0)));
        fixture.clear_changes();
        fixture.dispatch_a11y(minute_id, Action::Decrement, None);
        assert_a11y_edge_refused(&mut fixture, minute_id, hm(0, 0), 0., 1, "vi 00:00 min-");
        fixture.key("enter");
        assert!(
            fixture.changes().is_empty(),
            "vi 00:00 min-: Enter after refused a11y Decrement must submit nothing new"
        );

        fixture.clear_changes();
        fixture.dispatch_a11y(hour_id, Action::Decrement, None);
        assert_a11y_edge_refused(&mut fixture, hour_id, hm(0, 0), 0., 0, "vi 00:00 hour-");
        fixture.key("enter");
        assert!(
            fixture.changes().is_empty(),
            "vi 00:00 hour-: Enter after refused a11y Decrement must submit nothing new"
        );
    }

    // 2. 12-hour clock (en): 12:59 PM Increment and 1:00 AM Decrement on hour and minute.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            TimePickerConfig {
                value: Some(hm(12, 59)), // 12:59 PM
                ..TimePickerConfig::default()
            },
        );

        let tree = fixture.a11y_snapshot();
        let spins = spin_buttons(&tree);
        let (hour_id, _) = spins[0];
        let (minute_id, _) = spins[1];

        fixture.clear_changes();
        fixture.dispatch_a11y(hour_id, Action::Increment, None);
        assert_a11y_edge_refused(
            &mut fixture,
            hour_id,
            hm(12, 59),
            12.,
            0,
            "en 12:59PM hour+",
        );
        let after = fixture.a11y_snapshot();
        assert_eq!(
            period_choices(&after).unwrap().1[1].1.is_selected(),
            Some(true)
        );
        fixture.key("enter");
        assert!(fixture.changes().is_empty());

        fixture.clear_changes();
        fixture.dispatch_a11y(minute_id, Action::Increment, None);
        assert_a11y_edge_refused(
            &mut fixture,
            minute_id,
            hm(12, 59),
            59.,
            1,
            "en 12:59PM min+",
        );
        fixture.key("enter");
        assert!(fixture.changes().is_empty());

        fixture.set_value(Some(hm(1, 0))); // 1:00 AM
        fixture.clear_changes();
        fixture.dispatch_a11y(hour_id, Action::Decrement, None);
        assert_a11y_edge_refused(&mut fixture, hour_id, hm(1, 0), 1., 0, "en 1:00AM hour-");
        let after = fixture.a11y_snapshot();
        assert_eq!(
            period_choices(&after).unwrap().1[0].1.is_selected(),
            Some(true)
        );
        fixture.key("enter");
        assert!(fixture.changes().is_empty());

        fixture.clear_changes();
        fixture.dispatch_a11y(minute_id, Action::Decrement, None);
        assert_a11y_edge_refused(&mut fixture, minute_id, hm(1, 0), 0., 1, "en 1:00AM min-");
        fixture.key("enter");
        assert!(fixture.changes().is_empty());
    }
}
