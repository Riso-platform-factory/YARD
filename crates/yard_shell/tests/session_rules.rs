#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, IntoElement, TestAppContext, px};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_layout::{Operation, decode};
use yard_log_capture::Trace;
use yard_shell as shell;
use yard_shell::{SessionWindow, new_session_shell, saved_session, track_session};

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-session-rules-{}-{}-{nanos:x}",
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

fn problems(trace: &Trace) -> Vec<(log::Level, String)> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            (record.target.starts_with("yard_shell") || record.target.starts_with("yard_paths"))
                && record.level <= log::Level::Warn
        })
        .map(|record| (record.level, record.message))
        .collect()
}

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME_ONLY,
            fields: trace_text::FieldFormat::KEEP,
            message_quotes: trace_text::Quotes::Keep,
            records: None,
        },
    )
}

fn span_count(trace: &Trace, name: &str) -> usize {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == name)
        .count()
}

fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    yard_log_capture::capture_logs(|trace| test(cx, trace));
}

struct Card;

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
    }
}

// `tour` registers `tour.card`, places a row of cards `a`, `b`, `c`, and
// names `tour.swap`, which shows `c` first.
fn extension(app: &mut TestAppContext) -> shell::Extension {
    app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        host.register(cx, "tour.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
        host.place_root(cx, "root", "yard.row");
        for node in ["a", "b", "c"] {
            host.place(cx, node, "tour.card", "root", "children");
        }
        host.named_layout(cx, "tour.swap", |layout| {
            layout.move_node("c", "root", "children", 0);
        });
        host
    })
}

fn open(app: &mut TestAppContext) -> gpui::WindowHandle<shell::Shell> {
    {
        let __yard_open =
            app.update(|cx| cx.open_window(gpui::WindowOptions::default(), shell::new_shell));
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
    }
}

fn reopen(app: &mut TestAppContext, saved: &SessionWindow) -> gpui::WindowHandle<shell::Shell> {
    {
        let __yard_open = app.update(|cx| {
            let saved = saved.clone();
            cx.open_window(
                gpui::WindowOptions {
                    window_bounds: saved.bounds,
                    display_id: saved.display,
                    ..Default::default()
                },
                move |window, cx| new_session_shell(window, cx, &saved),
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
    }
}

fn activate(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) {
    window
        .update(app, |_, window, _| window.activate_window())
        .unwrap();
    app.run_until_parked();
}

fn hidden(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext, node: &str) -> bool {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| shell::is_hidden(window, cx, node))
        .unwrap()
}

fn shown(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) -> String {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            shell::shown_layout(cx, window).to_string()
        })
        .unwrap()
}

fn inner_bounds(
    window: gpui::WindowHandle<shell::Shell>,
    app: &mut TestAppContext,
) -> gpui::WindowBounds {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, _| window.inner_window_bounds())
        .unwrap()
}

fn settle(app: &mut TestAppContext) {
    app.run_until_parked();
    app.executor().advance_clock(Duration::from_millis(200));
    app.run_until_parked();
}

fn session_json(file: &Path) -> serde_json::Value {
    serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap()
}

fn hide(node: &str) -> serde_json::Value {
    json!([{"op": "hide", "node": node}])
}

// A window whose screen is gone keeps its bounds with no display, logs that it
// opens on the primary display, and keeps its layers.
#[gpui::test]
fn a_window_on_a_screen_that_is_gone_keeps_its_bounds(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("session.json");
        let saved_bounds = gpui::Bounds::new(
            gpui::point(px(333.), px(222.)),
            gpui::size(px(444.), px(321.)),
        );
        fs::write(
            &file,
            json!({
                "version": 1,
                "windows": [{
                    "display": "00000000-0000-0000-0000-000000000000",
                    "bounds": {"state": "windowed", "x": 333., "y": 222., "width": 444., "height": 321.},
                    "layout": "yard.default",
                    "layers": {"yard.default": hide("b")},
                }],
            })
            .to_string(),
        )
        .unwrap();
        let mut app = cx.new_app();
        extension(&mut app);
        let saved = app
            .update(|cx| saved_session(cx, &file))
            .expect("a saved session");
        assert_eq!(saved.len(), 1);
        assert_eq!(
            saved[0].bounds,
            Some(gpui::WindowBounds::Windowed(saved_bounds))
        );
        assert_eq!(saved[0].display, None);
        let lines = collect_lines(trace);
        assert!(
            lines.iter().any(|line| {
                line.starts_with("session-restore: INFO")
                    && line.contains("no screen has the saved UUID")
                    && line.contains("primary display")
            }),
            "{lines:#?}"
        );

        let window = reopen(&mut app, &saved[0]);
        assert_eq!(
            inner_bounds(window, &mut app),
            gpui::WindowBounds::Windowed(saved_bounds)
        );
        activate(window, &mut app);
        assert!(hidden(window, &mut app, "b"));
        assert!(problems(trace).is_empty(), "{:?}", problems(trace));
    });
}

// A window that showed a named layout no longer registered opens with
// `yard.default` and its layer for it, with an `INFO`.
#[gpui::test]
fn a_named_layout_no_longer_registered_opens_with_the_default(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("session.json");
        fs::write(
            &file,
            json!({
                "version": 1,
                "windows": [{
                    "display": null,
                    "bounds": {"state": "windowed", "x": 0., "y": 0., "width": 800., "height": 600.},
                    "layout": "tour.gone",
                    "layers": {"tour.gone": hide("a"), "yard.default": hide("c")},
                }],
            })
            .to_string(),
        )
        .unwrap();
        let mut app = cx.new_app();
        extension(&mut app);
        let saved = app
            .update(|cx| saved_session(cx, &file))
            .expect("a saved session");
        let window = reopen(&mut app, &saved[0]);
        assert_eq!(shown(window, &mut app), "yard.default");
        activate(window, &mut app);
        assert!(hidden(window, &mut app, "c"));
        assert!(!hidden(window, &mut app, "a"));
        let lines = collect_lines(trace);
        assert!(
            lines.iter().any(|line| line.contains(": INFO")
                && line.contains("no named layout")
                && line.contains("tour.gone")),
            "{lines:#?}"
        );
        assert!(problems(trace).is_empty(), "{:?}", problems(trace));
    });
}

// Three windows are saved in the order they opened and restored in it,
// each with its own layout and layer.
#[gpui::test]
fn three_windows_are_saved_and_restored_in_order(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("session.json");
        let mut app = cx.new_app();
        let host = extension(&mut app);
        let layouts = temp.path().join("layouts");
        app.update(|cx| {
            shell::set_named_layout_files(cx, move |name| layouts.join(format!("{name}.json")));
            track_session(cx, file.clone());
        });
        let mut windows = Vec::new();
        for node in ["a", "b", "c"] {
            let window = open(&mut app);
            activate(window, &mut app);
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    host.set_hidden(window, cx, node, true)
                })
                .unwrap();
            windows.push(window);
        }
        gpui::AnyWindowHandle::from(windows[1])
            .update(&mut app, |_, window, cx| {
                host.show_layout(window, cx, "tour.swap")
            })
            .unwrap();
        settle(&mut app);

        let json = session_json(&file);
        assert_eq!(json["windows"].as_array().unwrap().len(), 3, "{json}");
        let saved = app
            .update(|cx| saved_session(cx, &file))
            .expect("a saved session");
        assert_eq!(
            saved
                .iter()
                .map(|window| window.layout.as_str())
                .collect::<Vec<_>>(),
            ["yard.default", "tour.swap", "yard.default"]
        );

        let mut restart = cx.new_app();
        extension(&mut restart);
        let reopened = saved
            .iter()
            .map(|window| reopen(&mut restart, window))
            .collect::<Vec<_>>();
        for (window, (layout, node)) in reopened.into_iter().zip([
            ("yard.default", "a"),
            ("tour.swap", ""),
            ("yard.default", "c"),
        ]) {
            assert_eq!(shown(window, &mut restart), layout);
            activate(window, &mut restart);
            for other in ["a", "b", "c"] {
                assert_eq!(
                    hidden(window, &mut restart, other),
                    other == node,
                    "{layout} {other}"
                );
            }
        }
        assert!(problems(trace).is_empty(), "{:?}", problems(trace));
    });
}

// A session written while the main window's saves wait — `window.json`
// waits its 100 ms and the session too — holds what `layout.json` and
// `window.json` hold when the application quits.
#[gpui::test]
fn a_session_written_while_a_save_waits_matches_the_main_window_files(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("session.json");
        let layout = temp.path().join("layout.json");
        let window_file = temp.path().join("window.json");
        let mut app = cx.new_app();
        let host = extension(&mut app);
        app.update(|cx| {
            shell::set_layout_file(cx, layout.clone());
            track_session(cx, file.clone());
        });
        let main = open(&mut app);
        activate(main, &mut app);
        main.update(&mut app, |_, window, cx| {
            yard_shell::track_window_bounds(window, cx, window_file.clone())
        })
        .unwrap();
        settle(&mut app);

        gpui::AnyWindowHandle::from(main)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true)
            })
            .unwrap();
        app.simulate_window_resize(
            gpui::AnyWindowHandle::from(main),
            gpui::size(px(700.), px(500.)),
        );
        app.run_until_parked();
        // Both the layout and the session are waiting when quit begins.
        assert!(!layout.exists());
        assert_eq!(
            session_json(&file)["windows"][0]["layers"]["yard.default"],
            json!([])
        );

        app.quit();
        let ops: Vec<Operation> = decode(&fs::read_to_string(&layout).unwrap()).unwrap();
        assert_eq!(ops.len(), 1);
        assert!(
            matches!(&ops[0], Operation::SetHidden { node, hidden: true } if node.as_str() == "b")
        );
        let session = session_json(&file);
        let saved_window = session_json(&window_file);
        assert_eq!(session["windows"][0]["bounds"], saved_window["bounds"]);
        assert_eq!(saved_window["bounds"]["width"], 700.);
        assert_eq!(session["windows"][0]["layers"]["yard.default"], hide("b"));
        assert!(problems(trace).is_empty(), "{:?}", problems(trace));
    });
}

// A window closed while another remains leaves the session; the last one
// stays in it, with its bounds and layers, since closing it quits.
#[gpui::test]
fn closing_the_last_window_keeps_it_in_the_session(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("session.json");
        let mut app = cx.new_app();
        let host = extension(&mut app);
        app.update(|cx| track_session(cx, file.clone()));
        let open_at = |app: &mut TestAppContext, x: f32| {
            let __yard_open = app.update(|cx| {
                cx.open_window(
                    gpui::WindowOptions {
                        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                            gpui::point(px(x), px(90.)),
                            gpui::size(px(640.), px(480.)),
                        ))),
                        ..Default::default()
                    },
                    shell::new_shell,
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
        let first = open_at(&mut app, 100.);
        activate(first, &mut app);
        gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        let second = open_at(&mut app, 300.);
        activate(second, &mut app);
        gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true)
            })
            .unwrap();
        settle(&mut app);
        assert_eq!(session_json(&file)["windows"].as_array().unwrap().len(), 2);

        first
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        settle(&mut app);
        let windows = session_json(&file)["windows"].clone();
        assert_eq!(windows.as_array().unwrap().len(), 1, "{windows}");
        assert_eq!(windows[0]["bounds"]["x"], 300.);

        second
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        settle(&mut app);
        let windows = session_json(&file)["windows"].clone();
        assert_eq!(windows.as_array().unwrap().len(), 1, "{windows}");
        assert_eq!(windows[0]["bounds"]["x"], 300.);
        assert_eq!(windows[0]["bounds"]["width"], 640.);
        assert_eq!(windows[0]["layout"], "yard.default");
        assert_eq!(windows[0]["layers"]["yard.default"], hide("b"));

        // The quit that follows still lists it.
        app.quit();
        let windows = session_json(&file)["windows"].clone();
        assert_eq!(windows.as_array().unwrap().len(), 1, "{windows}");
        assert_eq!(windows[0]["layers"]["yard.default"], hide("b"));
        assert!(problems(trace).is_empty(), "{:?}", problems(trace));
    });
}

// A window opened from the session keeps the session's layer for every
// named layout: switching to one uses it, inside `layout-restore`, even
// when the layout's file holds another layer.
#[gpui::test]
fn a_switch_uses_the_session_layer_not_the_file(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("session.json");
        let layouts = temp.path().join("layouts");
        fs::create_dir_all(&layouts).unwrap();
        fs::write(
            layouts.join("tour.swap.json"),
            json!({"version": 1, "operations": hide("a")}).to_string(),
        )
        .unwrap();
        fs::write(
            &file,
            json!({
                "version": 1,
                "windows": [{
                    "display": null,
                    "bounds": {"state": "windowed", "x": 0., "y": 0., "width": 800., "height": 600.},
                    "layout": "yard.default",
                    "layers": {"yard.default": [], "tour.swap": hide("b")},
                }],
            })
            .to_string(),
        )
        .unwrap();
        let mut app = cx.new_app();
        let host = extension(&mut app);
        app.update(|cx| {
            shell::set_layout_file(cx, temp.path().join("layout.json"));
            shell::set_named_layout_files(cx, move |name| layouts.join(format!("{name}.json")));
        });
        let saved = app
            .update(|cx| saved_session(cx, &file))
            .expect("a saved session");
        // The first window is the main window, which has files of its own.
        let window = reopen(&mut app, &saved[0]);
        activate(window, &mut app);
        let mark = collect_lines(trace).len();
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.show_layout(window, cx, "tour.swap")
            })
            .unwrap();
        assert_eq!(shown(window, &mut app), "tour.swap");
        assert!(
            hidden(window, &mut app, "b"),
            "the session's layer did not apply"
        );
        assert!(!hidden(window, &mut app, "a"), "the file's layer applied");
        let lines = collect_lines(trace)[mark..].to_vec();
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("layout-restore: DEBUG")
                    && line.contains("applied=1")),
            "{lines:#?}"
        );
        assert!(problems(trace).is_empty(), "{:?}", problems(trace));
    });
}

// A window the session cannot read is left out of a save with a `WARN`,
// once in the diagnostic log however many saves leave it out.
#[gpui::test]
fn a_window_the_session_cannot_read_is_left_out_with_a_warning(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("session.json");
        let mut app = cx.new_app();
        let host = extension(&mut app);
        app.update(|cx| track_session(cx, file.clone()));
        let first = open(&mut app);
        activate(first, &mut app);
        // The second window's shell outlives its window: the session still
        // lists it, and cannot read it.
        let kept_shell = std::rc::Rc::new(std::cell::RefCell::new(None));
        let keep = kept_shell.clone();
        let second = {
            let __yard_open = app.update(|cx| {
                cx.open_window(gpui::WindowOptions::default(), move |window, cx| {
                    *keep.borrow_mut() = Some(shell::new_shell(window, cx));
                    cx.new(|_| Card)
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
        second
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        settle(&mut app);
        assert_eq!(session_json(&file)["windows"].as_array().unwrap().len(), 1);
        let warnings = problems(trace);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings[0].1.contains("left out of the session"),
            "{warnings:?}"
        );

        activate(first, &mut app);
        gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        settle(&mut app);
        assert_eq!(problems(trace).len(), 1, "{:?}", problems(trace));
        let lines = collect_lines(trace);
        assert!(
            lines
                .iter()
                .any(|line| line.contains(": WARN") && line.contains("left out of the session")),
            "{lines:#?}"
        );
        assert!(kept_shell.borrow().is_some());
    });
}

// A failed session save leaves the newest state pending; the next change
// writes it once the obstruction is gone.
#[gpui::test]
fn a_failed_session_save_is_written_at_the_next_change(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("session.json");
        let mut app = cx.new_app();
        let host = extension(&mut app);
        app.update(|cx| track_session(cx, file.clone()));
        let window = open(&mut app);
        activate(window, &mut app);
        settle(&mut app);
        if file.exists() {
            fs::remove_file(&file).unwrap();
        }
        // A directory at the target path blocks `write_atomic`'s rename on
        // macOS, Linux, and Windows alike.
        fs::create_dir(&file).unwrap();
        let before = problems(trace).len();

        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true)
            })
            .unwrap();
        settle(&mut app);
        assert!(file.is_dir(), "obstruction should still be in place");
        let warnings = problems(trace)[before..].to_vec();
        assert_eq!(warnings.len(), 1, "{warnings:?}");

        fs::remove_dir(&file).unwrap();
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "c", true)
            })
            .unwrap();
        settle(&mut app);
        assert!(
            file.is_file(),
            "the session change after a failed write did not save"
        );
        assert_eq!(
            session_json(&file)["windows"][0]["layers"]["yard.default"],
            json!([
                {"op": "hide", "node": "b"},
                {"op": "hide", "node": "c"},
            ])
        );
        assert_eq!(problems(trace).len() - before, 1, "{:?}", problems(trace));
    });
}

// A failed session save is not counted as written: once the obstruction is
// gone, quitting flushes that state to `session.json`.
#[gpui::test]
fn a_failed_session_save_is_written_by_the_flush_on_quit(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("session.json");
        let mut app = cx.new_app();
        let host = extension(&mut app);
        app.update(|cx| track_session(cx, file.clone()));
        let window = open(&mut app);
        activate(window, &mut app);
        settle(&mut app);
        if file.exists() {
            fs::remove_file(&file).unwrap();
        }
        // A directory at the target path blocks `write_atomic`'s rename on
        // macOS, Linux, and Windows alike.
        fs::create_dir(&file).unwrap();
        let before = problems(trace).len();

        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true)
            })
            .unwrap();
        settle(&mut app);
        assert!(file.is_dir(), "obstruction should still be in place");
        let warnings = problems(trace)[before..].to_vec();
        assert_eq!(warnings.len(), 1, "{warnings:?}");

        fs::remove_dir(&file).unwrap();
        app.quit();
        app.run_until_parked();
        assert!(
            file.is_file(),
            "the failed session save was not written by the flush on quit"
        );
        assert_eq!(
            session_json(&file)["windows"][0]["layers"]["yard.default"],
            hide("b")
        );
        assert_eq!(problems(trace).len() - before, 1, "{:?}", problems(trace));
    });
}

// A change made while a background session save has been spawned is written
// after it finishes, so the file ends with the newest state.
#[gpui::test]
fn a_change_during_a_save_is_written_after_it(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("session.json");
        let mut app = cx.new_app();
        let host = extension(&mut app);
        app.update(|cx| track_session(cx, file.clone()));
        let window = open(&mut app);
        activate(window, &mut app);
        settle(&mut app);
        if file.exists() {
            fs::remove_file(&file).unwrap();
        }
        let saves_before = span_count(trace, "session-save");

        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        app.run_until_parked();
        let executor = app.executor();
        for _ in 0..50 {
            if span_count(trace, "session-save") > saves_before {
                break;
            }
            if !executor.tick() {
                assert!(
                    executor
                        .dispatcher()
                        .as_test()
                        .unwrap()
                        .advance_clock_to_next_timer(),
                    "timed out waiting for the first session save to start"
                );
            }
        }
        assert_eq!(span_count(trace, "session-save"), saves_before + 1);
        assert!(
            !file.exists(),
            "the first background save has already written before the second change"
        );

        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true)
            })
            .unwrap();
        settle(&mut app);
        assert!(file.is_file(), "the follow-up session save did not write");
        assert_eq!(span_count(trace, "session-save"), saves_before + 2);
        assert_eq!(
            session_json(&file)["windows"][0]["layers"]["yard.default"],
            json!([
                {"op": "hide", "node": "a"},
                {"op": "hide", "node": "b"},
            ])
        );
        assert!(problems(trace).is_empty(), "{:?}", problems(trace));
    });
}
