//! Visual, theme, narrow-width, short-window, and large-UI-font layout tests for
//! `DateRangePicker` (`docs/src/development/date-pickers.md`, part C).

#[allow(dead_code)]
#[path = "support/date_range_picker.rs"]
mod support;

use gpui::{Bounds, Hsla, Pixels, Quad, TestAppContext, point, px, size};
use support::{Fixture, RangePickerConfig, active_day_matches, column_headers, range, ymd};
use yard_i18n::{WeekdayLength, format_weekday_for, week_info_for};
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
fn start_end_interior_hover_preview_disabled_today_and_focus_are_distinct_in_dark_and_light(
    cx: &mut TestAppContext,
) {
    let mut theme_surface_fills = Vec::new();

    for (mode, expected_theme) in [("dark", "One Dark"), ("light", "One Light")] {
        let mut app = cx.new_app();
        let resting = ymd(2024, 2, 5);
        let today = ymd(2024, 2, 6);
        let disabled = ymd(2024, 2, 7);
        let start = ymd(2024, 2, 12);
        let interior = ymd(2024, 2, 13);
        let end = ymd(2024, 2, 15);
        let focused = ymd(2024, 2, 19); // 1 week below start (Feb 12)
        let ordinary_hover = ymd(2024, 2, 21);

        let mut fixture = Fixture::open_themed(
            &mut app,
            size(px(800.), px(640.)),
            RangePickerConfig {
                value: Some(range(start, end)),
                today: Some(today),
                constraints: DateConstraints::new().disabled_dates([disabled]),
                ..RangePickerConfig::default()
            },
            Some((mode, 16.)),
        );
        fixture
            .visual
            .read(|cx| assert_eq!(yard_ui::active_theme(cx), expected_theme));

        fixture.open_calendar();
        // Move keyboard focus off `start` (Feb 12) down one week onto `focused` (Feb 19)
        // so start, interior, end, today, disabled, resting, and focus are all separate cells.
        fixture.key("down");
        assert!(active_day_matches(
            &fixture.drawn_a11y_tree(),
            "en",
            focused
        ));

        let cal_style = cell_style(&fixture.painted_quads_in(&fixture.selector("calendar")));
        theme_surface_fills.push(cal_style.fills.clone());

        let resting_sel = fixture.day_selector(resting);
        let today_sel = fixture.day_selector(today);
        let disabled_sel = fixture.day_selector(disabled);
        let start_sel = fixture.day_selector(start);
        let interior_sel = fixture.day_selector(interior);
        let end_sel = fixture.day_selector(end);
        let focus_sel = fixture.day_selector(focused);
        let ordinary_hover_sel = fixture.day_selector(ordinary_hover);

        let resting_style = cell_style(&fixture.painted_quads_in(&resting_sel));
        let today_style = cell_style(&fixture.painted_quads_in(&today_sel));
        let disabled_style = cell_style(&fixture.painted_quads_in(&disabled_sel));
        let start_style = cell_style(&fixture.painted_quads_in(&start_sel));
        let interior_style = cell_style(&fixture.painted_quads_in(&interior_sel));
        let end_style = cell_style(&fixture.painted_quads_in(&end_sel));
        let focus_style = cell_style(&fixture.painted_quads_in(&focus_sel));

        // 1. Committed range start, end, interior, today, disabled, and focus are distinct.
        assert_ne!(
            start_style, resting_style,
            "{mode}: range start must look distinct from resting"
        );
        assert_ne!(
            end_style, resting_style,
            "{mode}: range end must look distinct from resting"
        );
        assert_ne!(
            interior_style, resting_style,
            "{mode}: range interior must look distinct from resting"
        );
        assert_ne!(
            today_style, resting_style,
            "{mode}: today must look distinct from resting"
        );
        assert_ne!(
            focus_style, resting_style,
            "{mode}: keyboard focus must look distinct from resting"
        );

        assert_ne!(
            start_style, interior_style,
            "{mode}: range start must look distinct from range interior"
        );
        assert_ne!(
            end_style, interior_style,
            "{mode}: range end must look distinct from range interior"
        );
        assert_ne!(start_style, today_style, "{mode}: start != today");
        assert_ne!(end_style, today_style, "{mode}: end != today");
        assert_ne!(interior_style, today_style, "{mode}: interior != today");
        assert_ne!(start_style, disabled_style, "{mode}: start != disabled");
        assert_ne!(end_style, disabled_style, "{mode}: end != disabled");
        assert_ne!(
            interior_style, disabled_style,
            "{mode}: interior != disabled"
        );
        assert_ne!(today_style, disabled_style, "{mode}: today != disabled");
        assert_ne!(focus_style, start_style, "{mode}: focus != start");
        assert_ne!(focus_style, end_style, "{mode}: focus != end");
        assert_ne!(focus_style, interior_style, "{mode}: focus != interior");
        assert_ne!(focus_style, today_style, "{mode}: focus != today");
        assert_ne!(focus_style, disabled_style, "{mode}: focus != disabled");

        assert!(
            fixture.has_focus_ring_on(&focus_sel),
            "{mode}: keyboard-focused day must paint the keyboard focus ring"
        );
        assert!(
            !fixture.has_focus_ring_on(&start_sel)
                && !fixture.has_focus_ring_on(&interior_sel)
                && !fixture.has_focus_ring_on(&end_sel),
            "{mode}: unfocused range cells must not paint the keyboard focus ring"
        );

        // Disabled day refuses enabled hover styling.
        fixture.hover(&ordinary_hover_sel);
        let ordinary_hover_style = cell_style(&fixture.painted_quads_in(&ordinary_hover_sel));
        assert_ne!(ordinary_hover_style, resting_style);
        fixture.hover(&disabled_sel);
        let disabled_hover_style = cell_style(&fixture.painted_quads_in(&disabled_sel));
        assert_ne!(
            disabled_hover_style, ordinary_hover_style,
            "{mode}: hovering a disabled day must not render the enabled hover style"
        );
        fixture.leave_hover();

        // 2. Hover preview (draft start = Feb 19, hovering candidate end = Feb 22):
        //    preview interior (Feb 20) and hovered candidate end (Feb 22) are visually distinct.
        let draft_start = ymd(2024, 2, 19);
        let preview_mid = ymd(2024, 2, 20);
        let preview_end = ymd(2024, 2, 22);
        fixture.click_day(draft_start);
        fixture.hover_day(preview_end);

        let draft_start_style =
            cell_style(&fixture.painted_quads_in(&fixture.day_selector(draft_start)));
        let preview_mid_style =
            cell_style(&fixture.painted_quads_in(&fixture.day_selector(preview_mid)));
        let preview_end_style =
            cell_style(&fixture.painted_quads_in(&fixture.day_selector(preview_end)));

        assert_ne!(
            preview_mid_style, resting_style,
            "{mode}: hover preview interior must look distinct from resting"
        );
        assert_ne!(
            preview_mid_style, draft_start_style,
            "{mode}: hover preview interior must look distinct from draft start"
        );
        assert_ne!(
            preview_mid_style, today_style,
            "{mode}: hover preview interior must look distinct from today"
        );
        assert_ne!(
            preview_mid_style, disabled_style,
            "{mode}: hover preview interior must look distinct from disabled"
        );
        assert_ne!(
            preview_end_style, resting_style,
            "{mode}: hovered preview end must look distinct from resting"
        );
        assert_ne!(
            preview_end_style, draft_start_style,
            "{mode}: hovered preview end must look distinct from draft start"
        );
        assert_ne!(
            preview_end_style, interior_style,
            "{mode}: hovered preview end must look distinct from committed interior"
        );
        assert_ne!(
            preview_end_style, today_style,
            "{mode}: hovered preview end must look distinct from today"
        );
        assert_ne!(
            preview_end_style, disabled_style,
            "{mode}: hovered preview end must look distinct from disabled"
        );

        // Leaving hover clears the preview highlight back to resting.
        fixture.leave_hover();
        let after_leave_mid =
            cell_style(&fixture.painted_quads_in(&fixture.day_selector(preview_mid)));
        assert_eq!(
            after_leave_mid, resting_style,
            "{mode}: leaving hover must clear preview interior highlight"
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
fn range_ends_retain_visible_mark_under_hover_press_and_disabled_without_focus(
    cx: &mut TestAppContext,
) {
    let start = ymd(2024, 2, 12);
    let end = ymd(2024, 2, 15);
    let ordinary = ymd(2024, 2, 21);
    let disabled_unselected = ymd(2024, 2, 22);

    for (mode, expected_theme) in [("dark", "One Dark"), ("light", "One Light")] {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open_themed(
            &mut app,
            size(px(800.), px(640.)),
            RangePickerConfig {
                value: Some(range(start, end)),
                constraints: DateConstraints::new().disabled_dates([disabled_unselected]),
                ..RangePickerConfig::default()
            },
            Some((mode, 16.)),
        );
        fixture
            .visual
            .read(|cx| assert_eq!(yard_ui::active_theme(cx), expected_theme));

        fixture.open_calendar();
        let end_sel = fixture.day_selector(end);
        let ordinary_sel = fixture.day_selector(ordinary);
        let disabled_sel = fixture.day_selector(disabled_unselected);
        let outside_center = fixture.bounds("outside").center();

        assert!(
            !fixture.has_focus_ring_on(&end_sel),
            "{mode}: pointer-opened range end must not draw keyboard focus ring"
        );

        // Hover on range end stays distinct from hover on ordinary day.
        fixture.hover(&ordinary_sel);
        let ordinary_hover = cell_style(&fixture.painted_quads_in(&ordinary_sel));
        fixture.hover(&end_sel);
        let end_hover = cell_style(&fixture.painted_quads_in(&end_sel));
        assert_ne!(
            end_hover, ordinary_hover,
            "{mode}: hover must not erase the range end's visible selected mark"
        );

        // Press on range end stays distinct from press on ordinary day.
        fixture.mouse_down(&ordinary_sel);
        let ordinary_pressed = cell_style(&fixture.painted_quads_in(&ordinary_sel));
        fixture.mouse_up_at(outside_center);
        assert!(fixture.calendar_is_open());

        fixture.mouse_down(&end_sel);
        let end_pressed = cell_style(&fixture.painted_quads_in(&end_sel));
        fixture.mouse_up_at(outside_center);
        assert!(fixture.calendar_is_open());
        assert_ne!(
            end_pressed, ordinary_pressed,
            "{mode}: press must not erase the range end's visible selected mark"
        );

        // Disabled range end stays distinct from unselected disabled day.
        fixture.set_constraints(DateConstraints::new().disabled_dates([end, disabled_unselected]));
        fixture.leave_hover();
        let unselected_disabled = cell_style(&fixture.painted_quads_in(&disabled_sel));
        let end_disabled = cell_style(&fixture.painted_quads_in(&end_sel));
        assert_ne!(
            end_disabled, unselected_disabled,
            "{mode}: disabled range end must keep a visible selected mark"
        );
    }
}

#[gpui::test]
fn narrow_width_keeps_field_calendar_and_apply_inside_viewport_without_overlap(
    cx: &mut TestAppContext,
) {
    let viewport = size(px(320.), px(560.));
    let mut fixture = Fixture::open_sized(
        cx,
        viewport,
        RangePickerConfig {
            value: Some(range(ymd(2024, 2, 12), ymd(2024, 2, 15))),
            ..RangePickerConfig::default()
        },
    );

    let field = fixture.bounds(&fixture.selector("field"));
    assert!(
        field.left() >= px(0.) && field.right() <= viewport.width,
        "field must fit inside narrow 320px viewport: {field:?}"
    );

    fixture.open_calendar();
    let cal = fixture.bounds(&fixture.selector("calendar"));
    assert!(
        cal.left() >= px(0.)
            && cal.right() <= viewport.width
            && cal.top() >= px(0.)
            && cal.bottom() <= viewport.height,
        "open range calendar must stay within narrow viewport {viewport:?}, got {cal:?}"
    );

    let apply = fixture.bounds(&fixture.selector("calendar/apply"));
    assert!(
        apply.left() >= px(0.)
            && apply.right() <= viewport.width
            && apply.top() >= px(0.)
            && apply.bottom() <= viewport.height,
        "Apply button must stay reachable inside narrow viewport {viewport:?}, got {apply:?}"
    );

    let header_boxes: Vec<_> = (0..7)
        .map(|col| fixture.bounds(&fixture.selector(&format!("calendar/weekday/{col}"))))
        .collect();
    for pair in header_boxes.windows(2) {
        assert!(
            !rects_overlap(pair[0], pair[1]),
            "weekday headers must not overlap at narrow width: {pair:?}"
        );
    }

    // Selecting a range and clicking Apply still works at narrow width.
    fixture.click_day(ymd(2024, 2, 20));
    fixture.click_day(ymd(2024, 2, 22));
    fixture.click("calendar/apply");
    assert_eq!(
        fixture.changes(),
        vec![Some(range(ymd(2024, 2, 20), ymd(2024, 2, 22)))]
    );
}

#[gpui::test]
fn short_window_scrolls_only_grid_keeps_header_apply_and_status_visible_and_reveals_active_day(
    cx: &mut TestAppContext,
) {
    let viewport = size(px(320.), px(220.));

    let assert_in_viewport = |bounds: Bounds<Pixels>, name: &str| {
        assert!(
            bounds.left() >= px(0.)
                && bounds.right() <= viewport.width + px(0.5)
                && bounds.top() >= px(0.)
                && bounds.bottom() <= viewport.height + px(0.5),
            "{name} must stay inside 320x220 viewport {viewport:?}, got {bounds:?}"
        );
    };

    let assert_day_revealed = |fixture: &mut Fixture, date: chrono::NaiveDate, step: &str| {
        let prev = fixture.bounds(&fixture.selector("calendar/prev-month"));
        let heading = fixture.bounds(&fixture.selector("calendar/heading"));
        let next = fixture.bounds(&fixture.selector("calendar/next-month"));
        let apply = fixture.bounds(&fixture.selector("calendar/apply"));
        let status = fixture.bounds(&fixture.selector("calendar/status"));
        let day = fixture.bounds(&fixture.day_selector(date));

        assert_in_viewport(prev, &format!("{step}: prev-month"));
        assert_in_viewport(heading, &format!("{step}: heading"));
        assert_in_viewport(next, &format!("{step}: next-month"));
        assert_in_viewport(apply, &format!("{step}: apply"));
        assert_in_viewport(status, &format!("{step}: status"));
        assert_in_viewport(day, &format!("{step}: active day {date}"));

        let header_bottom = prev.bottom().max(heading.bottom()).max(next.bottom());
        let footer_top = apply.top().min(status.top());
        assert!(
            day.top() >= header_bottom - px(1.) && day.bottom() <= footer_top + px(1.),
            "{step}: active day {date} ({day:?}) must be revealed between header ({header_bottom:?}) and footer ({footer_top:?})"
        );
        (prev, heading, next, apply, status, day)
    };

    // 1. Opening on February 29 reveals active day; scrolling moves only the grid.
    {
        let mut app = cx.new_app();
        let feb29 = ymd(2024, 2, 29);
        let mut fixture = Fixture::open_sized(
            &mut app,
            viewport,
            RangePickerConfig {
                value: Some(range(feb29, feb29)),
                ..RangePickerConfig::default()
            },
        );
        fixture.open_calendar();

        let (prev_b, heading_b, next_b, apply_b, status_b, feb29_b) =
            assert_day_revealed(&mut fixture, feb29, "open on Feb 29");

        fixture.scroll_y_at(feb29_b.center(), px(96.));

        let prev_a = fixture.bounds(&fixture.selector("calendar/prev-month"));
        let heading_a = fixture.bounds(&fixture.selector("calendar/heading"));
        let next_a = fixture.bounds(&fixture.selector("calendar/next-month"));
        let apply_a = fixture.bounds(&fixture.selector("calendar/apply"));
        let status_a = fixture.bounds(&fixture.selector("calendar/status"));
        let feb29_a = fixture.bounds(&fixture.day_selector(feb29));

        assert!(
            feb29_a.top() > feb29_b.top() + px(1.),
            "scrolling the range calendar grid must move day cells: before={feb29_b:?}, after={feb29_a:?}"
        );
        for (name, before, after) in [
            ("prev-month", prev_b, prev_a),
            ("heading", heading_b, heading_a),
            ("next-month", next_b, next_a),
            ("apply", apply_b, apply_a),
            ("status", status_b, status_a),
        ] {
            assert_in_viewport(after, &format!("after grid scroll: {name}"));
            assert!(
                (f32::from(after.top()) - f32::from(before.top())).abs() <= 1.0
                    && (f32::from(after.bottom()) - f32::from(before.bottom())).abs() <= 1.0,
                "{name} must stay fixed while grid scrolls: before={before:?}, after={after:?}"
            );
        }
    }

    // 2. Keyboard navigation to bottom week row keeps active day revealed while header/footer stay fixed.
    {
        let mut app = cx.new_app();
        let mar1 = ymd(2024, 3, 1);
        let mut fixture = Fixture::open_sized(
            &mut app,
            viewport,
            RangePickerConfig {
                value: Some(range(mar1, mar1)),
                ..RangePickerConfig::default()
            },
        );
        fixture.open_calendar();
        assert_day_revealed(&mut fixture, mar1, "open on Mar 1");

        for (key, expected) in [
            ("down", ymd(2024, 3, 8)),
            ("down", ymd(2024, 3, 15)),
            ("down", ymd(2024, 3, 22)),
            ("down", ymd(2024, 3, 29)),
            ("right", ymd(2024, 3, 30)),
            ("right", ymd(2024, 3, 31)),
        ] {
            fixture.key(key);
            assert!(active_day_matches(
                &fixture.drawn_a11y_tree(),
                "en",
                expected
            ));
            assert_day_revealed(
                &mut fixture,
                expected,
                &format!("keyboard {key} -> {expected}"),
            );
        }
    }
}

#[gpui::test]
fn large_ui_font_scales_range_picker_calendar_cells_and_apply_without_overlap(
    cx: &mut TestAppContext,
) {
    let measure = |font_size: f32| {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open_themed(
            &mut app,
            size(px(1000.), px(900.)),
            RangePickerConfig {
                value: Some(range(ymd(2024, 2, 12), ymd(2024, 2, 15))),
                ..RangePickerConfig::default()
            },
            Some(("dark", font_size)),
        );
        fixture.open_calendar();

        let field = fixture.bounds(&fixture.selector("field"));
        let cal = fixture.bounds(&fixture.selector("calendar"));
        let apply = fixture.bounds(&fixture.selector("calendar/apply"));
        let grid = fixture.bounds(&fixture.selector("calendar/grid"));
        let day_a = fixture.bounds(&fixture.day_selector(ymd(2024, 2, 12)));
        let day_b = fixture.bounds(&fixture.day_selector(ymd(2024, 2, 13)));
        let day_below = fixture.bounds(&fixture.day_selector(ymd(2024, 2, 19)));
        assert!(
            !rects_overlap(day_a, day_b),
            "adjacent day cells must not overlap at {font_size}px font"
        );
        assert!(
            !rects_overlap(day_a, day_below),
            "stacked week rows must not overlap at {font_size}px font"
        );
        assert!(
            !rects_overlap(grid, apply),
            "calendar grid and Apply button must not overlap at {font_size}px font"
        );
        (field.size, cal.size, day_a.size, apply.size)
    };

    let (field_16, cal_16, day_16, apply_16) = measure(16.);
    let (field_28, cal_28, day_28, apply_28) = measure(28.);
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
    assert!(
        apply_28.height > apply_16.height,
        "Apply button must scale with UI font: 16px={apply_16:?}, 28px={apply_28:?}"
    );
}

#[test]
fn weekday_headers_are_never_cut_mid_character_across_en_vi_and_fa_ir() {
    for tag in ["en", "vi", "fa-IR"] {
        let (mut fixture, recorder) = Fixture::open_with_recording(
            size(px(800.), px(640.)),
            RangePickerConfig {
                value: Some(range(ymd(2024, 2, 12), ymd(2024, 2, 15))),
                ..RangePickerConfig::default()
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
            assert!(bounds.size.width > px(0.) && bounds.size.height > px(0.));
        }
    }
}

#[gpui::test]
fn short_narrow_large_font_keeps_apply_visible_and_clickable_to_commit_once(
    cx: &mut TestAppContext,
) {
    let viewport = size(px(320.), px(220.));
    let initial = range(ymd(2024, 2, 12), ymd(2024, 2, 15));

    for (mode, expected_theme) in [("light", "One Light"), ("dark", "One Dark")] {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open_themed(
            &mut app,
            viewport,
            RangePickerConfig {
                value: Some(initial),
                ..RangePickerConfig::default()
            },
            Some((mode, 28.)),
        );
        fixture
            .visual
            .read(|cx| assert_eq!(yard_ui::active_theme(cx), expected_theme));

        fixture.open_calendar();

        let assert_apply_visible = |fixture: &mut Fixture, phase: &str| {
            let cal = fixture.bounds(&fixture.selector("calendar"));
            let prev = fixture.bounds(&fixture.selector("calendar/prev-month"));
            let heading = fixture.bounds(&fixture.selector("calendar/heading"));
            let next = fixture.bounds(&fixture.selector("calendar/next-month"));
            let status = fixture.bounds(&fixture.selector("calendar/status"));
            let apply = fixture.bounds(&fixture.selector("calendar/apply"));

            assert!(
                apply.size.width > px(0.) && apply.size.height > px(0.),
                "{mode} ({phase}): Apply must have non-zero hit area: {apply:?}"
            );
            assert!(
                apply.left() >= px(0.)
                    && apply.right() <= viewport.width + px(0.5)
                    && apply.top() >= px(0.)
                    && apply.bottom() <= viewport.height + px(0.5),
                "{mode} ({phase}): Apply must be fully visible inside 320x220 viewport {viewport:?}, got {apply:?}"
            );
            assert!(
                apply.left() >= cal.left() - px(0.5)
                    && apply.right() <= cal.right() + px(0.5)
                    && apply.top() >= cal.top() - px(0.5)
                    && apply.bottom() <= cal.bottom() + px(0.5),
                "{mode} ({phase}): Apply ({apply:?}) must stay inside calendar bounds ({cal:?})"
            );
            let header_bottom = prev.bottom().max(heading.bottom()).max(next.bottom());
            assert!(
                apply.top() >= header_bottom - px(0.5),
                "{mode} ({phase}): Apply ({apply:?}) must not overlap calendar header (bottom={header_bottom:?})"
            );
            assert!(
                !rects_overlap(apply, status),
                "{mode} ({phase}): Apply ({apply:?}) must not overlap status ({status:?})"
            );
        };

        // Opening with Feb 12..=15 at 320x220 and 28px UI font keeps Apply unclipped.
        assert_apply_visible(&mut fixture, "on open");

        // Select a valid different range (Feb 12..=13) via keyboard to enable Apply.
        fixture.key("enter"); // start = Feb 12
        fixture.key("right"); // Feb 13
        fixture.key("enter"); // end = Feb 13
        assert!(fixture.changes().is_empty());
        assert_apply_visible(&mut fixture, "after enabling Apply");

        // A real pointer click on Apply commits once and closes the calendar.
        fixture.click("calendar/apply");
        let expected = range(ymd(2024, 2, 12), ymd(2024, 2, 13));
        assert_eq!(
            fixture.changes(),
            vec![Some(expected)],
            "{mode}: real click on enabled Apply at 320x220 28px must commit once"
        );
        assert!(
            !fixture.calendar_is_open(),
            "{mode}: real click on enabled Apply must close calendar"
        );
        assert_eq!(fixture.value(), Some(expected));
    }
}

#[gpui::test]
fn preview_by_keys_and_hover_paints_apart_from_chosen_range_for_valid_and_blocked_spans(
    cx: &mut TestAppContext,
) {
    let resting = ymd(2024, 2, 5);
    let blackout = ymd(2024, 2, 14);
    let valid_start = ymd(2024, 2, 19);
    let valid_mid = ymd(2024, 2, 20);
    let valid_end = ymd(2024, 2, 22);
    let blocked_start = ymd(2024, 2, 12);
    let blocked_mid = ymd(2024, 2, 13);
    let blocked_end = ymd(2024, 2, 15);

    for (mode, expected_theme) in [("dark", "One Dark"), ("light", "One Light")] {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open_themed(
            &mut app,
            size(px(800.), px(640.)),
            RangePickerConfig {
                value: Some(range(valid_start, valid_end)),
                constraints: DateConstraints::new().disabled_dates([blackout]),
                ..RangePickerConfig::default()
            },
            Some((mode, 16.)),
        );
        fixture
            .visual
            .read(|cx| assert_eq!(yard_ui::active_theme(cx), expected_theme));

        fixture.open_calendar();

        let resting_sel = fixture.day_selector(resting);
        let valid_start_sel = fixture.day_selector(valid_start);
        let valid_mid_sel = fixture.day_selector(valid_mid);
        let valid_end_sel = fixture.day_selector(valid_end);
        let blocked_start_sel = fixture.day_selector(blocked_start);
        let blocked_mid_sel = fixture.day_selector(blocked_mid);
        let blackout_sel = fixture.day_selector(blackout);
        let blocked_end_sel = fixture.day_selector(blocked_end);

        // Capture chosen-range styles: first with focus on Feb 22 (apples-to-apples for key preview),
        // then with focus away (Feb 26) for resting, chosen interior, and hovered chosen end.
        fixture.key("right"); // Feb 20
        fixture.key("right"); // Feb 21
        fixture.key("right"); // Feb 22
        assert!(active_day_matches(
            &fixture.drawn_a11y_tree(),
            "en",
            valid_end
        ));
        let chosen_end_focused = cell_style(&fixture.painted_quads_in(&valid_end_sel));

        fixture.key("down"); // Feb 29 (off the chosen range)
        let resting_style = cell_style(&fixture.painted_quads_in(&resting_sel));
        let chosen_start_style = cell_style(&fixture.painted_quads_in(&valid_start_sel));
        let chosen_interior_style = cell_style(&fixture.painted_quads_in(&valid_mid_sel));
        let chosen_end_style = cell_style(&fixture.painted_quads_in(&valid_end_sel));
        let disabled_resting_style = cell_style(&fixture.painted_quads_in(&blackout_sel));

        fixture.hover(&valid_end_sel);
        let chosen_end_hovered = cell_style(&fixture.painted_quads_in(&valid_end_sel));
        fixture.leave_hover();

        // 1. Keyboard preview toward a valid end (start = Feb 19, active = Feb 22).
        fixture.click_day(valid_start);
        fixture.key("right"); // Feb 20
        fixture.key("right"); // Feb 21
        fixture.key("right"); // Feb 22
        assert!(active_day_matches(
            &fixture.drawn_a11y_tree(),
            "en",
            valid_end
        ));

        let key_start = cell_style(&fixture.painted_quads_in(&valid_start_sel));
        let key_mid = cell_style(&fixture.painted_quads_in(&valid_mid_sel));
        let key_end = cell_style(&fixture.painted_quads_in(&valid_end_sel));

        assert_ne!(
            key_start, resting_style,
            "{mode}: chosen start must stay visibly marked during keyboard preview"
        );
        assert_eq!(
            key_start, chosen_start_style,
            "{mode}: chosen start must keep its start paint during keyboard preview"
        );
        assert_ne!(
            key_mid, resting_style,
            "{mode}: keyboard preview interior must look distinct from resting"
        );
        assert_ne!(
            key_mid, chosen_interior_style,
            "{mode}: keyboard preview interior must paint apart from chosen interior"
        );
        assert_ne!(
            key_mid, chosen_start_style,
            "{mode}: keyboard preview interior must paint apart from chosen start"
        );
        assert_ne!(
            key_mid, chosen_end_style,
            "{mode}: keyboard preview interior must paint apart from chosen end"
        );
        assert_ne!(
            key_end, resting_style,
            "{mode}: keyboard preview end must look distinct from resting"
        );
        assert_ne!(
            key_end, chosen_end_focused,
            "{mode}: keyboard preview end must paint apart from focused chosen end"
        );
        assert_ne!(
            key_end, key_mid,
            "{mode}: keyboard preview end must paint apart from preview interior"
        );

        // 2. Hover preview toward a valid end (move focus back to start Feb 19, hover Feb 22).
        fixture.key("left"); // Feb 21
        fixture.key("left"); // Feb 20
        fixture.key("left"); // Feb 19
        fixture.hover_day(valid_end);

        let hover_mid = cell_style(&fixture.painted_quads_in(&valid_mid_sel));
        let hover_end = cell_style(&fixture.painted_quads_in(&valid_end_sel));

        assert_ne!(
            hover_mid, resting_style,
            "{mode}: hover preview interior must look distinct from resting"
        );
        assert_ne!(
            hover_mid, chosen_interior_style,
            "{mode}: hover preview interior must paint apart from chosen interior"
        );
        assert_ne!(
            hover_end, resting_style,
            "{mode}: hovered preview end must look distinct from resting"
        );
        assert_ne!(
            hover_end, chosen_end_hovered,
            "{mode}: hovered preview end must paint apart from hovered chosen end"
        );
        fixture.leave_hover();

        // 3. Keyboard preview across a blocked day (start = Feb 12, blackout = Feb 14, active = Feb 15).
        fixture.click_day(blocked_start);
        fixture.key("right"); // Feb 13
        fixture.key("right"); // Feb 14 (blackout)
        fixture.key("right"); // Feb 15
        assert!(active_day_matches(
            &fixture.drawn_a11y_tree(),
            "en",
            blocked_end
        ));

        let blocked_key_start = cell_style(&fixture.painted_quads_in(&blocked_start_sel));
        let blocked_key_mid = cell_style(&fixture.painted_quads_in(&blocked_mid_sel));
        let blocked_key_blackout = cell_style(&fixture.painted_quads_in(&blackout_sel));
        let blocked_key_end = cell_style(&fixture.painted_quads_in(&blocked_end_sel));

        assert_eq!(
            blocked_key_start, chosen_start_style,
            "{mode}: chosen start must stay marked during blocked keyboard preview"
        );
        assert_ne!(
            blocked_key_mid, resting_style,
            "{mode}: unblocked preview interior must look distinct from resting"
        );
        assert_ne!(
            blocked_key_mid, chosen_interior_style,
            "{mode}: unblocked preview interior must paint apart from chosen interior"
        );
        assert_ne!(
            blocked_key_blackout, chosen_interior_style,
            "{mode}: blocked day inside keyboard preview must never paint like chosen interior"
        );
        assert_eq!(
            blocked_key_blackout.fills, disabled_resting_style.fills,
            "{mode}: blocked day inside keyboard preview must retain disabled fill"
        );
        assert_ne!(
            blocked_key_end, chosen_end_focused,
            "{mode}: candidate end across blackout must paint apart from focused chosen end"
        );

        // 4. Hover preview across a blocked day (move focus back to Feb 12, hover Feb 15).
        fixture.key("left"); // Feb 14
        fixture.key("left"); // Feb 13
        fixture.key("left"); // Feb 12
        fixture.hover_day(blocked_end);

        let blocked_hover_mid = cell_style(&fixture.painted_quads_in(&blocked_mid_sel));
        let blocked_hover_blackout = cell_style(&fixture.painted_quads_in(&blackout_sel));
        let blocked_hover_end = cell_style(&fixture.painted_quads_in(&blocked_end_sel));

        assert_ne!(
            blocked_hover_mid, resting_style,
            "{mode}: hover preview interior across blackout must look distinct from resting"
        );
        assert_ne!(
            blocked_hover_mid, chosen_interior_style,
            "{mode}: hover preview interior across blackout must paint apart from chosen interior"
        );
        assert_ne!(
            blocked_hover_blackout, chosen_interior_style,
            "{mode}: blocked day inside hover preview must never paint like chosen interior"
        );
        assert_eq!(
            blocked_hover_blackout.fills, disabled_resting_style.fills,
            "{mode}: blocked day inside hover preview must retain disabled fill"
        );
        assert_ne!(
            blocked_hover_end, chosen_end_hovered,
            "{mode}: hovered candidate end across blackout must paint apart from hovered chosen end"
        );
        fixture.leave_hover();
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
            size(px(1000.), px(900.)),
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
                RangePickerConfig {
                    value: Some(range(ymd(2028, 2, 14), ymd(2028, 2, 16))),
                    ..RangePickerConfig::default()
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
            let tree = fixture.drawn_a11y_tree();
            let actual_a11y: Vec<_> = column_headers(&tree)
                .into_iter()
                .map(|(_, node)| node.label().unwrap_or_default().to_owned())
                .collect();
            assert_eq!(
                actual_a11y, expected_a11y,
                "{case}/{tag}: column header accessible names must stay full weekday names"
            );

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
