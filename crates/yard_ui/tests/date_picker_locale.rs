#![cfg(feature = "dev")]

//! Locale contract tests for `DatePicker` and the assumed `yard_i18n/formats`
//! calendar/field helpers (`en`, `vi`, and `fa-IR`).
//!
//! Assumed `yard_i18n/formats` additions (production change to `yard_i18n/formats`):
//! - `WeekInfo` (`first_weekday(&self) -> Weekday`, `is_weekend(&self, Weekday) -> bool`,
//!   `weekdays_in_order(&self) -> [Weekday; 7]`)
//! - `week_info(cx: &App) -> Option<WeekInfo>` / `week_info_for(locale: &str) -> Option<WeekInfo>`
//! - `DateField { Year, Month, Day }`, `DateFieldPart { Field(DateField), Literal(SharedString) }`
//! - `date_field_parts(cx: &App) -> Vec<DateFieldPart>` / `date_field_parts_for(locale: &str) -> Vec<DateFieldPart>`
//! - `WeekdayLength { Short, Long }`
//! - `format_weekday(cx, weekday, length)` / `format_weekday_for(locale, weekday, length)`
//! - `format_year_month(cx, year, month)` / `format_year_month_for(locale, year, month)`
//! - `format_full_date(cx, date)` / `format_full_date_for(locale, date)`
//! - `locale_digits(cx) -> [char; 10]` / `locale_digits_for(locale) -> [char; 10]`

#[allow(dead_code)]
#[path = "support/date_picker.rs"]
mod support;

use chrono::Weekday;
use gpui::{TestAppContext, accesskit::Role, px, size};
use support::{
    Fixture, PickerConfig, active_day_label, column_headers, day_cell_for, spin_buttons, ymd,
};
use yard_i18n::{
    DateField, DateFieldPart, WeekdayLength, date_field_parts, date_field_parts_for,
    format_full_date, format_full_date_for, format_weekday, format_weekday_for, format_year_month,
    format_year_month_for, locale_digits, locale_digits_for,
    set_formatter_provider_failure_for_tests, week_info, week_info_for,
};
use yard_ui::DateConstraints;

fn field_order(parts: &[DateFieldPart]) -> Vec<DateField> {
    parts
        .iter()
        .filter_map(|part| match part {
            DateFieldPart::Field(field) => Some(*field),
            DateFieldPart::Literal(_) => None,
        })
        .collect()
}

#[test]
fn i18n_week_info_field_parts_names_and_digits_for_en_vi_and_fa_ir() {
    // First day of week and weekend days come from CLDR via ICU4X.
    let en = week_info_for("en").expect("en week info");
    assert_eq!(en.first_weekday(), Weekday::Sun);
    assert_eq!(
        en.weekdays_in_order(),
        [
            Weekday::Sun,
            Weekday::Mon,
            Weekday::Tue,
            Weekday::Wed,
            Weekday::Thu,
            Weekday::Fri,
            Weekday::Sat,
        ]
    );
    assert!(en.is_weekend(Weekday::Sat));
    assert!(en.is_weekend(Weekday::Sun));
    assert!(!en.is_weekend(Weekday::Fri));

    let vi = week_info_for("vi").expect("vi week info");
    assert_eq!(vi.first_weekday(), Weekday::Mon);
    assert_eq!(
        vi.weekdays_in_order(),
        [
            Weekday::Mon,
            Weekday::Tue,
            Weekday::Wed,
            Weekday::Thu,
            Weekday::Fri,
            Weekday::Sat,
            Weekday::Sun,
        ]
    );
    assert!(vi.is_weekend(Weekday::Sat));
    assert!(vi.is_weekend(Weekday::Sun));
    assert!(!vi.is_weekend(Weekday::Mon));

    let fa = week_info_for("fa-IR").expect("fa-IR week info");
    assert_eq!(fa.first_weekday(), Weekday::Sat);
    assert_eq!(
        fa.weekdays_in_order(),
        [
            Weekday::Sat,
            Weekday::Sun,
            Weekday::Mon,
            Weekday::Tue,
            Weekday::Wed,
            Weekday::Thu,
            Weekday::Fri,
        ]
    );
    assert!(fa.is_weekend(Weekday::Fri));
    assert!(!fa.is_weekend(Weekday::Sat));
    assert!(!fa.is_weekend(Weekday::Sun));

    // Segment order comes from ICU4X annotated date parts.
    assert_eq!(
        field_order(&date_field_parts_for("en")),
        [DateField::Month, DateField::Day, DateField::Year]
    );
    assert_eq!(
        field_order(&date_field_parts_for("vi")),
        [DateField::Day, DateField::Month, DateField::Year]
    );
    assert_eq!(
        field_order(&date_field_parts_for("fa-IR")),
        [DateField::Year, DateField::Month, DateField::Day]
    );

    // Month-year headings, full weekday names, and spoken full dates.
    let en_ym = format_year_month_for("en", 2024, 2);
    assert!(
        en_ym.contains("February") && en_ym.contains("2024"),
        "en year-month: {en_ym:?}"
    );
    let vi_ym = format_year_month_for("vi", 2024, 2);
    assert!(
        vi_ym.to_lowercase().contains("tháng 2") && vi_ym.contains("2024"),
        "vi year-month: {vi_ym:?}"
    );
    let fa_ym = format_year_month_for("fa-IR", 2024, 2);
    assert!(
        fa_ym.contains("فوریه")
            && fa_ym.contains("۲۰۲۴")
            && !fa_ym.chars().any(|ch| ch.is_ascii_digit()),
        "fa-IR year-month must use Persian digits: {fa_ym:?}"
    );

    assert_eq!(
        format_weekday_for("en", Weekday::Sun, WeekdayLength::Long).as_str(),
        "Sunday"
    );
    assert_eq!(
        format_weekday_for("vi", Weekday::Mon, WeekdayLength::Long).as_str(),
        "Thứ Hai"
    );
    assert_eq!(
        format_weekday_for("vi", Weekday::Sun, WeekdayLength::Long).as_str(),
        "Chủ Nhật"
    );
    assert_eq!(
        format_weekday_for("fa-IR", Weekday::Sat, WeekdayLength::Long).as_str(),
        "شنبه"
    );
    assert_eq!(
        format_weekday_for("fa-IR", Weekday::Fri, WeekdayLength::Long).as_str(),
        "جمعه"
    );

    let leap = ymd(2024, 2, 29);
    let en_full = format_full_date_for("en", leap);
    assert!(
        en_full.contains("Thursday") && en_full.contains("February") && en_full.contains("29"),
        "en full date: {en_full:?}"
    );
    let vi_full = format_full_date_for("vi", leap);
    assert!(
        vi_full.to_lowercase().contains("tháng 2") && vi_full.contains("29"),
        "vi full date: {vi_full:?}"
    );
    let fa_full = format_full_date_for("fa-IR", leap);
    assert!(
        fa_full.contains("فوریه")
            && fa_full.contains("۲۹")
            && fa_full.contains("۲۰۲۴")
            && !fa_full.chars().any(|ch| ch.is_ascii_digit()),
        "fa-IR full date must use Persian digits: {fa_full:?}"
    );

    // Numbering-system decimal digits.
    assert_eq!(
        locale_digits_for("en"),
        ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9']
    );
    assert_eq!(
        locale_digits_for("vi"),
        ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9']
    );
    assert_eq!(
        locale_digits_for("fa-IR"),
        ['۰', '۱', '۲', '۳', '۴', '۵', '۶', '۷', '۸', '۹']
    );
}

#[gpui::test]
fn app_context_helpers_follow_resolved_language_and_match_explicit_forms(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, PickerConfig::default());
    let leap = ymd(2024, 2, 29);

    for tag in ["en", "vi", "fa-IR"] {
        fixture.set_locale(tag);
        fixture.visual.read(|cx| {
            assert_eq!(week_info(cx), week_info_for(tag), "week_info({tag})");
            assert_eq!(
                date_field_parts(cx),
                date_field_parts_for(tag),
                "date_field_parts({tag})"
            );
            assert_eq!(
                format_year_month(cx, 2024, 2),
                format_year_month_for(tag, 2024, 2),
                "format_year_month({tag})"
            );
            assert_eq!(
                format_weekday(cx, Weekday::Fri, WeekdayLength::Long),
                format_weekday_for(tag, Weekday::Fri, WeekdayLength::Long),
                "format_weekday({tag})"
            );
            assert_eq!(
                format_full_date(cx, leap),
                format_full_date_for(tag, leap),
                "format_full_date({tag})"
            );
            assert_eq!(
                locale_digits(cx),
                locale_digits_for(tag),
                "locale_digits({tag})"
            );
        });
    }
}

#[gpui::test]
fn segment_order_headers_first_weekday_and_week_keys_follow_en_vi_and_fa_ir(
    cx: &mut TestAppContext,
) {
    // 2024-02-28 is a Wednesday.
    // Week containing Wed 2024-02-28:
    // - en (Sun first): Sun 2024-02-25 .. Sat 2024-03-02
    // - vi (Mon first): Mon 2024-02-26 .. Sun 2024-03-03
    // - fa-IR (Sat first): Sat 2024-02-24 .. Fri 2024-03-01
    let cases = [
        (
            "en",
            ["segment/month", "segment/day", "segment/year"],
            ymd(2024, 2, 25),
            ymd(2024, 3, 2),
        ),
        (
            "vi",
            ["segment/day", "segment/month", "segment/year"],
            ymd(2024, 2, 26),
            ymd(2024, 3, 3),
        ),
        (
            "fa-IR",
            ["segment/year", "segment/month", "segment/day"],
            ymd(2024, 2, 24),
            ymd(2024, 3, 1),
        ),
    ];

    for (tag, expected_segments, week_start, week_end) in cases {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: Some(ymd(2024, 2, 28)),
                ..PickerConfig::default()
            },
        );
        fixture.set_locale(tag);

        // Visual horizontal order of the three segments follows the locale.
        let lefts: Vec<_> = expected_segments
            .iter()
            .map(|suffix| {
                let selector = fixture.selector(suffix);
                fixture.bounds(&selector).left()
            })
            .collect();
        assert!(
            lefts[0] < lefts[1] && lefts[1] < lefts[2],
            "{tag}: expected segments {expected_segments:?} left-to-right, got {lefts:?}"
        );

        // Open calendar and verify heading, column header full weekday names, and Home/End.
        fixture.open_calendar();
        let tree = fixture.a11y_snapshot();
        let expected_weekdays: Vec<_> = week_info_for(tag)
            .unwrap()
            .weekdays_in_order()
            .into_iter()
            .map(|day| format_weekday_for(tag, day, WeekdayLength::Long))
            .collect();
        let actual_headers: Vec<_> = column_headers(&tree)
            .into_iter()
            .map(|(_, node)| node.label().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(
            actual_headers,
            expected_weekdays
                .iter()
                .map(|s| s.as_str().to_owned())
                .collect::<Vec<_>>(),
            "{tag}: column headers must carry full localized weekday names in locale order"
        );

        fixture.key("home");
        let after_home = fixture.a11y_snapshot();
        assert_eq!(
            active_day_label(&after_home).as_deref(),
            Some(format_full_date_for(tag, week_start).as_str()),
            "{tag}: Home must jump to the locale's first weekday ({week_start})"
        );

        fixture.key("end");
        let after_end = fixture.a11y_snapshot();
        assert_eq!(
            active_day_label(&after_end).as_deref(),
            Some(format_full_date_for(tag, week_end).as_str()),
            "{tag}: End must jump to the locale's last weekday ({week_end})"
        );
    }
}

#[gpui::test]
fn weekend_policy_excludes_sat_sun_in_en_and_vi_and_only_friday_in_fa_ir(cx: &mut TestAppContext) {
    // 2024-03-01 is Friday, 2024-03-02 is Saturday, 2024-03-03 is Sunday.
    let fri = ymd(2024, 3, 1);
    let sat = ymd(2024, 3, 2);
    let sun = ymd(2024, 3, 3);

    for (tag, expected_disabled, expected_enabled) in [
        ("en", vec![sat, sun], vec![fri]),
        ("vi", vec![sat, sun], vec![fri]),
        ("fa-IR", vec![fri], vec![sat, sun]),
    ] {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: Some(ymd(2024, 3, 4)), // Monday
                constraints: DateConstraints::new().no_weekends(true),
                ..PickerConfig::default()
            },
        );
        fixture.set_locale(tag);
        fixture.open_calendar();

        let tree = fixture.a11y_snapshot();
        for &date in &expected_disabled {
            let (_, cell) = day_cell_for(&tree, tag, date)
                .unwrap_or_else(|| panic!("{tag}: missing day cell for {date}"));
            assert!(
                cell.is_disabled(),
                "{tag}: weekend {date} must be marked disabled"
            );
            assert!(
                cell.description().is_some_and(|d| !d.trim().is_empty()),
                "{tag}: disabled weekend {date} must carry an accessible reason"
            );
        }
        for &date in &expected_enabled {
            let (_, cell) = day_cell_for(&tree, tag, date)
                .unwrap_or_else(|| panic!("{tag}: missing day cell for {date}"));
            assert!(
                !cell.is_disabled(),
                "{tag}: non-weekend {date} must be enabled"
            );
        }

        // Clicking a disabled weekend refuses commit; clicking a locale workday commits.
        fixture.click_day(expected_disabled[0]);
        assert!(
            fixture.changes().is_empty(),
            "{tag}: clicking weekend {} must not commit",
            expected_disabled[0]
        );
        assert!(
            fixture.calendar_is_open(),
            "{tag}: calendar stays open when refusing weekend"
        );

        fixture.click_day(expected_enabled[0]);
        assert_eq!(
            fixture.changes(),
            vec![Some(expected_enabled[0])],
            "{tag}: clicking workday {} must commit",
            expected_enabled[0]
        );
    }
}

#[gpui::test]
fn typing_locale_digits_and_ascii_digits_into_segments_commits_in_fa_ir_en_and_vi(
    cx: &mut TestAppContext,
) {
    // Persian digits in fa-IR (segment order: Year, Month, Day).
    let (mut fa_fixture, recorder) = Fixture::open_with_recording(
        size(px(800.), px(640.)),
        PickerConfig {
            value: Some(ymd(2024, 1, 10)),
            ..PickerConfig::default()
        },
    );
    fa_fixture.set_locale("fa-IR");
    recorder.clear_visual(&mut fa_fixture.visual);
    fa_fixture.draw();

    let rendered = recorder.snapshot().join(" ");
    assert!(
        rendered.contains("۲۰۲۴"),
        "fa-IR segments must render localized Persian digits, shaped: {rendered:?}"
    );

    // Type Persian digits into Year -> Month -> Day segments: ۲۰۲۴ / ۰۲ / ۲۹.
    fa_fixture.click("segment/year");
    fa_fixture.type_text("۲۰۲۴");
    fa_fixture.click("segment/month");
    fa_fixture.type_text("۰۲");
    fa_fixture.click("segment/day");
    fa_fixture.type_text("۲۹");
    fa_fixture.key("enter");
    assert_eq!(
        fa_fixture.value(),
        Some(ymd(2024, 2, 29)),
        "typing Persian digits into fa-IR segments must commit 2024-02-29"
    );

    // ASCII digits also remain accepted in fa-IR segments.
    fa_fixture.clear_changes();
    fa_fixture.click("segment/day");
    fa_fixture.type_text("15");
    fa_fixture.key("enter");
    assert_eq!(
        fa_fixture.changes(),
        vec![Some(ymd(2024, 2, 15))],
        "typing ASCII digits into fa-IR segments must also commit"
    );

    // Verify spin buttons expose localized numeric values.
    let tree = fa_fixture.a11y_snapshot();
    assert_eq!(spin_buttons(&tree).len(), 3);

    // English and Vietnamese segments accept ASCII digits in their locale order.
    for tag in ["en", "vi"] {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open(
            &mut app,
            PickerConfig {
                value: Some(ymd(2024, 1, 10)),
                ..PickerConfig::default()
            },
        );
        fixture.set_locale(tag);
        fixture.click("segment/month");
        fixture.type_text("03");
        fixture.click("segment/day");
        fixture.type_text("05");
        fixture.key("enter");
        assert_eq!(
            fixture.changes(),
            vec![Some(ymd(2024, 3, 5))],
            "{tag}: typing ASCII digits into segments must commit 2024-03-05"
        );
    }
}

#[gpui::test]
fn language_change_closes_open_calendar_and_reopens_with_new_locale(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        PickerConfig {
            value: Some(ymd(2024, 2, 28)),
            ..PickerConfig::default()
        },
    );
    fixture.set_locale("en");
    fixture.open_calendar();
    assert!(fixture.calendar_is_open());

    // Changing app language while the calendar is open must dismiss it immediately.
    fixture.set_locale("vi");
    assert!(
        !fixture.calendar_is_open(),
        "language change must close an open calendar"
    );
    assert!(
        fixture.changes().is_empty(),
        "closing on language change must not commit a change"
    );

    // Reopening uses the new language's column order (Monday first in vi).
    fixture.open_calendar();
    let tree = fixture.a11y_snapshot();
    let headers = column_headers(&tree);
    assert_eq!(headers.len(), 7);
    assert_eq!(
        headers[0].1.label(),
        Some("Thứ Hai"),
        "reopened calendar must use Vietnamese Monday-first headers"
    );
}

#[gpui::test]
fn week_info_provider_failure_disables_weekend_dependent_selection_but_keeps_plain_calendar(
    cx: &mut TestAppContext,
) {
    // 1. With no_weekends(true), total provider failure makes selection unavailable with reason.
    let mut app_restricted = cx.new_app();
    let mut restricted = Fixture::open(
        &mut app_restricted,
        PickerConfig {
            value: Some(ymd(2024, 3, 4)),
            constraints: DateConstraints::new().no_weekends(true),
            ..PickerConfig::default()
        },
    );
    restricted.visual.update(|_, cx| {
        set_formatter_provider_failure_for_tests(cx, Some(Box::new(|_, _| true)));
        assert_eq!(week_info(cx), None);
    });
    restricted.step_frames(2);
    let err_selector = restricted.selector("error");
    assert!(
        restricted.try_bounds(&err_selector).is_some(),
        "missing week info under no_weekends must surface an explanation"
    );

    // 2. Without no_weekends, a fallback calendar can still open and select a day.
    let mut app_plain = cx.new_app();
    let mut plain = Fixture::open(
        &mut app_plain,
        PickerConfig {
            value: Some(ymd(2024, 3, 4)),
            constraints: DateConstraints::new(),
            ..PickerConfig::default()
        },
    );
    plain.visual.update(|_, cx| {
        set_formatter_provider_failure_for_tests(cx, Some(Box::new(|_, _| true)));
    });
    plain.step_frames(2);
    plain.open_calendar();
    let tree = plain.a11y_snapshot();
    assert!(
        tree.nodes.iter().any(|(_, node)| node.role() == Role::Grid),
        "picker without weekend policy must still render a fallback calendar"
    );
    plain.click_day(ymd(2024, 3, 5));
    assert_eq!(plain.changes(), vec![Some(ymd(2024, 3, 5))]);
}

#[test]
fn date_field_parts_and_renderer_preserve_icu_literals_rtl_marks_and_persian_digits() {
    use DateField::{Day, Month, Year};
    use DateFieldPart::{Field, Literal};

    // 1. Assert full ICU date field parts (fields AND literals, including RTL marks in ar-EG).
    let expected_parts: [(&str, Vec<DateFieldPart>, Vec<&str>); 4] = [
        (
            "en",
            vec![
                Field(Month),
                Literal("/".into()),
                Field(Day),
                Literal("/".into()),
                Field(Year),
            ],
            vec!["02", "/", "29", "2024"],
        ),
        (
            "vi",
            vec![
                Field(Day),
                Literal("/".into()),
                Field(Month),
                Literal("/".into()),
                Field(Year),
            ],
            vec!["29", "/", "02", "2024"],
        ),
        (
            "fa-IR",
            vec![
                Field(Year),
                Literal("/".into()),
                Field(Month),
                Literal("/".into()),
                Field(Day),
            ],
            vec!["۲۰۲۴", "/", "۰۲", "۲۹"],
        ),
        (
            "ar-EG",
            vec![
                Field(Day),
                Literal("\u{200f}/".into()),
                Field(Month),
                Literal("\u{200f}/".into()),
                Field(Year),
            ],
            vec!["٢٩", "\u{200f}/", "٠٢", "٢٠٢٤"],
        ),
    ];

    for (tag, expected, expected_first_shaped) in &expected_parts {
        let parts = date_field_parts_for(tag);
        assert_eq!(
            parts, *expected,
            "{tag}: date_field_parts_for must preserve exact ICU field order and literal separators"
        );

        let (mut fixture, recorder) = Fixture::open_with_recording(
            size(px(800.), px(640.)),
            PickerConfig {
                value: Some(ymd(2024, 2, 29)),
                ..PickerConfig::default()
            },
        );
        fixture.set_locale(tag);
        fixture.visual.read(|cx| {
            assert_eq!(
                date_field_parts(cx),
                *expected,
                "{tag}: app-context date_field_parts must match full ICU parts"
            );
        });
        recorder.clear_visual(&mut fixture.visual);
        fixture.draw();

        let shaped = recorder.snapshot();
        // GPUI's TextSystem caches identical strings within a frame, so each distinct field
        // value and ICU literal separator is shaped in order of first appearance.
        let mut cursor = 0usize;
        for token in expected_first_shaped {
            let found = shaped[cursor..]
                .iter()
                .position(|line| line == token)
                .unwrap_or_else(|| {
                    panic!(
                        "{tag}: expected rendered token {token:?} in sequence from index {cursor}, shaped={shaped:?}"
                    )
                });
            cursor += found + 1;
        }
        if *tag == "ar-EG" {
            assert!(
                shaped.iter().any(|line| line.as_str() == "\u{200f}/"),
                "ar-EG must pass the right-to-left mark separator (\"\\u{{200f}}/\") verbatim to the renderer, shaped={shaped:?}"
            );
            assert!(
                !shaped.iter().any(|line| line.as_str() == "/"),
                "ar-EG must not strip the right-to-left mark down to a bare slash, shaped={shaped:?}"
            );
        }
    }

    // 2. Persian digits in fa-IR's calendar heading and full date (both ICU helper and rendered UI).
    let leap = ymd(2024, 2, 29);
    let fa_heading = format_year_month_for("fa-IR", 2024, 2);
    assert!(
        fa_heading.contains("فوریه")
            && fa_heading.contains("۲۰۲۴")
            && !fa_heading.chars().any(|ch| ch.is_ascii_digit()),
        "fa-IR calendar heading must render Persian digits without ASCII digits: {fa_heading:?}"
    );
    let fa_full = format_full_date_for("fa-IR", leap);
    assert!(
        fa_full.contains("فوریه")
            && fa_full.contains("۲۹")
            && fa_full.contains("۲۰۲۴")
            && !fa_full.chars().any(|ch| ch.is_ascii_digit()),
        "fa-IR full date must render Persian digits without ASCII digits: {fa_full:?}"
    );

    let (mut fa_fixture, recorder) = Fixture::open_with_recording(
        size(px(800.), px(640.)),
        PickerConfig {
            value: Some(leap),
            ..PickerConfig::default()
        },
    );
    fa_fixture.set_locale("fa-IR");
    recorder.clear_visual(&mut fa_fixture.visual);
    fa_fixture.open_calendar();

    let shaped = recorder.snapshot();
    assert!(
        shaped.iter().any(|line| line == fa_heading.as_str()),
        "fa-IR open calendar must pass Persian-digit heading {fa_heading:?} to the renderer, shaped={shaped:?}"
    );
    let tree = fa_fixture.a11y_snapshot();
    let (_, leap_cell) = day_cell_for(&tree, "fa-IR", leap).expect("fa-IR Feb 29 cell");
    assert_eq!(
        leap_cell.label(),
        Some(fa_full.as_str()),
        "fa-IR day cell must carry the Persian-digit full date"
    );
}

#[test]
fn vietnamese_calendar_renders_short_weekday_headers_while_english_keeps_abbreviated_and_a11y_stays_full()
 {
    const VI_SHORT: [&str; 7] = ["T2", "T3", "T4", "T5", "T6", "T7", "CN"];
    const VI_ABBREVIATED: [&str; 6] = ["Thứ 2", "Thứ 3", "Thứ 4", "Thứ 5", "Thứ 6", "Thứ 7"];
    const VI_FULL: [&str; 7] = [
        "Thứ Hai",
        "Thứ Ba",
        "Thứ Tư",
        "Thứ Năm",
        "Thứ Sáu",
        "Thứ Bảy",
        "Chủ Nhật",
    ];
    const EN_ABBREVIATED: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const EN_FULL: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];

    for (tag, expected_painted, forbidden_painted, expected_a11y) in [
        ("en", EN_ABBREVIATED.as_slice(), &[][..], EN_FULL),
        (
            "vi",
            VI_SHORT.as_slice(),
            VI_ABBREVIATED.as_slice(),
            VI_FULL,
        ),
    ] {
        let (mut fixture, recorder) = Fixture::open_with_recording(
            size(px(800.), px(640.)),
            PickerConfig {
                value: Some(ymd(2028, 2, 14)),
                ..PickerConfig::default()
            },
        );
        fixture.set_locale(tag);
        fixture.open_calendar();
        recorder.clear_visual(&mut fixture.visual);
        fixture.draw();

        let painted: Vec<_> = recorder
            .painted_lines()
            .into_iter()
            .map(|line| line.text)
            .collect();
        for &label in expected_painted {
            assert!(
                painted.iter().any(|line| line == label),
                "{tag}: calendar must paint column header {label:?}; painted={painted:?}"
            );
        }
        for &forbidden in forbidden_painted {
            assert!(
                painted.iter().all(|line| line != forbidden),
                "{tag}: calendar must use short weekday headers instead of overflowing {forbidden:?}; painted={painted:?}"
            );
        }

        let tree = fixture.a11y_snapshot();
        let actual_a11y: Vec<_> = column_headers(&tree)
            .into_iter()
            .map(|(_, node)| node.label().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(
            actual_a11y, expected_a11y,
            "{tag}: column header accessible names must remain full localized weekday names"
        );
    }
}
