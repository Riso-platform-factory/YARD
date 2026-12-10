use super::{FormatterKind, cache::Language, civil::TimeFormatter};
use gpui::{App, SharedString};
use icu_datetime::{
    DateTimeFormatterPreferences,
    fieldsets::T,
    input::Time,
    preferences::HourCycle as IcuHourCycle,
    provider::{
        fields::{FieldSymbol, Hour},
        pattern::{PatternItem, runtime::Pattern},
    },
};

/// The hour numbering used by the locale's short time pattern.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HourCycle {
    /// 0 through 11 with AM/PM.
    H11,
    /// 1 through 12 with AM/PM.
    H12,
    /// 0 through 23.
    H23,
    /// 1 through 24. ICU4X 2.4 does not emit this cycle.
    H24,
}

/// An editable component of a minute-precision civil time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimeField {
    Hour,
    Minute,
    DayPeriod,
}

/// An editable component or literal separator in the short time pattern.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TimeFieldPart {
    Field(TimeField),
    Literal(SharedString),
}

pub fn hour_cycle(cx: &App) -> HourCycle {
    cycle(Language::App(cx))
}

pub fn hour_cycle_for(locale: &str) -> HourCycle {
    cycle(Language::Explicit(locale))
}

pub fn time_field_parts(cx: &App) -> Vec<TimeFieldPart> {
    field_parts(Language::App(cx))
}

pub fn time_field_parts_for(locale: &str) -> Vec<TimeFieldPart> {
    field_parts(Language::Explicit(locale))
}

/// Localized AM and PM labels, in that order.
pub fn day_period_labels(cx: &App) -> [SharedString; 2] {
    periods(Language::App(cx))
}

pub fn day_period_labels_for(locale: &str) -> [SharedString; 2] {
    periods(Language::Explicit(locale))
}

pub(super) struct ClockPattern {
    cycle: HourCycle,
    parts: Vec<TimeFieldPart>,
}

fn pattern<R>(language: Language<'_>, read: impl FnOnce(Option<&ClockPattern>) -> R) -> R {
    language.render(
        FormatterKind::Time,
        ("field-parts", ()),
        |cache| &mut cache.clock_pattern,
        |locale| {
            let formatter = TimeFormatter::try_new(locale.into(), T::hm()).ok()?;
            let sample = Time::start_of_day();
            let pattern: Pattern<'_> = formatter.format(&sample).pattern().into();
            let mut cycle = None;
            let mut parts = Vec::new();
            let mut literal = String::new();
            for item in pattern.items.iter() {
                let field = match item {
                    PatternItem::Literal(ch) => {
                        literal.push(ch);
                        continue;
                    }
                    PatternItem::Field(field) => match field.symbol {
                        FieldSymbol::Hour(hour) => {
                            cycle = Some(match hour {
                                Hour::H11 => HourCycle::H11,
                                Hour::H12 => HourCycle::H12,
                                Hour::H23 => HourCycle::H23,
                            });
                            TimeField::Hour
                        }
                        FieldSymbol::Minute => TimeField::Minute,
                        FieldSymbol::DayPeriod(_) => TimeField::DayPeriod,
                        _ => continue,
                    },
                };
                if !literal.is_empty() {
                    parts.push(TimeFieldPart::Literal(std::mem::take(&mut literal).into()));
                }
                parts.push(TimeFieldPart::Field(field));
            }
            if !literal.is_empty() {
                parts.push(TimeFieldPart::Literal(literal.into()));
            }
            Some(ClockPattern {
                cycle: cycle?,
                parts,
            })
        },
        read,
    )
}

fn cycle(language: Language<'_>) -> HourCycle {
    pattern(language, |pattern| {
        pattern.map_or(HourCycle::H23, |pattern| pattern.cycle)
    })
}

fn field_parts(language: Language<'_>) -> Vec<TimeFieldPart> {
    use TimeFieldPart::{Field, Literal};
    pattern(language, |pattern| match pattern {
        Some(pattern) => pattern.parts.clone(),
        None => vec![
            Field(TimeField::Hour),
            Literal(":".into()),
            Field(TimeField::Minute),
        ],
    })
}

fn periods(language: Language<'_>) -> [SharedString; 2] {
    language.render(
        FormatterKind::Time,
        ("day-periods", ()),
        |cache| &mut cache.day_periods,
        |locale| {
            let mut prefs = DateTimeFormatterPreferences::from(locale);
            prefs.hour_cycle = Some(IcuHourCycle::H12);
            let formatter = TimeFormatter::try_new(prefs, T::hm()).ok()?;
            Some([period_label(&formatter, 1)?, period_label(&formatter, 13)?])
        },
        |labels| {
            labels
                .cloned()
                .unwrap_or_else(|| ["AM".into(), "PM".into()])
        },
    )
}

// ICU's typed short-time pattern identifies the label. Peel off only the
// literal and numeric fields outside it, keeping the whole localized label.
fn period_label(formatter: &TimeFormatter, hour: u8) -> Option<SharedString> {
    let sample = Time::try_new(hour, 23, 0, 0).ok()?;
    let formatted = formatter.format(&sample);
    let pattern: Pattern<'_> = formatted.pattern().into();
    let text = formatted.to_string();
    let mut label = text.as_str();
    for item in pattern.items.iter() {
        match item {
            PatternItem::Literal(ch) => label = label.strip_prefix(ch)?,
            PatternItem::Field(field) => match field.symbol {
                FieldSymbol::DayPeriod(_) => break,
                FieldSymbol::Hour(_) | FieldSymbol::Minute => {
                    label = label.trim_start_matches(char::is_numeric)
                }
                _ => return None,
            },
        }
    }
    for item in pattern.items.iter().rev() {
        match item {
            PatternItem::Literal(ch) => label = label.strip_suffix(ch)?,
            PatternItem::Field(field) => match field.symbol {
                FieldSymbol::DayPeriod(_) => return (!label.is_empty()).then(|| label.into()),
                FieldSymbol::Hour(_) | FieldSymbol::Minute => {
                    label = label.trim_end_matches(char::is_numeric)
                }
                _ => return None,
            },
        }
    }
    None
}
