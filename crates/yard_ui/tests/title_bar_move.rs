#![cfg(any(target_os = "macos", target_os = "linux", target_os = "freebsd"))]

yard_log_capture::install_before_main!();

use gpui::{
    InteractiveElement, MouseButton, ParentElement, Pixels, Styled, TestAppContext,
    VisualTestContext, div, point, px,
};
use std::panic::AssertUnwindSafe;
use yard_ui::{TitleBar, v_flex};

struct Page;

fn stopping_item(selector: &'static str) -> impl gpui::IntoElement {
    div()
        .id(selector)
        .debug_selector(move || selector.into())
        .w(px(40.))
        .h_4()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

impl gpui::Render for Page {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        v_flex()
            .size_full()
            .child(
                TitleBar::new("title-bar")
                    .window_groups([Pixels::ZERO; 2])
                    .left(stopping_item("LEFT"))
                    .center(stopping_item("CENTER"))
                    .right(stopping_item("RIGHT"))
                    .left(
                        div()
                            .id("STOP-MOVE")
                            .debug_selector(|| "STOP-MOVE".into())
                            .w(px(40.))
                            .h_4()
                            .on_mouse_move(|_, _, cx| cx.stop_propagation()),
                    ),
            )
            .child(
                div()
                    .id("OUTSIDE")
                    .debug_selector(|| "OUTSIDE".into())
                    .flex_1()
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
            )
    }
}

fn open(cx: &mut TestAppContext) -> &mut VisualTestContext {
    cx.update(yard_ui::init);
    let (_page, cx) = cx.add_window_view(|_, _| Page);
    draw(cx);
    cx
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn assert_move_started(trace: &yard_log_capture::Trace, moved: bool) {
    let groups = trace.groups();
    let lines = trace.lines();
    // GPUI's test window panics in `start_window_move`, after the action has logged.
    assert!(moved, "the move reached the window: {lines:?}");
    let move_group = groups
        .iter()
        .find(|group| {
            group.level == tracing::Level::INFO
                && group.name == "window-control"
                && group.fields.get("action").map(String::as_str) == Some("move")
        })
        .unwrap_or_else(|| panic!("missing window-control action=move group: {groups:?}"));
    assert!(
        trace.lines_in(move_group).iter().any(|line| {
            line.level == tracing::Level::DEBUG
                && line.target == "yard_ui::window_controls"
                && line.message == "move started"
        }),
        "{lines:?}"
    );
}

fn assert_no_move(trace: &yard_log_capture::Trace, moved: bool, label: &str) {
    let groups = trace.groups();
    assert!(
        !moved
            && !groups
                .iter()
                .any(|group| group.fields.get("action").map(String::as_str) == Some("move")),
        "{label}: {groups:?}"
    );
}

fn drag_panics(cx: &mut VisualTestContext, to: gpui::Point<Pixels>) -> bool {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let moved = std::panic::catch_unwind(AssertUnwindSafe(|| {
        cx.simulate_mouse_move(to, MouseButton::Left, Default::default());
    }))
    .is_err();
    std::panic::set_hook(previous);
    moved
}

#[gpui::test]
fn a_move_after_the_button_is_released_does_not_move_the_window(cx: &mut TestAppContext) {
    let cx = open(cx);
    let start = point(px(300.), px(17.));
    yard_log_capture::capture_trace(|trace| {
        cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        cx.simulate_mouse_up(start, MouseButton::Left, Default::default());
        // GPUI's test window would panic here if the move started.
        cx.simulate_mouse_move(point(px(320.), px(30.)), None, Default::default());
        assert_no_move(trace, false, "move after release");
    });
}

#[gpui::test]
fn a_release_outside_the_bar_then_a_hover_does_not_move_the_window(cx: &mut TestAppContext) {
    let cx = open(cx);
    let start = point(px(300.), px(17.));
    let outside = point(px(300.), px(200.));
    yard_log_capture::capture_trace(|trace| {
        cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        draw(cx);
        cx.simulate_mouse_up(outside, MouseButton::Left, Default::default());
        let moved = std::panic::catch_unwind(AssertUnwindSafe(|| {
            cx.simulate_mouse_move(point(px(320.), px(17.)), None, Default::default());
        }))
        .is_err();
        assert_no_move(
            trace,
            moved,
            "hovering back after an outside release must not move the window",
        );
    });
}

#[gpui::test]
fn a_release_over_another_element_forgets_the_move(cx: &mut TestAppContext) {
    let cx = open(cx);
    let start = point(px(300.), px(17.));
    let outside = cx.debug_bounds("OUTSIDE").unwrap().center();
    yard_log_capture::capture_trace(|trace| {
        cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        draw(cx);
        cx.simulate_mouse_up(outside, MouseButton::Left, Default::default());
        let moved = drag_panics(cx, point(px(320.), px(17.)));
        assert_no_move(
            trace,
            moved,
            "a move after releasing over another element must not move the window",
        );
    });
}

#[gpui::test]
fn a_press_outside_the_bar_forgets_the_move(cx: &mut TestAppContext) {
    let cx = open(cx);
    let start = point(px(300.), px(17.));
    let outside = cx.debug_bounds("OUTSIDE").unwrap().center();
    yard_log_capture::capture_trace(|trace| {
        cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        draw(cx);
        cx.simulate_mouse_down(outside, MouseButton::Left, Default::default());
        draw(cx);
        let moved = drag_panics(cx, point(px(320.), px(17.)));
        assert_no_move(
            trace,
            moved,
            "a move after pressing outside the bar must not move the window",
        );
    });
}

#[gpui::test]
fn a_move_without_the_button_down_does_not_move_the_window(cx: &mut TestAppContext) {
    let cx = open(cx);
    let start = point(px(300.), px(17.));
    yard_log_capture::capture_trace(|trace| {
        cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        draw(cx);
        cx.simulate_mouse_move(point(px(310.), px(17.)), None, Default::default());
        let moved = drag_panics(cx, point(px(320.), px(17.)));
        assert_no_move(
            trace,
            moved,
            "a move without the button down must not move the window and must forget the press",
        );
    });
}

#[gpui::test]
fn a_press_on_an_item_in_each_group_does_not_move_the_window(cx: &mut TestAppContext) {
    let cx = open(cx);
    yard_log_capture::capture_trace(|trace| {
        for selector in ["LEFT", "CENTER", "RIGHT"] {
            let from = cx.debug_bounds(selector).unwrap().center();
            cx.simulate_mouse_down(from, MouseButton::Left, Default::default());
            draw(cx);
            let moved = drag_panics(cx, point(from.x + px(8.), from.y));
            assert_no_move(trace, moved, selector);
            cx.simulate_mouse_up(from, MouseButton::Left, Default::default());
        }
    });
}

#[gpui::test]
fn dragging_the_title_bar_moves_the_window(cx: &mut TestAppContext) {
    let cx = open(cx);
    let start = point(px(300.), px(17.));
    yard_log_capture::capture_trace(|trace| {
        cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        draw(cx);
        let moved = drag_panics(cx, point(px(320.), px(30.)));
        assert_move_started(trace, moved);
    });
}

#[gpui::test]
fn a_first_move_over_an_element_that_stops_moves_starts_the_window_move(cx: &mut TestAppContext) {
    let cx = open(cx);
    let start = point(px(300.), px(17.));
    let stop = cx.debug_bounds("STOP-MOVE").unwrap().center();
    yard_log_capture::capture_trace(|trace| {
        cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        draw(cx);
        let moved = drag_panics(cx, stop);
        assert_move_started(trace, moved);
    });
}
