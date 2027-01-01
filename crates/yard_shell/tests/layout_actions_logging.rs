use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext};
use yard_log_capture::{TraceGroup, TraceLine};
use yard_shell::{Hide, SelectNextTab, SelectPreviousTab, ToggleZoom};

yard_log_capture::install_before_main!();

fn group_label(group: &TraceGroup) -> String {
    let mut s = format!("{} {}", group.level, group.name);
    for (k, v) in &group.fields {
        use std::fmt::Write;
        write!(s, " {k}={v}").unwrap();
    }
    s.replace('"', "")
}

fn stack_label(groups: &[TraceGroup], group_id: Option<u64>) -> String {
    let mut parts = Vec::new();
    let mut cur = group_id;
    while let Some(id) = cur {
        let Some(g) = groups.iter().find(|g| g.id == id) else {
            break;
        };
        parts.push(group_label(g));
        cur = g.parent;
    }
    if parts.is_empty() {
        return String::from("none");
    }
    parts.reverse();
    parts.join(" > ")
}

fn line_label(groups: &[TraceGroup], line: &TraceLine) -> String {
    let mut s = format!(
        "{}: {} message={}",
        stack_label(groups, line.group),
        line.level,
        line.message
    );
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

fn click(
    visual: &mut gpui::VisualTestContext,
    selector: &'static str,
) -> gpui::Bounds<gpui::Pixels> {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
    bounds
}

/// The innermost group enclosing `line`, or "" when no group is open.
fn group_of(line: &str) -> &str {
    line.split_once(": ")
        .and_then(|(stack, _)| stack.rsplit(" > ").next())
        .unwrap_or("")
}

/// Every group enclosing `line`, outermost first, joined by " > ".
fn stack_of(line: &str) -> &str {
    line.split_once(": ").map(|(stack, _)| stack).unwrap_or("")
}

/// `true` when `line` is an event inside `layout-action` with `node` as its node field.
fn in_action_group(line: &str, node: &str) -> bool {
    let group = group_of(line);
    group.starts_with("INFO layout-action action=") && group.ends_with(&format!(" node={node}"))
}

#[gpui::test]
fn each_action_logs_done_or_refused_inside_its_layout_action_group(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (groups, lines, records) = yard_log_capture::capture_logs(|trace| {
        let ext = cx.update(|cx| {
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
            ext.place(cx, "one", "yard.tabs", "root", "children");
            ext.place(cx, "s", "tour.card", "one", "children");
            ext.place(cx, "right", "yard.tabs", "root", "children");
            for node in ["t1", "t2"] {
                ext.place(cx, node, "tour.card", "right", "children");
            }
            ext.place(cx, "empty", "yard.tabs", "root", "children");
            for node in ["e1", "e2"] {
                ext.place(cx, node, "tour.card", "empty", "children");
            }
            ext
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
        // No node has the focus: every action is refused at the shell's root.
        visual.dispatch_action(ToggleZoom);
        visual.dispatch_action(Hide);
        visual.dispatch_action(SelectNextTab);
        visual.dispatch_action(SelectPreviousTab);
        draw(window, cx);
        click(&mut visual, "CARD-b");
        draw(window, cx);
        // `b` sits in a row: no tabs container holds it.
        visual.dispatch_action(SelectNextTab);
        visual.dispatch_action(SelectPreviousTab);
        draw(window, cx);
        visual.dispatch_action(ToggleZoom);
        draw(window, cx);
        visual.dispatch_action(ToggleZoom);
        draw(window, cx);
        visual.dispatch_action(Hide);
        draw(window, cx);
        click(&mut visual, "CARD-t1");
        draw(window, cx);
        visual.dispatch_action(SelectNextTab);
        draw(window, cx);
        // The focus is now on `right`, which selects among its own tabs.
        visual.dispatch_action(SelectPreviousTab);
        draw(window, cx);
        let s_card = click(&mut visual, "CARD-s");
        draw(window, cx);
        visual.dispatch_action(SelectNextTab);
        draw(window, cx);
        // The right of the bar is outside the one tab: it focuses `one`.
        visual.simulate_click(
            gpui::point(
                s_card.right() - gpui::px(4.),
                s_card.origin.y - gpui::px(1.),
            ),
            gpui::Modifiers::default(),
        );
        draw(window, cx);
        visual.dispatch_action(SelectPreviousTab);
        draw(window, cx);
        // Hiding every tab leaves `empty` with no shown tab; its bar still takes the focus.
        cx.update(|cx| {
            ext.set_hidden(cx, "e1", true);
            ext.set_hidden(cx, "e2", true);
        });
        draw(window, cx);
        click(&mut visual, "TABBAR-empty");
        draw(window, cx);
        visual.dispatch_action(SelectNextTab);
        draw(window, cx);
        // Hiding `a` moves focus to `one`, so the next action zooms `one`.
        click(&mut visual, "CARD-a");
        draw(window, cx);
        visual.dispatch_action(Hide);
        visual.dispatch_action(ToggleZoom);
        draw(window, cx);

        // Zooming and hiding the root are refused inside their own groups.
        let mut app2 = cx.new_app();
        app2.update(yard_ui::init);
        app2.update(|cx| {
            let ext = yard_shell::Extension::new(cx, "tour").unwrap();
            ext.register(cx, "tour.card", &[], |node, _, _, cx| {
                cx.new(|_| Card {
                    node: node.to_string(),
                })
                .into()
            });
            ext.place_root(cx, "root", "tour.card");
        });
        let window = {
            let __yard_open = app2
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            app2.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            app2.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        app2.simulate_window_resize(window.into(), gpui::size(gpui::px(640.), gpui::px(480.)));
        draw(window, &mut app2);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app2);
        click(&mut visual, "CARD-root");
        draw(window, &mut app2);
        visual.dispatch_action(ToggleZoom);
        draw(window, &mut app2);
        visual.dispatch_action(Hide);
        draw(window, &mut app2);
        let groups = trace.groups();
        let lines = trace
            .lines()
            .into_iter()
            .filter(|l| {
                (l.target.starts_with("yard_shell") || l.target.starts_with("yard_layout"))
                    && l.level != tracing::Level::TRACE
            })
            .map(|l| line_label(&groups, &l))
            .collect::<Vec<_>>();
        let records = trace
            .records()
            .into_iter()
            .filter(|r| r.target.starts_with("yard_shell"))
            .collect::<Vec<_>>();
        (groups, lines, records)
    });
    for g in groups.iter().filter(|g| {
        matches!(
            g.name.as_str(),
            "layout-action" | "layout-op" | "zoom" | "zoom-out"
        )
    }) {
        assert!(g.entered, "`{}` must be entered: {g:#?}", g.name);
    }
    // An applied action logs `done` at DEBUG inside its `layout-action` group.
    for (node, expected) in [("a", 1), ("b", 3), ("one", 1), ("t1", 1), ("right", 1)] {
        assert_eq!(
            lines
                .iter()
                .filter(|line| {
                    in_action_group(line.as_str(), node) && line.ends_with(": DEBUG message=done")
                })
                .count(),
            expected,
            "applied actions on {node} in {lines:#?}"
        );
    }
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.ends_with(": DEBUG message=done"))
            .count(),
        7,
        "every done in {lines:#?}"
    );
    // A refused action logs `refused` at INFO inside `layout-action`, with its reason.
    for (node, reason, expected) in [
        ("none", "no node has the focus", 4),
        ("b", "no tabs container holds it", 2),
        ("s", "one tab", 1),
        ("one", "one tab", 1),
        ("empty", "no tabs", 1),
    ] {
        assert_eq!(
            lines
                .iter()
                .filter(|line| {
                    in_action_group(line.as_str(), node)
                        && line.contains(": INFO message=refused")
                        && line.contains(reason)
                })
                .count(),
            expected,
            "{reason} on {node} in {lines:#?}"
        );
    }
    assert_eq!(
        lines.iter().filter(|line| line.contains("refused")).count(),
        9,
        "every refused in {lines:#?}"
    );
    // The shell's own operations run inside `layout-action` in their own groups,
    // and the root's refusals are the operations' own.
    for (group, event) in [
        (
            "INFO zoom extension=yard node=b",
            "DEBUG message=zoomed node=b",
        ),
        (
            "INFO zoom-out extension=yard",
            "DEBUG message=zoomed out node=b",
        ),
        (
            "INFO layout-op extension=yard node=b op=hide",
            "DEBUG message=node hidden node=b",
        ),
        (
            "INFO layout-op extension=yard node=b op=hide",
            "DEBUG message=focus moved target=one",
        ),
        (
            "INFO layout-op extension=yard node=a op=hide",
            "DEBUG message=focus moved target=one",
        ),
        (
            "INFO zoom extension=yard node=one",
            "DEBUG message=zoomed node=one",
        ),
        (
            "INFO zoom extension=yard node=root",
            "INFO message=the root already fills the body",
        ),
        (
            "INFO layout-op extension=yard node=root op=hide",
            "INFO message=the root cannot be hidden or shown node=root",
        ),
    ] {
        assert!(
            lines.iter().any(|line| {
                stack_of(line.as_str()).contains("layout-action")
                    && group_of(line.as_str()) == group
                    && line.ends_with(&format!(": {event}"))
            }),
            "missing `{group}: {event}` in {lines:#?}"
        );
    }
    // Selecting a tab runs inside the action's group as well.
    for tab in ["t2", "t1"] {
        assert!(
            lines.iter().any(|line| {
                stack_of(line.as_str()).contains("layout-action")
                    && line.contains(": DEBUG message=tab selected")
                    && line.contains(&format!("tab={tab} tabs=right"))
            }),
            "selecting {tab} inside layout-action in {lines:#?}"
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
