//! Visual, theme, narrow-width, and large-UI-font layout tests for `TimePicker`
//! (`docs/src/development/date-pickers.md`, part B).

#[allow(dead_code)]
#[path = "support/time_picker.rs"]
mod support;

use gpui::{
    Bounds, Hsla, Pixels, Quad, TestAppContext,
    accesskit::{Orientation, Role},
    px, size,
};
use support::{Fixture, TimePickerConfig, hm, period_choices};
use yard_ui::TimeConstraints;

#[derive(Clone, Debug, PartialEq)]
struct PaintedStyle {
    fills: Vec<Hsla>,
    borders: Vec<(Hsla, u32)>,
}

fn painted_style(quads: &[Quad]) -> PaintedStyle {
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
    PaintedStyle { fills, borders }
}

fn rects_overlap(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    a.left() < b.right() && b.left() < a.right() && a.top() < b.bottom() && b.top() < a.bottom()
}

#[gpui::test]
fn states_are_visually_distinct_in_both_dark_and_light_themes(cx: &mut TestAppContext) {
    let mut theme_field_styles = Vec::new();

    for (mode, expected_theme) in [("dark", "One Dark"), ("light", "One Light")] {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open_themed(
            &mut app,
            size(px(800.), px(640.)),
            TimePickerConfig {
                value: Some(hm(13, 15)), // 1:15 PM (PM selected, AM unselected)
                ..TimePickerConfig::default()
            },
            Some((mode, 16.)),
        );
        fixture
            .visual
            .read(|cx| assert_eq!(yard_ui::active_theme(cx), expected_theme));

        let field_sel = fixture.selector("field");
        let hour_sel = fixture.selector("segment/hour");
        let minute_sel = fixture.selector("segment/minute");
        let am_sel = fixture.selector("segment/period/am");
        let pm_sel = fixture.selector("segment/period/pm");

        fixture.focus_before();
        fixture.leave_hover();
        theme_field_styles.push(painted_style(&fixture.painted_quads_in(&field_sel)));

        // Resting vs hover vs keyboard focus on numeric segments.
        let resting_hour = painted_style(&fixture.painted_quads_in(&hour_sel));
        fixture.hover(&hour_sel);
        let hovered_hour = painted_style(&fixture.painted_quads_in(&hour_sel));
        assert_ne!(
            hovered_hour, resting_hour,
            "{mode}: hovered segment must look distinct from resting segment"
        );
        assert!(
            !fixture.has_focus_ring_on(&hour_sel),
            "{mode}: pointer-hovered unfocused segment must not draw a keyboard focus ring"
        );

        // Move keyboard focus into the hour segment via Tab from `before`.
        fixture.leave_hover();
        fixture.focus_before();
        fixture.key("tab");
        assert!(
            fixture.has_focus_ring_on(&hour_sel),
            "{mode}: keyboard-focused hour segment must draw the keyboard focus ring"
        );
        assert!(
            !fixture.has_focus_ring_on(&minute_sel),
            "{mode}: unfocused minute segment must not draw the keyboard focus ring"
        );
        let focused_hour = painted_style(&fixture.painted_quads_in(&hour_sel));
        assert_ne!(
            focused_hour, resting_hour,
            "{mode}: keyboard-focused segment must look distinct from resting"
        );
        assert_ne!(
            focused_hour, hovered_hour,
            "{mode}: keyboard-focused segment must look distinct from hovered"
        );

        // Selected AM/PM choice (PM) looks distinct from unselected choice (AM) even when unfocused,
        // and keeps a visible selected mark under hover and disabled.
        fixture.focus_before();
        fixture.leave_hover();
        let am_resting = painted_style(&fixture.painted_quads_in(&am_sel));
        let pm_resting = painted_style(&fixture.painted_quads_in(&pm_sel));
        assert_ne!(
            pm_resting, am_resting,
            "{mode}: selected PM choice must look distinct from unselected AM choice without focus"
        );

        fixture.hover(&am_sel);
        let am_hover = painted_style(&fixture.painted_quads_in(&am_sel));
        fixture.hover(&pm_sel);
        let pm_hover = painted_style(&fixture.painted_quads_in(&pm_sel));
        assert_ne!(
            pm_hover, am_hover,
            "{mode}: hovering PM must keep its selected mark distinct from hovered AM"
        );

        // Disabled picker refuses hover highlight on segments and keeps PM distinct from AM.
        fixture.set_disabled(true);
        fixture.leave_hover();
        let am_disabled = painted_style(&fixture.painted_quads_in(&am_sel));
        let pm_disabled = painted_style(&fixture.painted_quads_in(&pm_sel));
        assert_ne!(
            pm_disabled, am_disabled,
            "{mode}: disabled selected PM must stay visually distinct from disabled unselected AM"
        );
        fixture.hover(&hour_sel);
        let disabled_hovered_hour = painted_style(&fixture.painted_quads_in(&hour_sel));
        assert_ne!(
            disabled_hovered_hour, hovered_hour,
            "{mode}: hovering a disabled segment must not render the enabled hover style"
        );
    }

    assert_ne!(
        theme_field_styles[0], theme_field_styles[1],
        "One Dark and One Light must paint distinct theme-token colors"
    );
}

/// YARD#165 item 6a: the AM/PM choice is a `ToggleButtonGroup` with `arrows(false)`
/// (`date-pickers.md`, time). Checked from outside: it keeps the `RadioGroup` tree, and
/// it has the group's look (`form-controls.md`, `ToggleButtonGroup`): AM and PM are
/// buttons of one size, joined with no gap, and a 1 px `border_variant` line between them.
#[gpui::test]
fn the_period_is_drawn_as_a_toggle_button_group(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(
        cx,
        TimePickerConfig {
            value: Some(hm(13, 15)),
            ..TimePickerConfig::default()
        },
    );

    let tree = fixture.drawn_a11y_tree();
    let ((_, group), options) = period_choices(&tree).expect("en exposes the AM/PM group");
    assert_eq!(group.role(), Role::RadioGroup);
    assert_eq!(group.orientation(), Some(Orientation::Horizontal));
    assert_eq!(group.size_of_set(), Some(2));
    assert_eq!(options.len(), 2);
    for (index, (_, option)) in options.iter().enumerate() {
        assert_eq!(option.role(), Role::RadioButton);
        assert_eq!(option.position_in_set(), Some(index));
        assert_eq!(option.size_of_set(), Some(2));
        assert_eq!(option.is_selected(), Some(index == 1));
    }

    let period_sel = fixture.selector("segment/period");
    let period = fixture.bounds(&period_sel);
    let am = fixture.bounds(&fixture.selector("segment/period/am"));
    let pm = fixture.bounds(&fixture.selector("segment/period/pm"));
    let gap = (pm.left() - am.right()).as_f32();
    assert!(
        gap.abs() <= 1.,
        "AM ({am:?}) and PM ({pm:?}) are joined, with no gap between them: {gap} px"
    );
    assert_eq!(am.top(), pm.top(), "AM and PM sit in one row");
    assert_eq!(
        am.size.height, pm.size.height,
        "AM and PM are buttons of one size"
    );
    for (name, choice) in [("AM", am), ("PM", pm)] {
        assert!(
            period.left() <= choice.left() + px(0.5)
                && choice.right() <= period.right() + px(0.5)
                && period.top() <= choice.top() + px(0.5)
                && choice.bottom() <= period.bottom() + px(0.5),
            "{name} ({choice:?}) is inside the period ({period:?})"
        );
    }

    let joint = (am.right() + pm.left()).as_f32() / 2.;
    let (line, scale) = fixture.visual.update(|window, cx| {
        (
            yard_ui::color("border_variant", cx).expect("border_variant"),
            window.scale_factor(),
        )
    });
    let quads = fixture.painted_quads_in(&period_sel);
    let divided = quads.iter().any(|quad| {
        let area = quad.bounds.map(|value| px(value.as_f32() / scale));
        let (left, right) = (area.left().as_f32(), area.right().as_f32());
        let spans_both = left <= am.left().as_f32() + 1. && right >= pm.right().as_f32() - 1.;
        let filled = quad.background.as_solid() == Some(line)
            && area.size.width <= px(2.)
            && left <= joint + 1.
            && right >= joint - 1.;
        let bordered = quad.border_color == line
            && !spans_both
            && ((quad.border_widths.left.as_f32() > 0. && (left - joint).abs() <= 1.5)
                || (quad.border_widths.right.as_f32() > 0. && (right - joint).abs() <= 1.5));
        filled || bordered
    });
    assert!(
        divided,
        "a 1 px border_variant line is drawn between AM and PM at x={joint}: {quads:#?}"
    );
}

#[gpui::test]
fn narrow_width_keeps_field_and_segments_inside_viewport_without_overlap(cx: &mut TestAppContext) {
    let viewport = size(px(280.), px(480.));

    for (tag, has_period) in [("en", true), ("vi", false), ("fa-IR", false)] {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open_sized(
            &mut app,
            viewport,
            TimePickerConfig {
                value: Some(hm(13, 15)),
                help: Some("Select a civil time within working hours".into()),
                constraints: TimeConstraints::new().min(hm(9, 0)).max(hm(17, 30)),
                ..TimePickerConfig::default()
            },
        );
        fixture.set_locale(tag);

        let field = fixture.bounds(&fixture.selector("field"));
        assert!(
            field.left() >= px(0.) && field.right() <= viewport.width + px(0.5),
            "{tag}: field must fit inside narrow 280px viewport, got {field:?}"
        );

        let hour = fixture.bounds(&fixture.selector("segment/hour"));
        let minute = fixture.bounds(&fixture.selector("segment/minute"));
        let clear = fixture.bounds(&fixture.selector("clear"));
        assert!(
            !rects_overlap(hour, minute),
            "{tag}: hour ({hour:?}) and minute ({minute:?}) must not overlap at narrow width"
        );
        assert!(
            !rects_overlap(minute, clear),
            "{tag}: minute ({minute:?}) and clear ({clear:?}) must not overlap at narrow width"
        );
        for (name, rect) in [("hour", hour), ("minute", minute), ("clear", clear)] {
            assert!(
                rect.left() >= px(0.) && rect.right() <= viewport.width + px(0.5),
                "{tag}: {name} ({rect:?}) must fit inside 280px viewport"
            );
        }

        if has_period {
            let period = fixture.bounds(&fixture.selector("segment/period"));
            let am = fixture.bounds(&fixture.selector("segment/period/am"));
            let pm = fixture.bounds(&fixture.selector("segment/period/pm"));
            assert!(
                !rects_overlap(minute, period),
                "{tag}: minute ({minute:?}) and period ({period:?}) must not overlap"
            );
            assert!(
                !rects_overlap(am, pm),
                "{tag}: AM ({am:?}) and PM ({pm:?}) choices must not overlap"
            );
            assert!(
                !rects_overlap(period, clear),
                "{tag}: period ({period:?}) and clear ({clear:?}) must not overlap"
            );
            assert!(
                period.right() <= viewport.width + px(0.5),
                "{tag}: period ({period:?}) must fit inside 280px viewport"
            );
        }

        // Editing and committing still works at narrow width.
        fixture.click("segment/minute");
        fixture.key("up");
        fixture.key("enter");
        assert_eq!(
            fixture.changes(),
            vec![Some(hm(13, 16))],
            "{tag}: narrow-width time picker must remain editable"
        );
    }
}

#[gpui::test]
fn large_ui_font_scales_field_and_segments_without_overlap(cx: &mut TestAppContext) {
    for (tag, has_period) in [("en", true), ("vi", false)] {
        let measure = |font_size: f32| {
            let mut app = cx.new_app();
            let mut fixture = Fixture::open_themed(
                &mut app,
                size(px(1000.), px(640.)),
                TimePickerConfig {
                    value: Some(hm(13, 15)),
                    ..TimePickerConfig::default()
                },
                Some(("dark", font_size)),
            );
            fixture.set_locale(tag);

            let field = fixture.bounds(&fixture.selector("field"));
            let hour = fixture.bounds(&fixture.selector("segment/hour"));
            let minute = fixture.bounds(&fixture.selector("segment/minute"));
            assert!(
                !rects_overlap(hour, minute),
                "{tag}/{font_size}px: hour and minute must not overlap"
            );
            let period_size = if has_period {
                let period = fixture.bounds(&fixture.selector("segment/period"));
                let am = fixture.bounds(&fixture.selector("segment/period/am"));
                let pm = fixture.bounds(&fixture.selector("segment/period/pm"));
                assert!(
                    !rects_overlap(minute, period),
                    "{tag}/{font_size}px: minute and period must not overlap"
                );
                assert!(
                    !rects_overlap(am, pm),
                    "{tag}/{font_size}px: AM and PM must not overlap"
                );
                Some(period.size)
            } else {
                None
            };
            (field.size, hour.size, minute.size, period_size)
        };

        let (field_16, hour_16, min_16, period_16) = measure(16.);
        let (field_28, hour_28, min_28, period_28) = measure(28.);
        assert!(
            field_28.height > field_16.height,
            "{tag}: field height must grow with UI font: 16px={field_16:?}, 28px={field_28:?}"
        );
        assert!(
            hour_28.width > hour_16.width && hour_28.height > hour_16.height,
            "{tag}: hour segment must grow with UI font: 16px={hour_16:?}, 28px={hour_28:?}"
        );
        assert!(
            min_28.width > min_16.width && min_28.height > min_16.height,
            "{tag}: minute segment must grow with UI font: 16px={min_16:?}, 28px={min_28:?}"
        );
        if let (Some(p16), Some(p28)) = (period_16, period_28) {
            assert!(
                p28.width > p16.width && p28.height > p16.height,
                "{tag}: AM/PM control must grow with UI font: 16px={p16:?}, 28px={p28:?}"
            );
        }
    }
}

#[gpui::test]
fn hour_segment_colors_differ_between_rest_hover_and_pressed_in_dark_and_light(
    cx: &mut TestAppContext,
) {
    for (mode, expected_theme) in [("dark", "One Dark"), ("light", "One Light")] {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open_themed(
            &mut app,
            size(px(800.), px(640.)),
            TimePickerConfig {
                value: Some(hm(13, 15)),
                ..TimePickerConfig::default()
            },
            Some((mode, 16.)),
        );
        fixture
            .visual
            .read(|cx| assert_eq!(yard_ui::active_theme(cx), expected_theme));

        let hour_sel = fixture.selector("segment/hour");
        let outside_center = fixture.bounds("outside").center();

        fixture.focus_before();
        fixture.leave_hover();
        let rest = painted_style(&fixture.painted_quads_in(&hour_sel));

        fixture.hover(&hour_sel);
        let hover = painted_style(&fixture.painted_quads_in(&hour_sel));
        assert!(
            !fixture.has_focus_ring_on(&hour_sel),
            "{mode}: pointer-hovered hour segment must not draw a keyboard focus ring"
        );

        fixture.mouse_down(&hour_sel);
        let pressed = painted_style(&fixture.painted_quads_in(&hour_sel));
        assert!(
            !fixture.has_focus_ring_on(&hour_sel),
            "{mode}: pointer-pressed hour segment must not draw a keyboard focus ring"
        );
        fixture.mouse_up_at(outside_center);

        assert_ne!(
            hover, rest,
            "{mode}: hour segment hover colours must differ from rest (rest={rest:?}, hover={hover:?})"
        );
        assert_ne!(
            pressed, rest,
            "{mode}: hour segment pressed colours must differ from rest (rest={rest:?}, pressed={pressed:?})"
        );
        assert_ne!(
            pressed, hover,
            "{mode}: hour segment pressed colours must differ from hover (hover={hover:?}, pressed={pressed:?})"
        );
        assert_ne!(
            pressed.fills, hover.fills,
            "{mode}: hour segment pressed fill colour must differ from hover fill colour"
        );
    }
}
