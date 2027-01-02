#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{IntoElement, TestAppContext, px};
use serde_json::json;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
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
            targets: &["yard_shell", "yard_layout", "yard_paths"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME_TRIM,
            fields: trace_text::FieldFormat::TRIM,
            message_quotes: trace_text::Quotes::Keep,
            records: Some(trace_text::RecordFilter {
                targets: &["yard_shell"],
                min_level: log::Level::Trace,
                levels: trace_text::RecordLevels::OtherAsInfo,
                message_quotes: trace_text::Quotes::Keep,
            }),
        },
    )
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct CardProps {
    title: String,
    tint: String,
    count: u32,
}

impl CardProps {
    fn new(title: &str, tint: &str, count: u32) -> Self {
        Self {
            title: title.into(),
            tint: tint.into(),
            count,
        }
    }
}

type Told = Rc<RefCell<Vec<(String, CardProps)>>>;

struct Card {
    node: String,
    told: Told,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
    }
}

impl shell::PropsView<CardProps> for Card {
    fn set_props(&mut self, props: CardProps, _: &mut gpui::Context<Self>) {
        self.told.borrow_mut().push((self.node.clone(), props));
    }
}

fn position(lines: &[String], what: &str, predicate: impl Fn(&str) -> bool) -> usize {
    lines
        .iter()
        .position(|line| predicate(line))
        .unwrap_or_else(|| panic!("missing {what} in {lines:#?}"))
}

#[gpui::test]
fn set_props_logs_its_group_the_read_and_the_telling(cx: &mut TestAppContext) {
    let told = Told::default();
    let (lines, stacks, before_reset) = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let host = app.update(|cx| {
            yard_ui::init(cx);
            let host = shell::Extension::new(cx, "tour").unwrap();
            let told = told.clone();
            host.register_with_props::<CardProps, Card>(
                cx,
                "tour.card",
                &["body"],
                move |_, node, _, _, _| Card {
                    node: node.to_string(),
                    told: told.clone(),
                },
            );
            host.place_root(cx, "root", "yard.row");
            host.place_with_props(
                cx,
                "alpha",
                "tour.card",
                "root",
                "children",
                json!({"title": "Alpha", "tint": "accent"}),
            );
            host.place_with_props(
                cx,
                "broken",
                "tour.card",
                "root",
                "children",
                json!({"title": "Broken", "tint": 42}),
            );
            // Props that do not encode as a JSON object are an ERROR in the group
            // of the call.
            host.place_with_props(cx, "badplace", "tour.card", "root", "children", vec![1]);
            host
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
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_props(window, cx, "alpha", json!({"tint": "warning", "count": 2}));
                host.set_props(window, cx, "ghost", json!({"title": "G"}));
                host.set_props(window, cx, "alpha", json!("not an object"));
            })
            .unwrap();
        let before_reset = collect_lines(trace).len();
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| host.reset_layout(window, cx))
            .unwrap();
        // The view was told the merged props, then its defaults after the reset.
        assert_eq!(
            *told.borrow(),
            [
                ("alpha".to_string(), CardProps::new("Alpha", "warning", 2)),
                ("alpha".to_string(), CardProps::new("Alpha", "accent", 0)),
            ]
        );
        (collect_lines(trace), collect_stacks(trace), before_reset)
    });
    let op = "layout-op extension=tour node=alpha op=props";

    // The props-read group sits inside the operation's group.
    assert!(
        stacks.iter().any(|stack| stack
            .windows(2)
            .any(|pair| pair[0] == op && pair[1] == "props-read component=tour.card node=alpha")),
        "no props-read group inside the op in {stacks:#?}"
    );
    // Inside the op: `props set`, then the read, then `view told`.
    let set = position(&lines, "props set", |line| {
        line.starts_with(op) && line.contains("DEBUG message=props set")
    });
    assert!(lines[set].contains("tint") && lines[set].contains("count"));
    let read = position(&lines[set + 1..], "props read", |line| {
        line.starts_with("props-read component=tour.card node=alpha")
            && line.contains("DEBUG message=props read")
    }) + set
        + 1;
    let told_line = position(&lines[read + 1..], "view told", |line| {
        line.starts_with(op)
            && line.contains("DEBUG")
            && line.contains("view told")
            && line.contains("alpha")
    }) + read
        + 1;
    assert!(set < read && read < told_line);
    // It is recorded like the other operations.
    assert!(
        lines
            .iter()
            .any(|line| { line.starts_with(op) && line.contains("DEBUG message=recorded") })
    );
    // A node not in the tree is refused inside the op, at INFO.
    assert!(lines.iter().any(|line| {
        line.starts_with("layout-op extension=tour node=ghost op=props")
            && line.contains("INFO")
            && line.contains("the node is not in the tree")
    }));
    // Props that do not encode as an object are an ERROR in the group of the call.
    assert!(
        lines
            .iter()
            .any(|line| { line.starts_with(op) && line.contains(": ERROR") })
    );
    assert!(lines.iter().any(|line| {
        line.starts_with("node-place ")
            && line.contains("node=badplace")
            && line.contains(": ERROR")
    }));
    // A bad value logs one WARN, inside the props-read group.
    let warns: Vec<&String> = lines[..before_reset]
        .iter()
        .filter(|line| line.contains(": WARN"))
        .collect();
    assert_eq!(warns.len(), 1, "{lines:#?}");
    assert!(
        warns[0].starts_with(
            "props-read component=tour.card node=broken: WARN message=prop tint of node broken cannot be read:"
        ),
        "{}",
        warns[0]
    );
    assert!(warns[0].ends_with("the default is used"), "{}", warns[0]);
    // The reset tells the view in its own group.
    assert!(lines[before_reset..].iter().any(|line| {
        line.starts_with("layout-reset extension=tour:")
            && line.contains("DEBUG")
            && line.contains("view told")
            && line.contains("alpha")
    }));
}
