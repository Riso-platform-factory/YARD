use super::{FormatterKind, cache::Language};
use chrono::{
    DateTime, Datelike, FixedOffset, Local, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Utc,
};
use gpui::SharedString;
use icu_calendar::{cal::Gregorian, types::RataDie};
use icu_datetime::{
    FixedCalendarDateTimeFormatter, NoCalendarFormatter,
    fieldsets::{T, YMD, YMDT},
    input::{Date, DateTime as IcuDateTime, Time},
};
use std::time::SystemTime;

pub(super) type DateFormatter = FixedCalendarDateTimeFormatter<Gregorian, YMD>;
pub(super) type TimeFormatter = NoCalendarFormatter<T>;
pub(super) type DateTimeFormatter = FixedCalendarDateTimeFormatter<Gregorian, YMDT>;

/// The length of a date or a combined date and time.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum DateLength {
    Short,
    Medium,
    Long,
}

impl DateLength {
    fn as_str(self) -> &'static str {
        match self {
            Self::Short => "short",
            Self::Medium => "medium",
            Self::Long => "long",
        }
    }

    fn fields(self) -> YMD {
        match self {
            Self::Short => YMD::short(),
            Self::Medium => YMD::medium(),
            Self::Long => YMD::long(),
        }
    }
}

/// The precision of a civil time.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TimeLength {
    /// Hours and minutes.
    Short,
    /// Hours, minutes and seconds.
    Medium,
}

impl TimeLength {
    fn as_str(self) -> &'static str {
        match self {
            Self::Short => "short",
            Self::Medium => "medium",
        }
    }

    fn iso(self) -> &'static str {
        match self {
            Self::Short => "%H:%M",
            Self::Medium => "%H:%M:%S",
        }
    }
}

/// Converts an instant to local civil time using the system offset at that instant.
///
/// Panics if the instant or its local time is outside Chrono's representable range.
pub fn to_local_date_time(instant: SystemTime) -> NaiveDateTime {
    DateTime::<Utc>::from(instant)
        .with_timezone(&Local)
        .naive_local()
}

/// Converts an instant to civil time at an explicit fixed offset.
///
/// Panics if the instant or the resulting civil time is outside Chrono's representable range.
pub fn to_date_time_with_offset(instant: SystemTime, offset: FixedOffset) -> NaiveDateTime {
    DateTime::<Utc>::from(instant)
        .with_timezone(&offset)
        .naive_local()
}

pub(super) fn date(language: Language<'_>, value: NaiveDate, length: DateLength) -> SharedString {
    language.render(
        FormatterKind::Date,
        (length.as_str(), length),
        |cache| &mut cache.dates,
        |locale| DateFormatter::try_new(locale.into(), length.fields()).ok(),
        |formatter| match formatter {
            Some(formatter) => formatter.format(&icu_date(value)).to_string().into(),
            None => value.to_string().into(),
        },
    )
}

pub(super) fn time(language: Language<'_>, value: NaiveTime, length: TimeLength) -> SharedString {
    language.render(
        FormatterKind::Time,
        (length.as_str(), length),
        |cache| &mut cache.times,
        |locale| {
            let fields = match length {
                TimeLength::Short => T::hm(),
                TimeLength::Medium => T::hms(),
            };
            TimeFormatter::try_new(locale.into(), fields).ok()
        },
        |formatter| match formatter {
            Some(formatter) => formatter.format(&icu_time(value)).to_string().into(),
            None => value.format(length.iso()).to_string().into(),
        },
    )
}

pub(super) fn date_time(
    language: Language<'_>,
    value: NaiveDateTime,
    length: DateLength,
) -> SharedString {
    language.render(
        FormatterKind::DateTime,
        (length.as_str(), length),
        |cache| &mut cache.date_times,
        |locale| {
            let date = length.fields();
            let fields = match length {
                DateLength::Short => date.with_time_hm(),
                DateLength::Medium | DateLength::Long => date.with_time_hms(),
            };
            DateTimeFormatter::try_new(locale.into(), fields).ok()
        },
        |formatter| match formatter {
            Some(formatter) => formatter
                .format(&IcuDateTime {
                    date: icu_date(value.date()),
                    time: icu_time(value.time()),
                })
                .to_string()
                .into(),
            None => {
                let time = match length {
                    DateLength::Short => TimeLength::Short,
                    DateLength::Medium | DateLength::Long => TimeLength::Medium,
                };
                format!("{}T{}", value.date(), value.time().format(time.iso())).into()
            }
        },
    )
}

pub(super) fn icu_date(value: NaiveDate) -> Date<Gregorian> {
    Date::from_rata_die(RataDie::new(i64::from(value.num_days_from_ce())), Gregorian)
}

fn icu_time(value: NaiveTime) -> Time {
    let nanos = value.nanosecond();
    // Chrono represents a leap second as second 59 with at least one billion nanoseconds.
    Time::try_new(
        value.hour() as u8,
        value.minute() as u8,
        (value.second() + nanos / 1_000_000_000) as u8,
        nanos % 1_000_000_000,
    )
    .expect("a Chrono civil time is a valid ICU civil time")
}
