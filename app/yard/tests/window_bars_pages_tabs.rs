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
    set_bars(window, cx, "one", PageBars::new().title_bar(tabs));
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
    let zone = title_zone(&mut visual);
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
        PageBars::new().title_bar(Tabs::new(four()).selected("c")),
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
        PageBars::new().title_bar(Tabs::new(four())),
    );
    assert_ne!(tab_paint(&mut visual, "yard-tab-b"), b_when_b);
    assert_ne!(tab_paint(&mut visual, "yard-tab-c"), c_when_c);
}

#[gpui::test]
fn clicking_a_tab_calls_on_select_with_its_id_in_either_bar(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    set_bars(
        window,
        cx,
        "one",
        PageBars::new()
            .title_bar(recording(
                Tabs::new([
                    Tab::new("a", "Alpha"),
                    closable("b", "Bravo"),
                    Tab::new("c", "Charlie"),
                ])
                .selected("a"),
            ))
            .status_bar(recording(
                Tabs::new([Tab::new("s1", "First"), Tab::new("s2", "Second")]).selected("s1"),
            )),
    );
    click(&mut visual, "yard-tab-c");
    click(&mut visual, "yard-tab-b");
    click(&mut visual, "yard-tab-a");
    click(&mut visual, "yard-tab-s2");
    let calls = calls(cx);
    assert_eq!(calls.selected, ["c", "b", "a", "s2"]);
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
    ext.set_page_bars(window, cx, "one", PageBars::new().title_bar(tabs));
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
    title_zone(&mut visual);
}

#[gpui::test]
fn tabs_that_do_not_fit_scroll_inside_a_zone_that_stays_put(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    claim(window, cx, Tabs::new([tab("t00")]));
    let (left, right, zone) = (
        bounds(&mut visual, "yard-title-left"),
        bounds(&mut visual, "yard-title-right"),
        title_zone(&mut visual),
    );

    set_bars(
        window,
        cx,
        "one",
        PageBars::new().title_bar(recording(Tabs::new(MANY.map(tab)).selected("t00"))),
    );
    // The tabs scroll first: the groups and the zone do not move.
    assert_eq!(bounds(&mut visual, "yard-title-left"), left);
    assert_eq!(bounds(&mut visual, "yard-title-right"), right);
    assert_eq!(title_zone(&mut visual), zone);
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
    assert_eq!(title_zone(&mut visual), zone);
    assert_eq!(bounds(&mut visual, "yard-title-left"), left);
    assert_eq!(bounds(&mut visual, "yard-title-right"), right);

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
                let stack = open_pages(cx);
                cx.default_global::<TabWindowCalls>().0.push((
                    "select",
                    window.window_handle().window_id(),
                    stack,
                ));
            })
            .on_close(|_, window, cx| {
                let stack = open_pages(cx);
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
    assert_eq!(cx.read(open_pages), ["two"]);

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

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[gpui::test]
fn pressing_and_dragging_a_joined_title_tab_does_not_move_the_window(cx: &mut TestAppContext) {
    use gpui::MouseButton;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_app::Meet;
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = large_app(cx, both_open().title_bar(Meet::Joined), pages);
        let mut visual = app.visual(cx);
        claim(
            app.window().into(),
            cx,
            recording(Tabs::new([Tab::new("caption", "Caption tab")])),
        );
        click(&mut visual, "yard-tab-caption");
        assert_eq!(calls(cx).selected, ["caption"]);
        let from = bounds(&mut visual, "yard-tab-caption").center();
        let mark = trace.groups().len();
        visual.simulate_mouse_move(from, None, Default::default());
        visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
        app.draw(cx);
        let result = catch_unwind(AssertUnwindSafe(|| {
            visual.simulate_mouse_move(
                point(from.x + px(8.), from.y),
                MouseButton::Left,
                Default::default(),
            );
        }));
        let moves: Vec<_> = trace.groups()[mark..]
            .iter()
            .filter(|group| {
                group.name == "window-control"
                    && group
                        .fields
                        .get("action")
                        .is_some_and(|action| action == "move")
            })
            .cloned()
            .collect();
        assert!(
            moves.is_empty() && result.is_ok(),
            "a title tab started a window move: {moves:?}"
        );
        visual.simulate_mouse_up(from, MouseButton::Left, Default::default());
    });
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[gpui::test]
fn double_clicking_a_joined_title_tab_does_not_maximize(cx: &mut TestAppContext) {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_app::Meet;
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = large_app(cx, both_open().title_bar(Meet::Joined), pages);
        let mut visual = app.visual(cx);
        claim(
            app.window().into(),
            cx,
            recording(Tabs::new([Tab::new("caption", "Caption tab")])),
        );
        let at = bounds(&mut visual, "yard-tab-caption").center();
        visual.simulate_mouse_move(at, None, Default::default());
        let mark = trace.groups().len();
        let result = catch_unwind(AssertUnwindSafe(|| double_click(&mut visual, at)));
        let maximizes: Vec<_> = trace.groups()[mark..]
            .iter()
            .filter(|group| {
                group.name == "window-control"
                    && group
                        .fields
                        .get("action")
                        .is_some_and(|action| action == "maximize")
            })
            .cloned()
            .collect();
        assert!(
            maximizes.is_empty() && result.is_ok(),
            "a title tab maximized the window: {maximizes:?}"
        );
        assert!(!visual.update(|window, _| window.is_maximized()));
        assert!(!calls(cx).selected.is_empty());
    });
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn blank_caption_in_the_claim(
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
) -> gpui::Point<Pixels> {
    claim(
        window,
        cx,
        recording(Tabs::new([tab("a"), tab("b"), tab("c")])),
    );
    let zone = title_zone(visual);
    let last = bounds(visual, "yard-tab-c");
    assert!(
        zone.right() - last.right() > px(100.),
        "the tabs leave a wide blank area"
    );
    let blank = point((last.right() + zone.right()) / 2., last.center().y);
    assert!(zone.contains(&blank) && !last.contains(&blank));
    blank
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[gpui::test]
fn dragging_blank_space_after_title_tabs_reaches_the_window_move(cx: &mut TestAppContext) {
    use gpui::MouseButton;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_app::Meet;
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = large_app(cx, both_open().title_bar(Meet::Joined), pages);
        let mut visual = app.visual(cx);
        let from = blank_caption_in_the_claim(&mut visual, cx, app.window().into());
        visual.simulate_mouse_move(from, None, Default::default());
        visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
        app.draw(cx);
        let result = catch_unwind(AssertUnwindSafe(|| {
            visual.simulate_mouse_move(
                point(from.x + px(8.), from.y),
                MouseButton::Left,
                Default::default(),
            );
        }));
        assert!(
            trace
                .groups()
                .iter()
                .any(|group| group.name == "window-control"
                    && group.fields.get("action").map(String::as_str) == Some("move")),
            "blank space in the claimed title zone should start a window move"
        );
        assert!(
            result.is_err(),
            "the drag reached the headless platform's native boundary"
        );
        assert!(calls(cx).selected.is_empty());
    });
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn double_clicking_blank_space_after_title_tabs_maximizes(cx: &mut TestAppContext) {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_app::Meet;
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = large_app(cx, both_open().title_bar(Meet::Joined), pages);
        let mut visual = app.visual(cx);
        let at = blank_caption_in_the_claim(&mut visual, cx, app.window().into());
        visual.simulate_mouse_move(at, None, Default::default());
        let result = catch_unwind(AssertUnwindSafe(|| double_click(&mut visual, at)));
        assert!(
            trace
                .groups()
                .iter()
                .any(|group| group.name == "window-control"
                    && group.fields.get("action").map(String::as_str) == Some("maximize")),
            "blank space in the claimed title zone should maximize"
        );
        assert!(
            result.is_err(),
            "maximize reached the headless platform's native boundary"
        );
        assert!(calls(cx).selected.is_empty());
    });
}
