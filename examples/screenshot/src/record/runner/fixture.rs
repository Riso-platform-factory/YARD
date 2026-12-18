//! Input fixture; fixed geometry measures scale and pointer placement.
use gpui::{prelude::*, *};
use std::time::Duration;
use yard_ui::{Headline, HeadlineSize, Label, Space, TextInput};

pub fn init(cx: &mut App, ext: &yard_shell::Extension) {
    ext.register(cx, "recorder_fixture.card", &[], |_, _, window, cx| {
        cx.new(|cx| Fixture {
            clicks: 0,
            button: "none",
            hover: false,
            key: false,
            delayed: 0,
            animated: std::env::var("YARD_RECORD_CASE").as_deref() == Ok("animated-inert"),
            draws: 0,
            focus: cx.focus_handle(),
            input: cx.new(|cx| TextInput::new(window, cx).label("Fixture input")),
        })
        .into()
    });
    ext.place_root(cx, "root", "recorder_fixture.card");
}
struct Fixture {
    clicks: usize,
    button: &'static str,
    hover: bool,
    key: bool,
    delayed: u8,
    animated: bool,
    draws: usize,
    focus: FocusHandle,
    input: Entity<TextInput>,
}
impl Render for Fixture {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.draws += 1;
        let palette = yard_ui::palette(cx);
        let color = |name: &str| yard_ui::color(name, cx).unwrap_or(palette.border_focused);
        let click_color = match self.button {
            "left" => color("success"),
            "right" => color("warning"),
            _ => palette.border,
        };
        div()
            .size_full()
            .relative()
            .bg(palette.background)
            .text_color(palette.text)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "down" {
                    cx.stop_propagation();
                    this.key = true;
                    cx.notify();
                }
            }))
            .child(
                yard_ui::Card::new()
                    .p(Space::S16.rems(cx))
                    .gap(Space::S12.rems(cx))
                    .child(Headline::new("Recorder input fixture").size(HeadlineSize::Small))
                    .child(
                        div()
                            .id("click")
                            .debug_selector(|| "fixture-click-button".into())
                            .w_full()
                            .h(Space::S48.rems(cx))
                            .bg(click_color)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _, _, cx| cx.stop_propagation()),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(|_, _, _, cx| cx.stop_propagation()),
                            )
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.focus(&this.focus, cx);
                                    cx.stop_propagation();
                                    this.clicks += 1;
                                    this.button = "left";
                                    cx.notify();
                                }),
                            )
                            .on_mouse_up(
                                MouseButton::Right,
                                cx.listener(|this, _, window, cx| {
                                    window.focus(&this.focus, cx);
                                    cx.stop_propagation();
                                    this.clicks += 1;
                                    this.button = "right";
                                    cx.notify();
                                }),
                            )
                            .child(Label::new(format!(
                                "Clicks: {} ({})",
                                self.clicks, self.button
                            ))),
                    )
                    .child(
                        div()
                            .id("hover")
                            .debug_selector(|| "fixture-hover-target".into())
                            .w_full()
                            .h(Space::S48.rems(cx))
                            .bg(if self.hover {
                                color("info")
                            } else {
                                palette.border
                            })
                            .on_hover(cx.listener(|this, hover, _, cx| {
                                this.hover = *hover;
                                cx.notify();
                            }))
                            .child(Label::new(if self.hover {
                                "Hover: active"
                            } else {
                                "Hover: idle"
                            })),
                    )
                    .child(
                        div()
                            .id("input")
                            .debug_selector(|| "fixture-text-input".into())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.focus(&this.input.focus_handle(cx), cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .w_full()
                            .h(Space::S48.rems(cx))
                            .child(self.input.clone()),
                    )
                    .child(
                        div()
                            .id("key")
                            .debug_selector(|| "fixture-key-target".into())
                            .w_full()
                            .h(Space::S48.rems(cx))
                            .bg(if self.key {
                                color("success")
                            } else {
                                palette.border
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    window.focus(&this.focus, cx);
                                }),
                            )
                            .child(Label::new(if self.key { "Key: down" } else { "Key: idle" })),
                    )
                    .child(
                        div()
                            .id("timer")
                            .debug_selector(|| "fixture-delayed-trigger".into())
                            .w_full()
                            .h(Space::S48.rems(cx))
                            .bg(if self.delayed == 2 {
                                color("success")
                            } else if self.delayed == 1 {
                                color("warning")
                            } else {
                                palette.border
                            })
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.focus(&this.focus, cx);
                                    cx.stop_propagation();
                                    this.delayed = 1;
                                    cx.notify();
                                    let timer =
                                        cx.background_executor().timer(Duration::from_millis(1500));
                                    cx.spawn(async move |this, cx| {
                                        timer.await;
                                        let _ = this.update(cx, |this, cx| {
                                            this.delayed = 2;
                                            cx.notify();
                                        });
                                    })
                                    .detach();
                                }),
                            )
                            .child(Label::new(match self.delayed {
                                0 => "Timer: idle",
                                1 => "Timer: pending",
                                _ => "Timer: completed",
                            })),
                    ),
            )
            .when(self.animated, |root| {
                root.child(
                    div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .w(Space::S48.rems(cx) * 3.)
                        .h(Space::S48.rems(cx))
                        .debug_selector(|| "fixture-animated-inert".into())
                        .bg(if self.draws.is_multiple_of(2) {
                            palette.background
                        } else {
                            palette.border_focused
                        })
                        .child(Label::new(format!("Frame {}", self.draws))),
                )
            })
            .child(
                div()
                    .absolute()
                    .left(px(880.)) // ui-rules: scale-1 placement marker in a geometry fixture.
                    .top(px(520.)) // ui-rules: scale-1 placement marker in a geometry fixture.
                    .w(px(60.)) // ui-rules: scale-1 placement marker in a geometry fixture.
                    .h(px(60.)) // ui-rules: scale-1 placement marker in a geometry fixture.
                    .bg(palette.border_focused),
            )
    }
}
