#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, IntoElement, ParentElement, Styled, TestAppContext, px};
use std::{cell::RefCell, rc::Rc};
use yard_log_capture::{TraceGroup, TraceLine};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn group_label(group: &TraceGroup) -> String {
    trace_text::group_label(group, trace_text::GroupFormat::NAME)
}

fn line_label(groups: &[TraceGroup], line: &TraceLine) -> String {
    let group = line
        .group
        .and_then(|id| groups.iter().find(|g| g.id == id))
        .map(group_label)
        .unwrap_or_else(|| "none".to_string());
    let mut s = format!("{group}: {} message={}", line.level, line.message);
    for (k, v) in &line.fields {
        use std::fmt::Write;
        write!(s, " {k}={v}").unwrap();
    }
    s
}

// The model a `tour.counter` node gives to the nodes under it: a number.
struct Count(u32);

type Shown = Rc<RefCell<Vec<(String, Option<u32>)>>>;

// A view that asks for a Count on every frame and records what it receives.
struct Asking {
    node: String,
    shown: Shown,
}

impl gpui::Render for Asking {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let value = shell::context::<Count>(window, cx, &self.node).map(|model| model.read(cx).0);
        let node = self.node.clone();
        let shown = self.shown.clone();
        gpui::div().size_full().child(
            gpui::canvas(
                move |_, _, _| shown.borrow_mut().push((node, value)),
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
    }
}

// A view that draws its `body` slot.
struct Container {
    node: String,
    slots: shell::Slots,
    shown: Shown,
}

impl gpui::Render for Container {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        let shown = self.shown.clone();
        gpui::div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                gpui::canvas(
                    move |_, _, _| shown.borrow_mut().push((node, None)),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(
                self.slots
                    .views("body")
                    .into_iter()
                    .map(|view| gpui::div().flex_1().min_h_0().child(view)),
            )
    }
}

fn draw(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext, shown: &Shown) {
    shown.borrow_mut().clear();
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn open_and_draw(app: &mut TestAppContext, shown: &Shown) -> gpui::WindowHandle<shell::Shell> {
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
    window.update(app, |_, window, _| window.refresh()).unwrap();
    draw(window, app, shown);
    window
}

// True when a `context {node, model, from}` trace line was recorded, with
// either quoting of the field values.
fn has_context_line(lines: &[String], node: &str, model: &str, from: &str) -> bool {
    lines.iter().any(|line| {
        line.contains("TRACE")
            && line.contains("message=context")
            && [("node", node), ("model", model), ("from", from)]
                .iter()
                .all(|(name, value)| {
                    line.contains(&format!("{name}={value}"))
                        || line.contains(&format!("{name}=\"{value}\""))
                })
    })
}

#[gpui::test]
fn contexts_log_declarations_creation_asks_and_the_refused_move(cx: &mut TestAppContext) {
    let (groups, lines, errors) = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let shown = Shown::default();
        let host = app.update(|cx| {
            yard_ui::init(cx);
            let host = shell::Extension::new(cx, "tour").unwrap();
            let counter_shown = shown.clone();
            host.register(cx, "tour.counter", &["body"], move |node, slots, _, cx| {
                cx.new(|_| Container {
                    node: node.to_string(),
                    slots,
                    shown: counter_shown.clone(),
                })
                .into()
            });
            host.provide::<Count>(cx, "tour.counter", |_, cx| cx.new(|_| Count(5)));
            let card_shown = shown.clone();
            host.register(cx, "tour.count_card", &[], move |node, _, _, cx| {
                cx.new(|_| Asking {
                    node: node.to_string(),
                    shown: card_shown.clone(),
                })
                .into()
            });
            host.require_context::<Count>(cx, "tour.count_card");
            let leaf_shown = shown.clone();
            host.register(cx, "tour.leaf", &[], move |node, _, _, cx| {
                cx.new(|_| Asking {
                    node: node.to_string(),
                    shown: leaf_shown.clone(),
                })
                .into()
            });
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "counter", "tour.counter", "root", "children");
            host.place(cx, "left", "tour.count_card", "counter", "body");
            host.place(cx, "outside", "tour.leaf", "root", "children");
            host
        });
        let window = open_and_draw(&mut app, &shown);
        // A refused move logs its INFO inside layout-op{op=move}: left requires
        // a model that nothing above root gives and the window does not.
        window
            .update(&mut app, |_, window, cx| {
                host.move_node(window, cx, "left", "root", "children", 0)
            })
            .unwrap();
        // The window is given a model: outside asks for it on the next frame.
        app.update(|cx| {
            let model = cx.new(|_| Count(7));
            host.provide_window::<Count>(cx, model);
        });
        draw(window, &mut app, &shown);
        // A refused declaration logs an ERROR in its group.
        app.update(|cx| host.provide::<Count>(cx, "tour.counter", |_, cx| cx.new(|_| Count(0))));
        let groups = trace.groups();
        let lines = trace
            .lines()
            .into_iter()
            .filter(|l| l.target.starts_with("yard_shell") || l.target.starts_with("yard_layout"))
            .map(|l| line_label(&groups, &l))
            .collect::<Vec<_>>();
        let errors = trace
            .records()
            .into_iter()
            .filter(|r| r.target.starts_with("yard_shell") && r.level == log::Level::Error)
            .map(|r| r.message)
            .collect::<Vec<_>>();
        (groups, lines, errors)
    });
    for g in groups
        .iter()
        .filter(|g| g.target.starts_with("yard_shell") || g.target.starts_with("yard_layout"))
    {
        assert!(g.entered, "group {} must be entered: {g:#?}", g.name);
    }
    let spans: Vec<String> = groups.iter().map(group_label).collect();
    // Each declaration opens context-declare{component, model, kind} and logs
    // `declared` inside it.
    for (component, model, kind) in [
        (Some("tour.counter"), "Count", "provide"),
        (Some("tour.count_card"), "Count", "require"),
        (None, "Count", "window"),
    ] {
        let declared = spans.iter().any(|label| {
            label.starts_with("context-declare")
                && label.contains(model)
                && label.contains(kind)
                && component.is_none_or(|component| label.contains(component))
                && lines.contains(&format!("{label}: DEBUG message=declared"))
        });
        assert!(
            declared,
            "missing context-declare for {component:?}/{model}/{kind} with `declared` in spans {spans:?} lines {lines:#?}"
        );
    }
    // `context created {node, model}` inside `component-create`.
    assert!(
        lines.iter().any(|line| {
            line.starts_with("component-create ")
                && line.contains("node=counter")
                && line.contains("DEBUG")
                && line.contains("context created")
                && line.contains("Count")
        }),
        "missing `context created` inside component-create in {lines:#?}"
    );
    // The refused move's INFO inside layout-op{op=move}.
    assert!(
        lines.iter().any(|line| {
            line.starts_with("layout-op extension=tour node=left op=move: INFO")
                && line.contains("left requires a Count model, and none is above root")
        }),
        "missing the refused move's INFO in {lines:#?}"
    );
    // Views ask on every frame: from the giving node, none, then the window.
    for (node, from) in [
        ("left", "counter"),
        ("outside", "none"),
        ("outside", "window"),
    ] {
        assert!(
            has_context_line(&lines, node, "Count", from),
            "missing `context` line for {node} from {from} in {lines:#?}"
        );
    }
    // The refused second provide of Count for tour.counter is an ERROR.
    assert!(
        errors
            .iter()
            .any(|message| message.contains("tour.counter")),
        "missing the refused provide ERROR in {errors:?}"
    );
}
