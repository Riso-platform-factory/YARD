yard_log_capture::install_before_main!();

#[path = "support/virtual_list.rs"]
mod base;
#[path = "support/virtual_list_interaction.rs"]
mod interaction;

use base::open_list;
use gpui::{
    AppContext, ElementId, InteractiveElement, ParentElement, Styled, TestAppContext, div, px,
};
use interaction::{click_selector, draw, focus_list, press_key};
use std::collections::BTreeMap;
use tracing::Level;
use yard_ui::{Label, VirtualList, VirtualListRow};

#[gpui::test]
fn virtual_list_activation_and_movement_logging_with_no_leaks(cx: &mut TestAppContext) {
    const SECRET_LIST_ID: &str = "secret-vlist-c-id";
    const SECRET_LIST_NAME: &str = "secret-vlist-c-name";
    const SECRET_ITEM_ID: &str = "secret-vlist-c-item-id";
    const SECRET_ROW_TEXT: &str = "secret-vlist-c-row-text";
    const SECRET_ARIA_LABEL: &str = "secret-vlist-c-aria-label";

    yard_log_capture::capture_logs(|trace| {
        let list = cx.update(|cx| {
            yard_ui::init(cx);
            cx.new(|cx| {
                VirtualList::new(
                    SECRET_LIST_ID,
                    SECRET_LIST_NAME,
                    8,
                    |index, _| ElementId::Name(format!("{SECRET_ITEM_ID}-{index}").into()),
                    |index, _, _, _| {
                        VirtualListRow::new(
                            div()
                                .debug_selector(move || format!("ROW/{index}"))
                                .w_full()
                                .h(px(30.))
                                .child(Label::new(format!("{SECRET_ROW_TEXT} {index}"))),
                        )
                        .aria_label(format!("{SECRET_ARIA_LABEL} {index}"))
                    },
                    cx,
                )
            })
        });
        let mut visual = open_list(cx, list.clone(), 320., 260.);
        draw(&mut visual);
        focus_list(&mut visual, &list);

        // 1. Active row movement logs at TRACE only, with no lifecycle group opened.
        let groups_before_move = trace.groups().len();
        let lines_before_move = trace.lines().len();
        press_key(&mut visual, "down");
        press_key(&mut visual, "down");
        press_key(&mut visual, "up");
        let groups_after_move = trace.groups().len();
        let lines_after_move = trace.lines().len();

        // 2. Keyboard activation via Enter (row 1) and Space (row 2).
        press_key(&mut visual, "enter");
        press_key(&mut visual, "down");
        press_key(&mut visual, "space");

        // 3. Pointer click activation on row 4.
        click_selector(&mut visual, "ROW/4");

        let groups = trace.groups();
        let lines = trace.lines();

        // Active movement must open no virtual-list-* groups and must emit TRACE lines only.
        let move_groups: Vec<_> = groups[groups_before_move..groups_after_move]
            .iter()
            .filter(|group| group.name.starts_with("virtual-list"))
            .collect();
        assert!(
            move_groups.is_empty(),
            "active movement must not open virtual-list groups: {move_groups:?}"
        );
        let move_lines: Vec<_> = lines[lines_before_move..lines_after_move]
            .iter()
            .filter(|line| line.target.contains("virtual_list"))
            .collect();
        assert!(
            !move_lines.is_empty(),
            "active movement must emit TRACE events from virtual_list"
        );
        assert!(
            move_lines
                .iter()
                .all(|line| line.level == Level::TRACE && line.group.is_none()),
            "active movement logs must be TRACE outside any group: {move_lines:?}"
        );
        let active_move_lines: Vec<_> = move_lines
            .iter()
            .filter(|line| line.message.to_lowercase().contains("active"))
            .collect();
        assert!(
            active_move_lines.len() >= 3,
            "expected active movement TRACE log for each arrow move (down, down, up): {move_lines:?}"
        );

        // virtual-list-activate{index, via}: Enter (1, key), Space (2, key), Click (4, click).
        let activations: Vec<_> = groups
            .iter()
            .filter(|group| group.name == "virtual-list-activate")
            .collect();
        assert_eq!(
            activations.len(),
            3,
            "expected 3 virtual-list-activate groups (enter, space, click): {activations:?}"
        );
        let expected = [("1", "key"), ("2", "key"), ("4", "click")];
        for (group, (index, via)) in activations.into_iter().zip(expected) {
            assert_eq!(group.level, Level::INFO);
            assert_eq!(
                group.fields,
                BTreeMap::from([("index".into(), index.into()), ("via".into(), via.into())]),
                "unexpected fields on virtual-list-activate group: {group:?}"
            );
            let group_lines = trace.lines_in(group);
            assert!(
                group_lines.iter().any(|line| line.level == Level::DEBUG),
                "virtual-list-activate must log at DEBUG inside its group: {group_lines:?}"
            );
            assert!(
                group_lines
                    .iter()
                    .all(|line| line.level != Level::WARN && line.level != Level::ERROR),
                "virtual-list-activate must not warn or error: {group_lines:?}"
            );
        }

        // No ERROR events in tracing or diagnostics.
        let yard_errors: Vec<_> = lines
            .iter()
            .filter(|line| line.target.starts_with("yard_ui") && line.level == Level::ERROR)
            .collect();
        assert!(yard_errors.is_empty(), "unexpected ERRORs: {yard_errors:?}");
        let diagnostics = trace.records();
        assert!(
            diagnostics
                .iter()
                .all(|record| !(record.level == log::Level::Error
                    && record.target.contains("yard_ui"))),
            "unexpected diagnostic ERRORs: {diagnostics:?}"
        );

        // No row text, aria_label, list id/name, or item id appears in any log line.
        trace.assert_absent(
            &[
                SECRET_LIST_ID,
                SECRET_LIST_NAME,
                SECRET_ITEM_ID,
                SECRET_ROW_TEXT,
                SECRET_ARIA_LABEL,
            ],
            "virtual list secret leaked into logs",
        );
    });
}
