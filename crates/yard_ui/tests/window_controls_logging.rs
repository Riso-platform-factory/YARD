yard_log_capture::install_before_main!();

use gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, ParentElement, Pixels, PlatformInput,
    Point, ResizeEdge, Styled, TestAppContext, point, px,
};
use std::panic::AssertUnwindSafe;
use tracing::Level;
use yard_ui::{
    WindowButtons, WindowControlAction, WindowsWindowButtons, client_decorations,
    default_button_layout, h_flex, v_flex,
};

struct Page;

impl gpui::Render for Page {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        client_decorations(
            v_flex()
                .size_full()
                .child(WindowButtons::new("buttons", default_button_layout().right))
                .child(
                    h_flex()
                        .w(px(200.))
                        .justify_end()
                        .child(WindowsWindowButtons::new("windows-buttons")),
                )
                .child(
                    h_flex()
                        .w(px(200.))
                        .justify_end()
                        .child(WindowsWindowButtons::new("preview-buttons").preview()),
                ),
            window,
            cx,
        )
    }
}

#[gpui::test]
fn a_draw_traces_and_each_action_logs_in_its_group(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (_page, cx) = cx.add_window_view(|_, _| Page);

    yard_log_capture::capture_trace(|trace| {
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let lines = trace.lines();
        assert!(
            lines.iter().any(|line| {
                line.group.is_none()
                    && line.level == Level::TRACE
                    && line.target == "yard_ui::window_controls"
                    && line.message == "rendering window buttons"
                    && line.fields.get("buttons").map(String::as_str) == Some("3")
                    && line.fields.get("maximized").map(String::as_str) == Some("false")
            }),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|line| {
                line.group.is_none()
                    && line.level == Level::TRACE
                    && line.target == "yard_ui::window_controls"
                    && line.message == "rendering windows caption buttons"
                    && line.fields.get("maximized").map(String::as_str) == Some("false")
                    && line.fields.get("preview").map(String::as_str) == Some("false")
            }),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|line| {
                line.group.is_none()
                    && line.level == Level::TRACE
                    && line.target == "yard_ui::window_controls"
                    && line.message == "rendering windows caption buttons"
                    && line.fields.get("maximized").map(String::as_str) == Some("false")
                    && line.fields.get("preview").map(String::as_str) == Some("true")
            }),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|line| {
                line.group.is_none()
                    && line.level == Level::TRACE
                    && line.target == "yard_ui::client_decorations"
                    && line.message.contains("rendering client decorations")
            }),
            "{lines:?}"
        );
        assert!(
            lines.iter().all(|line| line.level == Level::TRACE),
            "a draw logs only at trace: {lines:?}"
        );
    });

    // GPUI's test window does not implement minimizing, zooming, moving, or
    // the window menu: it panics when the action reaches it, after the action
    // has logged.
    let cases = [
        (WindowControlAction::Minimize, "minimizing", true),
        (WindowControlAction::Maximize, "maximizing", true),
        (WindowControlAction::Restore, "restoring", true),
        (WindowControlAction::Move, "move started", true),
        (
            WindowControlAction::Menu(point(px(40.), px(10.))),
            "window menu opened",
            true,
        ),
        (
            WindowControlAction::Resize(ResizeEdge::BottomRight),
            "resize started",
            false,
        ),
    ];
    for (action, message, reaches_unimplemented) in cases {
        yard_log_capture::capture_trace(|trace| {
            std::panic::set_hook(Box::new(|_| {}));
            let reached = cx.update(|window, _| {
                std::panic::catch_unwind(AssertUnwindSafe(|| action.perform(window))).is_err()
            });
            let _ = std::panic::take_hook();
            assert_eq!(reached, reaches_unimplemented, "{action:?}");
            let groups = trace.groups();
            assert_eq!(groups.len(), 1, "{action:?}: {groups:?}");
            let group = &groups[0];
            assert_eq!(group.level, Level::INFO, "{action:?}");
            assert_eq!(group.name, "window-control", "{action:?}");
            assert_eq!(
                group.fields.get("action").map(String::as_str),
                Some(action.name()),
                "{action:?}: {group:?}"
            );
            let lines = trace.lines();
            assert_eq!(lines.len(), 1, "{action:?}: {lines:?}");
            assert_eq!(lines[0].group, Some(group.id), "{action:?}: {lines:?}");
            assert_eq!(lines[0].level, Level::DEBUG, "{action:?}: {lines:?}");
            assert_eq!(
                lines[0].target, "yard_ui::window_controls",
                "{action:?}: {lines:?}"
            );
            assert!(lines[0].message.contains(message), "{action:?}: {lines:?}");
            if let WindowControlAction::Resize(_) = action {
                assert_eq!(
                    lines[0].fields.get("edge").map(String::as_str),
                    Some("BottomRight"),
                    "{lines:?}"
                );
            }
            if let WindowControlAction::Menu(_) = action {
                assert_eq!(
                    lines[0].fields.get("x").map(String::as_str),
                    Some("40.0"),
                    "{lines:?}"
                );
                assert_eq!(
                    lines[0].fields.get("y").map(String::as_str),
                    Some("10.0"),
                    "{lines:?}"
                );
            }
        });
    }

    // An action that Windows does itself logs only, in the same group.
    yard_log_capture::capture_trace(|trace| {
        WindowControlAction::Maximize.leave_to_system();
        let groups = trace.groups();
        assert_eq!(groups.len(), 1, "{groups:?}");
        assert_eq!(groups[0].level, Level::INFO);
        assert_eq!(groups[0].name, "window-control");
        assert_eq!(
            groups[0].fields.get("action").map(String::as_str),
            Some("maximize")
        );
        let lines = trace.lines();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0].group, Some(groups[0].id));
        assert_eq!(lines[0].level, Level::DEBUG);
        assert_eq!(lines[0].target, "yard_ui::window_controls");
        assert_eq!(lines[0].message, "left to the system");
    });

    // The Windows buttons end the 200 px row below the Linux buttons: 36 px
    // each, 32 px high, from y = 20. A click logs its action, and no element
    // stops the press or the release: GPUI on Windows hands the system the
    // caption button's action only then.
    for (x, action) in [(110., "minimize"), (146., "maximize"), (182., "close")] {
        let position = point(px(x), px(36.));
        yard_log_capture::capture_trace(|trace| {
            let propagated = cx.update(|window, cx| {
                let down = window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position,
                        modifiers: Modifiers::default(),
                        click_count: 1,
                        first_mouse: false,
                    }),
                    cx,
                );
                let up = window.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position,
                        modifiers: Modifiers::default(),
                        click_count: 1,
                    }),
                    cx,
                );
                (down.propagate, up.propagate)
            });
            assert_eq!(propagated, (true, true), "{action}");
            let groups = trace.groups();
            let group = groups
                .iter()
                .find(|g| {
                    g.level == Level::INFO
                        && g.name == "window-control"
                        && g.fields.get("action").map(String::as_str) == Some(action)
                })
                .unwrap_or_else(|| panic!("{action}: {groups:?}"));
            assert!(
                trace.lines_in(group).iter().any(|line| {
                    line.level == Level::DEBUG
                        && line.target == "yard_ui::window_controls"
                        && line.message == "left to the system"
                }),
                "{action}: {:?}",
                trace.lines()
            );
        });
    }

    // Windows acts only on a left release over a caption button, so a
    // right click logs nothing, even one that ends a left press on close;
    // and a preview, 32 px lower, logs nothing at all.
    let close = point(px(182.), px(36.));
    let preview_close = point(px(182.), px(68.));
    let sequences: [&[(MouseButton, bool, Point<Pixels>)]; 3] = [
        &[
            (MouseButton::Right, true, close),
            (MouseButton::Right, false, close),
        ],
        &[
            (MouseButton::Left, true, close),
            (MouseButton::Right, true, close),
            (MouseButton::Right, false, close),
            (MouseButton::Left, false, close),
        ],
        &[
            (MouseButton::Left, true, preview_close),
            (MouseButton::Left, false, preview_close),
        ],
    ];
    for sequence in sequences {
        yard_log_capture::capture_trace(|trace| {
            cx.update(|window, cx| {
                for &(button, down, position) in sequence {
                    let input = if down {
                        PlatformInput::MouseDown(MouseDownEvent {
                            button,
                            position,
                            modifiers: Modifiers::default(),
                            click_count: 1,
                            first_mouse: false,
                        })
                    } else {
                        PlatformInput::MouseUp(MouseUpEvent {
                            button,
                            position,
                            modifiers: Modifiers::default(),
                            click_count: 1,
                        })
                    };
                    window.dispatch_event(input, cx);
                }
            });
            let groups = trace.groups();
            assert!(
                !groups
                    .iter()
                    .any(|group| group.name.contains("window-control")),
                "{sequence:?}: {groups:?} {:?}",
                trace.lines()
            );
        });
    }

    // The buttons sit at the top left: 12 px of padding, then 20 px buttons
    // 12 px apart, so close is centred at (86, 10).
    yard_log_capture::capture_trace(|trace| {
        cx.simulate_click(point(px(86.), px(10.)), gpui::Modifiers::default());
        let groups = trace.groups();
        let close_group = groups
            .iter()
            .find(|g| {
                g.level == Level::INFO
                    && g.name == "window-control"
                    && g.fields.get("action").map(String::as_str) == Some("close")
            })
            .unwrap_or_else(|| panic!("clicking close opens its group: {groups:?}"));
        assert!(
            trace.lines_in(close_group).iter().any(|line| {
                line.level == Level::DEBUG
                    && line.target == "yard_ui::window_controls"
                    && line.message == "closing"
            }),
            "{:?}",
            trace.lines()
        );
    });
}
