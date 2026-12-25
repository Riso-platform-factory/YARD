mod window_bars_support;

use gpui::{TestAppContext, px};
use window_bars_support::*;
use yard_app::{Bars, Meet};
use yard_shell::Extension;

#[path = "window_bars_support/clipping.rs"]
mod clipping;

#[path = "window_bars_support/menu_bar.rs"]
mod menu_bar;

yard_test::install_before_main!();

#[gpui::test]
fn joined_left_group_with_application_menus_keeps_the_side_bar_cut(cx: &mut TestAppContext) {
    let app = menu_bar::app(
        cx,
        Bars::default()
            .title_bar(Meet::Joined)
            .open_at_first(yard_app::SideBar::Left),
    );
    let mut visual = app.visual(cx);
    let side = bounds(&mut visual, LEFT);
    let group = bounds(&mut visual, "yard-title-left");
    let title = bounds(&mut visual, TITLE);
    assert_eq!(group.left(), title.left());
    assert_eq!(
        group.right(),
        side.right(),
        "joined title segment must end at the side bar edge"
    );
    assert_eq!(
        group.size.width,
        side.right() - title.left(),
        "the segment includes the activity bar"
    );
}

#[gpui::test]
fn joined_left_menus_collapse_without_spilling_and_expand_after_closing_side_bar(
    cx: &mut TestAppContext,
) {
    let app = menu_bar::app(
        cx,
        Bars::default()
            .title_bar(Meet::Joined)
            .open_at_first(yard_app::SideBar::Left),
    );
    let mut visual = app.visual(cx);
    let side = bounds(&mut visual, LEFT);
    bounds(&mut visual, "yard-menu-bar-overflow");
    absent(&mut visual, &["app-menu-0"]);
    for selector in [
        "yard-menu-bar",
        "yard-menu-bar-overflow",
        "yard-item-menu-title-left",
        TOGGLE_LEFT,
    ] {
        let element = bounds(&mut visual, selector);
        assert!(
            element.right() <= side.right(),
            "{selector} spills past the side bar: {element:?} vs {side:?}"
        );
    }
    // The center contribution belongs after the fixed joined segment.
    assert!(bounds(&mut visual, "yard-item-menu-title-center").left() >= side.right());
    click(&mut visual, TOGGLE_LEFT);
    app.draw(cx);
    assert!(!state(&mut visual, yard_app::SideBar::Left).open);
    absent(&mut visual, &[LEFT, "yard-menu-bar-overflow"]);
    bounds(&mut visual, "app-menu-0");
    bounds(&mut visual, "app-menu-3");
}

#[cfg(target_os = "linux")]
#[path = "window_bars_support/linux_controls.rs"]
mod linux_controls;

#[cfg(target_os = "windows")]
#[path = "window_bars_support/windows_controls.rs"]
mod windows_controls;

#[gpui::test]
fn title_and_status_groups_keep_slot_order_and_caption_clearance(cx: &mut TestAppContext) {
    for meet in [Meet::Plain, Meet::Joined] {
        let mut cx = cx.new_app();
        let app = large_app(
            &mut cx,
            both_open().title_bar(meet).status_bar(meet),
            with_bars,
        );
        let mut visual = app.visual(&cx);
        for right_open in [true, false] {
            let [left_caption, right_caption] =
                visual.update(|window, cx| yard_ui::caption_footprint(window, cx));
            let title = bounds(&mut visual, TITLE);
            let left = bounds(&mut visual, "yard-item-probe-title-left");
            let left_toggle = bounds(&mut visual, TOGGLE_LEFT);
            let right = bounds(&mut visual, "yard-item-probe-title-right");
            let right_toggle = bounds(&mut visual, TOGGLE_RIGHT);
            assert!(title.left() + left_caption <= left.left());
            assert!(left.right() <= left_toggle.left());
            assert!(right.right() <= right_toggle.left());
            assert!(right_toggle.right() <= title.right() - right_caption);
            if cfg!(target_os = "macos") {
                assert!([px(71.), px(78.)].contains(&left_caption));
                assert_eq!(right_caption, px(0.));
            }
            if cfg!(target_os = "windows") {
                assert_eq!(left_caption, px(0.));
                assert_eq!(right_caption, px(108.));
            }
            if right_open {
                let outline = bounds(&mut visual, "yard-view-icon-outline");
                let history = bounds(&mut visual, "yard-view-icon-history");
                assert!(outline.right() <= history.left() && history.right() <= right.left());
            }
            for (group, members) in [
                (
                    "yard-title-left",
                    &["yard-item-probe-title-left", TOGGLE_LEFT][..],
                ),
                (
                    "yard-title-right",
                    &["yard-item-probe-title-right", TOGGLE_RIGHT][..],
                ),
                ("yard-status-left", &["yard-item-probe-status-left"][..]),
                ("yard-status-middle", &["yard-item-probe-status-center"][..]),
                ("yard-status-right", &["yard-item-probe-status-right"][..]),
            ] {
                let area = bounds(&mut visual, group);
                for &member in members {
                    let child = bounds(&mut visual, member);
                    assert_eq!(child.intersect(&area), child, "{member} belongs to {group}");
                }
            }
            absent(&mut visual, &["page-tabs"]);
            let window_title = bounds(&mut visual, "window-title");
            let center = bounds(&mut visual, "yard-item-probe-title-center");
            let middle = bounds(&mut visual, "yard-title-middle");
            assert_eq!(
                title.intersect(&center),
                center,
                "the center item is fully visible"
            );
            assert_eq!(
                middle.intersect(&window_title),
                window_title,
                "the window title sits in the middle with no page open"
            );
            assert_eq!(
                middle.intersect(&center),
                center,
                "the center item sits in the middle with no page open"
            );
            assert!(
                window_title.right() <= center.left(),
                "the center item follows the window title in the middle"
            );
            let status_middle_group = bounds(&mut visual, "yard-status-middle");
            assert!(
                (bounds(&mut visual, "yard-item-probe-status-center")
                    .center()
                    .x
                    - status_middle_group.center().x)
                    .abs()
                    <= px(1.)
            );
            let status_left = bounds(&mut visual, "yard-item-probe-status-left");
            let status_middle = bounds(&mut visual, "yard-item-probe-status-center");
            let status_right = bounds(&mut visual, "yard-item-probe-status-right");
            assert!(
                status_left.right() <= status_middle.left()
                    && status_middle.right() <= status_right.left()
            );
            if right_open {
                click(&mut visual, TOGGLE_RIGHT);
                app.draw(&mut cx);
            }
        }
    }
}

#[gpui::test]
fn window_title_stays_in_middle_with_center_items_following_it(cx: &mut TestAppContext) {
    fn title_center(cx: &mut gpui::App, ext: &Extension) {
        root(cx, ext);
        text_item(
            cx,
            ext,
            "probe-title-left",
            yard_app::Bar::Title(yard_app::Side::Left),
            "Left",
        );
        text_item(
            cx,
            ext,
            "probe-title-center",
            yard_app::Bar::Title(yard_app::Side::Center),
            "Center",
        );
    }

    let app = large_app(cx, Bars::default(), title_center);
    let mut visual = app.visual(cx);
    cx.update(|cx| yard_shell::set_window_title(cx, "Window bars probe"));
    app.draw(cx);
    absent(&mut visual, &["page-tabs", "page-tab:document"]);
    let title = bounds(&mut visual, "window-title");
    let center = bounds(&mut visual, "yard-item-probe-title-center");
    let middle = bounds(&mut visual, "yard-title-middle");
    assert_eq!(title.intersect(&middle), title);
    assert_eq!(center.intersect(&middle), center);
    assert!(title.right() <= center.left());
    visual.update(|_, cx| {
        let ext = cx.global::<Probe>().0.clone();
        ext.set_item_hidden(cx, "probe-title-center", true);
    });
    app.draw(cx);
    let title = bounds(&mut visual, "window-title");
    let middle = bounds(&mut visual, "yard-title-middle");
    assert_eq!(title.intersect(&middle), title);
    bounds(&mut visual, "yard-item-probe-title-left");
}

#[gpui::test]
fn joined_groups_clip_oversized_slot_content_at_their_column_edges(cx: &mut TestAppContext) {
    let app = large_app(
        cx,
        both_open().title_bar(Meet::Joined).status_bar(Meet::Joined),
        clipping::wide_items,
    );
    let mut visual = app.visual(cx);
    let title = bounds(&mut visual, TITLE);
    let [left_caption, right_caption] =
        visual.update(|window, cx| yard_ui::caption_footprint(window, cx));
    for (item, group) in [
        ("yard-item-wide-title-left", "yard-title-left"),
        ("yard-item-wide-title-right", "yard-title-right"),
        ("yard-item-wide-status-left", "yard-status-left"),
        ("yard-item-wide-status-right", "yard-status-right"),
    ] {
        let group = bounds(&mut visual, group);
        let (unclipped, painted) = clipping::paint(&mut visual, item, group);
        assert!(unclipped.size.width > group.size.width, "{item}");
        assert!(
            painted.size.width > px(0.) && painted.size.width < unclipped.size.width,
            "{item}"
        );
        assert_eq!(painted.intersect(&group), painted, "{item}");
        if item == "yard-item-wide-title-left" {
            assert!(painted.left() >= title.left() + left_caption);
        }
        if item == "yard-item-wide-title-right" {
            assert!(painted.right() <= title.right() - right_caption);
        }
    }
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn the_window_owns_its_title_bar_drag_for_plain_and_joined(cx: &mut TestAppContext) {
    let _app = large_app(cx, Bars::default(), with_bars);
    for (label, bars) in [
        ("plain", Bars::default()),
        ("joined", Bars::default().title_bar(Meet::Joined)),
    ] {
        let options =
            cx.read(|cx| yard_app::window_options(yard::startup::application().bars(bars), cx));
        assert!(
            options.app_owns_titlebar_drag,
            "app_owns_titlebar_drag must be true for a {label} title bar"
        );
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[gpui::test]
fn dragging_blank_plain_title_space_moves_the_window(cx: &mut TestAppContext) {
    use gpui::{MouseButton, point};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = large_app(cx, both_open(), with_bars);
        let mut visual = app.visual(cx);
        let from = blank_left_title(&mut visual);
        let to = point(from.x + px(8.), from.y);
        assert!(bounds(&mut visual, TITLE).contains(&to));
        visual.simulate_mouse_move(from, None, Default::default());
        visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
        app.draw(cx);
        let result = catch_unwind(AssertUnwindSafe(|| {
            visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
        }));
        assert!(
            trace
                .groups()
                .iter()
                .any(|group| group.name == "window-control"
                    && group.fields.get("action").map(String::as_str) == Some("move")),
            "blank space in a plain title bar should start a window move"
        );
        assert!(result.is_err(), "the move reached GPUI's native boundary");
    });
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[gpui::test]
fn dragging_an_item_or_a_toggle_in_a_plain_title_does_not_move_the_window(cx: &mut TestAppContext) {
    use gpui::{MouseButton, point};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = large_app(cx, both_open(), with_bars);
        let mut visual = app.visual(cx);
        for selector in ["yard-item-probe-title-left", TOGGLE_LEFT] {
            let from = bounds(&mut visual, selector).center();
            let to = point(from.x + px(8.), from.y);
            let mark = trace.groups().len();
            visual.simulate_mouse_move(from, None, Default::default());
            visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
            app.draw(cx);
            let result = catch_unwind(AssertUnwindSafe(|| {
                visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
            }));
            assert!(
                trace.groups()[mark..]
                    .iter()
                    .all(|group| group.name != "window-control"
                        || group.fields.get("action").map(String::as_str) != Some("move"))
                    && result.is_ok(),
                "dragging {selector} in a plain title bar must not move the window"
            );
            visual.simulate_mouse_up(to, MouseButton::Left, Default::default());
            app.draw(cx);
        }
    });
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn dragging_blank_plain_title_space_in_fullscreen_does_not_move_the_window(
    cx: &mut TestAppContext,
) {
    use gpui::{MouseButton, point};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = large_app(cx, both_open(), with_bars);
        let mut visual = app.visual(cx);
        dispatch(&mut visual, "yard::ToggleFullScreen");
        visual.run_until_parked();
        app.draw(cx);
        assert!(visual.update(|window, _| window.is_fullscreen()));
        let from = blank_left_title(&mut visual);
        let to = point(from.x + px(8.), from.y);
        let mark = trace.groups().len();
        visual.simulate_mouse_move(from, None, Default::default());
        visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
        app.draw(cx);
        let result = catch_unwind(AssertUnwindSafe(|| {
            visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
        }));
        assert!(
            trace.groups()[mark..]
                .iter()
                .all(|group| group.name != "window-control"
                    || group.fields.get("action").map(String::as_str) != Some("move"))
                && result.is_ok(),
            "dragging a plain title bar in fullscreen must not move the window"
        );
    });
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn blank_left_title(visual: &mut gpui::VisualTestContext) -> gpui::Point<gpui::Pixels> {
    blank_bar_space(visual, TITLE)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[gpui::test]
fn pressing_blank_joined_title_space_and_moving_reaches_the_window_move_handler(
    cx: &mut TestAppContext,
) {
    use gpui::{MouseButton, point};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_test::capture_trace;

    for exclude_required_regions in [false, true] {
        let mut cx = cx.new_app();
        capture_trace(|trace| {
            let mut bars = both_open().title_bar(Meet::Joined);
            if exclude_required_regions {
                bars = bars
                    .without(yard_app::Region::TitleBar)
                    .without(yard_app::Region::Body);
            }
            let app = large_app(&mut cx, bars, with_bars);
            let mut visual = app.visual(&cx);
            let toggle = bounds(&mut visual, TOGGLE_LEFT);
            let from = blank_left_title(&mut visual);
            let to = point(toggle.center().x, from.y);
            assert!(toggle.contains(&to));
            visual.simulate_mouse_move(from, None, Default::default());
            visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
            app.draw(&mut cx);
            let result = catch_unwind(AssertUnwindSafe(|| {
                visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
            }));
            assert!(
                trace
                    .groups()
                    .iter()
                    .any(|group| group.name == "window-control"
                        && group.fields.get("action").map(String::as_str) == Some("move"))
            );
            assert!(result.is_err(), "the move reached GPUI's native boundary");
        });
    }
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn double_clicking_blank_joined_title_space_maximizes(cx: &mut TestAppContext) {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = large_app(cx, both_open().title_bar(Meet::Joined), with_bars);
        let mut visual = app.visual(cx);
        let from = blank_left_title(&mut visual);
        visual.simulate_mouse_move(from, None, Default::default());
        let result = catch_unwind(AssertUnwindSafe(|| double_click(&mut visual, from)));
        assert!(
            trace
                .groups()
                .iter()
                .any(|group| group.name == "window-control"
                    && group.fields.get("action").map(String::as_str) == Some("maximize"))
        );
        assert!(result.is_err(), "maximize reached GPUI's native boundary");
    });
}

#[cfg(target_os = "windows")]
#[gpui::test]
fn windows_caption_buttons_keep_their_hit_areas_with_open_closed_and_narrow_side_bars(
    cx: &mut TestAppContext,
) {
    use gpui::point;
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = large_app(cx, both_open().title_bar(Meet::Joined), with_bars);
        let mut visual = app.visual(cx);
        for (width, open) in [(1200., true), (1200., false), (500., true)] {
            if state(&mut visual, yard_app::SideBar::Right).open != open {
                click(&mut visual, TOGGLE_RIGHT);
                app.draw(cx);
            }
            resize(app.window().into(), cx, width, 900.);
            let title = bounds(&mut visual, TITLE);
            assert_eq!((title.left(), title.right()), (px(0.), px(width)));
            for (right, action) in [(108., "minimize"), (72., "maximize"), (36., "close")] {
                for (dx, dy) in [(1., -15.), (35., -15.), (1., 15.), (35., 15.)] {
                    let cursor = point(
                        title.right() - px(right) + px(dx),
                        title.center().y + px(dy),
                    );
                    let mark = trace.groups().len();
                    visual.simulate_click(cursor, Default::default());
                    assert!(
                        trace.groups()[mark..]
                            .iter()
                            .any(|group| group.name == "window-control"
                                && group.fields.get("action").map(String::as_str) == Some(action)
                                && trace
                                    .lines_in(group)
                                    .iter()
                                    .any(|line| line.message == "left to the system")),
                        "{action} at {cursor:?}"
                    );
                }
            }
        }
    });
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn left_title_control_gap(visual: &mut gpui::VisualTestContext) -> gpui::Point<gpui::Pixels> {
    let first = bounds(visual, "yard-item-probe-title-left");
    let second = bounds(visual, "yard-item-second-title-control");
    let y = first.center().y;
    let at = gpui::point((first.right() + second.left()) / 2., y);
    assert!(
        first.right() < at.x && at.x < second.left(),
        "controls must leave a gap"
    );
    assert!(bounds(visual, "yard-title-left").contains(&at));
    at
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn with_two_left_controls(cx: &mut gpui::App, ext: &Extension) {
    with_bars(cx, ext);
    text_item(
        cx,
        ext,
        "second-title-control",
        yard_app::Bar::Title(yard_app::Side::Left),
        "Second",
    );
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[gpui::test]
fn a_press_between_joined_title_controls_starts_the_window_drag(cx: &mut TestAppContext) {
    use gpui::{MouseButton, point};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = large_app(
            cx,
            both_open().title_bar(Meet::Joined),
            with_two_left_controls,
        );
        let mut visual = app.visual(cx);
        let from = left_title_control_gap(&mut visual);
        let to = point(
            bounds(&mut visual, "yard-item-second-title-control")
                .center()
                .x,
            from.y,
        );
        visual.simulate_mouse_move(from, None, Default::default());
        visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
        app.draw(cx);
        let result = catch_unwind(AssertUnwindSafe(|| {
            visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
        }));
        assert!(
            trace
                .groups()
                .iter()
                .any(|group| group.name == "window-control"
                    && group.fields.get("action").map(String::as_str) == Some("move"))
        );
        assert!(result.is_err(), "the drag reaches GPUI's native boundary");
    });
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn double_clicking_between_joined_title_controls_maximizes(cx: &mut TestAppContext) {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = large_app(
            cx,
            both_open().title_bar(Meet::Joined),
            with_two_left_controls,
        );
        let mut visual = app.visual(cx);
        let from = left_title_control_gap(&mut visual);
        visual.simulate_mouse_move(from, None, Default::default());
        let result = catch_unwind(AssertUnwindSafe(|| double_click(&mut visual, from)));
        assert!(
            trace
                .groups()
                .iter()
                .any(|group| group.name == "window-control"
                    && group.fields.get("action").map(String::as_str) == Some("maximize"))
        );
        assert!(result.is_err(), "maximize reaches GPUI's native boundary");
    });
}
