//! Regression tests for YARD #228: saving and restoring window bounds on a
//! platform that reports client-side decoration insets (such as X11).

#[path = "support/window_state_platform.rs"]
mod platform;

use gpui::{AnyWindowHandle, Bounds, Pixels, WindowBounds, WindowDecorations, point, px, size};
use platform::{PlatformConfig, run_with_window_platform};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_shell::{
    new_shell, saved_session, saved_window_bounds, track_session, track_window_bounds,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-window-bounds-insets-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
}

fn read_json(path: &Path) -> Value {
    let text =
        fs::read_to_string(path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("parse {}: {error}", path.display()))
}

fn read_bounds(value: &Value) -> (String, f64, f64, f64, f64) {
    (
        value["state"].as_str().expect("bounds state").to_owned(),
        value["x"].as_f64().expect("bounds x"),
        value["y"].as_f64().expect("bounds y"),
        value["width"].as_f64().expect("bounds width"),
        value["height"].as_f64().expect("bounds height"),
    )
}

fn assert_saved_files(
    window_file: &Path,
    session_file: &Path,
    expected_state: &str,
    expected: (f64, f64, f64, f64),
    label: &str,
) {
    let window_json = read_json(window_file);
    let session_json = read_json(session_file);
    let window_bounds = read_bounds(&window_json["bounds"]);
    let session_bounds = read_bounds(&session_json["windows"][0]["bounds"]);
    let want = (
        expected_state.to_owned(),
        expected.0,
        expected.1,
        expected.2,
        expected.3,
    );
    assert_eq!(window_bounds, want, "{label}: window.json bounds mismatch");
    assert_eq!(
        session_bounds, want,
        "{label}: session.json bounds mismatch"
    );
}

fn write_saved_window(window_file: &Path, display_uuid: &str, state: &str, bounds: Bounds<Pixels>) {
    fs::write(
        window_file,
        json!({
            "version": 1,
            "display": display_uuid,
            "bounds": {
                "state": state,
                "x": f64::from(bounds.origin.x),
                "y": f64::from(bounds.origin.y),
                "width": f64::from(bounds.size.width),
                "height": f64::from(bounds.size.height),
            },
        })
        .to_string(),
    )
    .unwrap();
}

fn open_save_cycle(
    config: PlatformConfig,
    window_file: PathBuf,
    session_file: PathBuf,
    initial_bounds: Option<WindowBounds>,
    expect_insets: bool,
    step: impl FnOnce(&platform::WindowStateControl, AnyWindowHandle) + 'static,
) {
    run_with_window_platform(config, move |cx, control| {
        yard_ui::init(cx);
        track_session(cx, session_file.clone());
        let open_bounds = initial_bounds.unwrap_or_else(|| {
            saved_window_bounds(cx, &window_file)
                .map(|(bounds, _)| bounds)
                .or_else(|| {
                    saved_session(cx, &session_file)
                        .and_then(|mut windows| windows.pop().and_then(|window| window.bounds))
                })
                .expect("saved bounds present for reopen")
        });
        // Model X11 (#227): saved Maximized opens as ordinary unmaximized bounds.
        let platform_open_bounds = match open_bounds {
            WindowBounds::Maximized(bounds) => WindowBounds::Windowed(bounds),
            other => other,
        };
        let options = gpui::WindowOptions {
            window_bounds: Some(platform_open_bounds),
            window_decorations: Some(WindowDecorations::Client),
            ..Default::default()
        };
        let pending = cx.open_window(options, move |window, cx| {
            track_window_bounds(window, cx, window_file.clone());
            new_shell(window, cx)
        });
        cx.spawn(async move |cx| {
            let window_handle: AnyWindowHandle = pending.await.expect("open shell window").into();
            // Trigger the first frame so `Shell::render` runs
            // `yard_ui::client_decorations_with_caption_resize` and calls `set_client_inset`.
            control.request_frame(window_handle);
            if expect_insets {
                assert_eq!(
                    control.insets(window_handle),
                    [px(10.); 4],
                    "expected X11 client decoration insets of 10 px on untiled edges"
                );
            } else {
                assert_eq!(
                    control.insets(window_handle),
                    [px(0.); 4],
                    "expected zero client decoration insets without client decorations"
                );
            }
            control.activate_window(window_handle);
            step(&control, window_handle);
            cx.update(|cx| {
                yard_shell::prepare_to_quit(cx, |cx| cx.quit());
            });
        })
        .detach();
    });
}

#[test]
fn windowed_window_with_client_insets_keeps_outer_bounds_across_restarts() {
    let dir = TempDir::new();
    let window_file = dir.path().join("window.json");
    let session_file = dir.path().join("session.json");
    let initial = rect(90., 74., 840., 540.);

    // Initial run: open windowed at (90, 74), 840x540, render (insets=10), resize while active, quit.
    open_save_cycle(
        PlatformConfig::x11_with_client_decorations(),
        window_file.clone(),
        session_file.clone(),
        Some(WindowBounds::Windowed(initial)),
        true,
        move |control, handle| {
            control.simulate_resize(handle, size(px(840.), px(540.)));
            assert_eq!(control.outer_bounds(handle), initial);
        },
    );
    assert_saved_files(
        &window_file,
        &session_file,
        "windowed",
        (90., 74., 840., 540.),
        "after initial save",
    );

    // Reopen twice from the saved files.
    for restart in 1..=2 {
        let label = format!("after restart {restart}");
        open_save_cycle(
            PlatformConfig::x11_with_client_decorations(),
            window_file.clone(),
            session_file.clone(),
            None,
            true,
            move |control, handle| {
                assert_eq!(control.outer_bounds(handle), initial);
                control.simulate_resize(handle, control.outer_bounds(handle).size);
            },
        );
        assert_saved_files(
            &window_file,
            &session_file,
            "windowed",
            (90., 74., 840., 540.),
            &label,
        );
    }
}

#[test]
fn maximized_window_reopened_unmaximized_with_client_insets_keeps_size() {
    let dir = TempDir::new();
    let window_file = dir.path().join("window.json");
    let session_file = dir.path().join("session.json");
    let full = rect(0., 0., 1920., 1080.);

    let test_cx = gpui::TestAppContext::single();
    let display_uuid =
        test_cx.update(|cx| cx.primary_display().unwrap().uuid().unwrap().to_string());
    drop(test_cx);
    write_saved_window(&window_file, &display_uuid, "maximized", full);

    // First reopen from saved Maximized 1920x1080 (opens unmaximized as on X11, #227).
    for restart in 1..=2 {
        let label = format!("maximized reopen {restart}");
        open_save_cycle(
            PlatformConfig::x11_with_client_decorations(),
            window_file.clone(),
            session_file.clone(),
            None,
            true,
            move |control, handle| {
                assert_eq!(
                    control.outer_bounds(handle).size,
                    size(px(1920.), px(1080.))
                );
                control.simulate_resize(handle, control.outer_bounds(handle).size);
            },
        );
        assert_saved_files(
            &window_file,
            &session_file,
            "windowed",
            (0., 0., 1920., 1080.),
            &label,
        );
    }
}

#[test]
fn fullscreen_window_with_client_insets_keeps_outer_restore_bounds() {
    let dir = TempDir::new();
    let window_file = dir.path().join("window.json");
    let session_file = dir.path().join("session.json");
    let normal = rect(90., 74., 840., 540.);

    open_save_cycle(
        PlatformConfig::x11_with_client_decorations(),
        window_file.clone(),
        session_file.clone(),
        Some(WindowBounds::Windowed(normal)),
        true,
        move |control, handle| {
            // Record the normal bounds with client insets active before entering fullscreen.
            control.simulate_moved(handle);
            // Enter fullscreen: outer bounds grow to 1920x1080 and insets become 0.
            control.simulate_fullscreen(handle, true);
            assert_eq!(control.insets(handle), [px(0.); 4]);
        },
    );
    assert_saved_files(
        &window_file,
        &session_file,
        "fullscreen",
        (90., 74., 840., 540.),
        "fullscreen restore bounds",
    );
}

#[test]
fn window_without_client_insets_keeps_bounds_unchanged() {
    let dir = TempDir::new();
    let window_file = dir.path().join("window.json");
    let session_file = dir.path().join("session.json");
    let initial = rect(90., 74., 840., 540.);

    open_save_cycle(
        PlatformConfig::x11_without_insets(),
        window_file.clone(),
        session_file.clone(),
        Some(WindowBounds::Windowed(initial)),
        false,
        move |control, handle| {
            control.simulate_resize(handle, size(px(840.), px(540.)));
            assert_eq!(control.outer_bounds(handle), initial);
        },
    );
    assert_saved_files(
        &window_file,
        &session_file,
        "windowed",
        (90., 74., 840., 540.),
        "no-insets initial save",
    );

    open_save_cycle(
        PlatformConfig::x11_without_insets(),
        window_file.clone(),
        session_file.clone(),
        None,
        false,
        move |control, handle| {
            assert_eq!(control.outer_bounds(handle), initial);
            control.simulate_resize(handle, control.outer_bounds(handle).size);
        },
    );
    assert_saved_files(
        &window_file,
        &session_file,
        "windowed",
        (90., 74., 840., 540.),
        "no-insets after reopen",
    );
}

fn open_window_cycle_raw(
    config: PlatformConfig,
    window_file: PathBuf,
    session_file: PathBuf,
    initial_bounds: Option<WindowBounds>,
    step: impl FnOnce(&platform::WindowStateControl, AnyWindowHandle) + 'static,
) {
    run_with_window_platform(config, move |cx, control| {
        yard_ui::init(cx);
        track_session(cx, session_file.clone());
        let open_bounds = initial_bounds.unwrap_or_else(|| {
            saved_window_bounds(cx, &window_file)
                .map(|(bounds, _)| bounds)
                .expect("saved window bounds present for reopen")
        });
        let options = gpui::WindowOptions {
            window_bounds: Some(open_bounds),
            window_decorations: Some(WindowDecorations::Client),
            ..Default::default()
        };
        let pending = cx.open_window(options, move |window, cx| {
            track_window_bounds(window, cx, window_file.clone());
            new_shell(window, cx)
        });
        cx.spawn(async move |cx| {
            let window_handle: AnyWindowHandle = pending.await.expect("open shell window").into();
            control.request_frame(window_handle);
            step(&control, window_handle);
            cx.update(|cx| {
                yard_shell::prepare_to_quit(cx, |cx| cx.quit());
            });
        })
        .detach();
    });
}

fn assert_window_json(
    window_file: &Path,
    expected_state: &str,
    expected: (f64, f64, f64, f64),
    label: &str,
) {
    let window_json = read_json(window_file);
    let window_bounds = read_bounds(&window_json["bounds"]);
    let want = (
        expected_state.to_owned(),
        expected.0,
        expected.1,
        expected.2,
        expected.3,
    );
    assert_eq!(window_bounds, want, "{label}: window.json bounds mismatch");
}

#[test]
fn maximized_window_on_screen_bounds_platform_keeps_windowed_bounds() {
    let dir = TempDir::new();
    let window_file = dir.path().join("window.json");
    let session_file = dir.path().join("session.json");
    let normal = rect(90., 74., 840., 540.);
    let screen = rect(0., 0., 1920., 1080.);

    open_window_cycle_raw(
        PlatformConfig {
            x11_screen_maximized_bounds: true,
            ..PlatformConfig::x11_with_client_decorations()
        },
        window_file.clone(),
        session_file,
        Some(WindowBounds::Windowed(normal)),
        move |control, handle| {
            control.activate_window(handle);
            control.simulate_moved(handle);
            control.simulate_maximized(handle, true, None);
            assert!(control.is_maximized(handle));
            assert_eq!(control.outer_bounds(handle), screen);
        },
    );
    assert_window_json(
        &window_file,
        "maximized",
        (90., 74., 840., 540.),
        "X11 screen-reported maximize must keep windowed bounds",
    );
}

#[test]
fn reopened_maximized_window_on_screen_bounds_platform_keeps_saved_bounds() {
    let dir = TempDir::new();
    let window_file = dir.path().join("window.json");
    let session_file = dir.path().join("session.json");
    let saved_normal = rect(90., 74., 840., 540.);
    let screen = rect(0., 0., 1920., 1080.);

    let test_cx = gpui::TestAppContext::single();
    let display_uuid =
        test_cx.update(|cx| cx.primary_display().unwrap().uuid().unwrap().to_string());
    drop(test_cx);
    write_saved_window(&window_file, &display_uuid, "maximized", saved_normal);

    open_window_cycle_raw(
        PlatformConfig {
            honor_maximized_on_open: true,
            x11_screen_maximized_bounds: true,
            ..PlatformConfig::x11_with_client_decorations()
        },
        window_file.clone(),
        session_file,
        None,
        move |control, handle| {
            assert!(control.is_maximized(handle));
            assert_eq!(control.outer_bounds(handle), screen);
            control.activate_window(handle);
            control.simulate_resize(handle, screen.size);
            control.simulate_moved(handle);
        },
    );
    assert_window_json(
        &window_file,
        "maximized",
        (90., 74., 840., 540.),
        "reopened maximized window must seed restore bounds and never save screen rect",
    );
}

#[test]
fn unmaximized_window_on_screen_bounds_platform_saves_reported_windowed_bounds() {
    let dir = TempDir::new();
    let window_file = dir.path().join("window.json");
    let session_file = dir.path().join("session.json");
    let normal = rect(90., 74., 840., 540.);
    let restored = rect(110., 84., 860., 560.);

    open_window_cycle_raw(
        PlatformConfig {
            x11_screen_maximized_bounds: true,
            ..PlatformConfig::x11_with_client_decorations()
        },
        window_file.clone(),
        session_file,
        Some(WindowBounds::Windowed(normal)),
        move |control, handle| {
            control.activate_window(handle);
            control.simulate_moved(handle);
            control.simulate_maximized(handle, true, None);
            assert!(control.is_maximized(handle));
            control.simulate_maximized(handle, false, Some(restored));
            assert!(!control.is_maximized(handle));
            assert_eq!(control.outer_bounds(handle), restored);
        },
    );
    assert_window_json(
        &window_file,
        "windowed",
        (110., 84., 860., 560.),
        "un-maximizing must save windowed with the platform-reported bounds",
    );
}

#[test]
fn maximized_window_on_restore_bounds_platform_saves_reported_bounds() {
    let dir = TempDir::new();
    let window_file = dir.path().join("window.json");
    let session_file = dir.path().join("session.json");
    let normal = rect(90., 74., 840., 540.);

    open_window_cycle_raw(
        PlatformConfig {
            honor_maximized_on_open: true,
            x11_screen_maximized_bounds: false,
            ..Default::default()
        },
        window_file.clone(),
        session_file.clone(),
        Some(WindowBounds::Windowed(normal)),
        move |control, handle| {
            control.activate_window(handle);
            control.simulate_moved(handle);
            control.simulate_maximized(handle, true, None);
            assert!(control.is_maximized(handle));
        },
    );
    assert_window_json(
        &window_file,
        "maximized",
        (90., 74., 840., 540.),
        "platform reporting Maximized(R) must keep saving R",
    );

    open_window_cycle_raw(
        PlatformConfig {
            honor_maximized_on_open: true,
            x11_screen_maximized_bounds: false,
            ..Default::default()
        },
        window_file.clone(),
        session_file,
        None,
        move |control, handle| {
            assert!(control.is_maximized(handle));
            control.activate_window(handle);
            control.simulate_moved(handle);
        },
    );
    assert_window_json(
        &window_file,
        "maximized",
        (90., 74., 840., 540.),
        "reopening on platform reporting Maximized(R) must keep R",
    );
}

#[test]
fn maximized_window_on_restore_bounds_platform_saves_moved_restore_bounds() {
    let dir = TempDir::new();
    let window_file = dir.path().join("window.json");
    let session_file = dir.path().join("session.json");
    let r_a = rect(90., 74., 840., 540.);
    let r_b = rect(1960., 80., 900., 600.);
    let monitor_b = rect(1920., 0., 2560., 1440.);

    open_window_cycle_raw(
        PlatformConfig {
            honor_maximized_on_open: true,
            x11_screen_maximized_bounds: false,
            ..Default::default()
        },
        window_file.clone(),
        session_file,
        Some(WindowBounds::Windowed(r_a)),
        move |control, handle| {
            control.activate_window(handle);
            control.simulate_moved(handle);
            control.simulate_maximized(handle, true, None);
            assert!(control.is_maximized(handle));
            control.simulate_restore_bounds_moved(handle, r_b, monitor_b);
            assert!(control.is_maximized(handle));
            assert_eq!(control.outer_bounds(handle), monitor_b);
        },
    );
    assert_window_json(
        &window_file,
        "maximized",
        (1960., 80., 900., 600.),
        "platform moving restore rectangle while maximized must save the new restore bounds",
    );
}

#[test]
fn maximized_window_moved_restore_bounds_then_unmaximized_saves_new_bounds() {
    let dir = TempDir::new();
    let window_file = dir.path().join("window.json");
    let session_file = dir.path().join("session.json");
    let r_a = rect(90., 74., 840., 540.);
    let r_b = rect(1960., 80., 900., 600.);
    let monitor_b = rect(1920., 0., 2560., 1440.);

    open_window_cycle_raw(
        PlatformConfig {
            honor_maximized_on_open: true,
            x11_screen_maximized_bounds: false,
            ..Default::default()
        },
        window_file.clone(),
        session_file,
        Some(WindowBounds::Windowed(r_a)),
        move |control, handle| {
            control.activate_window(handle);
            control.simulate_moved(handle);
            control.simulate_maximized(handle, true, None);
            control.simulate_restore_bounds_moved(handle, r_b, monitor_b);
            control.simulate_maximized(handle, false, Some(r_b));
            assert!(!control.is_maximized(handle));
            assert_eq!(control.outer_bounds(handle), r_b);
        },
    );
    assert_window_json(
        &window_file,
        "windowed",
        (1960., 80., 900., 600.),
        "un-maximizing after restore rectangle moved must save windowed R_B",
    );
}

#[test]
fn maximized_window_on_screen_bounds_platform_resizes_screen_keeps_windowed_bounds() {
    let dir = TempDir::new();
    let window_file = dir.path().join("window.json");
    let session_file = dir.path().join("session.json");
    let normal = rect(90., 74., 840., 540.);
    let resized_screen = rect(0., 0., 2560., 1440.);

    open_window_cycle_raw(
        PlatformConfig {
            x11_screen_maximized_bounds: true,
            ..PlatformConfig::x11_with_client_decorations()
        },
        window_file.clone(),
        session_file,
        Some(WindowBounds::Windowed(normal)),
        move |control, handle| {
            control.activate_window(handle);
            control.simulate_moved(handle);
            control.simulate_maximized(handle, true, None);
            assert!(control.is_maximized(handle));
            control.simulate_resize(handle, resized_screen.size);
            assert_eq!(control.outer_bounds(handle), resized_screen);
        },
    );
    assert_window_json(
        &window_file,
        "maximized",
        (90., 74., 840., 540.),
        "X11 maximized frame resize must keep the earlier windowed bounds",
    );
}
