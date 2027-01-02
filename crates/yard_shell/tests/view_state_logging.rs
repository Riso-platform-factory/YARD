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
use yard_layout::NodeId;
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
            "yard-shell-view-state-logging-{}-{}-{nanos:x}",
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

fn is_target(target: &str) -> bool {
    target.starts_with("yard_shell")
        || target.starts_with("yard_state")
        || target.starts_with("yard_paths")
}

fn diag_messages(trace: &Trace, level: log::Level) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| is_target(&record.target) && record.level == level)
        .map(|record| record.message)
        .collect()
}

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell", "yard_state", "yard_paths"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME_STRIP_ALL,
            fields: trace_text::FieldFormat::STRIP_ALL,
            message_quotes: trace_text::Quotes::StripAll,
            records: Some(trace_text::RecordFilter {
                targets: &["yard_shell", "yard_state", "yard_paths"],
                min_level: log::Level::Debug,
                levels: trace_text::RecordLevels::Standard,
                message_quotes: trace_text::Quotes::StripAll,
            }),
        },
    )
}

fn stack_of(by_id: &BTreeMap<u64, &TraceGroup>, group_id: Option<u64>) -> Vec<String> {
    let mut stack = Vec::new();
    let mut current = group_id;
    while let Some(id) = current {
        let Some(group) = by_id.get(&id) else {
            break;
        };
        stack.push(trace_text::group_label(
            group,
            trace_text::GroupFormat::NAME_STRIP_ALL,
        ));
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
        if !is_target(&line.target) || line.level == tracing::Level::TRACE {
            continue;
        }
        let stack = stack_of(&by_id, line.group);
        let group = stack.last().map_or("none", String::as_str);
        let mut text = format!("{group}: {}", line.level);
        if !line.message.is_empty() {
            text.push_str(&format!(
                " message={}",
                trace_text::Quotes::StripAll.apply(&line.message)
            ));
        }
        for (k, v) in &line.fields {
            text.push(' ');
            text.push_str(&trace_text::format_field(
                k,
                v,
                trace_text::FieldFormat::STRIP_ALL,
            ));
        }
        entries.push((line.order, stack, text));
    }
    for record in trace.records() {
        if !is_target(&record.target) || record.level == log::Level::Trace {
            continue;
        }
        let stack = stack_of(&by_id, record.group);
        let group = stack.last().map_or("none", String::as_str);
        let level = match record.level {
            log::Level::Error => "ERROR",
            log::Level::Warn => "WARN",
            log::Level::Info => "INFO",
            log::Level::Debug => "DEBUG",
            log::Level::Trace => continue,
        };
        let text = format!(
            "{group}: {level} message={}",
            trace_text::Quotes::StripAll.apply(&record.message)
        );
        entries.push((record.order, stack, text));
    }
    entries.sort_by_key(|(order, _, _)| *order);
    entries
        .into_iter()
        .map(|(_, stack, text)| (stack, text))
        .collect()
}

// A card fills the zone its container gives it and is found as `CARD-<node>`.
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

// `host` registers `tour.card` and places a row of the card `a` and the
// `right` tabs container over `b`, `c`, `d`.
fn extension(app: &mut TestAppContext) -> shell::Extension {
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
        host.place(cx, "a", "tour.card", "root", "children");
        host.place(cx, "right", "yard.tabs", "root", "children");
        for node in ["b", "c", "d"] {
            host.place(cx, node, "tour.card", "right", "children");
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

fn id(value: &str) -> NodeId {
    NodeId::parse(value).unwrap()
}

// The contract's logging: `state-register` for `yard.tabs` and `yard.window`
// when the shell starts; the `state given` of feature 1 inside
// `component-create`; `tab given {tabs, tab}` at `debug` once, at the
// container's first layout; `zoom given {node}` at `debug` inside
// `shell-create`; and a `WARN` for a state that cannot be read while the
// default is kept.
#[gpui::test]
fn view_state_logging_covers_the_contract_rows(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let file = temp.path().join("state.json");
    yard_log_capture::capture_logs(|trace| {
        // A saved tab `d` and a saved zoom `a` are given back when the
        // window opens.
        fs::write(
            &file,
            json!({
                "version": 1,
                "windows": [{
                    "right": {"component": "yard.tabs", "state": {"selected": "d"}},
                    "window": {"component": "yard.window", "state": {"zoomed": "a"}},
                }],
            })
            .to_string(),
        )
        .unwrap();
        let mut app = cx.new_app();
        let _host = extension(&mut app);
        app.update(|cx| shell::set_state_file(cx, file.clone()));
        let mark = collect_lines(trace).len();
        let window = open_and_draw(&mut app);
        let lines = collect_lines(trace)[mark..].to_vec();
        let events = collect_events(trace)[mark..].to_vec();

        // The shell registers its two states when it starts.
        for component in ["yard.tabs", "yard.window"] {
            assert!(
                lines.iter().any(|line| {
                    line.starts_with(&format!("state-register component={component}:"))
                        && line.contains("DEBUG")
                        && line.contains("registered")
                }),
                "missing `registered` inside state-register for {component}: {lines:#?}"
            );
        }

        // The saved tab is given to the container as its state, inside
        // `component-create` — the `state given {node}` of feature 1.
        assert!(
            events.iter().any(|(stack, line)| {
                line.contains("state given")
                    && line.contains("node=right")
                    && stack
                        .iter()
                        .any(|label| label.starts_with("component-create"))
            }),
            "no `state given {{node}}` for `right` inside component-create: {events:#?}"
        );

        // And it is applied once, at the container's first layout.
        let tab_given = lines
            .iter()
            .filter(|line| line.contains("tab given"))
            .count();
        assert_eq!(tab_given, 1, "`tab given` is not logged once: {lines:#?}");
        assert!(
            lines.iter().any(|line| {
                line.contains("DEBUG")
                    && line.contains("tab given")
                    && line.contains("tabs=right")
                    && line.contains("tab=d")
            }),
            "bad `tab given {{tabs, tab}}`: {lines:#?}"
        );

        // The saved zoom is given inside `shell-create`.
        assert!(
            events.iter().any(|(stack, line)| {
                line.contains("DEBUG")
                    && line.contains("zoom given")
                    && line.contains("node=a")
                    && stack.iter().any(|label| label.starts_with("shell-create"))
            }),
            "no `zoom given {{node}}` inside shell-create: {events:#?}"
        );
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::selected_tab(
                    window, cx, "right"
                ))
                .unwrap(),
            Some(id("d"))
        );
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
                .unwrap()
                .as_deref(),
            Some("a")
        );

        // Frames that lay the container out again do not log `tab given`
        // again.
        draw(window, &mut app);
        draw(window, &mut app);
        let lines = collect_lines(trace)[mark..].to_vec();
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.contains("tab given"))
                .count(),
            1,
            "`tab given` logged more than once: {lines:#?}"
        );

        // A state that cannot be read — `selected` that is not a string or
        // `null`, `window`'s state that is not an object — warns, and the
        // default is kept while the other state still applies.
        for (right, window, expected_tab, expected_zoom) in [
            (
                json!({"selected": 7}),
                json!({"zoomed": "a"}),
                "b",
                Some("a"),
            ),
            (json!({"selected": "d"}), json!("oops"), "d", None),
        ] {
            let bad = TempDir::new();
            let file = bad.path().join("state.json");
            fs::write(
                &file,
                json!({
                    "version": 1,
                    "windows": [{
                        "right": {"component": "yard.tabs", "state": right},
                        "window": {"component": "yard.window", "state": window},
                    }],
                })
                .to_string(),
            )
            .unwrap();
            let mut broken = cx.new_app();
            let _host = extension(&mut broken);
            broken.update(|cx| shell::set_state_file(cx, file.clone()));
            let warnings_before = diag_messages(trace, log::Level::Warn).len();
            let opened = open_and_draw(&mut broken);
            assert!(
                diag_messages(trace, log::Level::Warn).len() > warnings_before,
                "an unreadable view state did not warn: {right} / {window}"
            );
            assert_eq!(
                gpui::AnyWindowHandle::from(opened)
                    .update(&mut broken, |_, window, cx| shell::selected_tab(
                        window, cx, "right"
                    ))
                    .unwrap(),
                Some(id(expected_tab))
            );
            assert_eq!(
                gpui::AnyWindowHandle::from(opened)
                    .update(&mut broken, |_, window, cx| shell::zoomed(window, cx))
                    .unwrap()
                    .as_deref(),
                expected_zoom
            );
        }
        let errs = diag_messages(trace, log::Level::Error);
        assert!(errs.is_empty(), "{errs:?}");
    });
}
