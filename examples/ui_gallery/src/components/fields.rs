use super::{page, row, section, specimen};
use gpui::{
    AppContext, Context, Entity, Focusable, IntoElement, ParentElement, Render, Styled, Window,
};
use yard_ui::{NumberField, Space, TextField, v_flex};

const NUMBERS: [(&str, &str); 5] = [
    ("default", "Default"),
    ("bounded", "Bounded"),
    ("error", "Error"),
    ("read-only", "Read-only"),
    ("disabled", "Disabled"),
];

const TEXT: [(&str, &str); 7] = [
    ("default", "Default"),
    ("value", "Value"),
    ("focused", "Focused"),
    ("error", "Error"),
    ("masked", "Masked"),
    ("read-only", "Read-only"),
    ("disabled", "Disabled"),
];

pub(super) enum Fields {
    Number([Entity<NumberField>; NUMBERS.len()]),
    Text([Entity<TextField>; TEXT.len()]),
}

impl Fields {
    pub(super) fn new(page: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        if page == "number-field" {
            return Self::Number(NUMBERS.map(|(id, label)| {
                cx.new(|cx| {
                    let field = NumberField::new(window, cx).label(label);
                    match id {
                        "bounded" => field
                            .range(0., 10.)
                            .step(0.5)
                            .precision(1)
                            .help("From 0 to 10")
                            .value(4.5),
                        "error" => field.error("Choose a different value").value(3.),
                        "read-only" => field.read_only(true).value(12.),
                        "disabled" => field.disabled(true).value(12.),
                        _ => field.build(),
                    }
                })
            }));
        }
        Self::Text(TEXT.map(|(id, label)| {
            let field = cx.new(|cx| {
                let field = TextField::new(window, cx)
                    .label(label)
                    .placeholder("Enter text");
                let (mut field, text) = match id {
                    "value" => (field.help("A value with supporting text"), "Lorem ipsum"),
                    "focused" => (field, "Edit me"),
                    "error" => (field.error("Use a different name"), "Unavailable"),
                    "masked" => (field.masked(true).max_length(16), "Example"),
                    "read-only" => (field.read_only(true), "Read-only value"),
                    "disabled" => (field.disabled(true), "Disabled value"),
                    _ => (field, ""),
                };
                field.set_text(text, cx);
                field
            });
            if id == "focused" {
                let focus = field.focus_handle(cx);
                window.on_next_frame(move |window, cx| focus.focus(window, cx));
            }
            field
        }))
    }
}

impl Render for Fields {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let groups = v_flex().w_full().gap(Space::S16.rems(cx));
        let (name, title, groups) = match self {
            Self::Number(fields) => {
                let name = "number-field";
                let column = |range: std::ops::Range<usize>| {
                    row(cx).children(range.map(|index| {
                        field_specimen(name, NUMBERS[index].0, fields[index].clone(), cx)
                    }))
                };
                (
                    name,
                    "Number field",
                    groups
                        .child(section("Values and validation", column(0..3), cx))
                        .child(section(
                            "Editing restrictions",
                            column(3..NUMBERS.len()),
                            cx,
                        )),
                )
            }
            Self::Text(fields) => {
                let name = "text-field";
                let column = |range: std::ops::Range<usize>| {
                    row(cx).children(range.map(|index| {
                        field_specimen(name, TEXT[index].0, fields[index].clone(), cx)
                    }))
                };
                (
                    name,
                    "Text field",
                    groups
                        .child(section("Values and validation", column(0..4), cx))
                        .child(section("Editing restrictions", column(4..TEXT.len()), cx)),
                )
            }
        };
        page(name, title, groups, cx)
    }
}

fn field_specimen(
    page: &'static str,
    variant: &'static str,
    field: impl IntoElement,
    cx: &gpui::App,
) -> gpui::Div {
    specimen(
        page,
        variant,
        v_flex()
            .w(Space::S48.rems(cx) * 4.)
            .max_w_full()
            .child(field),
    )
}
