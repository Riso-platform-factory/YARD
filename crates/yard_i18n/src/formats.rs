//! Render-time formatting in the resolved catalog language.

mod cache;
mod calendar;
mod civil;
mod clock;
mod relative;

use self::{
    cache::Language,
    civil::{date, date_time, time},
    relative::{elapsed, relative},
};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use gpui::{App, SharedString};
use icu_decimal::DecimalFormatter;
use icu_list::ListFormatter;
use std::time::SystemTime;

pub use calendar::*;
pub use civil::{DateLength, TimeLength, to_date_time_with_offset, to_local_date_time};
pub use clock::*;
pub use fixed_decimal::Decimal;
pub use relative::RelativeUnit;

/// A family of locale formatters.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum FormatterKind {
    Number,
    Date,
    Time,
    DateTime,
    Relative,
    List,
    Week,
}

impl FormatterKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Date => "date",
            Self::Time => "time",
            Self::DateTime => "date-time",
            Self::Relative => "relative",
            Self::Week => "week",
            Self::List => "list",
        }
    }
}

/// Enables system language detection and the editable language section after settings initialization.
pub fn init(cx: &mut App) {
    cache::init(cx);
    crate::catalog::init(cx);
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use cache::{formatter_build_count_for_tests, set_formatter_provider_failure_for_tests};

/// Formats an exact integer or fixed-scale decimal in the app language.
pub fn format_number(cx: &App, value: impl Into<Decimal>) -> SharedString {
    number(Language::App(cx), value.into())
}

/// Formats an exact integer or fixed-scale decimal in an explicit locale.
pub fn format_number_for(locale: &str, value: impl Into<Decimal>) -> SharedString {
    number(Language::Explicit(locale), value.into())
}

fn number(language: Language<'_>, value: Decimal) -> SharedString {
    language.render(
        FormatterKind::Number,
        ("decimal", ()),
        |cache| &mut cache.number,
        |locale| DecimalFormatter::try_new(locale.into(), Default::default()).ok(),
        |formatter| {
            formatter
                .map_or_else(|| value.to_string(), |f| f.format_to_string(&value))
                .into()
        },
    )
}

/// Formats a civil Gregorian date in the app language.
pub fn format_date(cx: &App, value: NaiveDate, length: DateLength) -> SharedString {
    date(Language::App(cx), value, length)
}

/// Formats a civil Gregorian date in an explicit locale.
pub fn format_date_for(locale: &str, value: NaiveDate, length: DateLength) -> SharedString {
    date(Language::Explicit(locale), value, length)
}

/// Formats a civil time in the app language.
pub fn format_time(cx: &App, value: NaiveTime, length: TimeLength) -> SharedString {
    time(Language::App(cx), value, length)
}

/// Formats a civil time in an explicit locale.
pub fn format_time_for(locale: &str, value: NaiveTime, length: TimeLength) -> SharedString {
    time(Language::Explicit(locale), value, length)
}

/// Formats a civil Gregorian date and time in the app language.
pub fn format_date_time(cx: &App, value: NaiveDateTime, length: DateLength) -> SharedString {
    date_time(Language::App(cx), value, length)
}

/// Formats a civil Gregorian date and time in an explicit locale.
pub fn format_date_time_for(
    locale: &str,
    value: NaiveDateTime,
    length: DateLength,
) -> SharedString {
    date_time(Language::Explicit(locale), value, length)
}

/// Formats signed elapsed time in the app language.
pub fn format_relative(cx: &App, target: SystemTime, reference: SystemTime) -> SharedString {
    elapsed(Language::App(cx), target, reference)
}

/// Formats signed elapsed time in an explicit locale.
pub fn format_relative_for(
    locale: &str,
    target: SystemTime,
    reference: SystemTime,
) -> SharedString {
    elapsed(Language::Explicit(locale), target, reference)
}

/// Formats a signed amount of a specified unit in the app language.
pub fn format_relative_amount(cx: &App, amount: i64, unit: RelativeUnit) -> SharedString {
    relative(Language::App(cx), amount.into(), unit, false)
}

/// Formats a signed amount of a specified unit in an explicit locale.
pub fn format_relative_amount_for(locale: &str, amount: i64, unit: RelativeUnit) -> SharedString {
    relative(Language::Explicit(locale), amount.into(), unit, false)
}

/// Joins items with the app language's conjunction.
pub fn format_list(cx: &App, items: &[&str]) -> SharedString {
    list(Language::App(cx), items)
}

/// Joins items with the explicit locale's conjunction.
pub fn format_list_for(locale: &str, items: &[&str]) -> SharedString {
    list(Language::Explicit(locale), items)
}

fn list(language: Language<'_>, items: &[&str]) -> SharedString {
    language.render(
        FormatterKind::List,
        ("wide", ()),
        |cache| &mut cache.list,
        |locale| ListFormatter::try_new_and(locale.into(), Default::default()).ok(),
        |formatter| {
            formatter
                .map_or_else(
                    || items.join(", "),
                    |f| f.format_to_string(items.iter().copied()),
                )
                .into()
        },
    )
}

/// The locale's decimal separator, without grouping or sign symbols.
pub fn decimal_separator(cx: &App) -> SharedString {
    let mut value = Decimal::from(1);
    value.multiply_pow10(-1);
    let formatted = format_number(cx, value);
    formatted
        .chars()
        .filter(|c| !c.is_numeric() && *c != '\u{61c}' && *c != '\u{200e}' && *c != '\u{200f}')
        .collect::<String>()
        .into()
}
