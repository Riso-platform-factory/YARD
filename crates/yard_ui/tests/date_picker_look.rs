#![cfg(feature = "dev")]

//! Visual, theme, responsive layout, large-font, weekday-truncation, and icon
//! tests for `DatePicker` (`docs/src/development/date-pickers.md`, part A).

#[allow(dead_code)]
#[path = "support/date_picker.rs"]
mod support;

use gpui::{Bounds, Hsla, Pixels, Quad, TestAppContext, point, px, size};
use support::{Fixture, PickerConfig, active_day_label, column_headers, ymd};
use yard_i18n::{WeekdayLength, format_full_date_for, format_weekday_for, week_info_for};
use yard_ui::DateConstraints;

#[derive(Clone, Debug, PartialEq)]
struct CellStyle {
    fills: Vec<Hsla>,
    borders: Vec<(Hsla, u32)>,
}

fn cell_style(quads: &[Quad]) -> CellStyle {
    let fills = quads
        .iter()
        .filter_map(|quad| {
            let color = quad.background.as_solid()?;
            (color.a > 0.0).then_some(color)
        })
        .collect();
    let borders = quads
        .iter()
        .filter_map(|quad| {
            let width = quad
                .border_widths
                .top
                .as_f32()
                .max(quad.border_widths.right.as_f32())
                .max(quad.border_widths.bottom.as_f32())
                .max(quad.border_widths.left.as_f32());
            (width > 0.0 && quad.border_color.a > 0.0)
                .then_some((quad.border_color, (width * 100.).round() as u32))
        })
        .collect();
    CellStyle { fills, borders }
}

fn rects_overlap(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    a.left() < b.right() && b.left() < a.right() && a.top() < b.bottom() && b.top() < a.bottom()
}

#[gpui::test]
fn states_are_visually_distinct_in_both_dark_and_light_themes(cx: &mut TestAppContext) {
    let mut theme_surface_fills = Vec::new();

    for (mode, expected_theme) in [("dark", "One Dark"), ("light", "One Light")] {
        let mut app = cx.new_app();
        let selected = ymd(2024, 2, 27);
        let today = ymd(2024, 2, 26);
        let disabled = ymd(2024, 2, 28);
        let resting = ymd(2024, 2, 22);
        let hovered = ymd(2024, 2, 21);
        let focused = ymd(2024, 2, 29);

        let mut fixture = Fixture::open_themed(
            &mut app,
            size(px(800.), px(640.)),
            PickerConfig {
                value: Some(selected),
                today: Some(today),
                constraints: DateConstraints::new().disabled_dates([disabled]),
                ..PickerConfig::default()
            },
            Some((mode, 16.)),
        );
        fixture
            .visual
            .read(|cx| assert_eq!(yard_ui::active_theme(cx), expected_theme));

        // Open via keyboard focus so keyboard focus ring rules apply cleanly.
        fixture.open_calendar();
        // Move focus off `selected` (Feb 27) onto `focused` (Feb 29) via keyboard arrows
        // so `selected` and `focused` are rendered on distinct cells simultaneously.
        fixture.key("right"); // Feb 28 (disabled)
        fixture.key("right"); // Feb 29 (enabled, keyboard-focused)

        // Hover an enabled day (`hovered`, Feb 21).
        let hover_selector = fixture.day_selector(hovered);
        fixture.hover(&hover_selector);

        let cal_selector = fixture.selector("calendar");
        let cal_style = cell_style(&fixture.painted_quads_in(&cal_selector));
        theme_surface_fills.push(cal_style.fills.clone());

        let resting_style = cell_style(&fixture.painted_quads_in(&fixture.day_selector(resting)));
        let today_style = cell_style(&fixture.painted_quads_in(&fixture.day_selector(today)));
        let selected_style = cell_style(&fixture.painted_quads_in(&fixture.day_selector(selected)));
        let hover_style = cell_style(&fixture.painted_quads_in(&hover_selector));
        let focus_selector = fixture.day_selector(focused);
        let focus_style = cell_style(&fixture.painted_quads_in(&focus_selector));
        let disabled_selector = fixture.day_selector(disabled);

        // Today, selected, hover, and keyboard focus are each distinct from resting and each other.
        assert_ne!(
            today_style, resting_style,
            "{mode}: today must look distinct from a resting day"
        );
        assert_ne!(
            selected_style, resting_style,
            "{mode}: selected day must look distinct from a resting day even when unfocused"
        );
        assert_ne!(
            hover_style, resting_style,
            "{mode}: hovered enabled day must look distinct from a resting day"
        );
        assert_ne!(
            focus_style, resting_style,
            "{mode}: keyboard-focused day must look distinct from a resting day"
        );
        assert_ne!(
            today_style, selected_style,
            "{mode}: today and selected must look distinct"
        );
        assert_ne!(
            today_style, hover_style,
            "{mode}: today and hover must look distinct"
        );
        assert_ne!(
            today_style, focus_style,
            "{mode}: today and focus must look distinct"
        );
        assert_ne!(
            selected_style, hover_style,
            "{mode}: selected and hover must look distinct"
        );
        assert_ne!(
            selected_style, focus_style,
            "{mode}: selected and focus must look distinct"
        );
        assert_ne!(
            hover_style, focus_style,
            "{mode}: hover and focus must look distinct"
        );
        assert!(
            fixture.has_focus_ring_on(&focus_selector),
            "{mode}: keyboard-focused day must paint the keyboard focus ring"
        );
        assert!(
            !fixture.has_focus_ring_on(&fixture.day_selector(selected)),
            "{mode}: unfocused selected day must not paint the focus ring"
        );

        // Disabled day looks distinct from enabled/today/selected/focus and refuses hover highlight.
        let disabled_before_hover = cell_style(&fixture.painted_quads_in(&disabled_selector));
        assert_ne!(
            disabled_before_hover, today_style,
            "{mode}: disabled != today"
        );
        assert_ne!(
            disabled_before_hover, selected_style,
            "{mode}: disabled != selected"
        );
        assert_ne!(
            disabled_before_hover, focus_style,
            "{mode}: disabled != focus"
        );
        fixture.hover(&disabled_selector);
        let disabled_hovered = cell_style(&fixture.painted_quads_in(&disabled_selector));
        assert_ne!(
            disabled_hovered, hover_style,
            "{mode}: hovering a disabled day must not render the enabled hover style"
        );

        // Calendar header uses Zed's ChevronLeft and ChevronRight icons through IconButton.
        assert!(
            fixture.try_bounds("ICON-ChevronLeft").is_some(),
            "{mode}: previous-month button must render IconName::ChevronLeft"
        );
        assert!(
            fixture.try_bounds("ICON-ChevronRight").is_some(),
            "{mode}: next-month button must render IconName::ChevronRight"
        );
    }

    assert_ne!(
        theme_surface_fills[0], theme_surface_fills[1],
        "dark and light themes must paint distinct theme-token colors"
    );
}

#[gpui::test]
fn narrow_width_keeps_field_and_calendar_inside_viewport_without_overlap(cx: &mut TestAppContext) {
    let viewport = size(px(320.), px(560.));
    let mut fixture = Fixture::open_sized(
        cx,
        viewport,
        PickerConfig {
            value: Some(ymd(2024, 2, 27)),
            ..PickerConfig::default()
        },
    );

    let field_selector = fixture.selector("field");
    let field = fixture.bounds(&field_selector);
    assert!(
        field.left() >= px(0.) && field.right() <= viewport.width,
        "field must fit inside narrow 320px viewport: {field:?}"
    );

    fixture.open_calendar();
    let cal_selector = fixture.selector("calendar");
    let cal = fixture.bounds(&cal_selector);
    assert!(
        cal.left() >= px(0.)
            && cal.right() <= viewport.width
            && cal.top() >= px(0.)
            && cal.bottom() <= viewport.height,
        "open calendar must stay within narrow viewport {viewport:?}, got {cal:?}"
    );

    // None of the 7 weekday column headers overlap each other.
    let header_boxes: Vec<_> = (0..7)
        .map(|col| fixture.bounds(&fixture.selector(&format!("calendar/weekday/{col}"))))
        .collect();
    for pair in header_boxes.windows(2) {
        assert!(
            !rects_overlap(pair[0], pair[1]),
            "weekday headers must not overlap at narrow width: {pair:?}"
        );
    }

    // Choosing a day still works at narrow width.
    fixture.click_day(ymd(2024, 2, 29));
    assert_eq!(fixture.changes(), vec![Some(ymd(2024, 2, 29))]);
}

#[gpui::test]
fn large_ui_font_scales_calendar_and_cells_without_overlap(cx: &mut TestAppContext) {
    let measure = |font_size: f32| {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open_themed(
            &mut app,
            size(px(1000.), px(800.)),
            PickerConfig {
                value: Some(ymd(2024, 2, 27)),
                ..PickerConfig::default()
            },
            Some(("dark", font_size)),
        );
        fixture.open_calendar();

        let field = fixture.bounds(&fixture.selector("field"));
        let cal = fixture.bounds(&fixture.selector("calendar"));
        let day_a = fixture.bounds(&fixture.day_selector(ymd(2024, 2, 27)));
        let day_b = fixture.bounds(&fixture.day_selector(ymd(2024, 2, 28)));
        let day_below = fixture.bounds(&fixture.day_selector(ymd(2024, 3, 5)));
        assert!(
            !rects_overlap(day_a, day_b),
            "adjacent day cells must not overlap at {font_size}px font"
        );
        assert!(
            !rects_overlap(day_a, day_below),
            "stacked week rows must not overlap at {font_size}px font"
        );
        (field.size, cal.size, day_a.size)
    };

    let (field_16, cal_16, day_16) = measure(16.);
    let (field_28, cal_28, day_28) = measure(28.);
    assert!(
        field_28.height > field_16.height,
        "field height must grow with UI font: 16px={field_16:?}, 28px={field_28:?}"
    );
    assert!(
        cal_28.width > cal_16.width && cal_28.height > cal_16.height,
        "calendar dimensions must grow with UI font: 16px={cal_16:?}, 28px={cal_28:?}"
    );
    assert!(
        day_28.width > day_16.width && day_28.height > day_16.height,
        "day cells must grow with UI font: 16px={day_16:?}, 28px={day_28:?}"
    );
}

#[test]
fn weekday_headers_are_never_cut_mid_character_across_en_vi_and_fa_ir() {
    for tag in ["en", "vi", "fa-IR"] {
        let (mut fixture, recorder) = Fixture::open_with_recording(
            size(px(800.), px(640.)),
            PickerConfig {
                value: Some(ymd(2024, 2, 27)),
                ..PickerConfig::default()
            },
        );
        fixture.set_locale(tag);
        recorder.clear_visual(&mut fixture.visual);
        fixture.open_calendar();

        let painted = recorder.painted_lines();
        assert!(
            painted.iter().all(|line| !line.text.contains('\u{FFFD}')),
            "{tag}: rendered text must never contain replacement characters: {painted:?}"
        );

        let week = week_info_for(tag).expect("week info");
        for (col, weekday) in week.weekdays_in_order().into_iter().enumerate() {
            let expected = [WeekdayLength::Short, WeekdayLength::Compact]
                .map(|length| format_weekday_for(tag, weekday, length));
            assert!(
                painted
                    .iter()
                    .any(|line| expected.iter().any(|name| name.as_str() == line.text)),
                "{tag}: column {col} ({weekday:?}) must paint an intact ICU weekday name from {expected:?}; painted: {painted:?}"
            );
            let bounds = fixture.bounds(&fixture.selector(&format!("calendar/weekday/{col}")));
            assert!(
                bounds.size.width > px(0.) && bounds.size.height > px(0.),
                "{tag}: weekday header {col} must have non-zero size"
            );
        }
    }
}

#[gpui::test]
fn short_window_scrolls_only_grid_keeps_header_and_status_visible_and_reveals_active_day(
    cx: &mut TestAppContext,
) {
    let viewport = size(px(320.), px(180.));

    let assert_in_viewport = |bounds: Bounds<Pixels>, name: &str| {
        assert!(
            bounds.left() >= px(0.)
                && bounds.right() <= viewport.width + px(0.5)
                && bounds.top() >= px(0.)
                && bounds.bottom() <= viewport.height + px(0.5),
            "{name} must stay inside 320x180 viewport {viewport:?}, got {bounds:?}"
        );
    };

    let assert_day_revealed = |fixture: &mut Fixture, date: chrono::NaiveDate, step: &str| {
        let prev = fixture.bounds(&fixture.selector("calendar/prev-month"));
        let heading = fixture.bounds(&fixture.selector("calendar/heading"));
        let next = fixture.bounds(&fixture.selector("calendar/next-month"));
        let status = fixture.bounds(&fixture.selector("calendar/status"));
        let day = fixture.bounds(&fixture.day_selector(date));

        assert_in_viewport(prev, &format!("{step}: prev-month"));
        assert_in_viewport(heading, &format!("{step}: heading"));
        assert_in_viewport(next, &format!("{step}: next-month"));
        assert_in_viewport(status, &format!("{step}: status"));
        assert_in_viewport(day, &format!("{step}: active day {date}"));

        let header_bottom = prev.bottom().max(heading.bottom()).max(next.bottom());
        assert!(
            day.top() >= header_bottom - px(1.) && day.bottom() <= status.top() + px(1.),
            "{step}: active day {date} ({day:?}) must be revealed between header bottom ({header_bottom:?}) and status top ({:?})",
            status.top()
        );
        (prev, heading, next, status, day)
    };

    // 1. Opening on February 29 reveals the active day while scrolling moves only the grid.
    {
        let mut app = cx.new_app();
        let feb29 = ymd(2024, 2, 29);
        let mut fixture = Fixture::open_sized(
            &mut app,
            viewport,
            PickerConfig {
                value: Some(feb29),
                ..PickerConfig::default()
            },
        );
        fixture.open_calendar();

        let (prev_before, heading_before, next_before, status_before, feb29_before) =
            assert_day_revealed(&mut fixture, feb29, "open on Feb 29");

        // Scroll the grid upward toward earlier weeks; header and status stay fixed in view.
        fixture.scroll_y_at(feb29_before.center(), px(96.));

        let prev_after = fixture.bounds(&fixture.selector("calendar/prev-month"));
        let heading_after = fixture.bounds(&fixture.selector("calendar/heading"));
        let next_after = fixture.bounds(&fixture.selector("calendar/next-month"));
        let status_after = fixture.bounds(&fixture.selector("calendar/status"));
        let feb29_after = fixture.bounds(&fixture.day_selector(feb29));

        assert!(
            feb29_after.top() > feb29_before.top() + px(1.),
            "scrolling the calendar grid must move day cells: before={feb29_before:?}, after={feb29_after:?}"
        );
        for (name, before, after) in [
            ("prev-month", prev_before, prev_after),
            ("heading", heading_before, heading_after),
            ("next-month", next_before, next_after),
            ("status", status_before, status_after),
        ] {
            assert_in_viewport(after, &format!("after grid scroll: {name}"));
            assert!(
                (f32::from(after.top()) - f32::from(before.top())).abs() <= 1.0
                    && (f32::from(after.bottom()) - f32::from(before.bottom())).abs() <= 1.0,
                "{name} must not scroll with the grid: before={before:?}, after={after:?}"
            );
        }
    }

    // 2. Reaching a later date by keyboard only keeps the active day visible at every step.
    {
        let mut app = cx.new_app();
        let start = ymd(2024, 3, 1);
        let mut fixture = Fixture::open_sized(
            &mut app,
            viewport,
            PickerConfig {
                value: Some(start),
                ..PickerConfig::default()
            },
        );
        fixture.open_calendar();
        let (prev_initial, heading_initial, next_initial, status_initial, _) =
            assert_day_revealed(&mut fixture, start, "open on Mar 1");

        // Move by keyboard only to row 5 (March 31, the last week row of March 2024).
        let steps = [
            ("down", ymd(2024, 3, 8)),
            ("down", ymd(2024, 3, 15)),
            ("down", ymd(2024, 3, 22)),
            ("down", ymd(2024, 3, 29)),
            ("right", ymd(2024, 3, 30)),
            ("right", ymd(2024, 3, 31)),
        ];
        for (key, expected) in steps {
            fixture.key(key);
            let tree = fixture.a11y_snapshot();
            assert_eq!(
                active_day_label(&tree).as_deref(),
                Some(format_full_date_for("en", expected).as_str()),
                "keyboard {key} must reach {expected}"
            );
            let (prev, heading, next, status, _) = assert_day_revealed(
                &mut fixture,
                expected,
                &format!("keyboard {key} -> {expected}"),
            );
            for (name, before, after) in [
                ("prev-month", prev_initial, prev),
                ("heading", heading_initial, heading),
                ("next-month", next_initial, next),
                ("status", status_initial, status),
            ] {
                assert!(
                    (f32::from(after.top()) - f32::from(before.top())).abs() <= 1.0
                        && (f32::from(after.bottom()) - f32::from(before.bottom())).abs() <= 1.0,
                    "{name} must stay fixed during keyboard reveal ({expected}): before={before:?}, after={after:?}"
                );
            }
        }

        fixture.key("enter");
        assert_eq!(
            fixture.changes(),
            vec![Some(ymd(2024, 3, 31))],
            "keyboard-only navigation at 320x180 must be able to commit the reached later date"
        );
    }
}

#[gpui::test]
fn selected_day_retains_visible_mark_under_hover_press_and_disabled_without_focus(
    cx: &mut TestAppContext,
) {
    let selected = ymd(2024, 2, 27);
    let ordinary = ymd(2024, 2, 21);
    let disabled_unselected = ymd(2024, 2, 28);

    for (mode, expected_theme) in [("dark", "One Dark"), ("light", "One Light")] {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open_themed(
            &mut app,
            size(px(800.), px(640.)),
            PickerConfig {
                value: Some(selected),
                constraints: DateConstraints::new().disabled_dates([disabled_unselected]),
                ..PickerConfig::default()
            },
            Some((mode, 16.)),
        );
        fixture
            .visual
            .read(|cx| assert_eq!(yard_ui::active_theme(cx), expected_theme));

        // 1. Open purely by pointer (no keyboard focus ring anywhere) and verify resting,
        //    hover, press, and disabled states all keep a visible selected mark.
        fixture.open_calendar();

        let selected_sel = fixture.day_selector(selected);
        let ordinary_sel = fixture.day_selector(ordinary);
        let disabled_sel = fixture.day_selector(disabled_unselected);
        let outside_center = fixture.bounds("outside").center();

        assert!(
            !fixture.has_focus_ring_on(&selected_sel),
            "{mode}: pointer-opened selected day must not draw a keyboard focus ring"
        );

        // Resting: selected differs from ordinary.
        let ordinary_resting = cell_style(&fixture.painted_quads_in(&ordinary_sel));
        let selected_resting = cell_style(&fixture.painted_quads_in(&selected_sel));
        assert_ne!(
            selected_resting, ordinary_resting,
            "{mode}: resting selected day must show a visible selected mark"
        );

        // Hover: hovered selected day keeps a visible selected mark distinct from hovered ordinary.
        fixture.hover(&ordinary_sel);
        let ordinary_hover = cell_style(&fixture.painted_quads_in(&ordinary_sel));
        fixture.hover(&selected_sel);
        let selected_hover = cell_style(&fixture.painted_quads_in(&selected_sel));
        assert!(
            !fixture.has_focus_ring_on(&selected_sel),
            "{mode}: pointer-hovered selected day must not have keyboard focus ring"
        );
        assert_ne!(
            selected_hover, ordinary_hover,
            "{mode}: hover must not erase the selected day's visible mark (selected={selected_hover:?}, ordinary={ordinary_hover:?})"
        );
        assert!(
            !selected_hover.fills.is_empty() || !selected_hover.borders.is_empty(),
            "{mode}: hovered selected day must paint visible quads"
        );

        // Press: pressed selected day keeps a visible selected mark distinct from pressed ordinary.
        fixture.mouse_down(&ordinary_sel);
        let ordinary_pressed = cell_style(&fixture.painted_quads_in(&ordinary_sel));
        fixture.mouse_up_at(outside_center);
        assert!(fixture.calendar_is_open());

        fixture.mouse_down(&selected_sel);
        let selected_pressed = cell_style(&fixture.painted_quads_in(&selected_sel));
        fixture.mouse_up_at(outside_center);
        assert!(fixture.calendar_is_open());
        assert!(
            !fixture.has_focus_ring_on(&selected_sel),
            "{mode}: pointer-pressed selected day must not have keyboard focus ring"
        );
        assert_ne!(
            selected_pressed, ordinary_pressed,
            "{mode}: press must not erase the selected day's visible mark (selected={selected_pressed:?}, ordinary={ordinary_pressed:?})"
        );
        assert!(
            !selected_pressed.fills.is_empty() || !selected_pressed.borders.is_empty(),
            "{mode}: pressed selected day must paint visible quads"
        );

        // Disabled (pointer modality): disabling selected still keeps a visible selected mark.
        fixture.set_constraints(
            DateConstraints::new().disabled_dates([selected, disabled_unselected]),
        );
        assert!(fixture.calendar_is_open());
        fixture.leave_hover();
        assert!(
            !fixture.has_focus_ring_on(&selected_sel),
            "{mode}: disabled selected day must not have keyboard focus ring"
        );
        let unselected_disabled = cell_style(&fixture.painted_quads_in(&disabled_sel));
        let selected_disabled = cell_style(&fixture.painted_quads_in(&selected_sel));
        assert_ne!(
            selected_disabled, unselected_disabled,
            "{mode}: disabled selected day must keep a visible selected mark (selected={selected_disabled:?}, unselected={unselected_disabled:?})"
        );

        // 2. Move keyboard focus onto a different day (Feb 29) so `selected` is completely
        //    unfocused, and re-verify resting, hover, and disabled states without focus.
        fixture.set_constraints(DateConstraints::new().disabled_dates([disabled_unselected]));
        fixture.key("right"); // Feb 28
        fixture.key("right"); // Feb 29 (keyboard-focused)
        assert!(
            !fixture.has_focus_ring_on(&selected_sel),
            "{mode}: unfocused selected day must not paint the focus ring"
        );

        fixture.hover(&ordinary_sel);
        let unfocused_ordinary_hover = cell_style(&fixture.painted_quads_in(&ordinary_sel));
        fixture.hover(&selected_sel);
        let unfocused_selected_hover = cell_style(&fixture.painted_quads_in(&selected_sel));
        assert!(
            !fixture.has_focus_ring_on(&selected_sel),
            "{mode}: hovering unfocused selected day must not paint the focus ring"
        );
        assert_ne!(
            unfocused_selected_hover, unfocused_ordinary_hover,
            "{mode}: hovering unfocused selected day must keep its visible selected mark"
        );

        fixture.set_constraints(
            DateConstraints::new().disabled_dates([selected, disabled_unselected]),
        );
        fixture.leave_hover();
        assert!(
            !fixture.has_focus_ring_on(&selected_sel),
            "{mode}: unfocused disabled selected day must not paint the focus ring"
        );
        let unfocused_unselected_disabled = cell_style(&fixture.painted_quads_in(&disabled_sel));
        let unfocused_selected_disabled = cell_style(&fixture.painted_quads_in(&selected_sel));
        assert_ne!(
            unfocused_selected_disabled, unfocused_unselected_disabled,
            "{mode}: unfocused disabled selected day must keep its visible selected mark"
        );
        fixture.hover(&selected_sel);
        let unfocused_selected_disabled_hover =
            cell_style(&fixture.painted_quads_in(&selected_sel));
        assert_ne!(
            unfocused_selected_disabled_hover, unfocused_unselected_disabled,
            "{mode}: hovering unfocused disabled selected day must keep its visible selected mark"
        );
    }
}

#[test]
fn weekday_headers_use_short_names_in_vietnamese_keep_english_and_fit_columns_without_overlap() {
    const VI_SHORT: [&str; 7] = ["T2", "T3", "T4", "T5", "T6", "T7", "CN"];
    const VI_ABBREVIATED: [&str; 6] = ["Thứ 2", "Thứ 3", "Thứ 4", "Thứ 5", "Thứ 6", "Thứ 7"];
    const EN_ABBREVIATED: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const EN_SHORT: [&str; 7] = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];

    let layouts = [
        (
            "default",
            size(px(800.), px(640.)),
            Some(("dark", 16.)),
            false,
        ),
        (
            "narrow",
            size(px(320.), px(560.)),
            Some(("dark", 16.)),
            false,
        ),
        (
            "large-font",
            size(px(1000.), px(800.)),
            Some(("dark", 28.)),
            false,
        ),
        (
            "narrow-large-font",
            size(px(320.), px(560.)),
            Some(("dark", 28.)),
            true,
        ),
    ];

    for (case, viewport, theme, allow_en_short) in layouts {
        for tag in ["en", "vi"] {
            let (mut fixture, recorder) = Fixture::open_themed_with_recording(
                viewport,
                PickerConfig {
                    value: Some(ymd(2028, 2, 14)),
                    ..PickerConfig::default()
                },
                theme,
            );
            fixture.set_locale(tag);
            fixture.open_calendar();
            recorder.clear_visual(&mut fixture.visual);
            fixture.draw();

            let painted = recorder.painted_lines();
            let painted_texts: Vec<_> = painted.iter().map(|line| line.text.as_str()).collect();
            assert!(
                painted_texts.iter().all(|line| !line.contains('\u{FFFD}')),
                "{case}/{tag}: painted text must never contain replacement characters: {painted_texts:?}"
            );

            // Accessible names always stay the full localized weekday names.
            let expected_a11y: Vec<_> = week_info_for(tag)
                .expect("week info")
                .weekdays_in_order()
                .into_iter()
                .map(|day| format_weekday_for(tag, day, WeekdayLength::Long).to_string())
                .collect();
            let tree = fixture.a11y_snapshot();
            let actual_a11y: Vec<_> = column_headers(&tree)
                .into_iter()
                .map(|(_, node)| node.label().unwrap_or_default().to_owned())
                .collect();
            assert_eq!(
                actual_a11y, expected_a11y,
                "{case}/{tag}: column header accessible names must stay full weekday names"
            );

            // Determine expected visible header labels.
            let expected_headers: [&str; 7] = if tag == "vi" {
                for forbidden in VI_ABBREVIATED {
                    assert!(
                        painted_texts.iter().all(|&text| text != forbidden),
                        "{case}/vi: must paint short weekday headers (T2..CN), not overflowing {forbidden:?}; painted={painted_texts:?}"
                    );
                }
                VI_SHORT
            } else if allow_en_short && EN_SHORT.iter().all(|&label| painted_texts.contains(&label))
            {
                EN_SHORT
            } else {
                EN_ABBREVIATED
            };

            let mut col_boxes = Vec::with_capacity(7);
            let mut text_boxes = Vec::with_capacity(7);
            for (col, &label) in expected_headers.iter().enumerate() {
                let line = painted.iter().find(|line| line.text == label).unwrap_or_else(|| {
                    panic!(
                        "{case}/{tag}: column {col} must paint header {label:?}; painted={painted_texts:?}"
                    )
                });
                let col_bounds =
                    fixture.bounds(&fixture.selector(&format!("calendar/weekday/{col}")));
                assert!(
                    col_bounds.left() >= px(0.) && col_bounds.right() <= viewport.width + px(0.5),
                    "{case}/{tag}: column {col} ({col_bounds:?}) must stay inside viewport {viewport:?}"
                );
                assert!(
                    line.width <= col_bounds.size.width && line.height <= col_bounds.size.height,
                    "{case}/{tag}: column {col} header {label:?} text size ({:?} x {:?}) must fit inside column bounds ({:?} x {:?})",
                    line.width,
                    line.height,
                    col_bounds.size.width,
                    col_bounds.size.height,
                );
                let text_bounds = Bounds::new(
                    point(
                        col_bounds.left() + (col_bounds.size.width - line.width) / 2.,
                        col_bounds.top() + (col_bounds.size.height - line.height) / 2.,
                    ),
                    size(line.width, line.height),
                );
                assert!(
                    text_bounds.left() >= col_bounds.left()
                        && text_bounds.right() <= col_bounds.right()
                        && text_bounds.top() >= col_bounds.top()
                        && text_bounds.bottom() <= col_bounds.bottom(),
                    "{case}/{tag}: column {col} header {label:?} text bounds {text_bounds:?} must fit inside column {col_bounds:?}"
                );
                col_boxes.push(col_bounds);
                text_boxes.push(text_bounds);
            }

            for col in 0..6 {
                assert!(
                    !rects_overlap(col_boxes[col], col_boxes[col + 1]),
                    "{case}/{tag}: columns {col} and {} must not overlap: {:?} vs {:?}",
                    col + 1,
                    col_boxes[col],
                    col_boxes[col + 1]
                );
                assert!(
                    !rects_overlap(text_boxes[col], text_boxes[col + 1]),
                    "{case}/{tag}: header text bounds for columns {col} and {} must not overlap: {:?} vs {:?}",
                    col + 1,
                    text_boxes[col],
                    text_boxes[col + 1]
                );
            }
        }
    }
}
