//! Regression tests for YARD #229: a saved maximized window must ask the
//! platform to maximize (`zoom`) when it reopens unmaximized after activation.

#[path = "../../yard_shell/tests/support/window_state_platform.rs"]
mod platform;
#[allow(dead_code)]
#[path = "support/window_sizes.rs"]
mod support;

use gpui::{App, Bounds, Pixels, WindowBounds, point, px, size};
use platform::{PlatformConfig, WindowEvent, WindowStateControl, run_with_window_platform};
use serde_json::{Value, json};
use std::{cell::RefCell, fs, path::Path, rc::Rc};
use support::{Fixture, application, save_window};
use yard_shell::{
    DockTaskbarBackend, GlobalShortcutBackend, set_dock_taskbar_backend,
    set_global_shortcuts_backend,
};
use yard_ui::{SpellcheckBackend, set_spellcheck_backend};

fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
}

fn init_app_with_memory_backends(cx: &mut App, fixture: &Fixture) {
    set_dock_taskbar_backend(cx, DockTaskbarBackend::memory());
    set_global_shortcuts_backend(cx, GlobalShortcutBackend::memory());
    set_spellcheck_backend(cx, SpellcheckBackend::memory());
    fixture.init(cx, application());
}

fn run_startup(
    config: PlatformConfig,
    saved: Option<(&str, Bounds<Pixels>)>,
    after_open: impl FnOnce(&mut App, &WindowStateControl, &Fixture) + 'static,
) -> Vec<WindowEvent> {
    let recorded = Rc::new(RefCell::new(Vec::new()));
    let recorded_out = Rc::clone(&recorded);
    let saved_owned = saved.map(|(state, bounds)| (state.to_owned(), bounds));

    run_with_window_platform(config, move |cx, control| {
        let fixture = Fixture::new();
        init_app_with_memory_backends(cx, &fixture);
        if let Some((state, bounds)) = saved_owned {
            save_window(
                &fixture.paths.window_file(),
                &control.display_uuid(),
                json!({
                    "state": state,
                    "x": f64::from(bounds.origin.x),
                    "y": f64::from(bounds.origin.y),
                    "width": f64::from(bounds.size.width),
                    "height": f64::from(bounds.size.height),
                }),
            );
        }
        let paths = fixture.paths.clone();
        let control_for_done = control.clone();
        let recorded_for_done = Rc::clone(&recorded_out);
        let after_open = RefCell::new(Some(after_open));
        yard_app::open_initial_windows_with_completion(cx, application(), &paths, move |cx| {
            *recorded_for_done.borrow_mut() = control_for_done.events();
            if let Some(check) = after_open.borrow_mut().take() {
                check(cx, &control_for_done, &fixture);
            }
            yard_shell::prepare_to_quit(cx, |cx| cx.quit());
        });
    });

    recorded.borrow().clone()
}

fn read_saved_bounds(file: &Path) -> Value {
    let text =
        fs::read_to_string(file).unwrap_or_else(|error| panic!("read {}: {error}", file.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("parse {}: {error}", file.display()))
}

#[test]
fn saved_maximized_unmaximized_on_open_calls_zoom_once_after_activate_and_preserves_state() {
    let normal = rect(87., 64., 846., 553.);
    let saved_session_json = Rc::new(RefCell::new(None::<Value>));
    let saved_window_json = Rc::new(RefCell::new(None::<Value>));
    let session_out = Rc::clone(&saved_session_json);
    let window_out = Rc::clone(&saved_window_json);

    let fixture = Fixture::new();
    let events = Rc::new(RefCell::new(Vec::new()));
    let events_out = Rc::clone(&events);
    run_with_window_platform(
        PlatformConfig {
            honor_maximized_on_open: false,
            ..Default::default()
        },
        move |cx, control| {
            init_app_with_memory_backends(cx, &fixture);
            save_window(
                &fixture.paths.window_file(),
                &control.display_uuid(),
                json!({
                    "state": "maximized",
                    "x": 87.,
                    "y": 64.,
                    "width": 846.,
                    "height": 553.,
                }),
            );
            let control_done = control.clone();
            let events_done = Rc::clone(&events_out);
            let paths = fixture.paths.clone();
            let session_path = paths.session_file();
            let window_path = paths.window_file();
            yard_app::open_initial_windows_with_completion(cx, application(), &paths, move |cx| {
                let captured = control_done.events();
                let windows = cx.windows();
                assert_eq!(windows.len(), 1, "expected one initial window");
                let handle = windows[0];
                *events_done.borrow_mut() = captured;
                cx.spawn(async move |cx| {
                    // Trigger an active bounds update after startup settles (outside
                    // `cx.update`) so window.json is written with the post-reopen state.
                    control_done.activate_window(handle);
                    control_done.simulate_moved(handle);
                    cx.update(|cx| {
                        yard_shell::prepare_to_quit(cx, move |cx| {
                            // Read files while `fixture` is still alive.
                            let _keep_fixture = &fixture;
                            if session_path.exists() {
                                *session_out.borrow_mut() = Some(read_saved_bounds(&session_path));
                            }
                            if window_path.exists() {
                                *window_out.borrow_mut() = Some(read_saved_bounds(&window_path));
                            }
                            cx.quit();
                        });
                    });
                })
                .detach();
            });
        },
    );

    let events = events.borrow();
    assert_eq!(
        events.first(),
        Some(&WindowEvent::OpenWindow {
            window_bounds: WindowBounds::Maximized(normal),
        }),
        "open_window should receive the saved Maximized bounds; events={events:?}"
    );
    let activate_index = events
        .iter()
        .position(|event| matches!(event, WindowEvent::Activate))
        .unwrap_or_else(|| panic!("expected Activate event; events={events:?}"));
    let zoom_positions: Vec<usize> = events
        .iter()
        .enumerate()
        .filter_map(|(index, event)| matches!(event, WindowEvent::Zoom).then_some(index))
        .collect();
    assert_eq!(
        zoom_positions.len(),
        1,
        "expected zoom to be called exactly once when saved state is maximized and window opened unmaximized; events={events:?}"
    );
    assert!(
        zoom_positions[0] > activate_index,
        "expected zoom to be called after activate; events={events:?}"
    );

    let session_json = saved_session_json
        .borrow()
        .clone()
        .expect("session.json written on quit");
    assert_eq!(
        session_json["windows"][0]["bounds"]["state"], "maximized",
        "next session.json save must keep maximized state: {session_json}"
    );
    assert_eq!(session_json["windows"][0]["bounds"]["x"], 87.);
    assert_eq!(session_json["windows"][0]["bounds"]["y"], 64.);
    assert_eq!(session_json["windows"][0]["bounds"]["width"], 846.);
    assert_eq!(session_json["windows"][0]["bounds"]["height"], 553.);

    let window_json = saved_window_json
        .borrow()
        .clone()
        .expect("window.json written on quit");
    assert_eq!(
        window_json["bounds"]["state"], "maximized",
        "next window.json save must keep maximized state: {window_json}"
    );
    assert_eq!(window_json["bounds"]["x"], 87.);
    assert_eq!(window_json["bounds"]["y"], 64.);
    assert_eq!(window_json["bounds"]["width"], 846.);
    assert_eq!(window_json["bounds"]["height"], 553.);
}

#[test]
fn saved_maximized_already_maximized_on_open_does_not_call_zoom() {
    let normal = rect(87., 64., 846., 553.);
    let events = run_startup(
        PlatformConfig {
            honor_maximized_on_open: true,
            ..Default::default()
        },
        Some(("maximized", normal)),
        |_, _, _| {},
    );
    assert_eq!(
        events.first(),
        Some(&WindowEvent::OpenWindow {
            window_bounds: WindowBounds::Maximized(normal),
        }),
        "events={events:?}"
    );
    assert!(
        events.contains(&WindowEvent::Activate),
        "expected Activate; events={events:?}"
    );
    assert!(
        !events.contains(&WindowEvent::Zoom),
        "must not call zoom when window is already maximized; events={events:?}"
    );
}

#[test]
fn saved_windowed_fullscreen_or_missing_never_calls_zoom() {
    let normal = rect(87., 64., 846., 553.);
    for saved in [
        Some(("windowed", normal)),
        Some(("fullscreen", normal)),
        None,
    ] {
        let events = run_startup(
            PlatformConfig {
                honor_maximized_on_open: false,
                ..Default::default()
            },
            saved,
            |_, _, _| {},
        );
        assert!(
            events.contains(&WindowEvent::Activate),
            "expected Activate for saved={saved:?}; events={events:?}"
        );
        assert!(
            !events.contains(&WindowEvent::Zoom),
            "must not call zoom for saved={saved:?}; events={events:?}"
        );
    }
}

#[test]
fn saved_maximized_hidden_then_windowed_on_show_calls_zoom_once_after_show_and_preserves_state() {
    let normal = rect(87., 64., 846., 553.);
    let saved_session_json = Rc::new(RefCell::new(None::<Value>));
    let saved_window_json = Rc::new(RefCell::new(None::<Value>));
    let session_out = Rc::clone(&saved_session_json);
    let window_out = Rc::clone(&saved_window_json);
    let maximized_after = Rc::new(std::cell::Cell::new(false));
    let maximized_out = Rc::clone(&maximized_after);

    let fixture = Fixture::new();
    let events = Rc::new(RefCell::new(Vec::new()));
    let events_out = Rc::clone(&events);
    run_with_window_platform(
        PlatformConfig {
            maximized_hidden_windowed_when_shown: true,
            ..Default::default()
        },
        move |cx, control| {
            init_app_with_memory_backends(cx, &fixture);
            save_window(
                &fixture.paths.window_file(),
                &control.display_uuid(),
                json!({
                    "state": "maximized",
                    "x": 87.,
                    "y": 64.,
                    "width": 846.,
                    "height": 553.,
                }),
            );
            let control_done = control.clone();
            let events_done = Rc::clone(&events_out);
            let paths = fixture.paths.clone();
            let session_path = paths.session_file();
            let window_path = paths.window_file();
            yard_app::open_initial_windows_with_completion(cx, application(), &paths, move |cx| {
                let windows = cx.windows();
                assert_eq!(windows.len(), 1, "expected one initial window");
                let handle = windows[0];
                cx.spawn(async move |cx| {
                    assert!(
                        control_done.is_maximized(handle),
                        "Windows-style double must report maximized while hidden"
                    );
                    control_done.show_window(handle);
                    control_done.activate_window(handle);
                    control_done.deactivate_window(handle);
                    control_done.activate_window(handle);
                    control_done.simulate_moved(handle);
                    *events_done.borrow_mut() = control_done.events();
                    maximized_out.set(control_done.is_maximized(handle));
                    cx.update(|cx| {
                        yard_shell::prepare_to_quit(cx, move |cx| {
                            let _keep_fixture = &fixture;
                            if session_path.exists() {
                                *session_out.borrow_mut() = Some(read_saved_bounds(&session_path));
                            }
                            if window_path.exists() {
                                *window_out.borrow_mut() = Some(read_saved_bounds(&window_path));
                            }
                            cx.quit();
                        });
                    });
                })
                .detach();
            });
        },
    );

    let events = events.borrow();
    assert_eq!(
        events.first(),
        Some(&WindowEvent::OpenWindow {
            window_bounds: WindowBounds::Maximized(normal),
        }),
        "open_window should receive the saved Maximized bounds; events={events:?}"
    );
    let show_index = events
        .iter()
        .position(|event| matches!(event, WindowEvent::Show))
        .unwrap_or_else(|| panic!("expected Show event; events={events:?}"));
    let zoom_positions: Vec<usize> = events
        .iter()
        .enumerate()
        .filter_map(|(index, event)| matches!(event, WindowEvent::Zoom).then_some(index))
        .collect();
    assert_eq!(
        zoom_positions.len(),
        1,
        "expected zoom to be requested exactly once after Windows-style show; events={events:?}"
    );
    assert!(
        zoom_positions[0] > show_index,
        "expected zoom to be requested after the window is shown; events={events:?}"
    );
    assert!(
        maximized_after.get(),
        "window should end maximized after zoom request; events={events:?}"
    );

    let session_json = saved_session_json
        .borrow()
        .clone()
        .expect("session.json written on quit");
    assert_eq!(
        session_json["windows"][0]["bounds"]["state"], "maximized",
        "next session.json save must keep maximized state: {session_json}"
    );
    assert_eq!(session_json["windows"][0]["bounds"]["x"], 87.);
    assert_eq!(session_json["windows"][0]["bounds"]["y"], 64.);
    assert_eq!(session_json["windows"][0]["bounds"]["width"], 846.);
    assert_eq!(session_json["windows"][0]["bounds"]["height"], 553.);

    let window_json = saved_window_json
        .borrow()
        .clone()
        .expect("window.json written on quit");
    assert_eq!(
        window_json["bounds"]["state"], "maximized",
        "next window.json save must keep maximized state: {window_json}"
    );
    assert_eq!(window_json["bounds"]["x"], 87.);
    assert_eq!(window_json["bounds"]["y"], 64.);
    assert_eq!(window_json["bounds"]["width"], 846.);
    assert_eq!(window_json["bounds"]["height"], 553.);
}

#[test]
fn saved_windowed_on_windows_style_platform_never_calls_zoom() {
    let normal = rect(87., 64., 846., 553.);
    let events = run_startup(
        PlatformConfig {
            maximized_hidden_windowed_when_shown: true,
            ..Default::default()
        },
        Some(("windowed", normal)),
        |_, _, _| {},
    );
    assert!(
        events.contains(&WindowEvent::Activate),
        "expected Activate; events={events:?}"
    );
    assert!(
        !events.contains(&WindowEvent::Zoom),
        "must not call zoom when saved state is windowed; events={events:?}"
    );
}

#[test]
fn reopened_maximized_on_screen_bounds_startup_keeps_saved_bounds() {
    let normal = rect(87., 64., 846., 553.);
    let screen = rect(0., 0., 1920., 1080.);
    let saved_window_json = Rc::new(RefCell::new(None::<Value>));
    let window_out = Rc::clone(&saved_window_json);

    let fixture = Fixture::new();
    let events = Rc::new(RefCell::new(Vec::new()));
    let events_out = Rc::clone(&events);
    run_with_window_platform(
        PlatformConfig {
            honor_maximized_on_open: true,
            x11_screen_maximized_bounds: true,
            ..Default::default()
        },
        move |cx, control| {
            init_app_with_memory_backends(cx, &fixture);
            save_window(
                &fixture.paths.window_file(),
                &control.display_uuid(),
                json!({
                    "state": "maximized",
                    "x": 87.,
                    "y": 64.,
                    "width": 846.,
                    "height": 553.,
                }),
            );
            let control_done = control.clone();
            let events_done = Rc::clone(&events_out);
            let paths = fixture.paths.clone();
            let window_path = paths.window_file();
            yard_app::open_initial_windows_with_completion(cx, application(), &paths, move |cx| {
                let windows = cx.windows();
                assert_eq!(windows.len(), 1, "expected one initial window");
                let handle = windows[0];
                assert!(control_done.is_maximized(handle));
                assert_eq!(control_done.outer_bounds(handle), screen);
                *events_done.borrow_mut() = control_done.events();
                cx.spawn(async move |cx| {
                    control_done.activate_window(handle);
                    control_done.simulate_resize(handle, screen.size);
                    control_done.simulate_moved(handle);
                    cx.update(|cx| {
                        yard_shell::prepare_to_quit(cx, move |cx| {
                            let _keep_fixture = &fixture;
                            if window_path.exists() {
                                *window_out.borrow_mut() = Some(read_saved_bounds(&window_path));
                            }
                            cx.quit();
                        });
                    });
                })
                .detach();
            });
        },
    );

    let events = events.borrow();
    assert_eq!(
        events.first(),
        Some(&WindowEvent::OpenWindow {
            window_bounds: WindowBounds::Maximized(normal),
        }),
        "events={events:?}"
    );
    assert!(
        !events.contains(&WindowEvent::Zoom),
        "must not call zoom when platform already opened maximized; events={events:?}"
    );
    let window_json = saved_window_json
        .borrow()
        .clone()
        .expect("window.json written on quit");
    assert_eq!(window_json["bounds"]["state"], "maximized");
    assert_eq!(window_json["bounds"]["x"], 87.);
    assert_eq!(window_json["bounds"]["y"], 64.);
    assert_eq!(window_json["bounds"]["width"], 846.);
    assert_eq!(window_json["bounds"]["height"], 553.);
}

#[test]
fn lost_or_missing_display_preserves_maximized_with_fitted_rectangle() {
    let gone_uuid = "00000000-0000-0000-0000-000000000000";
    for (label, use_session, display) in [
        ("window.json gone display", false, Some(gone_uuid)),
        ("session.json gone display", true, Some(gone_uuid)),
        ("session.json no display", true, None),
    ] {
        let fixture = Fixture::new();
        let events = Rc::new(RefCell::new(Vec::new()));
        let events_out = Rc::clone(&events);
        let expected = Rc::new(RefCell::new(None::<Bounds<Pixels>>));
        let expected_out = Rc::clone(&expected);

        run_with_window_platform(
            PlatformConfig {
                honor_maximized_on_open: false,
                ..Default::default()
            },
            move |cx, control| {
                init_app_with_memory_backends(cx, &fixture);
                assert_ne!(control.display_uuid(), gone_uuid);
                let visible = cx.primary_display().unwrap().visible_bounds();
                let vx = f32::from(visible.origin.x);
                let vy = f32::from(visible.origin.y);
                let vw = f32::from(visible.size.width);
                let saved = json!({
                    "state": "maximized",
                    "x": vx + vw - 100.,
                    "y": vy - 40.,
                    "width": 950.,
                    "height": 720.,
                });
                *expected_out.borrow_mut() = Some(rect(vx + vw - 950., vy, 950., 720.));
                if use_session {
                    support::write_json(
                        &fixture.paths.session_file(),
                        json!({
                            "version": 1,
                            "windows": [{
                                "display": display,
                                "bounds": saved,
                                "layout": "yard.default",
                                "layers": {"yard.default": []}
                            }]
                        }),
                    );
                } else {
                    save_window(&fixture.paths.window_file(), display.unwrap(), saved);
                }
                let control_done = control.clone();
                let events_done = Rc::clone(&events_out);
                let paths = fixture.paths.clone();
                yard_app::open_initial_windows_with_completion(
                    cx,
                    application(),
                    &paths,
                    move |cx| {
                        let _keep_fixture = &fixture;
                        *events_done.borrow_mut() = control_done.events();
                        yard_shell::prepare_to_quit(cx, |cx| cx.quit());
                    },
                );
            },
        );

        let expected = expected.borrow().expect("expected bounds recorded");
        let events = events.borrow();
        assert_eq!(
            events.first(),
            Some(&WindowEvent::OpenWindow {
                window_bounds: WindowBounds::Maximized(expected),
            }),
            "{label}: events={events:?}"
        );
        let activate_index = events
            .iter()
            .position(|event| matches!(event, WindowEvent::Activate))
            .unwrap_or_else(|| panic!("{label}: expected Activate; events={events:?}"));
        let zoom_positions: Vec<usize> = events
            .iter()
            .enumerate()
            .filter_map(|(index, event)| matches!(event, WindowEvent::Zoom).then_some(index))
            .collect();
        assert_eq!(
            zoom_positions.len(),
            1,
            "{label}: expected zoom once; events={events:?}"
        );
        assert!(
            zoom_positions[0] > activate_index,
            "{label}: expected zoom after activate; events={events:?}"
        );
    }
}
