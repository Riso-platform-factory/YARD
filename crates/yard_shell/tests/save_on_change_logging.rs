use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext, px};
use serde_json::json;
use std::{collections::BTreeMap, fmt::Write as _, time::Duration};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn is_target(target: &str) -> bool {
    target.starts_with("yard_shell")
        || target.starts_with("yard_state")
        || target.starts_with("yard_paths")
}

fn format_group(group: &TraceGroup) -> String {
    let mut text = group.name.clone();
    for (key, value) in &group.fields {
        let rendered = match key.as_str() {
            "path" | "file" => value
                .trim_matches('"')
                .rsplit(['/', '\\'])
                .next()
                .unwrap()
                .to_owned(),
            _ => value.trim_matches('"').to_owned(),
        };
        write!(text, " {key}={rendered}").unwrap();
    }
    text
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

fn lines_since(trace: &Trace, from: usize) -> Vec<String> {
    let groups: BTreeMap<u64, String> = trace
        .groups()
        .into_iter()
        .map(|g| (g.id, format_group(&g)))
        .collect();
    trace.lines()[from..]
        .iter()
        .filter(|l| is_target(&l.target))
        .map(|l| {
            let group = l
                .group
                .and_then(|id| groups.get(&id))
                .map(String::as_str)
                .unwrap_or("none");
            let mut text = format!("{group}: {}", l.level);
            if !l.message.is_empty() {
                write!(text, " message={}", l.message).unwrap();
            }
            for (key, value) in &l.fields {
                let rendered = match key.as_str() {
                    "path" | "file" => value
                        .trim_matches('"')
                        .rsplit(['/', '\\'])
                        .next()
                        .unwrap()
                        .to_owned(),
                    _ => value.trim_matches('"').to_owned(),
                };
                write!(text, " {key}={rendered}").unwrap();
            }
            text
        })
        .collect()
}

fn stacks_since(trace: &Trace, from: usize) -> Vec<Vec<String>> {
    let all = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = all.iter().map(|g| (g.id, g)).collect();
    all[from..]
        .iter()
        .filter(|g| is_target(&g.target))
        .map(|g| ancestor_stack(&by_id, g.id))
        .collect()
}

fn errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|r| is_target(&r.target) && r.level == log::Level::Error)
        .map(|r| r.message)
        .collect()
}

// A card fills the zone its container gives it and is found as `CARD-<node>`;
// its `count` is the state it gives the shell as JSON and takes back.
struct Card {
    node: String,
    count: u64,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

impl shell::NodeState for Card {
    fn save_state(&self, _: &gpui::App) -> serde_json::Value {
        json!({"count": self.count})
    }
    fn restore_state(
        &mut self,
        state: serde_json::Value,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) {
        if let Some(count) = state.get("count").and_then(serde_json::Value::as_u64) {
            self.count = count;
        }
    }
}

// `host` registers `tour.card` with its state, and places the default
// `yard.row` of three cards.
fn extension(app: &mut TestAppContext) -> shell::Extension {
    app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        host.register(cx, "tour.card", &[], move |node, _, _, cx| {
            let card = cx.new(|_| Card {
                node: node.to_string(),
                count: 0,
            });
            card.into()
        });
        host.register_state::<Card>(cx, "tour.card");
        host.place_root(cx, "root", "yard.row");
        for node in ["a", "b", "c"] {
            host.place(cx, node, "tour.card", "root", "children");
        }
        host
    })
}

fn draw(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn open_and_draw(app: &mut TestAppContext) -> gpui::WindowHandle<shell::Shell> {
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
    draw(window, app);
    window
}

// The contract's logging: `state changed` at `trace`, and each save the
// `state-save` group names — `reason=change` after the wait, `reason=quit` at
// quit — holding `file-write`.
#[gpui::test]
fn save_on_change_logging(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("state.json");
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let _host = extension(&mut app);
        app.update(|cx| shell::set_state_file(cx, file.clone()));
        let _window = open_and_draw(&mut app);

        // `state_changed` can run on every keystroke: it is a `trace`.
        let mark = trace.lines().len();
        app.update(shell::state_changed);
        let lines = lines_since(trace, mark);
        assert!(
            lines
                .iter()
                .any(|line| line.contains(": TRACE") && line.contains("state changed")),
            "missing `state changed` at trace: {lines:#?}"
        );

        // When no change has come for 300 ms, the save is the
        // `state-save{windows, nodes}` group with `reason=change`, holding
        // `file-write`.
        let stacks_mark = trace.groups().len();
        app.executor().advance_clock(Duration::from_millis(300));
        app.run_until_parked();
        let stacks = stacks_since(trace, stacks_mark);
        assert!(
            stacks.iter().any(|stack| {
                let save = stack.iter().position(|label| {
                    label.starts_with("state-save")
                        && label.contains("windows=1")
                        && label.contains("nodes=4")
                        && label.contains("reason=change")
                });
                let write = stack.iter().position(|label| {
                    label.starts_with("file-write") && label.contains("state.json")
                });
                matches!((save, write), (Some(save), Some(write)) if save < write)
            }),
            "no `state-save{{windows=1, nodes=4, reason=change}}` holding `file-write`: {stacks:#?}"
        );

        // Quitting writes once more: `state-save{reason=quit}` holding
        // `file-write`.
        let stacks_mark = trace.groups().len();
        app.quit();
        app.run_until_parked();
        let stacks = stacks_since(trace, stacks_mark);
        assert!(
            stacks.iter().any(|stack| {
                let save = stack.iter().position(|label| {
                    label.starts_with("state-save")
                        && label.contains("windows=1")
                        && label.contains("nodes=4")
                        && label.contains("reason=quit")
                });
                let write = stack.iter().position(|label| {
                    label.starts_with("file-write") && label.contains("state.json")
                });
                matches!((save, write), (Some(save), Some(write)) if save < write)
            }),
            "no `state-save{{windows=1, nodes=4, reason=quit}}` holding `file-write`: {stacks:#?}"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}
