#![cfg(any(target_os = "macos", target_os = "linux", target_os = "freebsd"))]

yard_log_capture::install_before_main!();

use gpui::{MouseButton, ParentElement, Styled, TestAppContext, div, point, px};
use std::panic::AssertUnwindSafe;
use yard_ui::{TitleBar, v_flex};

struct Page;

impl gpui::Render for Page {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        v_flex()
            .size_full()
            .child(TitleBar::new("title-bar").left(div().child("title")))
            .child(div().flex_1())
    }
}

#[gpui::test]
fn a_move_after_the_button_is_released_does_not_move_the_window(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (_page, cx) = cx.add_window_view(|_, _| Page);
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let start = point(px(300.), px(17.));
    yard_log_capture::capture_trace(|trace| {
        cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        cx.simulate_mouse_up(start, MouseButton::Left, Default::default());
        // GPUI's test window would panic here if the move started.
        cx.simulate_mouse_move(point(px(320.), px(30.)), None, Default::default());

        let groups = trace.groups();
        assert!(
            !groups
                .iter()
                .any(|group| group.fields.get("action").map(String::as_str) == Some("move")),
            "{groups:?}"
        );
    });
}

#[gpui::test]
fn a_release_outside_the_bar_then_a_hover_does_not_move_the_window(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (_page, cx) = cx.add_window_view(|_, _| Page);
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let start = point(px(300.), px(17.));
    let outside = point(px(300.), px(200.));
    yard_log_capture::capture_trace(|trace| {
        cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        cx.simulate_mouse_up(outside, MouseButton::Left, Default::default());
        // GPUI's test window panics here if hovering back starts a move.
        let moved = std::panic::catch_unwind(AssertUnwindSafe(|| {
            cx.simulate_mouse_move(point(px(320.), px(17.)), None, Default::default());
        }))
        .is_err();

        let groups = trace.groups();
        assert!(
            !moved
                && !groups
                    .iter()
                    .any(|group| group.fields.get("action").map(String::as_str) == Some("move")),
            "hovering back after an outside release must not move the window: {groups:?}"
        );
    });
}

#[gpui::test]
fn dragging_the_title_bar_moves_the_window(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (_page, cx) = cx.add_window_view(|_, _| Page);
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    // A point of the bar away from its items.
    let start = point(px(300.), px(17.));
    yard_log_capture::capture_trace(|trace| {
        std::panic::set_hook(Box::new(|_| {}));
        cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let moved = std::panic::catch_unwind(AssertUnwindSafe(|| {
            cx.simulate_mouse_move(
                point(px(320.), px(30.)),
                MouseButton::Left,
                Default::default(),
            );
        }))
        .is_err();
        let _ = std::panic::take_hook();

        let groups = trace.groups();
        let lines = trace.lines();
        // GPUI's test window panics in `start_window_move`, after the action has
        // logged.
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
    });
}
