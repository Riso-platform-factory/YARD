#![cfg(feature = "dev")]

use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    Window, div,
};
use serde_json::{Value, json};
use yard_i18n::{LanguageSettings, t, t_count, t_with};
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card as TourCard, CardScroll, Headline, HeadlineSize, Label, SectionHeader,
    Space, StatusLine, Toast, ToastKind, v_flex,
};

pub fn init(cx: &mut App, ext: &Extension) {
    for (locale, catalog) in [
        ("en", include_str!("../locales/en.json")),
        ("vi", include_str!("../locales/vi.json")),
    ] {
        let _ = ext.register_strings(cx, locale, catalog);
    }
    let owner = ext.clone();
    crate::tour_page::register(
        cx,
        ext,
        "i18n_tour",
        "Localization",
        "I18N_TOUR",
        &["1"],
        move |_selected_case, _window, cx| {
            let ext = &owner;

            let _group = tracing::info_span!("i18n-tour-init").entered();
            let extension = ext.clone();
            let view: gpui::AnyView = {
                let card = cx.new(|_| Card(extension.clone()));
                cx.new(|_| CardScroll::new(card).with_title(|cx| t(cx, "i18n_tour.title")))
                    .into()
            };

            tracing::debug!("registered the tour");
            Some(view)
        },
    );
}

struct Card(Extension);

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering the i18n card");
        let extension = self.0.clone();
        let setting = yard_settings::get::<LanguageSettings>(cx).locale.as_deref();
        let choice = match setting {
            Some("en") => t(cx, "i18n_tour.english"),
            Some("vi") => t(cx, "i18n_tour.vietnamese"),
            Some(tag) => tag.to_owned().into(),
            None => t(cx, "i18n_tour.system"),
        };
        let resolved = yard_i18n::locale(cx);
        TourCard::new()
            .debug_selector(|| "i18n-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "i18n-tour-title".into())
                    .child(Headline::new(t(cx, "i18n_tour.title")).size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "i18n-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new(t(cx, "i18n_tour.messages"))
                            .debug_selector("i18n-tour-group-0-heading"),
                    )
                    .child(Label::new(t(cx, "i18n_tour.greeting")))
                    .child(Label::new(t_with(
                        cx,
                        "i18n_tour.welcome",
                        &[("name", "Linh")],
                    )))
                    .children(
                        [0, 1, 2, 5].map(|count| Label::new(t_count(cx, "i18n_tour.items", count))),
                    ),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "i18n-tour-group-1".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new(t(cx, "i18n_tour.language_settings"))
                            .debug_selector("i18n-tour-group-1-heading"),
                    )
                    .child(
                        ActionRow::new()
                            .child(CardScroll::focus_target(
                                gpui::div()
                                    .flex()
                                    .self_start()
                                    .debug_selector(|| "cycle-locale".to_string())
                                    .child(
                                        Button::new("cycle-locale", t(cx, "i18n_tour.switch"))
                                            .on_click(|_, cx| {
                                                let next = match yard_settings::get::<
                                                    LanguageSettings,
                                                >(
                                                    cx
                                                )
                                                .locale
                                                .as_deref()
                                                {
                                                    Some("en") => json!("vi"),
                                                    Some("vi") => Value::Null,
                                                    _ => json!("en"),
                                                };
                                                yard_settings::write_value(
                                                    cx, "language", "locale", next,
                                                )
                                                .detach();
                                            }),
                                    )
                                    .into_any_element(),
                            ))
                            .child(CardScroll::focus_target(
                                gpui::div()
                                    .flex()
                                    .self_start()
                                    .debug_selector(|| "show-toast".to_string())
                                    .child(
                                        Button::new("show-toast", t(cx, "i18n_tour.show_toast"))
                                            .on_click(move |window, cx| {
                                                extension.show_toast(
                                                    Toast::localized(ToastKind::Info, |cx| {
                                                        t(cx, "i18n_tour.toast")
                                                    }),
                                                    window,
                                                    cx,
                                                );
                                            }),
                                    )
                                    .into_any_element(),
                            )),
                    )
                    .child(
                        div()
                            .debug_selector(|| "i18n-tour-group-1-status".into())
                            .child(StatusLine::new(t_with(
                                cx,
                                "i18n_tour.language",
                                &[("choice", &choice), ("resolved", &resolved)],
                            ))),
                    ),
            ))
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
