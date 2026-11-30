#![cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]

mod workbench_support;

use gpui::{Hsla, Pixels, Point, TestAppContext, VisualTestContext, point, px, rgb};
use serde_json::json;
use workbench_support::*;
use yard_app::{Arrangement, BarSpan, Span};
use yard_shell::Extension;
use yard_test::TestApp;
use yard_ui::{ThemeAppearance, ThemeAsset};

fn inset_title() -> Arrangement {
    Arrangement::default().title_bar(BarSpan::both(Span::Inset))
}

const TITLE_BACKGROUND: u32 = 0x123456;
const SIDE_BAR_BACKGROUND: u32 = 0x345678;
const SIDE_BAR_BORDER: u32 = 0x456789;
#[cfg(target_os = "windows")]
const SELECTED_TAB_BACKGROUND: u32 = 0x6789ab;

fn chrome_theme(cx: &mut gpui::App, ext: &Extension) {
    ext.register_theme(
        cx,
        ThemeAsset::vscode(
            "Chrome Colors",
            br##"{
                "colors": {
                    "titleBar.activeBackground": "#123456",
                    "activityBar.background": "#234567",
                    "sideBar.background": "#345678",
                    "sideBar.border": "#456789",
                    "tab.activeBackground": "#6789ab"
                }
            }"##,
        )
        .appearance(ThemeAppearance::Dark),
    );
}

fn app_with_chrome_colors(cx: &mut TestAppContext, arrangement: Arrangement) -> TestApp {
    // The Activity Bar is still a reserved, empty anchor in this workbench.
    let app = builder(populated)
        .application(yard::startup::application().workbench_with(arrangement))
        .extension("chrome_colors", chrome_theme)
        .settings(json!({"theme": {"mode": "dark", "dark": "Chrome Colors"}}))
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    dispatch(&mut app.visual(cx), "yard::ToggleSecondarySideBar");
    app.draw(cx);
    app
}

fn painted_colors(
    visual: &mut VisualTestContext,
    samples: impl IntoIterator<Item = Point<Pixels>>,
) -> Vec<Option<Hsla>> {
    visual.update(|window, _| {
        let quads = window.painted_quads();
        let scale = window.scale_factor();
        samples
            .into_iter()
            .map(|sample| {
                let sample = sample.scale(scale);
                // Scene quads are in draw order. Honor clipping and skip
                // transparent fills to find the visible surface.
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

fn solid(color: u32) -> Option<Hsla> {
    Some(rgb(color).into())
}

#[gpui::test]
fn inset_tab_bars_paint_the_side_bar_backgrounds_from_the_top(cx: &mut TestAppContext) {
    let app = app_with_chrome_colors(cx, inset_title());
    let mut visual = app.visual(cx);
    let title = bounds(&mut visual, TITLE);
    let left = bounds(&mut visual, PRIMARY);
    let right = bounds(&mut visual, SECONDARY);
    // Colors: the row beside the title belongs to the flank down to its tab bar.
    let left_blank = visual.debug_bounds("TABBAR-yard-primary-side-bar").unwrap();
    let right_blank = visual
        .debug_bounds("TABBAR-yard-secondary-side-bar")
        .unwrap();
    let y = title.top() + px(0.5);
    assert!(left.center().x < title.left() && title.right() < right.center().x);
    assert_eq!(
        painted_colors(
            &mut visual,
            [
                left_blank.center().x,
                title.center().x,
                right_blank.center().x
            ]
            .map(|x| point(x, y)),
        ),
        [
            solid(SIDE_BAR_BACKGROUND),
            solid(TITLE_BACKGROUND),
            solid(SIDE_BAR_BACKGROUND),
        ],
        "left flank, center title, right flank"
    );
    assert_eq!(
        painted_colors(&mut visual, [left_blank.center(), right_blank.center()],),
        [solid(SIDE_BAR_BACKGROUND); 2],
        "blank space in both tab bars keeps the flank background"
    );
}

#[gpui::test]
fn inset_title_flank_borders_run_from_the_top_past_the_tab_bars(cx: &mut TestAppContext) {
    let app = app_with_chrome_colors(cx, inset_title());
    let mut visual = app.visual(cx);
    let title = bounds(&mut visual, TITLE);
    let left = bounds(&mut visual, PRIMARY);
    let right = bounds(&mut visual, SECONDARY);
    // Colors: each flank border starts at the window top and continues below the bar.
    let sidebar_border = solid(SIDE_BAR_BORDER);
    let sash_border = Some(cx.read(|cx| yard_ui::palette(cx).border));

    let mut gaps = Vec::new();
    for (side, x) in [
        ("left", left.right() - px(0.5)),
        ("right", right.left() + px(0.5)),
    ] {
        let samples: Vec<_> = (0..)
            .map(|row| point(x, title.top() + px(row as f32 + 0.5)))
            .take_while(|sample| sample.y < title.bottom() + px(8.))
            .collect();
        let colors = painted_colors(&mut visual, samples.iter().copied());
        if let Some((sample, color)) = samples.into_iter().zip(colors).find(|(sample, color)| {
            // The resize divider can cover the side bar's border below the title.
            *color != sidebar_border && (sample.y < title.bottom() || *color != sash_border)
        }) {
            gaps.push((side, sample, color));
        }
    }
    assert!(
        gaps.is_empty(),
        "first gap in each flank border from the top of the content area: {gaps:?}"
    );
}

#[gpui::test]
fn default_arrangement_paints_the_title_background_across_the_top(cx: &mut TestAppContext) {
    // Default arrangement: the title still paints across both flanks.
    let app = app_with_chrome_colors(cx, Arrangement::default());
    let mut visual = app.visual(cx);
    let title = bounds(&mut visual, TITLE);
    let left = bounds(&mut visual, PRIMARY);
    let right = bounds(&mut visual, SECONDARY);
    assert_eq!(
        painted_colors(
            &mut visual,
            [
                left.left() + px(0.5),
                left.center().x,
                title.center().x,
                right.center().x,
                right.right() - px(0.5),
            ]
            .map(|x| point(x, title.center().y)),
        ),
        [solid(TITLE_BACKGROUND); 5],
        "both edges, above both flanks, and the center of the full title"
    );
}

#[gpui::test]
fn inset_title_background_reaches_the_left_edge_when_the_left_flank_is_hidden(
    cx: &mut TestAppContext,
) {
    let app = app_with_chrome_colors(cx, inset_title());
    let mut visual = app.visual(cx);
    // Hidden flank: the title paints all the way back to the window edge.
    let left = bounds(&mut visual, PRIMARY);
    dispatch(&mut visual, "yard::TogglePrimarySideBar");
    app.draw(cx);
    let title = bounds(&mut visual, TITLE);
    assert_eq!(title.left(), left.left());
    assert_eq!(
        painted_colors(
            &mut visual,
            [left.left() + px(0.5), left.center().x].map(|x| point(x, title.center().y)),
        ),
        [solid(TITLE_BACKGROUND); 2],
        "the left edge and the former flank"
    );
}

#[cfg(target_os = "macos")]
fn check_mac_drag(cx: &mut TestAppContext, arrangement: Option<Arrangement>, app_owns_drag: bool) {
    use gpui::MouseButton;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_test::capture_trace;

    let application = yard_app::Application {
        workbench: arrangement,
        ..yard::startup::application()
    };
    let builder = if arrangement.is_some() {
        builder(with_bars)
    } else {
        builder(root)
    };
    capture_trace(|trace| {
        let app = builder.application(application).boot(cx);
        let options = cx.read(|cx| yard_app::window_options(application, cx));
        resize(app.window().into(), cx, 1200., 900.);
        let mut visual = app.visual(cx);
        let title = bounds(&mut visual, TITLE);
        // Drag ownership: in an inset arrangement, the blank tab bar reaches
        // YARD's move handler. With a full title, AppKit owns dragging.
        let cursor = if app_owns_drag {
            blank_beside_title(&mut visual, "TABBAR-yard-primary-side-bar")
        } else {
            point(title.center().x - px(120.), title.center().y)
        };
        assert_eq!(title.contains(&cursor), !app_owns_drag);
        visual.simulate_mouse_move(cursor, None, Default::default());
        visual.simulate_mouse_down(cursor, MouseButton::Left, Default::default());
        app.draw(cx);
        // The fake platform traps start_window_move. AppKit's drag never calls it.
        let called_native_move = catch_unwind(AssertUnwindSafe(|| {
            visual.simulate_mouse_move(
                point(cursor.x + px(8.), cursor.y),
                MouseButton::Left,
                Default::default(),
            );
        }))
        .is_err();
        let logged_move = trace.groups().iter().any(|group| {
            group.name == "window-control"
                && group.fields.get("action").map(String::as_str) == Some("move")
        });
        assert_eq!(
            (
                options.app_owns_titlebar_drag,
                logged_move,
                called_native_move
            ),
            (app_owns_drag, app_owns_drag, app_owns_drag),
            "{arrangement:?} (app owns drag option, YARD move trace, platform move call)"
        );
    });
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn mac_appkit_owns_dragging_without_a_workbench(cx: &mut TestAppContext) {
    check_mac_drag(cx, None, false);
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn mac_appkit_owns_dragging_with_a_full_title(cx: &mut TestAppContext) {
    check_mac_drag(cx, Some(Arrangement::default()), false);
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn mac_yard_owns_dragging_with_an_inset_title(cx: &mut TestAppContext) {
    check_mac_drag(cx, Some(inset_title()), true);
}

fn blank_beside_title(visual: &mut VisualTestContext, selector: &'static str) -> Point<Pixels> {
    let title = bounds(visual, TITLE);
    let blank = visual.debug_bounds(selector).expect(selector);
    let cursor = point(blank.left() + px(8.), title.center().y);
    assert!(
        blank.contains(&cursor) && !title.contains(&cursor) && cursor.x + px(8.) < blank.right(),
        "{selector} has blank space beside the title: {blank:?}, {title:?}"
    );
    cursor
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[gpui::test]
fn first_held_move_from_blank_space_onto_a_tab_starts_window_move(cx: &mut TestAppContext) {
    use gpui::MouseButton;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = builder(with_bars)
            .application(yard::startup::application().workbench_with(inset_title()))
            .boot(cx);
        resize(app.window().into(), cx, 1200., 900.);
        let mut visual = app.visual(cx);
        let from = blank_beside_title(&mut visual, "TABBAR-yard-primary-side-bar");
        let tab = visual.debug_bounds("TAB-files").expect("first tab");
        let to = point(tab.center().x, from.y);
        assert!(tab.contains(&to) && !tab.contains(&from));
        visual.simulate_mouse_move(from, None, Default::default());
        visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
        app.draw(cx);
        let result = catch_unwind(AssertUnwindSafe(|| {
            visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
        }));
        assert!(
            trace.groups().iter().any(|group| {
                group.name == "window-control"
                    && group.fields.get("action").map(String::as_str) == Some("move")
            }),
            "the press owns the drag after the pointer leaves the blank area"
        );
        assert!(result.is_err(), "the move reached GPUI's native boundary");
    });
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[gpui::test]
fn a_flank_with_room_only_for_the_caption_falls_back_to_full(cx: &mut TestAppContext) {
    let app = builder(with_bars)
        .application(yard::startup::application().workbench_with(inset_title()))
        .settings(json!({"theme": {"ui_font_size": 6}}))
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    let mut visual = app.visual(cx);
    dispatch(&mut visual, "yard::ToggleSecondarySideBar");
    app.draw(cx);
    let [left, right] = visual.update(|window, cx| yard_ui::caption_footprint(window, cx));
    #[cfg(target_os = "windows")]
    assert_eq!(right, px(108.));
    let (part, reserve, tab) = if left > Pixels::ZERO {
        (PRIMARY, left, "TAB-files")
    } else {
        (SECONDARY, right, "TAB-outline")
    };
    assert!(reserve > Pixels::ZERO);
    let mut fallback = Vec::new();
    for extra in [1., 0.] {
        let width = reserve + px(1. + extra);
        let flank = bounds(&mut visual, part);
        let from = sash(&mut visual, part);
        let to = if part == PRIMARY {
            flank.left() + width
        } else {
            flank.right() - width
        };
        drag(&mut visual, from, point(to, from.y));
        app.draw(cx);
        let flank = bounds(&mut visual, part);
        assert_eq!(
            flank.size.width, width,
            "the sash reached the caption threshold"
        );
        let title = bounds(&mut visual, TITLE);
        let tab = visual.debug_bounds(tab).expect("tab remains laid out");
        fallback.push((
            width,
            flank.top() == title.bottom() && tab.top() >= title.bottom(),
        ));
    }
    assert!(
        fallback.iter().all(|(_, full)| *full),
        "the flank needs a full title above it at both caption thresholds: {fallback:?}"
    );
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[gpui::test]
fn scrolling_overflow_exposes_blank_caption_without_acting_on_tabs(cx: &mut TestAppContext) {
    use gpui::{App, MouseButton, ScrollDelta, ScrollEvent, TouchPhase};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_shell::{inspect, selected_tab};
    use yard_test::capture_trace;

    fn overflow(cx: &mut App, ext: &Extension) {
        with_bars(cx, ext);
        ext.place(
            cx,
            "an-extraordinarily-long-tab-that-overflows",
            "probe.card",
            PRIMARY,
            "children",
        );
    }

    capture_trace(|trace| {
        let app = builder(overflow)
            .application(yard::startup::application().workbench_with(inset_title()))
            .boot(cx);
        resize(app.window().into(), cx, 1200., 900.);
        let mut visual = app.visual(cx);
        let title = bounds(&mut visual, TITLE);
        let flank = bounds(&mut visual, PRIMARY);
        let cursor = point(flank.right() - px(10.), title.center().y);
        let selector = "TABBAR-yard-primary-side-bar";
        let initial = visual.debug_bounds(selector).expect("blank tail");
        assert!(initial.left() >= flank.right());
        let tabs = |visual: &mut VisualTestContext| {
            visual.update(|_, cx| {
                (
                    selected_tab(cx, PRIMARY),
                    inspect(cx)
                        .into_iter()
                        .map(|node| node.id)
                        .collect::<Vec<_>>(),
                )
            })
        };
        let before = tabs(&mut visual);
        let mark = trace.groups().len();
        visual.simulate_mouse_move(cursor, None, Default::default());
        visual.simulate_event(ScrollEvent {
            position: cursor,
            delta: ScrollDelta::Pixels(point(px(-1000.), Pixels::ZERO)),
            modifiers: Default::default(),
            touch_phase: TouchPhase::Moved,
            source: Default::default(),
        });
        app.draw(cx);
        let blank = visual.debug_bounds(selector).expect("scrolled blank tail");
        assert!(blank.left() < initial.left() && blank.contains(&cursor));
        assert_eq!(tabs(&mut visual), before);
        assert!(
            trace.groups()[mark..]
                .iter()
                .all(|group| group.name != "window-control")
        );

        visual.simulate_mouse_down(cursor, MouseButton::Left, Default::default());
        app.draw(cx);
        let result = catch_unwind(AssertUnwindSafe(|| {
            visual.simulate_mouse_move(
                point(cursor.x - px(5.), cursor.y),
                MouseButton::Left,
                Default::default(),
            );
        }));
        assert!(trace.groups()[mark..].iter().any(|group| {
            group.name == "window-control"
                && group.fields.get("action").map(String::as_str) == Some("move")
        }));
        assert!(
            result.is_err(),
            "the scrolled blank area starts a native move"
        );
    });
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn mac_drag_from_caption_clearance_starts_window_move(cx: &mut TestAppContext) {
    use gpui::MouseButton;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = builder(with_bars)
            .application(yard::startup::application().workbench_with(inset_title()))
            .settings(json!({"theme": {"ui_font_size": 28}}))
            .boot(cx);
        resize(app.window().into(), cx, 1200., 900.);
        let mut visual = app.visual(cx);
        let title = bounds(&mut visual, TITLE);
        let flank = bounds(&mut visual, PRIMARY);
        let [reserve, _] = visual.update(|window, cx| yard_ui::caption_footprint(window, cx));
        let from = mac_caption_clearance_cursor(title, flank, reserve);
        let to = point(from.x - px(4.), from.y);
        let tab = visual.debug_bounds("TAB-files").expect("first tab");
        for cursor in [from, to] {
            assert!(flank.contains(&cursor) && !title.contains(&cursor) && cursor.x < tab.left());
        }

        visual.simulate_mouse_move(from, None, Default::default());
        visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
        app.draw(cx);
        let result = catch_unwind(AssertUnwindSafe(|| {
            visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
        }));
        assert!(
            trace.groups().iter().any(|group| {
                group.name == "window-control"
                    && group.fields.get("action").map(String::as_str) == Some("move")
            }),
            "the blank traffic-light clearance starts a window move"
        );
        assert!(result.is_err(), "the move reached GPUI's native boundary");
    });
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn mac_dropping_a_tab_in_caption_clearance_appends_it_to_the_left_flank(cx: &mut TestAppContext) {
    let app = builder(with_bars)
        .application(yard::startup::application().workbench_with(inset_title()))
        .settings(json!({"theme": {"ui_font_size": 28}}))
        .boot(cx);
    resize(app.window().into(), cx, 1500., 900.);
    let mut visual = app.visual(cx);
    dispatch(&mut visual, "yard::ToggleSecondarySideBar");
    app.draw(cx);
    let title = bounds(&mut visual, TITLE);
    let left = bounds(&mut visual, PRIMARY);
    let right = bounds(&mut visual, SECONDARY);
    let [reserve, _] = visual.update(|window, cx| yard_ui::caption_footprint(window, cx));
    let gap = mac_caption_clearance_cursor(title, left, reserve);
    let files = visual.debug_bounds("TAB-files").expect("left tab");
    let outline = visual.debug_bounds("TAB-outline").expect("right tab");
    assert!(left.contains(&gap) && gap.x < files.left() && !title.contains(&gap));
    assert!(right.contains(&outline.center()));

    drag_tab(cx, &app, &mut visual, "TAB-outline", gap);
    let files = visual.debug_bounds("TAB-files").expect("left tab");
    let outline = visual.debug_bounds("TAB-outline").expect("moved tab");
    assert!(
        left.contains(&outline.center()) && outline.left() >= files.right(),
        "the blank clearance appends Outline after Files in the left flank: {outline:?}"
    );
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn mac_left_tab_bar_reserves_traffic_lights_and_right_tab_bar_has_no_clearance(
    cx: &mut TestAppContext,
) {
    // Window controls: only the left tab bar reserves the native traffic lights.
    let app = app_with_chrome_colors(cx, inset_title());
    let mut visual = app.visual(cx);
    let title = bounds(&mut visual, TITLE);
    let left = bounds(&mut visual, PRIMARY);
    let right = bounds(&mut visual, SECONDARY);
    let first_left = visual.debug_bounds("TAB-files").expect("left tab");
    let first_right = visual.debug_bounds("TAB-outline").expect("right tab");
    let [clearance, _] = visual.update(|window, cx| yard_ui::caption_footprint(window, cx));
    assert!(clearance >= px(60.));
    assert!(first_left.left() >= left.left() + clearance);
    assert!(
        first_right.left() - right.left() <= px(1.),
        "only the flank border"
    );
    for tab in [first_left, first_right] {
        assert!(tab.contains(&point(tab.center().x, title.center().y)));
    }
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn mac_hidden_or_empty_left_flank_returns_traffic_light_clearance_to_the_title(
    cx: &mut TestAppContext,
) {
    // Hidden or empty flank: the title reaches the left edge with native clearance.
    use gpui::{App, AppContext, Render, Styled, div};

    struct LeftItem;
    impl Render for LeftItem {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            div().w(px(40.)).h(px(20.))
        }
    }

    fn probe(cx: &mut App, ext: &Extension) {
        populated(cx, ext);
        ext.register(cx, "probe.left-item", &[], |_, _, _, cx| {
            cx.new(|_| LeftItem).into()
        });
        ext.place(cx, "left-title-item", "probe.left-item", TITLE, "left");
    }

    let app = builder(probe)
        .application(yard::startup::application().workbench_with(inset_title()))
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    let mut visual = app.visual(cx);
    let left_edge = bounds(&mut visual, PRIMARY).left();
    let [clearance, _] = visual.update(|window, cx| yard_ui::caption_footprint(window, cx));
    assert!(clearance >= px(60.));

    dispatch(&mut visual, "yard::TogglePrimarySideBar");
    for hidden in [true, false] {
        if !hidden {
            dispatch(&mut visual, "yard::TogglePrimarySideBar");
            visual.update(|_, cx| {
                cx.global::<Probe>().0.clone().remove(cx, "files");
            });
        }
        app.draw(cx);
        let title = bounds(&mut visual, TITLE);
        let item = bounds(&mut visual, "left-title-item");
        assert_eq!(title.left(), left_edge, "hidden: {hidden}");
        assert!(item.left() >= left_edge + clearance, "hidden: {hidden}");
    }
}

#[gpui::test]
fn clicking_a_tab_and_dragging_it_to_the_end_of_the_inset_bar_do_not_move_the_window(
    cx: &mut TestAppContext,
) {
    // Blank space is title area for presses, and a drop there still appends a tab.
    use gpui::App;
    use yard_shell::{inspect, selected_tab};
    use yard_test::capture_trace;

    fn probe(cx: &mut App, ext: &Extension) {
        with_bars(cx, ext);
        ext.place(cx, "x", "probe.card", PRIMARY, "children");
    }

    capture_trace(|trace| {
        let app = builder(probe)
            .application(yard::startup::application().workbench_with(inset_title()))
            .boot(cx);
        resize(app.window().into(), cx, 1200., 900.);
        let mut visual = app.visual(cx);
        let cursor = blank_beside_title(&mut visual, "TABBAR-yard-primary-side-bar");
        let second = visual.debug_bounds("TAB-x").expect("second tab");
        let clicked = point(second.center().x, cursor.y);
        assert!(second.contains(&clicked));
        visual.simulate_click(clicked, Default::default());
        app.draw(cx);
        assert_eq!(
            visual
                .update(|_, cx| selected_tab(cx, PRIMARY))
                .unwrap()
                .as_str(),
            "x"
        );

        drag_tab(cx, &app, &mut visual, "TAB-files", cursor);
        let order = visual.update(|_, cx| {
            inspect(cx)
                .into_iter()
                .filter(|node| node.id == "files" || node.id == "x")
                .map(|node| node.id)
                .collect::<Vec<_>>()
        });
        assert_eq!(order, ["x", "files"]);
        assert!(!trace.groups().iter().any(|group| {
            group.name == "window-control"
                && group.fields.get("action").map(String::as_str) == Some("move")
        }));
    });
}

#[cfg(target_os = "windows")]
#[gpui::test]
fn windows_caption_buttons_are_clickable_at_the_end_of_the_right_tab_bar(cx: &mut TestAppContext) {
    // Window controls: the system's three buttons occupy the end of the right row.
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = builder(with_bars)
            .application(yard::startup::application().workbench_with(inset_title()))
            .boot(cx);
        resize(app.window().into(), cx, 1200., 900.);
        let mut visual = app.visual(cx);
        dispatch(&mut visual, "yard::ToggleSecondarySideBar");
        app.draw(cx);
        let flank = bounds(&mut visual, SECONDARY);
        let tabs = visual
            .debug_bounds("TABBAR-yard-secondary-side-bar")
            .unwrap();

        for shown in [true, false] {
            let title = bounds(&mut visual, TITLE);
            let right = if shown { flank.right() } else { title.right() };
            // The same 36 px caption buttons used by yard_ui's control logging test.
            for (offset, action) in [(90., "minimize"), (54., "maximize"), (18., "close")] {
                let cursor = point(right - px(offset), title.top() + px(16.));
                if shown {
                    assert!(
                        flank.contains(&cursor)
                            && tabs.top() <= cursor.y
                            && cursor.y < tabs.bottom()
                    );
                    assert!(
                        cursor.x >= tabs.right(),
                        "buttons follow the tabs and blank space"
                    );
                }
                assert_eq!(title.contains(&cursor), !shown, "{action}");
                let mark = trace.groups().len();
                visual.simulate_click(cursor, Default::default());
                let groups = trace.groups();
                assert!(
                    groups[mark..].iter().any(|group| {
                        group.name == "window-control"
                            && group.fields.get("action").map(String::as_str) == Some(action)
                            && trace
                                .lines_in(group)
                                .iter()
                                .any(|line| line.message == "left to the system")
                    }),
                    "caption button {action} at {cursor:?}, flank shown: {shown}"
                );
            }
            if shown {
                dispatch(&mut visual, "yard::ToggleSecondarySideBar");
                app.draw(cx);
            }
        }
    });
}

#[cfg(target_os = "windows")]
#[gpui::test]
fn overflowing_right_tabs_leave_the_windows_caption_buttons_clear(cx: &mut TestAppContext) {
    // Window controls: tab overflow clips before the fixed caption buttons.
    use gpui::App;
    use yard_test::capture_trace;

    const LONG_TAB: &str = "a-very-long-caption-for-the-overflowing-right-sidebar-tab";
    fn overflow(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        ext.place(cx, LONG_TAB, "probe.card", SECONDARY, "children");
        ext.place(cx, "outline", "probe.card", SECONDARY, "children");
    }

    capture_trace(|trace| {
        let app = builder(overflow)
            .application(yard::startup::application().workbench_with(inset_title()))
            .extension("chrome_colors", chrome_theme)
            .settings(json!({"theme": {"mode": "dark", "dark": "Chrome Colors"}}))
            .boot(cx);
        resize(app.window().into(), cx, 1200., 900.);
        let mut visual = app.visual(cx);
        dispatch(&mut visual, "yard::ToggleSecondarySideBar");
        app.draw(cx);
        let title = bounds(&mut visual, TITLE);
        let flank = bounds(&mut visual, SECONDARY);
        let first = visual
            .debug_bounds("TAB-a-very-long-caption-for-the-overflowing-right-sidebar-tab")
            .unwrap();
        let controls_start = flank.right() - px(108.);
        assert!(
            first.right() > controls_start,
            "the selected tab overflows the available width"
        );
        let y = title.center().y;
        assert!(
            first.top() <= y && y < first.bottom(),
            "overflow runs beside the title"
        );
        let (inside, caption) = (
            point(controls_start - px(2.), first.top() + px(2.)),
            point(controls_start + px(2.), first.top() + px(2.)),
        );
        assert_eq!(
            painted_colors(&mut visual, [inside])[0],
            solid(SELECTED_TAB_BACKGROUND),
            "the selected tab draws up to the controls"
        );
        assert_ne!(
            painted_colors(&mut visual, [caption])[0],
            solid(SELECTED_TAB_BACKGROUND),
            "the selected tab is clipped at the controls"
        );
        for (offset, action) in [(90., "minimize"), (54., "maximize"), (18., "close")] {
            let mark = trace.groups().len();
            visual.simulate_click(point(flank.right() - px(offset), y), Default::default());
            assert!(
                trace.groups()[mark..].iter().any(|group| {
                    group.name == "window-control"
                        && group.fields.get("action").map(String::as_str) == Some(action)
                }),
                "{action} remains clickable with overflowing tabs"
            );
        }
    });
}

#[cfg(target_os = "windows")]
#[gpui::test]
fn windows_narrow_fallback_preserves_all_caption_hit_areas_and_layout(cx: &mut TestAppContext) {
    // Narrow fallback: the tab bar returns below the full title and native buttons.
    use std::{fs, time::Duration};
    use yard_test::capture_trace;

    capture_trace(|trace| {
        let app = builder(with_bars)
            .application(yard::startup::application().workbench_with(inset_title()))
            .settings(serde_json::json!({"theme": {"ui_font_size": 60}}))
            .boot(cx);
        resize(app.window().into(), cx, 1800., 900.);
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let mut visual = app.visual(cx);
        assert_eq!(cx.read(yard_ui::ui_font_size), px(60.));
        assert!(bounds(&mut visual, TITLE).left() > px(0.));
        let saved_layout = || {
            let session: serde_json::Value = serde_json::from_slice(
                &fs::read(app.paths().session_file()).expect("saved window session"),
            )
            .unwrap();
            // A window resize can save the window bounds. The layout layer is unchanged.
            (
                fs::read(app.paths().layout_file()).ok(),
                session["windows"][0]["layers"].clone(),
            )
        };
        let before = saved_layout();
        resize(app.window().into(), cx, 500., 900.);
        let title = bounds(&mut visual, TITLE);
        assert_eq!(
            (title.left(), title.right()),
            (px(0.), px(500.)),
            "full-width title fallback"
        );
        assert_eq!(bounds(&mut visual, PRIMARY).top(), title.bottom());
        let tabs = visual.debug_bounds("TABBAR-yard-primary-side-bar").unwrap();
        assert_eq!(tabs.top(), title.bottom());
        for (right, action) in [(108., "minimize"), (72., "maximize"), (36., "close")] {
            for (dx, dy) in [(1., -15.), (35., -15.), (1., 15.), (35., 15.)] {
                let cursor = point(
                    title.right() - px(right) + px(dx),
                    title.center().y + px(dy),
                );
                let mark = trace.groups().len();
                visual.simulate_click(cursor, Default::default());
                assert!(
                    trace.groups()[mark..].iter().any(|group| {
                        group.name == "window-control"
                            && group.fields.get("action").map(String::as_str) == Some(action)
                    }),
                    "{action} at {cursor:?}"
                );
            }
        }
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(saved_layout(), before);
        resize(app.window().into(), cx, 1800., 900.);
        assert!(bounds(&mut visual, TITLE).left() > px(0.));
    });
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn linux_blank_space_in_the_inset_tab_bar_starts_window_move_and_maximize(cx: &mut TestAppContext) {
    use gpui::MouseButton;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use yard_test::capture_trace;

    for action in ["move", "maximize"] {
        capture_trace(|trace| {
            let mut cx = cx.new_app();
            let app = builder(with_bars)
                .application(yard::startup::application().workbench_with(inset_title()))
                .boot(&mut cx);
            resize(app.window().into(), &mut cx, 1200., 900.);
            let mut visual = app.visual(&cx);
            // Blank space is title area: a press and move or a double-click
            // gets to the native window boundary.
            let cursor = blank_beside_title(&mut visual, "TABBAR-yard-primary-side-bar");
            visual.simulate_mouse_move(cursor, None, Default::default());

            // GPUI's TestWindow panics when move or zoom reaches the native boundary.
            let result = catch_unwind(AssertUnwindSafe(|| match action {
                "move" => {
                    visual.simulate_mouse_down(cursor, MouseButton::Left, Default::default());
                    app.draw(&mut cx);
                    visual.simulate_mouse_move(
                        point(cursor.x + px(8.), cursor.y),
                        MouseButton::Left,
                        Default::default(),
                    );
                }
                "maximize" => double_click(&mut visual, cursor),
                _ => unreachable!(),
            }));
            let groups = trace.groups();
            let actions: Vec<_> = groups
                .iter()
                .filter(|group| group.name == "window-control")
                .filter_map(|group| group.fields.get("action").map(String::as_str))
                .collect();
            assert_eq!(actions, [action]);
            assert!(
                result.is_err(),
                "{action} should reach the native window boundary"
            );
        });
    }
}

#[cfg(target_os = "linux")]
#[path = "workbench_support/linux_controls.rs"]
mod linux_controls;

#[cfg(target_os = "windows")]
#[path = "workbench_support/windows_controls.rs"]
mod windows_controls;
