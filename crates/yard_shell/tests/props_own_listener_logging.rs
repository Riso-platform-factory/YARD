//! YARD#148: props delivered after the update keep their documented logging.
//! A `set_props`, a reset, and a layout switch made by a component from its own
//! `cx.listener` log in the same groups and at the same levels as before:
//! `props set`, `props-read`, and `view told` inside `layout-op{op=props}`;
//! `view told` inside `layout-reset` and inside `layout-switch`.

use gpui::{
    InteractiveElement, IntoElement, StatefulInteractiveElement, Styled, TestAppContext, px,
};
use serde_json::json;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Mutex},
};
use yard_shell as shell;

// The target of the bridged diagnostic log records.
const PROBE: &str = "props_own_listener_probe";

#[derive(Default)]
struct Captured {
    spans: BTreeMap<u64, String>,
    entered: Vec<u64>,
    lines: Vec<String>,
    span_stacks: Vec<Vec<String>>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

#[derive(Default)]
struct Fields(String);
impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write;
        write!(self.0, " {}={value:?}", field.name()).unwrap();
    }
}

impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut captured = self.0.lock().unwrap();
        let id = captured.spans.len() as u64 + 1;
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let label = format!("{}{}", attributes.metadata().name(), fields.0);
        if attributes.metadata().target().starts_with("yard_shell") {
            let mut stack: Vec<String> = captured
                .entered
                .iter()
                .map(|entered| captured.spans[entered].clone())
                .collect();
            stack.push(label.clone());
            captured.span_stacks.push(stack);
        }
        captured.spans.insert(id, label);
        tracing::span::Id::from_u64(id)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let target = event.metadata().target();
        if (!target.starts_with("yard_shell")
            && !target.starts_with("yard_layout")
            && target != PROBE)
            || *event.metadata().level() == tracing::Level::TRACE
        {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut captured = self.0.lock().unwrap();
        let group = captured
            .entered
            .last()
            .map(|id| captured.spans[id].as_str())
            .unwrap_or("none");
        let line = format!("{group}: {}{}", event.metadata().level(), fields.0);
        captured.lines.push(line);
    }
    fn enter(&self, id: &tracing::span::Id) {
        self.0.lock().unwrap().entered.push(id.into_u64());
    }
    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop(), Some(id.into_u64()));
    }
}

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_shell")
    }
    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        match record.level() {
            log::Level::Error => tracing::error!(target: PROBE, "{}", record.args()),
            log::Level::Warn => tracing::warn!(target: PROBE, "{}", record.args()),
            _ => tracing::info!(target: PROBE, "{}", record.args()),
        }
    }
    fn flush(&self) {}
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

fn nested(stacks: &[Vec<String>], parent: &str, child: &str) -> bool {
    stacks.iter().any(|stack| {
        stack
            .windows(2)
            .any(|pair| pair[0].starts_with(parent) && pair[1] == child)
    })
}

// Alone in this binary: installs the process-wide diagnostic logger and
// captures every callsite that reaches the traced lines.
//
// Fails before the fix: the `set_props` in the listener tells the view that is
// running the listener, and GPUI panics.
#[gpui::test]
fn props_changes_from_an_own_listener_log_in_their_documented_groups(cx: &mut TestAppContext) {
    let trace = Trace::default();
    let told = Told::default();
    let on_click = OnClick::default();
    let temp = TempDir::new();
    let (after_set, after_reset) = tracing::subscriber::with_default(trace.clone(), || {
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
        *on_click.borrow_mut() = Some(Rc::new(move |node, _, cx| {
            set.set_props(cx, node, json!({"tint": "warning", "count": 2}));
        }));
        click(window, &mut app);
        let after_set = trace.0.lock().unwrap().lines.len();

        // The component resets the layout.
        let reset = host.clone();
        *on_click.borrow_mut() = Some(Rc::new(move |_, window, cx| {
            reset.reset_layout(window, cx);
        }));
        click(window, &mut app);
        let after_reset = trace.0.lock().unwrap().lines.len();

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
        (after_set, after_reset)
    });
    let captured = trace.0.lock().unwrap();
    assert!(captured.entered.is_empty());
    let lines: Vec<String> = captured
        .lines
        .iter()
        .map(|line| line.replace('"', ""))
        .collect();
    let stacks: Vec<Vec<String>> = captured
        .span_stacks
        .iter()
        .map(|stack| stack.iter().map(|span| span.replace('"', "")).collect())
        .collect();
    let read = "props-read node=alpha component=tour.card";

    // No step is a problem: nothing above INFO is logged.
    let problems: Vec<&String> = lines
        .iter()
        .filter(|line| line.contains(": WARN") || line.contains(": ERROR"))
        .collect();
    assert!(problems.is_empty(), "{problems:#?}");

    // The own `set_props`: `props set`, then the read, then `view told`, all
    // inside the operation's group, and it is recorded like the others.
    let op = "layout-op op=props node=alpha extension=tour";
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
        nested(&stacks, op, read),
        "no props-read group inside the op in {stacks:#?}"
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
        nested(&stacks, reset, read),
        "no props-read group inside the reset in {stacks:#?}"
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
        nested(&stacks, switch, read),
        "no props-read group inside the switch in {stacks:#?}"
    );
}
