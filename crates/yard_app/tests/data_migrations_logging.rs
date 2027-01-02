//! Logging acceptance tests for saved-file migrations:
//! a `save skipped {file}` `INFO` appears once per non-writable file, inside
//! the saver's group, not at every save.

use gpui::{
    AnyWindowHandle, App, AppContext, Global, IntoElement, Menu, Styled, TestAppContext, px, size,
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Backends, OpenUrls};
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine};
use yard_paths::Paths;
use yard_product::Product;
use yard_shell::{AutostartBackend, Extension, NodeState, SecretStore, TrayBackend};

yard_log_capture::install_before_main!();

const HOME_SENTINEL: &str = "yard-migrate-step2-home-sentinel";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "{HOME_SENTINEL}-{}-{}-{nanos:x}",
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

fn ancestor_group_names(groups: &[TraceGroup], mut group_id: Option<u64>) -> Vec<String> {
    let mut names = Vec::new();
    while let Some(id) = group_id {
        let Some(group) = groups.iter().find(|group| group.id == id) else {
            break;
        };
        names.push(group.name.clone());
        group_id = group.parent;
    }
    names.reverse();
    names
}

fn skipped_save_events(trace: &Trace) -> Vec<(TraceLine, String, Vec<String>)> {
    let groups = trace.groups();
    trace
        .lines()
        .into_iter()
        .filter_map(|event| {
            let file = if event.message == "save skipped" {
                event.fields.get("file").cloned()
            } else {
                event
                    .message
                    .strip_prefix("save skipped ")
                    .map(str::to_owned)
            }?;
            let stack_names = ancestor_group_names(&groups, event.group);
            Some((event, file, stack_names))
        })
        .collect()
}

fn file_writes_ending_with(trace: &Trace, suffix: &str) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|span| {
            span.name == "file-write"
                && span.fields.get("path").is_some_and(|path| {
                    path.ends_with(suffix)
                        || path
                            .replace('\\', "/")
                            .ends_with(&suffix.replace('\\', "/"))
                })
        })
        .collect()
}

fn captured(cx: &mut TestAppContext, run: impl FnOnce(&mut TestAppContext, &Trace)) {
    yard_log_capture::capture_logs(|trace| {
        run(cx, trace);
        let trace_errors: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|event| event.level == tracing::Level::ERROR)
            .collect();
        assert!(
            trace_errors.is_empty(),
            "unexpected ERROR trace events: {trace_errors:#?}",
        );
        let log_errors: Vec<DiagnosticRecord> = trace
            .records()
            .into_iter()
            .filter(|record| record.target.starts_with("yard") && record.level == log::Level::Error)
            .collect();
        assert!(
            log_errors.is_empty(),
            "unexpected ERROR diagnostic logs: {log_errors:#?}",
        );
    });
}

fn test_app() -> Application {
    Application {
        product: Product {
            name: "North Star",
            version: "0.1.0",
            identifier: "test.yard.northstar",
        },
        url_scheme: "northstar",
        update_url: "",
        packaging: "",
        window_icon: None,
        bars: yard_app::Bars::default(),
        window: Default::default(),
    }
}

fn memory_backends() -> Backends {
    Backends {
        secret_store: Some(SecretStore::memory()),
        tray_backend: Some(TrayBackend::memory()),
        autostart_backend: Some(AutostartBackend::memory()),
    }
}

fn no_menus(_: &Product, _: &App) -> Vec<Menu> {
    Vec::new()
}

struct StatefulCard {
    count: u64,
}

impl gpui::Render for StatefulCard {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

impl NodeState for StatefulCard {
    fn save_state(&self, _: &App) -> Value {
        json!({ "count": self.count })
    }

    fn restore_state(&mut self, state: Value, _: &mut gpui::Window, _: &mut gpui::Context<Self>) {
        if let Some(count) = state.get("count").and_then(Value::as_u64) {
            self.count = count;
        }
    }
}

#[derive(Default)]
struct Harness {
    tour: Option<Extension>,
    other: Option<Extension>,
    cards: BTreeMap<String, gpui::WeakEntity<StatefulCard>>,
}

impl Global for Harness {}

fn tour_extension(cx: &mut App, ext: &Extension) {
    ext.register(cx, "tour.card", &[], |node, _, _, cx| {
        let card = cx.new(|_| StatefulCard { count: 0 });
        cx.default_global::<Harness>()
            .cards
            .insert(node.to_string(), card.downgrade());
        card.into()
    });
    ext.register_state::<StatefulCard>(cx, "tour.card");
    ext.place_root(cx, "root", "yard.row");
    for node in ["a", "b", "c"] {
        ext.place(cx, node, "tour.card", "root", "children");
    }
    ext.named_layout(cx, "tour.alt", |layout| {
        layout.set_hidden("c", true);
    });
    let _ = ext.stored(cx, "count");
    cx.default_global::<Harness>().tour = Some(ext.clone());
}

fn other_extension(cx: &mut App, ext: &Extension) {
    let _ = ext.stored(cx, "count");
    cx.default_global::<Harness>().other = Some(ext.clone());
}

fn write_bytes(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn boot(app: &mut TestAppContext, paths: &Paths) -> AnyWindowHandle {
    let cfg = test_app();
    let pending = RefCell::new(OpenUrls::default());
    app.update(|cx| {
        cx.set_app_identity(cfg.product.identifier, cfg.product.name);
        yard_app::init_with_backends(
            cx,
            cfg,
            paths,
            &[("tour", tour_extension), ("other", other_extension)],
            no_menus,
            &pending,
            memory_backends(),
        );
        yard_app::open_initial_windows(cx, cfg, paths);
    });
    app.run_until_parked();
    let window = app.read(|cx| *cx.windows().first().expect("startup opened a window"));
    window
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    app.run_until_parked();
    window
}

fn settle(app: &TestAppContext, duration: Duration) {
    app.run_until_parked();
    app.executor().advance_clock(duration);
    app.run_until_parked();
}

fn tour(app: &TestAppContext) -> Extension {
    app.read(|cx| cx.global::<Harness>().tour.clone().unwrap())
}

fn other(app: &TestAppContext) -> Extension {
    app.read(|cx| cx.global::<Harness>().other.clone().unwrap())
}

fn set_card_count(app: &mut TestAppContext, node: &str, count: u64) {
    app.update(|cx| {
        let card = cx.global::<Harness>().cards[node].upgrade().unwrap();
        card.update(cx, |card, _| card.count = count);
        yard_shell::state_changed(cx);
    });
}

fn assert_one_skipped_save(trace: &Trace, expected_group: &str, expected_basename: &str) {
    let skipped = skipped_save_events(trace);
    assert_eq!(
        skipped.len(),
        1,
        "expected exactly one `save skipped {{file}}` INFO inside `{expected_group}`, got: {skipped:#?}",
    );
    let (event, file, stack) = &skipped[0];
    assert_eq!(
        event.level,
        tracing::Level::INFO,
        "skipped save must be logged at INFO: {event:#?}",
    );
    assert!(
        stack.iter().any(|name| name == expected_group),
        "skipped save must be inside saver group `{expected_group}`, got span stack {stack:?} (event: {event:#?})",
    );
    assert_eq!(
        file, expected_basename,
        "skipped save must name its file's basename `{expected_basename}`, got {file:?} (event: {event:#?})",
    );
    assert!(
        !file.contains(HOME_SENTINEL),
        "skipped save `file` must not leak the home directory path: {file:?}",
    );
    let writes = file_writes_ending_with(trace, expected_basename);
    assert!(
        writes.is_empty(),
        "protected file `{expected_basename}` must never open a `file-write` group: {writes:#?}",
    );
}

#[gpui::test]
fn layout_json_logs_save_skipped_once_inside_layout_save(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_bytes(
            &paths.layout_file(),
            br#"{"version": 99, "operations": []}"#,
        );

        let mut app = cx.new_app();
        let window = boot(&mut app, &paths);
        let host = tour(&app);

        // Three layout mutations that would each save layout.json.
        window
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true);
                host.set_hidden(window, cx, "b", true);
                host.set_hidden(window, cx, "a", false);
            })
            .unwrap();
        settle(&app, Duration::from_millis(500));
        app.quit();
        app.run_until_parked();

        assert_one_skipped_save(trace, "layout-save", "layout.json");
    });
}

#[gpui::test]
fn named_layout_json_logs_save_skipped_once_inside_layout_save(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_bytes(
            &paths.named_layout_file("tour.alt"),
            br#"{"version": 99, "operations": []}"#,
        );

        let mut app = cx.new_app();
        let window = boot(&mut app, &paths);
        let host = tour(&app);
        window
            .update(&mut app, |_, window, cx| {
                host.show_layout(window, cx, "tour.alt");
            })
            .unwrap();
        app.run_until_parked();

        // Three mutations on the named layout.
        window
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true);
                host.set_hidden(window, cx, "b", true);
                host.set_hidden(window, cx, "a", false);
            })
            .unwrap();
        settle(&app, Duration::from_millis(500));
        app.quit();
        app.run_until_parked();

        assert_one_skipped_save(trace, "layout-save", "tour.alt.json");
    });
}

#[gpui::test]
fn two_newer_layout_files_each_log_save_skipped_once(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_bytes(
            &paths.layout_file(),
            br#"{"version": 99, "operations": []}"#,
        );
        write_bytes(
            &paths.named_layout_file("tour.alt"),
            br#"{"version": 99, "operations": []}"#,
        );

        let mut app = cx.new_app();
        let window = boot(&mut app, &paths);
        let host = tour(&app);

        window
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true);
                host.set_hidden(window, cx, "b", true);
                host.show_layout(window, cx, "tour.alt");
                host.set_hidden(window, cx, "a", true);
                host.set_hidden(window, cx, "b", true);
            })
            .unwrap();
        settle(&app, Duration::from_millis(500));
        app.quit();
        app.run_until_parked();

        let skipped = skipped_save_events(trace);
        assert_eq!(
            skipped.len(),
            2,
            "expected one `save skipped` per non-writable layout path (2 total), got: {skipped:#?}",
        );
        for (event, file, stack) in &skipped {
            assert_eq!(event.level, tracing::Level::INFO);
            assert!(
                stack.iter().any(|name| name == "layout-save"),
                "expected `layout-save` on span stack, got {stack:?}",
            );
            assert!(!file.contains(HOME_SENTINEL));
        }
        let mut files: Vec<&str> = skipped.iter().map(|(_, file, _)| file.as_str()).collect();
        files.sort_unstable();
        assert_eq!(
            files,
            vec!["layout.json", "tour.alt.json"],
            "expected each `save skipped` to name its layout file's basename one for one, got: {skipped:#?}",
        );
    });
}

#[gpui::test]
fn session_json_logs_save_skipped_once_inside_session_save(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_bytes(&paths.session_file(), br#"{"version": 99, "windows": []}"#);

        let mut app = cx.new_app();
        let window = boot(&mut app, &paths);
        let host = tour(&app);

        // Save #1: startup debounced session save.
        settle(&app, Duration::from_millis(250));
        // Save #2: mutation + resize debounced session save.
        window
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true);
            })
            .unwrap();
        app.simulate_window_resize(window, size(px(960.), px(640.)));
        settle(&app, Duration::from_millis(250));
        // Save #3: quit flush.
        window
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true);
            })
            .unwrap();
        app.quit();
        app.run_until_parked();

        assert_one_skipped_save(trace, "session-save", "session.json");
    });
}

#[gpui::test]
fn window_json_logs_save_skipped_once_inside_window_bounds_save(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_bytes(
            &paths.window_file(),
            br#"{"version": 99, "display": "00000000-0000-0000-0000-000000000000"}"#,
        );

        let mut app = cx.new_app();
        let window = boot(&mut app, &paths);

        // Save #1: debounced resize save.
        app.simulate_window_resize(window, size(px(960.), px(640.)));
        settle(&app, Duration::from_millis(250));
        // Save #2: second debounced resize save.
        app.simulate_window_resize(window, size(px(1080.), px(720.)));
        settle(&app, Duration::from_millis(250));
        // Save #3: pending resize flushed on quit.
        app.simulate_window_resize(window, size(px(1140.), px(780.)));
        app.quit();
        app.run_until_parked();

        assert_one_skipped_save(trace, "window-bounds-save", "window.json");
    });
}

#[gpui::test]
fn state_json_logs_save_skipped_once_inside_state_save(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_bytes(&paths.state_file(), br#"{"version": 99, "windows": []}"#);

        let mut app = cx.new_app();
        let _window = boot(&mut app, &paths);

        // Save #1: debounced state save.
        set_card_count(&mut app, "a", 1);
        settle(&app, Duration::from_millis(450));
        // Save #2: second debounced state save.
        set_card_count(&mut app, "a", 2);
        settle(&app, Duration::from_millis(450));
        // Save #3: quit flush.
        set_card_count(&mut app, "a", 3);
        app.quit();
        app.run_until_parked();

        assert_one_skipped_save(trace, "state-save", "state.json");
    });
}

#[gpui::test]
fn store_json_logs_save_skipped_once_inside_store_save(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_bytes(
            &paths.store_dir().join("tour.json"),
            br#"{"version": 99, "values": {}}"#,
        );

        let mut app = cx.new_app();
        let _window = boot(&mut app, &paths);
        let tour_ext = tour(&app);

        // Save #1: debounced store save.
        app.update(|cx| tour_ext.store(cx, "count", json!(1)));
        settle(&app, Duration::from_millis(450));
        // Save #2: second debounced store save.
        app.update(|cx| tour_ext.store(cx, "count", json!(2)));
        settle(&app, Duration::from_millis(450));
        // Save #3: quit flush.
        app.update(|cx| tour_ext.store(cx, "count", json!(3)));
        app.quit();
        app.run_until_parked();

        assert_one_skipped_save(trace, "store-save", "tour.json");
    });
}

#[gpui::test]
fn two_newer_store_files_each_log_save_skipped_once(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_bytes(
            &paths.store_dir().join("tour.json"),
            br#"{"version": 99, "values": {}}"#,
        );
        write_bytes(
            &paths.store_dir().join("other.json"),
            br#"{"version": 99, "values": {}}"#,
        );

        let mut app = cx.new_app();
        let _window = boot(&mut app, &paths);
        let tour_ext = tour(&app);
        let other_ext = other(&app);

        app.update(|cx| {
            tour_ext.store(cx, "count", json!(1));
            other_ext.store(cx, "count", json!(1));
        });
        settle(&app, Duration::from_millis(450));
        app.update(|cx| {
            tour_ext.store(cx, "count", json!(2));
            other_ext.store(cx, "count", json!(2));
        });
        app.quit();
        app.run_until_parked();

        let skipped = skipped_save_events(trace);
        assert_eq!(
            skipped.len(),
            2,
            "expected one `save skipped` per non-writable extension store (2 total), got: {skipped:#?}",
        );
        for (event, file, stack) in &skipped {
            assert_eq!(event.level, tracing::Level::INFO);
            assert!(
                stack.iter().any(|name| name == "store-save"),
                "expected `store-save` on span stack, got {stack:?}",
            );
            assert!(!file.contains(HOME_SENTINEL));
        }
        let mut files: Vec<&str> = skipped.iter().map(|(_, file, _)| file.as_str()).collect();
        files.sort_unstable();
        assert_eq!(
            files,
            vec!["other.json", "tour.json"],
            "expected each `save skipped` to name its store file's basename one for one, got: {skipped:#?}",
        );
    });
}
