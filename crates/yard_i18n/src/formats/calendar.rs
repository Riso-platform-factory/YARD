use super::{
    FormatterKind,
    cache::Language,
    civil::{DateFormatter, icu_date},
};
use chrono::{NaiveDate, Weekday};
use gpui::{App, SharedString};
use icu_calendar::{cal::Gregorian, types::Weekday as IcuWeekday, week::WeekInformation};
use icu_datetime::{
    FixedCalendarDateTimeFormatter,
    fieldsets::{E, YM, YMD, YMDE},
    provider::{
        Baked,
        fields::{Day, FieldSymbol},
        names::WeekdayNamesV1,
        pattern::{PatternItem, runtime::Pattern},
        semantic_skeletons::marker_attrs::{Context, Length, name_attr_for},
    },
    scaffold::AllFixedCalendarFormattingDataMarkers,
};
use icu_locale_core::Locale;

pub(super) type WeekdayFormatter = FixedCalendarDateTimeFormatter<Gregorian, E>;
pub(super) type MonthYearFormatter = FixedCalendarDateTimeFormatter<Gregorian, YM>;
pub(super) type FullFormatter = FixedCalendarDateTimeFormatter<Gregorian, YMDE>;

/// First weekday and weekend policy for a locale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeekInfo {
    first: Weekday,
    weekend: [bool; 7],
}

impl WeekInfo {
    pub fn first_weekday(&self) -> Weekday {
        self.first
    }

    pub fn is_weekend(&self, weekday: Weekday) -> bool {
        self.weekend[weekday.num_days_from_monday() as usize]
    }

    pub fn weekdays_in_order(&self) -> [Weekday; 7] {
        let mut next = self.first;
        std::array::from_fn(|_| {
            let day = next;
            next = next.succ();
            day
        })
    }
}

fn icu_weekday(day: Weekday) -> IcuWeekday {
    match day {
        Weekday::Mon => IcuWeekday::Monday,
        Weekday::Tue => IcuWeekday::Tuesday,
        Weekday::Wed => IcuWeekday::Wednesday,
        Weekday::Thu => IcuWeekday::Thursday,
        Weekday::Fri => IcuWeekday::Friday,
        Weekday::Sat => IcuWeekday::Saturday,
        Weekday::Sun => IcuWeekday::Sunday,
    }
}

const WEEKDAYS: [Weekday; 7] = [
    Weekday::Mon,
    Weekday::Tue,
    Weekday::Wed,
    Weekday::Thu,
    Weekday::Fri,
    Weekday::Sat,
    Weekday::Sun,
];

pub fn week_info(cx: &App) -> Option<WeekInfo> {
    week(Language::App(cx))
}

pub fn week_info_for(locale: &str) -> Option<WeekInfo> {
    week(Language::Explicit(locale))
}

fn week(language: Language<'_>) -> Option<WeekInfo> {
    language.render(
        FormatterKind::Week,
        ("calendar", ()),
        |cache| &mut cache.week,
        |locale| {
            let info = WeekInformation::try_new(locale.into()).ok()?;
            let first = WEEKDAYS
                .into_iter()
                .find(|&day| icu_weekday(day) == info.first_weekday)?;
            Some(WeekInfo {
                first,
                weekend: WEEKDAYS.map(|day| info.weekend.contains(icu_weekday(day))),
            })
        },
        |info| info.copied(),
    )
}

/// An editable component of a civil date.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DateField {
    Year,
    Month,
    Day,
}

/// An editable component or a literal separator in the short date pattern.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DateFieldPart {
    Field(DateField),
    Literal(SharedString),
}

pub fn date_field_parts(cx: &App) -> Vec<DateFieldPart> {
    field_parts(Language::App(cx))
}

pub fn date_field_parts_for(locale: &str) -> Vec<DateFieldPart> {
    field_parts(Language::Explicit(locale))
}

fn field_parts(language: Language<'_>) -> Vec<DateFieldPart> {
    use DateFieldPart::{Field, Literal};
    language.render(
        FormatterKind::Date,
        ("field-parts", ()),
        |cache| &mut cache.date_parts,
        |locale| {
            let formatter = DateFormatter::try_new(locale.into(), YMD::short()).ok()?;
            // Consume the resolved ICU pattern's typed items. This preserves separators and
            // direction marks without parsing or guessing from a formatted date string.
            let sample = icu_date(NaiveDate::from_ymd_opt(2024, 11, 23).unwrap());
            let pattern: Pattern<'_> = formatter.format(&sample).pattern().into();
            let mut parts = Vec::new();
            let mut literal = String::new();
            for item in pattern.items.iter() {
                let field = match item {
                    PatternItem::Literal(ch) => {
                        literal.push(ch);
                        continue;
                    }
                    PatternItem::Field(field) => match field.symbol {
                        FieldSymbol::Year(_) => DateField::Year,
                        FieldSymbol::Month(_) => DateField::Month,
                        FieldSymbol::Day(Day::DayOfMonth) => DateField::Day,
                        _ => continue,
                    },
                };
                if !literal.is_empty() {
                    parts.push(Literal(std::mem::take(&mut literal).into()));
                }
                parts.push(Field(field));
            }
            if !literal.is_empty() {
                parts.push(Literal(literal.into()));
            }
            Some(parts)
        },
        |parts| {
            parts.cloned().unwrap_or_else(|| {
                vec![
                    Field(DateField::Year),
                    Literal("-".into()),
                    Field(DateField::Month),
                    Literal("-".into()),
                    Field(DateField::Day),
                ]
            })
        },
    )
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum WeekdayLength {
    /// Abbreviated names such as “Tue”.
    Short,
    /// CLDR short names such as “Tu”.
    Compact,
    Long,
}

pub fn format_weekday(cx: &App, day: Weekday, length: WeekdayLength) -> SharedString {
    weekday(Language::App(cx), day, length)
}

pub fn format_weekday_for(locale: &str, day: Weekday, length: WeekdayLength) -> SharedString {
    weekday(Language::Explicit(locale), day, length)
}

fn weekday(language: Language<'_>, day: Weekday, length: WeekdayLength) -> SharedString {
    let (style, fields) = match length {
        WeekdayLength::Short => ("weekday-short", E::short()),
        WeekdayLength::Compact => {
            let index = day.num_days_from_monday() as usize;
            return language.render(
                FormatterKind::Date,
                ("weekday-compact", ()),
                |cache| &mut cache.compact_weekdays,
                |locale| compact_weekdays(&Baked, locale),
                |names| {
                    names.map_or_else(
                        || ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"][index].into(),
                        |names| names[index].clone(),
                    )
                },
            );
        }
        WeekdayLength::Long => ("weekday-long", E::long()),
    };
    language.render(
        FormatterKind::Date,
        (style, length),
        |cache| &mut cache.weekdays,
        |locale| WeekdayFormatter::try_new(locale.into(), fields).ok(),
        |formatter| {
            formatter
                .map_or_else(
                    || {
                        let date =
                            NaiveDate::from_ymd_opt(2024, 1, day.number_from_monday()).unwrap();
                        date.format(if length == WeekdayLength::Short {
                            "%a"
                        } else {
                            "%A"
                        })
                        .to_string()
                    },
                    |formatter| formatter.format(&icu_weekday(day)).to_string(),
                )
                .into()
        },
    )
}

fn compact_weekdays(
    provider: &impl AllFixedCalendarFormattingDataMarkers<Gregorian, E>,
    locale: &Locale,
) -> Option<[SharedString; 7]> {
    let locale = locale.into();
    let payload = load_request(
        |request| {
            let mut response = provider.load(request).ok()?;
            // Select the weekday marker from the formatter provider's several data markers.
            response.payload = response.payload.cast::<WeekdayNamesV1>();
            Some(response.payload)
        },
        |request| {
            request.id.locale = &locale;
            request.id.marker_attributes = name_attr_for(Context::Format, Length::Short);
        },
    )?;
    let names = payload.get();
    let mut weekdays = [const { SharedString::new_static("") }; 7];
    for (name, day) in weekdays.iter_mut().zip(WEEKDAYS) {
        *name = names.get(icu_weekday(day))?.to_owned().into();
    }
    Some(weekdays)
}

fn load_request<T: Default, R>(load: impl FnOnce(T) -> R, configure: impl FnOnce(&mut T)) -> R {
    let mut request = T::default();
    configure(&mut request);
    load(request)
}

pub fn format_year_month(cx: &App, year: i32, month: u32) -> SharedString {
    year_month(Language::App(cx), year, month)
}

pub fn format_year_month_for(locale: &str, year: i32, month: u32) -> SharedString {
    year_month(Language::Explicit(locale), year, month)
}

fn year_month(language: Language<'_>, year: i32, month: u32) -> SharedString {
    let fallback = || format!("{year:04}-{month:02}");
    let Some(date) = NaiveDate::from_ymd_opt(year, month, 1) else {
        return fallback().into();
    };
    language.render(
        FormatterKind::Date,
        ("year-month", ()),
        |cache| &mut cache.month_years,
        |locale| MonthYearFormatter::try_new(locale.into(), YM::long()).ok(),
        |formatter| {
            formatter
                .map_or_else(fallback, |f| f.format(&icu_date(date)).to_string())
                .into()
        },
    )
}

pub fn format_full_date(cx: &App, date: NaiveDate) -> SharedString {
    full_date(Language::App(cx), date)
}

pub fn format_full_date_for(locale: &str, date: NaiveDate) -> SharedString {
    full_date(Language::Explicit(locale), date)
}

fn full_date(language: Language<'_>, date: NaiveDate) -> SharedString {
    language.render(
        FormatterKind::Date,
        ("full-date", ()),
        |cache| &mut cache.full_dates,
        |locale| FullFormatter::try_new(locale.into(), YMDE::long()).ok(),
        |formatter| {
            formatter
                .map_or_else(
                    || date.to_string(),
                    |formatter| formatter.format(&icu_date(date)).to_string(),
                )
                .into()
        },
    )
}

pub fn locale_digits(cx: &App) -> [char; 10] {
    digits(Language::App(cx))
}

pub fn locale_digits_for(locale: &str) -> [char; 10] {
    digits(Language::Explicit(locale))
}

fn digits(language: Language<'_>) -> [char; 10] {
    const ASCII: [char; 10] = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];
    language.render(
        FormatterKind::Number,
        ("digits", ()),
        |cache| &mut cache.digits,
        |locale| {
            let formatter =
                icu_decimal::DecimalFormatter::try_new(locale.into(), Default::default()).ok()?;
            Some(std::array::from_fn(|index| {
                formatter
                    .format_to_string(&(index as i32).into())
                    .chars()
                    .next()
                    .unwrap_or(ASCII[index])
            }))
        },
        |digits| digits.copied().unwrap_or(ASCII),
    )
}
