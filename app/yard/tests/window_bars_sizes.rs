mod window_bars_support;

use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, Pixels, TestAppContext, point, px};
use serde_json::json;
use window_bars_support::*;
use yard_app::{Meet, SideBar};

fn near(actual: Pixels, expected: Pixels) {
    assert!(
        (actual - expected).abs() <= px(2.),
        "{actual:?}, expected {expected:?}"
    );
}

#[gpui::test]
fn the_sashes_resize_in_rems_reset_and_close_below_the_minimum(cx: &mut TestAppContext) {
    let app = large_app(
        cx,
        both_open().title_bar(Meet::Joined).status_bar(Meet::Joined),
        with_bars,
    );
    let mut visual = app.visual(cx);
    for (side, region, sash, toggle, view, direction) in [
        (SideBar::Left, LEFT, SASH_LEFT, TOGGLE_LEFT, "explorer", 1.),
        (
            SideBar::Right,
            RIGHT,
            SASH_RIGHT,
            TOGGLE_RIGHT,
            "outline",
            -1.,
        ),
    ] {
        assert_state(&mut visual, side, true, view);
        near(bounds(&mut visual, region).size.width, px(256.));
        let handle = bounds(&mut visual, sash);
        let region_bounds = bounds(&mut visual, region);
        near(
            handle.center().x,
            if side == SideBar::Left {
                region_bounds.right()
            } else {
                region_bounds.left()
            },
        );

        let from = handle.center();
        drag(
            &mut visual,
            from,
            point(from.x + px(48. * direction), from.y),
        );
        app.draw(cx);
        near(bounds(&mut visual, region).size.width, px(304.));
        assert!((state(&mut visual, side).width_rems - 19.).abs() <= 0.125);

        app.write_settings(cx, json!({"theme":{"ui_font_size":20}}));
        app.draw(cx);
        near(bounds(&mut visual, ACTIVITY).size.width, px(60.));
        near(bounds(&mut visual, region).size.width, px(380.));
        let at = bounds(&mut visual, sash).center();
        double_click(&mut visual, at);
        app.draw(cx);
        assert_eq!(state(&mut visual, side).width_rems, 16.);
        near(bounds(&mut visual, region).size.width, px(320.));

        let from = bounds(&mut visual, sash).center();
        drag(
            &mut visual,
            from,
            point(from.x - px(120. * direction), from.y),
        );
        app.draw(cx);
        near(bounds(&mut visual, region).size.width, px(200.));
        let from = bounds(&mut visual, sash).center();
        drag(
            &mut visual,
            from,
            point(from.x - px(20. * direction), from.y),
        );
        app.draw(cx);
        assert_state(&mut visual, side, false, view);
        absent(&mut visual, &[sash]);

        let edge = bounds(&mut visual, BODY);
        let from = point(
            if side == SideBar::Left {
                edge.left()
            } else {
                edge.right() - px(1.)
            },
            edge.center().y,
        );
        drag(
            &mut visual,
            from,
            point(from.x + px(80. * direction), from.y),
        );
        app.draw(cx);
        assert_state(&mut visual, side, false, view);
        click(&mut visual, toggle);
        app.draw(cx);
        assert_state(&mut visual, side, true, view);

        app.write_settings(cx, json!({"theme":{"ui_font_size":16}}));
        app.draw(cx);
    }
}

#[gpui::test]
fn narrow_windows_shrink_the_side_bars_before_the_body_and_keep_remembered_sizes(
    cx: &mut TestAppContext,
) {
    let app = large_app(
        cx,
        both_open().title_bar(Meet::Joined).status_bar(Meet::Joined),
        with_bars,
    );
    let mut visual = app.visual(cx);
    for (sash, delta) in [(SASH_LEFT, 48.), (SASH_RIGHT, -64.)] {
        let from = bounds(&mut visual, sash).center();
        drag(&mut visual, from, point(from.x + px(delta), from.y));
        app.draw(cx);
    }
    let selectors = [LEFT, RIGHT];
    let sides = [SideBar::Left, SideBar::Right];
    let original = selectors.map(|selector| bounds(&mut visual, selector).size.width);
    let remembered = sides.map(|side| state(&mut visual, side).width_rems);
    assert!(original.iter().all(|width| *width > px(256.)));
    let layout = std::fs::read(app.paths().layout_file()).ok();

    resize(app.window().into(), cx, 16. * 34., 16. * 18.);
    for (selector, original) in selectors.into_iter().zip(original) {
        let width = bounds(&mut visual, selector).size.width;
        assert!(width < original, "{selector} shrinks first");
        assert!(width >= px(158.), "{selector} keeps its 10rem minimum");
    }
    assert!(
        bounds(&mut visual, BODY).size.width >= px(78.),
        "body keeps its 5rem minimum"
    );
    resize(app.window().into(), cx, 420., 288.);
    for selector in selectors {
        near(bounds(&mut visual, selector).size.width, px(160.));
    }
    assert!(
        bounds(&mut visual, BODY).size.width < px(80.),
        "the body yields when both side bars have reached 10rem"
    );
    assert_eq!(
        sides.map(|side| state(&mut visual, side).width_rems),
        remembered
    );
    assert_eq!(std::fs::read(app.paths().layout_file()).ok(), layout);

    resize(app.window().into(), cx, 1200., 900.);
    for (selector, original) in selectors.into_iter().zip(original) {
        near(bounds(&mut visual, selector).size.width, original);
    }

    let at = bounds(&mut visual, SASH_LEFT).center();
    double_click(&mut visual, at);
    app.draw(cx);
    near(bounds(&mut visual, LEFT).size.width, px(256.));
    near(bounds(&mut visual, RIGHT).size.width, original[1]);
    assert_eq!(state(&mut visual, SideBar::Right).width_rems, remembered[1]);
}

#[gpui::test]
fn secondary_mouse_buttons_do_not_resize_or_reset_a_side_bar(cx: &mut TestAppContext) {
    let app = large_app(cx, both_open(), populated);
    let mut visual = app.visual(cx);
    let from = bounds(&mut visual, SASH_LEFT).center();
    drag(&mut visual, from, point(from.x + px(48.), from.y));
    app.draw(cx);
    let original = state(&mut visual, SideBar::Left).width_rems;
    let width = bounds(&mut visual, LEFT).size.width;
    assert!(original > 16.);

    for button in [MouseButton::Right, MouseButton::Middle] {
        for click_count in [1, 2] {
            let position = bounds(&mut visual, SASH_LEFT).center();
            visual.simulate_mouse_move(position, None, Default::default());
            visual.simulate_event(MouseDownEvent {
                position,
                button,
                click_count,
                modifiers: Default::default(),
                first_mouse: false,
            });
            let end = if click_count == 1 {
                let end = point(position.x + px(60.), position.y);
                visual.simulate_mouse_move(end, button, Default::default());
                end
            } else {
                position
            };
            visual.simulate_event(MouseUpEvent {
                position: end,
                button,
                click_count,
                modifiers: Default::default(),
            });
            app.draw(cx);
            assert_eq!(state(&mut visual, SideBar::Left).width_rems, original);
            assert_eq!(bounds(&mut visual, LEFT).size.width, width);
        }
    }
}

#[gpui::test]
fn motion_without_left_ends_a_sash_drag(cx: &mut TestAppContext) {
    let app = large_app(cx, both_open(), populated);
    let mut visual = app.visual(cx);
    let sash = bounds(&mut visual, SASH_LEFT).center();
    visual.simulate_mouse_move(sash, None, Default::default());
    visual.simulate_mouse_down(sash, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(sash.x + px(16.), sash.y),
        MouseButton::Left,
        Default::default(),
    );
    app.draw(cx);
    let width = state(&mut visual, SideBar::Left).width_rems;
    assert_ne!(width, 16., "the drag started");

    // Simulate a release outside the window. GPUI's next motion carries no held button.
    let elsewhere = bounds(&mut visual, BODY).center();
    visual.simulate_mouse_move(elsewhere, None, Default::default());
    drag(
        &mut visual,
        elsewhere,
        point(elsewhere.x + px(32.), elsewhere.y),
    );
    app.draw(cx);
    assert_eq!(state(&mut visual, SideBar::Left).width_rems, width);
}

#[gpui::test]
fn closing_during_a_sash_drag_ends_it_until_a_new_sash_press(cx: &mut TestAppContext) {
    use yard_test::press_key;

    let mut widths = Vec::new();
    for by_icon in [false, true] {
        let mut cx = cx.new_app();
        let app = large_app(&mut cx, both_open(), with_bars);
        let mut visual = app.visual(&cx);
        let sash = bounds(&mut visual, SASH_LEFT).center();
        let left_key = if cfg!(target_os = "macos") {
            "cmd-b"
        } else {
            "ctrl-b"
        };
        let icon_focus = by_icon.then(|| {
            visual.update(|window, cx| {
                yard_shell::node_focus_handle(cx, "probe-title-left")
                    .unwrap()
                    .focus(window, cx);
            });
            app.draw(&mut cx);
            press_key(&mut visual, "f6");
            app.draw(&mut cx);
            visual.update(|window, cx| window.focused(cx).unwrap())
        });
        visual.simulate_mouse_move(sash, None, Default::default());
        visual.simulate_mouse_down(sash, MouseButton::Left, Default::default());

        if let Some(icon_focus) = icon_focus {
            visual.update(|window, _| assert!(icon_focus.is_focused(window)));
            // Enter activates the focused Explorer icon without a mouse release.
            press_key(&mut visual, "enter");
        } else {
            press_key(&mut visual, left_key);
        }
        app.draw(&mut cx);
        assert_state(&mut visual, SideBar::Left, false, "explorer");
        let after_close = state(&mut visual, SideBar::Left).width_rems;
        let at = point(sash.x + px(32.), sash.y);
        visual.simulate_mouse_move(at, MouseButton::Left, Default::default());
        app.draw(&mut cx);
        let closed_width = state(&mut visual, SideBar::Left).width_rems;
        press_key(&mut visual, left_key);
        app.draw(&mut cx);
        assert_state(&mut visual, SideBar::Left, true, "explorer");
        visual.simulate_mouse_move(
            point(at.x + px(32.), at.y),
            MouseButton::Left,
            Default::default(),
        );
        app.draw(&mut cx);
        widths.push((
            by_icon,
            after_close,
            closed_width,
            state(&mut visual, SideBar::Left).width_rems,
        ));
    }
    assert_eq!(widths, [(false, 16., 16., 16.), (true, 16., 16., 16.)]);
}

#[gpui::test]
fn snap_close_restores_the_width_from_before_the_gesture(cx: &mut TestAppContext) {
    let app = large_app(cx, both_open(), populated);
    let mut visual = app.visual(cx);
    let from = bounds(&mut visual, SASH_LEFT).center();
    drag(&mut visual, from, point(from.x + px(48.), from.y));
    app.draw(cx);
    assert_eq!(state(&mut visual, SideBar::Left).width_rems, 19.);

    let from = bounds(&mut visual, SASH_LEFT).center();
    visual.simulate_mouse_move(from, None, Default::default());
    visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
    for rems in [14., 10., 9.] {
        let at = point(from.x + px((rems - 19.) * 16.), from.y);
        visual.simulate_mouse_move(at, MouseButton::Left, Default::default());
        app.draw(cx);
        if rems >= 10. {
            assert_state(&mut visual, SideBar::Left, true, "explorer");
            near(bounds(&mut visual, LEFT).size.width, px(rems * 16.));
        } else {
            visual.simulate_mouse_up(at, MouseButton::Left, Default::default());
        }
    }
    assert_state(&mut visual, SideBar::Left, false, "explorer");
    click(&mut visual, TOGGLE_LEFT);
    app.draw(cx);
    assert_state(&mut visual, SideBar::Left, true, "explorer");
    assert_eq!(state(&mut visual, SideBar::Left).width_rems, 19.);
    near(bounds(&mut visual, LEFT).size.width, px(304.));
}

#[gpui::test]
fn right_sash_stays_on_its_side_bar_edge_when_the_body_row_overflows(cx: &mut TestAppContext) {
    let app = large_app(cx, both_open(), populated);
    resize(app.window().into(), cx, 300., 700.);
    let mut visual = app.visual(cx);
    assert_eq!(bounds(&mut visual, ACTIVITY).size.width, px(48.));
    let left = bounds(&mut visual, LEFT);
    let right = bounds(&mut visual, RIGHT);
    let sash = bounds(&mut visual, SASH_RIGHT);
    assert!(
        (sash.center().x - right.left()).abs() <= px(1.),
        "{sash:?} vs {right:?}"
    );
    assert!(sash.left() >= left.right(), "{sash:?} overlaps {left:?}");
}

#[gpui::test]
fn a_new_press_outside_the_sash_cancels_a_drag_with_no_release_event(cx: &mut TestAppContext) {
    let app = large_app(cx, both_open(), populated);
    let mut visual = app.visual(cx);
    let sash = bounds(&mut visual, SASH_LEFT).center();
    visual.simulate_mouse_down(sash, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(sash.x + px(16.), sash.y),
        MouseButton::Left,
        Default::default(),
    );
    app.draw(cx);
    assert_eq!(state(&mut visual, SideBar::Left).width_rems, 17.);

    // Lose the original mouse-up and never send a buttonless move.
    let body = bounds(&mut visual, BODY).center();
    visual.simulate_mouse_down(body, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(body.x + px(32.), body.y),
        MouseButton::Left,
        Default::default(),
    );
    app.draw(cx);
    assert_eq!(state(&mut visual, SideBar::Left).width_rems, 17.);
}

#[gpui::test]
fn a_deactivated_windows_sash_drag_cannot_resume(cx: &mut TestAppContext) {
    let app = large_app(cx, both_open(), populated);
    let mut visual = app.visual(cx);
    visual.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert!(visual.update(|window, _| window.is_window_active()));
    let sash = bounds(&mut visual, SASH_LEFT).center();
    visual.simulate_mouse_down(sash, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(sash.x + px(16.), sash.y),
        MouseButton::Left,
        Default::default(),
    );
    app.draw(cx);
    assert_eq!(state(&mut visual, SideBar::Left).width_rems, 17.);

    visual.deactivate_window();
    assert!(!visual.update(|window, _| window.is_window_active()));
    visual.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert!(visual.update(|window, _| window.is_window_active()));
    visual.simulate_mouse_move(
        point(sash.x + px(48.), sash.y),
        MouseButton::Left,
        Default::default(),
    );
    app.draw(cx);
    assert_eq!(state(&mut visual, SideBar::Left).width_rems, 17.);
}

#[gpui::test]
fn the_left_sash_can_be_grabbed_where_it_overlaps_an_occluding_body(cx: &mut TestAppContext) {
    use gpui::{App, AppContext, InteractiveElement, IntoElement, Render, Styled, div};
    use yard_shell::Extension;

    struct OccludingBody;
    impl Render for OccludingBody {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            div()
                .debug_selector(|| "occluding-body".into())
                .size_full()
                .block_mouse_except_scroll()
        }
    }
    fn occluding_app(cx: &mut App, ext: &Extension) {
        ext.register(cx, "probe.occluding", &[], |_, _, _, cx| {
            cx.new(|_| OccludingBody).into()
        });
        ext.place_root(cx, "document", "probe.occluding");
        left_views(cx, ext);
    }

    let app = large_app(cx, both_open(), occluding_app);
    let mut visual = app.visual(cx);
    let mut widths = Vec::new();
    for body_offset in [0., 2.] {
        let sash = bounds(&mut visual, SASH_LEFT);
        let from = point(sash.center().x + px(body_offset), sash.center().y);
        assert!(sash.contains(&from) && bounds(&mut visual, "occluding-body").contains(&from));
        let before = state(&mut visual, SideBar::Left).width_rems;
        drag(&mut visual, from, point(from.x + px(32.), from.y));
        app.draw(cx);
        widths.push(state(&mut visual, SideBar::Left).width_rems - before);
    }
    assert_eq!(
        widths,
        [2., 2.],
        "the center and the body-side half both take presses"
    );
}
