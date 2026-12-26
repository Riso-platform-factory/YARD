use gpui::{Bounds, Pixels, point, px, size};
use yard_app::{
    X11Screen, x11_monitor_work_area, x11_screen_work_area, x11_session, x11_work_area_bounds,
};

#[allow(dead_code)]
#[path = "support/window_sizes.rs"]
mod support;

type Rect = Bounds<Pixels>;

fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
}

#[test]
fn x11_session_matches_gpui_nonempty_environment_selection() {
    for (wayland, display, expected) in [
        (Some(""), Some(":0"), true),
        (None, Some(":0"), true),
        (Some("wayland-0"), Some(":0"), false),
        (Some("wayland-0"), None, false),
        (Some("wayland-0"), Some(""), false),
        (None, None, false),
        (Some(""), None, false),
        (None, Some(""), false),
        (Some(""), Some(""), false),
    ] {
        assert_eq!(
            x11_session(wayland, display),
            expected,
            "GPUI selection for WAYLAND_DISPLAY={wayland:?}, DISPLAY={display:?}"
        );
    }
}

// Bounds, monitors and EWMH properties are physical root coordinates;
// the query position and returned work area are logical pixels.
fn x11_screens() -> [X11Screen; 2] {
    [
        X11Screen {
            root: 0x100,
            screen_number: 0,
            scale: 1.5,
            bounds: rect(0., 0., 3840., 1080.),
            monitors: vec![rect(0., 0., 1920., 1080.), rect(1920., 0., 1920., 1080.)],
            work_area: Some([0, 45, 3840, 1035]),
        },
        X11Screen {
            root: 0x200,
            screen_number: 1,
            scale: 1.,
            bounds: rect(0., 0., 2560., 1440.),
            monitors: vec![rect(0., 0., 2560., 1440.)],
            work_area: Some([0, 32, 2560, 1408]),
        },
    ]
}

#[test]
fn saved_x11_display_uses_its_screen_monitors_work_area_and_scale() {
    let screens = x11_screens();
    // Pinned GPUI X11Display::id() exposes screen_number, not root.
    // Both roots contain this position, so geometry cannot identify the screen.
    let position = point(px(100.), px(100.));
    assert_eq!(
        x11_screen_work_area(&screens, 1, position),
        (rect(0., 32., 2560., 1408.), 1.),
        "saved screen 1 must keep its 2560-wide monitor and its own scale"
    );
    assert_eq!(
        x11_screen_work_area(&screens, 0, position),
        (rect(0., 30., 1280., 690.), 1.5),
        "the 1280-wide logical monitor belongs only to default screen 0"
    );
}

#[test]
fn selected_x11_screen_scales_its_own_geometry_independently_of_list_order() {
    let mut screens = x11_screens();
    screens[1].scale = 2.;
    screens.reverse();
    assert_eq!(
        x11_screen_work_area(&screens, 1, point(px(100.), px(100.))),
        (rect(0., 16., 1280., 704.), 2.),
        "the selected screen number must choose both geometry and scale"
    );
}

// Pure EWMH geometry seam: physical root coordinates in, logical display
// bounds out. Missing, disjoint or invalid properties use display bounds.
#[test]
fn desktop_work_area_intersects_selected_display_and_scales_root_coordinates() {
    let display = rect(-960., 0., 960., 540.);
    assert_eq!(
        x11_work_area_bounds(display, Some([-1920, 48, 3840, 1032]), 2.),
        rect(-960., 24., 960., 516.)
    );
}

#[test]
fn missing_disjoint_and_empty_work_areas_fall_back_to_selected_display() {
    let display = rect(1920., 0., 1920., 1080.);
    for area in [None, Some([0, 0, 1920, 1080]), Some([1920, 24, 0, 1000])] {
        assert_eq!(x11_work_area_bounds(display, area, 1.), display);
    }
}

#[test]
fn spanning_x_screen_selects_the_monitor_containing_the_requested_or_active_position() {
    let monitors = [rect(0., 0., 1920., 1080.), rect(1920., 0., 1920., 1080.)];
    let screen = rect(0., 0., 3840., 1080.);
    let work_area = x11_work_area_bounds(screen, Some([0, 24, 3840, 1056]), 1.);
    for (x, expected) in [
        (1800., rect(0., 24., 1920., 1056.)),
        (1920., rect(1920., 24., 1920., 1056.)),
        (3000., rect(1920., 24., 1920., 1056.)),
    ] {
        assert_eq!(
            x11_monitor_work_area(&monitors, work_area, point(px(x), px(540.))),
            expected,
            "the 3840-wide X screen must not be treated as one monitor at x={x}"
        );
    }
}

#[gpui::test]
fn seam_centered_and_oversized_windows_stay_inside_the_selected_monitor(
    cx: &mut gpui::TestAppContext,
) {
    let monitors = [rect(0., 0., 1920., 1080.), rect(1920., 0., 1920., 1080.)];
    let work_area = rect(0., 24., 3840., 1056.);
    for (requested, expected) in [
        (rect(1800., 100., 240., 400.), rect(1680., 100., 240., 400.)),
        (rect(100., 100., 3000., 1200.), rect(0., 24., 1920., 1056.)),
        (
            rect(2000., 100., 3000., 1200.),
            rect(1920., 24., 1920., 1056.),
        ),
    ] {
        let mut app_cx = cx.new_app();
        let area = x11_monitor_work_area(&monitors, work_area, requested.origin);
        let app = support::application().window_defaults(yard_app::WindowDefaults {
            initial_size: Some(requested.size),
            min_size: Some(size(px(100.), px(100.))),
        });
        let pending = app_cx.update(|cx| {
            yard_ui::init(cx);
            yard_app::override_visible_area(cx, area);
            yard_app::open_window(cx, app, None, Some(gpui::WindowBounds::Windowed(requested)))
        });
        app_cx.run_until_parked();
        let window = futures::FutureExt::now_or_never(pending).expect("window open completed");
        assert_eq!(support::bounds(&mut app_cx, window), expected);
    }
}

#[gpui::test]
fn initial_window_size_minimum_and_origin_are_clamped_to_the_desktop_work_area(
    cx: &mut gpui::TestAppContext,
) {
    let mut cx = cx.new_app();
    let display = rect(-960., 0., 960., 540.);
    let area = x11_work_area_bounds(display, Some([-1920, 48, 3840, 1032]), 2.);
    let app = support::application().window_defaults(yard_app::WindowDefaults {
        initial_size: Some(size(px(2000.), px(1200.))),
        min_size: Some(size(px(1500.), px(1000.))),
    });
    let pending = cx.update(|cx| {
        yard_ui::init(cx);
        yard_app::override_visible_area(cx, area);
        yard_app::open_window(
            cx,
            app,
            None,
            Some(gpui::WindowBounds::Windowed(rect(
                -2000., -100., 2000., 1200.,
            ))),
        )
    });
    cx.run_until_parked();
    let window = futures::FutureExt::now_or_never(pending).expect("window open completed");
    assert_eq!(support::bounds(&mut cx, window), area);
}
