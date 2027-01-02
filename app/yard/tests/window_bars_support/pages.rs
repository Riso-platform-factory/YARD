//! Fixtures for the part C tests: pages in the body and the page's zone in the bars.
#![allow(dead_code)]

#[allow(unused_imports)]
pub use yard_app::{Page, PageBars, Tab, Tabs, Zone, open_pages};

use crate::window_bars_support::*;
use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, FocusHandle, Global, InteractiveElement, IntoElement,
    Pixels, Render, Role, SharedString, StatefulInteractiveElement, Styled, TestAppContext,
    VisualTestContext, WeakEntity, Window, WindowId, div, px,
};
use std::collections::BTreeMap;
use yard_app::{Bar, Bars, Item, Side};
use yard_shell::Extension;
use yard_test::TestApp;

pub const TITLE_ZONE: &str = "yard-title-zone";
pub const STATUS_ZONE: &str = "yard-status-zone";

/// Page id, page title. The tests use these three everywhere.
pub const PAGES: [(&str, &str); 3] = [
    ("one", "Page One"),
    ("two", "Page Two"),
    ("three", "Page Three"),
];

/// Tab ids long enough in number to overflow a 1200 px wide zone.
pub const MANY: [&str; 30] = [
    "t00", "t01", "t02", "t03", "t04", "t05", "t06", "t07", "t08", "t09", "t10", "t11", "t12",
    "t13", "t14", "t15", "t16", "t17", "t18", "t19", "t20", "t21", "t22", "t23", "t24", "t25",
    "t26", "t27", "t28", "t29",
];

gpui::actions!(probe, [PageAction]);

#[derive(Default)]
pub struct PageViews {
    pub constructions: BTreeMap<&'static str, usize>,
    pub per_window: BTreeMap<(WindowId, &'static str), (usize, usize)>,
    pub focus: BTreeMap<(WindowId, &'static str), FocusHandle>,
}
impl Global for PageViews {}

/// What the page's callbacks received, in order.
#[derive(Default, Clone)]
pub struct Calls {
    pub selected: Vec<String>,
    pub closed: Vec<String>,
    pub actions: usize,
}
impl Global for Calls {}

#[derive(Default)]
pub struct Roots {
    pub created: usize,
    pub alive: Vec<WeakEntity<Doc>>,
}
impl Global for Roots {}

pub struct Doc {
    selector: String,
    focus: FocusHandle,
}

impl Render for Doc {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let selector = self.selector.clone();
        div()
            .id(selector.clone())
            .role(Role::Group)
            .track_focus(&self.focus)
            .debug_selector(move || selector.clone())
            .size_full()
    }
}

impl yard_shell::Titled for Doc {
    fn title(&self, _: &App) -> SharedString {
        "Document".into()
    }
}

struct PageSurface {
    selector: String,
    title: &'static str,
    focus: FocusHandle,
}

impl Render for PageSurface {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let selector = self.selector.clone();
        div()
            .id(self.selector.clone())
            .role(Role::Group)
            .aria_label(self.title)
            .track_focus(&self.focus)
            .debug_selector(move || selector.clone())
            .size_full()
    }
}

pub fn register_doc_component(cx: &mut App, ext: &Extension) {
    cx.set_global(Probe(ext.clone()));
    ext.register(cx, "probe.doc", &[], |node, _, window, cx| {
        let selector = node.to_string();
        let focus = yard_shell::focus_handle(window, cx, &selector)
            .expect("shell node focus handle")
            .tab_index(0)
            .tab_stop(true);
        let doc = cx.new(|_| Doc { selector, focus });
        let roots = cx.default_global::<Roots>();
        roots.created += 1;
        roots.alive.push(doc.downgrade());
        doc.into()
    });
    ext.register_title::<Doc>(cx, "probe.doc");
}

/// The root, counting how many views the shell asks for.
pub fn counted_root(cx: &mut App, ext: &Extension) {
    register_doc_component(cx, ext);
    ext.place_root(cx, "document", "probe.doc");
}

/// A two-pane root whose children support zoom and directional focus moves.
pub fn split_root(cx: &mut App, ext: &Extension) {
    register_doc_component(cx, ext);
    ext.place_root(cx, "document", "yard.row");
    ext.place(cx, "left-pane", "probe.doc", "document", "children");
    ext.place(cx, "right-pane", "probe.doc", "document", "children");
}

pub fn register_page(cx: &mut App, ext: &Extension, id: &'static str, title: &'static str) {
    ext.register_page(cx, Page::new(id).title(title), move |window, cx| {
        let window_id = window.window_handle().window_id();
        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let views = cx.default_global::<PageViews>();
        *views.constructions.entry(id).or_default() += 1;
        views.per_window.entry((window_id, id)).or_default().0 += 1;
        views.focus.insert((window_id, id), focus.clone());
        cx.new(|cx| {
            cx.on_release(move |_, cx| {
                cx.default_global::<PageViews>()
                    .per_window
                    .entry((window_id, id))
                    .or_default()
                    .1 += 1;
            })
            .detach();
            PageSurface {
                selector: format!("page-{id}"),
                title,
                focus,
            }
        })
        .into()
    });
}

/// The root, three pages, and items in every slot of both bars.
pub fn pages(cx: &mut App, ext: &Extension) {
    counted_root(cx, ext);
    for (id, title) in PAGES {
        register_page(cx, ext, id, title);
    }
    bar_items(cx, ext);
    ext.on_action(cx, |_: &PageAction, _, cx| {
        cx.default_global::<Calls>().actions += 1;
    });
}

/// A split root, three pages, and items in every slot of both bars.
pub fn split_pages(cx: &mut App, ext: &Extension) {
    split_root(cx, ext);
    for (id, title) in PAGES {
        register_page(cx, ext, id, title);
    }
    bar_items(cx, ext);
}

/// The root, three pages, and only left/right items in the title bar.
pub fn pages_with_only_side_items(cx: &mut App, ext: &Extension) {
    counted_root(cx, ext);
    for (id, title) in PAGES {
        register_page(cx, ext, id, title);
    }
    text_item(
        cx,
        ext,
        "probe-title-left",
        Bar::Title(Side::Left),
        "probe-title-left",
    );
    text_item(
        cx,
        ext,
        "probe-title-right",
        Bar::Title(Side::Right),
        "probe-title-right",
    );
}

pub fn app(cx: &mut TestAppContext, init: yard_app::Init) -> (TestApp, AnyWindowHandle) {
    let app = large_app(cx, Bars::default(), init);
    let window = app.window().into();
    (app, window)
}

pub fn second_window(
    first: AnyWindowHandle,
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
) -> AnyWindowHandle {
    dispatch(visual, "yard::NewWindow");
    cx.run_until_parked();
    let second = cx
        .windows()
        .into_iter()
        .find(|window| *window != first)
        .expect("a second window");
    resize(second, cx, 1200., 900.);
    second
}

pub fn ext(cx: &App) -> Extension {
    cx.global::<Probe>().0.clone()
}

pub fn open(window: AnyWindowHandle, cx: &mut TestAppContext, id: &str) {
    window
        .update(cx, |_, window, cx| {
            let ext = ext(cx);
            ext.open_page(window, cx, id);
        })
        .unwrap();
    draw(window, cx);
}

pub fn close(window: AnyWindowHandle, cx: &mut TestAppContext, id: &str) {
    window
        .update(cx, |_, window, cx| {
            let ext = ext(cx);
            ext.close_page(window, cx, id);
        })
        .unwrap();
    draw(window, cx);
}

pub fn set_bars(window: AnyWindowHandle, cx: &mut TestAppContext, id: &str, bars: PageBars) {
    window
        .update(cx, |_, window, cx| {
            let ext = ext(cx);
            ext.set_page_bars(window, cx, id, bars);
        })
        .unwrap();
    draw(window, cx);
}

/// The non-root pages in `window`, in tab order.
pub fn open_ids(window: AnyWindowHandle, cx: &mut TestAppContext) -> Vec<String> {
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| yard_shell::open_pages(window, cx))
        .unwrap()
}

pub fn constructions(cx: &TestAppContext, id: &str) -> usize {
    cx.read(|cx| {
        cx.try_global::<PageViews>()
            .and_then(|views| views.constructions.get(id).copied())
            .unwrap_or(0)
    })
}

pub fn window_lifetime(
    cx: &TestAppContext,
    window: AnyWindowHandle,
    id: &'static str,
) -> (usize, usize) {
    cx.read(|cx| {
        cx.try_global::<PageViews>()
            .and_then(|views| views.per_window.get(&(window.window_id(), id)).copied())
            .unwrap_or((0, 0))
    })
}

pub fn calls(cx: &TestAppContext) -> Calls {
    cx.read(|cx| cx.try_global::<Calls>().cloned().unwrap_or_default())
}

/// Which page the body shows: `None` for the root, else the page's id.
pub fn shown(visual: &mut VisualTestContext) -> Option<&'static str> {
    let body = bounds(visual, BODY);
    let showing: Vec<_> = [
        ("one", "page-one"),
        ("two", "page-two"),
        ("three", "page-three"),
    ]
    .into_iter()
    .filter(|&(id, selector)| {
        visual.debug_bounds(selector).is_some_and(|page| {
            assert_eq!(body.intersect(&page), page, "page-{id} is outside the body");
            assert!(page.size.width > px(0.) && page.size.height > px(0.));
            true
        })
    })
    .map(|(id, _)| id)
    .collect();
    assert!(showing.len() <= 1, "one page at a time: {showing:?}");
    match showing.first() {
        Some(id) => Some(*id),
        None => {
            assert!(
                visual.debug_bounds("document").is_some()
                    || visual.debug_bounds("left-pane").is_some(),
                "the root must draw when no page is open"
            );
            None
        }
    }
}

/// The zone fills the room between the two groups of its bar, and the three
/// span the bar from end to end.
pub fn assert_zone(
    visual: &mut VisualTestContext,
    bar: &'static str,
    zone: &'static str,
    left: &'static str,
    right: &'static str,
) -> Bounds<Pixels> {
    let bar = bounds(visual, bar);
    let (zone, left, right) = (
        bounds(visual, zone),
        bounds(visual, left),
        bounds(visual, right),
    );
    assert!(
        (left.left() - bar.left()).abs() <= px(1.),
        "the left group starts at the bar's left edge: {left:?} vs {bar:?}"
    );
    assert!(
        (bar.right() - right.right()).abs() <= px(1.),
        "the right group ends at the bar's right edge: {right:?} vs {bar:?}"
    );
    assert_eq!(
        zone.left(),
        left.right(),
        "the zone starts where the left group ends"
    );
    assert_eq!(
        zone.right(),
        right.left(),
        "the zone ends where the right group starts"
    );
    assert!(zone.size.width > px(0.) && zone.size.height > px(0.));
    assert_eq!(bar.intersect(&zone), zone, "the zone is inside its bar");
    zone
}

pub fn title_zone(visual: &mut VisualTestContext) -> Bounds<Pixels> {
    assert_zone(
        visual,
        TITLE,
        TITLE_ZONE,
        "yard-title-left",
        "yard-title-right",
    )
}

pub fn status_zone(visual: &mut VisualTestContext) -> Bounds<Pixels> {
    assert_zone(
        visual,
        STATUS,
        STATUS_ZONE,
        "yard-status-left",
        "yard-status-right",
    )
}

pub fn no_zones(visual: &mut VisualTestContext) {
    absent(visual, &[STATUS_ZONE]);
}

pub fn tab(id: &'static str) -> Tab {
    Tab::new(id, id)
}

/// Tabs that record every select and close into `Calls`.
pub fn recording(tabs: Tabs) -> Tabs {
    tabs.on_select(|id: &str, _, cx| cx.default_global::<Calls>().selected.push(id.to_owned()))
        .on_close(|id: &str, _, cx| cx.default_global::<Calls>().closed.push(id.to_owned()))
}

pub fn status_item(id: &'static str, text: &'static str) -> Item {
    Item::new(id).text(text)
}

pub fn focus_of(window: AnyWindowHandle, cx: &TestAppContext, id: &'static str) -> FocusHandle {
    cx.read(|cx| cx.global::<PageViews>().focus[&(window.window_id(), id)].clone())
}

pub fn roots(cx: &TestAppContext) -> (usize, Vec<WeakEntity<Doc>>) {
    cx.read(|cx| {
        let roots = cx.global::<Roots>();
        (roots.created, roots.alive.clone())
    })
}
