mod window_bars_support;

use gpui::{App, Hsla, Pixels, Point, TestAppContext, VisualTestContext, point, px, rgb};
use serde_json::json;
use window_bars_support::*;
use yard_app::{Bars, Meet};
use yard_shell::Extension;
use yard_ui::{ThemeAppearance, ThemeAsset, active_theme, color};

#[path = "window_bars_support/menu_bar.rs"]
mod menu_bar;

#[gpui::test]
fn joined_title_above_open_left_side_bar_keeps_its_color_with_application_menus(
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
    let title = bounds(&mut visual, TITLE);
    let expected = cx.read(|cx| color("yard.side-bar-background", cx).unwrap());
    let sample = point(side.center().x, title.top() + px(3.));
    assert_eq!(
        painted(&mut visual, &[sample]),
        [Some(expected)],
        "the joined title surface must paint the side bar color"
    );
}

const TOKENS: [(&str, &str, u32); 4] = [
    (
        "yard.activity-bar-background",
        "title_bar_background",
        0x123456,
    ),
    ("yard.activity-bar-border", "border", 0x234567),
    ("yard.side-bar-background", "panel_background", 0x345678),
    ("yard.side-bar-border", "border", 0x456789),
];

fn theme(cx: &mut App, ext: &Extension) {
    ext.register_theme(
        cx,
        ThemeAsset::vscode(
            "Frame Colors",
            br##"{
        "colors": {
            "activityBar.background": "#123456", "activityBar.border": "#234567",
            "sideBar.background": "#345678", "sideBar.border": "#456789",
            "panel.background": "#56789a", "panel.border": "#6789ab",
            "editor.background": "#789abc", "titleBar.activeBackground": "#789abd",
            "titleBar.inactiveBackground": "#789abd", "statusBar.background": "#abcd12"
        }
    }"##,
        )
        .appearance(ThemeAppearance::Dark),
    );
}

fn painted(visual: &mut VisualTestContext, samples: &[Point<Pixels>]) -> Vec<Option<Hsla>> {
    visual.update(|window, _| {
        let quads = window.painted_quads();
        samples
            .iter()
            .map(|sample| {
                let sample = sample.scale(window.scale_factor());
                quads.iter().rev().find_map(|quad| {
                    let bounds = quad.bounds;
                    if !bounds.contains(&sample) || !quad.content_mask.bounds.contains(&sample) {
                        return None;
                    }
                    let border = quad.border_widths;
                    let on_border = sample.x < bounds.left() + border.left
                        || sample.x > bounds.right() - border.right
                        || sample.y < bounds.top() + border.top
                        || sample.y > bounds.bottom() - border.bottom;
                    if on_border && !quad.border_color.is_transparent() {
                        return Some(quad.border_color);
                    }
                    quad.background
                        .as_solid()
                        .filter(|color| !color.is_transparent())
                })
            })
            .collect()
    })
}

#[gpui::test]
fn surviving_tokens_reference_effective_builtin_colors(cx: &mut TestAppContext) {
    let app = builder(Bars::default(), root).boot(cx);
    for mode in ["dark", "light"] {
        app.write_settings(
            cx,
            json!({"theme":{"mode":mode,"color_customizations":{
                "border":"#aabbcc", "title_bar_background":"#234123", "panel_background":"#445566"
            }}}),
        );
        cx.read(|cx| {
            for (id, builtin, _) in TOKENS {
                assert_eq!(
                    color(id, cx),
                    Some(color(builtin, cx).unwrap()),
                    "{id} in {mode}"
                );
            }
            assert_eq!(color("yard.panel-background", cx), None);
            assert_eq!(color("yard.panel-border", cx), None);
        });
    }
}

#[gpui::test]
fn vscode_colors_paint_the_regions_and_joined_segments_and_panel_mappings_are_gone(
    cx: &mut TestAppContext,
) {
    for meet in [Meet::Plain, Meet::Joined] {
        let mut cx = cx.new_app();
        let app = builder(both_open().title_bar(meet).status_bar(meet), with_bars)
            .extension("frame_colors", theme)
            .settings(json!({"theme":{"mode":"dark","dark":"Frame Colors","ui_font_size":16}}))
            .boot(&mut cx);
        resize(app.window().into(), &mut cx, 1200., 900.);
        let mut visual = app.visual(&cx);
        cx.read(|cx| {
            assert_eq!(active_theme(cx), "Frame Colors");
            for (id, _, expected) in TOKENS {
                assert_eq!(color(id, cx), Some(rgb(expected).into()), "{id}");
            }
            assert_eq!(color("yard.panel-background", cx), None);
            assert_eq!(color("yard.panel-border", cx), None);
            // The built-in panel_background color may still have its own
            // mapping. These are the retired namespaced tokens.
        });
        let [activity, left, body, right, title, status] =
            [ACTIVITY, LEFT, BODY, RIGHT, TITLE, STATUS]
                .map(|selector| bounds(&mut visual, selector));
        let y = body.center().y;
        let colors = painted(
            &mut visual,
            &[
                point(activity.center().x, y),
                point(activity.right() - px(0.5), y),
                point(left.center().x, y),
                point(left.right() - px(0.5), y),
                point(right.left() + px(0.5), y),
                point(right.center().x, y),
                point(activity.center().x, title.top() + px(3.)),
                point(left.center().x, title.top() + px(3.)),
                point(body.center().x, title.top() + px(3.)),
                point(right.center().x, title.top() + px(3.)),
                point(left.center().x, status.bottom() - px(3.)),
                point(body.center().x, status.bottom() - px(3.)),
                point(right.center().x, status.bottom() - px(3.)),
            ],
        );
        let (title_flank, status_flank) = if meet == Meet::Joined {
            (0x345678, 0x345678)
        } else {
            (0x789abd, 0xabcd12)
        };
        assert_eq!(
            colors,
            [
                0x123456,
                0x234567,
                0x345678,
                0x456789,
                0x456789,
                0x345678,
                title_flank,
                title_flank,
                0x789abd,
                title_flank,
                status_flank,
                0xabcd12,
                status_flank,
            ]
            .map(|value| Some(rgb(value).into())),
            "{meet:?}"
        );
        if meet == Meet::Joined {
            for (bar, y) in [
                (TITLE, title.top() + px(3.)),
                (STATUS, status.bottom() - px(3.)),
            ] {
                for cut in [left.right(), right.left()] {
                    let seam = painted(
                        &mut visual,
                        &[point(cut - px(0.5), y), point(cut + px(0.5), y)],
                    );
                    assert!(
                        seam.contains(&Some(rgb(0x456789).into())),
                        "{bar} at {cut:?}: {seam:?}"
                    );
                }
            }
        }

        for toggle in [TOGGLE_LEFT, TOGGLE_RIGHT] {
            click(&mut visual, toggle);
        }
        app.draw(&mut cx);
        assert_eq!(
            painted(
                &mut visual,
                &[
                    point(left.center().x, title.top() + px(3.)),
                    point(right.center().x, title.top() + px(3.)),
                    point(left.center().x, status.bottom() - px(3.)),
                    point(right.center().x, status.bottom() - px(3.)),
                ]
            ),
            [0x789abd, 0x789abd, 0xabcd12, 0xabcd12].map(|value| Some(rgb(value).into()))
        );

        app.write_settings(
            &mut cx,
            json!({"theme":{"mode":"dark","dark":"Frame Colors",
            "color_customizations":{"yard.side-bar-border":"#abcdef"}}}),
        );
        cx.read(|cx| {
            assert_eq!(
                color("yard.side-bar-border", cx),
                Some(rgb(0xabcdef).into())
            )
        });
    }
}
