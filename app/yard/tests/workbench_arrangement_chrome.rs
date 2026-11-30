#![cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]

mod workbench_support;

use gpui::point;
use gpui::{TestAppContext, px};
use workbench_support::*;
use yard_app::{Arrangement, BarSpan, Span};

fn inset_title() -> Arrangement {
    Arrangement::default().title_bar(BarSpan::both(Span::Inset))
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
        let x = if app_owns_drag {
            bounds(&mut visual, PRIMARY).center().x
        } else {
            title.center().x - px(120.)
        };
        let cursor = point(x, title.center().y);
        assert_eq!(title.contains(&cursor), !app_owns_drag);
        visual.simulate_mouse_move(cursor, None, Default::default());
        visual.simulate_mouse_down(cursor, MouseButton::Left, Default::default());
        app.draw(cx);
        // The fake platform traps start_window_move. AppKit's drag never calls it.
        let called_native_move = catch_unwind(AssertUnwindSafe(|| {
            visual.simulate_mouse_move(
                point(x + px(8.), cursor.y),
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

#[cfg(target_os = "macos")]
#[gpui::test]
fn mac_traffic_light_clearance_moves_from_the_title_to_the_left_strip(cx: &mut TestAppContext) {
    use gpui::{App, AppContext, Render, Styled, div};
    use yard_shell::Extension;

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
    let title = bounds(&mut visual, TITLE);
    let flank = bounds(&mut visual, PRIMARY);
    let shown = bounds(&mut visual, "left-title-item");
    let tabs = visual.debug_bounds("TABBAR-yard-primary-side-bar").unwrap();

    dispatch(&mut visual, "yard::TogglePrimarySideBar");
    app.draw(cx);
    let full_title = bounds(&mut visual, TITLE);
    let hidden = bounds(&mut visual, "left-title-item");
    let traffic_light_padding = hidden.left() - full_title.left();
    assert!(
        traffic_light_padding >= px(60.),
        "native traffic light clearance"
    );
    assert_eq!(full_title.left(), flank.left());
    assert_eq!(title.left(), flank.right());
    let strip = frame_rect(flank.left(), flank.top(), flank.right(), tabs.top());
    let clearance = frame_rect(
        full_title.left(),
        full_title.top(),
        full_title.left() + traffic_light_padding,
        full_title.bottom(),
    );
    assert_eq!(clearance.intersect(&strip), clearance);
    assert_eq!(strip.bottom(), title.bottom());
    assert!(shown.left() - title.left() < traffic_light_padding / 2.);
}

#[cfg(target_os = "windows")]
#[gpui::test]
fn windows_caption_buttons_remain_clickable_beside_and_inside_the_title(cx: &mut TestAppContext) {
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
                    assert!(flank.contains(&cursor) && cursor.y < tabs.top());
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
fn windows_narrow_fallback_preserves_all_caption_hit_areas_and_layout(cx: &mut TestAppContext) {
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
fn the_linux_top_strip_starts_window_move_and_maximize(cx: &mut TestAppContext) {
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
            let flank = bounds(&mut visual, PRIMARY);
            let title = bounds(&mut visual, TITLE);
            let strip = point(flank.center().x, title.center().y);
            assert!(flank.contains(&strip) && !title.contains(&strip));
            visual.simulate_mouse_move(strip, None, Default::default());

            // GPUI's TestWindow panics when move or zoom reaches the native boundary.
            let result = catch_unwind(AssertUnwindSafe(|| match action {
                "move" => {
                    visual.simulate_mouse_down(strip, MouseButton::Left, Default::default());
                    app.draw(&mut cx);
                    visual.simulate_mouse_move(
                        point(strip.x + px(8.), strip.y),
                        MouseButton::Left,
                        Default::default(),
                    );
                }
                "maximize" => double_click(&mut visual, strip),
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
