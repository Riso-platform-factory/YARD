#![cfg(feature = "dev")]

use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    Window, div,
};
use yard_ui::{
    Card as TourCard, CardScroll, FormRow, Headline, HeadlineSize, Label, SectionHeader, Space,
    StatusLine, v_flex,
};

pub fn init(cx: &mut App, ext: &yard_shell::Extension) {
    let owner = ext.clone();
    crate::tour_page::register(
        cx,
        ext,
        "theme_tour",
        "Theme",
        "THEME_TOUR",
        &["card"],
        move |selected_case, _window, cx| {
            let _ext = &owner;
            let mut view = None;

            let case = selected_case.to_owned();
            if case.is_empty() {
                return view;
            }
            let _group = tracing::info_span!("theme-tour", case).entered();
            match case.as_str() {
                "card" => {
                    view = Some({
                        let card = cx.new(|_| Card);
                        cx.new(|_| CardScroll::new(card).with_title(|_| "Theme".into()))
                            .into()
                    });
                }
                _ => log::warn!("unknown THEME_TOUR case {case:?}; known cases: card"),
            }

            view
        },
    );
}

struct Card;

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering card");
        let palette = yard_ui::palette(cx);
        let font = yard_ui::ui_font(cx);
        let font_size = yard_ui::ui_font_size(cx);
        let font_label = format!("{} {}", font.family, f32::from(font_size));
        let swatches = [
            ("background", palette.background),
            ("text", palette.text),
            ("border", palette.border),
            ("drop_target", palette.drop_target),
        ];
        let tabs = yard_ui::TabBar::new("theme_tour.tabs").tabs(vec![
            yard_ui::Tab::new("a", "a").selected(true),
            yard_ui::Tab::new("b", "b"),
        ]);
        TourCard::new()
            .debug_selector(|| "theme-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "theme-tour-title".into())
                    .child(Headline::new("Theme").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "theme-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Active theme")
                            .debug_selector("theme-tour-group-0-heading"),
                    )
                    .child(CardScroll::focus_target(tabs))
                    .child(Label::new(yard_ui::active_theme(cx))),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "theme-tour-group-1".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Palette").debug_selector("theme-tour-group-1-heading"),
                    )
                    .children(swatches.into_iter().map(|(name, color)| {
                        let swatch = div()
                            .size(Space::S16.rems(cx))
                            .bg(color)
                            .border_1()
                            .border_color(palette.border);
                        FormRow::new(name, swatch)
                    }))
                    .child(
                        div()
                            .debug_selector(|| "theme-tour-group-1-status".into())
                            .child(StatusLine::new(font_label)),
                    ),
            ))
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
