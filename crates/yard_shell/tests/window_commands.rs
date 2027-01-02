use gpui::{
    AnyWindowHandle, App, AppContext, Context, InteractiveElement, IntoElement, Modifiers,
    ParentElement, Pixels, Render, Size, StatefulInteractiveElement, Styled, TestAppContext,
    VisualTestContext, Window, WindowHandle, div, px, size,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{cell::RefCell, collections::BTreeMap, fs, path::Path, rc::Rc};
use yard_layout::{NodeId, Position};
use yard_shell::{self as shell, Extension, NodeInfo, Page, Shell, Slots};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct CardProps {
    label: Option<String>,
}

struct Card {
    node: String,
    props: CardProps,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

impl shell::PropsView<CardProps> for Card {
    fn set_props(&mut self, props: CardProps, _: &mut Context<Self>) {
        self.props = props;
    }
}

struct Panel {
    node: String,
    slots: Option<Slots>,
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| format!("PANEL-{}", self.node))
            .size_full()
            .flex()
            .flex_row()
            .children(self.slots.iter().flat_map(|slots| {
                slots
                    .views("children")
                    .into_iter()
                    .map(|view| div().flex_1().min_w_0().min_h_0().child(view))
            }))
    }
}

struct ActionPanel {
    node: String,
    ext: Extension,
}

impl Render for ActionPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hide_ext = self.ext.clone();
        let hide_node = self.node.clone();
        let remove_ext = self.ext.clone();
        let remove_node = self.node.clone();
        div()
            .debug_selector(|| format!("ACTION-PANEL-{}", self.node))
            .size_full()
            .flex()
            .flex_row()
            .child(
                div()
                    .id(gpui::SharedString::from(format!("hide-{}", self.node)))
                    .debug_selector(|| format!("HIDE-{}", self.node))
                    .w(px(60.))
                    .h(px(30.))
                    .on_click(cx.listener(move |_, _, window, cx| {
                        hide_ext.set_hidden(window, cx, &hide_node, true);
                    })),
            )
            .child(
                div()
                    .id(gpui::SharedString::from(format!("remove-{}", self.node)))
                    .debug_selector(|| format!("REMOVE-{}", self.node))
                    .w(px(60.))
                    .h(px(30.))
                    .on_click(cx.listener(move |_, _, window, cx| {
                        remove_ext.remove(window, cx, &remove_node);
                    })),
            )
    }
}

struct ProbePage {
    ext: Extension,
    other: AnyWindowHandle,
}

impl Render for ProbePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ext = self.ext.clone();
        let other = self.other;
        div().size_full().child(
            div()
                .id("probe-button")
                .debug_selector(|| "PROBE-BUTTON".to_owned())
                .w(px(120.))
                .h(px(40.))
                .on_click(cx.listener(move |_, _, _, cx| {
                    other
                        .update(cx, |_, first_window, cx| {
                            ext.set_hidden(first_window, cx, "a", true);
                            ext.set_zoomed(first_window, cx, "b");
                            ext.remove(first_window, cx, "c");
                        })
                        .unwrap();
                })),
        )
    }
}

fn setup(cx: &mut TestAppContext) -> Extension {
    cx.update(|cx| {
        yard_ui::init(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        ext.register_with_props::<CardProps, Card>(cx, "tour.card", &[], |props, node, _, _, _| {
            Card {
                node: node.to_string(),
                props,
            }
        });
        ext.register(cx, "tour.panel", &["children"], |node, slots, _, cx| {
            cx.new(|_| Panel {
                node: node.to_string(),
                slots: Some(slots),
            })
            .into()
        });
        let handle = ext.clone();
        ext.register(cx, "tour.action", &[], move |node, _, _, cx| {
            cx.new(|_| ActionPanel {
                node: node.to_string(),
                ext: handle.clone(),
            })
            .into()
        });
        ext
    })
}

async fn open(cx: &mut TestAppContext, dims: Size<Pixels>) -> WindowHandle<Shell> {
    let window = cx
        .update(|cx| cx.open_window(Default::default(), shell::new_shell))
        .await
        .unwrap();
    cx.simulate_window_resize(window.into(), dims);
    draw(window, cx);
    window
}

fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn activate(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
}

fn window_update<R>(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| f(window, cx))
        .unwrap()
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    visual.simulate_click(bounds.center(), Modifiers::default());
}

fn ids(nodes: &[NodeInfo]) -> Vec<String> {
    nodes.iter().map(|node| node.id.to_string()).collect()
}

fn node_info<'a>(nodes: &'a [NodeInfo], id: &str) -> Option<&'a NodeInfo> {
    nodes.iter().find(|node| node.id.as_ref() == id)
}

fn children_of(nodes: &[NodeInfo], parent: &str) -> Vec<String> {
    let Some(start) = nodes.iter().position(|node| node.id.as_ref() == parent) else {
        return Vec::new();
    };
    let parent_depth = nodes[start].depth;
    let mut out = Vec::new();
    for node in &nodes[start + 1..] {
        if node.depth <= parent_depth {
            break;
        }
        if node.depth == parent_depth + 1 {
            out.push(node.id.to_string());
        }
    }
    out
}

fn write_json(path: &Path, value: serde_json::Value) {
    fs::write(path, value.to_string()).unwrap();
}

#[gpui::test]
async fn commands_change_only_the_given_inactive_window(cx: &mut TestAppContext) {
    let ext = setup(cx);
    cx.update(|cx| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "left", "yard.column", "root", "children");
        ext.place(cx, "right", "yard.column", "root", "children");
        ext.place(cx, "a", "tour.card", "left", "children");
        ext.place(cx, "b", "tour.card", "left", "children");
        ext.place(cx, "c", "tour.card", "right", "children");
    });
    let first = open(cx, size(px(900.), px(600.))).await;
    let second = open(cx, size(px(900.), px(600.))).await;

    activate(second, cx);

    // Every command targets `first` while `second` is active.
    window_update(first, cx, |window, cx| {
        ext.set_props(window, cx, "a", json!({ "label": "first-only" }));
    });
    cx.run_until_parked();
    window_update(first, cx, |window, cx| {
        let nodes = shell::inspect(window, cx);
        assert_eq!(
            node_info(&nodes, "a").unwrap().props,
            json!({ "label": "first-only" })
        );
    });
    window_update(second, cx, |window, cx| {
        let nodes = shell::inspect(window, cx);
        assert_eq!(node_info(&nodes, "a").unwrap().props, json!(null));
    });

    window_update(first, cx, |window, cx| {
        ext.move_node(window, cx, "b", "right", "children", 0);
    });
    window_update(first, cx, |window, cx| {
        let nodes = shell::inspect(window, cx);
        assert_eq!(children_of(&nodes, "left"), ["a"]);
        assert_eq!(children_of(&nodes, "right"), ["b", "c"]);
    });
    window_update(second, cx, |window, cx| {
        let nodes = shell::inspect(window, cx);
        assert_eq!(children_of(&nodes, "left"), ["a", "b"]);
        assert_eq!(children_of(&nodes, "right"), ["c"]);
    });

    window_update(first, cx, |window, cx| {
        ext.move_to(window, cx, "c", "left", "children", Position::First);
    });
    window_update(first, cx, |window, cx| {
        let nodes = shell::inspect(window, cx);
        assert_eq!(children_of(&nodes, "left"), ["c", "a"]);
        assert_eq!(children_of(&nodes, "right"), ["b"]);
    });
    window_update(second, cx, |window, cx| {
        let nodes = shell::inspect(window, cx);
        assert_eq!(children_of(&nodes, "left"), ["a", "b"]);
        assert_eq!(children_of(&nodes, "right"), ["c"]);
    });

    window_update(first, cx, |window, cx| {
        ext.set_hidden(window, cx, "a", true);
        assert!(shell::is_hidden(window, cx, "a"));
    });
    window_update(second, cx, |window, cx| {
        assert!(!shell::is_hidden(window, cx, "a"));
    });

    window_update(first, cx, |window, cx| {
        ext.set_hidden(window, cx, "a", false);
        assert!(!shell::is_hidden(window, cx, "a"));
    });
    window_update(second, cx, |window, cx| {
        assert!(!shell::is_hidden(window, cx, "a"));
    });

    window_update(first, cx, |window, cx| {
        ext.set_zoomed(window, cx, "b");
        assert_eq!(shell::zoomed(window, cx).as_deref(), Some("b"));
    });
    window_update(second, cx, |window, cx| {
        assert_eq!(shell::zoomed(window, cx), None);
    });

    // Zoom `second` while `first` is active, then zoom out `first` while `second` is active.
    activate(first, cx);
    window_update(second, cx, |window, cx| {
        ext.set_zoomed(window, cx, "c");
        assert_eq!(shell::zoomed(window, cx).as_deref(), Some("c"));
    });
    window_update(first, cx, |window, cx| {
        assert_eq!(shell::zoomed(window, cx).as_deref(), Some("b"));
    });

    activate(second, cx);
    window_update(first, cx, |window, cx| {
        ext.zoom_out(window, cx);
        assert_eq!(shell::zoomed(window, cx), None);
    });
    window_update(second, cx, |window, cx| {
        assert_eq!(shell::zoomed(window, cx).as_deref(), Some("c"));
    });

    window_update(first, cx, |window, cx| {
        ext.remove(window, cx, "a");
        let first_ids = ids(&shell::inspect(window, cx));
        assert!(!first_ids.contains(&"a".to_owned()), "{first_ids:?}");
    });
    window_update(second, cx, |window, cx| {
        let second_ids = ids(&shell::inspect(window, cx));
        assert!(second_ids.contains(&"a".to_owned()), "{second_ids:?}");
        assert_eq!(shell::zoomed(window, cx).as_deref(), Some("c"));
    });
}

#[gpui::test]
async fn set_props_notifies_only_the_given_windows_view(cx: &mut TestAppContext) {
    let ext = setup(cx);
    let delivered = Rc::new(RefCell::new(
        BTreeMap::<(u64, String), Vec<Option<String>>>::new(),
    ));
    let log_for_factory = delivered.clone();
    cx.update(|cx| {
        ext.register_with_props::<CardProps, ReportingCard>(
            cx,
            "tour.report",
            &[],
            move |props, node, _, window, _| ReportingCard {
                window_id: window.window_handle().window_id().as_u64(),
                node: node.to_string(),
                props,
                delivered: log_for_factory.clone(),
            },
        );
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.report", "root", "children");
    });
    let first = open(cx, size(px(900.), px(600.))).await;
    let second = open(cx, size(px(900.), px(600.))).await;
    let first_id = first.window_id().as_u64();
    let second_id = second.window_id().as_u64();

    activate(second, cx);
    window_update(first, cx, |window, cx| {
        ext.set_props(window, cx, "a", json!({ "label": "updated" }));
    });
    cx.run_until_parked();

    let recorded = delivered.borrow();
    assert_eq!(
        recorded.get(&(first_id, "a".to_owned())),
        Some(&vec![Some("updated".to_owned())])
    );
    assert_eq!(recorded.get(&(second_id, "a".to_owned())), None);
}

// The labels each card was given, by window ID and node.
type Delivered = Rc<RefCell<BTreeMap<(u64, String), Vec<Option<String>>>>>;

struct ReportingCard {
    window_id: u64,
    node: String,
    props: CardProps,
    delivered: Delivered,
}

impl Render for ReportingCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| format!("REPORT-{}", self.node))
            .size_full()
    }
}

impl shell::PropsView<CardProps> for ReportingCard {
    fn set_props(&mut self, props: CardProps, _: &mut Context<Self>) {
        self.delivered
            .borrow_mut()
            .entry((self.window_id, self.node.clone()))
            .or_default()
            .push(props.label.clone());
        self.props = props;
    }
}

#[gpui::test]
async fn commands_inside_another_windows_click_change_only_the_given_window(
    cx: &mut TestAppContext,
) {
    let ext = setup(cx);
    cx.update(|cx| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.panel", "root", "children");
        ext.place(cx, "b", "tour.panel", "root", "children");
        ext.place(cx, "c", "tour.panel", "root", "children");
    });
    let first = open(cx, size(px(900.), px(600.))).await;
    let first_handle: AnyWindowHandle = first.into();
    let probe_ext = ext.clone();
    cx.update(|cx| {
        ext.register_page(cx, Page::new("probe").title("Probe"), move |_, cx| {
            cx.new(|_| ProbePage {
                ext: probe_ext.clone(),
                other: first_handle,
            })
            .into()
        });
    });
    let second = open(cx, size(px(900.), px(600.))).await;

    window_update(second, cx, |window, cx| {
        ext.set_zoomed(window, cx, "a");
        ext.open_page(window, cx, "probe");
    });
    activate(second, cx);
    draw(second, cx);

    let mut second_visual = VisualTestContext::from_window(second.into(), cx);
    click(&mut second_visual, "PROBE-BUTTON");
    cx.run_until_parked();

    window_update(first, cx, |window, cx| {
        assert!(shell::is_hidden(window, cx, "a"));
        assert_eq!(shell::zoomed(window, cx).as_deref(), Some("b"));
        assert!(!ids(&shell::inspect(window, cx)).contains(&"c".to_owned()));
    });
    window_update(second, cx, |window, cx| {
        assert!(!shell::is_hidden(window, cx, "a"));
        assert_eq!(shell::zoomed(window, cx).as_deref(), Some("a"));
        assert!(ids(&shell::inspect(window, cx)).contains(&"c".to_owned()));
    });
}

#[gpui::test]
async fn hiding_or_removing_focused_node_moves_focus_in_given_inactive_window(
    cx: &mut TestAppContext,
) {
    let ext = setup(cx);
    cx.update(|cx| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.panel", "root", "children");
        ext.place(cx, "b", "tour.panel", "root", "children");
        ext.place(cx, "c", "tour.panel", "root", "children");
    });
    let first = open(cx, size(px(900.), px(600.))).await;
    let second = open(cx, size(px(900.), px(600.))).await;

    activate(first, cx);
    window_update(first, cx, |window, cx| {
        shell::node_focus_handle(window, cx, "a")
            .unwrap()
            .focus(window, cx);
    });
    draw(first, cx);
    activate(second, cx);
    window_update(second, cx, |window, cx| {
        shell::node_focus_handle(window, cx, "c")
            .unwrap()
            .focus(window, cx);
    });
    draw(second, cx);

    window_update(first, cx, |window, cx| {
        assert_eq!(
            shell::focused_node(window, cx).as_ref().map(NodeId::as_str),
            Some("a")
        );
    });
    window_update(second, cx, |window, cx| {
        assert_eq!(
            shell::focused_node(window, cx).as_ref().map(NodeId::as_str),
            Some("c")
        );
    });

    // `second` stays active while `first`'s focused node is hidden, then removed.
    window_update(first, cx, |window, cx| {
        ext.set_hidden(window, cx, "a", true);
    });
    cx.run_until_parked();
    draw(first, cx);
    draw(second, cx);
    window_update(first, cx, |window, cx| {
        assert_eq!(
            shell::focused_node(window, cx).as_ref().map(NodeId::as_str),
            Some("b")
        );
    });
    window_update(second, cx, |window, cx| {
        assert_eq!(
            shell::focused_node(window, cx).as_ref().map(NodeId::as_str),
            Some("c")
        );
    });

    window_update(first, cx, |window, cx| {
        ext.remove(window, cx, "b");
    });
    cx.run_until_parked();
    draw(first, cx);
    draw(second, cx);
    window_update(first, cx, |window, cx| {
        assert_eq!(
            shell::focused_node(window, cx).as_ref().map(NodeId::as_str),
            Some("c")
        );
    });
    window_update(second, cx, |window, cx| {
        assert_eq!(
            shell::focused_node(window, cx).as_ref().map(NodeId::as_str),
            Some("c")
        );
    });
}

#[gpui::test]
async fn hiding_or_removing_focused_node_from_its_own_listener_moves_focus(
    cx: &mut TestAppContext,
) {
    let ext = setup(cx);
    cx.update(|cx| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.action", "root", "children");
        ext.place(cx, "bb", "tour.action", "root", "children");
        ext.place(cx, "ccc", "tour.action", "root", "children");
    });
    let first = open(cx, size(px(900.), px(600.))).await;
    let second = open(cx, size(px(900.), px(600.))).await;

    activate(second, cx);
    window_update(second, cx, |window, cx| {
        shell::node_focus_handle(window, cx, "a")
            .unwrap()
            .focus(window, cx);
    });
    draw(second, cx);

    activate(first, cx);
    window_update(first, cx, |window, cx| {
        shell::node_focus_handle(window, cx, "a")
            .unwrap()
            .focus(window, cx);
    });
    draw(first, cx);
    let mut visual = VisualTestContext::from_window(first.into(), cx);
    click(&mut visual, "HIDE-a");
    cx.run_until_parked();
    draw(first, cx);
    window_update(first, cx, |window, cx| {
        assert_eq!(
            shell::focused_node(window, cx).as_ref().map(NodeId::as_str),
            Some("bb")
        );
    });
    window_update(second, cx, |window, cx| {
        assert_eq!(
            shell::focused_node(window, cx).as_ref().map(NodeId::as_str),
            Some("a")
        );
    });

    click(&mut visual, "REMOVE-bb");
    cx.run_until_parked();
    draw(first, cx);
    window_update(first, cx, |window, cx| {
        assert_eq!(
            shell::focused_node(window, cx).as_ref().map(NodeId::as_str),
            Some("ccc")
        );
    });
    window_update(second, cx, |window, cx| {
        assert_eq!(
            shell::focused_node(window, cx).as_ref().map(NodeId::as_str),
            Some("a")
        );
    });
}

#[gpui::test]
async fn hide_at_start_and_zoom_at_start_apply_to_every_new_window(cx: &mut TestAppContext) {
    let ext = setup(cx);
    cx.update(|cx| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.panel", "root", "children");
        ext.place(cx, "b", "tour.panel", "root", "children");
        ext.place(cx, "c", "tour.panel", "root", "children");
        ext.hide_at_start(cx, "a");
        ext.zoom_at_start(cx, "b");
    });

    let default = cx.read(shell::default_layout);
    assert!(node_info(&default, "a").unwrap().hidden);
    assert!(!node_info(&default, "b").unwrap().hidden);
    assert!(!node_info(&default, "c").unwrap().hidden);

    let first = open(cx, size(px(900.), px(600.))).await;
    let second = open(cx, size(px(900.), px(600.))).await;

    for window in [first, second] {
        window_update(window, cx, |window, cx| {
            assert!(shell::is_hidden(window, cx, "a"));
            assert!(!shell::is_hidden(window, cx, "b"));
            assert_eq!(shell::zoomed(window, cx).as_deref(), Some("b"));
            assert_eq!(shell::user_layer_len(window, cx), 0);
        });
    }

    activate(second, cx);
    window_update(first, cx, |window, cx| {
        ext.set_hidden(window, cx, "a", false);
        ext.zoom_out(window, cx);
    });

    window_update(first, cx, |window, cx| {
        assert!(!shell::is_hidden(window, cx, "a"));
        assert_eq!(shell::zoomed(window, cx), None);
        assert_eq!(shell::user_layer_len(window, cx), 1);
    });
    window_update(second, cx, |window, cx| {
        assert!(shell::is_hidden(window, cx, "a"));
        assert_eq!(shell::zoomed(window, cx).as_deref(), Some("b"));
        assert_eq!(shell::user_layer_len(window, cx), 0);
    });
    assert!(
        node_info(&cx.read(shell::default_layout), "a")
            .unwrap()
            .hidden
    );
}

#[gpui::test]
async fn saved_layout_and_view_state_win_over_declared_start(cx: &mut TestAppContext) {
    // Run 1: saved layout shows `a` and saved view state zooms `c`.
    let temp = tempfile::tempdir().unwrap();
    let layout_file = temp.path().join("layout.json");
    let state_file = temp.path().join("state.json");
    write_json(
        &layout_file,
        json!({
            "version": 1,
            "operations": [{ "op": "show", "node": "a" }],
        }),
    );
    write_json(
        &state_file,
        json!({
            "version": 1,
            "windows": [{
                "window": { "component": "yard.window", "state": { "zoomed": "c" } },
            }],
        }),
    );
    let ext = setup(cx);
    cx.update(|cx| {
        shell::set_layout_file(cx, layout_file);
        shell::set_state_file(cx, state_file);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.panel", "root", "children");
        ext.place(cx, "b", "tour.panel", "root", "children");
        ext.place(cx, "c", "tour.panel", "root", "children");
        ext.hide_at_start(cx, "a");
        ext.zoom_at_start(cx, "b");
    });
    let window = open(cx, size(px(900.), px(600.))).await;
    window_update(window, cx, |window, cx| {
        assert!(!shell::is_hidden(window, cx, "a"));
        assert_eq!(shell::zoomed(window, cx).as_deref(), Some("c"));
        assert_eq!(shell::user_layer_len(window, cx), 1);
    });

    // Run 2: saved `zoomed: null` overrides `zoom_at_start`.
    let temp_null = tempfile::tempdir().unwrap();
    let state_null = temp_null.path().join("state.json");
    write_json(
        &state_null,
        json!({
            "version": 1,
            "windows": [{
                "window": { "component": "yard.window", "state": { "zoomed": null } },
            }],
        }),
    );
    let mut app = cx.new_app();
    let ext = setup(&mut app);
    app.update(|cx| {
        shell::set_state_file(cx, state_null);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.panel", "root", "children");
        ext.place(cx, "b", "tour.panel", "root", "children");
        ext.place(cx, "c", "tour.panel", "root", "children");
        ext.hide_at_start(cx, "a");
        ext.zoom_at_start(cx, "b");
    });
    let window = {
        let task = app.update(|cx| cx.open_window(Default::default(), shell::new_shell));
        let slot = Rc::new(RefCell::new(None));
        let out = slot.clone();
        app.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        app.run_until_parked();
        slot.borrow_mut().take().unwrap().unwrap()
    };
    window_update(window, &mut app, |window, cx| {
        assert!(shell::is_hidden(window, cx, "a"));
        assert_eq!(shell::zoomed(window, cx), None);
        assert_eq!(shell::user_layer_len(window, cx), 0);
    });
}

#[gpui::test]
async fn hide_at_start_and_zoom_at_start_refusals(cx: &mut TestAppContext) {
    let ext = setup(cx);
    cx.update(|cx| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.panel", "root", "children");
        ext.place(cx, "b", "tour.panel", "root", "children");
        ext.place(cx, "c", "tour.panel", "root", "children");

        // Refused before any window opens because of layout/zoom rules.
        ext.hide_at_start(cx, "root");
        ext.hide_at_start(cx, "missing");
        ext.zoom_at_start(cx, "root");
        ext.zoom_at_start(cx, "missing");

        ext.hide_at_start(cx, "a");
        // Hidden node cannot be zoomed.
        ext.zoom_at_start(cx, "a");
        ext.zoom_at_start(cx, "b");
    });

    let before = cx.read(shell::default_layout);
    assert!(!node_info(&before, "root").unwrap().hidden);
    assert!(node_info(&before, "a").unwrap().hidden);
    assert!(!node_info(&before, "b").unwrap().hidden);
    assert!(!node_info(&before, "c").unwrap().hidden);

    let first = open(cx, size(px(900.), px(600.))).await;
    window_update(first, cx, |window, cx| {
        assert!(!shell::is_hidden(window, cx, "root"));
        assert!(shell::is_hidden(window, cx, "a"));
        assert_eq!(shell::zoomed(window, cx).as_deref(), Some("b"));
    });

    // Once a window was opened, both calls are refused and change nothing.
    cx.update(|cx| {
        ext.hide_at_start(cx, "c");
        ext.zoom_at_start(cx, "c");
    });
    assert_eq!(cx.read(shell::default_layout), before);

    let second = open(cx, size(px(900.), px(600.))).await;
    window_update(second, cx, |window, cx| {
        assert!(!shell::is_hidden(window, cx, "c"));
        assert_eq!(shell::zoomed(window, cx).as_deref(), Some("b"));
    });

    // Closing every window does not re-enable `hide_at_start` or `zoom_at_start`.
    for window in [first, second] {
        window
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
    }
    cx.run_until_parked();
    cx.update(|cx| {
        ext.hide_at_start(cx, "c");
        ext.zoom_at_start(cx, "c");
    });
    assert_eq!(cx.read(shell::default_layout), before);

    let third = open(cx, size(px(900.), px(600.))).await;
    window_update(third, cx, |window, cx| {
        assert!(!shell::is_hidden(window, cx, "c"));
        assert_eq!(shell::zoomed(window, cx).as_deref(), Some("b"));
    });
}
