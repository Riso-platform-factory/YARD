use super::{page, row, section, specimen};
use gpui::{
    AppContext, Context, Entity, Focusable, IntoElement, ParentElement, Render, Styled, Window,
};
use yard_ui::{Label, Space, TextArea, TextField, v_flex};

const VARIANTS: [(&str, &str, &str); 7] = [
    ("placeholder", "Placeholder", ""),
    (
        "multi-line",
        "Multi-line",
        "First line\nSecond line\nThird line",
    ),
    (
        "wrapping",
        "Wrapping",
        "Long notes wrap to fit the available space while retaining their original line breaks.",
    ),
    ("focused", "Focused", "Edit these notes"),
    (
        "selection",
        "Selection",
        "A selected line\nand a second line",
    ),
    (
        "read-only",
        "Read-only",
        "This note can be selected and copied.",
    ),
    ("disabled", "Disabled", "This note is unavailable."),
];

pub(super) struct TextAreaPage([Entity<TextArea>; VARIANTS.len()]);

impl TextAreaPage {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self(VARIANTS.map(|(id, title, value)| {
            let area = cx.new(|cx| {
                let mut area = TextArea::new(window, cx)
                    .label(title)
                    .placeholder("Enter notes")
                    .read_only(id == "read-only")
                    .disabled(id == "disabled");
                area.set_text(value, cx);
                if id == "selection" {
                    area.select_all(window, cx);
                }
                area
            });
            if id == "focused" {
                let focus = area.focus_handle(cx);
                window.defer(cx, move |window, cx| focus.focus(window, cx));
            }
            area
        }))
    }
}

impl Render for TextAreaPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let examples = |range: std::ops::Range<usize>| {
            row(cx).children(range.map(|index| {
                let (id, title, _) = VARIANTS[index];
                let area = self.0[index].clone();
                let focused = area.focus_handle(cx).is_focused(window);
                let width = if id == "wrapping" { 3. } else { 4. };
                specimen(
                    "text-area",
                    id,
                    v_flex()
                        .w(Space::S48.rems(cx) * width)
                        .max_w_full()
                        .gap(Space::S4.rems(cx))
                        .child(Label::new(title))
                        .child(TextField::frame(focused, cx).child(area)),
                )
            }))
        };
        let groups = v_flex()
            .w_full()
            .gap(Space::S16.rems(cx))
            .child(section("Content", examples(0..3), cx))
            .child(section("Editing", examples(3..VARIANTS.len()), cx));
        page("text-area", "Text area", groups, cx)
    }
}
