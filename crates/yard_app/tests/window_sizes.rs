#[path = "support/window_sizes.rs"]
mod support;

use futures::FutureExt as _;
use gpui::{AppContext, DisplayId, TestAppContext, VisualTestContext, WindowBounds, point, px};
use serde_json::json;
use std::{cell::RefCell, rc::Rc};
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

#[gpui::test]
fn disconnected_saved_display_falls_back_to_centered_application_size(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let mut cx = cx.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(800., 600.)),
        min_size: None,
    });
    let disconnected = DisplayId::from(23);
    cx.simulate_display_added(disconnected, None);
    let uuid = cx.update(|cx| cx.find_display(disconnected).unwrap().uuid().unwrap());
    let file = fixture.paths.window_file();
    save_window(&file, &uuid.to_string(), saved_rect(40., 55., 950., 720.));
    cx.simulate_display_removed(disconnected);

    let (pending, visible) = cx.update(|cx| {
        fixture.init(cx, app);
        assert!(cx.find_display(disconnected).is_none());
        let visible = cx.primary_display().unwrap().visible_bounds();
        (open_window(cx, app, Some(file), None), visible)
    });
    cx.run_until_parked();
    let window = pending.now_or_never().expect("window open completed");
    let actual = bounds(&mut cx, window);
    assert_eq!(actual.size, dimensions(800., 600.));
    assert_eq!(actual.center(), visible.center());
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
