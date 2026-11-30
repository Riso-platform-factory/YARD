mod workbench_support;

use gpui::{App, MouseButton, TestAppContext, point, px};
use workbench_support::*;
use yard_shell::{Extension, inspect, is_hidden};
use yard_test::{capture_logs, capture_trace};

fn duplicate(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    ext.place(cx, PANEL, "probe.card", "app-root", "children");
}

#[gpui::test]
fn a_reserved_node_id_is_a_duplicate_at_placement_and_at_runtime(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let app = large_app(cx, duplicate);
        let mut visual = app.visual(cx);
        visual.update(|window, cx| {
            let before = inspect(cx);
            let ext = cx.global::<Probe>().0.clone();
            ext.add(window, cx, PRIMARY, "probe.card", "app-root", "children");
            assert_eq!(inspect(cx), before);
            assert_eq!(node(cx, PRIMARY).component, "yard.tabs");
            assert_eq!(node(cx, PANEL).component, "yard.tabs");
        });
        for id in [PANEL, PRIMARY] {
            assert!(
                trace
                    .records()
                    .iter()
                    .any(|record| record.level == log::Level::Error && record.message.contains(id)),
                "expected an ERROR identifying {id}: {:?}",
                trace.records()
            );
        }
    });
}

#[gpui::test]
fn workbench_place_traces_the_startup_layout_once(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let app = large_app(cx, root);
        let startup = trace.groups();
        assert_eq!(cx.windows().len(), 1);

        dispatch(&mut app.visual(cx), "yard::NewWindow");
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 2, "the second window opened");
        let after_open = trace.groups();
        let later_placements: Vec<_> = after_open[startup.len()..]
            .iter()
            .filter(|group| group.name == "workbench-place")
            .collect();
        assert!(
            later_placements.is_empty(),
            "opening the second window traced additional placement: {later_placements:?}"
        );

        let placements: Vec<_> = startup
            .iter()
            .filter(|group| group.name == "workbench-place")
            .collect();
        assert_eq!(
            placements.len(),
            1,
            "startup placement groups: {placements:?}"
        );
        let placed = placements[0];
        assert!(!placed.fields.contains_key("window"), "{placed:?}");
        let first_window = startup
            .iter()
            .find(|group| group.name == "window-open")
            .expect("first window-opening group");
        assert!(
            placed.id < first_window.id,
            "startup places nodes before the first window opens"
        );

        let placement_lines: Vec<_> = trace
            .lines_in(placed)
            .into_iter()
            .filter(|line| line.level == tracing::Level::DEBUG)
            .collect();
        assert_eq!(placement_lines.len(), 7, "{placement_lines:?}");
        for (part, shown) in [
            (FRAME, "true"),
            (ACTIVITY, "true"),
            (PRIMARY, "true"),
            (CENTER, "true"),
            (EDITOR, "true"),
            (PANEL, "false"),
            (SECONDARY, "false"),
        ] {
            assert!(
                placement_lines
                    .iter()
                    .any(
                        |line| line.fields.get("part").map(String::as_str) == Some(part)
                            && line.fields.get("shown").map(String::as_str) == Some(shown)
                    ),
                "{part} shown={shown}: {placement_lines:?}"
            );
        }
    });
}

#[gpui::test]
fn workbench_operations_trace_their_fields_and_report_drag_motion_at_trace(
    cx: &mut TestAppContext,
) {
    capture_trace(|trace| {
        let app = large_app(cx, tabs_in_editor);
        let mut visual = app.visual(cx);
        dispatch(&mut visual, "yard::TogglePanel");
        app.draw(cx);
        visual.update(|_, cx| assert!(!is_hidden(cx, PANEL)));
        let toggled = trace.group("workbench-toggle").expect("toggle span");
        assert_eq!(toggled.fields.get("part").map(String::as_str), Some(PANEL));
        assert_eq!(
            toggled.fields.get("shown").map(String::as_str),
            Some("true")
        );
        assert!(
            trace
                .lines_in(&toggled)
                .iter()
                .any(|line| line.level == tracing::Level::DEBUG)
        );

        for op in ["remove", "move", "wrap"] {
            let mark = trace.lines().len();
            if op == "wrap" {
                let side = bounds(&mut visual, PRIMARY);
                drag_tab(
                    cx,
                    &app,
                    &mut visual,
                    "TAB-draft",
                    point(side.left() + px(8.), side.center().y),
                );
            } else {
                visual.update(|_, cx| {
                    let ext = cx.global::<Probe>().0.clone();
                    if op == "remove" {
                        ext.remove(cx, PRIMARY);
                    } else {
                        ext.move_node(cx, PRIMARY, "app-root", "children", 0);
                    }
                });
            }
            let lines = trace.lines();
            assert!(
                lines[mark..]
                    .iter()
                    .any(|line| line.level == tracing::Level::INFO
                        && (line
                            .fields
                            .get("reason")
                            .is_some_and(|reason| !reason.is_empty())
                            || {
                                let message = line.message.to_lowercase();
                                ["frame", "workbench", "protected"]
                                    .iter()
                                    .any(|word| message.contains(word))
                            })),
                "{op} refusal explains why: {:?}",
                &lines[mark..]
            );
        }

        let from = sash(&mut visual, PRIMARY);
        visual.simulate_mouse_move(from, None, Default::default());
        visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
        let mark = trace.lines().len();
        let to = point(from.x + px(45.), from.y);
        visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
        app.draw(cx);
        let lines = trace.lines();
        let motion: Vec<_> = lines[mark..]
            .iter()
            .filter(|line| {
                let text = line.message.to_lowercase();
                (line.target.starts_with("yard_shell") || line.target.starts_with("yard_ui"))
                    && ["shares changed", "resize", "drag"]
                        .iter()
                        .any(|word| text.contains(word))
            })
            .collect();
        assert!(!motion.is_empty(), "the resize motion emits a trace event");
        assert!(
            motion
                .iter()
                .all(|line| line.level == tracing::Level::TRACE),
            "{motion:?}"
        );
        visual.simulate_mouse_up(to, MouseButton::Left, Default::default());
        app.draw(cx);

        let at = sash(&mut visual, PRIMARY);
        double_click(&mut visual, at);
        app.draw(cx);
        let reset = trace.group("workbench-reset-size").expect("reset span");
        assert_eq!(reset.fields.get("part").map(String::as_str), Some(PRIMARY));
        trace.assert_no_errors();
    });
}
