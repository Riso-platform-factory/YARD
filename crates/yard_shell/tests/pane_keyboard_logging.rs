//! Logging tests for keyboard pane split, move, and resize actions.

#[path = "support/pane_keyboard.rs"]
mod support;

use gpui::{TestAppContext, px, rems, size};
use std::collections::BTreeMap;
use support::*;
use yard_log_capture::{TraceGroup, TraceLine};
use yard_shell::{self as shell, Extension, SizeHints};

yard_log_capture::install_before_main!();

fn action_field(group: &TraceGroup) -> Option<&str> {
    group.fields.get("action").map(|v| v.trim_matches('"'))
}

fn reason_field(line: &TraceLine) -> Option<&str> {
    line.fields
        .get("reason")
        .map(|v| v.trim_matches('"'))
        .filter(|v| !v.is_empty())
}

fn collect_layout_action_groups(groups: &[TraceGroup]) -> Vec<&TraceGroup> {
    groups
        .iter()
        .filter(|g| g.target.starts_with("yard_shell") && g.name == "layout-action")
        .collect()
}

fn assert_no_warn_or_error(
    groups: &[TraceGroup],
    lines: &[TraceLine],
    records: &[yard_log_capture::DiagnosticRecord],
) {
    assert!(
        !lines
            .iter()
            .any(|line| line.level == tracing::Level::WARN || line.level == tracing::Level::ERROR),
        "unexpected WARN/ERROR tracing line: {lines:#?}"
    );
    assert!(
        records.is_empty(),
        "unexpected diagnostic log record: {records:#?}"
    );
    for group in collect_layout_action_groups(groups) {
        assert!(
            group.entered,
            "`layout-action` group must be entered: {group:#?}"
        );
        assert_eq!(
            group.level,
            tracing::Level::INFO,
            "`layout-action` group must be INFO: {group:#?}"
        );
    }
}

#[gpui::test]
fn successful_pane_keyboard_actions_open_one_layout_action_group_each(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let expected_actions = [
        "SplitRight",
        "MoveTabLeft",
        "GrowPaneWidth",
        "ShrinkPaneWidth",
        "GrowPaneHeight",
        "ShrinkPaneHeight",
        "ResetPaneSizes",
    ];

    let (groups, lines, records) = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let cards = Cards::default();
        app.update(|cx| {
            yard_ui::init(cx);
            shell::bind_default_keys(cx);
            shell::set_layout_file(cx, file.clone());
            let ext = Extension::new(cx, "tour").unwrap();
            register_card(cx, &ext, "tour.card", &cards);
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "nested", "yard.tabs", "root", "children");
            ext.place(cx, "a", "tour.card", "nested", "children");
            ext.place(cx, "b", "tour.card", "nested", "children");
            ext.place(cx, "col", "yard.column", "root", "children");
            ext.place(cx, "top", "tour.card", "col", "children");
            ext.place(cx, "bottom", "tour.card", "col", "children");
        });
        let window = open_window(&mut app, size(px(900.), px(600.)));

        select_and_focus_tab(window, &mut app, "nested", "b");
        dispatch_action(window, &mut app, "yard::SplitRight");
        dispatch_action(window, &mut app, "yard::MoveTabLeft");

        focus_card(window, &mut app, "top");
        dispatch_action(window, &mut app, "yard::GrowPaneWidth");
        dispatch_action(window, &mut app, "yard::ShrinkPaneWidth");
        dispatch_action(window, &mut app, "yard::GrowPaneHeight");
        dispatch_action(window, &mut app, "yard::ShrinkPaneHeight");
        dispatch_action(window, &mut app, "yard::GrowPaneWidth");
        dispatch_action(window, &mut app, "yard::ResetPaneSizes");

        let groups = trace.groups();
        let lines: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|l| l.target.starts_with("yard_shell") && l.level != tracing::Level::TRACE)
            .collect();
        let records: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|r| r.target.starts_with("yard_shell"))
            .collect();
        (groups, lines, records)
    });

    assert_no_warn_or_error(&groups, &lines, &records);

    let action_groups = collect_layout_action_groups(&groups);
    assert_eq!(
        action_groups.len(),
        expected_actions.len() + 1,
        "one layout-action group per dispatched action: {action_groups:#?}"
    );
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for group in &action_groups {
        let name = action_field(group).expect("layout-action group has action field");
        *counts.entry(name).or_default() += 1;
    }
    for action in expected_actions {
        let expected_count = if action == "GrowPaneWidth" { 2 } else { 1 };
        assert_eq!(
            counts.get(action).copied().unwrap_or(0),
            expected_count,
            "expected {expected_count} layout-action group(s) for {action}: {counts:#?}"
        );
    }
    assert!(
        !lines
            .iter()
            .any(|line| line.level == tracing::Level::INFO && reason_field(line).is_some()),
        "successful actions must not log refusals: {lines:#?}"
    );
}

#[gpui::test]
fn refused_pane_keyboard_actions_log_info_with_reason_and_no_warn_or_error(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut dispatched: Vec<&'static str> = Vec::new();

    let (groups, lines, records) = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let cards = Cards::default();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            shell::bind_default_keys(cx);
            shell::set_layout_file(cx, file.clone());
            let ext = Extension::new(cx, "tour").unwrap();
            ext.size_hints(
                cx,
                "tour.wide",
                SizeHints {
                    min: size(rems(20.), rems(6.25)),
                    preferred: size(None, None),
                },
            );
            register_card(cx, &ext, "tour.card", &cards);
            register_card(cx, &ext, "tour.wide", &cards);
            register_page(cx, &ext, "p1");
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "tabs", "yard.tabs", "root", "children");
            ext.place(cx, "only", "tour.wide", "tabs", "children");
            ext.place(cx, "bare", "tour.card", "root", "children");
            ext
        });
        let window = open_window(&mut app, size(px(400.), px(600.)));

        // No focused node.
        for (name, short) in [
            ("yard::SplitRight", "SplitRight"),
            ("yard::GrowPaneWidth", "GrowPaneWidth"),
            ("yard::ResetPaneSizes", "ResetPaneSizes"),
        ] {
            dispatch_action(window, &mut app, name);
            dispatched.push(short);
        }

        // Focused node with no tabs container and no column around it; no room to grow;
        // nothing to reset.
        focus_card(window, &mut app, "bare");
        for (name, short) in [
            ("yard::SplitRight", "SplitRight"),
            ("yard::GrowPaneHeight", "GrowPaneHeight"),
            ("yard::GrowPaneWidth", "GrowPaneWidth"),
            ("yard::ResetPaneSizes", "ResetPaneSizes"),
        ] {
            dispatch_action(window, &mut app, name);
            dispatched.push(short);
        }

        // Only shown tab: split and move with nothing on that side refused.
        select_and_focus_tab(window, &mut app, "tabs", "only");
        for (name, short) in [
            ("yard::SplitRight", "SplitRight"),
            ("yard::MoveTabLeft", "MoveTabLeft"),
        ] {
            dispatch_action(window, &mut app, name);
            dispatched.push(short);
        }

        // Zoomed: split, move, grow, and reset refused.
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| ext.set_zoomed(window, cx, "tabs"))
            .unwrap();
        draw(window, &mut app);
        for (name, short) in [
            ("yard::SplitRight", "SplitRight"),
            ("yard::MoveTabRight", "MoveTabRight"),
            ("yard::GrowPaneWidth", "GrowPaneWidth"),
            ("yard::ResetPaneSizes", "ResetPaneSizes"),
        ] {
            dispatch_action(window, &mut app, name);
            dispatched.push(short);
        }
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| ext.zoom_out(window, cx))
            .unwrap();
        draw(window, &mut app);

        // Under an open page: split, grow, and reset refused.
        open_page(window, &mut app, &ext, "p1");
        for (name, short) in [
            ("yard::SplitRight", "SplitRight"),
            ("yard::GrowPaneWidth", "GrowPaneWidth"),
            ("yard::ResetPaneSizes", "ResetPaneSizes"),
        ] {
            dispatch_action(window, &mut app, name);
            dispatched.push(short);
        }

        let groups = trace.groups();
        let lines: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|l| l.target.starts_with("yard_shell") && l.level != tracing::Level::TRACE)
            .collect();
        let records: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|r| r.target.starts_with("yard_shell"))
            .collect();
        (groups, lines, records)
    });

    assert_no_warn_or_error(&groups, &lines, &records);

    let action_groups = collect_layout_action_groups(&groups);
    assert_eq!(
        action_groups.len(),
        dispatched.len(),
        "one layout-action group per refused action: {action_groups:#?}"
    );
    for (group, expected_action) in action_groups.iter().zip(&dispatched) {
        assert_eq!(
            action_field(group),
            Some(*expected_action),
            "layout-action group name matches dispatched action"
        );
        let refusals: Vec<_> = lines
            .iter()
            .filter(|line| {
                line.group == Some(group.id)
                    && line.level == tracing::Level::INFO
                    && reason_field(line).is_some()
            })
            .collect();
        assert_eq!(
            refusals.len(),
            1,
            "expected one INFO refusal with reason inside {expected_action}: {lines:#?}"
        );
    }
}
