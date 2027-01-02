//! Props delivered after the update keep their documented logging.
//! A `set_props`, a reset, and a layout switch made by a component from its own
//! `cx.listener` log in the same groups and at the same levels as before:
//! `props set`, `props-read`, and `view told` inside `layout-op{op=props}`;
//! `view told` inside `layout-reset` and inside `layout-switch`.

#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{
    InteractiveElement, IntoElement, StatefulInteractiveElement, Styled, TestAppContext, px,
};
use serde_json::json;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn group_label(group: &TraceGroup) -> String {
    trace_text::group_label(group, trace_text::GroupFormat::NAME_TRIM)
}

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell", "yard_layout"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME_TRIM,
            fields: trace_text::FieldFormat::TRIM,
            message_quotes: trace_text::Quotes::Trim,
            records: Some(trace_text::RecordFilter {
                targets: &["yard_shell"],
                min_level: log::Level::Trace,
                levels: trace_text::RecordLevels::OtherAsInfo,
                message_quotes: trace_text::Quotes::Keep,
            }),
        },
    )
}

fn nested(groups: &[TraceGroup], parent: &str, child: &str) -> bool {
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
    groups.iter().any(|group| {
        group_label(group) == child
            && group
                .parent
                .and_then(|id| by_id.get(&id))
                .is_some_and(|p| group_label(p).starts_with(parent))
    })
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

/// Every `PropsView::set_props` call, as (node, props), in order.
type Told = Rc<RefCell<Vec<(String, CardProps)>>>;
/// What the card's click does, inside the card's own `cx.listener`.
type Act = Rc<dyn Fn(&str, &mut gpui::Window, &mut gpui::App)>;
type OnClick = Rc<RefCell<Option<Act>>>;

struct Card {
    node: String,
    told: Told,
    on_click: OnClick,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let selector = format!("CARD-{}", self.node);
        gpui::div()
            .id(gpui::SharedString::from(self.node.clone()))
            .debug_selector(move || selector)
            .size_full()
            .on_click(cx.listener(|card, _, window, cx| {
                let act = card.on_click.borrow().clone();
                if let Some(act) = act {
                    act(&card.node, window, cx);
                }
            }))
    }
}

impl shell::PropsView<CardProps> for Card {
    fn set_props(&mut self, props: CardProps, _: &mut gpui::Context<Self>) {
        self.told.borrow_mut().push((self.node.clone(), props));
    }
}

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "yard-shell-props-own-listener-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn click(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) {
    let mut visual = gpui::VisualTestContext::from_window(window.into(), app);
    visual.update(|window, cx| {
        let _ = window.draw(cx);
    });
    let bounds = visual
        .debug_bounds("CARD-alpha")
        .expect("alpha's card is drawn");
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
    visual.run_until_parked();
}

fn told_lines<'a>(lines: &'a [String], group: &str) -> Vec<&'a String> {
    lines
        .iter()
        .filter(|line| line.contains("view told") && line.contains("node=alpha"))
        .inspect(|line| {
            assert!(
                line.starts_with(group) && line.contains(": DEBUG"),
                "`view told` is not a DEBUG line of {group}: {line}"
            );
        })
        .collect()
}

#[gpui::test]
fn props_changes_from_an_own_listener_log_in_their_documented_groups(cx: &mut TestAppContext) {
    let told = Told::default();
    let on_click = OnClick::default();
    let temp = TempDir::new();
    let (lines, groups, after_set, after_reset) = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let host = app.update(|cx| {
            yard_ui::init(cx);
            // Named layouts keep their user layers in files, so the switch
            // logs no WARN about missing files.
            let layouts = temp.0.clone();
            shell::set_named_layout_files(cx, move |name| layouts.join(format!("{name}.json")));
            let host = shell::Extension::new(cx, "tour").unwrap();
            let told = told.clone();
            let on_click = on_click.clone();
            host.register_with_props::<CardProps, Card>(
                cx,
                "tour.card",
                &[],
                move |_, node, _, _, _| Card {
                    node: node.to_string(),
                    told: told.clone(),
                    on_click: on_click.clone(),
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
            host.named_layout(cx, "tour.named", |layout| {
                layout.set_props("alpha", json!({"title": "Named"}));
            });
            host
        });
        let window = {
            let __yard_open = app.update(|cx| {
                cx.open_window(
                    gpui::WindowOptions {
                        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(900.), px(600.)),
                        ))),
                        ..Default::default()
                    },
                    shell::new_shell,
                )
            });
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

        // The component sets its own props.
        let set = host.clone();
        *on_click.borrow_mut() = Some(Rc::new(move |node, window, cx| {
            set.set_props(window, cx, node, json!({"tint": "warning", "count": 2}));
        }));
        click(window, &mut app);
        let after_set = collect_lines(trace).len();

        // The component resets the layout.
        let reset = host.clone();
        *on_click.borrow_mut() = Some(Rc::new(move |_, window, cx| {
            reset.reset_layout(window, cx);
        }));
        click(window, &mut app);
        let after_reset = collect_lines(trace).len();

        // The component shows a named layout.
        let show = host.clone();
        *on_click.borrow_mut() = Some(Rc::new(move |_, window, cx| {
            show.show_layout(window, cx, "tour.named");
        }));
        click(window, &mut app);

        // Each change reached the view once, in order.
        assert_eq!(
            *told.borrow(),
            [
                ("alpha".to_string(), CardProps::new("Alpha", "warning", 2)),
                ("alpha".to_string(), CardProps::new("Alpha", "accent", 0)),
                ("alpha".to_string(), CardProps::new("Named", "accent", 0)),
            ]
        );
        let groups: Vec<TraceGroup> = trace
            .groups()
            .into_iter()
            .filter(|group| group.target.starts_with("yard_shell"))
            .collect();
        (collect_lines(trace), groups, after_set, after_reset)
    });
    let read = "props-read component=tour.card node=alpha";

    // No step is a problem: nothing above INFO is logged.
    let problems: Vec<&String> = lines
        .iter()
        .filter(|line| line.contains(": WARN") || line.contains(": ERROR"))
        .collect();
    assert!(problems.is_empty(), "{problems:#?}");

    // The own `set_props`: `props set`, then the read, then `view told`, all
    // inside the operation's group, and it is recorded like the others.
    let op = "layout-op extension=tour node=alpha op=props";
    let set_lines = &lines[..after_set];
    let position = |what: &str, from: usize, predicate: &dyn Fn(&str) -> bool| {
        set_lines[from..]
            .iter()
            .position(|line| predicate(line))
            .unwrap_or_else(|| panic!("missing {what} in {set_lines:#?}"))
            + from
    };
    let set = position("props set", 0, &|line| {
        line.starts_with(op) && line.contains("DEBUG message=props set")
    });
    assert!(set_lines[set].contains("tint") && set_lines[set].contains("count"));
    let read_line = position("props read", set + 1, &|line| {
        line.starts_with(read) && line.contains("DEBUG message=props read")
    });
    let told_line = position("view told", read_line + 1, &|line| {
        line.starts_with(op) && line.contains("DEBUG message=view told node=alpha")
    });
    assert!(set < read_line && read_line < told_line);
    assert_eq!(told_lines(set_lines, op).len(), 1, "{set_lines:#?}");
    assert!(
        set_lines
            .iter()
            .any(|line| line.starts_with(op) && line.contains("DEBUG message=recorded")),
        "{set_lines:#?}"
    );
    assert!(
        nested(&groups, op, read),
        "no props-read group inside the op in {groups:#?}"
    );

    // The reset tells the view once, in its own group.
    let reset = "layout-reset extension=tour";
    let reset_lines = &lines[after_set..after_reset];
    assert_eq!(told_lines(reset_lines, reset).len(), 1, "{reset_lines:#?}");
    assert!(
        reset_lines
            .iter()
            .any(|line| line.starts_with(read) && line.contains("DEBUG message=props read")),
        "{reset_lines:#?}"
    );
    assert!(
        nested(&groups, reset, read),
        "no props-read group inside the reset in {groups:#?}"
    );

    // The switch tells the view once, in its own group.
    let switch = "layout-switch from=yard.default to=tour.named";
    let switch_lines = &lines[after_reset..];
    assert_eq!(
        told_lines(switch_lines, switch).len(),
        1,
        "{switch_lines:#?}"
    );
    assert!(
        switch_lines
            .iter()
            .any(|line| line.starts_with(read) && line.contains("DEBUG message=props read")),
        "{switch_lines:#?}"
    );
    assert!(
        nested(&groups, switch, read),
        "no props-read group inside the switch in {groups:#?}"
    );
}
