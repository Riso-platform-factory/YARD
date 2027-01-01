#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, TestAppContext, px};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell::{saved_window_bounds, track_window_bounds};

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-window-bounds-{}-{}-{nanos:x}",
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

fn is_diag_target(target: &str) -> bool {
    target.starts_with("yard_shell")
        || target.starts_with("yard_paths")
        || target.starts_with("yard_migrate")
}

fn warnings(trace: &Trace) -> Vec<(String, String)> {
    trace
        .records()
        .into_iter()
        .filter(|record| is_diag_target(&record.target) && record.level == log::Level::Warn)
        .map(|record| (record.target, record.message))
        .collect()
}

fn assert_one_migration_warning(trace: &Trace, before: usize) {
    let warns = warnings(trace);
    let new = &warns[before..];
    assert_eq!(
        new.len(),
        1,
        "expected exactly one WARN from yard_migrate and zero from yard_shell: {new:?}"
    );
    assert!(
        new[0].0.starts_with("yard_migrate"),
        "expected WARN from yard_migrate, got: {new:?}"
    );
    assert!(
        !new.iter()
            .any(|(target, _)| target.starts_with("yard_shell")),
        "unexpected duplicate WARN from yard_shell: {new:?}"
    );
}

fn errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| is_diag_target(&record.target) && record.level == log::Level::Error)
        .map(|record| record.message)
        .collect()
}

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell", "yard_paths"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME_PATHS,
            fields: trace_text::FieldFormat::KEEP_PATHS,
            message_quotes: trace_text::Quotes::Keep,
            records: None,
        },
    )
}

fn collect_stacks(trace: &Trace) -> Vec<Vec<String>> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
    groups
        .iter()
        .filter(|group| {
            group.target.starts_with("yard_shell") || group.target.starts_with("yard_paths")
        })
        .map(|group| {
            let mut stack = vec![trace_text::group_label(
                group,
                trace_text::GroupFormat::NAME_PATHS,
            )];
            let mut parent = group.parent;
            while let Some(id) = parent {
                let Some(ancestor) = by_id.get(&id) else {
                    break;
                };
                stack.push(trace_text::group_label(
                    ancestor,
                    trace_text::GroupFormat::NAME_PATHS,
                ));
                parent = ancestor.parent;
            }
            stack.reverse();
            stack
        })
        .collect()
}

fn groups_since(trace: &Trace, mark: usize, prefix: &str) -> usize {
    collect_stacks(trace)[mark..]
        .iter()
        .filter(|stack| stack.last().is_some_and(|label| label.starts_with(prefix)))
        .count()
}

fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    yard_log_capture::capture_logs(|trace| test(cx, trace));
}

// Writes `file` in the contract's format for `state` on the screen whose UUID
// is `display`, with `bounds` as the window's windowed bounds in points.
fn write_saved(file: &Path, display: &str, state: &str, bounds: gpui::Bounds<gpui::Pixels>) {
    fs::write(
        file,
        json!({
            "version": 1,
            "display": display,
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

fn display_id_and_uuid(app: &TestAppContext) -> (gpui::DisplayId, String) {
    app.update(|cx| {
        let display = cx.displays().into_iter().next().unwrap();
        (display.id(), display.uuid().unwrap().to_string())
    })
}

// Windowed, maximized, and full-screen bounds with a display UUID are read
// back the same: the same `WindowBounds` on the screen the UUID names.
#[gpui::test]
fn saved_bounds_for_every_state_read_back_the_same(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("window.json");
        let app = cx.new_app();
        let (display_id, display_uuid) = display_id_and_uuid(&app);
        let bounds = gpui::Bounds::new(
            gpui::point(px(120.), px(80.)),
            gpui::size(px(1024.), px(768.)),
        );
        for (state, expected) in [
            ("windowed", gpui::WindowBounds::Windowed(bounds)),
            ("maximized", gpui::WindowBounds::Maximized(bounds)),
            ("fullscreen", gpui::WindowBounds::Fullscreen(bounds)),
        ] {
            write_saved(&file, &display_uuid, state, bounds);
            let saved = app.update(|cx| saved_window_bounds(cx, &file));
            assert_eq!(saved, Some((expected, Some(display_id))), "{state}");
        }
        assert!(warnings(trace).is_empty(), "{:?}", warnings(trace));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A missing file gives `None` with `no saved window bounds`; a file that
// cannot be read, one that is not valid JSON, and one with another `version`
// each give `None` with a WARN and leave the file alone.
#[gpui::test]
fn missing_unreadable_broken_and_other_version_files_give_none(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("window.json");
        let app = cx.new_app();
        let (_, display_uuid) = display_id_and_uuid(&app);
        let bounds = gpui::Bounds::new(
            gpui::point(px(120.), px(80.)),
            gpui::size(px(1024.), px(768.)),
        );

        // No file at all.
        let mark = collect_lines(trace).len();
        let stacks = collect_stacks(trace).len();
        assert!(app.update(|cx| saved_window_bounds(cx, &file)).is_none());
        let lines = collect_lines(trace)[mark..].to_vec();
        assert!(
            lines.contains(
                &"window-bounds-restore file=window.json: DEBUG message=no saved window bounds"
                    .to_string()
            ),
            "missing `no saved window bounds` in {lines:#?}"
        );
        assert_eq!(groups_since(trace, stacks, "window-bounds-restore"), 1);

        // A file that cannot be read: a directory is not valid JSON bytes.
        fs::create_dir(&file).unwrap();
        let before = warnings(trace).len();
        let stacks = collect_stacks(trace).len();
        assert!(app.update(|cx| saved_window_bounds(cx, &file)).is_none());
        assert_one_migration_warning(trace, before);
        assert_eq!(groups_since(trace, stacks, "window-bounds-restore"), 1);
        fs::remove_dir(&file).unwrap();

        // Not valid JSON.
        fs::write(&file, "this is not json").unwrap();
        let before = warnings(trace).len();
        assert!(app.update(|cx| saved_window_bounds(cx, &file)).is_none());
        assert_one_migration_warning(trace, before);
        assert!(!file.exists());
        assert_eq!(
            fs::read_to_string(file.with_file_name("window.json.corrupt.bak")).unwrap(),
            "this is not json"
        );

        // Another version.
        fs::write(
            &file,
            json!({
                "version": 2,
                "display": display_uuid,
                "bounds": {
                    "state": "windowed",
                    "x": f64::from(bounds.origin.x),
                    "y": f64::from(bounds.origin.y),
                    "width": f64::from(bounds.size.width),
                    "height": f64::from(bounds.size.height),
                },
            })
            .to_string(),
        )
        .unwrap();
        let before = warnings(trace).len();
        assert!(app.update(|cx| saved_window_bounds(cx, &file)).is_none());
        assert_one_migration_warning(trace, before);
        let left: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(
            left["version"], 2,
            "a wrong-version file was not left alone"
        );

        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A saved UUID that no screen has returns the saved bounds with no display
// and logs the INFO that the window opens on the primary display.
#[gpui::test]
fn a_saved_uuid_no_screen_has_keeps_its_bounds_without_a_display(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("window.json");
        let app = cx.new_app();
        let bounds = gpui::Bounds::new(
            gpui::point(px(120.), px(80.)),
            gpui::size(px(1024.), px(768.)),
        );
        write_saved(
            &file,
            "00000000-0000-0000-0000-000000000000",
            "windowed",
            bounds,
        );

        let mark = collect_lines(trace).len();
        let stacks = collect_stacks(trace).len();
        assert_eq!(
            app.update(|cx| saved_window_bounds(cx, &file)),
            Some((gpui::WindowBounds::Windowed(bounds), None))
        );
        let lines = collect_lines(trace)[mark..].to_vec();
        assert!(
            lines.iter().any(|line| {
                line.starts_with("window-bounds-restore")
                    && line.contains(": INFO")
                    && line.contains("no screen has the saved UUID")
                    && line.contains("primary display")
            }),
            "missing the INFO inside window-bounds-restore in {lines:#?}"
        );
        assert_eq!(groups_since(trace, stacks, "window-bounds-restore"), 1);
        assert!(warnings(trace).is_empty(), "{:?}", warnings(trace));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// An inactive window's bounds changes are not saved.
#[gpui::test]
fn an_inactive_windows_bounds_changes_are_not_saved(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("window.json");
        let mut app = cx.new_app();
        let window = {
            let __yard_open = app.update(|cx| {
                cx.open_window(
                    gpui::WindowOptions {
                        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                            gpui::point(px(100.), px(60.)),
                            gpui::size(px(800.), px(600.)),
                        ))),
                        ..Default::default()
                    },
                    |_, cx| cx.new(|_| gpui::Empty),
                )
            });
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            app.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            app.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        let any_window = gpui::AnyWindowHandle::from(window);
        let track_file = file.clone();
        any_window
            .update(&mut app, move |_, window, cx| {
                track_window_bounds(window, cx, track_file)
            })
            .unwrap();
        assert!(
            !any_window
                .update(&mut app, |_, window, _| window.is_window_active())
                .unwrap(),
            "the test window opened active"
        );

        let stacks = collect_stacks(trace).len();
        app.simulate_window_resize(any_window, gpui::size(px(860.), px(660.)));
        app.simulate_window_resize(any_window, gpui::size(px(880.), px(680.)));
        app.executor().advance_clock(Duration::from_millis(300));
        assert!(!file.exists(), "an inactive window's change was saved");
        assert_eq!(
            groups_since(trace, stacks, "window-bounds-save"),
            0,
            "a save ran for an inactive window"
        );
        assert!(warnings(trace).is_empty(), "{:?}", warnings(trace));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// Bounds changes while the window is active wait 100 ms and write once:
// several resizes inside the wait join the one queued save. The file holds
// the contract's fields and reads back the same.
#[gpui::test]
fn resizes_inside_the_100_ms_wait_write_the_file_once(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("window.json");
        let mut app = cx.new_app();
        let (display_id, display_uuid) = display_id_and_uuid(&app);
        let window = {
            let __yard_open = app.update(|cx| {
                cx.open_window(
                    gpui::WindowOptions {
                        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                            gpui::point(px(100.), px(60.)),
                            gpui::size(px(800.), px(600.)),
                        ))),
                        ..Default::default()
                    },
                    |_, cx| cx.new(|_| gpui::Empty),
                )
            });
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            app.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            app.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        let any_window = gpui::AnyWindowHandle::from(window);
        let track_file = file.clone();
        any_window
            .update(&mut app, move |_, window, cx| {
                track_window_bounds(window, cx, track_file)
            })
            .unwrap();
        any_window
            .update(&mut app, |_, window, _| window.activate_window())
            .unwrap();
        app.run_until_parked();
        assert!(
            any_window
                .update(&mut app, |_, window, _| window.is_window_active())
                .unwrap(),
            "the test window stayed inactive"
        );
        // Activation itself reports a bounds change; flush whatever it queued.
        app.executor().advance_clock(Duration::from_millis(150));
        if file.exists() {
            fs::remove_file(&file).unwrap();
        }

        // Three resizes inside the wait join one save; nothing is written
        // before the 100 ms are up.
        let stacks = collect_stacks(trace).len();
        for (width, height) in [(900., 700.), (1000., 800.), (1100., 900.)] {
            app.simulate_window_resize(any_window, gpui::size(px(width), px(height)));
        }
        app.executor().advance_clock(Duration::from_millis(99));
        assert!(!file.exists(), "the save wrote before its 100 ms wait");
        app.executor().advance_clock(Duration::from_millis(1));
        assert!(file.exists(), "the queued save did not write");
        assert_eq!(
            groups_since(trace, stacks, "file-write"),
            1,
            "several resizes inside the wait wrote more than once"
        );
        assert_eq!(groups_since(trace, stacks, "window-bounds-save"), 1);

        // The file holds the contract's format and the last bounds.
        let text = fs::read_to_string(&file).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["version"], 1);
        assert_eq!(json["display"], display_uuid);
        assert_eq!(json["bounds"]["state"], "windowed");
        assert_eq!(json["bounds"]["x"], 100.);
        assert_eq!(json["bounds"]["y"], 60.);
        assert_eq!(json["bounds"]["width"], 1100.);
        assert_eq!(json["bounds"]["height"], 900.);
        let saved = app.update(|cx| saved_window_bounds(cx, &file));
        assert_eq!(
            saved,
            Some((
                gpui::WindowBounds::Windowed(gpui::Bounds::new(
                    gpui::point(px(100.), px(60.)),
                    gpui::size(px(1100.), px(900.)),
                )),
                Some(display_id)
            ))
        );
        assert!(warnings(trace).is_empty(), "{:?}", warnings(trace));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}
