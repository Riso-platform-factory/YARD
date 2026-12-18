#![cfg(feature = "dev")]

use gpui::{
    App, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render,
    Styled, Window, div,
};
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card as TourCard, CardScroll, Headline, HeadlineSize, Label, SectionHeader,
    Space, StatusLine, TextColor, TextField, Toast, ToastKind, active_theme, color, high_contrast,
    v_flex,
};

pub fn init(cx: &mut App, ext: &Extension) {
    let owner = ext.clone();
    crate::tour_page::register(
        cx,
        ext,
        "a11y_prefs_tour",
        "Accessibility preferences",
        "A11Y_PREFS_TOUR",
        &["on"],
        move |_selected_case, _window, cx| {
            let ext = &owner;

            let _group = tracing::info_span!("a11y-prefs-tour-init").entered();
            let ext_for_view = ext.clone();
            let view: gpui::AnyView = {
                let card = cx.new(|cx| Page {
                    ext: ext_for_view.clone(),
                    input: cx.new(|cx| TextField::new(_window, cx).placeholder("Placeholder text")),
                });
                cx.new(|_| CardScroll::new(card).with_title(|_| "Accessibility preferences".into()))
                    .into()
            };

            tracing::debug!("registered the accessibility preferences panel");
            Some(view)
        },
    );
}

struct Page {
    ext: Extension,
    input: Entity<TextField>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ext = self.ext.clone();
        let palette = yard_ui::palette(cx);
        let border = color("border_variant", cx).unwrap_or(palette.border);
        let preference = |on| if on { "on" } else { "off" };
        TourCard::new()
            .relative()
            .child(div().absolute().inset_0().border_1().border_color(border))
            .debug_selector(|| "a11y-prefs-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "a11y-prefs-tour-title".into())
                    .child(Headline::new("Accessibility preferences").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "a11y-prefs-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Effective preferences")
                            .debug_selector("a11y-prefs-tour-group-0-heading"),
                    )
                    .child(Label::new(format!("Theme · {}", active_theme(cx))))
                    .child(Label::new(format!(
                        "High contrast · {}",
                        preference(high_contrast(cx))
                    )))
                    .child(Label::new(format!(
                        "Reduced motion · {}",
                        preference(yard_ui::reduced_motion(cx))
                    )))
                    .child(Label::new("Muted text").color(TextColor::Muted))
                    .child(CardScroll::focus_target(self.input.clone()))
                    .child(
                        ActionRow::new().child(CardScroll::focus_target(
                            gpui::div()
                                .flex()
                                .self_start()
                                .debug_selector(|| "a11y-tour-toast".to_string())
                                .child(Button::new("a11y-tour-toast", "Show toast").on_click(
                                    move |window, cx| {
                                        let _group =
                                            tracing::info_span!("a11y-prefs-tour-toast").entered();
                                        ext.show_toast(
                                            Toast::new(
                                                ToastKind::Info,
                                                "Accessibility preferences tour",
                                            ),
                                            window,
                                            cx,
                                        );
                                    },
                                ))
                                .into_any_element(),
                        )),
                    )
                    .child(
                        div()
                            .debug_selector(|| "a11y-prefs-tour-group-0-status".into())
                            .child(StatusLine::new(format!(
                                "Text scale · {:.0}%",
                                yard_ui::text_scale(cx) * 100.
                            ))),
                    ),
            ))
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
