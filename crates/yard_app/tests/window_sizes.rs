#[path = "support/window_sizes.rs"]
mod support;

use futures::FutureExt as _;
use gpui::{AppContext, DisplayId, TestAppContext, VisualTestContext, WindowBounds, point, px};
use serde_json::json;
use std::{cell::RefCell, fs, rc::Rc, time::Duration};
use support::{
    Fixture, application, bounds, dimensions, rect, save_window, saved_rect, write_json,
};
use yard_app::{WindowDefaults, open_window};
use yard_shell::{WindowOpenError, WindowOptions};

type Placement = (Option<WindowBounds>, Option<DisplayId>);

fn observe_placements(cx: &mut gpui::App) -> Rc<RefCell<Vec<Placement>>> {
    let observed = Rc::new(RefCell::new(Vec::new()));
    let captured = observed.clone();
    yard_app::observe_window_creation(cx, move |options| {
        captured
            .borrow_mut()
            .push((options.window_bounds, options.display_id));
    });
    observed
}

#[gpui::test]
fn plain_startup_installs_the_extension_opener(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let cx = cx.new_app();
    let extension = cx.update(|cx| {
        let app = application();
        let extension = fixture.init(cx, app);
        yard_app::open_initial_windows(cx, app, &fixture.paths);
        extension
    });
    // Wait until the initial window task resolves.
    cx.run_until_parked();
    let initial = cx.windows();
    assert_eq!(initial.len(), 1);
    let pending = cx.update(|cx| {
        let pending = extension.open_window(cx, WindowOptions::default()).unwrap();
        assert_eq!(cx.windows(), initial);
        pending
    });
    cx.run_until_parked();
    let opened = pending.now_or_never().expect("opening completed").unwrap();
    let windows = cx.windows();
    assert_eq!(windows.len(), 2);
    assert!(windows.contains(&opened));
}

#[gpui::test]
fn explicit_bounds_win_over_saved_bounds_and_application_size(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let mut cx = cx.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(700., 500.)),
        min_size: None,
    });
    let explicit = rect(80., 100., 800., 600.);
    let pending = cx.update(|cx| {
        fixture.init(cx, app);
        let display = cx.primary_display().unwrap().uuid().unwrap().to_string();
        let file = fixture.paths.window_file();
        save_window(&file, &display, saved_rect(120., 130., 900., 650.));
        open_window(cx, app, Some(file), Some(WindowBounds::Windowed(explicit)))
    });
    cx.run_until_parked();
    let window = pending.now_or_never().expect("window open completed");
    assert_eq!(bounds(&mut cx, window), explicit);
}

#[gpui::test]
fn opening_the_first_window_through_an_extension_prefers_saved_bounds(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let mut cx = cx.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(700., 500.)),
        min_size: None,
    });
    let pending = cx.update(|cx| {
        let extension = fixture.init(cx, app);
        let display = cx.primary_display().unwrap().uuid().unwrap().to_string();
        save_window(
            &fixture.paths.window_file(),
            &display,
            saved_rect(120., 130., 900., 650.),
        );
        extension
            .open_window(
                cx,
                WindowOptions {
                    initial_size: Some(dimensions(850., 550.)),
                    min_size: None,
                    title: None,
                    always_on_top: None,
                },
            )
            .unwrap()
    });
    cx.run_until_parked();
    let window = pending.now_or_never().expect("opening completed").unwrap();
    assert_eq!(cx.windows(), [window]);
    assert_eq!(bounds(&mut cx, window), rect(120., 130., 900., 650.));
}

#[gpui::test]
fn first_configured_window_centers_and_extension_window_cascades_with_its_override(
    cx: &mut TestAppContext,
) {
    let fixture = Fixture::new();
    let mut cx = cx.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(800., 600.)),
        min_size: Some(dimensions(750., 500.)),
    });
    let passed_minima = Rc::new(RefCell::new(Vec::new()));
    let (extension, first_task, visible) = cx.update(|cx| {
        let extension = fixture.init(cx, app);
        let observed = passed_minima.clone();
        yard_app::observe_window_creation(cx, move |options: &gpui::WindowOptions| {
            observed.borrow_mut().push(options.window_min_size);
        });
        let visible = cx.primary_display().unwrap().visible_bounds();
        (extension, open_window(cx, app, None, None), visible)
    });
    cx.run_until_parked();
    let first = first_task.now_or_never().expect("window open completed");
    let centered = bounds(&mut cx, first);
    assert_eq!(centered.size, dimensions(800., 600.));
    assert_eq!(centered.center(), visible.center());

    // Start from inside the active window's update, like an extension action.
    let pending = first
        .update(&mut cx, |_, _, cx| {
            extension
                .open_window(
                    cx,
                    WindowOptions {
                        initial_size: Some(dimensions(560., 420.)),
                        min_size: Some(dimensions(600., 380.)),
                        title: None,
                        always_on_top: None,
                    },
                )
                .unwrap()
        })
        .unwrap();
    cx.run_until_parked();
    let windows = cx.windows();
    assert_eq!(windows.len(), 2);
    let second = pending.now_or_never().expect("opening completed").unwrap();
    assert_ne!(first, second);
    assert!(windows.contains(&second));
    let cascaded = bounds(&mut cx, second);
    assert_eq!(cascaded.origin, centered.origin + point(px(25.), px(25.)));
    assert_eq!(cascaded.size, dimensions(600., 420.));
    assert_eq!(
        *passed_minima.borrow(),
        [Some(dimensions(750., 500.)), Some(dimensions(600., 380.))]
    );
}

#[gpui::test]
fn invalid_initial_sizes_and_minima_return_a_typed_error_without_opening(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let cx = cx.new_app();
    cx.update(|cx| {
        let app = application();
        let extension = fixture.init(cx, app);
        for bad in [0., -1., f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for size in [dimensions(bad, 500.), dimensions(500., bad)] {
                for (initial_size, min_size) in [(Some(size), None), (None, Some(size))] {
                    let options = WindowOptions {
                        initial_size,
                        min_size,
                        title: None,
                        always_on_top: None,
                    };
                    assert!(matches!(
                        extension.open_window(cx, options),
                        Err(WindowOpenError::InvalidSize { .. })
                    ));
                }
            }
        }
    });
    cx.run_until_parked();
    assert!(cx.windows().is_empty());
}

#[gpui::test]
fn invalid_saved_size_is_ignored(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let mut cx = cx.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(800., 600.)),
        min_size: None,
    });
    let pending = cx.update(|cx| {
        fixture.init(cx, app);
        let display = cx.primary_display().unwrap().uuid().unwrap().to_string();
        let file = fixture.paths.window_file();
        save_window(&file, &display, saved_rect(120., 130., 0., 650.));
        open_window(cx, app, Some(file), None)
    });
    cx.run_until_parked();
    let window = pending.now_or_never().expect("window open completed");
    assert_eq!(bounds(&mut cx, window).size, dimensions(800., 600.));
}

#[gpui::test]
fn oversized_initial_size_fits_the_visible_area(cx: &mut TestAppContext) {
    let mut cx = cx.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(5000., 4000.)),
        min_size: None,
    });
    let (pending, visible) = cx.update(|cx| {
        yard_ui::init(cx);
        let visible = cx.primary_display().unwrap().visible_bounds();
        (open_window(cx, app, None, None), visible)
    });
    cx.run_until_parked();
    let window = pending.now_or_never().expect("window open completed");
    assert_eq!(bounds(&mut cx, window), visible);
}

#[gpui::test]
fn a_window_can_fill_a_fractional_work_area_without_inverting_the_clamp(cx: &mut TestAppContext) {
    // On a 125% display the work area starts at physical pixel 41 and spans 1080 pixels.
    let visible = rect(41. / 1.25, 0., 1080. / 1.25, 900.);
    let mut cx = cx.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(600., 500.)),
        min_size: Some(dimensions(900., 300.)),
    });
    let pending = cx.update(|cx| {
        yard_ui::init(cx);
        yard_app::override_visible_area(cx, visible);
        open_window(cx, app, None, None)
    });
    cx.run_until_parked();
    let window = pending.now_or_never().expect("window open completed");
    let actual = bounds(&mut cx, window);
    assert_eq!(actual.origin.x, visible.origin.x);
    assert_eq!(actual.size.width, visible.size.width);
    assert!(actual.origin.y >= visible.origin.y);
    assert!(actual.right() <= visible.right());
    assert!(actual.bottom() <= visible.bottom());
}

#[gpui::test]
fn session_restore_grows_small_bounds_and_keeps_the_window_reachable(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let mut cx = cx.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(850., 650.)),
        min_size: Some(dimensions(640., 480.)),
    });
    let visible = cx.update(|cx| {
        fixture.init(cx, app);
        let display = cx.primary_display().unwrap();
        let visible = display.visible_bounds();
        write_json(
            &fixture.paths.session_file(),
            json!({
                "version": 1,
                "windows": [{
                    "display": display.uuid().unwrap().to_string(),
                    "bounds": saved_rect(1830., 1000., 80., 60.),
                    "layout": "yard.default",
                    "layers": {"yard.default": []}
                }]
            }),
        );
        yard_app::open_initial_windows(cx, app, &fixture.paths);
        visible
    });
    cx.run_until_parked();
    let window = cx.windows()[0];
    let restored = bounds(&mut cx, window);
    assert_eq!(restored.size, dimensions(640., 480.));
    assert!(visible.contains(&restored.origin), "{restored:?}");
    assert!(restored.right() <= visible.right(), "{restored:?}");
    assert!(restored.bottom() <= visible.bottom(), "{restored:?}");
}

fn gone_display_uuid(cx: &TestAppContext, id: DisplayId) -> String {
    cx.simulate_display_added(id, None);
    let uuid = cx
        .update(|cx| cx.find_display(id).unwrap().uuid().unwrap())
        .to_string();
    cx.simulate_display_removed(id);
    assert!(cx.update(|cx| cx.find_display(id).is_none()));
    uuid
}

fn saved_state_rect(state: &str, x: f32, y: f32, width: f32, height: f32) -> serde_json::Value {
    json!({"state": state, "x": x, "y": y, "width": width, "height": height})
}

fn save_session_window(
    paths: &yard_paths::Paths,
    display: Option<&str>,
    bounds: serde_json::Value,
) {
    write_json(
        &paths.session_file(),
        json!({
            "version": 1,
            "windows": [{
                "display": display,
                "bounds": bounds,
                "layout": "yard.default",
                "layers": {"yard.default": []}
            }]
        }),
    );
}

#[derive(Clone, Copy, Debug)]
enum SavedSource {
    SessionGone,
    WindowFileGone,
    SessionNone,
}

#[gpui::test]
fn disconnected_saved_display_keeps_its_saved_size_on_the_primary_display(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let mut cx = cx.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(800., 600.)),
        min_size: None,
    });
    let uuid = gone_display_uuid(&cx, DisplayId::from(23));
    let file = fixture.paths.window_file();
    save_window(&file, &uuid, saved_rect(40., 55., 950., 720.));

    let (observed, pending, visible) = cx.update(|cx| {
        fixture.init(cx, app);
        let observed = observe_placements(cx);
        let visible = cx.primary_display().unwrap().visible_bounds();
        (observed, open_window(cx, app, Some(file), None), visible)
    });
    cx.run_until_parked();
    let window = pending.now_or_never().expect("window open completed");
    let expected = rect(40., 55., 950., 720.);
    let actual = bounds(&mut cx, window);
    assert_eq!(actual, expected);
    assert!(visible.contains(&actual.origin), "{actual:?}");
    assert!(actual.right() <= visible.right(), "{actual:?}");
    assert!(actual.bottom() <= visible.bottom(), "{actual:?}");
    assert_eq!(
        *observed.borrow(),
        [(Some(WindowBounds::Windowed(expected)), None)]
    );
}

#[gpui::test]
fn lost_or_missing_saved_display_fits_onto_primary_visible_area(cx: &mut TestAppContext) {
    for source in [
        SavedSource::SessionGone,
        SavedSource::WindowFileGone,
        SavedSource::SessionNone,
    ] {
        let cx = cx.new_app();
        let gone_uuid = gone_display_uuid(&cx, DisplayId::from(23));
        let visible = cx.update(|cx| cx.primary_display().unwrap().visible_bounds());
        let vx = f32::from(visible.origin.x);
        let vy = f32::from(visible.origin.y);
        let vw = f32::from(visible.size.width);
        let vh = f32::from(visible.size.height);

        for (label, saved, expected) in [
            (
                "inside",
                rect(vx + 40., vy + 55., 950., 720.),
                rect(vx + 40., vy + 55., 950., 720.),
            ),
            (
                "right",
                rect(vx + vw - 200., vy + 55., 950., 720.),
                rect(vx + vw - 950., vy + 55., 950., 720.),
            ),
            (
                "negative-origin",
                rect(vx - 140., vy - 60., 950., 720.),
                rect(vx, vy, 950., 720.),
            ),
            (
                "oversized",
                rect(vx - 50., vy - 30., vw + 400., vh + 300.),
                visible,
            ),
        ] {
            let fixture = Fixture::new();
            let mut app_cx = cx.new_app();
            let app = application();
            let saved_json = saved_rect(
                saved.origin.x.into(),
                saved.origin.y.into(),
                saved.size.width.into(),
                saved.size.height.into(),
            );
            let observed = app_cx.update(|cx| {
                fixture.init(cx, app);
                observe_placements(cx)
            });
            let opened = match source {
                SavedSource::SessionGone => {
                    save_session_window(&fixture.paths, Some(&gone_uuid), saved_json);
                    app_cx.update(|cx| yard_app::open_initial_windows(cx, app, &fixture.paths));
                    app_cx.run_until_parked();
                    app_cx.windows()[0]
                }
                SavedSource::SessionNone => {
                    save_session_window(&fixture.paths, None, saved_json);
                    app_cx.update(|cx| yard_app::open_initial_windows(cx, app, &fixture.paths));
                    app_cx.run_until_parked();
                    app_cx.windows()[0]
                }
                SavedSource::WindowFileGone => {
                    let file = fixture.paths.window_file();
                    save_window(&file, &gone_uuid, saved_json);
                    let pending = app_cx.update(|cx| open_window(cx, app, Some(file), None));
                    app_cx.run_until_parked();
                    pending.now_or_never().expect("window open completed")
                }
            };
            let actual = bounds(&mut app_cx, opened);
            assert_eq!(actual, expected, "{source:?} {label}");
            assert!(
                visible.contains(&actual.origin),
                "{source:?} {label}: {actual:?}"
            );
            assert!(
                actual.right() <= visible.right() && actual.bottom() <= visible.bottom(),
                "{source:?} {label}: {actual:?}"
            );
            assert_eq!(
                *observed.borrow(),
                [(Some(WindowBounds::Windowed(expected)), None)],
                "{source:?} {label}"
            );
        }
    }
}

#[gpui::test]
fn lost_or_missing_display_preserves_fullscreen_with_fitted_rectangle(cx: &mut TestAppContext) {
    for source in [
        SavedSource::SessionGone,
        SavedSource::WindowFileGone,
        SavedSource::SessionNone,
    ] {
        let fixture = Fixture::new();
        let cx = cx.new_app();
        let gone_uuid = gone_display_uuid(&cx, DisplayId::from(23));
        let visible = cx.update(|cx| cx.primary_display().unwrap().visible_bounds());
        let vx = f32::from(visible.origin.x);
        let vy = f32::from(visible.origin.y);
        let vw = f32::from(visible.size.width);
        let saved_json = saved_state_rect("fullscreen", vx + vw - 100., vy - 40., 950., 720.);
        let expected_bounds = WindowBounds::Fullscreen(rect(vx + vw - 950., vy, 950., 720.));
        let app = application();
        let observed = cx.update(|cx| {
            fixture.init(cx, app);
            observe_placements(cx)
        });
        match source {
            SavedSource::SessionGone => {
                save_session_window(&fixture.paths, Some(&gone_uuid), saved_json);
                cx.update(|cx| yard_app::open_initial_windows(cx, app, &fixture.paths));
                cx.run_until_parked();
            }
            SavedSource::SessionNone => {
                save_session_window(&fixture.paths, None, saved_json);
                cx.update(|cx| yard_app::open_initial_windows(cx, app, &fixture.paths));
                cx.run_until_parked();
            }
            SavedSource::WindowFileGone => {
                let file = fixture.paths.window_file();
                save_window(&file, &gone_uuid, saved_json);
                let pending = cx.update(|cx| open_window(cx, app, Some(file), None));
                cx.run_until_parked();
                let _ = pending.now_or_never().expect("window open completed");
            }
        }
        assert_eq!(
            *observed.borrow(),
            [(Some(expected_bounds), None)],
            "{source:?}"
        );
    }
}

#[gpui::test]
fn minimum_size_holds_when_saved_display_is_gone(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let mut cx = cx.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(800., 600.)),
        min_size: Some(dimensions(640., 480.)),
    });
    let gone_uuid = gone_display_uuid(&cx, DisplayId::from(23));
    let visible = cx.update(|cx| cx.primary_display().unwrap().visible_bounds());
    let vx = f32::from(visible.origin.x);
    let vy = f32::from(visible.origin.y);
    let vw = f32::from(visible.size.width);
    let vh = f32::from(visible.size.height);
    let file = fixture.paths.window_file();
    save_window(
        &file,
        &gone_uuid,
        saved_rect(vx + vw - 100., vy + vh - 80., 300., 200.),
    );

    let (observed, pending) = cx.update(|cx| {
        fixture.init(cx, app);
        let observed = observe_placements(cx);
        (observed, open_window(cx, app, Some(file), None))
    });
    cx.run_until_parked();
    let window = pending.now_or_never().expect("window open completed");
    let expected = rect(vx + vw - 640., vy + vh - 480., 640., 480.);
    assert_eq!(bounds(&mut cx, window), expected);
    assert_eq!(
        *observed.borrow(),
        [(Some(WindowBounds::Windowed(expected)), None)]
    );
}

#[gpui::test]
fn kept_window_whose_display_is_removed_after_close_reopens_fitted_on_primary(
    cx: &mut TestAppContext,
) {
    let fixture = Fixture::new();
    let mut cx = cx.new_app();
    let second = DisplayId::from(23);
    cx.simulate_display_added(second, None);
    let visible = cx.update(|cx| cx.primary_display().unwrap().visible_bounds());
    let vx = f32::from(visible.origin.x);
    let vy = f32::from(visible.origin.y);
    let vw = f32::from(visible.size.width);
    let saved = rect(vx + vw - 200., vy - 40., 950., 720.);
    let expected = rect(vx + vw - 950., vy, 950., 720.);
    cx.update(|cx| {
        let app = application();
        fixture.init(cx, app);
        yard_shell::set_last_window_policy(cx, yard_shell::LastWindowPolicy::KeepAlive);
        let second_uuid = cx.find_display(second).unwrap().uuid().unwrap().to_string();
        save_window(
            &fixture.paths.window_file(),
            &second_uuid,
            saved_rect(
                saved.origin.x.into(),
                saved.origin.y.into(),
                saved.size.width.into(),
                saved.size.height.into(),
            ),
        );
        yard_app::open_initial_windows(cx, app, &fixture.paths);
    });
    cx.run_until_parked();
    let window = cx.windows()[0];
    let saved_bounds = window
        .update(&mut cx, |_, window, cx| {
            assert_eq!(window.display(cx).map(|display| display.id()), Some(second));
            window.inner_window_bounds()
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window, &cx);
    assert!(!visual.simulate_close());
    visual.run_until_parked();
    assert!(cx.windows().is_empty());

    // Remove the display only after close so the kept entry still names its UUID.
    cx.simulate_display_removed(second);
    let observed = cx.update(|cx| {
        let kept = yard_shell::kept_session_window(cx).expect("last window was kept");
        assert_eq!(kept.bounds, Some(saved_bounds));
        assert_eq!(kept.display, None);
        let observed = observe_placements(cx);
        yard_shell::reopen(cx);
        observed
    });
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
    let reopened = cx.windows()[0];
    assert_eq!(bounds(&mut cx, reopened), expected);
    assert_eq!(
        *observed.borrow(),
        [(Some(WindowBounds::Windowed(expected)), None)]
    );
}

#[gpui::test]
fn invalid_saved_size_with_gone_display_opens_at_default_size(cx: &mut TestAppContext) {
    for source in ["window.json", "session.json"] {
        let fixture = Fixture::new();
        let mut cx = cx.new_app();
        let app = application().window_defaults(WindowDefaults {
            initial_size: Some(dimensions(800., 600.)),
            min_size: None,
        });
        let gone_uuid = gone_display_uuid(&cx, DisplayId::from(23));
        let visible = cx.update(|cx| {
            fixture.init(cx, app);
            cx.primary_display().unwrap().visible_bounds()
        });
        let window = if source == "window.json" {
            let file = fixture.paths.window_file();
            save_window(&file, &gone_uuid, saved_rect(120., 130., 0., 650.));
            let pending = cx.update(|cx| open_window(cx, app, Some(file), None));
            cx.run_until_parked();
            pending.now_or_never().expect("window open completed")
        } else {
            save_session_window(
                &fixture.paths,
                Some(&gone_uuid),
                saved_rect(120., 130., 0., 650.),
            );
            cx.update(|cx| yard_app::open_initial_windows(cx, app, &fixture.paths));
            cx.run_until_parked();
            cx.windows()[0]
        };
        let actual = bounds(&mut cx, window);
        assert_eq!(actual.size, dimensions(800., 600.), "{source}");
        assert_eq!(actual.center(), visible.center(), "{source}");
    }
}

#[gpui::test]
fn session_with_one_gone_and_one_connected_display_passes_connected_unchanged(
    cx: &mut TestAppContext,
) {
    let fixture = Fixture::new();
    let cx = cx.new_app();
    let connected = DisplayId::from(23);
    cx.simulate_display_added(connected, None);
    let gone_uuid = gone_display_uuid(&cx, DisplayId::from(24));
    let visible = cx.update(|cx| cx.primary_display().unwrap().visible_bounds());
    let vx = f32::from(visible.origin.x);
    let vy = f32::from(visible.origin.y);
    let vw = f32::from(visible.size.width);
    let observed = cx.update(|cx| {
        let app = application();
        fixture.init(cx, app);
        let observed = observe_placements(cx);
        let connected_uuid = cx
            .find_display(connected)
            .unwrap()
            .uuid()
            .unwrap()
            .to_string();
        write_json(
            &fixture.paths.session_file(),
            json!({"version": 1, "windows": [
                {
                    "display": gone_uuid,
                    "bounds": saved_rect(vx + vw - 200., vy - 60., 950., 720.),
                    "layout": "yard.default",
                    "layers": {"yard.default": []}
                },
                {
                    "display": connected_uuid,
                    "bounds": saved_rect(-140., -60., 850., 640.),
                    "layout": "yard.default",
                    "layers": {"yard.default": []}
                }
            ]}),
        );
        yard_app::open_initial_windows(cx, app, &fixture.paths);
        observed
    });
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 2);
    assert_eq!(
        *observed.borrow(),
        [
            (
                Some(WindowBounds::Windowed(rect(vx + vw - 950., vy, 950., 720.))),
                None
            ),
            (
                Some(WindowBounds::Windowed(rect(-140., -60., 850., 640.))),
                Some(connected)
            ),
        ]
    );
}

#[gpui::test]
fn save_after_starting_with_gone_display_keeps_saved_size_in_session_json(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let cx = cx.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(800., 600.)),
        min_size: None,
    });
    let gone_uuid = gone_display_uuid(&cx, DisplayId::from(23));
    let visible = cx.update(|cx| cx.primary_display().unwrap().visible_bounds());
    let vx = f32::from(visible.origin.x);
    let vy = f32::from(visible.origin.y);
    save_session_window(
        &fixture.paths,
        Some(&gone_uuid),
        saved_rect(vx + 40., vy + 55., 950., 720.),
    );
    cx.update(|cx| {
        fixture.init(cx, app);
        yard_app::open_initial_windows(cx, app, &fixture.paths);
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();

    let saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(fixture.paths.session_file()).unwrap()).unwrap();
    let windows = saved["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0]["bounds"]["state"], "windowed");
    assert_eq!(windows[0]["bounds"]["width"], 950.);
    assert_eq!(windows[0]["bounds"]["height"], 720.);
}

#[gpui::test]
fn explicit_bounds_with_gone_saved_display_are_passed_on_unchanged(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let cx = cx.new_app();
    let gone_uuid = gone_display_uuid(&cx, DisplayId::from(23));
    let explicit = WindowBounds::Windowed(rect(-140., -60., 950., 720.));
    let file = fixture.paths.window_file();
    save_window(&file, &gone_uuid, saved_rect(40., 55., 700., 500.));
    let (observed, pending) = cx.update(|cx| {
        let app = application();
        fixture.init(cx, app);
        let observed = observe_placements(cx);
        (observed, open_window(cx, app, Some(file), Some(explicit)))
    });
    cx.run_until_parked();
    let _ = pending.now_or_never().expect("window open completed");
    assert_eq!(*observed.borrow(), [(Some(explicit), None)]);
}

#[gpui::test]
fn no_configuration_leaves_first_window_and_cascade_at_gpui_defaults(cx: &mut TestAppContext) {
    let mut gpui = cx.new_app();
    let mut yard = cx.new_app();
    let app = application();
    yard.update(yard_ui::init);
    for _ in 0..2 {
        let task = gpui
            .update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(|_| gpui::EmptyView)));
        let slot = Rc::new(RefCell::new(None));
        let out = slot.clone();
        gpui.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        gpui.run_until_parked();
        let raw = slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap();
        gpui.update(|cx| {
            raw.update(cx, |_, window, _| window.activate_window())
                .unwrap();
        });
        let pending = yard.update(|cx| {
            let options = yard_app::window_options(app, cx);
            assert_eq!(options.window_min_size, None);
            open_window(cx, app, None, None)
        });
        yard.run_until_parked();
        let actual = pending.now_or_never().expect("window open completed");
        assert_eq!(bounds(&mut yard, actual), bounds(&mut gpui, raw.into()));
        gpui.run_until_parked();
    }
}

#[gpui::test]
fn unconfigured_session_restore_passes_both_saved_placements_to_gpui(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let cx = cx.new_app();
    let second = DisplayId::from(23);
    cx.simulate_display_added(second, None);
    let (observed, primary) = cx.update(|cx| {
        let app = application();
        fixture.init(cx, app);
        let observed = observe_placements(cx);
        let primary = cx.primary_display().unwrap();
        let other = cx.find_display(second).unwrap();
        write_json(
            &fixture.paths.session_file(),
            json!({"version": 1, "windows": [
                {
                    "display": primary.uuid().unwrap().to_string(),
                    "bounds": saved_rect(1820., 1000., 640., 480.),
                    "layout": "yard.default",
                    "layers": {"yard.default": []}
                },
                {
                    "display": other.uuid().unwrap().to_string(),
                    "bounds": saved_rect(-140., -60., 850., 640.),
                    "layout": "yard.default",
                    "layers": {"yard.default": []}
                }
            ]}),
        );
        yard_app::open_initial_windows(cx, app, &fixture.paths);
        (observed, primary.id())
    });
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 2);
    assert_eq!(
        *observed.borrow(),
        [
            (
                Some(WindowBounds::Windowed(rect(1820., 1000., 640., 480.))),
                Some(primary)
            ),
            (
                Some(WindowBounds::Windowed(rect(-140., -60., 850., 640.))),
                Some(second)
            ),
        ]
    );
}

#[gpui::test]
fn unconfigured_open_preserves_offscreen_bounds_and_uses_the_saved_display_for_explicit_bounds(
    cx: &mut TestAppContext,
) {
    let fixture = Fixture::new();
    let cx = cx.new_app();
    let saved_id = DisplayId::from(23);
    cx.simulate_display_added(saved_id, None);
    let explicit = WindowBounds::Windowed(rect(100., 140., 850., 640.));
    let saved = rect(1800., 100., 640., 480.);
    let (observed, file) = cx.update(|cx| {
        let app = application();
        fixture.init(cx, app);
        let observed = observe_placements(cx);
        let primary = cx.primary_display().unwrap();
        assert_ne!(primary.id(), saved_id);
        assert!(primary.bounds().contains(&explicit.get_bounds().center()));
        let display = cx
            .find_display(saved_id)
            .unwrap()
            .uuid()
            .unwrap()
            .to_string();
        let file = fixture.paths.window_file();
        save_window(&file, &display, saved_rect(1800., 100., 640., 480.));
        yard_app::open_initial_windows(cx, app, &fixture.paths);
        (observed, file)
    });
    cx.run_until_parked();
    let pending = cx.update(|cx| open_window(cx, application(), Some(file), Some(explicit)));
    cx.run_until_parked();
    let _ = pending.now_or_never().expect("window open completed");
    assert_eq!(
        *observed.borrow(),
        [
            (Some(WindowBounds::Windowed(saved)), Some(saved_id)),
            (Some(explicit), Some(saved_id)),
        ]
    );
}

#[gpui::test]
fn unconfigured_reopen_keeps_bounds_with_and_without_a_recorded_display(cx: &mut TestAppContext) {
    for has_display in [true, false] {
        let fixture = Fixture::new();
        let mut cx = cx.new_app();
        let primary = cx.update(|cx| {
            let app = application();
            fixture.init(cx, app);
            yard_shell::set_last_window_policy(cx, yard_shell::LastWindowPolicy::KeepAlive);
            let display = cx.primary_display().unwrap();
            save_window(
                &fixture.paths.window_file(),
                &display.uuid().unwrap().to_string(),
                saved_rect(1780., 800., 720., 520.),
            );
            yard_app::open_initial_windows(cx, app, &fixture.paths);
            display.id()
        });
        cx.run_until_parked();
        let window = cx.windows()[0];
        let expected_display = has_display.then_some(primary);
        if !has_display {
            cx.simulate_display_removed(primary);
            // Record a new placement after removing the display, so the kept record has no UUID.
            cx.simulate_window_resize(window, dimensions(730., 530.));
            cx.run_until_parked();
        }
        let expected_bounds = window
            .update(&mut cx, |_, window, cx| {
                assert_eq!(
                    window.display(cx).map(|display| display.id()),
                    expected_display
                );
                window.inner_window_bounds()
            })
            .unwrap();
        let mut visual = VisualTestContext::from_window(window, &cx);
        assert!(!visual.simulate_close());
        visual.run_until_parked();
        assert!(cx.windows().is_empty());

        let observed = cx.update(|cx| {
            let kept = yard_shell::kept_session_window(cx).expect("last window was kept");
            assert_eq!(kept.bounds, Some(expected_bounds));
            assert_eq!(kept.display, expected_display);
            let observed = observe_placements(cx);
            yard_shell::reopen(cx);
            observed
        });
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);
        assert_eq!(
            *observed.borrow(),
            [(Some(expected_bounds), expected_display)]
        );
    }
}

#[gpui::test]
fn unconfigured_new_window_from_windowed_active_window_passes_defaults_to_gpui(
    cx: &mut TestAppContext,
) {
    let fixture = Fixture::new();
    let cx = cx.new_app();
    let app = application();
    let (observed, first_task) = cx.update(|cx| {
        fixture.init(cx, app);
        let observed = observe_placements(cx);
        (observed, open_window(cx, app, None, None))
    });
    cx.run_until_parked();
    let first = first_task.now_or_never().expect("first window opened");
    let second_task = cx.update(|cx| {
        first
            .update(cx, |_, window, _| {
                assert!(matches!(window.window_bounds(), WindowBounds::Windowed(_)));
                window.activate_window();
            })
            .unwrap();
        assert_eq!(cx.active_window(), Some(first));
        open_window(cx, app, None, None)
    });
    cx.run_until_parked();
    let _second = second_task.now_or_never().expect("second window opened");
    assert_eq!(*observed.borrow(), [(None, None), (None, None)]);
}

#[gpui::test]
fn new_window_after_resizing_active_window_uses_active_size_over_application_size(
    cx: &mut TestAppContext,
) {
    let fixture = Fixture::new();
    let mut cx = cx.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(800., 600.)),
        min_size: None,
    });
    let first_task = cx.update(|cx| {
        fixture.init(cx, app);
        open_window(cx, app, None, None)
    });
    cx.run_until_parked();
    let first = first_task.now_or_never().expect("first window opened");
    let first_origin = bounds(&mut cx, first).origin;
    cx.update(|cx| {
        first
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
    });
    cx.simulate_window_resize(first, dimensions(1024., 700.));
    cx.run_until_parked();
    assert_eq!(bounds(&mut cx, first).size, dimensions(1024., 700.));

    let second_task = cx.update(|cx| open_window(cx, app, None, None));
    cx.run_until_parked();
    let second = second_task.now_or_never().expect("second window opened");
    let second_bounds = bounds(&mut cx, second);
    assert_eq!(second_bounds.size, dimensions(1024., 700.));
    assert_eq!(second_bounds.origin, first_origin + point(px(25.), px(25.)));
}

#[gpui::test]
fn per_window_initial_size_wins_over_resized_active_window_and_application_size(
    cx: &mut TestAppContext,
) {
    let fixture = Fixture::new();
    let mut cx = cx.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(800., 600.)),
        min_size: None,
    });
    let (extension, first_task) = cx.update(|cx| {
        let extension = fixture.init(cx, app);
        (extension, open_window(cx, app, None, None))
    });
    cx.run_until_parked();
    let first = first_task.now_or_never().expect("first window opened");
    cx.update(|cx| {
        first
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
    });
    cx.simulate_window_resize(first, dimensions(1024., 700.));
    cx.run_until_parked();

    let second_task = first
        .update(&mut cx, |_, _, cx| {
            extension
                .open_window(
                    cx,
                    WindowOptions {
                        initial_size: Some(dimensions(640., 480.)),
                        min_size: None,
                        title: None,
                        always_on_top: None,
                    },
                )
                .unwrap()
        })
        .unwrap();
    cx.run_until_parked();
    let second = second_task
        .now_or_never()
        .expect("second window opened")
        .unwrap();
    assert_eq!(bounds(&mut cx, second).size, dimensions(640., 480.));
}
