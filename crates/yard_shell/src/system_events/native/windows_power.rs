use super::*;
use crate::system_events::system_events_parsers::{
    parse_windows_power_saver_flag, reconcile_windows_power_source,
};
use std::time::Instant;

#[derive(Clone, Copy)]
pub(super) enum Setting {
    Source,
    Saver,
}

#[derive(Clone, Copy, Default)]
pub(super) struct PowerValues {
    pub(super) source: Option<Option<PowerSource>>,
    pub(super) saver: Option<Option<bool>>,
}

pub(super) trait Registration {
    fn values(&self) -> PowerValues;
}

pub(super) struct PowerObservation<R> {
    source: Option<R>,
    saver: Option<R>,
    previous_source: Option<(PowerSource, Instant)>,
    retry_source: Instant,
    retry_saver: Instant,
}

impl<R: Registration> PowerObservation<R> {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            source: None,
            saver: None,
            previous_source: None,
            retry_source: now,
            retry_saver: now,
        }
    }

    pub(super) fn update(
        &mut self,
        now: Instant,
        wake: bool,
        changed: bool,
        mut register: impl FnMut(Setting) -> Option<R>,
        snapshot: impl FnOnce() -> Option<(u8, u8, u8)>,
    ) -> Option<Readings> {
        let mut refresh = wake || changed;
        if self.previous_source.is_some_and(|(_, until)| now >= until) {
            self.previous_source = None;
            refresh = true;
        }
        if self
            .source
            .as_ref()
            .map_or(now >= self.retry_source, |_| wake)
        {
            if let Some(prior) = self
                .source
                .as_ref()
                .and_then(|registration| registration.values().source.flatten())
            {
                self.previous_source = Some((prior, now + DEADLINE));
            }
            self.source = register(Setting::Source);
            if self.source.is_none() {
                self.previous_source = None;
            }
            self.retry_source = now + RETRY;
            refresh = true;
        }
        if self
            .saver
            .as_ref()
            .map_or(now >= self.retry_saver, |_| wake)
        {
            self.saver = register(Setting::Saver);
            self.retry_saver = now + RETRY;
            refresh = true;
        }
        if !refresh {
            return None;
        }

        let status = (self.source.is_some() || self.saver.is_some())
            .then(snapshot)
            .flatten();
        let power_source = self.source.as_ref().and_then(|registration| {
            let detailed = if let Some(current) = registration.values().source {
                self.previous_source = None;
                current
            } else {
                self.previous_source.map(|(reading, _)| reading)
            };
            status.map_or(detailed, |(ac, battery, _)| {
                reconcile_windows_power_source(ac, battery, detailed)
            })
        });
        let power_saver = self.saver.as_ref().and_then(|registration| {
            registration.values().saver.unwrap_or_else(|| {
                status.and_then(|(_, _, saver)| parse_windows_power_saver_flag(saver))
            })
        });
        Some(Readings {
            power_source: Some(power_source.into()),
            power_saver: Some(power_saver.into()),
            ..Readings::default()
        })
    }

    pub(super) fn next(&self) -> Option<Instant> {
        [
            self.source.is_none().then_some(self.retry_source),
            self.saver.is_none().then_some(self.retry_saver),
            self.previous_source.map(|(_, until)| until),
        ]
        .into_iter()
        .flatten()
        .min()
    }
}
