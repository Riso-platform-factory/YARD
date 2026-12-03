#![cfg(feature = "dev")]

#[path = "support/data_table.rs"]
mod support;
#[allow(dead_code)]
#[path = "support/text_area_text_system.rs"]
mod text_system;

use gpui::{
    Bounds, InputEvent, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, ScrollDelta, ScrollEvent, SharedString, Styled, TestAppContext,
    TouchPhase, VisualTestContext, div, point, px,
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Mutex},
};
use support::{Row, bounds, columns, create, drag, draw, open, reset, rows, status_column};
use yard_ui::{Column, Label, SelectionMode, Space};

#[gpui::test]
fn constructs_typed_columns_and_refuses_invalid_snapshots_atomically(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let original = rows(3);
        let table = create(
            "table",
            original.clone(),
            columns(),
            SelectionMode::Multiple,
            cx,
        );
        assert_eq!(table.read(cx).rows(), original.as_slice());
        assert_eq!(table.read(cx).selection_mode(), SelectionMode::Multiple);

        let replacement = [original[2].clone(), original[0].clone()];
        table
            .update(cx, |table, cx| table.set_rows(replacement.to_vec(), cx))
            .unwrap();
        assert_eq!(table.read(cx).rows(), &replacement);

        let mut duplicate_columns = columns();
        duplicate_columns.push(
            Column::new("name", "Other Name", |row: &Row| &row.name)
                .formatter(|value| value.clone().into())
                .erase(),
        );
        let invalid_width = vec![
            Column::new("name", "Name", |row: &Row| &row.name)
                .formatter(|value| value.clone().into())
                .width(Space::S48, 1., 2.)
                .erase(),
        ];

        for (new_rows, new_columns) in [
            (rows(1), vec![]),
            (vec![original[0].clone(), original[0].clone()], columns()),
            (rows(1), duplicate_columns),
            (rows(1), invalid_width),
        ] {
            assert!(
                table
                    .update(cx, |table, cx| table.set_snapshot(
                        new_rows,
                        new_columns,
                        cx
                    ))
                    .is_err()
            );
            assert_eq!(table.read(cx).rows(), &replacement);
            assert_eq!(
                table
                    .read(cx)
                    .column_ids()
                    .iter()
                    .map(|id| id.as_ref())
                    .collect::<Vec<&str>>(),
                ["name", "count", "status"]
            );
        }

        let single = create("single", rows(1), columns(), SelectionMode::Single, cx);
        assert_eq!(single.read(cx).selection_mode(), SelectionMode::Single);
    });
}

fn assert_x_aligned(header: Bounds<Pixels>, cell: Bounds<Pixels>) {
    assert_eq!(header.left(), cell.left(), "{header:?} vs {cell:?}");
    assert_eq!(header.size.width, cell.size.width, "{header:?} vs {cell:?}");
}

fn set_scale(cx: &mut VisualTestContext, density: &str, font: f32) {
    let path = std::env::temp_dir().join(format!(
        "yard-data-table-{}-{density}-{font}.json",
        std::process::id()
    ));
    let settings = serde_json::json!({
        "theme": { "ui_density": density, "ui_font_size": font, "mode": "dark" }
    });
    std::fs::write(&path, settings.to_string()).unwrap();
    cx.update(|window, cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, path.clone());
        yard_ui::apply_theme_setting(cx);
        assert_eq!(yard_ui::ui_font_size(cx), px(font));
        window.set_rem_size(px(font));
    });
    std::fs::remove_file(path).unwrap();
}

#[gpui::test]
fn scaled_layout_aligns_header_and_cells_and_ellipsizes_long_text(cx: &mut TestAppContext) {
    for width in [360., 1400.] {
        for density in ["compact", "default", "comfortable"] {
            for font in [16., 20.] {
                let shaped = Arc::new(Mutex::new(Vec::new()));
                let mut app = TestAppContext::build_with_text_system(
                    cx.dispatcher.clone(),
                    None,
                    Arc::new(text_system::TestTextSystem::RecordShaping(shaped.clone())),
                );
                let prefix = "Long ";
                let table = app.update(|cx| {
                    yard_ui::init(cx);
                    let mut data = rows(2);
                    data[0].name = format!("{prefix}{}", "abcdefgh ".repeat(40));
                    create("table", data, columns(), SelectionMode::Single, cx)
                });
                let mut visual = open(&mut app, width, 240., move |_, _| {
                    table.clone().into_any_element()
                });
                set_scale(&mut visual, density, font);
                draw(&mut visual);
                for (header, cell) in [
                    ("table/header/name", "table/cell/0/name"),
                    ("table/header/count", "table/cell/0/count"),
                    ("table/header/status", "table/cell/0/status"),
                ] {
                    assert_x_aligned(bounds(&mut visual, header), bounds(&mut visual, cell));
                }
                let header = bounds(&mut visual, "table/header");
                let first_cell = bounds(&mut visual, "table/cell/0/name");
                let first_row = bounds(&mut visual, "table/row/0");
                let second_row = bounds(&mut visual, "table/row/1");
                visual.update(|window, cx| {
                    let column_width = Space::S48.px(window, cx) * 4.;
                    assert_eq!(first_cell.size.width, column_width);
                    assert_eq!(first_row.size.height, Space::S24.px(window, cx));
                    assert_eq!(second_row.top(), first_row.bottom());
                    assert_eq!(second_row.size.height, first_row.size.height);

                    let divider =
                        gpui::Background::from(yard_ui::color("border_variant", cx).unwrap());
                    let scale = window.scale_factor();
                    let quads = window.painted_quads();
                    assert!(
                        quads.iter().any(|quad| {
                            let area = quad.bounds.map(|p| px(p.as_f32() / scale));
                            (quad.background == divider
                                || quad.border_color
                                    == yard_ui::color("border_variant", cx).unwrap())
                                && (area.bottom() - header.bottom()).as_f32().abs() <= 1.
                                && area.size.width >= first_cell.size.width
                        }),
                        "missing the quiet separator at the header's bottom"
                    );
                    assert!(
                        quads.iter().all(|quad| {
                            let area = quad.bounds.map(|p| px(p.as_f32() / scale));
                            let row_fill = area.top() >= first_row.top() - px(0.5)
                                && area.bottom() <= second_row.bottom() + px(0.5)
                                && area.size.height >= first_row.size.height - px(0.5)
                                && area.size.width >= first_cell.size.width / 2.;
                            !row_fill || quad.background.is_transparent()
                        }),
                        "resting rows painted a fill"
                    );
                });
                let shaped = shaped.lock().unwrap();
                assert!(
                    shaped
                        .iter()
                        .any(|line| line.starts_with(prefix) && line.ends_with('…')),
                    "long text never shaped as a single truncated line: {shaped:?}"
                );
            }
        }
    }
}

#[gpui::test]
fn builds_only_viewport_rows_after_far_jumps(cx: &mut TestAppContext) {
    for count in [0, 1, 100_000] {
        let mut app = cx.new_app();
        let built = Rc::new(RefCell::new(Vec::new()));
        let table = app.update(|cx| {
            yard_ui::init(cx);
            let recorded = built.clone();
            let number = Column::new("count", "Count", |row: &Row| &row.count)
                .formatter(|count| count.to_string().into())
                .renderer(move |count, _, _| {
                    recorded.borrow_mut().push(*count as usize);
                    Label::new(count.to_string()).into_any_element()
                })
                .erase();
            create(
                "table",
                rows(count),
                vec![number],
                SelectionMode::Single,
                cx,
            )
        });
        let rendered = table.clone();
        let mut visual = open(&mut app, 360., 240., move |_, _| {
            rendered.clone().into_any_element()
        });
        draw(&mut visual);
        let jumps = if count > 1 {
            vec![0, count / 2, count - 1]
        } else {
            vec![0]
        };
        for target in jumps {
            built.borrow_mut().clear();
            if target > 0 {
                visual
                    .update(|_, cx| table.update(cx, |table, cx| table.scroll_to_row(target, cx)));
            }
            draw(&mut visual);
            let built = built.borrow();
            if count == 0 {
                assert!(built.is_empty(), "{built:?}");
            } else {
                let viewport = bounds(&mut visual, "table/body");
                let row_height = visual.update(|window, cx| Space::S24.px(window, cx));
                let visible = (viewport.size.height.as_f32() / row_height.as_f32()).ceil() as usize;
                assert!(
                    built.contains(&target),
                    "row {target} was not built: {built:?}"
                );
                assert!(
                    built.len() <= 3 * visible + 1,
                    "too many rows built: {built:?}"
                );
                if count == 1 {
                    assert!(built.iter().all(|&index| index == 0));
                }
            }
        }
    }
}

fn scroll(visual: &mut VisualTestContext, x: f32, y: f32) {
    let viewport = bounds(visual, "table/body");
    visual.simulate_event(ScrollEvent {
        position: viewport.center(),
        delta: ScrollDelta::Pixels(point(px(x), px(y))),
        ..Default::default()
    });
    draw(visual);
}

#[gpui::test]
fn horizontal_scroll_reaches_last_column_and_vertical_scroll_keeps_header_sticky(
    cx: &mut TestAppContext,
) {
    let table = cx.update(|cx| {
        yard_ui::init(cx);
        create("table", rows(100), columns(), SelectionMode::Single, cx)
    });
    let mut visual = open(cx, 360., 240., move |_, _| table.clone().into_any_element());
    draw(&mut visual);
    let viewport = bounds(&mut visual, "table/body");
    let header_before = bounds(&mut visual, "table/header/status");
    let first_row = bounds(&mut visual, "table/row/0");
    assert!(header_before.right() > viewport.right());

    scroll(&mut visual, -2_000., 0.);
    let header_scrolled = bounds(&mut visual, "table/header/status");
    assert!(header_scrolled.left() < header_before.left());
    assert!(header_scrolled.right() <= viewport.right() + px(1.));
    assert!(header_scrolled.left() >= viewport.left());
    assert_x_aligned(header_scrolled, bounds(&mut visual, "table/cell/0/status"));
    assert_eq!(bounds(&mut visual, "table/row/0").top(), first_row.top());

    scroll(&mut visual, 0., -96.);
    assert_eq!(bounds(&mut visual, "table/header/status"), header_scrolled);
    let fifth_row = bounds(&mut visual, "table/cell/4/status");
    assert!(fifth_row.top() < first_row.top() + fifth_row.size.height * 4.);
    assert_x_aligned(header_scrolled, fifth_row);
}

#[gpui::test]
fn divider_clamps_resets_and_keeps_widths_local_to_each_table(cx: &mut TestAppContext) {
    let (table, other) = cx.update(|cx| {
        yard_ui::init(cx);
        (
            create("table", rows(10), columns(), SelectionMode::Single, cx),
            create("other", rows(10), columns(), SelectionMode::Single, cx),
        )
    });
    let mut visual = open(cx, 360., 480., move |_, _| {
        yard_ui::v_flex()
            .size_full()
            .child(div().h(px(240.)).child(table.clone()))
            .child(div().h(px(240.)).child(other.clone()))
            .into_any_element()
    });
    draw(&mut visual);
    let name = bounds(&mut visual, "table/header/name").size.width;
    let count = bounds(&mut visual, "table/header/count").size.width;
    let status = bounds(&mut visual, "table/header/status").size.width;
    let minimum = visual.update(|window, cx| Space::S48.px(window, cx) * 2.);
    assert!(visual.debug_bounds("table/divider/count").is_none());

    drag(&mut visual, "table/divider/name", -150.);
    assert_eq!(bounds(&mut visual, "table/header/name").size.width, minimum);
    assert_eq!(bounds(&mut visual, "table/header/count").size.width, count);
    assert_eq!(
        bounds(&mut visual, "table/header/status").size.width,
        status
    );
    assert_eq!(bounds(&mut visual, "other/header/name").size.width, name);
    reset(&mut visual, "table/divider/name");
    assert_eq!(bounds(&mut visual, "table/header/name").size.width, name);

    let viewport = bounds(&mut visual, "table/body");
    let divider = bounds(&mut visual, "table/divider/status");
    let shift = (divider.center().x - viewport.right()).as_f32() + 16.;
    assert!(shift > 0.);
    scroll(&mut visual, -shift, 0.);
    let visible_divider = bounds(&mut visual, "table/divider/status");
    assert!(visible_divider.center().x < viewport.right());
    assert!(visible_divider.center().x > viewport.left());
    let before = bounds(&mut visual, "table/header/status");
    drag(&mut visual, "table/divider/status", -150.);
    assert_eq!(
        bounds(&mut visual, "table/header/status").size.width,
        minimum
    );
    assert_eq!(bounds(&mut visual, "table/header/name").size.width, name);
    assert_eq!(bounds(&mut visual, "table/header/count").size.width, count);
    assert_eq!(
        bounds(&mut visual, "other/header/status").size.width,
        status
    );
    assert_ne!(before.size.width, minimum);
    reset(&mut visual, "table/divider/status");
    assert_eq!(
        bounds(&mut visual, "table/header/status").size.width,
        status
    );
}

fn open_wheel_table(cx: &mut TestAppContext) -> VisualTestContext {
    let table = cx.update(|cx| {
        yard_ui::init(cx);
        create("table", rows(100), columns(), SelectionMode::Single, cx)
    });
    let mut visual = open(cx, 360., 280., move |_, _| table.clone().into_any_element());
    draw(&mut visual);
    visual
}

fn assert_wheel_step(
    visual: &mut VisualTestContext,
    delta: ScrollDelta,
    touch_phase: TouchPhase,
    horizontal: bool,
) {
    let position = bounds(visual, "table/body").center();
    let header_before = bounds(visual, "table/header/count");
    let cell_before = bounds(visual, "table/cell/5/count");
    visual.simulate_event(ScrollEvent {
        position,
        delta,
        touch_phase,
        ..Default::default()
    });
    draw(visual);

    let header_after = bounds(visual, "table/header/count");
    let cell_after = bounds(visual, "table/cell/5/count");
    assert_x_aligned(header_after, cell_after);
    assert_eq!(header_after.top(), header_before.top());
    if horizontal {
        assert!(header_after.left() < header_before.left(), "{delta:?}");
        assert_eq!(cell_after.top(), cell_before.top(), "{delta:?}");
    } else {
        assert_eq!(header_after.left(), header_before.left(), "{delta:?}");
        assert!(cell_after.top() < cell_before.top(), "{delta:?}");
    }
}

#[gpui::test]
fn mixed_wheel_deltas_move_only_the_dominant_axis(cx: &mut TestAppContext) {
    let mut visual = open_wheel_table(cx);
    for (delta, horizontal) in [
        (ScrollDelta::Pixels(point(px(-48.), px(-16.))), true),
        (ScrollDelta::Pixels(point(px(-16.), px(-48.))), false),
        (ScrollDelta::Lines(point(-3., -1.)), true),
        (ScrollDelta::Lines(point(-1., -3.)), false),
    ] {
        assert_wheel_step(&mut visual, delta, TouchPhase::Moved, horizontal);
    }
}

#[gpui::test]
fn moved_only_events_follow_their_own_axis_after_a_missed_end(cx: &mut TestAppContext) {
    let mut visual = open_wheel_table(cx);
    let horizontal = ScrollDelta::Pixels(point(px(-32.), px(-8.)));
    let vertical = ScrollDelta::Pixels(point(px(-8.), px(-32.)));

    // A previous gesture began over the table, but its end was outside it.
    assert_wheel_step(&mut visual, horizontal, TouchPhase::Started, true);
    assert_wheel_step(&mut visual, horizontal, TouchPhase::Moved, true);
    assert_wheel_step(&mut visual, vertical, TouchPhase::Moved, false);
    assert_wheel_step(&mut visual, horizontal, TouchPhase::Moved, true);
}

#[gpui::test]
fn vertical_notch_scrolls_after_an_unfinished_horizontal_gesture(cx: &mut TestAppContext) {
    let mut visual = open_wheel_table(cx);
    assert_wheel_step(
        &mut visual,
        ScrollDelta::Pixels(point(px(-32.), px(0.))),
        TouchPhase::Started,
        true,
    );
    assert_wheel_step(
        &mut visual,
        ScrollDelta::Lines(point(0., -1.)),
        TouchPhase::Moved,
        false,
    );
}

#[gpui::test]
fn stale_divider_input_is_ignored_when_its_column_is_removed(cx: &mut TestAppContext) {
    assert_stale_divider_does_not_resize_another_column(cx, false);
}

#[gpui::test]
fn stale_divider_input_does_not_resize_the_old_index_after_reorder(cx: &mut TestAppContext) {
    assert_stale_divider_does_not_resize_another_column(cx, true);
}

fn assert_stale_divider_does_not_resize_another_column(cx: &mut TestAppContext, reorder: bool) {
    let mut app = cx.new_app();
    let table = app.update(|cx| {
        yard_ui::init(cx);
        create("table", rows(10), columns(), SelectionMode::Single, cx)
    });
    let rendered = table.clone();
    let mut visual = open(&mut app, 800., 240., move |_, _| {
        rendered.clone().into_any_element()
    });
    draw(&mut visual);
    let start = bounds(&mut visual, "table/divider/status").center();
    let end = start + point(px(-48.), px(0.));
    let name_width = bounds(&mut visual, "table/header/name").size.width;
    let status_width = bounds(&mut visual, "table/header/status").size.width;
    visual.simulate_mouse_move(start, None, Default::default());

    visual.update(|window, cx| {
        let mut replacement = columns();
        if reorder {
            replacement.swap(0, 2);
        } else {
            replacement.truncate(1);
        }
        table
            .update(cx, |table, cx| {
                table.set_snapshot(rows(10), replacement, cx)
            })
            .unwrap();

        // Dispatch against the painted header before the new schema gets a frame.
        window.dispatch_event(
            MouseDownEvent {
                position: start,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            MouseMoveEvent {
                position: end,
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            MouseUpEvent {
                position: end,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
    });
    draw(&mut visual);
    assert_eq!(
        bounds(&mut visual, "table/header/name").size.width,
        name_width
    );
    if reorder {
        let width = bounds(&mut visual, "table/header/status").size.width;
        assert!(width == status_width || width == status_width - px(48.));
    }
}

#[gpui::test]
fn column_width_reports_scale_units_and_preserves_overrides_by_id(cx: &mut TestAppContext) {
    let table = cx.update(|cx| {
        yard_ui::init(cx);
        create("table", rows(10), columns(), SelectionMode::Single, cx)
    });
    let rendered = table.clone();
    let mut visual = open(cx, 1000., 240., move |_, _| {
        rendered.clone().into_any_element()
    });
    set_scale(&mut visual, "comfortable", 20.);
    draw(&mut visual);
    let step = visual.update(|window, cx| Space::S48.px(window, cx));
    let name = SharedString::from("name");
    let count = SharedString::from("count");
    let status = SharedString::from("status");

    visual.update(|_, cx| {
        let table = table.read(cx);
        assert_eq!(table.column_width(&name), Some(4.));
        assert_eq!(table.column_width(&status), Some(4.));
        assert_eq!(table.column_width(&"unknown".into()), None);
    });

    drag(&mut visual, "table/divider/name", -4. * step.as_f32());
    drag(&mut visual, "table/divider/status", step.as_f32());
    visual.update(|_, cx| {
        assert_eq!(table.read(cx).column_width(&name), Some(2.));
        assert_eq!(table.read(cx).column_width(&status), Some(5.));
        table
            .update(cx, |table, cx| table.set_rows(rows(5), cx))
            .unwrap();
        assert_eq!(table.read(cx).column_width(&name), Some(2.));
        assert_eq!(table.read(cx).column_width(&status), Some(5.));
    });

    let replacement = vec![
        status_column().width(Space::S48, 3., 2.).erase(),
        columns().remove(0),
    ];
    visual.update(|_, cx| {
        table
            .update(cx, |table, cx| table.set_snapshot(rows(5), replacement, cx))
            .unwrap();
        assert_eq!(table.read(cx).column_width(&status), Some(5.));
        assert_eq!(table.read(cx).column_width(&name), Some(2.));
        assert_eq!(table.read(cx).column_width(&count), None);
    });
    draw(&mut visual);
    assert_eq!(
        bounds(&mut visual, "table/header/status").size.width,
        step * 5.
    );
    assert_eq!(
        bounds(&mut visual, "table/header/name").size.width,
        step * 2.
    );

    reset(&mut visual, "table/divider/status");
    visual.update(|_, cx| {
        assert_eq!(table.read(cx).column_width(&status), Some(3.));
        assert_eq!(table.read(cx).column_width(&name), Some(2.));
    });
}

#[gpui::test]
fn empty_snapshot_keeps_the_header_and_shapes_default_and_application_messages(
    cx: &mut TestAppContext,
) {
    let shaped = Arc::new(Mutex::new(Vec::new()));
    let mut app = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(text_system::TestTextSystem::RecordShaping(shaped.clone())),
    );
    let table = app.update(|cx| {
        yard_ui::init(cx);
        create(
            "table",
            vec![],
            vec![status_column().erase()],
            SelectionMode::Single,
            cx,
        )
    });
    let rendered = table.clone();
    let mut visual = open(&mut app, 360., 240., move |_, _| {
        rendered.clone().into_any_element()
    });
    draw(&mut visual);
    let header = bounds(&mut visual, "table/header/status");
    assert!(bounds(&mut visual, "table/empty").top() >= header.bottom());
    assert!(
        shaped
            .lock()
            .unwrap()
            .iter()
            .any(|line| line == "Nothing to show")
    );

    visual.update(|_, cx| {
        table.update(cx, |table, cx| {
            table.set_empty_text("No jobs scheduled", cx)
        });
    });
    draw(&mut visual);
    assert_eq!(bounds(&mut visual, "table/header/status"), header);
    assert!(
        shaped
            .lock()
            .unwrap()
            .iter()
            .any(|line| line == "No jobs scheduled")
    );
}
