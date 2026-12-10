#![cfg(feature = "dev")]

//! Isolated-process local time zone (DST winter vs. summer) and leap-second tests for
//! `yard_i18n/formats`.
//!
//! This file holds a single test so `TZ` can be set before any thread or `chrono::Local`
//! lookup reads the process environment.

use chrono::{NaiveDate, NaiveTime, Timelike};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use yard_i18n::{
    DateLength, TimeLength, format_date_time_for, format_time_for, to_local_date_time,
};

fn normalize_spaces(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_whitespace() { ' ' } else { ch })
        .collect()
}

#[test]
fn local_time_respects_dst_winter_and_summer_offsets_and_converts_leap_seconds() {
    #[cfg(unix)]
    {
        let zone = if std::path::Path::new("/usr/share/zoneinfo/Europe/Berlin").exists() {
            "Europe/Berlin"
        } else {
            "CET-1CEST,M3.5.0,M10.5.0/3"
        };
        // SAFETY: this binary holds a single test and has spawned no threads before setting `TZ`.
        unsafe { std::env::set_var("TZ", zone) };
    }

    let winter_utc = SystemTime::from(
        NaiveDate::from_ymd_opt(2024, 1, 15)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap()
            .and_utc(),
    );
    let summer_utc = SystemTime::from(
        NaiveDate::from_ymd_opt(2024, 7, 15)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap()
            .and_utc(),
    );

    let winter_local = to_local_date_time(winter_utc);
    let summer_local = to_local_date_time(summer_utc);

    #[cfg(unix)]
    {
        // Europe/Berlin is CET (UTC+01:00) in January and CEST (UTC+02:00) in July.
        assert_eq!(
            winter_local.date(),
            NaiveDate::from_ymd_opt(2024, 1, 15).unwrap()
        );
        assert_eq!(winter_local.time().hour(), 13);
        assert_eq!(
            winter_local.time(),
            NaiveTime::from_hms_opt(13, 0, 0).unwrap()
        );

        assert_eq!(
            summer_local.date(),
            NaiveDate::from_ymd_opt(2024, 7, 15).unwrap()
        );
        assert_eq!(summer_local.time().hour(), 14);
        assert_eq!(
            summer_local.time(),
            NaiveTime::from_hms_opt(14, 0, 0).unwrap()
        );

        // Day-boundary rollover differs between winter (+1h) and summer (+2h).
        let winter_late_utc = SystemTime::from(
            NaiveDate::from_ymd_opt(2024, 1, 15)
                .unwrap()
                .and_hms_opt(23, 30, 0)
                .unwrap()
                .and_utc(),
        );
        let winter_rolled = to_local_date_time(winter_late_utc);
        assert_eq!(
            winter_rolled.date(),
            NaiveDate::from_ymd_opt(2024, 1, 16).unwrap()
        );
        assert_eq!(winter_rolled.time().hour(), 0);

        let summer_late_utc = SystemTime::from(
            NaiveDate::from_ymd_opt(2024, 7, 15)
                .unwrap()
                .and_hms_opt(22, 30, 0)
                .unwrap()
                .and_utc(),
        );
        let summer_rolled = to_local_date_time(summer_late_utc);
        assert_eq!(
            summer_rolled.date(),
            NaiveDate::from_ymd_opt(2024, 7, 16).unwrap()
        );
        assert_eq!(summer_rolled.time().hour(), 0);
    }

    #[cfg(not(unix))]
    {
        assert_eq!(
            winter_local,
            chrono::DateTime::<chrono::Utc>::from(winter_utc)
                .with_timezone(&chrono::Local)
                .naive_local()
        );
        assert_eq!(
            summer_local,
            chrono::DateTime::<chrono::Utc>::from(summer_utc)
                .with_timezone(&chrono::Local)
                .naive_local()
        );
    }

    // Leap second: both `SystemTime` around the 2016-12-31 leap-second edge and Chrono's
    // leap-second civil representation (second 59 + >= 1_000_000_000 ns) convert without panic.
    let leap_edge_instant = UNIX_EPOCH + Duration::new(1_483_228_799, 999_999_999);
    let leap_edge_local = to_local_date_time(leap_edge_instant);
    assert!(!format_date_time_for("en", leap_edge_local, DateLength::Medium).is_empty());

    let leap_date = NaiveDate::from_ymd_opt(2016, 12, 31).unwrap();
    for leap_time in [
        NaiveTime::from_hms_milli_opt(23, 59, 59, 1_000).unwrap(),
        NaiveTime::from_hms_nano_opt(23, 59, 59, 1_999_999_999).unwrap(),
    ] {
        let leap_dt = leap_date.and_time(leap_time);

        assert_eq!(
            format_time_for("vi", leap_time, TimeLength::Short).as_str(),
            "23:59"
        );
        assert_eq!(
            format_time_for("vi", leap_time, TimeLength::Medium).as_str(),
            "23:59:60"
        );
        assert_eq!(
            normalize_spaces(&format_time_for("en", leap_time, TimeLength::Medium)),
            "11:59:60 PM"
        );

        for length in [DateLength::Short, DateLength::Medium, DateLength::Long] {
            let en_dt = normalize_spaces(&format_date_time_for("en", leap_dt, length));
            let vi_dt = format_date_time_for("vi", leap_dt, length);
            assert!(!en_dt.is_empty() && !vi_dt.is_empty());
            if matches!(length, DateLength::Medium | DateLength::Long) {
                assert!(
                    en_dt.contains("11:59:60 PM"),
                    "expected leap second 60 in en {length:?} date-time, got {en_dt:?}"
                );
                assert!(
                    vi_dt.contains("23:59:60"),
                    "expected leap second 60 in vi {length:?} date-time, got {vi_dt:?}"
                );
            }
        }
    }
}
