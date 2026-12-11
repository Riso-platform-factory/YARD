use super::DateRange;
use chrono::{Datelike, NaiveDate};
use gpui::{App, SharedString};
use std::collections::BTreeSet;
use yard_i18n::WeekInfo;

pub(super) const FIRST_DATE: NaiveDate = NaiveDate::from_ymd_opt(1, 1, 1).unwrap();
pub(super) const LAST_DATE: NaiveDate = NaiveDate::from_ymd_opt(9999, 12, 31).unwrap();

/// Inclusive date limits and optional date exclusions.
#[derive(Clone, Debug, Default)]
pub struct DateConstraints {
    min: Option<NaiveDate>,
    max: Option<NaiveDate>,
    disabled_dates: BTreeSet<NaiveDate>,
    no_weekends: bool,
}

impl DateConstraints {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn min(mut self, date: NaiveDate) -> Self {
        self.min = Some(date);
        self
    }

    pub fn max(mut self, date: NaiveDate) -> Self {
        self.max = Some(date);
        self
    }

    pub fn disabled_dates(mut self, dates: impl IntoIterator<Item = NaiveDate>) -> Self {
        self.disabled_dates = dates.into_iter().collect();
        self
    }

    pub fn no_weekends(mut self, excluded: bool) -> Self {
        self.no_weekends = excluded;
        self
    }

    pub(super) fn limits(&self) -> (NaiveDate, NaiveDate) {
        (
            self.min.unwrap_or(FIRST_DATE).max(FIRST_DATE),
            self.max.unwrap_or(LAST_DATE).min(LAST_DATE),
        )
    }

    pub(super) fn problem(&self, week: Option<WeekInfo>) -> Option<Refusal> {
        if self.min.zip(self.max).is_some_and(|(min, max)| min > max) {
            Some(Refusal::Reversed)
        } else if self.no_weekends && week.is_none() {
            Some(Refusal::MissingWeek)
        } else {
            None
        }
    }

    pub(super) fn check(&self, date: NaiveDate, week: Option<WeekInfo>) -> Result<(), Refusal> {
        if let Some(reason) = self.problem(week) {
            return Err(reason);
        }
        let (min, max) = self.limits();
        if date < min || date > max {
            Err(Refusal::Bounds)
        } else if self.disabled_dates.contains(&date) {
            Err(Refusal::Blackout)
        } else if self.no_weekends && week.is_some_and(|week| week.is_weekend(date.weekday())) {
            Err(Refusal::Weekend)
        } else {
            Ok(())
        }
    }

    pub(super) fn check_range(
        &self,
        range: DateRange,
        week: Option<WeekInfo>,
    ) -> Result<(), Refusal> {
        if range.start() > range.end() {
            return Err(Refusal::ReversedRange);
        }
        if let Some(reason) = self.problem(week) {
            return Err(reason);
        }
        let (min, max) = self.limits();
        if range.start() < min || range.end() > max {
            return Err(Refusal::Bounds);
        }
        let blackout = self
            .disabled_dates
            .range(range.start()..=range.end())
            .next()
            .copied();
        // Any excluded weekday in the range first occurs within seven days.
        if self.no_weekends
            && let Some(week) = week
        {
            let weekend = range
                .start()
                .iter_days()
                .take(7)
                .take_while(|&date| date <= range.end())
                .find(|date| week.is_weekend(date.weekday()));
            if weekend.is_some_and(|weekend| blackout.is_none_or(|date| weekend < date)) {
                return Err(Refusal::Weekend);
            }
        }
        blackout.map_or(Ok(()), |_| Err(Refusal::Blackout))
    }

    /// Returns the display reason, giving a disallowed endpoint its own day reason.
    pub(super) fn range_refusal(
        &self,
        range: DateRange,
        week: Option<WeekInfo>,
    ) -> Option<Refusal> {
        let reason = self.check_range(range, week).err()?;
        let interior = match reason {
            Refusal::Blackout => Refusal::RangeBlackout,
            Refusal::Weekend => Refusal::RangeWeekend,
            _ => return Some(reason),
        };
        Some(
            self.check(range.end(), week)
                .and_then(|()| self.check(range.start(), week))
                .err()
                .unwrap_or(interior),
        )
    }

    pub(super) fn first_allowed(&self, week: Option<WeekInfo>) -> Option<NaiveDate> {
        if self.problem(week).is_some() {
            return None;
        }
        let (min, max) = self.limits();
        min.iter_days()
            .take_while(|&date| date <= max)
            .find(|&date| self.check(date, week).is_ok())
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Refusal {
    Reversed,
    ReversedRange,
    MissingWeek,
    Bounds,
    Blackout,
    Weekend,
    RangeBlackout,
    RangeWeekend,
    Empty,
    Impossible,
}

impl Refusal {
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Reversed => "reversed",
            Self::ReversedRange => "range_reversed",
            Self::MissingWeek => "missing_week",
            Self::Bounds => "bounds",
            Self::Blackout => "blackout",
            Self::Weekend => "weekend",
            Self::RangeBlackout => "range_blackout",
            Self::RangeWeekend => "range_weekend",
            Self::Empty => "empty",
            Self::Impossible => "impossible",
        }
    }

    pub(super) fn message(self, cx: &App) -> SharedString {
        yard_i18n::t(cx, &format!("yard_ui.date_picker_{}", self.key()))
    }
}
