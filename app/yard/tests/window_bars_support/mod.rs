#![allow(dead_code)]

mod text_recorder;
#[allow(unused_imports)]
pub use text_recorder::TextRecorder;

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, FocusHandle, Global, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, Render, Role, SharedString,
    StatefulInteractiveElement, Styled, TestAppContext, VisualTestContext, div, point, px, size,
};
use std::collections::BTreeMap;
use yard_app::{Bar, Bars, Click, Item, Side, SideBar, View};
use yard_shell::{Extension, SideBarState, side_bar_state};
use yard_test::{TestApp, TestAppBuilder};
use yard_ui::IconName;

pub const TITLE: &str = "yard-title-bar";
pub const ACTIVITY: &str = "yard-activity-bar";
pub const LEFT: &str = "yard-left-side-bar";
pub const BODY: &str = "yard-body";
pub const RIGHT: &str = "yard-right-side-bar";
pub const STATUS: &str = "yard-status-bar";
pub const TOGGLE_LEFT: &str = "yard-toggle-left";
pub const TOGGLE_RIGHT: &str = "yard-toggle-right";
pub const SASH_LEFT: &str = "yard-sash-left";
pub const SASH_RIGHT: &str = "yard-sash-right";

pub const REMOVED: [&str; 7] = [
    "yard-workbench",
    "yard-workbench-center",
    "yard-editor-area",
    "yard-panel",
    "yard-primary-side-bar",
    "yard-secondary-side-bar",
    "yard-activity-bar",
];

pub struct Probe(pub Extension);
impl Global for Probe {}

#[derive(Default)]
pub struct Views {
    pub constructions: BTreeMap<&'static str, usize>,
    pub focus: BTreeMap<&'static str, FocusHandle>,
}
impl Global for Views {}

struct Surface {
    selector: String,
    focus: FocusHandle,
    full_size: bool,
}

impl Render for Surface {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let selector = self.selector.clone();
        let surface = div()
            .id(self.selector.clone())
            .role(Role::Button)
            .aria_label(self.selector.clone())
            .track_focus(&self.focus)
            .debug_selector(move || selector.clone());
        if self.full_size {
            surface.size_full()
        } else {
            surface
                .w(px(36.))
                .h(px(18.))
                .flex_shrink_0()
                .on_click(|_, _, _| {})
        }
    }
}

impl yard_shell::Titled for Surface {
    fn title(&self, _: &App) -> SharedString {
        "Document".into()
    }
}

pub fn root(cx: &mut App, ext: &Extension) {
    cx.set_global(Probe(ext.clone()));
    ext.register(cx, "probe.surface", &[], |node, _, window, cx| {
        let selector = node.to_string();
        let focus = yard_shell::focus_handle(window, cx, &selector)
            .expect("shell node focus handle")
            .tab_index(0)
            .tab_stop(true);
        let full_size = selector == "document";
        cx.new(|_| Surface {
            selector,
            focus,
            full_size,
        })
        .into()
    });
    ext.register_title::<Surface>(cx, "probe.surface");
    ext.place_root(cx, "document", "probe.surface");
}

pub fn register(
    cx: &mut App,
    ext: &Extension,
    id: &'static str,
    side: SideBar,
    title: &'static str,
    order: i32,
) {
    // A View takes a SideBar. The title, Activity and status regions cannot
    // be passed to this typed registration API.
    ext.register_view(
        cx,
        View::new(id)
            .at(side)
            .icon(IconName::Check.into())
            .title(title)
            .order(order),
        move |_, cx| {
            let focus = cx.focus_handle().tab_index(0).tab_stop(true);
            let views = cx.default_global::<Views>();
            *views.constructions.entry(id).or_default() += 1;
            views.focus.insert(id, focus.clone());
            cx.new(|_| Surface {
                selector: format!("probe-view-{id}"),
                focus,
                full_size: true,
            })
            .into()
        },
    );
}

pub fn left_views(cx: &mut App, ext: &Extension) {
    register(cx, ext, "search", SideBar::Left, "Search", 20);
    register(cx, ext, "favorites", SideBar::Left, "Favorites", 10);
    register(cx, ext, "explorer", SideBar::Left, "Explorer", 10);
}

pub fn right_views(cx: &mut App, ext: &Extension) {
    register(cx, ext, "history", SideBar::Right, "History", 20);
    register(cx, ext, "outline", SideBar::Right, "Outline", 5);
}

pub fn populated(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    left_views(cx, ext);
    right_views(cx, ext);
}

gpui::actions!(probe, [BarControl]);

pub fn text_item(cx: &mut App, ext: &Extension, id: &'static str, at: Bar, text: &str) {
    ext.register_item(
        cx,
        Item::new(id)
            .at(at)
            .text(text.to_owned())
            .on_click(Click::action(BarControl)),
    );
}

pub fn bar_items(cx: &mut App, ext: &Extension) {
    for (side, title, status) in [
        (Side::Left, "probe-title-left", "probe-status-left"),
        (Side::Center, "probe-title-center", "probe-status-center"),
        (Side::Right, "probe-title-right", "probe-status-right"),
    ] {
        // A joined 16 rem segment on Windows also holds 108 px of caption buttons,
        // two view icons and the toggle. The clipping cases supply their own long labels.
        let label = if side == Side::Right { "R" } else { title };
        text_item(cx, ext, title, Bar::Title(side), label);
        text_item(cx, ext, status, Bar::Status(side), status);
    }
}

pub fn with_bars(cx: &mut App, ext: &Extension) {
    populated(cx, ext);
    bar_items(cx, ext);
}

pub fn control_focus(visual: &mut VisualTestContext, selector: &'static str) -> FocusHandle {
    click(visual, selector);
    visual
        .update(|window, cx| window.focused(cx))
        .expect(selector)
}

pub fn both_open() -> Bars {
    Bars::default()
        .open_at_first(SideBar::Left)
        .open_at_first(SideBar::Right)
}

pub fn builder(bars: Bars, init: yard_app::Init) -> TestAppBuilder {
    // Boot through the replacement API. None of these cases needs the old
    // workbench builder, arrangements, actions or layout anchors.
    TestApp::builder()
        .application(yard::startup::application().bars(bars))
        .extension("probe", init)
}

pub fn large_app(cx: &mut TestAppContext, bars: Bars, init: yard_app::Init) -> TestApp {
    let app = builder(bars, init)
        .settings(serde_json::json!({"theme":{"ui_font_size":16}}))
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    app
}

pub fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has no drawn bounds"))
}

pub fn absent(visual: &mut VisualTestContext, selectors: &[&'static str]) {
    for &selector in selectors {
        assert!(
            visual.debug_bounds(selector).is_none(),
            "{selector} must be absent"
        );
    }
}

pub fn state(visual: &mut VisualTestContext, side: SideBar) -> SideBarState {
    visual
        .update(|window, cx| side_bar_state(window, cx, side))
        .expect("registered side bar")
}

pub fn assert_state(visual: &mut VisualTestContext, side: SideBar, open: bool, id: &str) {
    let actual = state(visual, side);
    assert_eq!(
        (actual.open, actual.view.as_deref()),
        (open, Some(id)),
        "{side:?}"
    );
    let selector = match side {
        SideBar::Left => LEFT,
        SideBar::Right => RIGHT,
    };
    assert_eq!(visual.debug_bounds(selector).is_some(), open, "{selector}");
}

pub fn draw(window: AnyWindowHandle, cx: &mut TestAppContext) {
    window
        .update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

pub fn resize(window: AnyWindowHandle, cx: &mut TestAppContext, width: f32, height: f32) {
    cx.simulate_window_resize(window, size(px(width), px(height)));
    draw(window, cx);
}

pub fn dispatch(visual: &mut VisualTestContext, name: &str) {
    visual.update(|window, cx| {
        let action = cx
            .build_action(name, None)
            .unwrap_or_else(|_| panic!("missing {name}"));
        window.dispatch_action(action, cx);
    });
}

pub fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let at = bounds(visual, selector).center();
    visual.simulate_click(at, Default::default());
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

pub fn rect(left: Pixels, top: Pixels, right: Pixels, bottom: Pixels) -> Bounds<Pixels> {
    Bounds::new(point(left, top), size(right - left, bottom - top))
}

/// A blank point found between actual controls, including relocated center items.
pub fn blank_bar_space(visual: &mut VisualTestContext, bar: &'static str) -> Point<Pixels> {
    let area = bounds(visual, bar);
    let [left, right] = if bar == TITLE {
        visual.update(|window, cx| yard_ui::caption_footprint(window, cx))
    } else {
        [px(0.), px(0.)]
    };
    let controls: Vec<_> = [
        "yard-item-probe-title-left",
        "yard-item-probe-title-center",
        "yard-item-probe-title-right",
        "yard-item-probe-status-left",
        "yard-item-probe-status-center",
        "yard-item-probe-status-right",
        TOGGLE_LEFT,
        TOGGLE_RIGHT,
        "yard-view-icon-outline",
        "yard-view-icon-history",
        "page-tab:document",
    ]
    .into_iter()
    .filter_map(|selector| visual.debug_bounds(selector))
    .collect();
    let y = area.center().y;
    let start = area.left() + left + px(2.);
    let end = area.right() - right - px(2.);
    let mut spans: Vec<_> = controls
        .iter()
        .filter(|control| control.top() <= y && y <= control.bottom())
        .map(|control| (control.left().max(start), control.right().min(end)))
        .filter(|(left, right)| left < right)
        .collect();
    spans.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let mut edge = start;
    let mut gaps = Vec::new();
    for (left, right) in spans {
        if left > edge {
            gaps.push((edge, left));
        }
        edge = edge.max(right);
    }
    if edge < end {
        gaps.push((edge, end));
    }
    let (left, right) = gaps
        .into_iter()
        .max_by(|a, b| (a.1 - a.0).partial_cmp(&(b.1 - b.0)).unwrap())
        .expect("blank space between drawn controls");
    assert!(right - left > px(4.));
    point((left + right) / 2., y)
}
