mod window_bars_support;

use gpui::{TestAppContext, VisualTestContext, px};
use window_bars_support::*;
use yard_app::{Bars, Meet, Region, SideBar, ViewIcons};
use yard_shell::side_bar_state;
use yard_test::capture_trace;

yard_test::install_before_main!();

#[gpui::test]
fn plain_and_joined_bars_have_exact_cuts_in_every_open_state(cx: &mut TestAppContext) {
    for (title_meet, status_meet) in [
        (Meet::Plain, Meet::Plain),
        (Meet::Joined, Meet::Plain),
        (Meet::Plain, Meet::Joined),
        (Meet::Joined, Meet::Joined),
    ] {
        let mut cx = cx.new_app();
        let app = large_app(
            &mut cx,
            Bars::default()
                .title_bar(title_meet)
                .status_bar(status_meet),
            with_bars,
        );
        let mut visual = app.visual(&cx);
        for (toggle, left, right) in [
            (None, false, false),
            (Some(TOGGLE_LEFT), true, false),
            (Some(TOGGLE_RIGHT), true, true),
            (Some(TOGGLE_LEFT), false, true),
        ] {
            if let Some(toggle) = toggle {
                click(&mut visual, toggle);
                app.draw(&mut cx);
            }

            let zero = px(0.);
            let width = px(1200.);
            let height = px(900.);
            let activity_end = px(48.);
            let left_end = activity_end + if left { px(256.) } else { zero };
            let right_start = width - if right { px(256.) } else { zero };
            let title = bounds(&mut visual, TITLE);
            let status = bounds(&mut visual, STATUS);
            assert!(title.size.height > zero && status.size.height > zero);
            assert_eq!(title, rect(zero, zero, width, title.bottom()));
            assert_eq!(status, rect(zero, status.top(), width, height));
            let (top, bottom) = (title.bottom(), status.top());
            assert_eq!(
                bounds(&mut visual, ACTIVITY),
                rect(zero, top, activity_end, bottom)
            );
            assert_eq!(
                bounds(&mut visual, BODY),
                rect(left_end, top, right_start, bottom)
            );
            if left {
                assert_eq!(
                    bounds(&mut visual, LEFT),
                    rect(activity_end, top, left_end, bottom)
                );
            } else {
                absent(&mut visual, &[LEFT, SASH_LEFT]);
            }
            if right {
                assert_eq!(
                    bounds(&mut visual, RIGHT),
                    rect(right_start, top, width, bottom)
                );
            } else {
                absent(&mut visual, &[RIGHT, SASH_RIGHT]);
            }

            for (meet, bar, selectors) in [
                (
                    title_meet,
                    title,
                    ["yard-title-left", "yard-title-middle", "yard-title-right"],
                ),
                (
                    status_meet,
                    status,
                    [
                        "yard-status-left",
                        "yard-status-middle",
                        "yard-status-right",
                    ],
                ),
            ] {
                let [left_group, middle, right_group] = selectors.map(|id| bounds(&mut visual, id));
                for group in [left_group, middle, right_group] {
                    assert_eq!(group.intersect(&bar), group, "{selectors:?}");
                }
                assert!(
                    left_group.right() <= middle.left() && middle.right() <= right_group.left(),
                    "{selectors:?} overlap"
                );
                if meet == Meet::Joined && left {
                    let segment = rect(zero, bar.top(), left_end, bar.bottom());
                    assert_eq!(left_group.intersect(&segment), left_group);
                    assert_eq!(middle.left(), left_end);
                }
                if meet == Meet::Joined && right {
                    let segment = rect(right_start, bar.top(), width, bar.bottom());
                    assert_eq!(right_group.intersect(&segment), right_group);
                    assert_eq!(middle.right(), right_start);
                }
            }
        }
    }
}

fn inside(visual: &mut VisualTestContext, child: &'static str, parent: &'static str) {
    let child = bounds(visual, child);
    let parent = bounds(visual, parent);
    assert_eq!(child.intersect(&parent), child);
}

#[gpui::test]
fn the_icon_locations_can_be_swapped_or_share_a_bar(cx: &mut TestAppContext) {
    for (left, right) in [
        (ViewIcons::TitleBar, ViewIcons::ActivityBar),
        (ViewIcons::TitleBar, ViewIcons::TitleBar),
        (ViewIcons::ActivityBar, ViewIcons::ActivityBar),
    ] {
        let mut cx = cx.new_app();
        let app = large_app(
            &mut cx,
            Bars::default()
                .view_icons(SideBar::Left, left)
                .view_icons(SideBar::Right, right),
            populated,
        );
        let mut visual = app.visual(&cx);
        for (where_icons, icon) in [
            (left, "yard-view-icon-explorer"),
            (right, "yard-view-icon-outline"),
        ] {
            if where_icons == ViewIcons::ActivityBar {
                inside(&mut visual, icon, ACTIVITY);
            } else {
                absent(&mut visual, &[icon]);
            }
        }
        if left == ViewIcons::TitleBar && right == ViewIcons::TitleBar {
            absent(&mut visual, &[ACTIVITY]);
        }
        click(&mut visual, TOGGLE_LEFT);
        click(&mut visual, TOGGLE_RIGHT);
        app.draw(&mut cx);
        for (where_icons, icon, group) in [
            (left, "yard-view-icon-explorer", "yard-title-left"),
            (right, "yard-view-icon-outline", "yard-title-right"),
        ] {
            inside(
                &mut visual,
                icon,
                if where_icons == ViewIcons::ActivityBar {
                    ACTIVITY
                } else {
                    group
                },
            );
        }
        if left == ViewIcons::TitleBar {
            let toggle = bounds(&mut visual, TOGGLE_LEFT);
            assert!(toggle.right() <= bounds(&mut visual, "yard-view-icon-explorer").left());
        }
        if right == ViewIcons::ActivityBar {
            click(&mut visual, "yard-view-icon-history");
            app.draw(&mut cx);
            assert_state(&mut visual, SideBar::Right, true, "history");
            click(&mut visual, "yard-view-icon-history");
            app.draw(&mut cx);
            assert_state(&mut visual, SideBar::Right, false, "history");
            inside(&mut visual, "yard-view-icon-history", ACTIVITY);
        }
    }
}

#[gpui::test]
fn a_region_left_out_refuses_its_contribution_once(cx: &mut TestAppContext) {
    fn view(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        root(cx, ext);
        register(cx, ext, "outline", SideBar::Right, "Outline", 1);
    }
    capture_trace(|trace| {
        let app = large_app(
            cx,
            Bars::default()
                .without(Region::RightSideBar)
                .open_at_first(SideBar::Right)
                .view_icons(SideBar::Right, ViewIcons::ActivityBar),
            view,
        );
        let mut visual = app.visual(cx);
        absent(
            &mut visual,
            &[
                RIGHT,
                SASH_RIGHT,
                TOGGLE_RIGHT,
                ACTIVITY,
                "yard-view-icon-outline",
                "probe-view-outline",
            ],
        );
        visual.update(|window, cx| {
            assert!(side_bar_state(window, cx, SideBar::Right).is_none());
            assert!(cx.try_global::<Views>().is_none());
        });
        assert!(
            trace
                .groups()
                .iter()
                .any(|group| group.name == "view-register"
                    && group.fields.get("id").is_some_and(|id| id == "outline"))
        );
        let refusals: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.level == tracing::Level::INFO
                    && format!("{} {:?}", line.message, line.fields)
                        .to_lowercase()
                        .contains("right")
            })
            .collect();
        assert_eq!(refusals.len(), 1, "{refusals:?}");
        trace.assert_no_errors();
    });
}
