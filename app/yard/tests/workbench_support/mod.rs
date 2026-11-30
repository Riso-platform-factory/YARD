#![allow(dead_code)]

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Global, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseUpEvent, Pixels, Point, Render, Styled, TestAppContext, VisualTestContext,
    div, point, px, size,
};
use yard_shell::{Extension, NodeInfo, Shell, inspect, node_bounds};
use yard_test::{TestApp, TestAppBuilder};

pub const FRAME: &str = "yard-workbench";
pub const ACTIVITY: &str = "yard-activity-bar";
pub const PRIMARY: &str = "yard-primary-side-bar";
pub const CENTER: &str = "yard-workbench-center";
pub const EDITOR: &str = "yard-editor-area";
pub const PANEL: &str = "yard-panel";
pub const SECONDARY: &str = "yard-secondary-side-bar";

#[cfg(target_os = "macos")]
pub fn mac_caption_clearance_cursor(
    title: Bounds<Pixels>,
    flank: Bounds<Pixels>,
    reserve: Pixels,
) -> Point<Pixels> {
    // Stay near the inner end of the reserve and below the native traffic lights.
    point(flank.left() + reserve - px(4.), title.bottom() - px(4.))
}

type ToggleCase = (
    &'static str,
    &'static str,
    bool,
    Option<(&'static str, &'static str)>,
);

pub const TOGGLES: [ToggleCase; 4] = [
    ("yard::ToggleActivityBar", ACTIVITY, true, None),
    (
        "yard::TogglePrimarySideBar",
        PRIMARY,
        true,
        Some(("cmd-b", "ctrl-b")),
    ),
    ("yard::TogglePanel", PANEL, false, Some(("cmd-j", "ctrl-j"))),
    (
        "yard::ToggleSecondarySideBar",
        SECONDARY,
        false,
        Some(("cmd-alt-b", "ctrl-alt-b")),
    ),
];

pub struct Card(String);

impl Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| format!("CARD-{}", self.0))
            .size_full()
    }
}

pub struct Probe(pub Extension);

impl Global for Probe {}

pub fn root(cx: &mut App, ext: &Extension) {
    cx.set_global(Probe(ext.clone()));
    ext.register(cx, "probe.card", &[], |node, _, _, cx| {
        cx.new(|_| Card(node.to_string())).into()
    });
    ext.place_root(cx, "app-root", "yard.row");
    ext.place(cx, "document", "probe.card", "app-root", "children");
    ext.place(cx, "other-document", "probe.card", "app-root", "children");
    ext.named_layout(cx, "probe.review", |_| {});
}

pub fn populated(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    for (id, part) in [
        ("files", PRIMARY),
        ("output", PANEL),
        ("outline", SECONDARY),
    ] {
        ext.place(cx, id, "probe.card", part, "children");
    }
}

pub fn builder(init: yard_app::Init) -> TestAppBuilder {
    TestApp::builder()
        .application(yard::startup::application())
        .extension("probe", init)
}

pub fn node(cx: &App, id: &str) -> NodeInfo {
    inspect(cx)
        .into_iter()
        .find(|node| node.id == id)
        .unwrap_or_else(|| panic!("missing {id}"))
}

pub fn bounds(visual: &mut VisualTestContext, part: &str) -> Bounds<Pixels> {
    visual
        .update(|_, cx| node_bounds(cx, part))
        .unwrap_or_else(|| panic!("{part} has no drawn bounds"))
}

pub fn draw(window: AnyWindowHandle, cx: &mut TestAppContext) {
    window
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

pub fn resize(window: AnyWindowHandle, cx: &mut TestAppContext, width: f32, height: f32) {
    cx.simulate_window_resize(window, size(px(width), px(height)));
    draw(window, cx);
}

pub fn large_app(cx: &mut TestAppContext, init: yard_app::Init) -> TestApp {
    let app = builder(init).boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    app
}

pub fn dispatch(visual: &mut VisualTestContext, name: &str) {
    visual.update(|window, cx| {
        let action = cx
            .build_action(name, None)
            .unwrap_or_else(|_| panic!("missing {name}"));
        window.dispatch_action(action, cx);
    });
}

pub fn sash(visual: &mut VisualTestContext, part: &str) -> Point<Pixels> {
    let b = bounds(visual, part);
    match part {
        PRIMARY => point(b.right(), b.center().y),
        SECONDARY => point(b.left(), b.center().y),
        PANEL => point(b.center().x, b.top()),
        _ => panic!("no part sash for {part}"),
    }
}

pub fn drag(visual: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    visual.simulate_mouse_move(from, None, Default::default());
    visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(to, MouseButton::Left, Default::default());
}

pub fn double_click(visual: &mut VisualTestContext, position: Point<Pixels>) {
    visual.simulate_click(position, Default::default());
    visual.simulate_event(MouseDownEvent {
        position,
        button: MouseButton::Left,
        click_count: 2,
        modifiers: Default::default(),
        first_mouse: false,
    });
    visual.simulate_event(MouseUpEvent {
        position,
        button: MouseButton::Left,
        click_count: 2,
        modifiers: Default::default(),
    });
}

pub fn assert_tree(window: AnyWindowHandle, cx: &mut TestAppContext) {
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.update(|window, _| window.activate_window());
    cx.run_until_parked();
    visual.update(|_, cx| {
        assert_tree_structure(cx);
        for id in [ACTIVITY, PRIMARY, EDITOR] {
            assert!(!node(cx, id).hidden, "{id}");
        }
        for id in [SECONDARY, PANEL] {
            assert!(node(cx, id).hidden, "{id}");
        }
    });
}

pub fn assert_tree_structure(cx: &App) {
    let tree = inspect(cx);
    let ids: Vec<_> = tree
        .iter()
        .map(|node| (node.id.as_str(), node.depth))
        .collect();
    assert_eq!(
        ids,
        [
            (FRAME, 0),
            (ACTIVITY, 1),
            (PRIMARY, 1),
            (CENTER, 1),
            (EDITOR, 2),
            ("app-root", 3),
            ("document", 4),
            ("other-document", 4),
            (PANEL, 2),
            (SECONDARY, 1),
        ]
    );
    for (id, component) in [
        (FRAME, "yard.row"),
        (CENTER, "yard.column"),
        (PRIMARY, "yard.tabs"),
        (SECONDARY, "yard.tabs"),
        (PANEL, "yard.tabs"),
    ] {
        assert_eq!(node(cx, id).component, component, "{id}");
    }
    for id in [
        ACTIVITY,
        PRIMARY,
        CENTER,
        EDITOR,
        PANEL,
        SECONDARY,
        "document",
        "other-document",
    ] {
        assert_eq!(node(cx, id).slot.as_deref(), Some("children"), "{id}");
    }
    assert_eq!(node(cx, "app-root").extension, "probe");
    assert_eq!(node(cx, "app-root").component, "yard.row");
}

pub fn first_window(cx: &TestAppContext) -> gpui::WindowHandle<Shell> {
    cx.windows()[0].downcast().expect("a shell window")
}

pub fn drag_tab(
    cx: &mut TestAppContext,
    app: &TestApp,
    visual: &mut VisualTestContext,
    from: &'static str,
    to: gpui::Point<gpui::Pixels>,
) {
    let start = visual.debug_bounds(from).expect(from).center();
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(start.x + px(8.), start.y),
        MouseButton::Left,
        Default::default(),
    );
    app.draw(cx);
    visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
    app.draw(cx);
    visual.simulate_mouse_up(to, MouseButton::Left, Default::default());
    app.draw(cx);
}

pub fn tabs_in_editor(cx: &mut App, ext: &Extension) {
    populated(cx, ext);
    ext.place(cx, "documents", "yard.tabs", "app-root", "children");
    ext.place(cx, "draft", "probe.card", "documents", "children");
}

pub const TITLE: &str = "title_bar";
pub const STATUS: &str = "status_bar";

struct BarItem;

impl Render for BarItem {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().w(px(40.)).h(px(20.))
    }
}

pub fn with_bars(cx: &mut App, ext: &Extension) {
    populated(cx, ext);
    title_and_status_items(cx, ext);
}

pub fn title_and_status_items(cx: &mut App, ext: &Extension) {
    ext.register(cx, "probe.bar-item", &[], |_, _, _, cx| {
        cx.new(|_| BarItem).into()
    });
    for (id, bar, slot) in [
        ("title-item", TITLE, "center"),
        ("status-left", STATUS, "left"),
        ("status-right", STATUS, "right"),
    ] {
        ext.place(cx, id, "probe.bar-item", bar, slot);
    }
}

pub fn show_panel_and_secondary(visual: &mut VisualTestContext) {
    dispatch(visual, "yard::TogglePanel");
    dispatch(visual, "yard::ToggleSecondarySideBar");
}

pub fn frame_rect(left: Pixels, top: Pixels, right: Pixels, bottom: Pixels) -> Bounds<Pixels> {
    Bounds::new(point(left, top), size(right - left, bottom - top))
}

pub fn assert_default_geometry(visual: &mut VisualTestContext, font: Pixels) {
    let left = px(0.);
    let right = px(1200.);
    let bottom = px(900.);
    let title_height = px(if cfg!(windows) { 32. } else { 34. });
    let status_top = bottom - px(28.);
    let primary_end = font * 16.;
    let secondary_start = right - font * 16.;
    let panel_top = status_top - font * 12.;
    for (id, expected) in [
        (TITLE, frame_rect(left, left, right, title_height)),
        (STATUS, frame_rect(left, status_top, right, bottom)),
        (FRAME, frame_rect(left, title_height, right, status_top)),
        (
            PRIMARY,
            frame_rect(left, title_height, primary_end, status_top),
        ),
        (
            SECONDARY,
            frame_rect(secondary_start, title_height, right, status_top),
        ),
        (
            CENTER,
            frame_rect(primary_end, title_height, secondary_start, status_top),
        ),
        (
            EDITOR,
            frame_rect(primary_end, title_height, secondary_start, panel_top),
        ),
        (
            PANEL,
            frame_rect(primary_end, panel_top, secondary_start, status_top),
        ),
    ] {
        assert_eq!(bounds(visual, id), expected, "{id}");
    }
    // #44 reserves the Activity Bar, but its renderer is empty until #45.
    visual.update(|_, cx| assert!(node_bounds(cx, ACTIVITY).is_none()));
}
