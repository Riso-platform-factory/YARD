#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, TestAppContext, px};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_log_capture::Trace;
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
            "yard-shell-window-bounds-rules-{}-{}-{nanos:x}",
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

fn at_level(trace: &Trace, level: log::Level) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            (record.target.starts_with("yard_shell") || record.target.starts_with("yard_paths"))
                && record.level == level
        })
        .map(|record| record.message)
        .collect()
}

fn trace_lines(trace: &Trace) -> Vec<String> {
    trace
        .lines()
        .into_iter()
        .filter(|line| line.target.starts_with("yard_shell"))
        .map(|line| {
            let mut out = format!("{}", line.level);
            if !line.message.is_empty() {
                out.push_str(&format!(" message={}", line.message));
            }
            for (k, v) in &line.fields {
                out.push(' ');
                out.push_str(&trace_text::format_field(
                    k,
                    v,
                    trace_text::FieldFormat::KEEP,
                ));
            }
            out
        })
        .collect()
}

fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    yard_log_capture::capture_logs(|trace| test(cx, trace));
}

fn last_width(file: &Path) -> serde_json::Value {
    let json: serde_json::Value = serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
    json["bounds"]["width"].clone()
}

fn display_id_and_uuid(app: &TestAppContext) -> (gpui::DisplayId, String) {
    app.update(|cx| {
        let display = cx.displays().into_iter().next().unwrap();
        (display.id(), display.uuid().unwrap().to_string())
    })
}

// Opens a window at `bounds`, tracks it into `file`, activates it, and lets
// whatever the activation queued finish, so that the next change starts a
// fresh save.
fn tracked_active_window(
    app: &mut TestAppContext,
    bounds: gpui::Bounds<gpui::Pixels>,
    file: &Path,
) -> gpui::AnyWindowHandle {
    let window = {
        let __yard_open = app.update(|cx| {
            cx.open_window(
                gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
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
    let window = gpui::AnyWindowHandle::from(window);
    let track_file = file.to_path_buf();
    window
        .update(app, move |_, window, cx| {
            track_window_bounds(window, cx, track_file)
        })
        .unwrap();
    window
        .update(app, |_, window, _| window.activate_window())
        .unwrap();
    app.run_until_parked();
    app.executor().advance_clock(Duration::from_millis(150));
    window
}

// A save that cannot write is a WARN, and the next change tries again.
#[gpui::test]
fn a_failed_write_warns_and_the_next_change_tries_again(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        // The file's folder is a file, so the write cannot create it.
        let blocker = temp.path().join("data");
        fs::write(&blocker, "not a folder").unwrap();
        let file = blocker.join("window.json");
        let mut app = cx.new_app();
        let bounds = gpui::Bounds::new(
            gpui::point(px(100.), px(60.)),
            gpui::size(px(800.), px(600.)),
        );
        let window = tracked_active_window(&mut app, bounds, &file);
        let warns_before = at_level(trace, log::Level::Warn).len();

        app.simulate_window_resize(window, gpui::size(px(900.), px(700.)));
        app.executor().advance_clock(Duration::from_millis(100));
        assert_eq!(
            at_level(trace, log::Level::Warn).len() - warns_before,
            1,
            "{:?}",
            &at_level(trace, log::Level::Warn)[warns_before..]
        );
        assert!(!file.exists());

        fs::remove_file(&blocker).unwrap();
        app.simulate_window_resize(window, gpui::size(px(950.), px(720.)));
        app.executor().advance_clock(Duration::from_millis(100));
        assert!(
            file.exists(),
            "the change after a failed write did not save"
        );
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(json["bounds"]["width"], 950.);
        assert_eq!(at_level(trace, log::Level::Warn).len() - warns_before, 1);
        assert!(at_level(trace, log::Level::Error).is_empty());
    });
}

// A screen left of and above the main one gives negative coordinates; they
// are saved and read back as they are.
#[gpui::test]
fn negative_coordinates_are_saved_and_read_back(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("window.json");
        let mut app = cx.new_app();
        let (display_id, display_uuid) = display_id_and_uuid(&app);
        let bounds = gpui::Bounds::new(
            gpui::point(px(-1440.), px(-200.)),
            gpui::size(px(800.), px(600.)),
        );
        let window = tracked_active_window(&mut app, bounds, &file);
        if file.exists() {
            fs::remove_file(&file).unwrap();
        }

        app.simulate_window_resize(window, gpui::size(px(820.), px(610.)));
        app.executor().advance_clock(Duration::from_millis(100));
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(json["display"], display_uuid);
        assert_eq!(json["bounds"]["x"], -1440.);
        assert_eq!(json["bounds"]["y"], -200.);

        let saved = app.update(|cx| saved_window_bounds(cx, &file));
        assert_eq!(
            saved,
            Some((
                gpui::WindowBounds::Windowed(gpui::Bounds::new(
                    gpui::point(px(-1440.), px(-200.)),
                    gpui::size(px(820.), px(610.)),
                )),
                Some(display_id)
            ))
        );
        assert!(at_level(trace, log::Level::Warn).is_empty());
        assert!(at_level(trace, log::Level::Error).is_empty());
    });
}

// Fields the format does not name are ignored, at the top and in `bounds`.
#[gpui::test]
fn a_file_with_extra_fields_is_read(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("window.json");
        let app = cx.new_app();
        let (display_id, display_uuid) = display_id_and_uuid(&app);
        fs::write(
            &file,
            json!({
                "version": 1,
                "display": display_uuid,
                "note": "written by hand",
                "bounds": {
                    "state": "maximized",
                    "x": 10.,
                    "y": 20.,
                    "width": 640.,
                    "height": 480.,
                    "scale": 2,
                },
            })
            .to_string(),
        )
        .unwrap();

        let saved = app.update(|cx| saved_window_bounds(cx, &file));
        assert_eq!(
            saved,
            Some((
                gpui::WindowBounds::Maximized(gpui::Bounds::new(
                    gpui::point(px(10.), px(20.)),
                    gpui::size(px(640.), px(480.)),
                )),
                Some(display_id)
            ))
        );
        assert!(at_level(trace, log::Level::Warn).is_empty());
        assert!(at_level(trace, log::Level::Error).is_empty());
    });
}

// The last bounds of a burst of changes are written, and a change after the
// write queues another save.
#[gpui::test]
fn the_last_bounds_are_written_and_a_later_change_saves_again(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("window.json");
        let mut app = cx.new_app();
        let bounds = gpui::Bounds::new(
            gpui::point(px(100.), px(60.)),
            gpui::size(px(800.), px(600.)),
        );
        let window = tracked_active_window(&mut app, bounds, &file);
        if file.exists() {
            fs::remove_file(&file).unwrap();
        }

        for width in [810., 820., 830., 840.] {
            app.simulate_window_resize(window, gpui::size(px(width), px(600.)));
            app.executor().advance_clock(Duration::from_millis(20));
        }
        app.executor().advance_clock(Duration::from_millis(100));
        app.run_until_parked();
        assert_eq!(last_width(&file), 840.);

        app.simulate_window_resize(window, gpui::size(px(870.), px(600.)));
        app.executor().advance_clock(Duration::from_millis(100));
        app.run_until_parked();
        assert_eq!(
            last_width(&file),
            870.,
            "a change after the write did not save"
        );
        assert!(at_level(trace, log::Level::Warn).is_empty());
        assert!(at_level(trace, log::Level::Error).is_empty());
    });
}

// A change while the window is not active is a trace line with
// `active=false`; a change while a save waits is one with `active=true`.
#[gpui::test]
fn bounds_changes_that_start_no_save_are_trace_lines(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("window.json");
        let mut app = cx.new_app();
        let window = {
            let __yard_open = app.update(|cx| {
                cx.open_window(gpui::WindowOptions::default(), |_, cx| {
                    cx.new(|_| gpui::Empty)
                })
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
        let window = gpui::AnyWindowHandle::from(window);
        let track_file = file.to_path_buf();
        window
            .update(&mut app, move |_, window, cx| {
                track_window_bounds(window, cx, track_file)
            })
            .unwrap();
        app.simulate_window_resize(window, gpui::size(px(700.), px(500.)));
        assert!(
            trace_lines(trace)
                .contains(&"TRACE message=window bounds changed active=false".to_string()),
            "{:#?}",
            trace_lines(trace)
        );

        window
            .update(&mut app, |_, window, _| window.activate_window())
            .unwrap();
        app.run_until_parked();
        app.simulate_window_resize(window, gpui::size(px(710.), px(510.)));
        app.simulate_window_resize(window, gpui::size(px(720.), px(520.)));
        assert!(
            trace_lines(trace)
                .contains(&"TRACE message=window bounds changed active=true".to_string()),
            "{:#?}",
            trace_lines(trace)
        );
        app.executor().advance_clock(Duration::from_millis(150));
    });
}

// A window closed while its save waits writes the last bounds before it
// goes, without waiting for the 100 ms.
#[gpui::test]
fn closing_with_a_save_waiting_writes_the_last_bounds(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("window.json");
        let mut app = cx.new_app();
        let bounds = gpui::Bounds::new(
            gpui::point(px(100.), px(60.)),
            gpui::size(px(800.), px(600.)),
        );
        let window = tracked_active_window(&mut app, bounds, &file);
        if file.exists() {
            fs::remove_file(&file).unwrap();
        }

        app.simulate_window_resize(window, gpui::size(px(900.), px(700.)));
        window
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        // Run what is ready without moving the clock, so the 100 ms wait
        // never ends and only the close can write.
        while app.executor().tick() {}
        assert!(
            file.exists(),
            "closing with a save waiting did not write it"
        );
        assert_eq!(last_width(&file), 900.);
        assert!(at_level(trace, log::Level::Warn).is_empty());
        assert!(at_level(trace, log::Level::Error).is_empty());
    });
}

// The application quits while a save waits: the save is written before the
// quit returns, and only once, though the window then closes too.
#[gpui::test]
fn quitting_with_a_save_waiting_writes_the_last_bounds_once(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("window.json");
        let mut app = cx.new_app();
        let bounds = gpui::Bounds::new(
            gpui::point(px(100.), px(60.)),
            gpui::size(px(800.), px(600.)),
        );
        let window = tracked_active_window(&mut app, bounds, &file);
        if file.exists() {
            fs::remove_file(&file).unwrap();
        }
        let saved_before = trace_lines(trace)
            .iter()
            .filter(|line| line.contains("message=saved"))
            .count();

        app.simulate_window_resize(window, gpui::size(px(910.), px(710.)));
        app.quit();
        assert!(
            file.exists(),
            "quitting with a save waiting did not write it"
        );
        assert_eq!(last_width(&file), 910.);

        while app.executor().tick() {}
        let lines = trace_lines(trace);
        let saved = lines
            .iter()
            .filter(|line| line.contains("message=saved"))
            .count();
        assert_eq!(saved - saved_before, 1, "{lines:#?}");
        assert!(at_level(trace, log::Level::Warn).is_empty());
        assert!(at_level(trace, log::Level::Error).is_empty());
    });
}

// A failed bounds save is not counted as written: once the obstruction is
// gone, quitting flushes that state to `window.json`.
#[gpui::test]
fn a_failed_bounds_save_is_written_by_the_flush_on_quit(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("window.json");
        let mut app = cx.new_app();
        let bounds = gpui::Bounds::new(
            gpui::point(px(100.), px(60.)),
            gpui::size(px(800.), px(600.)),
        );
        let window = tracked_active_window(&mut app, bounds, &file);
        app.run_until_parked();
        if file.exists() {
            fs::remove_file(&file).unwrap();
        }
        // A directory at the target path blocks `write_atomic`'s rename on
        // macOS, Linux, and Windows alike.
        fs::create_dir(&file).unwrap();
        let warns_before = at_level(trace, log::Level::Warn).len();

        app.simulate_window_resize(window, gpui::size(px(900.), px(700.)));
        app.executor().advance_clock(Duration::from_millis(100));
        app.run_until_parked();
        assert!(file.is_dir(), "obstruction should still be in place");
        assert_eq!(
            at_level(trace, log::Level::Warn).len() - warns_before,
            1,
            "{:?}",
            &at_level(trace, log::Level::Warn)[warns_before..]
        );

        fs::remove_dir(&file).unwrap();
        app.quit();
        app.run_until_parked();
        assert!(
            file.is_file(),
            "the failed bounds save was not written by the flush on quit"
        );
        assert_eq!(last_width(&file), 900.);
        assert_eq!(at_level(trace, log::Level::Warn).len() - warns_before, 1);
        assert!(at_level(trace, log::Level::Error).is_empty());
    });
}

// A failed bounds save leaves the newest state pending; the next change
// writes it once the obstruction is gone.
#[gpui::test]
fn a_failed_bounds_save_is_written_at_the_next_change(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("window.json");
        let mut app = cx.new_app();
        let bounds = gpui::Bounds::new(
            gpui::point(px(100.), px(60.)),
            gpui::size(px(800.), px(600.)),
        );
        let window = tracked_active_window(&mut app, bounds, &file);
        app.run_until_parked();
        if file.exists() {
            fs::remove_file(&file).unwrap();
        }
        // A directory at the target path blocks `write_atomic`'s rename on
        // macOS, Linux, and Windows alike.
        fs::create_dir(&file).unwrap();
        let warns_before = at_level(trace, log::Level::Warn).len();

        app.simulate_window_resize(window, gpui::size(px(900.), px(700.)));
        app.executor().advance_clock(Duration::from_millis(100));
        app.run_until_parked();
        assert!(file.is_dir(), "obstruction should still be in place");
        assert_eq!(
            at_level(trace, log::Level::Warn).len() - warns_before,
            1,
            "{:?}",
            &at_level(trace, log::Level::Warn)[warns_before..]
        );

        fs::remove_dir(&file).unwrap();
        app.simulate_window_resize(window, gpui::size(px(950.), px(720.)));
        app.executor().advance_clock(Duration::from_millis(100));
        app.run_until_parked();
        assert!(
            file.is_file(),
            "the bounds change after a failed write did not save"
        );
        assert_eq!(last_width(&file), 950.);
        assert_eq!(at_level(trace, log::Level::Warn).len() - warns_before, 1);
        assert!(at_level(trace, log::Level::Error).is_empty());
    });
}
