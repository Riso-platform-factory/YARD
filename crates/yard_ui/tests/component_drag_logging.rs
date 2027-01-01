yard_log_capture::install_before_main!();

#[path = "support/component_drag.rs"]
#[allow(
    dead_code,
    reason = "the behavior suite also inspects policy and accessibility"
)]
mod support;

use gpui::TestAppContext;
use std::collections::BTreeMap;
use support::{Fixture, ITEM_ID, KIND, PREVIEW_TEXT, TARGET_ID, TARGET_LABEL, outside_target};
use tracing::Level;
use yard_log_capture::{Trace, TraceLine};

#[gpui::test]
fn component_drag_logs_terminal_results_and_trace_hover_without_application_data(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::new(cx, true);
    let target = fixture.target_point();

    yard_log_capture::capture_logs(|trace| {
        fixture.start();
        let before_enter = hover_count(trace);
        fixture.move_drag(target);
        let after_enter = hover_count(trace);
        assert!(after_enter > before_enter, "hover entry must be logged");
        fixture.move_drag(outside_target());
        assert!(
            hover_count(trace) > after_enter,
            "hover exit must be logged"
        );
        fixture.move_drag(target);
        fixture.release(target);

        fixture.start();
        fixture.move_drag(target);
        fixture.visual.simulate_keystrokes("escape");
        fixture.draw();
        fixture.release(target);

        fixture.start();
        fixture.move_drag(target);
        fixture.move_drag(outside_target());
        fixture.release(outside_target());

        assert_eq!(fixture.deliveries.borrow().len(), 1);

        let all_groups = trace.groups();
        let groups: Vec<_> = all_groups
            .iter()
            .filter(|group| group.name == "component-drag")
            .collect();
        let expected = ["dropped", "cancelled", "cancelled"];
        assert_eq!(groups.len(), expected.len(), "one group per drag");
        for (group, result) in groups.into_iter().zip(expected) {
            assert_eq!(group.level, Level::INFO);
            let group_lines = trace.lines_in(group);
            let end = group_lines.last().expect("component-drag completion line");
            assert_eq!(end.level, Level::DEBUG);
            assert_eq!(end.fields.get("result").map(String::as_str), Some(result));
            assert_kind_if_present(&group.fields);
            for line in &group_lines {
                assert_kind_if_present(&line.fields);
            }
        }

        for line in trace.lines().into_iter().filter(is_hover) {
            assert_eq!(line.level, Level::TRACE);
        }

        trace.assert_absent(
            &[ITEM_ID, TARGET_ID, PREVIEW_TEXT, TARGET_LABEL],
            "application data in log output",
        );
    });
}

fn assert_kind_if_present(fields: &BTreeMap<String, String>) {
    if let Some(kind) = fields.get("kind") {
        assert_eq!(kind, KIND);
    }
}

fn is_hover(line: &TraceLine) -> bool {
    line.target.starts_with("yard_ui") && line.message.contains("hover")
}

fn hover_count(trace: &Trace) -> usize {
    trace.lines().into_iter().filter(is_hover).count()
}
