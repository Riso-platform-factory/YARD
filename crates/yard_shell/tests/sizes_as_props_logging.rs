#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext, px};
use std::collections::BTreeMap;
use yard_log_capture::{Trace, TraceGroup};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn format_group(group: &TraceGroup) -> String {
    trace_text::group_label(group, trace_text::GroupFormat::NAME_TRIM)
}

fn ancestor_stack(by_id: &BTreeMap<u64, &TraceGroup>, id: u64) -> Vec<String> {
    let mut stack = Vec::new();
    let mut cur = Some(id);
    while let Some(gid) = cur {
        let Some(group) = by_id.get(&gid) else {
            break;
        };
        stack.push(format_group(group));
        cur = group.parent;
    }
    stack.reverse();
    stack
}

fn collect_stacks(trace: &Trace) -> Vec<Vec<String>> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|g| (g.id, g)).collect();
    groups
        .iter()
        .filter(|g| g.target.starts_with("yard_shell") || g.target.starts_with("yard_paths"))
        .map(|g| ancestor_stack(&by_id, g.id))
        .collect()
}

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell", "yard_layout", "yard_paths", "yard_ui"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME_TRIM,
            fields: trace_text::FieldFormat::TRIM,
            message_quotes: trace_text::Quotes::Keep,
            records: None,
        },
    )
}

// A card fills the zone its split gives it and is found as `CARD-<node>`.
struct Card {
    node: String,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

fn ops_so_far(trace: &Trace) -> usize {
    collect_stacks(trace)
        .iter()
        .filter(|stack| {
            stack
                .last()
                .is_some_and(|span| span.starts_with("layout-op"))
        })
        .count()
}

#[gpui::test]
fn a_drag_logs_one_props_operation(cx: &mut TestAppContext) {
    let (lines, stacks) = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        app.update(|cx| {
            yard_ui::init(cx);
            let host = shell::Extension::new(cx, "tour").unwrap();
            host.register(cx, "tour.card", &[], |node, _, _, cx| {
                cx.new(|_| Card {
                    node: node.to_string(),
                })
                .into()
            });
            host.place_root(cx, "root", "yard.row");
            for name in ["a", "b", "c"] {
                host.place(cx, name, "tour.card", "root", "children");
            }
        });
        let window = {
            let __yard_open =
                app.update(|cx| cx.open_window(gpui::WindowOptions::default(), shell::new_shell));
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            app.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            app.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        app.simulate_window_resize(window.into(), gpui::size(px(900.), px(600.)));
        window
            .update(&mut app, |_, window, _| window.refresh())
            .unwrap();
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                let _ = window.draw(cx);
            })
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        // The handle's 4px hitbox is centered on the child's edge.
        let at = {
            let bounds = visual.debug_bounds("CARD-a").expect("CARD-a draws");
            gpui::point(bounds.right(), bounds.center().y)
        };
        // A click on the handle without a move ends the resize and runs no
        // operation.
        visual.simulate_mouse_move(at, None, Default::default());
        visual.simulate_mouse_down(at, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_up(at, gpui::MouseButton::Left, Default::default());
        {
            let stacks = collect_stacks(trace);
            let lines = collect_lines(trace);
            assert_eq!(ops_so_far(trace), 0, "{stacks:#?}");
            assert!(
                lines
                    .iter()
                    .any(|line| line.contains("DEBUG") && line.contains("resize ended")),
                "no `resize ended` line in {lines:#?}"
            );
        }
        // The steps of one drag join into one layout-op at the mouse up.
        let target = gpui::point(px(450.), at.y);
        visual.simulate_mouse_move(at, None, Default::default());
        visual.simulate_mouse_down(at, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_move(
            gpui::point(px(375.), at.y),
            gpui::MouseButton::Left,
            Default::default(),
        );
        visual.simulate_mouse_move(target, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_up(target, gpui::MouseButton::Left, Default::default());
        assert_eq!(ops_so_far(trace), 1);
        // A double click on the handle is one more props operation.
        visual.simulate_mouse_move(target, None, Default::default());
        visual.simulate_event(gpui::MouseDownEvent {
            position: target,
            button: gpui::MouseButton::Left,
            click_count: 2,
            modifiers: Default::default(),
            first_mouse: false,
        });
        visual.simulate_mouse_up(target, gpui::MouseButton::Left, Default::default());
        assert_eq!(ops_so_far(trace), 2);
        (collect_lines(trace), collect_stacks(trace))
    });
    let op = "layout-op extension=yard node=root op=props";
    // The drag and the double click each ran the same group once.
    let ops: Vec<&Vec<String>> = stacks
        .iter()
        .filter(|stack| stack.last().is_some_and(|span| span.as_str() == op))
        .collect();
    assert_eq!(ops.len(), 2, "{stacks:#?}");
    // Inside the group: the model's `props set` names the `shares` key, and the
    // split reads its props in its `props-read` group.
    let sets: Vec<&String> = lines
        .iter()
        .filter(|line| {
            line.starts_with(op)
                && line.contains("DEBUG")
                && line.contains("message=props set")
                && line.contains("keys=shares")
        })
        .collect();
    assert_eq!(sets.len(), 2, "{lines:#?}");
    let reads: Vec<&Vec<String>> = stacks
        .iter()
        .filter(|stack| {
            stack
                .windows(2)
                .any(|pair| pair[0] == op && pair[1] == "props-read component=yard.row node=root")
        })
        .collect();
    assert_eq!(reads.len(), 2, "{stacks:#?}");
    // Each is recorded in the user layer like the other operations.
    let recorded: Vec<&String> = lines
        .iter()
        .filter(|line| line.starts_with(op) && line.contains("DEBUG message=recorded"))
        .collect();
    assert_eq!(recorded.len(), 2, "{lines:#?}");
}
