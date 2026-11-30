mod workbench_support;

use gpui::TestAppContext;
use tracing::Level;
use workbench_support::{ACTIVITY, PANEL, PRIMARY, dispatch, large_app, populated};
use yard_shell::is_hidden;
use yard_test::{TraceLine, capture_trace};

#[gpui::test]
fn workbench_focus_logs_show_fallback_and_empty_refusal_at_the_right_levels(
    cx: &mut TestAppContext,
) {
    capture_trace(|trace| {
        let app = large_app(cx, populated);
        let mut visual = app.visual(cx);

        for (action, part, level, outcome) in [
            (
                "yard::FocusPanel",
                PANEL,
                Level::DEBUG,
                ["show", "shown"].as_slice(),
            ),
            (
                "yard::TogglePanel",
                PANEL,
                Level::DEBUG,
                ["fall", "fell", "editor"].as_slice(),
            ),
            (
                "yard::FocusActivityBar",
                ACTIVITY,
                Level::INFO,
                ["empty"].as_slice(),
            ),
        ] {
            let start = trace.groups().len();
            dispatch(&mut visual, action);
            app.draw(cx);

            let groups = trace.groups();
            let events: Vec<TraceLine> = groups[start..]
                .iter()
                .filter(|group| {
                    group.name == "workbench-focus"
                        && group.fields.get("part").map(String::as_str) == Some(part)
                })
                .flat_map(|group| trace.lines_in(group))
                .collect();
            assert!(
                events.iter().any(|line| {
                    line.level == level
                        && std::iter::once(&line.message)
                            .chain(line.fields.values())
                            .any(|value| {
                                let value = value.to_lowercase();
                                outcome.iter().any(|word| value.contains(word))
                            })
                }),
                "{action}: expected {level} focus outcome {outcome:?} for {part}, got {events:?}; new spans: {:?}",
                &groups[start..]
            );
        }

        visual.update(|_, cx| {
            assert!(is_hidden(cx, PANEL));
            assert!(!is_hidden(cx, PRIMARY));
        });
        trace.assert_no_errors();
    });
}
