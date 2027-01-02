//! Logging and lifecycle trace acceptance tests for `extension-toggle`.

use gpui::{
    App, AppContext, Global, IntoElement, Menu, MenuItem, ParentElement, Styled, TestAppContext,
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Init, OpenUrls};
use yard_paths::Paths;
use yard_product::Product;
use yard_shell::{Extension, Quit, Shell, Slots};

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-app-extension-toggle-logging-{}-{}-{nanos:x}",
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

fn diagnostic_errors(trace: &yard_log_capture::Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| record.target.starts_with("yard") && record.level == log::Level::Error)
        .map(|record| format!("[{}] {}", record.target, record.message))
        .collect()
}

fn diagnostic_warnings(trace: &yard_log_capture::Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| record.target.starts_with("yard") && record.level == log::Level::Warn)
        .map(|record| format!("[{}] {}", record.target, record.message))
        .collect()
}

fn trace_errors_since(
    trace: &yard_log_capture::Trace,
    cursor: usize,
) -> Vec<yard_log_capture::TraceLine> {
    trace
        .lines()
        .into_iter()
        .skip(cursor)
        .filter(|line| line.target.starts_with("yard") && line.level == tracing::Level::ERROR)
        .collect()
}

fn captured<R>(
    cx: &mut TestAppContext,
    test: impl FnOnce(&mut TestAppContext, &yard_log_capture::Trace) -> R,
) -> R {
    yard_log_capture::capture_logs(|trace| test(cx, trace))
}

fn test_app() -> Application {
    Application {
        product: Product {
            name: "Toggle Test",
            version: "0.1.0",
            identifier: "test.yard.toggle",
        },
        url_scheme: "toggletest",
        update_url: "",
        packaging: "",
        window_icon: None,
        bars: yard_app::Bars::default(),
        window: Default::default(),
    }
}

fn test_menus(product: &Product, _: &gpui::App) -> Vec<Menu> {
    vec![Menu::new(product.name).items(vec![MenuItem::action(
        format!("Quit {}", product.name),
        Quit,
    )])]
}

struct CardView {
    slots: Slots,
}

impl gpui::Render for CardView {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full().children(self.slots.views("body"))
    }
}

struct NoteView;

impl gpui::Render for NoteView {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

#[derive(Default)]
struct Handles {
    e_inits: usize,
    f_inits: usize,
    f: Option<Extension>,
}

impl Global for Handles {}

fn init_f(cx: &mut App, ext: &Extension) {
    let handles = cx.default_global::<Handles>();
    handles.f_inits += 1;
    handles.f = Some(ext.clone());
    ext.register(cx, "f.note", &[], |_, _, _, cx| cx.new(|_| NoteView).into());
    ext.place_root(cx, "root", "yard.row");
    ext.place(cx, "note", "f.note", "root", "children");
    ext.place(cx, "extra", "f.note", "root", "children");
}

fn init_e(cx: &mut App, ext: &Extension) {
    cx.default_global::<Handles>().e_inits += 1;
    ext.register(cx, "e.card", &["body"], |_, slots, _, cx| {
        cx.new(|_| CardView { slots }).into()
    });
    ext.place(cx, "card", "e.card", "root", "children");
    ext.place(cx, "side", "e.card", "root", "children");
    ext.named_layout(cx, "e.focus", |layout| {
        layout.move_node("card", "root", "children", 0);
    });
}

fn extensions() -> &'static [(&'static str, Init)] {
    &[("f", init_f), ("e", init_e)]
}

fn write_settings(paths: &Paths, value: &Value) {
    let file = paths.settings_file();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, serde_json::to_string_pretty(value).unwrap()).unwrap();
}

fn start_run(app: &mut TestAppContext, paths: &Paths) -> gpui::WindowHandle<Shell> {
    let product_app = test_app();
    let open_urls = RefCell::new(OpenUrls::default());
    let task = app.update(|cx| {
        yard_app::init_with_backends(
            cx,
            product_app,
            paths,
            extensions(),
            test_menus,
            &open_urls,
            yard_app::Backends {
                tray_backend: Some(yard_shell::TrayBackend::memory()),
                autostart_backend: Some(yard_shell::AutostartBackend::memory()),
                ..Default::default()
            },
        );
        let session = yard_shell::saved_session(cx, &paths.session_file());
        yard_shell::track_session(cx, paths.session_file());
        match session {
            Some(windows) => {
                let saved = windows[0].clone();
                let options = gpui::WindowOptions {
                    window_bounds: saved.bounds,
                    display_id: saved.display,
                    ..Default::default()
                };
                cx.open_window(options, move |window, cx| {
                    yard_shell::new_session_shell(window, cx, &saved)
                })
            }
            None => cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell),
        }
    });
    let slot = std::rc::Rc::new(RefCell::new(None));
    let out = slot.clone();
    app.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    app.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    window
        .update(app, |_, window, _| window.activate_window())
        .unwrap();
    app.run_until_parked();
    window
}

fn f_handle(app: &TestAppContext) -> Extension {
    app.read(|cx| cx.global::<Handles>().f.clone().expect("f initialized"))
}

fn init_counts(app: &TestAppContext) -> (usize, usize) {
    app.read(|cx| {
        let handles = cx.global::<Handles>();
        (handles.f_inits, handles.e_inits)
    })
}

// An extension turned off (`"extensions": {"e": false}`): its `init` does not
// run, `e.card` is not registered, its `extension-init{extension = "e"}` group
// logs `info` `turned off`, `extensions-load` has `off = 1`, and no `ERROR` is
// logged.
#[gpui::test]
fn turned_off_extension_skips_init_and_logs_turned_off_without_error(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_settings(&paths, &json!({ "extensions": { "e": false } }));

        let mut app = cx.new_app();
        let window = start_run(&mut app, &paths);

        assert_eq!(
            init_counts(&app),
            (1, 0),
            "`f` runs once and turned-off `e` does not run"
        );
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                let nodes = yard_shell::inspect(window, cx);
                assert!(nodes.iter().any(|node| node.component.as_ref() == "f.note"));
                assert!(
                    !nodes.iter().any(|node| node.component.as_ref() == "e.card"),
                    "`e.card` must not be registered or placed: {nodes:?}"
                );
            })
            .unwrap();
        // `e.focus` was not registered either.
        let f = f_handle(&app);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                f.show_layout(window, cx, "e.focus");
                assert_eq!(
                    yard_shell::shown_layout(cx, window).as_ref(),
                    "yard.default"
                );
            })
            .unwrap();

        let groups = trace.groups();
        let events = trace.lines();

        let load_group = groups
            .iter()
            .find(|group| group.name == "extensions-load" && group.target.starts_with("yard_app"))
            .unwrap_or_else(|| panic!("missing `extensions-load` group: {groups:#?}"));
        assert_eq!(load_group.level, tracing::Level::INFO);
        assert!(load_group.entered, "`extensions-load` must be entered");
        assert_eq!(
            load_group.fields.get("count").map(String::as_str),
            Some("2"),
            "`extensions-load` count field: {load_group:#?}"
        );
        assert_eq!(
            load_group.fields.get("off").map(String::as_str),
            Some("1"),
            "`extensions-load` must carry `off = 1`: {load_group:#?}"
        );

        let e_group = groups
            .iter()
            .find(|group| {
                group.name == "extension-init"
                    && group.target.starts_with("yard_app")
                    && group.fields.get("extension").map(String::as_str) == Some("e")
            })
            .unwrap_or_else(|| panic!("missing `extension-init` group for `e`: {groups:#?}"));
        assert_eq!(e_group.level, tracing::Level::INFO);
        assert!(e_group.entered, "`extension-init` for `e` must be entered");
        assert_eq!(e_group.parent, Some(load_group.id));

        assert!(
            events.iter().any(|event| {
                event.group == Some(e_group.id)
                    && event.level == tracing::Level::INFO
                    && event.message == "turned off"
            }),
            "expected INFO `turned off` inside `extension-init{{extension = \"e\"}}`: {events:#?}"
        );

        let trace_errors = trace_errors_since(trace, 0);
        assert!(
            trace_errors.is_empty(),
            "unexpected tracing ERRORs: {trace_errors:#?}"
        );
        let errors = diagnostic_errors(trace);
        assert!(
            errors.is_empty(),
            "unexpected diagnostic ERRORs: {errors:#?}"
        );

        app.quit();
    });
}

// `true`, and no entry, leave an extension on. An unknown name (`"nope": false`)
// gives exactly one `WARN` in the diagnostic log and changes nothing else.
#[gpui::test]
fn true_and_omitted_keep_extensions_on_and_unknown_name_warns_once(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_settings(
            &paths,
            &json!({ "extensions": { "e": true, "nope": false } }),
        );

        let mut app = cx.new_app();
        let window = start_run(&mut app, &paths);

        assert_eq!(
            init_counts(&app),
            (1, 1),
            "`true` and omitted entries both leave extensions on"
        );
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                let nodes = yard_shell::inspect(window, cx);
                assert!(nodes.iter().any(|node| node.component.as_ref() == "f.note"));
                assert!(nodes.iter().any(|node| node.component.as_ref() == "e.card"));
            })
            .unwrap();

        let warnings = diagnostic_warnings(trace);
        assert_eq!(
            warnings.len(),
            1,
            "unknown extension name must log exactly one WARN: {warnings:#?}"
        );
        assert!(
            warnings[0].contains("nope"),
            "WARN must name the unknown extension `nope`: {}",
            warnings[0]
        );

        let groups = trace.groups();
        let load_group = groups
            .iter()
            .find(|group| group.name == "extensions-load" && group.target.starts_with("yard_app"))
            .unwrap_or_else(|| panic!("missing `extensions-load` group: {groups:#?}"));
        assert_eq!(
            load_group.fields.get("off").map(String::as_str),
            Some("0"),
            "`extensions-load` must carry `off = 0`: {load_group:#?}"
        );

        let errors = diagnostic_errors(trace);
        assert!(
            errors.is_empty(),
            "unexpected diagnostic ERRORs: {errors:#?}"
        );
        let trace_errors = trace_errors_since(trace, 0);
        assert!(
            trace_errors.is_empty(),
            "unexpected tracing ERRORs: {trace_errors:#?}"
        );

        app.quit();
    });
}

// Changing the `extensions` section while the application runs logs `info`
// `applies at the next start` in an `extensions-setting-changed` group (with
// the names that would change), and changes nothing at runtime.
#[gpui::test]
fn changing_extensions_setting_while_running_logs_next_start_and_changes_nothing(
    cx: &mut TestAppContext,
) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_settings(&paths, &json!({ "extensions": { "e": false } }));

        let mut app = cx.new_app();
        let window = start_run(&mut app, &paths);
        let counts_before = init_counts(&app);

        let group_cursor = trace.groups().len();
        let event_cursor = trace.lines().len();

        // Flip both `e` (off -> on) and `f` (on -> off) while running.
        write_settings(&paths, &json!({ "extensions": { "e": true, "f": false } }));
        app.executor().advance_clock(Duration::from_secs(1));
        app.run_until_parked();

        let groups = trace.groups()[group_cursor..].to_vec();
        let events = trace.lines()[event_cursor..].to_vec();

        assert!(
            groups.iter().any(|group| group.name == "settings-reload"
                && group.target.starts_with("yard_settings")),
            "settings watcher did not reload the updated file: {groups:#?}"
        );

        let changed_group = groups
            .iter()
            .find(|group| {
                group.name == "extensions-setting-changed" && group.target.starts_with("yard_app")
            })
            .unwrap_or_else(|| {
                panic!("missing `extensions-setting-changed` group after reload: {groups:#?}")
            });
        assert_eq!(changed_group.level, tracing::Level::INFO);
        assert!(
            changed_group.entered,
            "`extensions-setting-changed` must be entered"
        );

        let next_start_event = events
            .iter()
            .find(|event| {
                event.group == Some(changed_group.id)
                    && event.level == tracing::Level::INFO
                    && event.message == "applies at the next start"
            })
            .unwrap_or_else(|| {
                panic!(
                    "missing INFO `applies at the next start` inside `extensions-setting-changed`: {events:#?}"
                )
            });

        let all_field_values: String = changed_group
            .fields
            .values()
            .chain(next_start_event.fields.values())
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            all_field_values.contains('e') && all_field_values.contains('f'),
            "expected changed names `e` and `f` in group/event fields; group={changed_group:#?}, event={next_start_event:#?}"
        );

        // Nothing changed in the running app: `f` stayed on and `e` stayed off.
        assert_eq!(counts_before, (1, 0), "`f` starts on and `e` starts off");
        assert_eq!(
            init_counts(&app),
            (1, 0),
            "changing `extensions` at runtime must not load `e` or reload `f`"
        );
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                let nodes = yard_shell::inspect(window, cx);
                assert!(
                    nodes.iter().any(|node| node.component.as_ref() == "f.note"),
                    "`f` stays loaded while running"
                );
                assert!(
                    !nodes.iter().any(|node| node.component.as_ref() == "e.card"),
                    "`e` stays unloaded while running"
                );
            })
            .unwrap();

        let trace_errors = trace_errors_since(trace, event_cursor);
        assert!(
            trace_errors.is_empty(),
            "unexpected tracing ERRORs: {trace_errors:#?}"
        );
        let errors = diagnostic_errors(trace);
        assert!(
            errors.is_empty(),
            "unexpected diagnostic ERRORs: {errors:#?}"
        );

        app.quit();
    });
}

// The shell's restore line `restored` carries `kept` with the number of kept
// operations.
#[gpui::test]
fn restored_trace_line_records_kept_operations(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());

        // Run 1: two edits on `e`'s nodes and one edit on `f`'s node.
        {
            let mut app = cx.new_app();
            let window = start_run(&mut app, &paths);
            let f = f_handle(&app);
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    f.move_node(window, cx, "note", "card", "body", 0);
                    f.set_hidden(window, cx, "side", true);
                    f.set_hidden(window, cx, "extra", true);
                })
                .unwrap();
            app.quit();
        }

        // Run 2: `e` is off -> 1 applied (`hide extra`), 2 skipped, 2 kept.
        write_settings(&paths, &json!({ "extensions": { "e": false } }));
        let group_cursor = trace.groups().len();
        let event_cursor = trace.lines().len();
        {
            let mut app = cx.new_app();
            let _window = start_run(&mut app, &paths);

            let groups = trace.groups()[group_cursor..].to_vec();
            let events = trace.lines()[event_cursor..].to_vec();
            let restore_group_ids: BTreeSet<u64> = groups
                .iter()
                .filter(|group| {
                    group.name == "layout-restore" && group.target.starts_with("yard_shell")
                })
                .map(|group| group.id)
                .collect();

            let restored = events
                .iter()
                .find(|event| {
                    event.target.starts_with("yard_shell")
                        && event.level == tracing::Level::DEBUG
                        && event.message == "restored"
                        && event
                            .group
                            .is_some_and(|group| restore_group_ids.contains(&group))
                })
                .unwrap_or_else(|| {
                    panic!("missing `restored` event in `layout-restore`: {events:#?}")
                });

            assert_eq!(
                restored.fields.get("kept").map(String::as_str),
                Some("2"),
                "restored event must carry `kept = 2`: {restored:#?}"
            );
            assert_eq!(
                restored.fields.get("applied").map(String::as_str),
                Some("1"),
                "restored event: {restored:#?}"
            );
            assert_eq!(
                restored.fields.get("skipped").map(String::as_str),
                Some("2"),
                "restored event: {restored:#?}"
            );
            assert_eq!(init_counts(&app), (1, 0));

            app.quit();
        }

        // Run 3: `e` is on again -> 3 applied, 0 skipped, 0 kept.
        write_settings(&paths, &json!({}));
        let group_cursor = trace.groups().len();
        let event_cursor = trace.lines().len();
        {
            let mut app = cx.new_app();
            let _window = start_run(&mut app, &paths);
            assert_eq!(init_counts(&app), (1, 1));

            let groups = trace.groups()[group_cursor..].to_vec();
            let events = trace.lines()[event_cursor..].to_vec();
            let restore_group_ids: BTreeSet<u64> = groups
                .iter()
                .filter(|group| {
                    group.name == "layout-restore" && group.target.starts_with("yard_shell")
                })
                .map(|group| group.id)
                .collect();

            let restored = events
                .iter()
                .find(|event| {
                    event.target.starts_with("yard_shell")
                        && event.level == tracing::Level::DEBUG
                        && event.message == "restored"
                        && event
                            .group
                            .is_some_and(|group| restore_group_ids.contains(&group))
                })
                .unwrap_or_else(|| panic!("missing `restored` event in run 3: {events:#?}"));

            assert_eq!(
                restored.fields.get("applied").map(String::as_str),
                Some("3"),
                "restored event in run 3: {restored:#?}"
            );
            assert_eq!(
                restored.fields.get("skipped").map(String::as_str),
                Some("0"),
                "restored event in run 3: {restored:#?}"
            );
            assert_eq!(
                restored.fields.get("kept").map(String::as_str),
                Some("0"),
                "restored event in run 3 must carry `kept = 0`: {restored:#?}"
            );

            app.quit();
        }
    });
}
