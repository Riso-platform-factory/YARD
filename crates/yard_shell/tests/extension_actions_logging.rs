use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext};
use yard_log_capture::{TraceGroup, TraceLine};

gpui::actions!(test_ext, [Increment, Ping]);

yard_log_capture::install_before_main!();

/// The target of the test's own lines: what the extension's code logs.
const PROBE: &str = "extension_actions_probe";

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

fn combined_lines(trace: &yard_log_capture::Trace) -> (Vec<TraceGroup>, Vec<String>) {
    let groups = trace.groups();
    let mut items = Vec::new();
    for l in trace.lines() {
        if (l.target.starts_with("yard_shell")
            || l.target.starts_with("yard_keymap")
            || l.target == PROBE)
            && l.level != tracing::Level::TRACE
        {
            items.push((l.order, line_label(&groups, &l)));
        }
    }
    for r in trace.records() {
        if r.target.starts_with("yard_shell") {
            let level = match r.level {
                log::Level::Error => "ERROR",
                log::Level::Warn => "WARN",
                _ => "INFO",
            };
            items.push((
                r.order,
                format!(
                    "{}: {level} message={}",
                    stack_label(&groups, r.group),
                    r.message
                )
                .replace('"', ""),
            ));
        }
    }
    items.sort_by_key(|(order, _)| *order);
    (groups, items.into_iter().map(|(_, s)| s).collect())
}

struct Card {
    node: String,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let mut card = gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full();
        // A component handles its own action on the element that tracks the
        // node's handle; what it logs is the extension's, not the shell's.
        if let Some(handle) = yard_shell::focus_handle(cx, &self.node) {
            card = card.track_focus(&handle).key_context("test_ext").on_action(
                |_: &Increment, _, _| {
                    tracing::info!(target: PROBE, "increment");
                },
            );
        }
        card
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

/// Every group enclosing `line`, outermost first, joined by " > ".
fn stack_of(line: &str) -> &str {
    line.split_once(": ").map(|(stack, _)| stack).unwrap_or("")
}

/// The level and fields of `line`, without the enclosing groups.
fn event_of(line: &str) -> &str {
    line.split_once(": ")
        .map(|(_, event)| event)
        .unwrap_or(line)
}

#[gpui::test]
fn binding_and_handling_actions_log_their_groups_lines_and_refusals(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (groups, lines) = yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            // The startup wraps each extension's setup in `extension-init`.
            let _group = tracing::info_span!("extension-init", extension = "test_ext").entered();
            let ext = yard_shell::Extension::new(cx, "test_ext").unwrap();
            ext.register(cx, "test_ext.card", &[], |node, _, _, cx| {
                cx.new(|_| Card {
                    node: node.to_string(),
                })
                .into()
            });
            ext.bind_keys(
                cx,
                &[
                    ("ctrl-alt-i", Box::new(Increment), "test_ext"),
                    ("ctrl-alt-", Box::new(Ping), "Shell"),
                    ("ctrl-alt-p", Box::new(Ping), "Shell"),
                ],
            );
            ext.on_action::<Ping>(cx, |_, _, _| {
                tracing::info!(target: PROBE, "ping");
            });
            ext.on_action::<yard_shell::Hide>(cx, |_, _, _| {
                panic!("test_ext cannot handle yard::Hide")
            });
            ext.place_root(cx, "root", "yard.row");
            for node in ["a", "b"] {
                ext.place(cx, node, "test_ext.card", "root", "children");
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
        click(&mut visual, "CARD-a");
        draw(window, cx);
        // The component's own action runs on the focused card; the shell does not see it.
        visual.simulate_keystrokes("ctrl-alt-i");
        draw(window, cx);
        // The window-wide action runs wherever the focus is, inside its own group.
        visual.simulate_keystrokes("ctrl-alt-p");
        draw(window, cx);
        combined_lines(trace)
    });
    for g in groups
        .iter()
        .filter(|g| matches!(g.name.as_str(), "keys-bind" | "extension-action"))
    {
        assert!(g.entered, "`{}` must be entered: {g:#?}", g.name);
    }
    let spans: Vec<String> = groups.iter().map(group_label).collect();
    let init = "INFO extension-init extension=test_ext";
    // `bind_keys` opens `keys-bind{extension, count}` inside `extension-init`.
    let keys_bind = {
        let groups: Vec<&String> = spans
            .iter()
            .filter(|span| {
                span.starts_with("INFO keys-bind ")
                    && span.contains("extension=test_ext")
                    && span.contains("count=3")
            })
            .collect();
        assert_eq!(
            groups.len(),
            1,
            "one `keys-bind` group for `test_ext` in {spans:#?}"
        );
        groups[0].clone()
    };
    // Each bound binding gets one DEBUG line with its keys, action, and context.
    let bound_stack = format!("{init} > {keys_bind}");
    for (keys, action, context) in [
        ("ctrl-alt-i", "Increment", "test_ext"),
        ("ctrl-alt-p", "Ping", "Shell"),
    ] {
        assert_eq!(
            lines
                .iter()
                .filter(|line| {
                    stack_of(line) == bound_stack
                        && event_of(line).starts_with("DEBUG")
                        && event_of(line).contains(keys)
                        && event_of(line).contains(action)
                        && event_of(line).contains(context)
                })
                .count(),
            1,
            "`{keys_bind}` names {keys} for {action} in {context} once in {lines:#?}"
        );
    }
    // The unreadable binding is refused inside `keys-bind`, with its keys and
    // the reason; the others are bound.
    assert_eq!(
        lines
            .iter()
            .filter(|line| {
                group_of(line) == keys_bind
                    && event_of(line).starts_with("INFO")
                    && event_of(line).contains("ctrl-alt-")
            })
            .count(),
        1,
        "the unreadable `ctrl-alt-` is refused at INFO inside `{keys_bind}` in {lines:#?}"
    );
    assert_eq!(
        lines
            .iter()
            .filter(|line| group_of(line) == keys_bind)
            .count(),
        3,
        "one line per binding inside `{keys_bind}` in {lines:#?}"
    );
    // Registering a window-wide handler logs `action handled` in `extension-init`.
    assert_eq!(
        lines
            .iter()
            .filter(|line| {
                group_of(line) == init
                    && event_of(line).starts_with("DEBUG")
                    && event_of(line).contains("action handled")
                    && event_of(line).contains("test_ext")
                    && event_of(line).contains("Ping")
            })
            .count(),
        1,
        "`action handled` inside `{init}` in {lines:#?}"
    );
    // Handling another namespace's action is refused; `yard::Hide` stays the
    // shell's.
    assert_eq!(
        lines
            .iter()
            .filter(|line| {
                event_of(line).starts_with("ERROR")
                    && line.contains("extension test_ext cannot handle yard::Hide")
            })
            .count(),
        1,
        "`extension test_ext cannot handle yard::Hide` in {lines:#?}"
    );
    assert_eq!(
        lines
            .iter()
            .filter(|line| event_of(line).starts_with("ERROR"))
            .count(),
        1,
        "only the foreign action error in {lines:#?}"
    );
    // A window-wide action runs inside `extension-action{extension, action}`.
    let extension_action = {
        let groups: Vec<&String> = spans
            .iter()
            .filter(|span| {
                span.starts_with("INFO extension-action ")
                    && span.contains("extension=test_ext")
                    && span.contains("Ping")
            })
            .collect();
        assert_eq!(
            groups.len(),
            1,
            "one `extension-action` group for `Ping` in {spans:#?}"
        );
        groups[0].clone()
    };
    // The shell sees only the window-wide action: no `extension-action` group
    // names the component's `Increment`.
    assert_eq!(
        spans
            .iter()
            .filter(|span| span.starts_with("INFO extension-action"))
            .count(),
        1,
        "only the window-wide run opens `extension-action` in {spans:#?}"
    );
    // The handler's own lines are inside the group.
    assert_eq!(
        lines
            .iter()
            .filter(|line| {
                group_of(line) == extension_action && event_of(line) == "INFO message=ping"
            })
            .count(),
        1,
        "`ping` inside `{extension_action}` in {lines:#?}"
    );
    // The component's action is logged by the extension's own code, inside no
    // group of the shell's.
    assert_eq!(
        lines
            .iter()
            .filter(|line| event_of(line) == "INFO message=increment")
            .count(),
        1,
        "the card logs `increment` in {lines:#?}"
    );
    assert_eq!(
        lines
            .iter()
            .filter(|line| {
                group_of(line).starts_with("INFO extension-action")
                    && event_of(line).starts_with("INFO")
            })
            .count(),
        1,
        "nothing but `ping` runs inside `extension-action` in {lines:#?}"
    );
}
