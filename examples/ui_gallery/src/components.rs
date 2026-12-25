mod controls;
mod fields;
mod overlays;
mod text_area;

use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, div,
};
use yard_ui::{
    ActionRow, Button, Card, CardScroll, FormRow, Headline, HeadlineSize, Label, SectionHeader,
    Space, StatusLine, Switch, TextColor, h_flex, v_flex,
};

pub(super) fn register(
    cx: &mut App,
    ext: &yard_shell::Extension,
    component: &str,
    page: &'static str,
) {
    ext.register(cx, component, &[], move |_, _, window, cx| match page {
        "checkbox"
        | "radio-group"
        | "toggle-button-group"
        | "switch"
        | "slider"
        | "dropdown"
        | "dropdown-open" => cx.new(|_| controls::Controls::new(page)).into(),
        "number-field" | "text-field" => cx.new(|cx| fields::Fields::new(page, window, cx)).into(),
        "text-area" => cx.new(|cx| text_area::TextAreaPage::new(window, cx)).into(),
        "menu" | "menu-open" | "popover" | "popover-open" | "toast" => {
            cx.new(|cx| overlays::Overlays::new(page, cx)).into()
        }
        "card" => {
            let card = cx.new(|_| CardPage {
                alerts: true,
                status: "Status line",
            });
            cx.new(|_| CardScroll::new(card).with_title(|_| "Card".into()))
                .into()
        }
        _ => unreachable!("unregistered gallery page: {page}"),
    });
    if page == "card" {
        ext.register_title::<CardScroll>(cx, component);
    }
}

fn page(
    name: &'static str,
    title: &'static str,
    groups: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    tracing::trace!(page = name, "rendering page");
    div()
        .id(name)
        .size_full()
        .overflow_y_scroll()
        .bg(yard_ui::palette(cx).background)
        .child(
            v_flex()
                .items_start()
                .w_full()
                .p(Space::S16.rems(cx))
                .gap(Space::S24.rems(cx))
                .child(Headline::new(title).id(name).size(HeadlineSize::Small))
                .child(groups),
        )
}

fn section(title: &'static str, contents: impl IntoElement, cx: &App) -> gpui::Div {
    v_flex()
        .w_full()
        .gap(Space::S8.rems(cx))
        .child(SectionHeader::new(title))
        .child(contents)
}

fn row(cx: &App) -> gpui::Div {
    h_flex().items_start().flex_wrap().gap(Space::S8.rems(cx))
}

fn specimen(page: &'static str, variant: &'static str, element: impl IntoElement) -> gpui::Div {
    div()
        .debug_selector(move || format!("gallery-{page}-{variant}"))
        .child(element)
}

struct CardPage {
    alerts: bool,
    status: &'static str,
}

impl Render for CardPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!(page = "card", "rendering page");
        let card = cx.weak_entity();
        let toggle =
            Switch::new("card-alerts", "Alerts", self.alerts).on_toggle(move |on, _, cx| {
                let _ = card.update(cx, |card, cx| {
                    card.alerts = on;
                    card.status = if on { "Alerts on" } else { "Alerts off" };
                    cx.notify();
                });
            });
        let action = |id, label, status| {
            let card = cx.weak_entity();
            Button::new(id, label).on_click(move |_, cx| {
                let _ = card.update(cx, |card, cx| {
                    card.status = status;
                    cx.notify();
                });
            })
        };
        let group = v_flex()
            .gap(Space::S8.rems(cx))
            .child(
                SectionHeader::new("Section header").debug_selector("gallery-card-section-header"),
            )
            .child(specimen(
                "card",
                "form-row",
                FormRow::new("Form row", CardScroll::focus_target(toggle))
                    .description("A caption and an intrinsic trailing control"),
            ))
            .child(specimen(
                "card",
                "action-row",
                ActionRow::new()
                    .child(CardScroll::focus_target(action(
                        "card-first-action",
                        "Action row",
                        "First action invoked",
                    )))
                    .child(CardScroll::focus_target(action(
                        "card-second-action",
                        "Secondary action",
                        "Secondary action invoked",
                    ))),
            ))
            .child(specimen(
                "card",
                "status-line",
                StatusLine::new(self.status),
            ))
            .child(StatusLine::new("Success status").color(TextColor::Success));
        v_flex()
            .size_full()
            .bg(yard_ui::palette(cx).background)
            .child(
                Card::new()
                    .id("gallery-card")
                    .debug_selector(|| "gallery-card-card".into())
                    .child(Headline::new("Card").size(HeadlineSize::Small))
                    .child(Label::caption("A bounded column for related controls"))
                    .child(CardScroll::reveal_group(group)),
            )
    }
}
