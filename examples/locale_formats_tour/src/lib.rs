//! Exercises locale formatting and the application language setting.
#![cfg(feature = "dev")]

use gpui::{
    App, AppContext as _, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Window, div,
};
use std::time::{Duration, UNIX_EPOCH};
use yard_i18n::{
    DateLength, Decimal, LanguageSettings, TimeLength, format_date, format_date_time, format_list,
    format_number, format_relative, format_time, to_date_time_with_offset,
};
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card, CardScroll, FormRow, Headline, HeadlineSize, Label, SectionHeader,
    Space, v_flex,
};

const VARIABLE: &str = "LOCALE_FORMATS_TOUR";
const CARD: &str = "locale-formats-tour-card";
const INTEGER: i64 = 1_234_567;
const DATE_LENGTHS: [(&str, DateLength); 3] = [
    ("Short", DateLength::Short),
    ("Medium", DateLength::Medium),
    ("Long", DateLength::Long),
];

#[derive(Clone, Copy)]
enum Case {
    Formats,
    Settings,
}

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register(
        cx,
        extension,
        "locale_formats_tour",
        "Locale formats",
        "LOCALE_FORMATS_TOUR",
        &["formats", "settings"],
        move |_selected_case, _window, cx| {
            let _extension = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let case = match value.to_str() {
                Some("formats") => Case::Formats,
                Some("settings") => Case::Settings,
                _ => {
                    log::warn!("Unknown {VARIABLE} case");
                    tracing::warn!("Unknown {VARIABLE} case");
                    return None;
                }
            };
            let _group = tracing::info_span!("locale-formats-tour-init").entered();
            let view: gpui::AnyView = {
                let card = cx.new(|_| case);
                cx.new(|_| CardScroll::new(card).with_title(|_| "Locale formats".into()))
                    .into()
            };

            tracing::debug!("placed the locale formats tour card");
            Some(view)
        },
    );
}

impl Render for Case {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = Card::new().id(CARD).debug_selector(|| CARD.into()).child(
            div()
                .debug_selector(|| "locale-formats-tour-title".into())
                .child(Headline::new("Locale formats").size(HeadlineSize::Small)),
        );
        match self {
            Self::Formats => formats(card, cx),
            Self::Settings => {
                let selector = "locale-formats-tour-open-settings";
                let open_settings =
                    Button::new(selector, "Open Settings").on_click(|window, cx| {
                        window.dispatch_action(Box::new(settings_editor::Open), cx)
                    });
                card.child(CardScroll::reveal_group(
                    group(0, "Language settings", cx)
                        .child(ActionRow::new().child(focus_target(selector, open_settings)))
                        .child(sample("Integer", format_number(cx, INTEGER))),
                ))
            }
        }
    }
}

fn formats(card: Card, cx: &App) -> Card {
    // 2028-02-29 14:05:09 UTC is both the civil sample and the relative reference.
    let reference = UNIX_EPOCH + Duration::from_secs(1_835_445_909);
    let offset = "+00:00".parse().expect("valid fixed UTC offset");
    let civil = to_date_time_with_offset(reference, offset);
    let decimal: Decimal = "1234567.50".parse().expect("valid fixed decimal");

    card.child(CardScroll::reveal_group(
        group(0, "Language and numbers", cx)
            .child(sample("Integer", format_number(cx, INTEGER)))
            .child(sample("Decimal", format_number(cx, decimal)))
            .child(
                ActionRow::new()
                    .child(language_button(
                        "locale-formats-tour-lang-english",
                        "English",
                        "en",
                    ))
                    .child(language_button(
                        "locale-formats-tour-lang-vietnamese",
                        "Tiếng Việt",
                        "vi",
                    )),
            ),
    ))
    .child(CardScroll::reveal_group(group(1, "Date", cx).children(
        DATE_LENGTHS.map(|(label, length)| sample(label, format_date(cx, civil.date(), length))),
    )))
    .child(CardScroll::reveal_group(
        group(2, "Time", cx)
            .child(sample(
                "Short",
                format_time(cx, civil.time(), TimeLength::Short),
            ))
            .child(sample(
                "Medium",
                format_time(cx, civil.time(), TimeLength::Medium),
            )),
    ))
    .child(CardScroll::reveal_group(
        group(3, "Date and time", cx).children(
            DATE_LENGTHS.map(|(label, length)| sample(label, format_date_time(cx, civil, length))),
        ),
    ))
    .child(CardScroll::reveal_group(
        group(4, "Relative time", cx).children(
            [
                ("Past", reference - Duration::from_secs(180)),
                ("Future", reference + Duration::from_secs(7_200)),
                ("Present", reference),
            ]
            .map(|(label, target)| sample(label, format_relative(cx, target, reference))),
        ),
    ))
    .child(CardScroll::reveal_group(
        group(5, "List", cx).child(Label::new(format_list(cx, &["A", "B", "C"]))),
    ))
}

fn group(index: usize, title: &'static str, cx: &App) -> Div {
    v_flex()
        .debug_selector(move || format!("locale-formats-tour-group-{index}"))
        .gap(Space::S8.rems(cx))
        .child(
            div()
                .debug_selector(move || format!("locale-formats-tour-group-{index}-heading"))
                .child(SectionHeader::new(title)),
        )
}

fn sample(label: &'static str, value: SharedString) -> FormRow {
    FormRow::new(label, Label::new(value))
}

fn language_button(
    id: &'static str,
    label: &'static str,
    locale: &'static str,
) -> impl IntoElement {
    focus_target(
        id,
        Button::new(id, label).on_click(move |_, cx| {
            yard_settings::write::<LanguageSettings>(cx, "locale", locale.into()).detach();
        }),
    )
}

fn focus_target(id: &'static str, button: Button) -> impl IntoElement {
    CardScroll::focus_target(div().debug_selector(move || id.into()).child(button))
}

#[path = "../../tour_page.rs"]
mod tour_page;
