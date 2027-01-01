use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext};
use yard_log_capture::{TraceGroup, TraceLine};
use yard_shell::{FocusDown, FocusLeft, FocusRight, FocusUp};

yard_log_capture::install_before_main!();

fn group_label(group: &TraceGroup) -> String {
    let mut s = format!("{} {}", group.level, group.name);
    for (k, v) in &group.fields {
        use std::fmt::Write;
        write!(s, " {k}={v}").unwrap();
    }
    s
}

fn line_label(groups: &[TraceGroup], line: &TraceLine) -> String {
    let mut stack = Vec::new();
    let mut cur = line.group;
    while let Some(id) = cur {
        let Some(g) = groups.iter().find(|g| g.id == id) else {
            break;
        };
        stack.push(group_label(g));
        cur = g.parent;
    }
    let group = if stack.is_empty() {
        String::from("none")
    } else {
        stack.reverse();
        stack.join(" > ")
    };
    let mut s = format!("{group}: {} message={}", line.level, line.message);
    for (k, v) in &line.fields {
        use std::fmt::Write;
        write!(s, " {k}={v}").unwrap();
    }
    s.replace('"', "")
}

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

fn draw(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn click(visual: &mut gpui::VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
}

/// The innermost group enclosing `line`, or "" when no group is open.
fn group_of(line: &str) -> &str {
    line.split_once(": ")
        .and_then(|(stack, _)| stack.rsplit(" > ").next())
        .unwrap_or("")
}

/// `true` when `line` is an event inside `layout-action` for `action` on `node`.
fn in_action_group(line: &str, action: &str, node: &str) -> bool {
    let group = group_of(line);
    group.starts_with("INFO layout-action action=")
        && group.contains(action)
        && group.ends_with(&format!(" node={node}"))
}

#[gpui::test]
fn each_move_logs_done_or_refused_inside_its_layout_action_group(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let mut a_bounds = None;
    let mut b_bounds = None;
    let (groups, lines, records) = yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            let ext = yard_shell::Extension::new(cx, "tour").unwrap();
            ext.register(cx, "tour.card", &[], |node, _, _, cx| {
                cx.new(|_| Card {
                    node: node.to_string(),
                })
                .into()
            });
            ext.place_root(cx, "root", "yard.row");
            for node in ["a", "b"] {
                ext.place(cx, node, "tour.card", "root", "children");
            }
        });
        let window = {
            let __yard_open = cx
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            cx.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            cx.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        cx.simulate_window_resize(window.into(), gpui::size(gpui::px(640.), gpui::px(480.)));
        draw(window, cx);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        // No node has the focus: every move is refused at the shell's root.
        visual.dispatch_action(FocusLeft);
        visual.dispatch_action(FocusRight);
        visual.dispatch_action(FocusUp);
        visual.dispatch_action(FocusDown);
        draw(window, cx);
        click(&mut visual, "CARD-a");
        draw(window, cx);
        a_bounds = visual.update(|_, cx| yard_shell::node_bounds(cx, "a"));
        // `a` fills the left half of the window: nothing is on its left, above, or below.
        visual.dispatch_action(FocusLeft);
        visual.dispatch_action(FocusUp);
        visual.dispatch_action(FocusDown);
        draw(window, cx);
        visual.dispatch_action(FocusRight);
        draw(window, cx);
        b_bounds = visual.update(|_, cx| yard_shell::node_bounds(cx, "b"));
        // `b` fills the right half: nothing is on its right.
        visual.dispatch_action(FocusRight);
        draw(window, cx);
        visual.dispatch_action(FocusLeft);
        draw(window, cx);
        let groups = trace.groups();
        let lines = trace
            .lines()
            .into_iter()
            .filter(|l| l.target.starts_with("yard_shell") && l.level != tracing::Level::TRACE)
            .map(|l| line_label(&groups, &l))
            .collect::<Vec<_>>();
        let records = trace
            .records()
            .into_iter()
            .filter(|r| r.target.starts_with("yard_shell"))
            .collect::<Vec<_>>();
        (groups, lines, records)
    });
    for g in groups
        .iter()
        .filter(|g| matches!(g.name.as_str(), "layout-action" | "focus-change"))
    {
        assert!(g.entered, "`{}` must be entered: {g:#?}", g.name);
    }
    let a_bounds = a_bounds.expect("`a` was drawn");
    let b_bounds = b_bounds.expect("`b` was drawn");
    // An applied move logs `done` at DEBUG inside its `layout-action` group, with `target`.
    for (action, node, target) in [("FocusRight", "a", "b"), ("FocusLeft", "b", "a")] {
        assert_eq!(
            lines
                .iter()
                .filter(|line| {
                    in_action_group(line.as_str(), action, node)
                        && line.contains(": DEBUG message=done")
                        && line.contains(&format!("target={target}"))
                })
                .count(),
            1,
            "the {action} move on {node} names target={target} in {lines:#?}"
        );
    }
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains(": DEBUG message=done"))
            .count(),
        2,
        "every done in {lines:#?}"
    );
    // With no node focused, each move logs `refused` at INFO, at the shell's root.
    for action in ["FocusLeft", "FocusRight", "FocusUp", "FocusDown"] {
        assert_eq!(
            lines
                .iter()
                .filter(|line| {
                    in_action_group(line.as_str(), action, "none")
                        && line.contains(": INFO message=refused")
                        && line.contains("no node has the focus")
                })
                .count(),
            1,
            "{action} refused when no node has the focus in {lines:#?}"
        );
    }
    // With no leaf in the direction, the move logs `refused` at INFO with its
    // reason, the focused node's `bounds`, and the probe `point`.
    for (action, node, reason, bounds) in [
        ("FocusLeft", "a", "no node on the left", a_bounds),
        ("FocusUp", "a", "no node above", a_bounds),
        ("FocusDown", "a", "no node below", a_bounds),
        ("FocusRight", "b", "no node on the right", b_bounds),
    ] {
        assert_eq!(
            lines
                .iter()
                .filter(|line| {
                    in_action_group(line.as_str(), action, node)
                        && line.contains(": INFO message=refused")
                        && line.contains(reason)
                        && line.contains(&format!("bounds={bounds:?}"))
                        && line.contains("point=")
                })
                .count(),
            1,
            "{action} on {node}: {reason} with bounds and point in {lines:#?}"
        );
    }
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains("message=refused"))
            .count(),
        8,
        "every refused in {lines:#?}"
    );
    // A move of the focus logs `focus-change{node}` like any other, once for the
    // click on `a` and once for the move back to `a`, and once for the move to `b`.
    for (node, expected) in [("a", 2), ("b", 1)] {
        assert_eq!(
            lines
                .iter()
                .filter(|line| {
                    group_of(line.as_str()) == format!("INFO focus-change node={node}")
                        && line.ends_with(": DEBUG message=focused")
                })
                .count(),
            expected,
            "focus-change to {node} in {lines:#?}"
        );
    }
    assert!(
        !lines.iter().any(|line| line.contains(": ERROR")),
        "unexpected error in {lines:#?}"
    );
    assert!(
        records.is_empty(),
        "unexpected diagnostic record in {records:#?}"
    );
}
