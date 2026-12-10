use super::{Decimal, FormatterKind, cache::Language};
use gpui::SharedString;
use icu_experimental::relativetime::{
    RelativeTimeFormatter,
    options::{Numeric, RelativeTimeFormatterOptions},
};
use icu_locale_core::Locale;
use std::time::SystemTime;

/// The unit of a signed relative amount.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RelativeUnit {
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Year,
}

impl RelativeUnit {
    fn as_str(self) -> &'static str {
        match self {
            Self::Second => "second",
            Self::Minute => "minute",
            Self::Hour => "hour",
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }
}

pub(super) struct RelativeFormatter(RelativeTimeFormatter);

impl RelativeFormatter {
    fn try_new(locale: &Locale, unit: RelativeUnit, automatic: bool) -> Option<Self> {
        let numeric = if automatic {
            Numeric::Auto
        } else {
            Numeric::Always
        };
        let options = RelativeTimeFormatterOptions::default().with_numeric(numeric);
        let constructor = match unit {
            RelativeUnit::Second => RelativeTimeFormatter::try_new_long_second,
            RelativeUnit::Minute => RelativeTimeFormatter::try_new_long_minute,
            RelativeUnit::Hour => RelativeTimeFormatter::try_new_long_hour,
            RelativeUnit::Day => RelativeTimeFormatter::try_new_long_day,
            RelativeUnit::Week => RelativeTimeFormatter::try_new_long_week,
            RelativeUnit::Month => RelativeTimeFormatter::try_new_long_month,
            RelativeUnit::Year => RelativeTimeFormatter::try_new_long_year,
        };
        constructor(locale.into(), options).ok().map(Self)
    }

    fn format(&self, amount: i128) -> String {
        self.0.format(Decimal::from(amount)).to_string()
    }
}

pub(super) fn elapsed(
    language: Language<'_>,
    target: SystemTime,
    reference: SystemTime,
) -> SharedString {
    let (sign, seconds) = match target.duration_since(reference) {
        Ok(duration) => (1, duration.as_secs()),
        Err(error) => (-1, error.duration().as_secs()),
    };
    let (unit, scale) = match seconds {
        0..60 => (RelativeUnit::Second, 1),
        60..3_600 => (RelativeUnit::Minute, 60),
        3_600..86_400 => (RelativeUnit::Hour, 3_600),
        86_400..604_800 => (RelativeUnit::Day, 86_400),
        _ => (RelativeUnit::Week, 604_800),
    };
    relative(
        language,
        sign * i128::from(seconds / scale),
        unit,
        seconds == 0,
    )
}

pub(super) fn relative(
    language: Language<'_>,
    amount: i128,
    unit: RelativeUnit,
    automatic: bool,
) -> SharedString {
    language.render(
        FormatterKind::Relative,
        (unit.as_str(), (unit, automatic)),
        |cache| &mut cache.relatives,
        |locale| RelativeFormatter::try_new(locale, unit, automatic),
        |formatter| {
            formatter
                .map_or_else(
                    || format!("{amount} {}", unit.as_str()),
                    |f| f.format(amount),
                )
                .into()
        },
    )
}
