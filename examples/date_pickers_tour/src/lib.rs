//! Exercises the date, time, and range pickers with fixed civil values.
#![cfg(feature = "dev")]

use chrono::{NaiveDate, NaiveTime};
use gpui::{
    App, AppContext as _, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Window, div,
};
use yard_i18n::{DateLength, LanguageSettings, TimeLength, format_date, format_time};
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card, CardScroll, DateConstraints, DatePicker, DateRange, DateRangePicker,
    Headline, HeadlineSize, SectionHeader, Space, StatusLine, TimeConstraints, TimePicker, v_flex,
};

const VARIABLE: &str = "DATE_PICKERS_TOUR";
const PREFIX: &str = "date-pickers-tour";
const CARD: &str = "date-pickers-tour-card";

#[derive(Clone, Copy)]
enum Case {
    Date,
    Time,
    Range,
}

struct Tour {
    case: Case,
    bounded: Option<NaiveDate>,
    weekdays: Option<NaiveDate>,
    time: Option<NaiveTime>,
    range: Option<DateRange>,
}

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register(
        cx,
        extension,
        "date_pickers_tour",
        "Date pickers",
        "DATE_PICKERS_TOUR",
        &["date", "time", "range"],
        move |_selected_case, _window, cx| {
            let _extension = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let case = match value.to_str() {
                Some("date") => Case::Date,
                Some("time") => Case::Time,
                Some("range") => Case::Range,
                _ => {
                    log::warn!("Unknown {VARIABLE} case");
                    tracing::warn!("Unknown {VARIABLE} case");
                    return None;
                }
            };

            let _group = tracing::info_span!("date-pickers-tour-init").entered();
            let view: gpui::AnyView = {
                let card = cx.new(|_| Tour {
                    case,
                    bounded: Some(february(14)),
                    weekdays: Some(february(16)),
                    time: Some(civil_time(9, 30)),
                    range: Some(DateRange::new(february(14), february(16))),
                });
                cx.new(|_| CardScroll::new(card).with_title(|_| "Date pickers".into()))
                    .into()
            };

            tracing::debug!("placed the tour card");
            Some(view)
        },
    );
}

impl Render for Tour {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = Card::new().id(CARD).debug_selector(|| CARD.into()).child(
            div()
                .debug_selector(|| format!("{PREFIX}-title"))
                .child(Headline::new("Date pickers").size(HeadlineSize::Small)),
        );
        let (card, language_group) = match self.case {
            Case::Date => (self.render_dates(card, cx), 2),
            Case::Time => (card.child(self.render_time(cx)), 1),
            Case::Range => (card.child(self.render_range(cx)), 1),
        };
        card.child(CardScroll::reveal_group(
            group(language_group, "Application language", cx).child(
                ActionRow::new()
                    .child(language_button(
                        "date-pickers-tour-lang-english",
                        "English",
                        "en",
                    ))
                    .child(language_button(
                        "date-pickers-tour-lang-vietnamese",
                        "Tiếng Việt",
                        "vi",
                    )),
            ),
        ))
    }
}

impl Tour {
    fn render_dates(&self, card: Card, cx: &Context<Self>) -> Card {
        let bounded = DatePicker::new(
            "date-pickers-tour-date-bounded",
            "Bounded date",
            self.bounded,
            DateConstraints::new().min(february(1)).max(february(28)),
        )
        .on_change(Self::on_change(cx, |tour| &mut tour.bounded));
        let weekdays = DatePicker::new(
            "date-pickers-tour-date-weekdays",
            "Weekdays only",
            self.weekdays,
            DateConstraints::new().no_weekends(true),
        )
        .on_change(Self::on_change(cx, |tour| &mut tour.weekdays));

        card.child(picker_group(
            0,
            "Date bounds",
            bounded,
            self.bounded
                .map(|date| format_date(cx, date, DateLength::Short)),
            cx,
        ))
        .child(picker_group(
            1,
            "Weekend restriction",
            weekdays,
            self.weekdays
                .map(|date| format_date(cx, date, DateLength::Short)),
            cx,
        ))
    }

    fn render_time(&self, cx: &Context<Self>) -> impl IntoElement {
        let picker = TimePicker::new(
            "date-pickers-tour-time",
            "Appointment time",
            self.time,
            TimeConstraints::new()
                .min(civil_time(8, 0))
                .max(civil_time(22, 0)),
        )
        .on_change(Self::on_change(cx, |tour| &mut tour.time));
        picker_group(
            0,
            "Time bounds",
            picker,
            self.time
                .map(|time| format_time(cx, time, TimeLength::Short)),
            cx,
        )
    }

    fn render_range(&self, cx: &Context<Self>) -> impl IntoElement {
        let picker = DateRangePicker::new(
            "date-pickers-tour-range",
            "Report range",
            self.range,
            DateConstraints::new()
                .disabled_dates([february(10)])
                .no_weekends(true),
        )
        .on_change(Self::on_change(cx, |tour| &mut tour.range));
        let value = self.range.map(|range| {
            let start = format_date(cx, range.start(), DateLength::Short);
            let end = format_date(cx, range.end(), DateLength::Short);
            format!("{start} – {end}").into()
        });
        picker_group(0, "Range restrictions", picker, value, cx)
    }

    fn on_change<T: 'static>(
        cx: &Context<Self>,
        field: fn(&mut Self) -> &mut Option<T>,
    ) -> impl Fn(Option<T>, &mut Window, &mut App) + 'static {
        let tour = cx.weak_entity();
        move |value, _, cx| {
            let _ = tour.update(cx, |tour, cx| {
                *field(tour) = value;
                cx.notify();
            });
        }
    }
}

fn february(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2028, 2, day).expect("valid fixed date")
}

fn civil_time(hour: u32, minute: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(hour, minute, 0).expect("valid fixed time")
}

fn group(index: usize, title: &'static str, cx: &App) -> Div {
    v_flex()
        .debug_selector(move || format!("{PREFIX}-group-{index}"))
        .gap(Space::S8.rems(cx))
        .child(
            div()
                .debug_selector(move || format!("{PREFIX}-group-{index}-heading"))
                .child(SectionHeader::new(title)),
        )
}

fn picker_group(
    index: usize,
    title: &'static str,
    picker: impl IntoElement,
    value: Option<SharedString>,
    cx: &App,
) -> impl IntoElement {
    CardScroll::reveal_group(
        group(index, title, cx)
            .child(CardScroll::focus_target(picker))
            .child(
                div()
                    .debug_selector(move || format!("{PREFIX}-group-{index}-status"))
                    .child(
                        StatusLine::new(value.unwrap_or_else(|| "No selection".into()))
                            .id(("date-pickers-status", index)),
                    ),
            ),
    )
}

fn language_button(
    id: &'static str,
    label: &'static str,
    locale: &'static str,
) -> impl IntoElement {
    CardScroll::focus_target(div().debug_selector(move || id.into()).child(
        Button::new(id, label).on_click(move |_, cx| {
            yard_settings::write::<LanguageSettings>(cx, "locale", locale.into()).detach();
        }),
    ))
}

#[path = "../../tour_page.rs"]
mod tour_page;
