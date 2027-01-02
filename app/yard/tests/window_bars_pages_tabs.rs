//! window-bars part C: `Tabs` in the page's zone of a bar.
#[path = "window_bars_support/pages.rs"]
mod pages;
mod window_bars_support;

use gpui::{
    AnyWindowHandle, App, Background, Bounds, Global, Hsla, Pixels, ScrollDelta, ScrollEvent,
    TestAppContext, VisualTestContext, Window, point, px,
};
use pages::*;
use std::sync::Arc;
use window_bars_support::*;

fn claim(window: AnyWindowHandle, cx: &mut TestAppContext, tabs: Tabs) {
    open(window, cx, "one");
    set_bars(window, cx, "one", PageBars::new().status_bar(tabs));
}

fn closable(id: &'static str, label: &'static str) -> Tab {
    Tab::new(id, label).closable()
}

fn hover(
    window: AnyWindowHandle,
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    selector: &'static str,
) {
    let at = bounds(visual, selector).center();
    visual.simulate_mouse_move(at, None, Default::default());
    draw(window, cx);
}

#[derive(Debug, PartialEq)]
struct TabPaint {
    background: Background,
    border_color: Hsla,
    borders: [i32; 4],
}

/// Per-tab painted quads overlapping `selector`, excluding full-bar containers.
fn tab_paint(visual: &mut VisualTestContext, selector: &'static str) -> Vec<TabPaint> {
    let tab: Bounds<Pixels> = bounds(visual, selector);
    visual.update(|window, _| {
        let scale = window.scale_factor();
        let unscale = |edge: gpui::ScaledPixels| px(edge.as_f32() / scale);
        window
            .painted_quads()
            .into_iter()
            .filter_map(|quad| {
                let rect = quad.bounds.map(unscale);
                let overlap = rect.intersect(&tab).size;
                (overlap.width > px(0.)
                    && overlap.height > px(0.)
                    && rect.size.width <= tab.size.width + px(2.))
                .then_some(TabPaint {
                    background: quad.background,
                    border_color: quad.border_color,
                    borders: [
                        quad.border_widths.top.as_f32().round() as i32,
                        quad.border_widths.right.as_f32().round() as i32,
                        quad.border_widths.bottom.as_f32().round() as i32,
                        quad.border_widths.left.as_f32().round() as i32,
                    ],
                })
            })
            .collect()
    })
}

#[test]
fn tabs_are_a_list_in_order_inside_the_zone_and_draw_their_labels() {
    let text = Arc::new(TextRecorder::default());
    let mut context =
        TestAppContext::build_with_text_system(gpui::TestDispatcher::new(0), None, text.clone());
    let cx = &mut context;
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    claim(
        window,
        cx,
        Tabs::new([
            Tab::new("a", "Alpha"),
            Tab::new("b", "Bravo"),
            Tab::new("c", "Charlie"),
        ])
        .selected("b"),
    );
    let zone = status_zone(&mut visual);
    let mut edge = zone.left();
    for selector in ["yard-tab-a", "yard-tab-b", "yard-tab-c"] {
        let tab = bounds(&mut visual, selector);
        assert_eq!(zone.intersect(&tab), tab, "{selector}");
        assert!(tab.size.width > px(0.), "{selector}");
        assert!(edge <= tab.left(), "{selector} follows the tab before it");
        edge = tab.right();
    }
    let lines = text.lines.lock().unwrap();
    for label in ["Alpha", "Bravo", "Charlie"] {
        assert!(lines.iter().any(|line| line == label), "{label}: {lines:?}");
    }
    absent(
        &mut visual,
        &["yard-tab-close-a", "yard-tab-close-b", "yard-tab-close-c"],
    );
}

#[gpui::test]
fn the_selected_tab_is_shown_selected_and_follows_selection_changes(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    let four = || ["a", "b", "c", "d"].map(|id| Tab::new(id, "tab"));

    claim(window, cx, Tabs::new(four()).selected("b"));
    let b_when_b = tab_paint(&mut visual, "yard-tab-b");
    let c_when_b = tab_paint(&mut visual, "yard-tab-c");
    assert_ne!(
        b_when_b, c_when_b,
        "the selected tab must paint differently from an unselected middle tab"
    );

    set_bars(
        window,
        cx,
        "one",
        PageBars::new().status_bar(Tabs::new(four()).selected("c")),
    );
    let b_when_c = tab_paint(&mut visual, "yard-tab-b");
    let c_when_c = tab_paint(&mut visual, "yard-tab-c");
    assert_eq!(
        c_when_c, b_when_b,
        "selecting c gives c the selected appearance"
    );
    assert_ne!(b_when_c, c_when_c, "b is no longer shown selected");

    set_bars(
        window,
        cx,
        "one",
        PageBars::new().status_bar(Tabs::new(four())),
    );
    assert_ne!(tab_paint(&mut visual, "yard-tab-b"), b_when_b);
    assert_ne!(tab_paint(&mut visual, "yard-tab-c"), c_when_c);
}

#[gpui::test]
fn clicking_a_status_tab_calls_on_select_with_its_id(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    set_bars(
        window,
        cx,
        "one",
        PageBars::new().status_bar(recording(
            Tabs::new([
                Tab::new("a", "Alpha"),
                closable("b", "Bravo"),
                Tab::new("c", "Charlie"),
            ])
            .selected("a"),
        )),
    );
    click(&mut visual, "yard-tab-c");
    click(&mut visual, "yard-tab-b");
    click(&mut visual, "yard-tab-a");
    let calls = calls(cx);
    assert_eq!(calls.selected, ["c", "b", "a"]);
    assert!(calls.closed.is_empty());
}

#[gpui::test]
fn a_closable_tabs_close_button_calls_on_close_and_does_not_select(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    claim(
        window,
        cx,
        recording(
            Tabs::new([
                Tab::new("a", "Alpha"),
                closable("b", "Bravo"),
                closable("c", "Charlie"),
            ])
            .selected("a"),
        ),
    );
    hover(window, &mut visual, cx, "yard-tab-a");
    absent(&mut visual, &["yard-tab-close-a"]);

    hover(window, &mut visual, cx, "yard-tab-c");
    let tab_c = bounds(&mut visual, "yard-tab-c");
    let close = bounds(&mut visual, "yard-tab-close-c");
    assert_eq!(tab_c.intersect(&close), close, "the button is in its tab");
    click(&mut visual, "yard-tab-close-c");

    hover(window, &mut visual, cx, "yard-tab-b");
    click(&mut visual, "yard-tab-close-b");
    let calls = calls(cx);
    assert_eq!(calls.closed, ["c", "b"]);
    assert!(calls.selected.is_empty(), "closing is not selecting");
}

#[derive(Clone)]
struct State {
    ids: Vec<(&'static str, &'static str)>,
    selected: &'static str,
}
impl Global for State {}

/// A page that keeps its tabs and calls `set_page_bars` from its own callbacks.
fn apply(window: &mut Window, cx: &mut App) {
    let state = cx.global::<State>().clone();
    let tabs = Tabs::new(
        state
            .ids
            .iter()
            .copied()
            .map(|(id, label)| closable(id, label)),
    )
    .selected(state.selected)
    .on_select(|id: &str, window, cx| {
        let id = ["a", "b", "c"]
            .into_iter()
            .find(|known| *known == id)
            .unwrap();
        cx.global_mut::<State>().selected = id;
        apply(window, cx);
    })
    .on_close(|id: &str, window, cx| {
        let state = cx.global_mut::<State>();
        state.ids.retain(|(tab, _)| *tab != id);
        if state.selected == id {
            state.selected = state.ids.first().map_or("", |(tab, _)| *tab);
        }
        apply(window, cx);
    });
    let ext = ext(cx);
    ext.set_page_bars(window, cx, "one", PageBars::new().status_bar(tabs));
}

#[gpui::test]
fn a_page_can_change_its_tabs_from_the_callbacks(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    cx.set_global(State {
        ids: vec![("a", "Alpha"), ("b", "Bravo"), ("c", "Charlie")],
        selected: "a",
    });
    open(window, cx, "one");
    window
        .update(cx, |_, window, cx| apply(window, cx))
        .unwrap();
    draw(window, cx);
    for id in ["yard-tab-a", "yard-tab-b", "yard-tab-c"] {
        bounds(&mut visual, id);
    }

    click(&mut visual, "yard-tab-c");
    draw(window, cx);
    assert_eq!(cx.read(|cx| cx.global::<State>().selected), "c");
    hover(window, &mut visual, cx, "yard-tab-b");
    click(&mut visual, "yard-tab-close-b");
    draw(window, cx);
    absent(&mut visual, &["yard-tab-b", "yard-tab-close-b"]);
    let a = bounds(&mut visual, "yard-tab-a");
    let c = bounds(&mut visual, "yard-tab-c");
    assert!(a.right() <= c.left());
    status_zone(&mut visual);
}

#[gpui::test]
fn tabs_that_do_not_fit_scroll_inside_a_zone_that_stays_put(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    claim(window, cx, Tabs::new([tab("t00")]));
    let (left, right, zone) = (
        bounds(&mut visual, "yard-status-left"),
        bounds(&mut visual, "yard-status-right"),
        status_zone(&mut visual),
    );

    set_bars(
        window,
        cx,
        "one",
        PageBars::new().status_bar(recording(Tabs::new(MANY.map(tab)).selected("t00"))),
    );
    // The tabs scroll first: the groups and the zone do not move.
    assert_eq!(bounds(&mut visual, "yard-status-left"), left);
    assert_eq!(bounds(&mut visual, "yard-status-right"), right);
    assert_eq!(status_zone(&mut visual), zone);
    let first = bounds(&mut visual, "yard-tab-t00");
    let last = bounds(&mut visual, "yard-tab-t29");
    assert!(
        last.right() > zone.right(),
        "the last tab is past the zone's end"
    );
    assert_eq!(zone.intersect(&last).size.width, px(0.));

    visual.simulate_event(ScrollEvent {
        position: zone.center(),
        delta: ScrollDelta::Pixels(point(px(-5000.), px(0.))),
        ..Default::default()
    });
    draw(window, cx);
    let scrolled_first = bounds(&mut visual, "yard-tab-t00");
    let scrolled_last = bounds(&mut visual, "yard-tab-t29");
    assert!(scrolled_first.left() < first.left(), "the tab list moved");
    assert!(
        scrolled_first.right() <= zone.left(),
        "the first tab scrolled out"
    );
    assert!(
        scrolled_last.right() <= zone.right() + px(0.5),
        "the end of the list came into view"
    );
    assert!(zone.intersect(&scrolled_last).size.width > px(0.));
    assert_eq!(status_zone(&mut visual), zone);
    assert_eq!(bounds(&mut visual, "yard-status-left"), left);
    assert_eq!(bounds(&mut visual, "yard-status-right"), right);

    // A tab that is scrolled into view can be clicked.
    click(&mut visual, "yard-tab-t29");
    assert_eq!(calls(cx).selected, ["t29"]);
}

#[derive(Default)]
struct TabWindowCalls(Vec<(&'static str, gpui::WindowId, Vec<String>)>);
impl Global for TabWindowCalls {}

#[gpui::test]
fn tab_callbacks_read_the_clicked_windows_page_stack_while_another_window_is_active(
    cx: &mut TestAppContext,
) {
    let (app, first) = app(cx, pages);
    let mut one = app.visual(cx);
    let second = second_window(first, &mut one, cx);
    let mut two = VisualTestContext::from_window(second, cx);
    open(first, cx, "three");
    claim(
        first,
        cx,
        Tabs::new([closable("scope", "Scope")])
            .on_select(|_, window, cx| {
                let stack = open_pages(window, cx);
                cx.default_global::<TabWindowCalls>().0.push((
                    "select",
                    window.window_handle().window_id(),
                    stack,
                ));
            })
            .on_close(|_, window, cx| {
                let stack = open_pages(window, cx);
                cx.default_global::<TabWindowCalls>().0.push((
                    "close",
                    window.window_handle().window_id(),
                    stack,
                ));
            }),
    );
    open(second, cx, "two");
    two.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert!(two.update(|window, _| window.is_window_active()));
    assert!(!one.update(|window, _| window.is_window_active()));
    assert_eq!(two.update(|window, cx| open_pages(window, cx)), ["two"]);

    click(&mut one, "yard-tab-scope");
    hover(first, &mut one, cx, "yard-tab-scope");
    click(&mut one, "yard-tab-close-scope");
    assert_eq!(
        cx.read(|cx| cx.global::<TabWindowCalls>().0.clone()),
        [
            (
                "select",
                first.window_id(),
                vec!["three".to_owned(), "one".to_owned()]
            ),
            (
                "close",
                first.window_id(),
                vec!["three".to_owned(), "one".to_owned()]
            ),
        ]
    );
}
