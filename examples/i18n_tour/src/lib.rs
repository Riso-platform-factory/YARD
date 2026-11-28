use gpui::{App, AppContext, Context, IntoElement, ParentElement, Render, Styled, Window};
use serde_json::{Value, json};
use yard_i18n::{LanguageSettings, t, t_count, t_with};
use yard_shell::Extension;
use yard_ui::{Button, Label, Toast, ToastKind, h_flex, v_flex};

pub fn init(cx: &mut App, ext: &Extension) {
    if std::env::var("I18N_TOUR").as_deref() != Ok("1") {
        return;
    }

    let _group = tracing::info_span!("i18n-tour-init").entered();
    for (locale, catalog) in [
        ("en", include_str!("../locales/en.json")),
        ("vi", include_str!("../locales/vi.json")),
    ] {
        let _ = ext.register_strings(cx, locale, catalog);
    }
    let extension = ext.clone();
    ext.register(cx, "i18n_tour.card", &[], move |_, _, _, cx| {
        cx.new(|_| Card(extension.clone())).into()
    });
    ext.place_root(cx, "i18n-tour", "i18n_tour.card");
    tracing::debug!("registered the tour");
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
        v_flex()
            .p_4()
            .gap_2()
            .child(Label::new(t(cx, "i18n_tour.greeting")))
            .child(Label::new(t_with(
                cx,
                "i18n_tour.welcome",
                &[("name", "Linh")],
            )))
            .children([0, 1, 2, 5].map(|count| Label::new(t_count(cx, "i18n_tour.items", count))))
            .child(Label::new(t_with(
                cx,
                "i18n_tour.language",
                &[("choice", &choice), ("resolved", &resolved)],
            )))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("cycle-locale", t(cx, "i18n_tour.switch")).on_click(|_, cx| {
                            let next = match yard_settings::get::<LanguageSettings>(cx)
                                .locale
                                .as_deref()
                            {
                                Some("en") => json!("vi"),
                                Some("vi") => Value::Null,
                                _ => json!("en"),
                            };
                            let _ = yard_settings::write_value(cx, "language", "locale", next);
                        }),
                    )
                    .child(
                        Button::new("show-toast", t(cx, "i18n_tour.show_toast")).on_click(
                            move |window, cx| {
                                extension.show_toast(
                                    Toast::localized(ToastKind::Info, |cx| {
                                        t(cx, "i18n_tour.toast")
                                    }),
                                    window,
                                    cx,
                                );
                            },
                        ),
                    ),
            )
    }
}
