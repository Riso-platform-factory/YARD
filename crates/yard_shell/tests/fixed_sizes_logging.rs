use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext, px};
use serde_json::json;
use yard_log_capture::{TraceGroup, TraceLine};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn group_label(group: &TraceGroup) -> String {
    let mut s = group.name.clone();
    for (k, v) in &group.fields {
        use std::fmt::Write;
        write!(s, " {k}={v}").unwrap();
    }
    s.replace('"', "")
}

fn line_label(groups: &[TraceGroup], line: &TraceLine) -> String {
    let group = line
        .group
        .and_then(|id| groups.iter().find(|g| g.id == id))
        .map(group_label)
        .unwrap_or_else(|| "none".to_string());
    let mut s = format!("{group}: {} message={}", line.level, line.message);
    for (k, v) in &line.fields {
        use std::fmt::Write;
        write!(s, " {k}={v}").unwrap();
    }
    s.replace('"', "")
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

fn ops_so_far(trace: &yard_log_capture::Trace) -> usize {
    trace
        .groups()
        .iter()
        .filter(|g| {
            (g.target.starts_with("yard_shell") || g.target.starts_with("yard_paths"))
                && g.name == "layout-op"
        })
        .count()
}

#[gpui::test]
fn a_drag_that_changes_sizes_logs_one_props_operation(cx: &mut TestAppContext) {
    let (groups, lines) = yard_log_capture::capture_logs(|trace| {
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
            host.place_root_with_props(cx, "root", "yard.row", json!({"sizes": {"side": 240}}));
            host.place(cx, "side", "tour.card", "root", "children");
            host.place(cx, "main", "tour.card", "root", "children");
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
            let bounds = visual.debug_bounds("CARD-side").expect("CARD-side draws");
            gpui::point(bounds.right(), bounds.center().y)
        };
        // A click on the handle without a move ends the resize and runs no
        // operation.
        visual.simulate_mouse_move(at, None, Default::default());
        visual.simulate_mouse_down(at, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_up(at, gpui::MouseButton::Left, Default::default());
        {
            assert_eq!(ops_so_far(trace), 0, "{:#?}", trace.groups());
            let cur_lines = trace.lines();
            assert!(
                cur_lines
                    .iter()
                    .any(|line| line.level == tracing::Level::DEBUG
                        && line.message.contains("resize ended")),
                "no `resize ended` line in {cur_lines:#?}"
            );
            // With room enough for the fixed size, the shrink trace does not
            // fire.
            assert!(
                !cur_lines
                    .iter()
                    .any(|line| line.message.contains("fixed children shrunk")),
                "the trace fires only when the fixed children do not fit"
            );
        }
        // Two steps of one drag join into one layout-op at the mouse up.
        let target = gpui::point(px(340.), at.y);
        visual.simulate_mouse_move(at, None, Default::default());
        visual.simulate_mouse_down(at, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_move(
            gpui::point(px(300.), at.y),
            gpui::MouseButton::Left,
            Default::default(),
        );
        visual.simulate_mouse_move(target, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_up(target, gpui::MouseButton::Left, Default::default());
        assert_eq!(ops_so_far(trace), 1);
        // Too narrow for the fixed size and the minimum: the split lays out
        // with too little room for its fixed children and logs the trace.
        visual.simulate_resize(gpui::size(px(300.), px(600.)));
        visual.update(|window, cx| {
            let _ = window.draw(cx);
        });
        let groups = trace.groups();
        let lines = trace
            .lines()
            .into_iter()
            .filter(|l| {
                let t = l.target.as_str();
                t.starts_with("yard_shell")
                    || t.starts_with("yard_layout")
                    || t.starts_with("yard_paths")
                    || t.starts_with("yard_ui")
            })
            .map(|l| line_label(&groups, &l))
            .collect::<Vec<_>>();
        (groups, lines)
    });
    let op = "layout-op extension=yard node=root op=props";
    // The drag ran the one props group, once.
    let ops: Vec<&TraceGroup> = groups.iter().filter(|g| group_label(g) == op).collect();
    assert_eq!(ops.len(), 1, "{groups:#?}");
    assert!(ops[0].entered, "`layout-op` must be entered");
    // Inside the group: the model's `props set` names `sizes`, and the split
    // reads its props in its `props-read` group.
    let sets: Vec<&String> = lines
        .iter()
        .filter(|line| {
            line.starts_with(op) && line.contains("DEBUG") && line.contains("message=props set")
        })
        .collect();
    assert_eq!(sets.len(), 1, "{lines:#?}");
    let keys = sets[0]
        .split_once("keys=")
        .map(|(_, keys)| keys)
        .unwrap_or("");
    assert!(
        keys.split([',', ' ']).any(|key| key == "sizes"),
        "the props set names sizes: {}",
        sets[0]
    );
    let reads: Vec<&TraceGroup> = groups
        .iter()
        .filter(|g| {
            group_label(g) == "props-read component=yard.row node=root"
                && g.parent == Some(ops[0].id)
        })
        .collect();
    assert_eq!(reads.len(), 1, "{groups:#?}");
    assert!(reads[0].entered, "`props-read` must be entered");
    // The operation is recorded in the user layer like the others.
    let recorded: Vec<&String> = lines
        .iter()
        .filter(|line| line.starts_with(op) && line.contains("DEBUG message=recorded"))
        .collect();
    assert_eq!(recorded.len(), 1, "{lines:#?}");
    // Laying out with too little room for the fixed children is a trace line,
    // not a group: it runs on every frame.
    let shrunk: Vec<&String> = lines
        .iter()
        .filter(|line| line.contains("TRACE") && line.contains("fixed children shrunk"))
        .collect();
    assert!(
        !shrunk.is_empty(),
        "no `fixed children shrunk` trace in {lines:#?}"
    );
    assert!(
        shrunk
            .iter()
            .all(|line| line.contains("split=") && line.contains("missing=")),
        "{shrunk:#?}"
    );
}
