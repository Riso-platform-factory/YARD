#![cfg(feature = "dev")]

//! Application startup, persistence, and restore tests for `window-options` (#68), part C
//! (full screen through `window.json`, `session.json`, and `reopen`).
//!
//! Assumed `yard_shell` seams:
//! - `yard_shell::ToggleFullScreen` (`gpui::Action` named `"yard::ToggleFullScreen"`);
//! - `yard_shell::simulate_x11_fullscreen_bounds(window: &mut Window, bounds: Bounds<Pixels>, cx: &mut App)`
//!   reporting ordinary `WindowBounds::Windowed(bounds)` while `window.is_fullscreen()` is `true`.

#[allow(dead_code)]
#[path = "support/window_sizes.rs"]
mod support;

use futures::FutureExt as _;
use gpui::{AnyWindowHandle, DisplayId, TestAppContext, VisualTestContext, WindowBounds};
use std::{cell::RefCell, fs, rc::Rc, time::Duration};
use support::{Fixture, application, dimensions, rect, save_window};
use yard_app::WindowDefaults;
use yard_shell::{
    LastWindowPolicy, ToggleFullScreen, WindowOptions, simulate_x11_fullscreen_bounds,
};

type Placement = (Option<WindowBounds>, Option<DisplayId>);

fn observe_placements(cx: &mut gpui::App) -> Rc<RefCell<Vec<Placement>>> {
    let observed = Rc::new(RefCell::new(Vec::new()));
    let captured = observed.clone();
    yard_app::dev::observe_window_creation(cx, move |options| {
        captured
            .borrow_mut()
            .push((options.window_bounds, options.display_id));
    });
    observed
}

fn is_fullscreen(cx: &mut TestAppContext, window: AnyWindowHandle) -> bool {
    window
        .update(cx, |_, window, _| window.is_fullscreen())
        .unwrap()
}

fn window_size(cx: &mut TestAppContext, window: AnyWindowHandle) -> gpui::Size<gpui::Pixels> {
    window
        .update(cx, |_, window, _| window.bounds().size)
        .unwrap()
}

#[gpui::test]
fn session_and_window_files_restore_fullscreen_with_last_normal_size_and_exit_returns_to_it(
    root: &mut TestAppContext,
) {
    const PRIVATE_TITLE: &str = "/private/yard-app/fullscreen-window-Z4P9";

    let fixture = Fixture::new();
    let mut first_run = root.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(800., 600.)),
        min_size: None,
    });

    let (extension, first_window, saved_display_uuid) = first_run.update(|cx| {
        let extension = fixture.init(cx, app);
        let display_uuid = cx.primary_display().unwrap().uuid().unwrap().to_string();
        yard_app::dev::install_options_opener(cx, app, &fixture.paths);
        yard_app::open_initial_windows(cx, app, &fixture.paths);
        (extension, cx.windows()[0], display_uuid)
    });
    first_run.run_until_parked();

    // Resize the main window while windowed to 860 x 630, and open a second window at 720 x 510
    // with a private title.
    first_run.simulate_window_resize(first_window, dimensions(860., 630.));
    let pending = first_run.update(|cx| {
        extension
            .open_window(
                cx,
                WindowOptions {
                    initial_size: Some(dimensions(720., 510.)),
                    min_size: None,
                    title: Some(PRIVATE_TITLE.into()),
                    always_on_top: None,
                },
            )
            .unwrap()
    });
    first_run.run_until_parked();
    let second_window = pending
        .now_or_never()
        .expect("second window opened")
        .unwrap();
    assert_ne!(first_window, second_window);

    let normal_origin = first_window
        .update(&mut first_run, |_, window, _| {
            window.activate_window();
            window.bounds().origin
        })
        .unwrap();
    let expected_normal = gpui::Bounds::new(normal_origin, dimensions(860., 630.));

    // Enter full screen on `first_window`, simulate X11's ordinary 1920 x 1080 bounds while
    // full screen, and quit so both `window.json` and `session.json` flush.
    first_window
        .update(&mut first_run, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    first_run.run_until_parked();
    assert!(is_fullscreen(&mut first_run, first_window));
    assert!(!is_fullscreen(&mut first_run, second_window));

    first_window
        .update(&mut first_run, |_, window, cx| {
            simulate_x11_fullscreen_bounds(window, rect(0., 0., 1920., 1080.), cx);
        })
        .unwrap();
    first_run.run_until_parked();
    first_run.quit();
    first_run.run_until_parked();

    let window_text = fs::read_to_string(fixture.paths.window_file()).unwrap();
    let session_text = fs::read_to_string(fixture.paths.session_file()).unwrap();
    assert!(!window_text.contains(PRIVATE_TITLE));
    assert!(!session_text.contains(PRIVATE_TITLE));

    let window_json: serde_json::Value = serde_json::from_str(&window_text).unwrap();
    assert_eq!(window_json["bounds"]["state"], "fullscreen");
    assert_eq!(window_json["bounds"]["width"], 860.);
    assert_eq!(window_json["bounds"]["height"], 630.);

    let session_json: serde_json::Value = serde_json::from_str(&session_text).unwrap();
    assert_eq!(session_json["windows"][0]["bounds"]["state"], "fullscreen");
    assert_eq!(session_json["windows"][0]["bounds"]["width"], 860.);
    assert_eq!(session_json["windows"][0]["bounds"]["height"], 630.);
    assert_eq!(session_json["windows"][1]["bounds"]["state"], "windowed");
    assert_eq!(session_json["windows"][1]["bounds"]["width"], 720.);
    assert_eq!(session_json["windows"][1]["bounds"]["height"], 510.);

    // Next start #1: restore through `session.json` on the same display UUID.
    // GPUI's `new_app()` allocates a fresh `TestDisplay` with a random UUID, so align the
    // persisted files to this run's display UUID to keep the same monitor across the restart.
    let mut from_session = root.new_app();
    let (observed_session, primary_id) = from_session.update(|cx| {
        fixture.init(cx, app);
        let observed = observe_placements(cx);
        let primary_display = cx.primary_display().unwrap();
        let primary = primary_display.id();
        let restart_display_uuid = primary_display.uuid().unwrap().to_string();
        fs::write(
            fixture.paths.window_file(),
            window_text.replace(&saved_display_uuid, &restart_display_uuid),
        )
        .unwrap();
        fs::write(
            fixture.paths.session_file(),
            session_text.replace(&saved_display_uuid, &restart_display_uuid),
        )
        .unwrap();
        yard_app::open_initial_windows(cx, app, &fixture.paths);
        (observed, primary)
    });
    from_session.run_until_parked();
    let restored_windows = from_session.windows();
    assert_eq!(restored_windows.len(), 2);
    assert_eq!(
        observed_session.borrow()[0],
        (
            Some(WindowBounds::Fullscreen(expected_normal)),
            Some(primary_id),
        )
    );
    assert!(is_fullscreen(&mut from_session, restored_windows[0]));
    assert!(!is_fullscreen(&mut from_session, restored_windows[1]));

    // Simulate X11 fullscreen geometry on the restored fullscreen window: re-saving keeps
    // `fullscreen` with 860 x 630, and leaving full screen returns to 860 x 630.
    restored_windows[0]
        .update(&mut from_session, |_, window, cx| {
            window.activate_window();
            simulate_x11_fullscreen_bounds(window, rect(0., 0., 1920., 1080.), cx);
        })
        .unwrap();
    from_session.run_until_parked();
    from_session
        .executor()
        .advance_clock(Duration::from_millis(200));
    from_session.run_until_parked();

    let resaved_window: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(fixture.paths.window_file()).unwrap()).unwrap();
    assert_eq!(resaved_window["bounds"]["state"], "fullscreen");
    assert_eq!(resaved_window["bounds"]["width"], 860.);
    assert_eq!(resaved_window["bounds"]["height"], 630.);

    restored_windows[0]
        .update(&mut from_session, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    from_session.run_until_parked();
    assert!(!is_fullscreen(&mut from_session, restored_windows[0]));
    assert_eq!(
        window_size(&mut from_session, restored_windows[0]),
        dimensions(860., 630.)
    );

    // Next start #2: restore through `window.json` alone (no `session.json`), including growing
    // an undersized saved normal size to a configured minimum while staying full screen.
    let window_only = Fixture::new();
    let mut from_window_file = root.new_app();
    let constrained_app = application().window_defaults(WindowDefaults {
        initial_size: None,
        min_size: Some(dimensions(760., 540.)),
    });
    let observed_window = from_window_file.update(|cx| {
        window_only.init(cx, constrained_app);
        let display = cx.primary_display().unwrap().uuid().unwrap().to_string();
        save_window(
            &window_only.paths.window_file(),
            &display,
            serde_json::json!({
                "state": "fullscreen",
                "x": 90.,
                "y": 50.,
                "width": 640.,
                "height": 480.,
            }),
        );
        let observed = observe_placements(cx);
        yard_app::open_initial_windows(cx, constrained_app, &window_only.paths);
        observed
    });
    from_window_file.run_until_parked();
    let [restored_single] = from_window_file
        .windows()
        .try_into()
        .expect("one window restored from window.json");
    assert_eq!(
        observed_window.borrow()[0].0,
        Some(WindowBounds::Fullscreen(rect(90., 50., 760., 540.)))
    );
    assert!(is_fullscreen(&mut from_window_file, restored_single));

    restored_single
        .update(&mut from_window_file, |_, window, cx| {
            window.activate_window();
            simulate_x11_fullscreen_bounds(window, rect(0., 0., 1920., 1080.), cx);
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    from_window_file.run_until_parked();
    assert!(!is_fullscreen(&mut from_window_file, restored_single));
    assert_eq!(
        window_size(&mut from_window_file, restored_single),
        dimensions(760., 540.)
    );
}

#[gpui::test]
fn closing_last_fullscreen_window_under_keep_alive_reopens_fullscreen_with_normal_size(
    root: &mut TestAppContext,
) {
    let fixture = Fixture::new();
    let mut cx = root.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(840., 610.)),
        min_size: None,
    });

    let window = cx.update(|cx| {
        fixture.init(cx, app);
        yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive);
        yard_app::open_initial_windows(cx, app, &fixture.paths);
        cx.windows()[0]
    });
    cx.run_until_parked();

    window
        .update(&mut cx, |_, window, cx| {
            window.activate_window();
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
            simulate_x11_fullscreen_bounds(window, rect(0., 0., 1920., 1080.), cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(is_fullscreen(&mut cx, window));

    let mut visual = VisualTestContext::from_window(window, &cx);
    assert!(!visual.simulate_close());
    visual.run_until_parked();
    assert!(cx.windows().is_empty());

    let observed = cx.update(|cx| {
        let kept = yard_shell::kept_session_window(cx).expect("last fullscreen window was kept");
        assert!(
            matches!(kept.bounds, Some(WindowBounds::Fullscreen(bounds)) if bounds.size == dimensions(840., 610.)),
            "expected kept fullscreen bounds with 840 x 610 normal size, got {:?}",
            kept.bounds
        );
        let observed = observe_placements(cx);
        yard_shell::reopen(cx);
        observed
    });
    cx.run_until_parked();

    let [reopened] = cx.windows().try_into().expect("kept window reopened");
    assert!(matches!(
        observed.borrow()[0].0,
        Some(WindowBounds::Fullscreen(bounds)) if bounds.size == dimensions(840., 610.)
    ));
    assert!(is_fullscreen(&mut cx, reopened));

    reopened
        .update(&mut cx, |_, window, cx| {
            window.activate_window();
            simulate_x11_fullscreen_bounds(window, rect(0., 0., 1920., 1080.), cx);
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!is_fullscreen(&mut cx, reopened));
    assert_eq!(window_size(&mut cx, reopened), dimensions(840., 610.));
}
