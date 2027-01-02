#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext, px};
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
            "yard-shell-session-{}-{}-{nanos:x}",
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

fn is_session_diag_target(target: &str) -> bool {
    target.starts_with("yard_shell")
        || target.starts_with("yard_paths")
        || target.starts_with("yard_migrate")
}

fn is_session_trace_target(target: &str) -> bool {
    target.starts_with("yard_shell") || target.starts_with("yard_paths")
}

fn diag_records(trace: &Trace) -> Vec<(log::Level, String, String)> {
    trace
        .records()
        .into_iter()
        .filter(|record| is_session_diag_target(&record.target))
        .map(|record| (record.level, record.target, record.message))
        .collect()
}

fn warnings(trace: &Trace) -> Vec<(String, String)> {
    diag_records(trace)
        .into_iter()
        .filter(|(level, _, _)| *level == log::Level::Warn)
        .map(|(_, target, message)| (target, message))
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
    diag_records(trace)
        .into_iter()
        .filter(|(level, _, _)| *level == log::Level::Error)
        .map(|(_, _, message)| message)
        .collect()
}

fn format_field(name: &str, value: &str) -> String {
    trace_text::format_field(name, value, trace_text::FieldFormat::KEEP_PATHS)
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

fn collect_traces(trace: &Trace) -> Vec<String> {
    trace
        .lines()
        .into_iter()
        .filter(|line| is_session_trace_target(&line.target) && line.level == tracing::Level::TRACE)
        .map(|line| {
            let mut out = String::new();
            if !line.message.is_empty() {
                out.push_str(&format!(" message={}", line.message));
            }
            for (k, v) in &line.fields {
                out.push(' ');
                out.push_str(&format_field(k, v));
            }
            out
        })
        .collect()
}

fn group_count(trace: &Trace, mark: usize, prefix: &str) -> usize {
    trace.groups()[mark..]
        .iter()
        .filter(|group| is_session_trace_target(&group.target) && group.name.starts_with(prefix))
        .count()
}

fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    yard_log_capture::capture_logs(|trace| test(cx, trace));
}

// A card fills the zone its container gives it and is found as `CARD-<node>`.
struct Card {
    node: String,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

// `host` registers `tour.card`, places the default `yard.row` of three
// cards, and names `tour.swap`, which shows `c` first.
fn extension(app: &mut TestAppContext) -> shell::Extension {
    app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        host.register(cx, "tour.card", &[], |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
            })
            .into()
        });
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

// The files the main window keeps for itself, under `data`: `layout.json`
// and the named layouts' files under `layouts`. Returns `layout.json`'s
// path.
fn layout_files(app: &mut TestAppContext, data: &Path) -> PathBuf {
    let layout = data.join("layout.json");
    let layouts = data.join("layouts");
    let path = layout.clone();
    app.update(|cx| {
        shell::set_layout_file(cx, layout);
        shell::set_named_layout_files(cx, move |name| layouts.join(format!("{name}.json")));
    });
    path
}

// A window opened as the startup opens one: `new_shell` on the given
// windowed bounds.
fn open_at(
    app: &mut TestAppContext,
    bounds: gpui::Bounds<gpui::Pixels>,
) -> gpui::WindowHandle<shell::Shell> {
    {
        let __yard_open = app.update(|cx| {
            cx.open_window(
                gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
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
    }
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

// The window the startup opens for `saved`: a root built by
// `new_session_shell` on a window with the saved bounds and display.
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

fn show_layout(
    window: gpui::WindowHandle<shell::Shell>,
    app: &mut TestAppContext,
    host: &shell::Extension,
    name: &str,
) {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| host.show_layout(window, cx, name))
        .unwrap();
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

fn layer_len(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) -> usize {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| shell::user_layer_len(window, cx))
        .unwrap()
}

fn saved_ops(layout_path: &Path) -> Vec<Operation> {
    decode(&fs::read_to_string(layout_path).unwrap()).unwrap()
}

fn is_hide(operation: &Operation, node: &str) -> bool {
    matches!(operation, Operation::SetHidden { node: id, hidden: true } if id.as_str() == node)
}

fn display_id_and_uuid(app: &TestAppContext) -> (gpui::DisplayId, String) {
    app.update(|cx| {
        let display = cx.displays().into_iter().next().unwrap();
        (display.id(), display.uuid().unwrap().to_string())
    })
}

// The `windows` array of the saved session file.
fn session_windows(file: &Path) -> Vec<serde_json::Value> {
    let json: serde_json::Value = serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
    json["windows"]
        .as_array()
        .unwrap_or_else(|| panic!("no `windows` in {json}"))
        .clone()
}

// The changes made so far reach the file: deferred layout work runs, the
// 100 ms wait of a save passes, and the write itself finishes.
fn settle(app: &mut TestAppContext) {
    app.run_until_parked();
    app.executor().advance_clock(Duration::from_millis(200));
    app.run_until_parked();
}

// Renames the node of every operation on `node` to `gone`, wherever the
// session keeps the saved operations.
fn refuse_op(value: &mut serde_json::Value, node: &str) {
    match value {
        serde_json::Value::Object(map) => {
            if map.contains_key("op")
                && map.get("node").and_then(serde_json::Value::as_str) == Some(node)
            {
                map.insert("node".into(), "gone".into());
            }
            for (_, value) in map.iter_mut() {
                refuse_op(value, node);
            }
        }
        serde_json::Value::Array(items) => {
            for value in items {
                refuse_op(value, node);
            }
        }
        _ => {}
    }
}

// Two windows rearranged differently — different bounds, different layers,
// and different named layouts — are written to the session and read back
// the same: the file's `windows`, in opening order, each hold their
// `bounds` and `display` as `window.json` holds them, the named layout the
// window showed, and its user layer for each named layout it has shown. At
// the next start each window opens again in order, the first as the main
// window; the session, not `layout.json`, gives the restored layers.
#[gpui::test]
fn windows_with_bounds_display_layouts_and_layers_are_written_and_read_back_the_same(
    cx: &mut TestAppContext,
) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("session.json");
        let mut app = cx.new_app();
        layout_files(&mut app, temp.path());
        let host = extension(&mut app);
        app.update(|cx| track_session(cx, file.clone()));
        let (display_id, display_uuid) = display_id_and_uuid(&app);

        // The first window hides `a` on `yard.default`; the second hides `c`
        // there, switches to `tour.swap`, and hides `b`: the second window
        // has shown two named layouts, each with its own layer.
        let first_bounds = gpui::Bounds::new(
            gpui::point(px(120.), px(80.)),
            gpui::size(px(900.), px(600.)),
        );
        let second_bounds = gpui::Bounds::new(
            gpui::point(px(200.), px(140.)),
            gpui::size(px(700.), px(500.)),
        );
        // `simulate_window_resize` keeps the window's place: the bounds the
        // second window is saved with.
        let second_resized = gpui::size(px(640.), px(460.));
        let second_saved = gpui::Bounds::new(second_bounds.origin, second_resized);
        let first = open_at(&mut app, first_bounds);
        activate(first, &mut app);
        gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        let second = open_at(&mut app, second_bounds);
        activate(second, &mut app);
        gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "c", true)
            })
            .unwrap();
        show_layout(second, &mut app, &host, "tour.swap");
        gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true)
            })
            .unwrap();
        // A resize keeps the window's place and changes its size; the
        // bounds change saves the session like any change does.
        app.simulate_window_resize(gpui::AnyWindowHandle::from(second), second_resized);
        settle(&mut app);

        // The file: `version` 1 and `windows` in opening order, each with
        // `bounds` and `display` as `window.json` holds them.
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(json["version"], 1);
        let windows = json["windows"]
            .as_array()
            .unwrap_or_else(|| panic!("no `windows` in {json}"));
        assert_eq!(windows.len(), 2, "{json}");
        for (window, bounds) in windows.iter().zip([first_bounds, second_saved]) {
            assert_eq!(window["display"], display_uuid, "{window}");
            assert_eq!(window["bounds"]["state"], "windowed", "{window}");
            assert_eq!(
                window["bounds"]["x"],
                f64::from(bounds.origin.x),
                "{window}"
            );
            assert_eq!(
                window["bounds"]["y"],
                f64::from(bounds.origin.y),
                "{window}"
            );
            assert_eq!(
                window["bounds"]["width"],
                f64::from(bounds.size.width),
                "{window}"
            );
            assert_eq!(
                window["bounds"]["height"],
                f64::from(bounds.size.height),
                "{window}"
            );
        }
        // Each entry keeps the named layouts the window has shown: the
        // first stayed on `yard.default`; the second shows `tour.swap` and
        // had shown `yard.default` before it.
        assert!(
            windows[0].to_string().contains("yard.default"),
            "{windows:?}"
        );
        let second_window = windows[1].to_string();
        assert!(second_window.contains("tour.swap"), "{second_window}");
        assert!(second_window.contains("yard.default"), "{second_window}");

        // Read back: two `SessionWindow`s in opening order, each with the
        // bounds it opened with and the screen the saved UUID names.
        let saved = app
            .update(|cx| saved_session(cx, &file))
            .expect("a saved session");
        assert_eq!(saved.len(), 2);
        assert_eq!(
            saved[0].bounds,
            Some(gpui::WindowBounds::Windowed(first_bounds))
        );
        assert_eq!(saved[0].display, Some(display_id));
        assert_eq!(
            saved[1].bounds,
            Some(gpui::WindowBounds::Windowed(second_saved))
        );
        assert_eq!(saved[1].display, Some(display_id));

        // On screens that do not have the saved screen's UUID, every window
        // keeps its saved bounds with no display, so startup can fit it onto
        // the primary display. GPUI 0.3 derives TestDisplay's UUID from
        // DisplayId(1) deterministically across test apps, so rewrite the
        // saved UUID in a copy to simulate a different screen.
        let other_file = temp.path().join("other_screen.json");
        fs::write(
            &other_file,
            fs::read_to_string(&file)
                .unwrap()
                .replace(&display_uuid, "00000000-0000-0000-0000-000000000000"),
        )
        .unwrap();
        let mut restart = cx.new_app();
        let saved = restart
            .update(|cx| saved_session(cx, &other_file))
            .expect("a saved session");
        assert_eq!(saved.len(), 2);
        for (window, bounds) in saved.iter().zip([first_bounds, second_saved]) {
            assert_eq!(window.bounds, Some(gpui::WindowBounds::Windowed(bounds)));
            assert_eq!(window.display, None);
        }

        // On a run whose screen has the saved UUID — here, with the file's
        // UUID replaced by this run's — every window reads back with its
        // placement and opens again, the first as the main window.
        let next = temp.path().join("next");
        fs::create_dir_all(&next).unwrap();
        let next_file = next.join("session.json");
        let layout = layout_files(&mut restart, &next);
        let host = extension(&mut restart);
        let (restart_display, restart_uuid) = display_id_and_uuid(&restart);
        fs::write(
            &next_file,
            fs::read_to_string(&file)
                .unwrap()
                .replace(&display_uuid, &restart_uuid),
        )
        .unwrap();
        // `layout.json` holds state the session wins over.
        fs::write(
            &layout,
            r#"{"version":1,"operations":[{"op":"hide","node":"b"}]}"#,
        )
        .unwrap();
        let saved = restart
            .update(|cx| saved_session(cx, &next_file))
            .expect("a saved session");
        assert_eq!(saved.len(), 2);
        for (window, bounds) in saved.iter().zip([first_bounds, second_saved]) {
            assert_eq!(window.bounds, Some(gpui::WindowBounds::Windowed(bounds)));
            assert_eq!(window.display, Some(restart_display));
        }
        let first = reopen(&mut restart, &saved[0]);
        let second = reopen(&mut restart, &saved[1]);

        // Each recreated window shows the named layout it showed, with its
        // own layers — `layout.json` did not apply.
        assert_eq!(shown(first, &mut restart), "yard.default");
        assert_eq!(shown(second, &mut restart), "tour.swap");
        assert_eq!(
            inner_bounds(first, &mut restart),
            gpui::WindowBounds::Windowed(first_bounds)
        );
        assert_eq!(
            inner_bounds(second, &mut restart),
            gpui::WindowBounds::Windowed(second_saved)
        );
        activate(first, &mut restart);
        assert!(hidden(first, &mut restart, "a"));
        assert!(
            !hidden(first, &mut restart, "b"),
            "layout.json's hide reached the session's window"
        );
        assert_eq!(layer_len(first, &mut restart), 1);
        activate(second, &mut restart);
        assert!(hidden(second, &mut restart, "b"));
        assert!(!hidden(second, &mut restart, "a"));
        assert_eq!(layer_len(second, &mut restart), 1);
        // The second window's `yard.default` layer was saved with it too.
        show_layout(second, &mut restart, &host, "yard.default");
        assert!(hidden(second, &mut restart, "c"));
        assert!(!hidden(second, &mut restart, "b"));
        assert_eq!(layer_len(second, &mut restart), 1);

        // The first recreated window is the main window: its operations
        // reach `layout.json`; the second window's stay in the session.
        activate(first, &mut restart);
        gpui::AnyWindowHandle::from(first)
            .update(&mut restart, |_, window, cx| {
                host.set_hidden(window, cx, "b", true)
            })
            .unwrap();
        settle(&mut restart);
        let ops = saved_ops(&layout);
        assert_eq!(ops.len(), 2, "{ops:?}");
        assert!(is_hide(&ops[0], "a"), "{ops:?}");
        assert!(is_hide(&ops[1], "b"), "{ops:?}");
        activate(second, &mut restart);
        gpui::AnyWindowHandle::from(second)
            .update(&mut restart, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        assert!(hidden(second, &mut restart, "a"));
        settle(&mut restart);
        let ops = saved_ops(&layout);
        assert_eq!(
            ops.len(),
            2,
            "a second window's operation was saved: {ops:?}"
        );
        assert!(warnings(trace).is_empty(), "{:?}", warnings(trace));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A missing file, a file that cannot be read, one that is not valid JSON,
// and one with another `version` each give `None` with the log the contract
// names: `no saved session` for the missing file, the `WARN` for a file
// that cannot be read or does not decode, and `no saved session` for a
// file holding no window. The files are left alone.
#[gpui::test]
fn a_missing_broken_other_version_or_empty_file_gives_none_with_its_log(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("session.json");
        let app = cx.new_app();

        // No file at all.
        let mark = collect_lines(trace).len();
        let stacks = trace.groups().len();
        assert!(app.update(|cx| saved_session(cx, &file)).is_none());
        let lines = collect_lines(trace)[mark..].to_vec();
        assert!(
            lines.contains(
                &"session-restore file=session.json: DEBUG message=no saved session".to_string()
            ),
            "missing `no saved session` in {lines:#?}"
        );
        assert_eq!(group_count(trace, stacks, "session-restore"), 1);

        // A file that cannot be read: a directory is not valid JSON bytes.
        fs::create_dir(&file).unwrap();
        let before = warnings(trace).len();
        let stacks = trace.groups().len();
        assert!(app.update(|cx| saved_session(cx, &file)).is_none());
        assert_one_migration_warning(trace, before);
        assert_eq!(group_count(trace, stacks, "session-restore"), 1);
        fs::remove_dir(&file).unwrap();

        // Not valid JSON.
        fs::write(&file, "this is not json").unwrap();
        let before = warnings(trace).len();
        assert!(app.update(|cx| saved_session(cx, &file)).is_none());
        assert_one_migration_warning(trace, before);
        assert!(!file.exists());
        assert_eq!(
            fs::read_to_string(file.with_file_name("session.json.corrupt.bak")).unwrap(),
            "this is not json"
        );

        // Another version.
        fs::write(
            &file,
            json!({
                "version": 2,
                "windows": [{
                    "display": "00000000-0000-0000-0000-000000000000",
                    "bounds": {
                        "state": "windowed",
                        "x": 0.,
                        "y": 0.,
                        "width": 1.,
                        "height": 1.,
                    },
                    "layout": "yard.default",
                    "layers": {"yard.default": []},
                }],
            })
            .to_string(),
        )
        .unwrap();
        let before = warnings(trace).len();
        assert!(app.update(|cx| saved_session(cx, &file)).is_none());
        assert_one_migration_warning(trace, before);
        let left: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(
            left["version"], 2,
            "a wrong-version file was not left alone"
        );

        // A valid file holding no window: `no saved session`, no `WARN`.
        fs::write(&file, json!({"version": 1, "windows": []}).to_string()).unwrap();
        let mark = collect_lines(trace).len();
        let stacks = trace.groups().len();
        let before = warnings(trace).len();
        assert!(app.update(|cx| saved_session(cx, &file)).is_none());
        assert_eq!(warnings(trace).len(), before, "{:?}", warnings(trace));
        let lines = collect_lines(trace)[mark..].to_vec();
        assert!(
            lines.contains(
                &"session-restore file=session.json: DEBUG message=no saved session".to_string()
            ),
            "missing `no saved session` for no windows in {lines:#?}"
        );
        assert_eq!(group_count(trace, stacks, "session-restore"), 1);

        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A saved operation the window's layout refuses — here one naming a node
// the tree does not have — is skipped with feature 12's `INFO`; the rest
// of the window's layers still apply.
#[gpui::test]
fn a_refused_operation_in_a_saved_layer_is_skipped_with_the_info(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("session.json");
        let mut app = cx.new_app();
        layout_files(&mut app, temp.path());
        let host = extension(&mut app);
        app.update(|cx| track_session(cx, file.clone()));

        let first = open(&mut app);
        activate(first, &mut app);
        gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        let second = open(&mut app);
        activate(second, &mut app);
        show_layout(second, &mut app, &host, "tour.swap");
        gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true)
            })
            .unwrap();
        settle(&mut app);

        // The second window's one `tour.swap` operation now names a node
        // that is not in the tree.
        let mut json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        refuse_op(&mut json, "b");
        fs::write(&file, json.to_string()).unwrap();

        let mark = collect_lines(trace).len();
        let saved = app
            .update(|cx| saved_session(cx, &file))
            .expect("a saved session");
        let first = reopen(&mut app, &saved[0]);
        let second = reopen(&mut app, &saved[1]);

        // The refused operation is skipped with the `INFO`; the second
        // window still shows `tour.swap`, without it and without it in its
        // layer.
        let lines = collect_lines(trace)[mark..].to_vec();
        assert!(
            lines.iter().any(|line| {
                line.starts_with("layout-restore")
                    && line.contains(": INFO")
                    && line.contains("skipped")
                    && line.contains("node=gone")
            }),
            "a refused session operation did not log the INFO: {lines:#?}"
        );
        activate(second, &mut app);
        assert_eq!(shown(second, &mut app), "tour.swap");
        assert!(!hidden(second, &mut app, "b"), "the refused hide applied");
        assert_eq!(layer_len(second, &mut app), 0);
        activate(first, &mut app);
        assert!(hidden(first, &mut app, "a"));
        assert_eq!(layer_len(first, &mut app), 1);
        assert!(warnings(trace).is_empty(), "{:?}", warnings(trace));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A window closed during the run leaves the session: the next save holds
// only the windows still open.
#[gpui::test]
fn a_window_closed_during_the_run_is_not_in_the_next_save(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("session.json");
        let mut app = cx.new_app();
        let host = extension(&mut app);
        app.update(|cx| track_session(cx, file.clone()));

        let first = open(&mut app);
        activate(first, &mut app);
        gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        let second = open(&mut app);
        activate(second, &mut app);
        gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true)
            })
            .unwrap();

        second
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        settle(&mut app);

        assert_eq!(
            session_windows(&file).len(),
            1,
            "a closed window stayed in the session"
        );
        let saved = app
            .update(|cx| saved_session(cx, &file))
            .expect("a saved session");
        assert_eq!(saved.len(), 1);
        let recreated = reopen(&mut app, &saved[0]);
        activate(recreated, &mut app);
        assert!(hidden(recreated, &mut app, "a"));
        assert!(
            !hidden(recreated, &mut app, "b"),
            "the closed window's layer survived"
        );
        assert!(warnings(trace).is_empty(), "{:?}", warnings(trace));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// Quitting saves every window open at quit, in one save.
#[gpui::test]
fn quitting_saves_every_open_window_once(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let file = temp.path().join("session.json");
        let mut app = cx.new_app();
        let host = extension(&mut app);
        app.update(|cx| track_session(cx, file.clone()));

        let first = open(&mut app);
        activate(first, &mut app);
        gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        let second = open(&mut app);
        activate(second, &mut app);
        gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true)
            })
            .unwrap();
        settle(&mut app);
        if file.exists() {
            fs::remove_file(&file).unwrap();
        }

        let stacks = trace.groups().len();
        app.quit();

        assert_eq!(
            session_windows(&file).len(),
            2,
            "the quit did not save every open window"
        );
        assert_eq!(
            group_count(trace, stacks, "session-save"),
            1,
            "quitting did not save once"
        );
        assert!(warnings(trace).is_empty(), "{:?}", warnings(trace));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// ---------------------------------------------------------------------------
// A window's bounds are recorded only while the window is active, or when
// none are recorded yet (docs/src/windows.md).
// ---------------------------------------------------------------------------

struct TwoWindows {
    _temp: TempDir,
    app: TestAppContext,
    host: shell::Extension,
    file: PathBuf,
    first: gpui::WindowHandle<shell::Shell>,
    second: gpui::WindowHandle<shell::Shell>,
}

const OPENING_SIZE: (f32, f32) = (700., 500.);

fn sized(width: f32, height: f32) -> gpui::Size<gpui::Pixels> {
    gpui::size(px(width), px(height))
}

fn window_rect(x: f32, y: f32) -> gpui::Bounds<gpui::Pixels> {
    gpui::Bounds::new(
        gpui::point(px(x), px(y)),
        sized(OPENING_SIZE.0, OPENING_SIZE.1),
    )
}

// Two tracked windows, saved: the first is active, the second is not.
fn two_windows(cx: &mut TestAppContext) -> TwoWindows {
    let temp = TempDir::new();
    let file = temp.path().join("session.json");
    let mut app = cx.new_app();
    layout_files(&mut app, temp.path());
    let host = extension(&mut app);
    app.update(|cx| track_session(cx, file.clone()));
    let first = open_at(&mut app, window_rect(40., 40.));
    let second = open_at(&mut app, window_rect(80., 80.));
    activate(first, &mut app);
    settle(&mut app);
    assert!(is_active(first, &mut app));
    assert!(!is_active(second, &mut app));
    TwoWindows {
        _temp: temp,
        app,
        host,
        file,
        first,
        second,
    }
}

fn is_active(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) -> bool {
    window
        .update(app, |_, window, _| window.is_window_active())
        .unwrap()
}

fn resize(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext, width: f32) {
    app.simulate_window_resize(window.into(), sized(width, width - 200.));
}

// The saved state and size of the window at `index` of the session file.
fn saved_state_and_size(file: &Path, index: usize) -> (String, f64, f64) {
    let bounds = session_windows(file)[index]["bounds"].clone();
    (
        bounds["state"].as_str().unwrap().to_owned(),
        bounds["width"].as_f64().unwrap(),
        bounds["height"].as_f64().unwrap(),
    )
}

fn windowed(width: f64, height: f64) -> (String, f64, f64) {
    ("windowed".to_owned(), width, height)
}

fn toggle_fullscreen(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) {
    window
        .update(app, |_, window, cx| {
            window.dispatch_action(Box::new(shell::ToggleFullScreen), cx);
        })
        .unwrap();
    app.run_until_parked();
}

#[gpui::test]
fn an_inactive_windows_resize_is_not_saved(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut windows = two_windows(cx);
        let traces_mark = collect_traces(trace).len();

        resize(windows.second, &mut windows.app, 900.);
        settle(&mut windows.app);

        assert_eq!(saved_state_and_size(&windows.file, 1), windowed(700., 500.));
        let traces = collect_traces(trace)[traces_mark..].to_vec();
        assert!(
            traces
                .iter()
                .any(|line| line.contains("window bounds changed") && line.contains("active=false")),
            "the ignored change is not traced: {traces:?}"
        );
        assert!(warnings(trace).is_empty(), "{:?}", warnings(trace));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A save that another change causes writes every window: it must not read an
// inactive window's live bounds either.
#[gpui::test]
fn an_inactive_windows_size_stays_through_a_layout_save(cx: &mut TestAppContext) {
    captured(cx, |cx, _| {
        let mut windows = two_windows(cx);
        resize(windows.second, &mut windows.app, 900.);
        settle(&mut windows.app);
        fs::remove_file(&windows.file).ok();

        let host = windows.host.clone();
        gpui::AnyWindowHandle::from(windows.first)
            .update(&mut windows.app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        settle(&mut windows.app);

        assert!(!is_active(windows.second, &mut windows.app));
        assert!(windows.file.exists(), "the layout change did not save");
        assert_eq!(saved_state_and_size(&windows.file, 1), windowed(700., 500.));
        assert_eq!(saved_state_and_size(&windows.file, 0), windowed(700., 500.));
    });
}

#[gpui::test]
fn quitting_saves_the_active_size_and_keeps_an_inactive_windows_recorded_size(
    cx: &mut TestAppContext,
) {
    captured(cx, |cx, trace| {
        let mut windows = two_windows(cx);
        resize(windows.second, &mut windows.app, 900.);
        resize(windows.first, &mut windows.app, 860.);

        windows.app.quit();

        assert_eq!(saved_state_and_size(&windows.file, 0), windowed(860., 660.));
        assert_eq!(saved_state_and_size(&windows.file, 1), windowed(700., 500.));
        assert!(warnings(trace).is_empty(), "{:?}", warnings(trace));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// Guard: with nothing recorded yet, an inactive window is still recorded.
#[gpui::test]
fn a_window_that_was_never_active_has_its_opening_size_saved(cx: &mut TestAppContext) {
    captured(cx, |cx, _| {
        let temp = TempDir::new();
        let file = temp.path().join("session.json");
        let mut app = cx.new_app();
        layout_files(&mut app, temp.path());
        let _host = extension(&mut app);
        app.update(|cx| track_session(cx, file.clone()));
        let first = open_at(&mut app, window_rect(40., 40.));
        activate(first, &mut app);
        let second = {
            let __yard_open = app.update(|cx| {
                cx.open_window(
                    gpui::WindowOptions {
                        window_bounds: Some(gpui::WindowBounds::Windowed(window_rect(80., 80.))),
                        focus: false,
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
        settle(&mut app);

        assert!(!is_active(second, &mut app));
        assert_eq!(saved_state_and_size(&file, 1), windowed(700., 500.));
    });
}

// Guard: ignoring is about the window's state at the change, not for good.
#[gpui::test]
fn a_window_activated_again_has_its_next_resize_saved(cx: &mut TestAppContext) {
    captured(cx, |cx, _| {
        let mut windows = two_windows(cx);
        resize(windows.second, &mut windows.app, 900.);
        settle(&mut windows.app);

        activate(windows.second, &mut windows.app);
        resize(windows.second, &mut windows.app, 960.);
        settle(&mut windows.app);

        assert_eq!(saved_state_and_size(&windows.file, 1), windowed(960., 760.));
    });
}

// Guard: after a full-screen request the shell reports the change itself, and
// that report is recorded even while the window is inactive.
#[gpui::test]
fn a_full_screen_change_while_inactive_is_saved(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut windows = two_windows(cx);
        assert!(!is_active(windows.second, &mut windows.app));

        toggle_fullscreen(windows.second, &mut windows.app);
        settle(&mut windows.app);
        assert!(!is_active(windows.second, &mut windows.app));
        assert_eq!(saved_state_and_size(&windows.file, 1).0, "fullscreen");

        toggle_fullscreen(windows.second, &mut windows.app);
        settle(&mut windows.app);
        assert!(!is_active(windows.second, &mut windows.app));
        assert_eq!(saved_state_and_size(&windows.file, 1), windowed(700., 500.));
        assert!(warnings(trace).is_empty(), "{:?}", warnings(trace));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// The shell's own report lets one change in, not the ones that follow it.
#[gpui::test]
fn a_resize_after_an_inactive_full_screen_exit_is_not_saved(cx: &mut TestAppContext) {
    captured(cx, |cx, _| {
        let mut windows = two_windows(cx);
        toggle_fullscreen(windows.second, &mut windows.app);
        toggle_fullscreen(windows.second, &mut windows.app);
        settle(&mut windows.app);
        assert!(!is_active(windows.second, &mut windows.app));

        resize(windows.second, &mut windows.app, 900.);
        settle(&mut windows.app);

        assert_eq!(saved_state_and_size(&windows.file, 1), windowed(700., 500.));
    });
}
