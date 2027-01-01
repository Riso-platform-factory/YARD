#[path = "support/window_state_platform.rs"]
mod platform;

use gpui::{
    AnyWindowHandle, Bounds, DisplayId, Pixels, TestAppContext, WindowBounds, point, px, size,
};
use platform::{PlatformConfig, run_with_window_platform};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_shell::{
    Shell, ToggleFullScreen, new_shell, saved_session, saved_window_bounds, track_session,
    track_window_bounds,
};
use yard_test::{Trace, capture_logs, capture_logs_on_all_threads};

yard_test::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-window-placement-{}-{}-{nanos:x}",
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

fn is_yard_target(target: &str) -> bool {
    target.starts_with("yard_shell")
        || target.starts_with("yard_paths")
        || target.starts_with("yard_migrate")
}

fn assert_no_problems(trace: &Trace) {
    let trace_problems: Vec<_> = trace
        .lines()
        .into_iter()
        .filter(|line| {
            matches!(line.level, tracing::Level::ERROR | tracing::Level::WARN)
                && is_yard_target(&line.target)
        })
        .collect();
    let diag_problems: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|record| {
            matches!(record.level, log::Level::Error | log::Level::Warn)
                && is_yard_target(&record.target)
        })
        .collect();
    assert!(
        trace_problems.is_empty() && diag_problems.is_empty(),
        "unexpected WARN/ERROR: trace={trace_problems:#?} diag={diag_problems:#?}"
    );
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
}

fn display_id_and_uuid(app: &TestAppContext) -> (DisplayId, String) {
    app.update(|cx| {
        let display = cx.displays().into_iter().next().unwrap();
        (display.id(), display.uuid().unwrap().to_string())
    })
}

fn flip_case(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch.is_ascii_lowercase() {
                ch.to_ascii_uppercase()
            } else {
                ch.to_ascii_lowercase()
            }
        })
        .collect()
}

fn read_json(path: &Path) -> Value {
    let text =
        fs::read_to_string(path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("parse {}: {error}", path.display()))
}

fn open_shell_at(app: &mut TestAppContext, bounds: Bounds<Pixels>) -> gpui::WindowHandle<Shell> {
    let open = app.update(|cx| {
        cx.open_window(
            gpui::WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            new_shell,
        )
    });
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    app.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    app.run_until_parked();
    slot.borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap()
}

fn activate(window: gpui::WindowHandle<Shell>, app: &mut TestAppContext) {
    window
        .update(app, |_, window, _| window.activate_window())
        .unwrap();
    app.run_until_parked();
}

fn is_active(window: gpui::WindowHandle<Shell>, app: &mut TestAppContext) -> bool {
    window
        .update(app, |_, window, _| window.is_window_active())
        .unwrap()
}

fn settle(app: &mut TestAppContext) {
    app.run_until_parked();
    app.executor().advance_clock(Duration::from_millis(200));
    app.run_until_parked();
}

fn literal_window_json(display: &str, state: &str) -> String {
    format!(
        "{{\n  \"version\": 1,\n  \"display\": \"{display}\",\n  \"bounds\": {{\n    \"state\": \"{state}\",\n    \"x\": -1440.5,\n    \"y\": -200.25,\n    \"width\": 820.5,\n    \"height\": 610.75\n  }}\n}}"
    )
}

fn literal_session_json(display: &str, state: &str) -> String {
    format!(
        "{{\n  \"version\": 1,\n  \"windows\": [\n    {{\n      \"bounds\": {{\n        \"state\": \"{state}\",\n        \"x\": -1440.5,\n        \"y\": -200.25,\n        \"width\": 820.5,\n        \"height\": 610.75\n      }},\n      \"display\": \"{display}\",\n      \"layout\": \"yard.default\",\n      \"layers\": {{\n        \"yard.default\": []\n      }},\n      \"side_bars\": [\n        null,\n        null\n      ],\n      \"pages\": [],\n      \"selected_page\": null\n    }}\n  ]\n}}"
    )
}

// Both files write exact pretty JSON byte for byte for every state with
// negative coordinates and fractions, and each reads back as the same window.
#[gpui::test]
fn both_files_write_byte_for_byte_and_read_back_every_state(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let target = rect(-1440.5, -200.25, 820.5, 610.75);
    let app = cx.new_app();
    let (display_id, display_uuid) = display_id_and_uuid(&app);

    // `run_with_window_platform` writes on its background worker thread.
    capture_logs_on_all_threads(|trace| {
        for (state_name, expected) in [
            ("windowed", WindowBounds::Windowed(target)),
            ("maximized", WindowBounds::Maximized(target)),
            ("fullscreen", WindowBounds::Fullscreen(target)),
        ] {
            let dir = temp.path().join(state_name);
            fs::create_dir_all(&dir).unwrap();
            let window_file = dir.join("window.json");
            let session_file = dir.join("session.json");
            let win_out = window_file.clone();
            let ses_out = session_file.clone();

            run_with_window_platform(
                PlatformConfig {
                    honor_maximized_on_open: true,
                    ..Default::default()
                },
                move |cx, control| {
                    yard_ui::init(cx);
                    track_session(cx, ses_out);
                    let open_bounds = match state_name {
                        "windowed" => WindowBounds::Windowed(rect(-1440.5, -200.25, 800., 600.)),
                        _ => WindowBounds::Windowed(target),
                    };
                    let pending = cx.open_window(
                        gpui::WindowOptions {
                            window_bounds: Some(open_bounds),
                            ..Default::default()
                        },
                        move |window, cx| {
                            track_window_bounds(window, cx, win_out.clone());
                            new_shell(window, cx)
                        },
                    );
                    cx.spawn(async move |cx| {
                        let handle: AnyWindowHandle = pending.await.expect("open shell").into();
                        control.request_frame(handle);
                        control.activate_window(handle);
                        match state_name {
                            "windowed" => {
                                control.simulate_resize(handle, size(px(820.5), px(610.75)));
                            }
                            "maximized" => {
                                control.simulate_moved(handle);
                                control.simulate_maximized(handle, true, None);
                            }
                            "fullscreen" => {
                                control.simulate_moved(handle);
                                control.simulate_fullscreen(handle, true);
                            }
                            _ => unreachable!(),
                        }
                        cx.update(|cx| {
                            yard_shell::prepare_to_quit(cx, |cx| cx.quit());
                        });
                    })
                    .detach();
                },
            );

            assert_eq!(
                fs::read_to_string(&window_file).unwrap(),
                literal_window_json(&display_uuid, state_name),
                "{state_name}: window.json bytes changed"
            );
            assert_eq!(
                fs::read_to_string(&session_file).unwrap(),
                literal_session_json(&display_uuid, state_name),
                "{state_name}: session.json bytes changed"
            );

            let restored_window = app.update(|cx| saved_window_bounds(cx, &window_file));
            assert_eq!(
                restored_window,
                Some((expected, Some(display_id))),
                "{state_name}: window.json readback mismatch"
            );
            let restored_session = app
                .update(|cx| saved_session(cx, &session_file))
                .expect("saved session");
            assert_eq!(restored_session.len(), 1, "{state_name}");
            assert_eq!(
                restored_session[0].bounds,
                Some(expected),
                "{state_name}: session.json bounds readback mismatch"
            );
            assert_eq!(
                restored_session[0].display,
                Some(display_id),
                "{state_name}: session.json display readback mismatch"
            );
        }

        assert_no_problems(trace);
    });
}

// A saved display UUID written in the opposite ASCII case still resolves to
// its screen in both window.json and session.json.
#[gpui::test]
fn a_saved_uuid_in_another_case_finds_its_screen_in_both_files(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let window_file = temp.path().join("window.json");
    let session_file = temp.path().join("session.json");
    let app = cx.new_app();
    // Add a display whose UUID contains a hex letter so flipping case changes it.
    let display_id = DisplayId::new(0x0a);
    app.simulate_display_added(display_id, None);
    let display_uuid = app.update(|cx| {
        cx.displays()
            .into_iter()
            .find(|display| display.id() == display_id)
            .unwrap()
            .uuid()
            .unwrap()
            .to_string()
    });
    let flipped = flip_case(&display_uuid);
    assert_ne!(
        flipped, display_uuid,
        "test display UUID must contain ASCII letters to flip case"
    );
    let expected = WindowBounds::Windowed(rect(-1440.5, -200.25, 820.5, 610.75));

    fs::write(&window_file, literal_window_json(&flipped, "windowed")).unwrap();
    fs::write(&session_file, literal_session_json(&flipped, "windowed")).unwrap();

    capture_logs(|trace| {
        let restored_window = app.update(|cx| saved_window_bounds(cx, &window_file));
        let restored_session = app
            .update(|cx| saved_session(cx, &session_file))
            .expect("saved session");

        assert_eq!(restored_window, Some((expected, Some(display_id))));
        assert_eq!(restored_session.len(), 1);
        assert_eq!(restored_session[0].bounds, Some(expected));
        assert_eq!(restored_session[0].display, Some(display_id));
        let lines = trace.lines();
        assert!(
            !lines
                .iter()
                .any(|line| line.message.contains("no screen has the saved UUID")),
            "flipped-case UUID was not matched: {lines:#?}"
        );
        assert_no_problems(trace);
    });
}

// After window.json records an active window, a resize while it is inactive
// leaves the saved bounds unchanged, and the next resize while active saves.
#[gpui::test]
fn an_inactive_windows_change_is_ignored_and_the_next_active_change_saves_in_window_file(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let window_file = temp.path().join("window.json");
    let mut app = cx.new_app();
    app.update(yard_ui::init);

    capture_logs(|trace| {
        let first = open_shell_at(&mut app, rect(40., 40., 700., 500.));
        let second = open_shell_at(&mut app, rect(80., 80., 700., 500.));
        let tracked = window_file.clone();
        first
            .update(&mut app, move |_, window, cx| {
                track_window_bounds(window, cx, tracked);
            })
            .unwrap();
        activate(first, &mut app);
        settle(&mut app);
        assert_eq!(read_json(&window_file)["bounds"]["width"], 700.);

        activate(second, &mut app);
        assert!(!is_active(first, &mut app));
        app.simulate_window_resize(first.into(), size(px(900.), px(650.)));
        settle(&mut app);
        assert_eq!(
            read_json(&window_file)["bounds"]["width"],
            700.,
            "inactive resize changed window.json"
        );
        assert_eq!(read_json(&window_file)["bounds"]["height"], 500.);

        activate(first, &mut app);
        assert!(is_active(first, &mut app));
        app.simulate_window_resize(first.into(), size(px(960.), px(720.)));
        settle(&mut app);
        assert_eq!(
            read_json(&window_file)["bounds"]["width"],
            960.,
            "active resize after inactive change did not save to window.json"
        );
        assert_eq!(read_json(&window_file)["bounds"]["height"], 720.);
        assert_no_problems(trace);
    });
}

// A full-screen change confirmed while the window is inactive is saved in
// both session.json and window.json.
#[gpui::test]
fn a_confirmed_fullscreen_change_while_inactive_is_saved_in_both_files(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let window_file = temp.path().join("window.json");
    let session_file = temp.path().join("session.json");
    let mut app = cx.new_app();
    app.update(|cx| {
        yard_ui::init(cx);
        track_session(cx, session_file.clone());
    });

    capture_logs(|trace| {
        let first = open_shell_at(&mut app, rect(40., 40., 700., 500.));
        let second = open_shell_at(&mut app, rect(80., 80., 700., 500.));
        let tracked = window_file.clone();
        second
            .update(&mut app, move |_, window, cx| {
                track_window_bounds(window, cx, tracked);
            })
            .unwrap();
        activate(second, &mut app);
        settle(&mut app);
        assert_eq!(read_json(&window_file)["bounds"]["state"], "windowed");
        assert_eq!(
            read_json(&session_file)["windows"][1]["bounds"]["state"],
            "windowed"
        );

        activate(first, &mut app);
        assert!(!is_active(second, &mut app));

        second
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(ToggleFullScreen), cx);
            })
            .unwrap();
        settle(&mut app);
        assert!(!is_active(second, &mut app));
        assert_eq!(
            read_json(&session_file)["windows"][1]["bounds"]["state"],
            "fullscreen",
            "session.json did not save inactive confirmed fullscreen entry"
        );
        assert_eq!(
            read_json(&window_file)["bounds"]["state"],
            "fullscreen",
            "window.json did not save inactive confirmed fullscreen entry"
        );

        second
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(ToggleFullScreen), cx);
            })
            .unwrap();
        settle(&mut app);
        assert!(!is_active(second, &mut app));
        assert_eq!(
            read_json(&session_file)["windows"][1]["bounds"]["state"],
            "windowed",
            "session.json did not save inactive confirmed fullscreen exit"
        );
        assert_eq!(
            read_json(&window_file)["bounds"]["state"],
            "windowed",
            "window.json did not save inactive confirmed fullscreen exit"
        );
        assert_no_problems(trace);
    });
}

// When the window's screen yields no UUID, session.json saves the window
// with display=null while window.json is not written and logs why in the trace.
// Simulated via `simulate_display_removed`, which makes `window.display(cx)`
// return `None` — the same `Option<String> = None` path as `uuid()` failing,
// since `gpui` does not re-export `uuid::Uuid`.
#[gpui::test]
fn a_screen_without_a_uuid_saves_session_without_display_and_skips_window_file(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let window_file = temp.path().join("window.json");
    let session_file = temp.path().join("session.json");
    let mut app = cx.new_app();
    app.update(|cx| {
        yard_ui::init(cx);
        track_session(cx, session_file.clone());
    });
    let (display_id, _) = display_id_and_uuid(&app);

    let window = open_shell_at(&mut app, rect(100., 60., 800., 600.));
    let tracked = window_file.clone();
    window
        .update(&mut app, move |_, window, cx| {
            track_window_bounds(window, cx, tracked);
        })
        .unwrap();
    activate(window, &mut app);
    settle(&mut app);
    if window_file.exists() {
        fs::remove_file(&window_file).unwrap();
    }
    if session_file.exists() {
        fs::remove_file(&session_file).unwrap();
    }

    app.simulate_display_removed(display_id);
    let has_display = window
        .update(&mut app, |_, window, cx| window.display(cx).is_some())
        .unwrap();
    assert!(!has_display, "expected window display to be missing");

    capture_logs(|trace| {
        app.simulate_window_resize(window.into(), size(px(920.), px(720.)));
        settle(&mut app);

        assert!(
            !window_file.exists(),
            "window.json was written without a screen UUID"
        );
        let save_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "window-bounds-save")
            .collect();
        assert_eq!(
            save_groups.len(),
            1,
            "expected one window-bounds-save group: {save_groups:#?}"
        );
        let lines = trace.lines_in(&save_groups[0]);
        assert!(
            lines.iter().any(|line| {
                line.level == tracing::Level::DEBUG
                    && line.message == "not saved: the window's screen has no UUID"
            }),
            "missing trace line explaining why window.json was skipped: {lines:#?}"
        );

        let session = read_json(&session_file);
        assert_eq!(session["windows"].as_array().unwrap().len(), 1);
        assert!(
            session["windows"][0]["display"].is_null(),
            "session.json did not clear display: {session}"
        );
        assert_eq!(session["windows"][0]["bounds"]["width"], 920.);
        assert_eq!(session["windows"][0]["bounds"]["height"], 720.);
        assert_no_problems(trace);
    });
}

// Several changes inside the 100 ms debounce window write session.json once,
// after the first wait completes, with the last bounds.
#[gpui::test]
fn several_changes_within_100_ms_write_session_once(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let session_file = temp.path().join("session.json");
    let mut app = cx.new_app();
    app.update(|cx| {
        yard_ui::init(cx);
        track_session(cx, session_file.clone());
    });

    let window = open_shell_at(&mut app, rect(100., 60., 800., 600.));
    activate(window, &mut app);
    settle(&mut app);
    if session_file.exists() {
        fs::remove_file(&session_file).unwrap();
    }

    capture_logs(|trace| {
        app.simulate_window_resize(window.into(), size(px(900.), px(700.)));
        app.executor().advance_clock(Duration::from_millis(20));
        app.simulate_window_resize(window.into(), size(px(1000.), px(800.)));
        app.executor().advance_clock(Duration::from_millis(20));
        app.simulate_window_resize(window.into(), size(px(1100.), px(900.)));

        app.executor().advance_clock(Duration::from_millis(59));
        assert!(
            !session_file.exists(),
            "session.json wrote before the 100 ms wait elapsed"
        );
        app.executor().advance_clock(Duration::from_millis(1));
        app.run_until_parked();
        assert!(
            session_file.exists(),
            "session.json did not write when the 100 ms wait elapsed"
        );

        let groups = trace.groups();
        let file_writes = groups
            .iter()
            .filter(|group| group.name == "file-write")
            .count();
        let session_saves = groups
            .iter()
            .filter(|group| group.name == "session-save")
            .count();
        assert_eq!(
            file_writes, 1,
            "several resizes inside 100 ms wrote session.json more than once: {groups:#?}"
        );
        assert_eq!(session_saves, 1, "{groups:#?}");

        let session = read_json(&session_file);
        assert_eq!(session["windows"][0]["bounds"]["x"], 100.);
        assert_eq!(session["windows"][0]["bounds"]["y"], 60.);
        assert_eq!(session["windows"][0]["bounds"]["width"], 1100.);
        assert_eq!(session["windows"][0]["bounds"]["height"], 900.);
        assert_no_problems(trace);
    });
}
