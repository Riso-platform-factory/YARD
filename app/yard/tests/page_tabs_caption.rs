//! Page tabs are caption controls; blank title space keeps native behavior.
#[path = "window_bars_support/pages.rs"]
mod pages;
mod window_bars_support;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use gpui::{AnyWindowHandle, Pixels, TestAppContext, VisualTestContext, point, px};
#[cfg(any(target_os = "macos", target_os = "linux"))]
use pages::*;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use window_bars_support::*;

yard_test::install_before_main!();

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn assert_dragging_title_tab_does_not_move(cx: &mut TestAppContext, meet: yard_app::Meet) {
    use gpui::MouseButton;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = large_app(cx, both_open().title_bar(meet), pages);
        let mut visual = app.visual(cx);
        open(app.window().into(), cx, "one");
        click(&mut visual, "page-tab:one");
        assert_eq!(shown(&mut visual), Some("one"));
        let from = bounds(&mut visual, "page-tab:one").center();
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
fn pressing_and_dragging_a_joined_title_tab_does_not_move_the_window(cx: &mut TestAppContext) {
    assert_dragging_title_tab_does_not_move(cx, yard_app::Meet::Joined);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[gpui::test]
fn pressing_and_dragging_a_plain_title_tab_does_not_move_the_window(cx: &mut TestAppContext) {
    assert_dragging_title_tab_does_not_move(cx, yard_app::Meet::Plain);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn assert_double_clicking_title_tab_does_not_maximize(
    cx: &mut TestAppContext,
    meet: yard_app::Meet,
) {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = large_app(cx, both_open().title_bar(meet), pages);
        let mut visual = app.visual(cx);
        open(app.window().into(), cx, "one");
        let at = bounds(&mut visual, "page-tab:one").center();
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
        assert_eq!(shown(&mut visual), Some("one"));
    });
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[gpui::test]
fn double_clicking_a_joined_title_tab_does_not_maximize(cx: &mut TestAppContext) {
    assert_double_clicking_title_tab_does_not_maximize(cx, yard_app::Meet::Joined);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[gpui::test]
fn double_clicking_a_plain_title_tab_does_not_maximize(cx: &mut TestAppContext) {
    assert_double_clicking_title_tab_does_not_maximize(cx, yard_app::Meet::Plain);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn blank_caption_in_the_claim(
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
) -> gpui::Point<Pixels> {
    for id in ["one", "two", "three"] {
        open(window, cx, id);
    }
    let zone = bounds(visual, "page-tabs");
    let last = bounds(visual, "page-tab:three");
    assert!(
        zone.right() - last.right() > px(100.),
        "the tabs leave a wide blank area"
    );
    let blank = point((last.right() + zone.right()) / 2., last.center().y);
    assert!(zone.contains(&blank) && !last.contains(&blank));
    blank
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn assert_dragging_blank_space_after_title_tabs_moves(
    cx: &mut TestAppContext,
    meet: yard_app::Meet,
) {
    use gpui::MouseButton;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = large_app(cx, both_open().title_bar(meet), pages);
        let mut visual = app.visual(cx);
        let from = blank_caption_in_the_claim(&mut visual, cx, app.window().into());
        assert_eq!(shown(&mut visual), Some("three"));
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
    });
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[gpui::test]
fn dragging_blank_space_after_title_tabs_reaches_the_window_move(cx: &mut TestAppContext) {
    assert_dragging_blank_space_after_title_tabs_moves(cx, yard_app::Meet::Joined);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[gpui::test]
fn dragging_blank_space_after_plain_title_tabs_reaches_the_window_move(cx: &mut TestAppContext) {
    assert_dragging_blank_space_after_title_tabs_moves(cx, yard_app::Meet::Plain);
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
        assert_eq!(shown(&mut visual), Some("three"));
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
    });
}
