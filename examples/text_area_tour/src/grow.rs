//! A growing message composer and unlimited notes in the shared tour card.

use gpui::{
    AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Render, Styled, Subscription, Window, div, rems,
};
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Headline, HeadlineSize, SectionHeader, Space, StatusLine,
    TextArea, TextField, TextInputEvent, v_flex,
};

pub(crate) struct GrowCard {
    message: Entity<TextArea>,
    notes: Entity<TextArea>,
    narrow: bool,
    rows: usize,
    _events: Subscription,
}

impl GrowCard {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| {
            TextArea::new(window, cx)
                .label("Message")
                .placeholder("Write a message…")
                .auto_height(1, Some(6))
        });
        let notes = cx.new(|cx| {
            TextArea::new(window, cx)
                .label("Notes (no limit)")
                .auto_height(2, None)
        });
        let events = cx.subscribe(&message, |_, message, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Confirmed) {
                let _group = tracing::info_span!("text-area-tour-send").entered();
                message.update(cx, |area, cx| area.set_text("", cx));
            }
            cx.notify();
        });
        Self {
            message,
            notes,
            narrow: false,
            rows: 1,
            _events: events,
        }
    }
}

impl Render for GrowCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let send = self.message.clone();
        let fill = self.message.clone();
        let narrow = cx.entity();
        let wide = cx.entity();
        let status_card = cx.weak_entity();
        let status = format!(
            "Rows: {}{}",
            self.rows.clamp(1, 6),
            if self.rows > 6 { ", scrolling" } else { "" }
        );
        Card::new()
            .max_w(rems(if self.narrow { 24. } else { 36. }))
            .debug_selector(|| "text-area-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "text-area-tour-title".into())
                    .child(Headline::new("Text area").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "text-area-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Message")
                            .debug_selector("text-area-tour-group-0-heading"),
                    )
                    .child(
                        // The enclosing div supplies the post-layout hook; the field
                        // frame keeps its public API and owns the editor padding.
                        div()
                            .on_children_prepainted(move |_, window, cx| {
                                let _ = status_card.update(cx, |this, cx| {
                                    let rows = this.message.read(cx).visual_row_count().max(1);
                                    if this.rows != rows {
                                        this.rows = rows;
                                        let card = cx.weak_entity();
                                        window.defer(cx, move |_, cx| {
                                            let _ = card.update(cx, |_, cx| cx.notify());
                                        });
                                    }
                                });
                            })
                            .child(CardScroll::focus_target(
                                TextField::frame(
                                    self.message.focus_handle(cx).is_focused(window),
                                    cx,
                                )
                                .debug_selector(|| "text-area-tour-grow-message-frame".into())
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        this.message.focus_handle(cx).focus(window, cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(self.message.clone()),
                            )),
                    )
                    .child(
                        ActionRow::new().child(
                            div()
                                .debug_selector(|| "text-area-tour-grow-send".into())
                                .child(CardScroll::focus_target(
                                    Button::new("send", "Send").on_click(move |_, cx| {
                                        let _group =
                                            tracing::info_span!("text-area-tour-send").entered();
                                        send.update(cx, |area, cx| area.set_text("", cx));
                                    }),
                                )),
                        ),
                    )
                    .child(
                        ActionRow::new()
                            .child(
                                div()
                                    .debug_selector(|| "text-area-tour-grow-fill-10".into())
                                    .child(CardScroll::focus_target(
                                        Button::new("fill-10", "Fill 10 lines").on_click(
                                            move |_, cx| {
                                                let _group =
                                                    tracing::info_span!("text-area-tour-fill")
                                                        .entered();
                                                let text = (1..=10)
                                                    .map(|n| format!("Line {n}"))
                                                    .collect::<Vec<_>>()
                                                    .join("\n");
                                                fill.update(cx, |area, cx| area.set_text(text, cx));
                                            },
                                        ),
                                    )),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "text-area-tour-grow-narrow".into())
                                    .child(CardScroll::focus_target(
                                        Button::new("narrow", "Narrow").on_click(move |_, cx| {
                                            narrow.update(cx, |this, cx| {
                                                let _group = tracing::info_span!(
                                                    "text-area-tour-width",
                                                    narrow = true
                                                )
                                                .entered();
                                                this.narrow = true;
                                                cx.notify();
                                            });
                                        }),
                                    )),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "text-area-tour-grow-wide".into())
                                    .child(CardScroll::focus_target(
                                        Button::new("wide", "Wide").on_click(move |_, cx| {
                                            wide.update(cx, |this, cx| {
                                                let _group = tracing::info_span!(
                                                    "text-area-tour-width",
                                                    narrow = false
                                                )
                                                .entered();
                                                this.narrow = false;
                                                cx.notify();
                                            });
                                        }),
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .debug_selector(|| "text-area-tour-group-0-status".into())
                            .child(StatusLine::new(status)),
                    ),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "text-area-tour-group-1".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Notes (no limit)")
                            .debug_selector("text-area-tour-group-1-heading"),
                    )
                    .child(CardScroll::focus_target(
                        TextField::frame(self.notes.focus_handle(cx).is_focused(window), cx)
                            .debug_selector(|| "text-area-tour-grow-notes-frame".into())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.notes.focus_handle(cx).focus(window, cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .child(self.notes.clone()),
                    )),
            ))
    }
}
