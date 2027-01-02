#[allow(dead_code)]
#[path = "../../yard_ui/tests/support/a11y.rs"]
mod a11y;
use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext};
use std::{
    cell::Cell,
    collections::BTreeMap,
    fs,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_shell::{Bar, Click, Extension, FocusDown, FocusUp, Item, Side};

gpui::actions!(tour, [BarPress]);

const WIDTH: f32 = 800.;
const HEIGHT: f32 = 600.;
// The title bar's height on each platform, as Zed's `platform_title_bar_height`
// gives it: 32 px on Windows, and at least 34 px elsewhere.
const BAR_HEIGHT: f32 = if cfg!(windows) { 32. } else { 34. };

fn window_frame() -> gpui::Bounds<gpui::Pixels> {
    gpui::Bounds::new(
        gpui::point(gpui::px(0.), gpui::px(0.)),
        gpui::size(gpui::px(WIDTH), gpui::px(HEIGHT)),
    )
}

fn bar_frame() -> gpui::Bounds<gpui::Pixels> {
    gpui::Bounds::new(
        gpui::point(gpui::px(0.), gpui::px(0.)),
        gpui::size(gpui::px(WIDTH), gpui::px(BAR_HEIGHT)),
    )
}

fn body_frame() -> gpui::Bounds<gpui::Pixels> {
    gpui::Bounds::new(
        gpui::point(gpui::px(0.), gpui::px(BAR_HEIGHT)),
        gpui::size(gpui::px(WIDTH), gpui::px(HEIGHT - BAR_HEIGHT)),
    )
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-title-bar-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Card {
    node: String,
    width: Option<gpui::Pixels>,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let card = gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full();
        match self.width {
            Some(width) => card.w(width),
            None => card,
        }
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

/// Opens an 800×600 dev-shell window over the layout that `place` builds.
fn open_app(
    cx: &mut TestAppContext,
    place: impl FnOnce(&mut gpui::App, &Extension),
) -> (Extension, gpui::WindowHandle<yard_shell::Shell>) {
    cx.update(yard_ui::init);
    let ext = cx.update(|cx| {
        let ext = Extension::new(cx, "tour").unwrap();
        ext.register(cx, "tour.card", &[], |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
                width: None,
            })
            .into()
        });
        place(cx, &ext);
        ext
    });
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    cx.simulate_window_resize(window.into(), gpui::size(gpui::px(WIDTH), gpui::px(HEIGHT)));
    draw(window, cx);
    (ext, window)
}

/// A node's bounds in the last draw, if it was drawn.
fn node_bounds(
    visual: &mut gpui::VisualTestContext,
    node: &str,
) -> Option<gpui::Bounds<gpui::Pixels>> {
    visual.update(|window, cx| yard_shell::node_bounds(window, cx, node))
}

/// The bounds of every `nodes` item in the last draw.
fn drawn_bounds(
    visual: &mut gpui::VisualTestContext,
    nodes: &[&'static str],
) -> BTreeMap<&'static str, Option<gpui::Bounds<gpui::Pixels>>> {
    nodes
        .iter()
        .map(|node| (*node, node_bounds(visual, node)))
        .collect()
}

/// Every node keeps the bounds it had, and nothing is zoomed, after `op`.
fn assert_unchanged(
    visual: &mut gpui::VisualTestContext,
    before: &BTreeMap<&'static str, Option<gpui::Bounds<gpui::Pixels>>>,
    op: &str,
) {
    for (node, expected) in before {
        assert_eq!(node_bounds(visual, node), *expected, "{op} changed {node}");
    }
    assert_eq!(
        visual.update(|window, cx| yard_shell::zoomed(window, cx)),
        None,
        "{op} zoomed a node"
    );
}

/// The node the dev shell says has the focus, if any.
fn focused(visual: &mut gpui::VisualTestContext) -> Option<String> {
    visual.update(|window, cx| yard_shell::focused_node(window, cx).map(|node| node.to_string()))
}

/// Clicks the center of the element with `selector`.
fn click(visual: &mut gpui::VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
}

fn assert_inside(outer: gpui::Bounds<gpui::Pixels>, inner: gpui::Bounds<gpui::Pixels>) {
    assert!(
        inner.left() >= outer.left()
            && inner.top() >= outer.top()
            && inner.right() <= outer.right()
            && inner.bottom() <= outer.bottom(),
        "{inner:?} is not inside {outer:?}"
    );
}

/// The drawn bounds of the window title label when no page is open.
fn drawn_title(visual: &mut gpui::VisualTestContext) -> Option<gpui::Bounds<gpui::Pixels>> {
    visual.debug_bounds("window-title")
}

#[test]
fn titlebar_options_open_a_transparent_bar_with_moved_traffic_lights() {
    let options = yard_ui::titlebar_options("yard");
    assert_eq!(options.title.as_deref(), Some("yard"));
    assert!(options.appears_transparent);
    assert_eq!(
        options.traffic_light_position,
        Some(gpui::point(gpui::px(9.), gpui::px(9.)))
    );
}

#[gpui::test]
fn the_bar_sits_on_top_and_the_body_and_root_fill_below(cx: &mut TestAppContext) {
    let (_, window) = open_app(cx, |cx, ext| {
        ext.place_root(cx, "root", "tour.card");
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    assert_eq!(node_bounds(&mut visual, "window"), Some(window_frame()));
    assert_eq!(node_bounds(&mut visual, "title_bar"), Some(bar_frame()));
    assert_eq!(node_bounds(&mut visual, "body"), Some(body_frame()));
    assert_eq!(
        node_bounds(&mut visual, "root"),
        Some(body_frame()),
        "the extension's root fills the body"
    );
}

#[gpui::test]
fn the_window_title_stays_drawn_and_center_items_follow_it_with_no_page(cx: &mut TestAppContext) {
    let (ext, window) = open_app(cx, |cx, ext| {
        yard_shell::set_window_title(cx, "Tour");
        ext.place_root(cx, "root", "tour.card");
        ext.register_item(
            cx,
            Item::new("left_item")
                .at(Bar::Title(Side::Left))
                .text("Item"),
        );
        ext.register_item(
            cx,
            Item::new("center_item")
                .at(Bar::Title(Side::Center))
                .text("Item"),
        );
        ext.set_item_hidden(cx, "left_item", true);
        ext.set_item_hidden(cx, "center_item", true);
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    assert!(
        visual.debug_bounds("page-tabs").is_none(),
        "no tab list with no page open"
    );
    let bar = node_bounds(&mut visual, "title_bar").expect("the bar is drawn");
    let title = drawn_title(&mut visual).expect("the text Tour is drawn in the bar");
    visual.simulate_accessibility_activation();
    draw(window, cx);
    let frames = a11y::draw_active_tree(&mut visual);
    let nodes = &frames.nodes;
    assert!(
        nodes
            .iter()
            .any(|(_, node)| node.role() == gpui::Role::Label && node.label() == Some("Tour")),
        "the title is plain text when no page is open"
    );
    assert!(
        !nodes.iter().any(|(_, node)| node.role() == gpui::Role::Tab),
        "no root tab exists when no page is open"
    );
    assert_inside(bar, title);
    let middle = visual
        .debug_bounds("yard-title-middle")
        .expect("the bar's middle is drawn");
    assert_inside(middle, title);

    cx.update(|cx| ext.set_item_hidden(cx, "left_item", false));
    draw(window, cx);
    assert!(visual.debug_bounds("yard-item-left_item").is_some());
    assert!(
        drawn_title(&mut visual).is_some(),
        "the title stays visible alongside a left item"
    );
    cx.update(|cx| ext.set_item_hidden(cx, "center_item", false));
    draw(window, cx);
    let title = drawn_title(&mut visual).expect("title stays visible with a center item");
    let center = visual
        .debug_bounds("yard-item-center_item")
        .expect("center item is drawn");
    let middle = visual
        .debug_bounds("yard-title-middle")
        .expect("middle group is drawn");
    assert_inside(middle, title);
    assert_inside(middle, center);
    assert!(
        title.right() <= center.left(),
        "center item sits in the middle after the title: {title:?} vs {center:?}"
    );
    cx.update(|cx| ext.set_item_hidden(cx, "center_item", true));
    draw(window, cx);
    assert!(
        drawn_title(&mut visual).is_some(),
        "hiding the center item keeps the title drawn"
    );
    cx.update(|cx| ext.set_item_hidden(cx, "center_item", false));
    draw(window, cx);
    let title = drawn_title(&mut visual).expect("title stays drawn when center item returns");
    let center = visual
        .debug_bounds("yard-item-center_item")
        .expect("center item returns");
    assert!(title.right() <= center.left());
}

#[gpui::test]
fn bar_items_are_drawn_inside_the_bar_in_slot_order(cx: &mut TestAppContext) {
    let (ext, window) = open_app(cx, |cx, ext| {
        ext.place_root(cx, "root", "tour.card");
        ext.register_item(
            cx,
            Item::new("bar_left")
                .at(Bar::Title(Side::Left))
                .text("Item"),
        );
        ext.register_item(
            cx,
            Item::new("bar_center")
                .at(Bar::Title(Side::Center))
                .text("Item"),
        );
    });
    // Registration also reaches windows that already exist.
    cx.update(|cx| {
        ext.register_item(
            cx,
            Item::new("bar_right")
                .at(Bar::Title(Side::Right))
                .text("Item"),
        )
    });
    draw(window, cx);
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    let bar = node_bounds(&mut visual, "title_bar").expect("title bar is drawn");
    let left = visual
        .debug_bounds("yard-item-bar_left")
        .expect("left item is drawn");
    let center = visual
        .debug_bounds("yard-item-bar_center")
        .expect("center item is drawn");
    let right = visual
        .debug_bounds("yard-item-bar_right")
        .expect("right item is drawn");
    for item in [left, center, right] {
        assert_inside(bar, item);
        assert_eq!(item.size.width, left.size.width);
    }
    assert!(
        left.right() <= center.left(),
        "{left:?} overlaps or is right of {center:?}"
    );
    assert!(
        center.right() <= right.left(),
        "{center:?} overlaps or is right of {right:?}"
    );
    let middle_group = visual
        .debug_bounds("yard-title-middle")
        .expect("middle group");
    assert_inside(middle_group, center);
    if cfg!(target_os = "macos") {
        // The left of the bar keeps room for the traffic lights.
        assert!(
            left.left() >= gpui::px(70.),
            "{left:?} keeps room for the traffic lights"
        );
    }
}

#[gpui::test]
fn a_click_on_a_button_in_the_bar_calls_its_on_click(cx: &mut TestAppContext) {
    let clicks = Rc::new(Cell::new(0));
    let (_, window) = open_app(cx, |cx, ext| {
        let clicks = clicks.clone();
        ext.on_action(cx, move |_: &BarPress, _, _| clicks.set(clicks.get() + 1));
        ext.place_root(cx, "root", "tour.card");
        ext.register_item(
            cx,
            Item::new("ping")
                .at(Bar::Title(Side::Right))
                .text("Item")
                .on_click(Click::action(BarPress)),
        );
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "yard-item-ping");
    assert_eq!(clicks.get(), 1, "the button's on_click ran once");
    draw(window, cx);
    click(&mut visual, "yard-item-ping");
    assert_eq!(clicks.get(), 2, "each click counts once");
}

#[gpui::test]
fn a_zoomed_card_is_inset_in_the_body_and_the_bar_stays(cx: &mut TestAppContext) {
    let (_, window) = open_app(cx, |cx, ext| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.card", "root", "children");
        ext.place(cx, "b", "tour.card", "root", "children");
        ext.zoom_at_start(cx, "a");
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    assert_eq!(
        visual
            .update(|window, cx| yard_shell::zoomed(window, cx))
            .as_deref(),
        Some("a")
    );
    assert_eq!(
        node_bounds(&mut visual, "title_bar"),
        Some(bar_frame()),
        "the title bar is still drawn"
    );
    let body = body_frame();
    assert_eq!(node_bounds(&mut visual, "body"), Some(body));
    let (margin, strip) = visual.update(|window, cx| {
        (
            yard_ui::Space::S8.px(window, cx),
            yard_ui::tab_bar_height(cx),
        )
    });
    let border = gpui::px(1.);
    let expected = gpui::Bounds::new(
        gpui::point(
            body.origin.x + margin + border,
            body.origin.y + margin + border + strip,
        ),
        gpui::size(
            body.size.width - (margin + border) * 2.,
            body.size.height - (margin + border) * 2. - strip,
        ),
    );
    assert_eq!(
        node_bounds(&mut visual, "a"),
        Some(expected),
        "the zoomed card sits inside the card margin, border, and strip"
    );
    assert_eq!(node_bounds(&mut visual, "root"), None);
    assert_eq!(node_bounds(&mut visual, "b"), None);
}

#[gpui::test]
fn the_frame_and_the_root_cannot_be_changed(cx: &mut TestAppContext) {
    let (ext, window) = open_app(cx, |cx, ext| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.card", "root", "children");
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    let before = drawn_bounds(&mut visual, &["window", "title_bar", "body", "root", "a"]);
    assert!(before.values().all(Option::is_some));
    for node in ["window", "title_bar", "body"] {
        visual.update(|window, cx| ext.remove(window, cx, node));
        draw(window, cx);
        assert_unchanged(&mut visual, &before, &format!("remove {node}"));
        visual.update(|window, cx| ext.move_node(window, cx, node, "root", "children", 0));
        draw(window, cx);
        assert_unchanged(&mut visual, &before, &format!("move {node}"));
        visual.update(|window, cx| ext.set_hidden(window, cx, node, true));
        draw(window, cx);
        assert_unchanged(&mut visual, &before, &format!("hide {node}"));
        visual.update(|window, cx| ext.set_hidden(window, cx, node, false));
        draw(window, cx);
        assert_unchanged(&mut visual, &before, &format!("show {node}"));
        visual.update(|window, cx| ext.set_zoomed(window, cx, node));
        draw(window, cx);
        assert_unchanged(&mut visual, &before, &format!("zoom {node}"));
    }
    visual.update(|window, cx| ext.remove(window, cx, "root"));
    draw(window, cx);
    assert_unchanged(&mut visual, &before, "remove root");
    visual.update(|window, cx| ext.move_node(window, cx, "root", "title_bar", "left", 0));
    draw(window, cx);
    assert_unchanged(&mut visual, &before, "move root");
    visual.update(|window, cx| ext.set_hidden(window, cx, "root", true));
    draw(window, cx);
    assert_unchanged(&mut visual, &before, "hide root");
    visual.update(|window, cx| ext.set_hidden(window, cx, "root", false));
    draw(window, cx);
    assert_unchanged(&mut visual, &before, "show root");
    visual.update(|window, cx| ext.set_zoomed(window, cx, "root"));
    draw(window, cx);
    assert_unchanged(&mut visual, &before, "zoom root");
}

#[gpui::test]
fn the_frames_slots_and_components_are_closed(cx: &mut TestAppContext) {
    let (ext, window) = open_app(cx, |cx, ext| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.card", "root", "children");
        ext.place(cx, "p_in_bar", "tour.card", "window", "title_bar");
        ext.place(cx, "p_in_body", "tour.card", "window", "body");
        ext.place(cx, "p_in_children", "tour.card", "body", "children");
        ext.place(cx, "p_window", "yard.window", "root", "children");
        ext.place(cx, "p_bar", "yard.title_bar", "root", "children");
        ext.place(cx, "p_body", "yard.body", "root", "children");
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    for refused in [
        "p_in_bar",
        "p_in_body",
        "p_in_children",
        "p_window",
        "p_bar",
        "p_body",
    ] {
        assert_eq!(
            node_bounds(&mut visual, refused),
            None,
            "startup placement {refused} was refused"
        );
    }
    let before = drawn_bounds(&mut visual, &["window", "title_bar", "body", "root", "a"]);
    assert!(before.values().all(Option::is_some));
    for (node, component, parent, slot) in [
        ("a_in_bar", "tour.card", "window", "title_bar"),
        ("a_in_body", "tour.card", "window", "body"),
        ("a_in_children", "tour.card", "body", "children"),
        ("a_window", "yard.window", "root", "children"),
        ("a_bar", "yard.title_bar", "root", "children"),
        ("a_body", "yard.body", "root", "children"),
    ] {
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| {
                ext.add(window, cx, node, component, parent, slot);
            })
            .unwrap();
        draw(window, cx);
        assert_eq!(
            node_bounds(&mut visual, node),
            None,
            "add {node} was refused"
        );
        assert_unchanged(&mut visual, &before, &format!("add {node}"));
    }
    for (parent, slot) in [
        ("window", "title_bar"),
        ("window", "body"),
        ("body", "children"),
    ] {
        visual.update(|window, cx| ext.move_node(window, cx, "a", parent, slot, 0));
        draw(window, cx);
        assert_unchanged(
            &mut visual,
            &before,
            &format!("move a into {parent}.{slot}"),
        );
    }
}

#[gpui::test]
fn the_root_stays_the_root(cx: &mut TestAppContext) {
    let (ext, window) = open_app(cx, |cx, ext| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "inner", "yard.row", "root", "children");
        ext.place(cx, "a", "tour.card", "inner", "children");
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    let before = drawn_bounds(
        &mut visual,
        &["window", "title_bar", "body", "root", "inner", "a"],
    );
    assert!(before.values().all(Option::is_some));
    assert_eq!(
        before["root"],
        Some(body_frame()),
        "the root fills the body"
    );
    visual.update(|window, cx| ext.move_node(window, cx, "a", "body", "children", 0));
    draw(window, cx);
    assert_unchanged(&mut visual, &before, "move a into body.children");
    visual.update(|window, cx| ext.remove(window, cx, "root"));
    draw(window, cx);
    assert_unchanged(&mut visual, &before, "remove root");
    assert_eq!(node_bounds(&mut visual, "root"), Some(body_frame()));
    visual.update(|window, cx| ext.set_hidden(window, cx, "root", true));
    draw(window, cx);
    assert_unchanged(&mut visual, &before, "hide root");
    assert_eq!(node_bounds(&mut visual, "root"), Some(body_frame()));
    visual.update(|window, cx| ext.move_node(window, cx, "root", "title_bar", "left", 0));
    draw(window, cx);
    assert_unchanged(&mut visual, &before, "move root");
    assert_eq!(node_bounds(&mut visual, "root"), Some(body_frame()));
}

#[gpui::test]
fn the_frame_ids_are_taken_and_a_second_root_is_refused(cx: &mut TestAppContext) {
    let (_, window) = open_app(cx, |cx, ext| {
        ext.place_root(cx, "root", "tour.card");
        ext.place(cx, "window", "tour.card", "root", "children");
        ext.place(cx, "title_bar", "tour.card", "root", "children");
        ext.place(cx, "body", "tour.card", "root", "children");
        ext.place_root(cx, "second", "tour.card");
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    for selector in ["CARD-window", "CARD-title_bar", "CARD-body", "CARD-second"] {
        assert!(
            visual.debug_bounds(selector).is_none(),
            "{selector} was refused"
        );
    }
    assert_eq!(node_bounds(&mut visual, "window"), Some(window_frame()));
    assert_eq!(node_bounds(&mut visual, "title_bar"), Some(bar_frame()));
    assert_eq!(node_bounds(&mut visual, "body"), Some(body_frame()));
    assert_eq!(node_bounds(&mut visual, "second"), None);
}

#[gpui::test]
fn a_saved_layout_cannot_change_the_frame(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let layout_path = temp.0.join("layout.json");
    fs::write(
        &layout_path,
        r#"{
  "version": 1,
  "operations": [
    {"op": "move", "node": "a", "parent": "body", "slot": "children", "index": 0},
    {"op": "move", "node": "a", "parent": "window", "slot": "title_bar", "index": 0},
    {"op": "add", "node": "planted", "component": "tour.card", "extension": "tour", "parent": "body", "slot": "children"},
    {"op": "hide", "node": "title_bar"},
    {"op": "hide", "node": "window"},
    {"op": "remove", "node": "body"}
  ]
}"#,
    )
    .unwrap();
    let (_, window) = open_app(cx, |cx, ext| {
        yard_shell::set_layout_file(cx, layout_path);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.card", "root", "children");
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    assert_eq!(node_bounds(&mut visual, "window"), Some(window_frame()));
    assert_eq!(node_bounds(&mut visual, "title_bar"), Some(bar_frame()));
    assert_eq!(node_bounds(&mut visual, "body"), Some(body_frame()));
    assert_eq!(node_bounds(&mut visual, "root"), Some(body_frame()));
    let a = node_bounds(&mut visual, "a").expect("a stays in the root");
    assert_inside(body_frame(), a);
    assert_eq!(
        node_bounds(&mut visual, "planted"),
        None,
        "an add into the frame is skipped"
    );
    assert_eq!(
        visual.update(|window, cx| yard_shell::user_layer_len(window, cx)),
        0,
        "every frame change was skipped"
    );
}

#[gpui::test]
fn a_saved_layout_of_extension_changes_restores(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let layout_path = temp.0.join("layout.json");
    fs::write(
        &layout_path,
        r#"{
  "version": 1,
  "operations": [
    {"op": "hide", "node": "a"},
    {"op": "move", "node": "c", "parent": "root", "slot": "children", "index": 0}
  ]
}"#,
    )
    .unwrap();
    let (_, window) = open_app(cx, |cx, ext| {
        yard_shell::set_layout_file(cx, layout_path);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.card", "root", "children");
        ext.place(cx, "b", "tour.card", "root", "children");
        ext.place(cx, "c", "tour.card", "root", "children");
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    assert_eq!(
        visual.update(|window, cx| yard_shell::user_layer_len(window, cx)),
        2,
        "the extension's changes are restored"
    );
    assert!(
        visual.update(|window, cx| yard_shell::is_hidden(window, cx, "a")),
        "the saved hide is applied"
    );
    assert_eq!(node_bounds(&mut visual, "a"), None, "a stays hidden");
    let b = node_bounds(&mut visual, "b").expect("b is drawn");
    let c = node_bounds(&mut visual, "c").expect("c is drawn");
    assert!(
        c.right() <= b.left(),
        "c was moved ahead of b: {c:?} vs {b:?}"
    );
    assert_inside(body_frame(), b);
    assert_inside(body_frame(), c);
}

#[gpui::test]
fn the_frame_nodes_have_no_focus_handle(cx: &mut TestAppContext) {
    let (_, window) = open_app(cx, |cx, ext| {
        ext.place_root(cx, "root", "tour.card");
        ext.register_item(
            cx,
            Item::new("item").at(Bar::Title(Side::Left)).text("Item"),
        );
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    for node in ["window", "title_bar", "body"] {
        assert!(
            visual.update(|window, cx| yard_shell::focus_handle(window, cx, node).is_none()),
            "{node} has a focus handle"
        );
    }
    assert!(visual.update(|window, cx| yard_shell::focus_handle(window, cx, "root").is_some()));
    assert!(visual.debug_bounds("yard-item-item").is_some());
}

#[gpui::test]
fn focus_by_direction_reaches_a_bar_item_and_never_the_frame(cx: &mut TestAppContext) {
    let (_, window) = open_app(cx, |cx, ext| {
        ext.place_root(cx, "root", "tour.card");
        ext.register_item(
            cx,
            Item::new("item")
                .at(Bar::Title(Side::Center))
                .text("Item")
                .on_click(Click::action(BarPress)),
        );
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "yard-item-item");
    draw(window, cx);
    let item_focus = visual
        .update(|window, cx| window.focused(cx))
        .expect("item has focus");
    click(&mut visual, "CARD-root");
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("root"));
    visual.dispatch_action(FocusUp);
    draw(window, cx);
    assert!(visual.update(|window, _| item_focus.is_focused(window)));
    visual.dispatch_action(FocusDown);
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("root"));
}

#[gpui::test]
fn focus_by_direction_never_focuses_the_empty_frame(cx: &mut TestAppContext) {
    let (_, window) = open_app(cx, |cx, ext| {
        ext.place_root(cx, "root", "tour.card");
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-root");
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("root"));
    visual.dispatch_action(FocusUp);
    draw(window, cx);
    assert_eq!(
        focused(&mut visual).as_deref(),
        Some("root"),
        "the frame is never focused"
    );
}

/// Dispatches a left press and release at `position`, as GPUI on Windows does
/// for a press on the bar's caption, and returns whether each propagated:
/// Windows moves the window from the caption only when the press does.
fn press_and_release(
    cx: &mut TestAppContext,
    window: gpui::WindowHandle<yard_shell::Shell>,
    position: gpui::Point<gpui::Pixels>,
) -> (bool, bool) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            let down = window.dispatch_event(
                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                    button: gpui::MouseButton::Left,
                    position,
                    modifiers: gpui::Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            let up = window.dispatch_event(
                gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                    button: gpui::MouseButton::Left,
                    position,
                    modifiers: gpui::Modifiers::default(),
                    click_count: 1,
                }),
                cx,
            );
            (down.propagate, up.propagate)
        })
        .unwrap()
}

#[gpui::test]
fn a_press_on_an_empty_point_of_the_bar_propagates(cx: &mut TestAppContext) {
    let (_, window) = open_app(cx, |cx, ext| {
        ext.place_root(cx, "root", "tour.card");
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    let empty = gpui::point(gpui::px(300.), gpui::px(16.));
    if let Some(title) = drawn_title(&mut visual) {
        assert!(!title.contains(&empty), "{title:?} covers {empty:?}");
    }
    assert_eq!(press_and_release(cx, window, empty), (true, true));
}

#[gpui::test]
fn a_press_between_bar_items_propagates(cx: &mut TestAppContext) {
    let (_, window) = open_app(cx, |cx, ext| {
        ext.place_root(cx, "root", "tour.card");
        ext.register_item(
            cx,
            Item::new("bar_left")
                .at(Bar::Title(Side::Left))
                .text("Item"),
        );
        ext.register_item(
            cx,
            Item::new("bar_center")
                .at(Bar::Title(Side::Center))
                .text("Item"),
        );
        ext.register_item(
            cx,
            Item::new("bar_right")
                .at(Bar::Title(Side::Right))
                .text("Item"),
        );
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    let left = visual
        .debug_bounds("yard-item-bar_left")
        .expect("left item is drawn");
    let center = visual
        .debug_bounds("yard-item-bar_center")
        .expect("center item is drawn");
    let right = visual
        .debug_bounds("yard-item-bar_right")
        .expect("right item is drawn");
    let y = gpui::px(16.);
    for x in [
        (left.right() + center.left()) / 2.,
        (center.right() + right.left()) / 2.,
    ] {
        assert_eq!(
            press_and_release(cx, window, gpui::point(x, y)),
            (true, true),
            "at x={x:?}"
        );
    }
}

fn rect_tuple(bounds: gpui::Bounds<gpui::Pixels>) -> [f32; 4] {
    [
        f32::from(bounds.origin.x),
        f32::from(bounds.origin.y),
        f32::from(bounds.size.width),
        f32::from(bounds.size.height),
    ]
}

#[gpui::test]
fn title_bar_places_for_joined_and_plain_with_and_without_pages_at_two_widths(
    cx: &mut TestAppContext,
) {
    use gpui::px;
    use yard_shell::{Bars, Meet, Page, SideBar, View};
    use yard_ui::IconName;

    for meet in [Meet::Plain, Meet::Joined] {
        for has_page in [false, true] {
            for width in [1200., 500.] {
                let mut app = cx.new_app();
                app.update(|cx| {
                    yard_ui::init(cx);
                    yard_shell::configure_bars(
                        cx,
                        Bars::default()
                            .title_bar(meet)
                            .open_at_first(SideBar::Left)
                            .open_at_first(SideBar::Right),
                    );
                });
                let ext = app.update(|cx| {
                    let ext = Extension::new(cx, "tour").unwrap();
                    ext.register(cx, "tour.card", &[], |node, _, _, cx| {
                        cx.new(|_| Card {
                            node: node.to_string(),
                            width: None,
                        })
                        .into()
                    });
                    yard_shell::set_window_title(cx, "Places");
                    ext.place_root(cx, "root", "tour.card");
                    ext.register_view(
                        cx,
                        View::new("explorer")
                            .at(SideBar::Left)
                            .icon(IconName::Check.into())
                            .title("Explorer"),
                        |_, cx| cx.new(|_| gpui::Empty).into(),
                    );
                    ext.register_view(
                        cx,
                        View::new("outline")
                            .at(SideBar::Right)
                            .icon(IconName::Check.into())
                            .title("Outline"),
                        |_, cx| cx.new(|_| gpui::Empty).into(),
                    );
                    ext.register_page(cx, Page::new("sample").title("Sample"), |_, cx| {
                        cx.new(|_| gpui::Empty).into()
                    });
                    for (id, side) in [
                        ("left_item", Side::Left),
                        ("center_item", Side::Center),
                        ("right_item", Side::Right),
                    ] {
                        ext.register_item(
                            cx,
                            Item::new(id)
                                .at(Bar::Title(side))
                                .icon(IconName::Check.into()),
                        );
                    }
                    ext
                });
                let window = {
                    let open = app.update(|cx| {
                        cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell)
                    });
                    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
                    let out = slot.clone();
                    app.update(|cx| {
                        cx.spawn(async move |_| {
                            *out.borrow_mut() = Some(open.await);
                        })
                        .detach();
                    });
                    app.run_until_parked();
                    slot.borrow_mut()
                        .take()
                        .expect("window open task completed")
                        .unwrap()
                };
                if has_page {
                    gpui::AnyWindowHandle::from(window)
                        .update(&mut app, |_, window, cx| {
                            ext.open_page(window, cx, "sample");
                        })
                        .unwrap();
                }
                app.simulate_window_resize(window.into(), gpui::size(px(width), px(HEIGHT)));
                draw(window, &mut app);
                let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
                let [left_cap, right_cap] =
                    visual.update(|window, cx| yard_ui::caption_footprint(window, cx));
                let left_cap = f32::from(left_cap);
                let right_cap = f32::from(right_cap);
                let get = |visual: &mut gpui::VisualTestContext, sel: &'static str| {
                    rect_tuple(visual.debug_bounds(sel).unwrap_or_else(|| {
                        panic!("{meet:?} page={has_page} w={width}: missing {sel}")
                    }))
                };
                let left_group = get(&mut visual, "yard-title-left");
                let middle_group = get(&mut visual, "yard-title-middle");
                let right_group = get(&mut visual, "yard-title-right");
                let left_item = get(&mut visual, "yard-item-left_item");
                let center_item = get(&mut visual, "yard-item-center_item");
                let right_item = get(&mut visual, "yard-item-right_item");
                let toggle_left = get(&mut visual, "yard-toggle-left");
                let toggle_right = get(&mut visual, "yard-toggle-right");
                let outline_icon = get(&mut visual, "yard-view-icon-outline");
                let middle_content = if has_page {
                    get(&mut visual, "page-tabs")
                } else {
                    get(&mut visual, "window-title")
                };
                let bar_h = BAR_HEIGHT;
                let item = 24.;
                let item_y = (bar_h - item) / 2.;
                let gap = 4.;
                let left_start = left_cap + if left_cap == 0. { 4. } else { 0. };
                let right_pad = if right_cap == 0. { 8. } else { 0. };
                let label = format!("{meet:?} page={has_page} w={width}");
                let (expected_left, expected_middle, expected_right, expected_center) =
                    match (meet, has_page, width as i32) {
                        (Meet::Plain, false, _) => {
                            let middle_w = middle_content[2] + gap + item;
                            let left_w = ((width - middle_w) / 2.).floor();
                            let right_x = left_w + middle_w;
                            (
                                [0., 0., left_w, bar_h],
                                [left_w, 0., middle_w, bar_h],
                                [right_x, 0., width - right_x, bar_h],
                                [left_w + middle_content[2] + gap, item_y, item, item],
                            )
                        }
                        (Meet::Plain, true, _) => {
                            let left_w = left_start + item * 3. + gap * 2.;
                            let right_w = item * 3. + gap * 2. + right_cap + right_pad;
                            let middle_w = width - left_w - right_w;
                            (
                                [0., 0., left_w, bar_h],
                                [left_w, 0., middle_w, bar_h],
                                [width - right_w, 0., right_w, bar_h],
                                [left_start + item + gap, item_y, item, item],
                            )
                        }
                        (Meet::Joined, false, 1200) => (
                            [0., 0., 304., bar_h],
                            [304., 0., 640., bar_h],
                            [944., 0., 256., bar_h],
                            [
                                304. + (640. - (middle_content[2] + gap + item)) / 2.
                                    + middle_content[2]
                                    + gap,
                                item_y,
                                item,
                                item,
                            ],
                        ),
                        (Meet::Joined, false, 500) => (
                            [0., 0., 234., bar_h],
                            [234., 0., 80., bar_h],
                            [314., 0., 186., bar_h],
                            [
                                234. + (80. - (middle_content[2] + gap + item)) / 2.
                                    + middle_content[2]
                                    + gap,
                                item_y,
                                item,
                                item,
                            ],
                        ),
                        (Meet::Joined, true, 1200) => (
                            [0., 0., 304., bar_h],
                            [304., 0., 640., bar_h],
                            [944., 0., 256., bar_h],
                            [304., item_y, item, item],
                        ),
                        (Meet::Joined, true, 500) => {
                            let middle_w = middle_content[2];
                            (
                                [0., 0., 234., bar_h],
                                [234., 0., middle_w, bar_h],
                                [234. + middle_w, 0., 186., bar_h],
                                [234., item_y, item, item],
                            )
                        }
                        _ => unreachable!(),
                    };
                let right_end = expected_right[0] + expected_right[2] - right_cap - right_pad;
                // On Windows at 500 px with joined bars, the three items (80 px) are wider than
                // the 78 px room beside the caption buttons, so they start at the group's left edge.
                let right_items_x = (right_end - item * 3. - gap * 2.).max(expected_right[0]);
                let expected_toggle_left = if matches!(meet, Meet::Plain) && has_page {
                    [left_start + (item + gap) * 2., item_y, item, item]
                } else {
                    [left_start + item + gap, item_y, item, item]
                };
                let expected_content = match (meet, has_page) {
                    (_, false) => [
                        expected_middle[0]
                            + (expected_middle[2] - (middle_content[2] + gap + item)) / 2.,
                        middle_content[1],
                        middle_content[2],
                        middle_content[3],
                    ],
                    (Meet::Joined, true) if width == 1200. => [
                        expected_middle[0] + item,
                        0.,
                        expected_middle[2] - item,
                        bar_h,
                    ],
                    (_, true) => expected_middle,
                };
                let assert_rect = |name: &str, actual: [f32; 4], expected: [f32; 4]| {
                    for i in 0..4 {
                        assert!(
                            (actual[i] - expected[i]).abs() <= 0.5,
                            "{label} {name}[{i}]: actual={actual:?}, expected={expected:?}"
                        );
                    }
                };
                assert_rect("left_group", left_group, expected_left);
                assert_rect("middle_group", middle_group, expected_middle);
                assert_rect("right_group", right_group, expected_right);
                assert_rect("left_item", left_item, [left_start, item_y, item, item]);
                assert_rect("center_item", center_item, expected_center);
                assert_rect(
                    "right_item",
                    right_item,
                    [right_items_x + item + gap, item_y, item, item],
                );
                assert_rect("toggle_left", toggle_left, expected_toggle_left);
                assert_rect(
                    "toggle_right",
                    toggle_right,
                    [right_items_x + (item + gap) * 2., item_y, item, item],
                );
                assert_rect(
                    "outline_icon",
                    outline_icon,
                    [right_items_x, item_y, item, item],
                );
                assert_rect("middle_content", middle_content, expected_content);
            }
        }
    }
}
