#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext, px};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell as shell;

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-node-state-logging-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn is_node_state_diag(target: &str) -> bool {
    target.starts_with("yard_shell")
        || target.starts_with("yard_state")
        || target.starts_with("yard_paths")
        || target.starts_with("yard_migrate")
}

fn is_node_state_span(target: &str) -> bool {
    target.starts_with("yard_shell")
        || target.starts_with("yard_state")
        || target.starts_with("yard_paths")
}

fn format_field(name: &str, value: &str) -> String {
    trace_text::format_field(name, value, trace_text::FieldFormat::STRIP_ALL_PATHS)
}

fn group_label(group: &TraceGroup) -> String {
    trace_text::group_label(group, trace_text::GroupFormat::NAME_STRIP_ALL_PATHS)
}

fn warnings(trace: &Trace) -> Vec<(String, String)> {
    trace
        .records()
        .into_iter()
        .filter(|record| is_node_state_diag(&record.target) && record.level == log::Level::Warn)
        .map(|record| (record.target, record.message))
        .collect()
}

fn errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| is_node_state_diag(&record.target) && record.level == log::Level::Error)
        .map(|record| record.message)
        .collect()
}

fn stack_of(by_id: &BTreeMap<u64, &TraceGroup>, group_id: Option<u64>) -> Vec<String> {
    let mut stack = Vec::new();
    let mut current = group_id;
    while let Some(id) = current {
        let Some(group) = by_id.get(&id) else {
            break;
        };
        stack.push(group_label(group));
        current = group.parent;
    }
    stack.reverse();
    stack
}

fn collect_events(trace: &Trace) -> Vec<(Vec<String>, String)> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
    let mut entries: Vec<(u64, Vec<String>, String)> = Vec::new();
    for line in trace.lines() {
        if !is_node_state_span(&line.target) || line.level == tracing::Level::TRACE {
            continue;
        }
        let stack = stack_of(&by_id, line.group);
        let group = stack.last().cloned().unwrap_or_else(|| "none".to_string());
        let mut text = format!("{group}: {}", line.level);
        if !line.message.is_empty() {
            text.push_str(&format!(" message={}", line.message.replace('"', "")));
        }
        for (k, v) in &line.fields {
            text.push(' ');
            text.push_str(&format_field(k, v));
        }
        entries.push((line.order, stack, text));
    }
    for record in trace.records() {
        if !is_node_state_diag(&record.target) {
            continue;
        }
        let stack = stack_of(&by_id, record.group);
        let group = stack.last().cloned().unwrap_or_else(|| "none".to_string());
        let level = match record.level {
            log::Level::Error => "ERROR",
            log::Level::Warn => "WARN",
            log::Level::Info => "INFO",
            log::Level::Debug => "DEBUG",
            log::Level::Trace => continue,
        };
        entries.push((
            record.order,
            stack,
            format!(
                "{group}: {level} message={}",
                record.message.replace('"', "")
            ),
        ));
    }
    entries.sort_by_key(|(order, _, _)| *order);
    entries
        .into_iter()
        .map(|(_, stack, text)| (stack, text))
        .collect()
}

fn collect_lines(trace: &Trace) -> Vec<String> {
    collect_events(trace)
        .into_iter()
        .map(|(_, line)| line)
        .collect()
}

fn collect_stacks(trace: &Trace) -> Vec<Vec<String>> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
    groups
        .iter()
        .filter(|group| is_node_state_span(&group.target))
        .map(|group| stack_of(&by_id, Some(group.id)))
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
        host.register(cx, "tour.card", &[], |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
                count: 0,
            })
            .into()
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

#[gpui::test]
fn node_state_logging_covers_the_contract_rows(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let file = temp.path().join("state.json");
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();

        // A component registering state gets its own group ending
        // `registered`; each refusal is an `ERROR` in its group.
        let mark = collect_lines(trace).len();
        let host = extension(&mut app);
        app.update(|cx| {
            host.register_state::<Card>(cx, "guest.card");
            host.register_state::<Card>(cx, "tour.card");
        });
        let lines = collect_lines(trace)[mark..].to_vec();
        assert!(
            lines.iter().any(|line| {
                line.starts_with("state-register component=tour.card:")
                    && line.contains("DEBUG")
                    && line.contains("registered")
            }),
            "missing `registered` in state-register: {lines:#?}"
        );
        for component in ["guest.card", "tour.card"] {
            assert!(
                lines.iter().any(|line| {
                    line.starts_with(&format!("state-register component={component}:"))
                        && line.contains("ERROR")
                }),
                "missing the refusal ERROR for {component}: {lines:#?}"
            );
        }
        assert_eq!(errors(trace).len(), 2, "{:?}", errors(trace));

        // Reading at the start: a missing file ends the
        // `state-restore{file}` group with `no saved state`.
        let mark = collect_lines(trace).len();
        let stacks_mark = collect_stacks(trace).len();
        app.update(|cx| shell::set_state_file(cx, file.clone()));
        let _window = open_and_draw(&mut app);
        let lines = collect_lines(trace)[mark..].to_vec();
        assert!(
            lines.iter().any(|line| {
                line.starts_with("state-restore file=state.json") && line.contains("no saved state")
            }),
            "missing `no saved state` in state-restore: {lines:#?}"
        );
        let stacks = collect_stacks(trace)[stacks_mark..].to_vec();
        assert!(
            stacks.iter().any(|stack| {
                stack
                    .last()
                    .is_some_and(|label| label.starts_with("state-restore file=state.json"))
            }),
            "no `state-restore file=state.json` group: {stacks:#?}"
        );

        // Saving at quit is `state-save{windows, nodes}` holding
        // `file-write{path}`.
        let stacks_mark = collect_stacks(trace).len();
        app.quit();
        app.run_until_parked();
        let stacks = collect_stacks(trace)[stacks_mark..].to_vec();
        assert!(
            stacks.iter().any(|stack| {
                let save = stack.iter().position(|label| {
                    label.starts_with("state-save")
                        && label.contains("windows=1")
                        && label.contains("nodes=4")
                });
                let write = stack.iter().position(|label| {
                    label.starts_with("file-write") && label.contains("state.json")
                });
                matches!((save, write), (Some(save), Some(write)) if save < write)
            }),
            "no `state-save windows=1 nodes=4` holding `file-write`: {stacks:#?}"
        );

        // A file that cannot be read ends `state-restore` with the `WARN`,
        // never an `ERROR`.
        fs::write(&file, "this is not json").unwrap();
        let mut broken = cx.new_app();
        let _host = extension(&mut broken);
        let mark = collect_lines(trace).len();
        let warnings_before = warnings(trace).len();
        broken.update(|cx| shell::set_state_file(cx, file.clone()));
        let _window = open_and_draw(&mut broken);
        let lines = collect_lines(trace)[mark..].to_vec();
        let restore_warns: Vec<_> = lines
            .iter()
            .filter(|line| {
                line.starts_with("state-restore file=state.json") && line.contains(": WARN")
            })
            .collect();
        assert_eq!(
            restore_warns.len(),
            1,
            "expected exactly one WARN inside state-restore (from yard_migrate, no duplicate from yard_shell): {lines:#?}"
        );
        let warns = warnings(trace);
        let new_warns = &warns[warnings_before..];
        assert_eq!(
            new_warns.len(),
            1,
            "expected exactly one WARN from yard_migrate and zero from yard_shell: {new_warns:?}"
        );
        assert!(
            new_warns[0].0.starts_with("yard_migrate"),
            "expected WARN from yard_migrate, got: {new_warns:?}"
        );
        assert!(
            !new_warns
                .iter()
                .any(|(target, _)| target.starts_with("yard_shell")),
            "unexpected duplicate WARN from yard_shell: {new_warns:?}"
        );
        assert_eq!(
            errors(trace).len(),
            2,
            "an unreadable state file is not an ERROR: {:?}",
            errors(trace)
        );

        // A good file: `read {windows, nodes}` ends the group, and every
        // state given is a `debug` inside the view's `component-create`.
        fs::write(
            &file,
            json!({
                "version": 1,
                "windows": [{
                    "a": {"component": "tour.card", "state": {"count": 3}},
                    "b": {"component": "tour.card", "state": {"count": 5}},
                    "c": {"component": "tour.card", "state": {"count": 7}},
                }],
            })
            .to_string(),
        )
        .unwrap();
        let mut restart = cx.new_app();
        let _host = extension(&mut restart);
        let mark = collect_lines(trace).len();
        restart.update(|cx| shell::set_state_file(cx, file.clone()));
        let _window = open_and_draw(&mut restart);
        let lines = collect_lines(trace)[mark..].to_vec();
        assert!(
            lines.iter().any(|line| {
                line.starts_with("state-restore file=state.json")
                    && line.contains("DEBUG")
                    && line.contains("read")
                    && line.contains("windows=1")
                    && line.contains("nodes=3")
            }),
            "missing `read {{windows, nodes}}` in state-restore: {lines:#?}"
        );
        let events = collect_events(trace)[mark..].to_vec();
        for node in ["a", "b", "c"] {
            assert!(
                events.iter().any(|(stack, line)| {
                    line.contains("DEBUG")
                        && line.contains("state given")
                        && line.contains(&format!("node={node}"))
                        && stack.iter().any(|label| {
                            label.starts_with("component-create")
                                && label.contains(&format!("node={node}"))
                        })
                }),
                "no `state given` for {node} inside its component-create: {events:#?}"
            );
        }
        assert_eq!(errors(trace).len(), 2, "{:?}", errors(trace));
    });
}
