//! The text-area tour, loaded as `text_area_tour` in `cargo run -p yard dev`.
//! Without `TEXT_AREA_TOUR` it contributes nothing. With `TEXT_AREA_TOUR=1`
//! it shows a card with an editable `TextArea`, the counts of its events, a
//! read-only `TextArea`, and buttons that load 100 KB samples or clear it.
//!
//! `keys` registers `TextArea`'s default keys. It is its own extension so that
//! the dev build binds them, as `yard_app/startup` will once the part is
//! promoted.

use gpui::{
    App, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Render, Styled, Subscription, Window, div,
};
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card as TourCard, CardScroll, Headline, HeadlineSize, SectionHeader, Space,
    StatusLine, TextArea, TextField, TextInputEvent, v_flex,
};

/// The size of each sample, in bytes.
const SAMPLE_BYTES: usize = 100 * 1024;

const READ_ONLY_SAMPLE: &str = "This area is read-only.\n\
You can select, copy, and scroll this text,\n\
but typing, pasting, and cutting change nothing.\n\
\n\
A long line wraps at the area's width instead of scrolling sideways, so all of it stays readable however narrow the window is.";

pub fn init(cx: &mut App, ext: &Extension) {
    let owner = ext.clone();
    crate::tour_page::register(
        cx,
        ext,
        "text_area_tour",
        "Text area",
        "TEXT_AREA_TOUR",
        &["1", "grow", "complete"],
        move |selected_case, _window, cx| {
            let _ext = &owner;

            let _group = tracing::info_span!("text-area-tour-init").entered();
            let view: gpui::AnyView = {
                if selected_case == "complete" {
                    let card =
                        cx.new(|cx| crate::complete::CompleteCard::new(owner.clone(), _window, cx));
                    cx.new(|_| CardScroll::new(card).with_title(|_| "Text area".into()))
                        .into()
                } else if selected_case == "grow" {
                    let card = cx.new(|cx| crate::grow::GrowCard::new(_window, cx));
                    cx.new(|_| CardScroll::new(card).with_title(|_| "Text area".into()))
                        .into()
                } else {
                    let card = cx.new(|cx| Card::new(_window, cx));
                    cx.new(|_| CardScroll::new(card).with_title(|_| "Text area".into()))
                        .into()
                }
            };

            tracing::debug!("placed the text area tour card");
            Some(view)
        },
    );
}

/// Many short lines, about 100 KB.
fn lines_sample() -> String {
    let mut text = String::with_capacity(SAMPLE_BYTES + 64);
    let mut line = 1;
    while text.len() < SAMPLE_BYTES {
        text.push_str(&format!(
            "Line {line}: the quick brown fox jumps over the lazy dog.\n"
        ));
        line += 1;
    }
    text
}

/// One paragraph without a line break, about 100 KB.
fn paragraph_sample() -> String {
    let sentence = "The quick brown fox jumps over the lazy dog, then runs on. ";
    sentence.repeat(SAMPLE_BYTES / sentence.len() + 1)
}

struct Card {
    notes: Entity<TextArea>,
    reader: Entity<TextArea>,
    changed: usize,
    confirmed: usize,
    _events: Subscription,
}

impl Card {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let notes = cx.new(|cx| {
            TextArea::new(window, cx)
                .label("Notes")
                .placeholder("Write something…")
                .rows(6)
        });
        let reader = cx.new(|cx| {
            let mut reader = TextArea::new(window, cx)
                .label("Read-only sample")
                .rows(4)
                .read_only(true);
            reader.set_text(READ_ONLY_SAMPLE, cx);
            reader
        });
        let events = cx.subscribe(&notes, |card, _, event: &TextInputEvent, cx| {
            match event {
                TextInputEvent::Changed => card.changed += 1,
                TextInputEvent::Confirmed => {
                    card.confirmed += 1;
                    let _group = tracing::info_span!("text-area-tour-confirmed").entered();
                    tracing::debug!(count = card.confirmed, "confirmed");
                }
            }
            cx.notify();
        });
        Self {
            notes,
            reader,
            changed: 0,
            confirmed: 0,
            _events: events,
        }
    }
}

/// Puts `text` into the notes area, logging only its size.
fn load(notes: &Entity<TextArea>, sample: &'static str, text: String, cx: &mut App) {
    let _group = tracing::info_span!("text-area-tour-load", sample).entered();
    tracing::debug!(text_len = text.len(), "loading");
    notes.update(cx, |notes, cx| notes.set_text(text, cx));
}

impl Render for Card {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (lines, paragraph, clear) =
            (self.notes.clone(), self.notes.clone(), self.notes.clone());
        TourCard::new()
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
                        SectionHeader::new("Notes")
                            .debug_selector("text-area-tour-group-0-heading"),
                    )
                    .child(CardScroll::focus_target(
                        TextField::frame(self.notes.focus_handle(cx).is_focused(window), cx)
                            .debug_selector(|| "text-area-tour-notes-frame".into())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.notes.focus_handle(cx).focus(window, cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .child(self.notes.clone()),
                    ))
                    .child(
                        ActionRow::new()
                            .child(CardScroll::focus_target(
                                Button::new("load-lines", "Load 100 KB (lines)").on_click(
                                    move |_, cx| load(&lines, "lines", lines_sample(), cx),
                                ),
                            ))
                            .child(CardScroll::focus_target(
                                Button::new("load-paragraph", "Load 100 KB (paragraph)").on_click(
                                    move |_, cx| {
                                        load(&paragraph, "paragraph", paragraph_sample(), cx)
                                    },
                                ),
                            ))
                            .child(CardScroll::focus_target(
                                Button::new("clear", "Clear").on_click(move |_, cx| {
                                    let _group =
                                        tracing::info_span!("text-area-tour-clear").entered();
                                    clear.update(cx, |notes, cx| notes.set_text("", cx));
                                    tracing::debug!("cleared");
                                }),
                            )),
                    )
                    .child(
                        div()
                            .debug_selector(|| "text-area-tour-group-0-status".into())
                            .child(StatusLine::new(format!(
                                "Changed: {} · Confirmed: {}",
                                self.changed, self.confirmed
                            ))),
                    ),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "text-area-tour-group-1".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Read-only sample")
                            .debug_selector("text-area-tour-group-1-heading"),
                    )
                    .child(CardScroll::focus_target(
                        TextField::frame(self.reader.focus_handle(cx).is_focused(window), cx)
                            .debug_selector(|| "text-area-tour-reader-frame".into())
                            .child(self.reader.clone()),
                    )),
            ))
    }
}
