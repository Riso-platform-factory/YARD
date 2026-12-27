//! Locale-aware formatters, time conversion, caching, and fallback tests for `yard_i18n/formats`.

use chrono::{FixedOffset, NaiveDate, NaiveDateTime, NaiveTime};
use gpui::TestAppContext;
use serde_json::json;
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_i18n::{
    DateLength, Decimal, FormatterKind, RelativeUnit, TimeLength, format_date, format_date_for,
    format_date_time, format_date_time_for, format_list, format_list_for, format_number,
    format_number_for, format_relative, format_relative_amount, format_relative_amount_for,
    format_relative_for, format_time, format_time_for, formatter_build_count_for_tests, init,
    locale, register, set_formatter_provider_failure_for_tests, set_system_locale_for_tests,
    to_date_time_with_offset, to_local_date_time,
};
use yard_settings::WriteOutcome;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-i18n-formats-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn setup(cx: &mut TestAppContext, locales: &[&str]) -> TempDir {
    let dir = TempDir::new();
    let path = dir.path().join("settings.json");
    fs::write(&path, "{}").unwrap();
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, path);
        init(cx);
        set_system_locale_for_tests(cx, None);
        for tag in locales {
            register(cx, "app", tag, r#"{"hello": "ok"}"#).unwrap();
        }
    });
    dir
}

fn set_language(cx: &mut TestAppContext, tag: Option<&str>) {
    let value = tag.map_or_else(|| json!(null), |tag| json!(tag));
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", value));
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let outcome = slot.borrow_mut().take().expect("task did not complete");
    assert_eq!(outcome, WriteOutcome::Written);
}

fn decimal(text: &str) -> Decimal {
    text.parse::<Decimal>()
        .unwrap_or_else(|error| panic!("valid fixed decimal {text:?}: {error}"))
}

/// Normalizes Unicode whitespace (such as CLDR's U+202F narrow no-break space before AM/PM)
/// to ASCII space for comparisons where spacing character differs across CLDR revisions.
fn normalize_spaces(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_whitespace() { ' ' } else { ch })
        .collect()
}

fn reference_instant() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_700_000_000)
}

fn leap_day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, 2, 29).unwrap()
}

fn afternoon_time() -> NaiveTime {
    NaiveTime::from_hms_opt(14, 5, 9).unwrap()
}

fn leap_afternoon() -> NaiveDateTime {
    leap_day().and_time(afternoon_time())
}

fn assert_en_short_leap_date(text: &str) {
    assert!(
        matches!(text, "2/29/24" | "2/29/2024" | "02/29/24" | "02/29/2024"),
        "expected en short numeric month-first leap day, got {text:?}"
    );
}

fn assert_day_first_short_leap_date(locale_tag: &str, text: &str) {
    assert!(
        matches!(text, "29/02/2024" | "29/02/24" | "29/2/2024" | "29/2/24"),
        "expected {locale_tag} short numeric day-first leap day, got {text:?}"
    );
}

fn assert_vi_medium_leap_date(text: &str) {
    let lower = text.to_lowercase();
    let day_pos = lower
        .find("29")
        .unwrap_or_else(|| panic!("expected day 29 in vi medium date {text:?}"));
    let month_pos = lower
        .find("thg 2")
        .unwrap_or_else(|| panic!("expected abbreviated month 'thg 2' in vi medium date {text:?}"));
    let year_pos = lower
        .find("2024")
        .unwrap_or_else(|| panic!("expected year 2024 in vi medium date {text:?}"));
    assert!(
        day_pos < month_pos && month_pos < year_pos,
        "expected day < month < year in vi medium date {text:?}"
    );
}

fn assert_vi_long_leap_date(text: &str) {
    let lower = text.to_lowercase();
    let day_pos = lower
        .find("29")
        .unwrap_or_else(|| panic!("expected day 29 in vi long date {text:?}"));
    let month_pos = lower
        .find("tháng 2")
        .unwrap_or_else(|| panic!("expected full month 'tháng 2' in vi long date {text:?}"));
    let year_pos = lower
        .find("2024")
        .unwrap_or_else(|| panic!("expected year 2024 in vi long date {text:?}"));
    assert!(
        day_pos < month_pos && month_pos < year_pos,
        "expected day < month < year in vi long date {text:?}"
    );
    assert!(
        !lower.contains("thg"),
        "vi long date must use full month name, got {text:?}"
    );
}

#[test]
fn pure_numbers_format_signed_large_zero_and_trailing_zeros() {
    let large: i64 = 9_007_199_254_740_993; // 2^53 + 1: exact beyond f64 precision

    for tag in ["en", "en-GB"] {
        assert_eq!(format_number_for(tag, 0).as_str(), "0");
        assert_eq!(format_number_for(tag, -42).as_str(), "-42");
        assert_eq!(format_number_for(tag, 1_234_567).as_str(), "1,234,567");
        assert_eq!(format_number_for(tag, -1_234_567).as_str(), "-1,234,567");
        assert_eq!(
            format_number_for(tag, large).as_str(),
            "9,007,199,254,740,993"
        );
        assert_eq!(
            format_number_for(tag, -large).as_str(),
            "-9,007,199,254,740,993"
        );
        assert_eq!(
            format_number_for(tag, decimal("1234567.50")).as_str(),
            "1,234,567.50"
        );
        assert_eq!(format_number_for(tag, decimal("-0.50")).as_str(), "-0.50");
        assert_eq!(format_number_for(tag, decimal("0.00")).as_str(), "0.00");
    }

    assert_eq!(format_number_for("vi", 0).as_str(), "0");
    assert_eq!(format_number_for("vi", -42).as_str(), "-42");
    assert_eq!(format_number_for("vi", 1_234_567).as_str(), "1.234.567");
    assert_eq!(format_number_for("vi", -1_234_567).as_str(), "-1.234.567");
    assert_eq!(
        format_number_for("vi", large).as_str(),
        "9.007.199.254.740.993"
    );
    assert_eq!(
        format_number_for("vi", -large).as_str(),
        "-9.007.199.254.740.993"
    );
    assert_eq!(
        format_number_for("vi", decimal("1234567.50")).as_str(),
        "1.234.567,50"
    );
    assert_eq!(format_number_for("vi", decimal("-0.50")).as_str(), "-0,50");
    assert_eq!(format_number_for("vi", decimal("0.00")).as_str(), "0,00");

    // Malformed locale tags fall back cleanly to English without panicking.
    assert_eq!(
        format_number_for("not a locale!!!", 1_234_567).as_str(),
        "1,234,567"
    );
}

#[test]
fn pure_dates_cover_three_lengths_and_leap_day() {
    let d = leap_day();

    let en_short = format_date_for("en", d, DateLength::Short);
    let en_medium = format_date_for("en", d, DateLength::Medium);
    let en_long = format_date_for("en", d, DateLength::Long);
    assert_en_short_leap_date(&en_short);
    assert_eq!(en_medium.as_str(), "Feb 29, 2024");
    assert_eq!(en_long.as_str(), "February 29, 2024");
    assert_ne!(en_short, en_medium);
    assert_ne!(en_medium, en_long);

    let gb_short = format_date_for("en-GB", d, DateLength::Short);
    let gb_medium = format_date_for("en-GB", d, DateLength::Medium);
    let gb_long = format_date_for("en-GB", d, DateLength::Long);
    assert_day_first_short_leap_date("en-GB", &gb_short);
    assert_ne!(gb_short, en_short, "en-GB short date must be day-first");
    assert_eq!(gb_medium.as_str(), "29 Feb 2024");
    assert_eq!(gb_long.as_str(), "29 February 2024");
    assert_ne!(gb_short, gb_medium);
    assert_ne!(gb_medium, gb_long);

    let vi_short = format_date_for("vi", d, DateLength::Short);
    let vi_medium = format_date_for("vi", d, DateLength::Medium);
    let vi_long = format_date_for("vi", d, DateLength::Long);
    assert_day_first_short_leap_date("vi", &vi_short);
    assert_vi_medium_leap_date(&vi_medium);
    assert_vi_long_leap_date(&vi_long);
    assert_ne!(vi_short, vi_medium);
    assert_ne!(vi_medium, vi_long);
}

#[test]
fn pure_times_follow_locale_hour_cycle_and_length() {
    let pm = afternoon_time();
    let am = NaiveTime::from_hms_opt(9, 5, 9).unwrap();

    // en: 12-hour clock
    assert_eq!(
        normalize_spaces(&format_time_for("en", pm, TimeLength::Short)),
        "2:05 PM"
    );
    assert_eq!(
        normalize_spaces(&format_time_for("en", pm, TimeLength::Medium)),
        "2:05:09 PM"
    );
    assert_eq!(
        normalize_spaces(&format_time_for("en", am, TimeLength::Short)),
        "9:05 AM"
    );
    assert_eq!(
        normalize_spaces(&format_time_for("en", am, TimeLength::Medium)),
        "9:05:09 AM"
    );

    // en-GB and vi: 24-hour clock
    for tag in ["en-GB", "vi"] {
        assert_eq!(
            format_time_for(tag, pm, TimeLength::Short).as_str(),
            "14:05"
        );
        assert_eq!(
            format_time_for(tag, pm, TimeLength::Medium).as_str(),
            "14:05:09"
        );
    }
}

#[test]
fn pure_date_times_cover_three_lengths_and_locale_conventions() {
    let dt = leap_afternoon();

    // en: month-first date + 12-hour time (Short without seconds, Medium/Long with seconds)
    let en_short = normalize_spaces(&format_date_time_for("en", dt, DateLength::Short));
    let en_medium = normalize_spaces(&format_date_time_for("en", dt, DateLength::Medium));
    let en_long = normalize_spaces(&format_date_time_for("en", dt, DateLength::Long));
    assert!(
        en_short.contains("2/29") && en_short.contains("2:05 PM") && !en_short.contains(":09"),
        "unexpected en short date-time: {en_short:?}"
    );
    assert!(
        en_medium.contains("Feb 29, 2024") && en_medium.contains("2:05:09 PM"),
        "unexpected en medium date-time: {en_medium:?}"
    );
    assert!(
        en_long.contains("February 29, 2024") && en_long.contains("2:05:09 PM"),
        "unexpected en long date-time: {en_long:?}"
    );
    assert_ne!(en_short, en_medium);
    assert_ne!(en_medium, en_long);

    // en-GB: day-first date + 24-hour time
    let gb_short = format_date_time_for("en-GB", dt, DateLength::Short);
    let gb_medium = format_date_time_for("en-GB", dt, DateLength::Medium);
    let gb_long = format_date_time_for("en-GB", dt, DateLength::Long);
    assert!(
        (gb_short.contains("29/02") || gb_short.contains("29/2"))
            && gb_short.contains("14:05")
            && !gb_short.contains(":09")
            && !gb_short.contains("PM"),
        "unexpected en-GB short date-time: {gb_short:?}"
    );
    assert!(
        gb_medium.contains("29 Feb 2024")
            && gb_medium.contains("14:05:09")
            && !gb_medium.contains("PM"),
        "unexpected en-GB medium date-time: {gb_medium:?}"
    );
    assert!(
        gb_long.contains("29 February 2024")
            && gb_long.contains("14:05:09")
            && !gb_long.contains("PM"),
        "unexpected en-GB long date-time: {gb_long:?}"
    );
    assert_ne!(gb_short, gb_medium);
    assert_ne!(gb_medium, gb_long);

    // vi: day-first date + 24-hour time
    let vi_short = format_date_time_for("vi", dt, DateLength::Short);
    let vi_medium = format_date_time_for("vi", dt, DateLength::Medium);
    let vi_long = format_date_time_for("vi", dt, DateLength::Long);
    assert!(
        (vi_short.contains("29/02") || vi_short.contains("29/2"))
            && vi_short.contains("14:05")
            && !vi_short.contains(":09")
            && !vi_short.contains("PM"),
        "unexpected vi short date-time: {vi_short:?}"
    );
    assert!(
        vi_medium.to_lowercase().contains("thg 2")
            && vi_medium.contains("29")
            && vi_medium.contains("2024")
            && vi_medium.contains("14:05:09"),
        "unexpected vi medium date-time: {vi_medium:?}"
    );
    assert!(
        vi_long.to_lowercase().contains("tháng 2")
            && vi_long.contains("29")
            && vi_long.contains("2024")
            && vi_long.contains("14:05:09"),
        "unexpected vi long date-time: {vi_long:?}"
    );
    assert_ne!(vi_short, vi_medium);
    assert_ne!(vi_medium, vi_long);
}

#[test]
fn pure_relative_times_cover_zero_boundaries_and_calendar_amounts() {
    let r = reference_instant();

    // Zero and sub-second deltas in both directions -> automatic "now".
    for delta in [Duration::ZERO, Duration::from_millis(999)] {
        for tag in ["en", "en-GB"] {
            assert_eq!(format_relative_for(tag, r - delta, r).as_str(), "now");
            assert_eq!(format_relative_for(tag, r + delta, r).as_str(), "now");
        }
        assert_eq!(format_relative_for("vi", r - delta, r).as_str(), "bây giờ");
        assert_eq!(format_relative_for("vi", r + delta, r).as_str(), "bây giờ");
    }

    // Symmetric unit boundaries for seconds, minutes, hours, days, and weeks (numeric forms).
    let boundaries: &[(Duration, &str, &str, &str, &str)] = &[
        (
            Duration::from_secs(1),
            "1 second ago",
            "in 1 second",
            "1 giây trước",
            "sau 1 giây nữa",
        ),
        (
            Duration::from_secs(59) + Duration::from_millis(999),
            "59 seconds ago",
            "in 59 seconds",
            "59 giây trước",
            "sau 59 giây nữa",
        ),
        (
            Duration::from_secs(60),
            "1 minute ago",
            "in 1 minute",
            "1 phút trước",
            "sau 1 phút nữa",
        ),
        (
            Duration::from_secs(180),
            "3 minutes ago",
            "in 3 minutes",
            "3 phút trước",
            "sau 3 phút nữa",
        ),
        (
            Duration::from_secs(3_599),
            "59 minutes ago",
            "in 59 minutes",
            "59 phút trước",
            "sau 59 phút nữa",
        ),
        (
            Duration::from_secs(3_600),
            "1 hour ago",
            "in 1 hour",
            "1 giờ trước",
            "sau 1 giờ nữa",
        ),
        (
            Duration::from_secs(7_200),
            "2 hours ago",
            "in 2 hours",
            "2 giờ trước",
            "sau 2 giờ nữa",
        ),
        (
            Duration::from_secs(86_399),
            "23 hours ago",
            "in 23 hours",
            "23 giờ trước",
            "sau 23 giờ nữa",
        ),
        (
            Duration::from_secs(86_400),
            "1 day ago",
            "in 1 day",
            "1 ngày trước",
            "sau 1 ngày nữa",
        ),
        (
            Duration::from_secs(604_799),
            "6 days ago",
            "in 6 days",
            "6 ngày trước",
            "sau 6 ngày nữa",
        ),
        (
            Duration::from_secs(604_800),
            "1 week ago",
            "in 1 week",
            "1 tuần trước",
            "sau 1 tuần nữa",
        ),
        // Beyond 4 weeks stays in weeks rather than guessing month length.
        (
            Duration::from_secs(35 * 86_400),
            "5 weeks ago",
            "in 5 weeks",
            "5 tuần trước",
            "sau 5 tuần nữa",
        ),
        (
            Duration::from_secs(60 * 86_400),
            "8 weeks ago",
            "in 8 weeks",
            "8 tuần trước",
            "sau 8 tuần nữa",
        ),
    ];

    for &(delta, en_past, en_future, vi_past, vi_future) in boundaries {
        for tag in ["en", "en-GB"] {
            assert_eq!(format_relative_for(tag, r - delta, r).as_str(), en_past);
            assert_eq!(format_relative_for(tag, r + delta, r).as_str(), en_future);
        }
        assert_eq!(format_relative_for("vi", r - delta, r).as_str(), vi_past);
        assert_eq!(format_relative_for("vi", r + delta, r).as_str(), vi_future);
    }

    // Calendar months and years via `format_relative_amount_for`.
    let amounts: &[(i64, RelativeUnit, &str, &str)] = &[
        (-1, RelativeUnit::Month, "1 month ago", "1 tháng trước"),
        (1, RelativeUnit::Month, "in 1 month", "sau 1 tháng nữa"),
        (-3, RelativeUnit::Month, "3 months ago", "3 tháng trước"),
        (3, RelativeUnit::Month, "in 3 months", "sau 3 tháng nữa"),
        (-1, RelativeUnit::Year, "1 year ago", "1 năm trước"),
        (1, RelativeUnit::Year, "in 1 year", "sau 1 năm nữa"),
        (-2, RelativeUnit::Year, "2 years ago", "2 năm trước"),
        (2, RelativeUnit::Year, "in 2 years", "sau 2 năm nữa"),
    ];

    for &(amount, unit, en_expected, vi_expected) in amounts {
        for tag in ["en", "en-GB"] {
            assert_eq!(
                format_relative_amount_for(tag, amount, unit).as_str(),
                en_expected
            );
        }
        assert_eq!(
            format_relative_amount_for("vi", amount, unit).as_str(),
            vi_expected
        );
    }
}

#[test]
fn pure_lists_cover_zero_to_three_items() {
    for tag in ["en", "en-GB", "vi"] {
        assert_eq!(format_list_for(tag, &[]).as_str(), "");
        assert_eq!(format_list_for(tag, &["Alpha"]).as_str(), "Alpha");
    }

    assert_eq!(
        format_list_for("en", &["Alpha", "Beta"]).as_str(),
        "Alpha and Beta"
    );
    assert_eq!(
        format_list_for("en-GB", &["Alpha", "Beta"]).as_str(),
        "Alpha and Beta"
    );
    assert_eq!(
        format_list_for("vi", &["Alpha", "Beta"]).as_str(),
        "Alpha và Beta"
    );

    assert_eq!(
        format_list_for("en", &["Alpha", "Beta", "Gamma"]).as_str(),
        "Alpha, Beta, and Gamma"
    );
    let en_gb_three = format_list_for("en-GB", &["Alpha", "Beta", "Gamma"]);
    assert!(
        matches!(
            en_gb_three.as_str(),
            "Alpha, Beta and Gamma" | "Alpha, Beta, and Gamma"
        ),
        "unexpected en-GB 3-item conjunction list: {en_gb_three:?}"
    );
    assert_eq!(
        format_list_for("vi", &["Alpha", "Beta", "Gamma"]).as_str(),
        "Alpha, Beta và Gamma"
    );
}

#[test]
fn utc_instant_with_fixed_offset_rolls_across_local_day_boundaries() {
    // 2024-02-29 22:30:00 UTC -> 2024-03-01 05:30:00 at UTC+07:00 (next local day).
    let late_leap_utc = UNIX_EPOCH + Duration::from_secs(1_709_245_800);
    let plus_7 = FixedOffset::east_opt(7 * 3_600).unwrap();
    let local_next_day = to_date_time_with_offset(late_leap_utc, plus_7);
    assert_eq!(
        local_next_day.date(),
        NaiveDate::from_ymd_opt(2024, 3, 1).unwrap()
    );
    assert_eq!(
        local_next_day.time(),
        NaiveTime::from_hms_opt(5, 30, 0).unwrap()
    );
    assert_eq!(
        format_date_for("en", local_next_day.date(), DateLength::Long).as_str(),
        "March 1, 2024"
    );
    assert_eq!(
        format_date_for("en-GB", local_next_day.date(), DateLength::Long).as_str(),
        "1 March 2024"
    );
    assert!(
        format_date_for("vi", local_next_day.date(), DateLength::Long)
            .to_lowercase()
            .contains("tháng 3"),
        "UTC+07 rollover must format as March in Vietnamese"
    );
    assert_eq!(
        format_time_for("vi", local_next_day.time(), TimeLength::Short).as_str(),
        "05:30"
    );

    // 2024-03-01 02:15:00 UTC -> 2024-02-29 21:15:00 at UTC-05:00 (previous local day: leap day).
    let early_march_utc = UNIX_EPOCH + Duration::from_secs(1_709_259_300);
    let minus_5 = FixedOffset::west_opt(5 * 3_600).unwrap();
    let local_prev_day = to_date_time_with_offset(early_march_utc, minus_5);
    assert_eq!(local_prev_day.date(), leap_day());
    assert_eq!(
        local_prev_day.time(),
        NaiveTime::from_hms_opt(21, 15, 0).unwrap()
    );
    assert_eq!(
        format_date_for("en", local_prev_day.date(), DateLength::Medium).as_str(),
        "Feb 29, 2024"
    );
    assert_eq!(
        normalize_spaces(&format_time_for(
            "en",
            local_prev_day.time(),
            TimeLength::Short
        )),
        "9:15 PM"
    );

    // Different offsets for winter vs summer instants yield distinct local wall times.
    let winter_offset = FixedOffset::west_opt(5 * 3_600).unwrap();
    let summer_offset = FixedOffset::west_opt(4 * 3_600).unwrap();
    let winter_local = to_date_time_with_offset(early_march_utc, winter_offset);
    let summer_local = to_date_time_with_offset(early_march_utc, summer_offset);
    assert_ne!(winter_local.time(), summer_local.time());

    // Application-edge `chrono::Local` conversion returns a civil value that formats cleanly.
    let host_local = to_local_date_time(late_leap_utc);
    assert!(!format_date_time_for("en", host_local, DateLength::Medium).is_empty());
}

#[gpui::test]
fn cx_formatters_follow_resolved_language_across_en_en_gb_and_vi(cx: &mut TestAppContext) {
    let _dir = setup(cx, &["en", "en-GB", "vi"]);
    let d = leap_day();
    let tm = afternoon_time();
    let dt = leap_afternoon();
    let r = reference_instant();

    // 1. Default resolved language: en
    cx.read(|cx| {
        assert_eq!(locale(cx).as_str(), "en");
        assert_eq!(format_number(cx, 1_234_567).as_str(), "1,234,567");
        assert_eq!(
            format_number(cx, decimal("1234567.50")).as_str(),
            "1,234,567.50"
        );
        assert_eq!(
            format_date(cx, d, DateLength::Long).as_str(),
            "February 29, 2024"
        );
        assert_eq!(
            normalize_spaces(&format_time(cx, tm, TimeLength::Short)),
            "2:05 PM"
        );
        assert_eq!(
            normalize_spaces(&format_time(cx, tm, TimeLength::Medium)),
            "2:05:09 PM"
        );
        let en_dt = normalize_spaces(&format_date_time(cx, dt, DateLength::Medium));
        assert!(en_dt.contains("Feb 29, 2024") && en_dt.contains("2:05:09 PM"));
        assert_eq!(
            format_relative(cx, r - Duration::from_secs(180), r).as_str(),
            "3 minutes ago"
        );
        assert_eq!(format_relative(cx, r, r).as_str(), "now");
        assert_eq!(
            format_relative_amount(cx, -2, RelativeUnit::Year).as_str(),
            "2 years ago"
        );
        assert_eq!(format_list(cx, &["A", "B", "C"]).as_str(), "A, B, and C");
    });

    // 2. Switch to en-GB
    set_language(cx, Some("en-GB"));
    cx.read(|cx| {
        assert_eq!(locale(cx).as_str(), "en-GB");
        assert_eq!(format_number(cx, 1_234_567).as_str(), "1,234,567");
        assert_day_first_short_leap_date("en-GB", &format_date(cx, d, DateLength::Short));
        assert_eq!(
            format_date(cx, d, DateLength::Long).as_str(),
            "29 February 2024"
        );
        assert_eq!(format_time(cx, tm, TimeLength::Short).as_str(), "14:05");
        assert_eq!(format_time(cx, tm, TimeLength::Medium).as_str(), "14:05:09");
        let gb_dt = format_date_time(cx, dt, DateLength::Medium);
        assert!(gb_dt.contains("29 Feb 2024") && gb_dt.contains("14:05:09"));
        assert_eq!(
            format_relative(cx, r + Duration::from_secs(7_200), r).as_str(),
            "in 2 hours"
        );
        assert_eq!(
            format_relative_amount(cx, 3, RelativeUnit::Month).as_str(),
            "in 3 months"
        );
        assert_eq!(format_list(cx, &["A", "B"]).as_str(), "A and B");
    });

    // 3. Switch to vi
    set_language(cx, Some("vi"));
    cx.read(|cx| {
        assert_eq!(locale(cx).as_str(), "vi");
        assert_eq!(format_number(cx, 1_234_567).as_str(), "1.234.567");
        assert_eq!(
            format_number(cx, decimal("1234567.50")).as_str(),
            "1.234.567,50"
        );
        assert_day_first_short_leap_date("vi", &format_date(cx, d, DateLength::Short));
        assert_vi_medium_leap_date(&format_date(cx, d, DateLength::Medium));
        assert_vi_long_leap_date(&format_date(cx, d, DateLength::Long));
        assert_eq!(format_time(cx, tm, TimeLength::Short).as_str(), "14:05");
        assert_eq!(format_time(cx, tm, TimeLength::Medium).as_str(), "14:05:09");
        let vi_dt = format_date_time(cx, dt, DateLength::Long);
        assert!(
            vi_dt.to_lowercase().contains("tháng 2") && vi_dt.contains("14:05:09"),
            "unexpected vi long date-time: {vi_dt:?}"
        );
        assert_eq!(
            format_relative(cx, r - Duration::from_secs(180), r).as_str(),
            "3 phút trước"
        );
        assert_eq!(
            format_relative(cx, r + Duration::from_secs(7_200), r).as_str(),
            "sau 2 giờ nữa"
        );
        assert_eq!(format_relative(cx, r, r).as_str(), "bây giờ");
        assert_eq!(
            format_relative_amount(cx, -3, RelativeUnit::Month).as_str(),
            "3 tháng trước"
        );
        assert_eq!(
            format_relative_amount(cx, 2, RelativeUnit::Year).as_str(),
            "sau 2 năm nữa"
        );
        assert_eq!(format_list(cx, &["A", "B", "C"]).as_str(), "A, B và C");
    });

    // 4. Unsupported tag resolves to en, and system locale resolves through parent tags.
    set_language(cx, Some("fr"));
    cx.read(|cx| {
        assert_eq!(locale(cx).as_str(), "en");
        assert_eq!(format_number(cx, 1_234_567).as_str(), "1,234,567");
    });

    set_language(cx, None);
    cx.update(|cx| set_system_locale_for_tests(cx, Some("vi-VN")));
    cx.read(|cx| {
        assert_eq!(locale(cx).as_str(), "vi");
        assert_eq!(format_number(cx, 1_234_567).as_str(), "1.234.567");
    });
}

#[gpui::test]
fn cx_formatters_work_before_init_in_english(cx: &mut TestAppContext) {
    let d = leap_day();
    let tm = afternoon_time();
    let dt = leap_afternoon();
    let r = reference_instant();

    cx.read(|cx| {
        assert_eq!(locale(cx).as_str(), "en");
        assert_eq!(format_number(cx, 1_234_567).as_str(), "1,234,567");
        assert_eq!(
            format_date(cx, d, DateLength::Medium).as_str(),
            "Feb 29, 2024"
        );
        assert_eq!(
            normalize_spaces(&format_time(cx, tm, TimeLength::Short)),
            "2:05 PM"
        );
        assert!(
            normalize_spaces(&format_date_time(cx, dt, DateLength::Medium))
                .contains("Feb 29, 2024")
        );
        assert_eq!(format_relative(cx, r, r).as_str(), "now");
        assert_eq!(
            format_relative_amount(cx, 1, RelativeUnit::Year).as_str(),
            "in 1 year"
        );
        assert_eq!(format_list(cx, &["A", "B", "C"]).as_str(), "A, B, and C");
    });
}

#[gpui::test]
fn cache_builds_once_per_kind_and_length_never_caches_values_and_rebuilds_on_language_change(
    cx: &mut TestAppContext,
) {
    let _dir = setup(cx, &["en", "vi"]);
    let d1 = leap_day();
    let d2 = NaiveDate::from_ymd_opt(2025, 11, 5).unwrap();
    let t1 = afternoon_time();
    let t2 = NaiveTime::from_hms_opt(8, 30, 45).unwrap();
    let dt1 = d1.and_time(t1);
    let dt2 = d2.and_time(t2);
    let r = reference_instant();

    cx.read(|cx| {
        assert_eq!(formatter_build_count_for_tests(cx), 0);

        // Number: one build on first use, zero on repeat with a different value.
        assert_eq!(format_number(cx, 1_234).as_str(), "1,234");
        let after_num = formatter_build_count_for_tests(cx);
        assert_eq!(after_num, 1);
        assert_eq!(format_number(cx, 5_678).as_str(), "5,678");
        assert_eq!(format_number(cx, -9_012).as_str(), "-9,012");
        assert_eq!(formatter_build_count_for_tests(cx), after_num);

        // Date: one build per length, none on repeats with different dates.
        let s1 = format_date(cx, d1, DateLength::Short);
        let after_d_short = formatter_build_count_for_tests(cx);
        assert_eq!(after_d_short, after_num + 1);
        let s2 = format_date(cx, d2, DateLength::Short);
        assert_ne!(s1, s2, "cached formatter must never cache formatted dates");
        assert_eq!(formatter_build_count_for_tests(cx), after_d_short);

        let m1 = format_date(cx, d1, DateLength::Medium);
        let after_d_med = formatter_build_count_for_tests(cx);
        assert_eq!(after_d_med, after_d_short + 1);
        let m2 = format_date(cx, d2, DateLength::Medium);
        assert_ne!(m1, m2);
        assert_eq!(formatter_build_count_for_tests(cx), after_d_med);

        let l1 = format_date(cx, d1, DateLength::Long);
        let after_d_long = formatter_build_count_for_tests(cx);
        assert_eq!(after_d_long, after_d_med + 1);
        let l2 = format_date(cx, d2, DateLength::Long);
        assert_ne!(l1, l2);
        assert_eq!(formatter_build_count_for_tests(cx), after_d_long);

        // Time: one build per length, none on repeats with different times.
        let ts1 = format_time(cx, t1, TimeLength::Short);
        let after_t_short = formatter_build_count_for_tests(cx);
        assert_eq!(after_t_short, after_d_long + 1);
        let ts2 = format_time(cx, t2, TimeLength::Short);
        assert_ne!(ts1, ts2);
        assert_eq!(formatter_build_count_for_tests(cx), after_t_short);

        let tm1 = format_time(cx, t1, TimeLength::Medium);
        let after_t_med = formatter_build_count_for_tests(cx);
        assert_eq!(after_t_med, after_t_short + 1);
        let tm2 = format_time(cx, t2, TimeLength::Medium);
        assert_ne!(tm1, tm2);
        assert_eq!(formatter_build_count_for_tests(cx), after_t_med);

        // DateTime: one build per length, none on repeats.
        let dts1 = format_date_time(cx, dt1, DateLength::Short);
        let after_dt_short = formatter_build_count_for_tests(cx);
        assert_eq!(after_dt_short, after_t_med + 1);
        let dts2 = format_date_time(cx, dt2, DateLength::Short);
        assert_ne!(dts1, dts2);
        assert_eq!(formatter_build_count_for_tests(cx), after_dt_short);

        let _ = format_date_time(cx, dt1, DateLength::Medium);
        let after_dt_med = formatter_build_count_for_tests(cx);
        assert_eq!(after_dt_med, after_dt_short + 1);
        let _ = format_date_time(cx, dt2, DateLength::Medium);
        assert_eq!(formatter_build_count_for_tests(cx), after_dt_med);

        let _ = format_date_time(cx, dt1, DateLength::Long);
        let after_dt_long = formatter_build_count_for_tests(cx);
        assert_eq!(after_dt_long, after_dt_med + 1);
        let _ = format_date_time(cx, dt2, DateLength::Long);
        assert_eq!(formatter_build_count_for_tests(cx), after_dt_long);

        // List: one build on first use, none on repeats with different items.
        assert_eq!(format_list(cx, &["A", "B", "C"]).as_str(), "A, B, and C");
        let after_list = formatter_build_count_for_tests(cx);
        assert_eq!(after_list, after_dt_long + 1);
        assert_eq!(format_list(cx, &["X", "Y", "Z"]).as_str(), "X, Y, and Z");
        assert_eq!(formatter_build_count_for_tests(cx), after_list);

        // Relative time: one build per unit, none on repeats with different values.
        assert_eq!(
            format_relative(cx, r - Duration::from_secs(180), r).as_str(),
            "3 minutes ago"
        );
        let after_rel_min = formatter_build_count_for_tests(cx);
        assert_eq!(after_rel_min, after_list + 1);
        assert_eq!(
            format_relative(cx, r + Duration::from_secs(300), r).as_str(),
            "in 5 minutes"
        );
        assert_eq!(formatter_build_count_for_tests(cx), after_rel_min);

        assert_eq!(
            format_relative_amount(cx, -2, RelativeUnit::Month).as_str(),
            "2 months ago"
        );
        let after_rel_month = formatter_build_count_for_tests(cx);
        assert_eq!(after_rel_month, after_rel_min + 1);
        assert_eq!(
            format_relative_amount(cx, 4, RelativeUnit::Month).as_str(),
            "in 4 months"
        );
        assert_eq!(formatter_build_count_for_tests(cx), after_rel_month);
    });

    // Switch language en -> vi: every formatter is rebuilt once on next use, then cached again.
    let before_switch = cx.read(formatter_build_count_for_tests);
    set_language(cx, Some("vi"));
    cx.read(|cx| {
        assert_eq!(locale(cx).as_str(), "vi");

        assert_eq!(format_number(cx, 1_234).as_str(), "1.234");
        let c1 = formatter_build_count_for_tests(cx);
        assert_eq!(c1, before_switch + 1);
        assert_eq!(format_number(cx, 5_678).as_str(), "5.678");
        assert_eq!(formatter_build_count_for_tests(cx), c1);

        let _ = format_date(cx, d1, DateLength::Medium);
        let c2 = formatter_build_count_for_tests(cx);
        assert_eq!(c2, c1 + 1);
        let _ = format_date(cx, d2, DateLength::Medium);
        assert_eq!(formatter_build_count_for_tests(cx), c2);

        assert_eq!(format_time(cx, t1, TimeLength::Short).as_str(), "14:05");
        let c3 = formatter_build_count_for_tests(cx);
        assert_eq!(c3, c2 + 1);
        assert_eq!(format_time(cx, t2, TimeLength::Short).as_str(), "08:30");
        assert_eq!(formatter_build_count_for_tests(cx), c3);

        let _ = format_date_time(cx, dt1, DateLength::Short);
        let c4 = formatter_build_count_for_tests(cx);
        assert_eq!(c4, c3 + 1);
        let _ = format_date_time(cx, dt2, DateLength::Short);
        assert_eq!(formatter_build_count_for_tests(cx), c4);

        assert_eq!(format_list(cx, &["A", "B", "C"]).as_str(), "A, B và C");
        let c5 = formatter_build_count_for_tests(cx);
        assert_eq!(c5, c4 + 1);
        assert_eq!(format_list(cx, &["X", "Y", "Z"]).as_str(), "X, Y và Z");
        assert_eq!(formatter_build_count_for_tests(cx), c5);

        assert_eq!(
            format_relative(cx, r - Duration::from_secs(180), r).as_str(),
            "3 phút trước"
        );
        let c6 = formatter_build_count_for_tests(cx);
        assert_eq!(c6, c5 + 1);
        assert_eq!(
            format_relative(cx, r + Duration::from_secs(300), r).as_str(),
            "sau 5 phút nữa"
        );
        assert_eq!(formatter_build_count_for_tests(cx), c6);

        assert_eq!(
            format_relative_amount(cx, -2, RelativeUnit::Month).as_str(),
            "2 tháng trước"
        );
        let c7 = formatter_build_count_for_tests(cx);
        assert_eq!(c7, c6 + 1);
        assert_eq!(
            format_relative_amount(cx, 4, RelativeUnit::Month).as_str(),
            "sau 4 tháng nữa"
        );
        assert_eq!(formatter_build_count_for_tests(cx), c7);
    });

    // A setting write that still resolves to "vi" must not discard the cache.
    let before_noop = cx.read(formatter_build_count_for_tests);
    set_language(cx, Some("vi-VN"));
    cx.read(|cx| {
        assert_eq!(locale(cx).as_str(), "vi");
        assert_eq!(format_number(cx, 1_234).as_str(), "1.234");
        assert_eq!(format_time(cx, t1, TimeLength::Short).as_str(), "14:05");
        assert_eq!(format_list(cx, &["A", "B", "C"]).as_str(), "A, B và C");
        assert_eq!(formatter_build_count_for_tests(cx), before_noop);
    });
}

#[gpui::test]
fn failing_provider_walks_parents_then_english_before_plain_form(cx: &mut TestAppContext) {
    let _dir = setup(cx, &["en", "vi", "vi-VN", "zh-Hant-TW"]);
    let r = reference_instant();

    // 1. Regional tag fails -> falls back to parent `vi`.
    set_language(cx, Some("vi-VN"));
    let attempts = Rc::new(RefCell::new(Vec::<(String, FormatterKind)>::new()));
    {
        let attempts = attempts.clone();
        cx.update(|cx| {
            set_formatter_provider_failure_for_tests(
                cx,
                Some(Box::new(move |tag, kind| {
                    attempts.borrow_mut().push((tag.to_owned(), kind));
                    tag == "vi-VN"
                })),
            );
        });
    }
    cx.read(|cx| {
        assert_eq!(locale(cx).as_str(), "vi-VN");
        assert_eq!(format_number(cx, 1_234_567).as_str(), "1.234.567");
        assert_eq!(format_list(cx, &["A", "B", "C"]).as_str(), "A, B và C");
    });
    let num_attempts: Vec<String> = attempts
        .borrow()
        .iter()
        .filter(|(_, kind)| *kind == FormatterKind::Number)
        .map(|(tag, _)| tag.clone())
        .collect();
    assert_eq!(num_attempts, ["vi-VN", "vi"]);

    // 2. Multi-level tag fails all parents -> falls back to English.
    set_language(cx, Some("zh-Hant-TW"));
    attempts.borrow_mut().clear();
    {
        let attempts = attempts.clone();
        cx.update(|cx| {
            set_formatter_provider_failure_for_tests(
                cx,
                Some(Box::new(move |tag, kind| {
                    attempts.borrow_mut().push((tag.to_owned(), kind));
                    tag != "en"
                })),
            );
        });
    }
    cx.read(|cx| {
        assert_eq!(locale(cx).as_str(), "zh-Hant-TW");
        assert_eq!(format_number(cx, 1_234_567).as_str(), "1,234,567");
        assert_eq!(format_list(cx, &["A", "B", "C"]).as_str(), "A, B, and C");
        assert_eq!(
            format_relative(cx, r - Duration::from_secs(180), r).as_str(),
            "3 minutes ago"
        );
    });
    let num_attempts: Vec<String> = attempts
        .borrow()
        .iter()
        .filter(|(_, kind)| *kind == FormatterKind::Number)
        .map(|(tag, _)| tag.clone())
        .collect();
    assert_eq!(num_attempts, ["zh-Hant-TW", "zh-Hant", "zh", "en"]);
}

#[gpui::test]
fn total_provider_failure_uses_deterministic_plain_forms_and_caches_failure(
    cx: &mut TestAppContext,
) {
    let _dir = setup(cx, &["en", "vi"]);
    set_language(cx, Some("vi"));
    cx.update(|cx| {
        set_formatter_provider_failure_for_tests(cx, Some(Box::new(|_, _| true)));
    });

    let d = leap_day();
    let tm = afternoon_time();
    let dt = leap_afternoon();
    let r = reference_instant();

    cx.read(|cx| {
        // Numbers: plain ungrouped digits, exact decimals.
        assert_eq!(format_number(cx, 0).as_str(), "0");
        assert_eq!(format_number(cx, 1_234_567).as_str(), "1234567");
        assert_eq!(format_number(cx, -1_234_567).as_str(), "-1234567");
        assert_eq!(
            format_number(cx, decimal("1234567.50")).as_str(),
            "1234567.50"
        );

        // Dates: ISO 8601.
        for length in [DateLength::Short, DateLength::Medium, DateLength::Long] {
            assert_eq!(format_date(cx, d, length).as_str(), "2024-02-29");
        }

        // Times: ISO 8601.
        assert_eq!(format_time(cx, tm, TimeLength::Short).as_str(), "14:05");
        assert_eq!(format_time(cx, tm, TimeLength::Medium).as_str(), "14:05:09");

        // Date-times: ISO date and time.
        let plain_dt_short = format_date_time(cx, dt, DateLength::Short);
        assert!(
            matches!(
                plain_dt_short.as_str(),
                "2024-02-29 14:05" | "2024-02-29T14:05"
            ),
            "expected ISO short date-time plain fallback, got {plain_dt_short:?}"
        );
        for length in [DateLength::Medium, DateLength::Long] {
            let plain_dt = format_date_time(cx, dt, length);
            assert!(
                matches!(
                    plain_dt.as_str(),
                    "2024-02-29 14:05:09" | "2024-02-29T14:05:09"
                ),
                "expected ISO {length:?} date-time plain fallback, got {plain_dt:?}"
            );
        }

        // Relative times: a number with a unit.
        let plain_past_min = format_relative(cx, r - Duration::from_secs(180), r);
        assert!(
            plain_past_min.contains('3')
                && (plain_past_min.contains('-') || plain_past_min.to_lowercase().contains("ago"))
                && plain_past_min.to_lowercase().contains('m'),
            "expected signed number with minute unit in plain fallback, got {plain_past_min:?}"
        );
        let plain_future_hr = format_relative(cx, r + Duration::from_secs(7_200), r);
        assert!(
            plain_future_hr.contains('2')
                && !plain_future_hr.contains('-')
                && !plain_future_hr.to_lowercase().contains("ago")
                && plain_future_hr.to_lowercase().contains('h'),
            "expected positive number with hour unit in plain fallback, got {plain_future_hr:?}"
        );
        let plain_zero = format_relative(cx, r, r);
        assert!(
            !plain_zero.is_empty(),
            "zero relative time plain fallback must be non-empty"
        );
        let plain_months = format_relative_amount(cx, -3, RelativeUnit::Month);
        assert!(
            plain_months.contains('3')
                && (plain_months.contains('-') || plain_months.to_lowercase().contains("ago"))
                && plain_months.to_lowercase().contains("mo"),
            "expected number with month unit in plain fallback, got {plain_months:?}"
        );
        let plain_years = format_relative_amount(cx, 2, RelativeUnit::Year);
        assert!(
            plain_years.contains('2')
                && !plain_years.contains('-')
                && !plain_years.to_lowercase().contains("ago")
                && plain_years.to_lowercase().contains('y'),
            "expected number with year unit in plain fallback, got {plain_years:?}"
        );

        // Lists: items joined by commas.
        assert_eq!(format_list(cx, &[]).as_str(), "");
        assert_eq!(format_list(cx, &["A"]).as_str(), "A");
        assert_eq!(format_list(cx, &["A", "B"]).as_str(), "A, B");
        assert_eq!(format_list(cx, &["A", "B", "C"]).as_str(), "A, B, C");

        // Repeat calls reuse the cached fallback outcome rather than rebuilding every call.
        let builds_after_first = formatter_build_count_for_tests(cx);
        assert_eq!(format_number(cx, 999).as_str(), "999");
        assert_eq!(format_date(cx, d, DateLength::Short).as_str(), "2024-02-29");
        assert_eq!(format_list(cx, &["X", "Y"]).as_str(), "X, Y");
        assert_eq!(
            formatter_build_count_for_tests(cx),
            builds_after_first,
            "failed formatter constructions must be cached for the active language"
        );
    });
}

#[gpui::test]
fn number_boundaries_cover_i128_min_u128_max_and_signed_zero(cx: &mut TestAppContext) {
    let _dir = setup(cx, &["en", "en-GB", "vi"]);

    let en_i128_min = "-170,141,183,460,469,231,731,687,303,715,884,105,728";
    let vi_i128_min = "-170.141.183.460.469.231.731.687.303.715.884.105.728";
    let en_u128_max = "340,282,366,920,938,463,463,374,607,431,768,211,455";
    let vi_u128_max = "340.282.366.920.938.463.463.374.607.431.768.211.455";

    for tag in ["en", "en-GB"] {
        assert_eq!(format_number_for(tag, i128::MIN).as_str(), en_i128_min);
        assert_eq!(format_number_for(tag, u128::MAX).as_str(), en_u128_max);
        assert_eq!(format_number_for(tag, decimal("-0")).as_str(), "-0");
        assert_eq!(format_number_for(tag, decimal("-0.00")).as_str(), "-0.00");
        assert_eq!(format_number_for(tag, decimal("+0")).as_str(), "+0");
        assert_eq!(format_number_for(tag, decimal("+0.00")).as_str(), "+0.00");
    }

    assert_eq!(format_number_for("vi", i128::MIN).as_str(), vi_i128_min);
    assert_eq!(format_number_for("vi", u128::MAX).as_str(), vi_u128_max);
    assert_eq!(format_number_for("vi", decimal("-0")).as_str(), "-0");
    assert_eq!(format_number_for("vi", decimal("-0.00")).as_str(), "-0,00");
    assert_eq!(format_number_for("vi", decimal("+0")).as_str(), "+0");
    assert_eq!(format_number_for("vi", decimal("+0.00")).as_str(), "+0,00");

    cx.read(|cx| {
        assert_eq!(format_number(cx, i128::MIN).as_str(), en_i128_min);
        assert_eq!(format_number(cx, u128::MAX).as_str(), en_u128_max);
        assert_eq!(format_number(cx, decimal("-0")).as_str(), "-0");
        assert_eq!(format_number(cx, decimal("-0.00")).as_str(), "-0.00");
        assert_eq!(format_number(cx, decimal("+0")).as_str(), "+0");
        assert_eq!(format_number(cx, decimal("+0.00")).as_str(), "+0.00");
    });

    set_language(cx, Some("vi"));
    cx.read(|cx| {
        assert_eq!(format_number(cx, i128::MIN).as_str(), vi_i128_min);
        assert_eq!(format_number(cx, u128::MAX).as_str(), vi_u128_max);
        assert_eq!(format_number(cx, decimal("-0")).as_str(), "-0");
        assert_eq!(format_number(cx, decimal("-0.00")).as_str(), "-0,00");
        assert_eq!(format_number(cx, decimal("+0")).as_str(), "+0");
        assert_eq!(format_number(cx, decimal("+0.00")).as_str(), "+0,00");
    });
}

#[gpui::test]
fn extended_years_and_negative_years_format_through_icu_in_en_and_vi(cx: &mut TestAppContext) {
    let _dir = setup(cx, &["en", "vi"]);
    let tm = afternoon_time();

    let cases = [
        (
            NaiveDate::from_ymd_opt(10_000, 2, 29).unwrap(),
            "29",
            "Feb",
            "February",
            "thg 2",
            "tháng 2",
        ),
        (
            NaiveDate::from_ymd_opt(10_000, 11, 19).unwrap(),
            "19",
            "Nov",
            "November",
            "thg 11",
            "tháng 11",
        ),
        (
            NaiveDate::from_ymd_opt(-44, 3, 15).unwrap(),
            "15",
            "Mar",
            "March",
            "thg 3",
            "tháng 3",
        ),
        (
            NaiveDate::from_ymd_opt(-10_000, 7, 15).unwrap(),
            "15",
            "Jul",
            "July",
            "thg 7",
            "tháng 7",
        ),
    ];

    for (date, day, en_med_month, en_long_month, vi_med_month, vi_long_month) in cases {
        let dt = date.and_time(tm);
        let iso_date = date.to_string();
        let iso_dt_short_t = format!("{iso_date}T14:05");
        let iso_dt_short_sp = format!("{iso_date} 14:05");
        let iso_dt_med_t = format!("{iso_date}T14:05:09");
        let iso_dt_med_sp = format!("{iso_date} 14:05:09");

        set_language(cx, Some("en"));
        let (en_d_short, en_d_med, en_d_long, en_dt_short, en_dt_med, en_dt_long) = cx.read(|cx| {
            let d_short = format_date(cx, date, DateLength::Short);
            let d_med = format_date(cx, date, DateLength::Medium);
            let d_long = format_date(cx, date, DateLength::Long);
            let dt_short = format_date_time(cx, dt, DateLength::Short);
            let dt_med = format_date_time(cx, dt, DateLength::Medium);
            let dt_long = format_date_time(cx, dt, DateLength::Long);

            assert_eq!(d_short, format_date_for("en", date, DateLength::Short));
            assert_eq!(d_med, format_date_for("en", date, DateLength::Medium));
            assert_eq!(d_long, format_date_for("en", date, DateLength::Long));
            assert_eq!(dt_short, format_date_time_for("en", dt, DateLength::Short));
            assert_eq!(dt_med, format_date_time_for("en", dt, DateLength::Medium));
            assert_eq!(dt_long, format_date_time_for("en", dt, DateLength::Long));

            (d_short, d_med, d_long, dt_short, dt_med, dt_long)
        });

        for formatted in [&en_d_short, &en_d_med, &en_d_long] {
            assert_ne!(
                formatted.as_str(),
                iso_date,
                "en date for {date:?} must come from ICU, not plain ISO"
            );
        }
        assert!(
            en_d_med.contains(en_med_month) && en_d_med.contains(day),
            "expected en medium month {en_med_month:?} and day {day:?} in {en_d_med:?}"
        );
        assert!(
            en_d_long.contains(en_long_month) && en_d_long.contains(day),
            "expected en long month {en_long_month:?} and day {day:?} in {en_d_long:?}"
        );

        let en_dt_short_norm = normalize_spaces(&en_dt_short);
        let en_dt_med_norm = normalize_spaces(&en_dt_med);
        let en_dt_long_norm = normalize_spaces(&en_dt_long);
        assert!(
            en_dt_short.as_str() != iso_dt_short_t
                && en_dt_short.as_str() != iso_dt_short_sp
                && en_dt_short_norm.contains("2:05 PM"),
            "expected ICU en short date-time for {dt:?}, got {en_dt_short:?}"
        );
        assert!(
            en_dt_med.as_str() != iso_dt_med_t
                && en_dt_med.as_str() != iso_dt_med_sp
                && en_dt_med_norm.contains(en_med_month)
                && en_dt_med_norm.contains("2:05:09 PM"),
            "expected ICU en medium date-time for {dt:?}, got {en_dt_med:?}"
        );
        assert!(
            en_dt_long.as_str() != iso_dt_med_t
                && en_dt_long.as_str() != iso_dt_med_sp
                && en_dt_long_norm.contains(en_long_month)
                && en_dt_long_norm.contains("2:05:09 PM"),
            "expected ICU en long date-time for {dt:?}, got {en_dt_long:?}"
        );

        set_language(cx, Some("vi"));
        let (vi_d_short, vi_d_med, vi_d_long, vi_dt_short, vi_dt_med, vi_dt_long) = cx.read(|cx| {
            let d_short = format_date(cx, date, DateLength::Short);
            let d_med = format_date(cx, date, DateLength::Medium);
            let d_long = format_date(cx, date, DateLength::Long);
            let dt_short = format_date_time(cx, dt, DateLength::Short);
            let dt_med = format_date_time(cx, dt, DateLength::Medium);
            let dt_long = format_date_time(cx, dt, DateLength::Long);

            assert_eq!(d_short, format_date_for("vi", date, DateLength::Short));
            assert_eq!(d_med, format_date_for("vi", date, DateLength::Medium));
            assert_eq!(d_long, format_date_for("vi", date, DateLength::Long));
            assert_eq!(dt_short, format_date_time_for("vi", dt, DateLength::Short));
            assert_eq!(dt_med, format_date_time_for("vi", dt, DateLength::Medium));
            assert_eq!(dt_long, format_date_time_for("vi", dt, DateLength::Long));

            (d_short, d_med, d_long, dt_short, dt_med, dt_long)
        });

        for formatted in [&vi_d_short, &vi_d_med, &vi_d_long] {
            assert_ne!(
                formatted.as_str(),
                iso_date,
                "vi date for {date:?} must come from ICU, not plain ISO"
            );
        }
        assert!(
            vi_d_med.to_lowercase().contains(vi_med_month) && vi_d_med.contains(day),
            "expected vi medium month {vi_med_month:?} and day {day:?} in {vi_d_med:?}"
        );
        assert!(
            vi_d_long.to_lowercase().contains(vi_long_month) && vi_d_long.contains(day),
            "expected vi long month {vi_long_month:?} and day {day:?} in {vi_d_long:?}"
        );
        assert!(
            vi_dt_short.as_str() != iso_dt_short_t
                && vi_dt_short.as_str() != iso_dt_short_sp
                && vi_dt_short.contains("14:05")
                && !vi_dt_short.contains("PM"),
            "expected ICU vi short date-time for {dt:?}, got {vi_dt_short:?}"
        );
        assert!(
            vi_dt_med.as_str() != iso_dt_med_t
                && vi_dt_med.as_str() != iso_dt_med_sp
                && vi_dt_med.to_lowercase().contains(vi_med_month)
                && vi_dt_med.contains("14:05:09"),
            "expected ICU vi medium date-time for {dt:?}, got {vi_dt_med:?}"
        );
        assert!(
            vi_dt_long.as_str() != iso_dt_med_t
                && vi_dt_long.as_str() != iso_dt_med_sp
                && vi_dt_long.to_lowercase().contains(vi_long_month)
                && vi_dt_long.contains("14:05:09"),
            "expected ICU vi long date-time for {dt:?}, got {vi_dt_long:?}"
        );

        assert_ne!(en_d_short, vi_d_short);
        assert_ne!(en_d_med, vi_d_med);
        assert_ne!(en_d_long, vi_d_long);
        assert_ne!(en_dt_short, vi_dt_short);
        assert_ne!(en_dt_med, vi_dt_med);
        assert_ne!(en_dt_long, vi_dt_long);
    }
}

#[gpui::test]
fn pre_init_format_number_is_uncached_then_caches_and_rebuilds_after_init(cx: &mut TestAppContext) {
    cx.read(|cx| {
        assert_eq!(formatter_build_count_for_tests(cx), 0);
        assert_eq!(format_number(cx, 1_234).as_str(), "1,234");
        assert_eq!(
            formatter_build_count_for_tests(cx),
            0,
            "pre-init format_number runs without a cache, so build count stays 0"
        );
        assert_eq!(format_number(cx, 5_678).as_str(), "5,678");
        assert_eq!(
            formatter_build_count_for_tests(cx),
            0,
            "second pre-init format_number also runs without a cache"
        );
    });

    let _dir = setup(cx, &["en", "vi"]);
    cx.read(|cx| {
        assert_eq!(locale(cx).as_str(), "en");
        assert_eq!(formatter_build_count_for_tests(cx), 0);
        assert_eq!(format_number(cx, 1_234).as_str(), "1,234");
        assert_eq!(
            formatter_build_count_for_tests(cx),
            1,
            "first post-init format_number must build once"
        );
        assert_eq!(format_number(cx, 5_678).as_str(), "5,678");
        assert_eq!(
            formatter_build_count_for_tests(cx),
            1,
            "second post-init format_number must hit the cache"
        );
    });

    set_language(cx, Some("vi"));
    cx.read(|cx| {
        assert_eq!(locale(cx).as_str(), "vi");
        assert_eq!(format_number(cx, 1_234).as_str(), "1.234");
        assert_eq!(
            formatter_build_count_for_tests(cx),
            2,
            "language change must rebuild the cached formatter"
        );
        assert_eq!(format_number(cx, 5_678).as_str(), "5.678");
        assert_eq!(formatter_build_count_for_tests(cx), 2);
    });
}
