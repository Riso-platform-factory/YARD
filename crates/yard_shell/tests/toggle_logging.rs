#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, IntoElement, Styled, TestAppContext, px};
use serde_json::json;
use std::collections::BTreeMap;
use yard_log_capture::{Trace, TraceGroup};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn diag_messages(trace: &Trace, level: log::Level) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| record.target.starts_with("yard_shell") && record.level == level)
        .map(|record| record.message)
        .collect()
}

fn collect_stacks(trace: &Trace) -> Vec<Vec<String>> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
    groups
        .iter()
        .filter(|group| group.target.starts_with("yard_shell"))
        .map(|group| {
            let mut stack = vec![trace_text::group_label(
                group,
                trace_text::GroupFormat::NAME,
            )];
            let mut parent = group.parent;
            while let Some(id) = parent {
                let Some(ancestor) = by_id.get(&id) else {
                    break;
                };
                stack.push(trace_text::group_label(
                    ancestor,
                    trace_text::GroupFormat::NAME,
                ));
                parent = ancestor.parent;
            }
            stack.reverse();
            stack
        })
        .collect()
}

fn icon_buttons(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_ui"],
            min_level: tracing::Level::TRACE,
            group: trace_text::GroupFormat::NAME,
            fields: trace_text::FieldFormat::KEEP,
            message_quotes: trace_text::Quotes::Keep,
            records: None,
        },
    )
    .into_iter()
    .filter(|line| line.contains("rendering icon button"))
    .collect()
}

struct Card;

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

fn draw(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            let _ = window.draw(cx);
        })
        .unwrap();
}

// Body layout nodes may fill their slots. Hit the actual button instead.
fn click_toggle(visual: &mut gpui::VisualTestContext, toggle: &str) {
    let selector = match toggle {
        "toggle_left" | "toggle_pinned" | "toggle_up" => "ICON-Info",
        "toggle_extra" => "ICON-Plus",
        "toggle_ghost" => "ICON-Warning",
        "toggle_self" => "ICON-Check",
        _ => panic!("unknown fixture toggle {toggle}"),
    };
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("toggle {toggle} is drawn"));
    visual.simulate_click(
        gpui::point(bounds.left() + px(8.), bounds.top() + px(8.)),
        gpui::Modifiers::default(),
    );
}

// The index of the stack where `group` holds `op` directly, if any: the two
// labels are adjacent entries, `group` first, anywhere in the stack — the
// click may sit inside outer groups. Quotes are stripped on both sides: a
// `&str` field renders `node="x"` and a `%`-recorded `NodeId` renders
// `node=x`; the contract names the fields, not their quoting.
fn stack_index(stacks: &[Vec<String>], group: &str, op: &str) -> Option<usize> {
    let unquote = |label: &str| label.replace('"', "");
    stacks.iter().position(|stack| {
        stack
            .windows(2)
            .any(|pair| unquote(&pair[0]) == unquote(group) && unquote(&pair[1]) == unquote(op))
    })
}

// A click on a toggle opens one `toggle{toggle, node, shown}` group holding
// the `layout-op` groups of its operations — a `hide` and a `show` in that
// order with `alone` — and `shown` is what the node's shown state becomes.
#[gpui::test]
fn a_toggle_click_groups_its_operations_and_a_disabled_toggle_warns_once(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        app.update(|cx| {
            yard_ui::init(cx);
            let host = shell::Extension::new(cx, "tour").unwrap();
            host.register(cx, "tour.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "side", "yard.column", "root", "children");
            host.place(cx, "left", "tour.card", "side", "children");
            host.place(cx, "extra", "tour.card", "side", "children");
            host.place(cx, "main", "tour.card", "root", "children");
            host.place_with_props(
                cx,
                "toggle_left",
                "yard.toggle",
                "root",
                "children",
                json!({"node": "left", "icon": "info", "alone": true}),
            );
            host.place_with_props(
                cx,
                "toggle_extra",
                "yard.toggle",
                "root",
                "children",
                json!({"node": "extra", "icon": "plus", "alone": true}),
            );
            host.place_with_props(
                cx,
                "toggle_ghost",
                "yard.toggle",
                "root",
                "children",
                json!({"node": "ghost", "icon": "warning"}),
            );
            host.place_with_props(
                cx,
                "toggle_self",
                "yard.toggle",
                "root",
                "children",
                json!({"node": "toggle_self", "icon": "check"}),
            );
            host.set_hidden(cx, "extra", true);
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
        // `open_window`, the resize, and `refresh` each drew a frame already:
        // only this one's `rendering icon button` lines are counted.
        let lines_mark = icon_buttons(trace).len();
        draw(window, &mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);

        // The toggles of a node that is not in the tree and of itself are
        // drawn disabled, and each warns once in the diagnostic log.
        let buttons = icon_buttons(trace)[lines_mark..].to_vec();
        assert_eq!(
            buttons
                .iter()
                .filter(|line| line.contains("disabled=true"))
                .count(),
            2,
            "{buttons:?}"
        );
        assert_eq!(
            buttons
                .iter()
                .filter(|line| line.contains("disabled=false"))
                .count(),
            2,
            "{buttons:?}"
        );
        let warns = diag_messages(trace, log::Level::Warn);
        assert_eq!(warns.len(), 2, "{warns:?}");
        // The WARN names the bad toggle or its target; either way it names one.
        for (toggle, target) in [("toggle_ghost", "ghost"), ("toggle_self", "toggle_self")] {
            assert!(
                warns
                    .iter()
                    .any(|warn| warn.contains(toggle) || warn.contains(target)),
                "missing a WARN for {toggle} in {warns:?}"
            );
        }

        // `extra` is hidden and `left` is shown: showing `extra` with `alone`
        // hides `left` first — a `hide` and then a `show`, held by one
        // `toggle` group whose `shown` is what `extra`'s becomes.
        let mark = collect_stacks(trace).len();
        click_toggle(&mut visual, "toggle_extra");
        let stacks = collect_stacks(trace)[mark..].to_vec();
        let group = r#"node="extra" shown=true toggle="toggle_extra""#;
        let hide = stack_index(
            &stacks,
            &format!("toggle {group}"),
            r#"layout-op extension="yard" node="left" op="hide""#,
        );
        let show = stack_index(
            &stacks,
            &format!("toggle {group}"),
            r#"layout-op extension="yard" node="extra" op="show""#,
        );
        assert!(
            hide.is_some_and(|hide| show.is_some_and(|show| hide < show)),
            "the hide of left comes before the show of extra inside {group}: {stacks:#?}"
        );

        // Clicking the now-shown node hides it: `shown` is what it becomes.
        let mark = collect_stacks(trace).len();
        click_toggle(&mut visual, "toggle_extra");
        let stacks = collect_stacks(trace)[mark..].to_vec();
        let group = r#"toggle node="extra" shown=false toggle="toggle_extra""#;
        assert!(
            stack_index(
                &stacks,
                group,
                r#"layout-op extension="yard" node="extra" op="hide""#
            )
            .is_some(),
            "missing the hide of extra inside {group}: {stacks:#?}"
        );

        // Both nodes of the slot are hidden now, so `alone` hides nothing:
        // showing `left` holds only its `show`.
        let mark = collect_stacks(trace).len();
        click_toggle(&mut visual, "toggle_left");
        let stacks = collect_stacks(trace)[mark..].to_vec();
        let group = r#"toggle node="left" shown=true toggle="toggle_left""#;
        assert!(
            stack_index(
                &stacks,
                group,
                r#"layout-op extension="yard" node="left" op="show""#
            )
            .is_some(),
            "missing the show of left inside {group}: {stacks:#?}"
        );
        assert!(
            !stacks
                .iter()
                .any(|stack| stack.last().is_some_and(
                    |label| label.starts_with("layout-op ") && label.contains(r#"op="hide""#)
                )),
            "nothing else is shown in the slot: {stacks:#?}"
        );

        // A click on a disabled toggle opens no `toggle` group and runs no
        // `layout-op`.
        let mark = collect_stacks(trace).len();
        click_toggle(&mut visual, "toggle_ghost");
        click_toggle(&mut visual, "toggle_self");
        let stacks = collect_stacks(trace)[mark..].to_vec();
        assert!(
            !stacks
                .iter()
                .flatten()
                .any(|label| { label.starts_with("toggle ") || label.starts_with("layout-op") }),
            "a disabled toggle opens no group and runs no operation: {stacks:#?}"
        );

        // Another frame warns nothing more: each WARN was once.
        draw(window, &mut app);
        let warns = diag_messages(trace, log::Level::Warn);
        assert_eq!(warns.len(), 2, "{warns:?}");
        let errs = diag_messages(trace, log::Level::Error);
        assert!(errs.is_empty(), "{errs:?}");
    });
}
