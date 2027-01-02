//! Acceptance tests for step 2 of `data-migrations`: the six saved JSON files
//! (`layout.json`, `layouts/<name>.json`, `session.json`, `window.json`,
//! `state.json`, and `store/<extension>.json`) never overwrite a newer version,
//! move corrupt files to `<file>.corrupt.bak` before saving fresh state, and
//! keep missing-file behavior unchanged.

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
use yard_paths::Paths;
use yard_product::Product;
use yard_shell::{AutostartBackend, Extension, NodeState, SecretStore, TrayBackend};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-app-data-migrations-{}-{}-{nanos:x}",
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
    tour_initial_stored: Option<Value>,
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
    let initial = ext.stored(cx, "count");
    let harness = cx.default_global::<Harness>();
    harness.tour_initial_stored = initial;
    harness.tour = Some(ext.clone());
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

fn corrupt_backup_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".corrupt.bak");
    name.into()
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
    let window = app.read(|cx| {
        *cx.windows()
            .first()
            .expect("startup opened at least one window")
    });
    draw(window, app);
    window
}

fn draw(window: AnyWindowHandle, app: &mut TestAppContext) {
    window
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    app.run_until_parked();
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

fn is_node_hidden(app: &mut TestAppContext, window: gpui::AnyWindowHandle, node: &str) -> bool {
    window
        .update(app, |_, window, cx| {
            yard_shell::inspect(window, cx)
                .into_iter()
                .find(|info| info.id.as_ref() == node)
                .unwrap_or_else(|| panic!("node {node:?} not in layout"))
                .hidden
        })
        .unwrap()
}

fn set_card_count(app: &mut TestAppContext, node: &str, count: u64) {
    app.update(|cx| {
        let card = cx.global::<Harness>().cards[node]
            .upgrade()
            .unwrap_or_else(|| panic!("card {node:?} is alive"));
        card.update(cx, |card, _| card.count = count);
        yard_shell::state_changed(cx);
    });
}

fn card_count(app: &TestAppContext, node: &str) -> u64 {
    app.read(|cx| {
        cx.global::<Harness>().cards[node]
            .upgrade()
            .unwrap_or_else(|| panic!("card {node:?} is alive"))
            .read(cx)
            .count
    })
}

fn read_json(path: &Path) -> Value {
    let text = fs::read_to_string(path).unwrap_or_else(|err| panic!("read {path:?}: {err}"));
    serde_json::from_str(&text).unwrap_or_else(|err| panic!("parse {path:?}: {err}\n{text}"))
}

// ---------------------------------------------------------------------------
// 1. layout.json
// ---------------------------------------------------------------------------

#[gpui::test]
fn layout_json_newer_version_is_never_overwritten(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let file = paths.layout_file();
    let original = br#"{ "version": 99, "operations": [], "future": "keep-layout-bytes" }
"#;
    write_bytes(&file, original);

    let mut app = cx.new_app();
    let window = boot(&mut app, &paths);
    assert_eq!(fs::read(&file).unwrap(), original);
    assert!(!corrupt_backup_path(&file).exists());

    let host = tour(&app);
    window
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", true);
            host.set_hidden(window, cx, "b", true);
        })
        .unwrap();
    settle(&app, Duration::from_millis(500));
    assert_eq!(
        fs::read(&file).unwrap(),
        original,
        "layout.json with version 99 must stay byte for byte after layout mutations and debounce",
    );

    app.quit();
    app.run_until_parked();
    assert_eq!(
        fs::read(&file).unwrap(),
        original,
        "layout.json with version 99 must stay byte for byte after quit",
    );
    assert!(!corrupt_backup_path(&file).exists());
}

#[gpui::test]
fn layout_json_newer_version_survives_reset_layout(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let file = paths.layout_file();
    let original = br#"{ "version": 99, "operations": [], "future": "keep-after-reset" }
"#;
    write_bytes(&file, original);

    let mut app = cx.new_app();
    let window = boot(&mut app, &paths);
    let host = tour(&app);

    // Build a non-empty user layer so reset_layout takes its save path rather than returning early.
    window
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", true);
        })
        .unwrap();
    assert!(is_node_hidden(&mut app, window, "a"));
    assert_eq!(
        window
            .update(&mut app, |_, window, cx| yard_shell::user_layer_len(
                window, cx
            ))
            .unwrap(),
        1
    );

    window
        .update(&mut app, |_, window, cx| host.reset_layout(window, cx))
        .unwrap();
    settle(&app, Duration::from_millis(500));
    assert!(
        !is_node_hidden(&mut app, window, "a"),
        "reset_layout must still clear the in-memory default user layer",
    );
    assert_eq!(
        window
            .update(&mut app, |_, window, cx| yard_shell::user_layer_len(
                window, cx
            ))
            .unwrap(),
        0
    );
    assert_eq!(
        fs::read(&file).unwrap(),
        original,
        "reset_layout on default layout must leave newer layout.json byte for byte",
    );

    app.quit();
    app.run_until_parked();
    assert_eq!(
        fs::read(&file).unwrap(),
        original,
        "newer layout.json must stay byte for byte after reset_layout and quit",
    );
    assert!(!corrupt_backup_path(&file).exists());
}

#[gpui::test]
fn layout_json_corrupt_is_backed_up_and_replaced_with_fresh_state(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let file = paths.layout_file();
    let corrupt = b"{ not valid json for layout";
    write_bytes(&file, corrupt);

    let mut app = cx.new_app();
    let window = boot(&mut app, &paths);
    assert_eq!(
        fs::read(corrupt_backup_path(&file)).unwrap(),
        corrupt,
        "corrupt layout.json must be moved to layout.json.corrupt.bak with its exact bytes",
    );

    let host = tour(&app);
    window
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", true);
        })
        .unwrap();
    settle(&app, Duration::from_millis(500));
    app.quit();
    app.run_until_parked();

    let saved = read_json(&file);
    assert_eq!(saved["version"], json!(1));
    assert!(
        saved["operations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|op| op["op"] == "hide" && op["node"] == "a"),
        "fresh layout.json should record the hide operation: {saved}",
    );
    assert_eq!(fs::read(corrupt_backup_path(&file)).unwrap(), corrupt);
}

#[gpui::test]
fn layout_json_missing_behaves_as_today(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let file = paths.layout_file();
    assert!(!file.exists());

    let mut app = cx.new_app();
    let window = boot(&mut app, &paths);
    assert!(!is_node_hidden(&mut app, window, "a"));
    assert!(!corrupt_backup_path(&file).exists());

    let host = tour(&app);
    window
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", true);
        })
        .unwrap();
    settle(&app, Duration::from_millis(500));
    app.quit();
    app.run_until_parked();

    let saved = read_json(&file);
    assert_eq!(saved["version"], json!(1));
    assert!(!corrupt_backup_path(&file).exists());

    // Remove session.json so the second start restores directly from layout.json.
    let _ = fs::remove_file(paths.session_file());
    let mut restart = cx.new_app();
    let window = boot(&mut restart, &paths);
    assert!(
        is_node_hidden(&mut restart, window, "a"),
        "restarting with saved layout.json must restore hidden node `a`",
    );
}

// ---------------------------------------------------------------------------
// 2. layouts/<name>.json
// ---------------------------------------------------------------------------

#[gpui::test]
fn named_layout_json_newer_version_is_never_overwritten(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let named_file = paths.named_layout_file("tour.alt");
    let default_file = paths.layout_file();
    let original = br#"{ "version": 99, "operations": [], "future": "keep-named-layout" }
"#;
    write_bytes(&named_file, original);

    let mut app = cx.new_app();
    let window = boot(&mut app, &paths);
    let host = tour(&app);

    window
        .update(&mut app, |_, window, cx| {
            host.show_layout(window, cx, "tour.alt");
        })
        .unwrap();
    app.run_until_parked();
    assert_eq!(fs::read(&named_file).unwrap(), original);
    assert!(!corrupt_backup_path(&named_file).exists());

    window
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", true);
            host.set_hidden(window, cx, "b", true);
        })
        .unwrap();
    settle(&app, Duration::from_millis(500));
    assert_eq!(
        fs::read(&named_file).unwrap(),
        original,
        "layouts/tour.alt.json with version 99 must stay byte for byte after mutations",
    );

    // Writability is per path: switching back to yard.default must still save layout.json.
    window
        .update(&mut app, |_, window, cx| {
            host.show_layout(window, cx, "yard.default");
            host.set_hidden(window, cx, "a", true);
        })
        .unwrap();
    settle(&app, Duration::from_millis(500));
    app.quit();
    app.run_until_parked();

    assert_eq!(
        fs::read(&named_file).unwrap(),
        original,
        "layouts/tour.alt.json with version 99 must stay byte for byte after quit",
    );
    assert!(!corrupt_backup_path(&named_file).exists());
    assert_eq!(
        read_json(&default_file)["version"],
        json!(1),
        "a newer named layout must not block saving layout.json",
    );
}

#[gpui::test]
fn named_layout_json_newer_version_survives_reset_layout(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let named_file = paths.named_layout_file("tour.alt");
    let original = br#"{ "version": 99, "operations": [], "future": "keep-named-after-reset" }
"#;
    write_bytes(&named_file, original);

    let mut app = cx.new_app();
    let window = boot(&mut app, &paths);
    let host = tour(&app);

    window
        .update(&mut app, |_, window, cx| {
            host.show_layout(window, cx, "tour.alt");
        })
        .unwrap();
    app.run_until_parked();

    // Build a non-empty user layer on the named layout so reset_layout actually invokes save.
    window
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", true);
        })
        .unwrap();
    assert!(is_node_hidden(&mut app, window, "a"));
    assert_eq!(
        window
            .update(&mut app, |_, window, cx| yard_shell::user_layer_len(
                window, cx
            ))
            .unwrap(),
        1
    );

    window
        .update(&mut app, |_, window, cx| host.reset_layout(window, cx))
        .unwrap();
    settle(&app, Duration::from_millis(500));
    assert!(
        !is_node_hidden(&mut app, window, "a"),
        "reset_layout must clear the named layout's user layer in memory",
    );
    assert!(
        is_node_hidden(&mut app, window, "c"),
        "reset_layout must keep the named layout's own operations",
    );
    assert_eq!(
        window
            .update(&mut app, |_, window, cx| yard_shell::user_layer_len(
                window, cx
            ))
            .unwrap(),
        0
    );
    assert_eq!(
        fs::read(&named_file).unwrap(),
        original,
        "reset_layout on a named layout must leave newer layouts/tour.alt.json byte for byte",
    );

    app.quit();
    app.run_until_parked();
    assert_eq!(
        fs::read(&named_file).unwrap(),
        original,
        "newer layouts/tour.alt.json must stay byte for byte after reset_layout and quit",
    );
    assert!(!corrupt_backup_path(&named_file).exists());
}

#[gpui::test]
fn named_layout_json_corrupt_is_backed_up_and_replaced_with_fresh_state(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let named_file = paths.named_layout_file("tour.alt");
    let corrupt = b"<<< corrupt named layout >>>";
    write_bytes(&named_file, corrupt);

    let mut app = cx.new_app();
    let window = boot(&mut app, &paths);
    let host = tour(&app);

    window
        .update(&mut app, |_, window, cx| {
            host.show_layout(window, cx, "tour.alt");
        })
        .unwrap();
    app.run_until_parked();
    assert_eq!(
        fs::read(corrupt_backup_path(&named_file)).unwrap(),
        corrupt,
        "corrupt layouts/tour.alt.json must be moved to .corrupt.bak with its exact bytes",
    );

    window
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", true);
        })
        .unwrap();
    settle(&app, Duration::from_millis(500));
    app.quit();
    app.run_until_parked();

    let saved = read_json(&named_file);
    assert_eq!(saved["version"], json!(1));
    assert!(
        saved["operations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|op| op["op"] == "hide" && op["node"] == "a"),
        "fresh layouts/tour.alt.json should record the hide operation: {saved}",
    );
    assert_eq!(fs::read(corrupt_backup_path(&named_file)).unwrap(), corrupt);
}

#[gpui::test]
fn named_layout_json_missing_behaves_as_today(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let named_file = paths.named_layout_file("tour.alt");
    assert!(!named_file.exists());

    let mut app = cx.new_app();
    let window = boot(&mut app, &paths);
    let host = tour(&app);

    window
        .update(&mut app, |_, window, cx| {
            host.show_layout(window, cx, "tour.alt");
        })
        .unwrap();
    app.run_until_parked();
    assert!(is_node_hidden(&mut app, window, "c"));
    assert!(!is_node_hidden(&mut app, window, "a"));
    assert!(!corrupt_backup_path(&named_file).exists());

    window
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", true);
        })
        .unwrap();
    settle(&app, Duration::from_millis(500));
    app.quit();
    app.run_until_parked();

    let saved = read_json(&named_file);
    assert_eq!(saved["version"], json!(1));
    assert!(!corrupt_backup_path(&named_file).exists());

    // Remove session.json so the second start reads layouts/tour.alt.json from disk.
    let _ = fs::remove_file(paths.session_file());
    let mut restart = cx.new_app();
    let window = boot(&mut restart, &paths);
    let host = tour(&restart);
    window
        .update(&mut restart, |_, window, cx| {
            host.show_layout(window, cx, "tour.alt");
        })
        .unwrap();
    restart.run_until_parked();
    assert!(
        is_node_hidden(&mut restart, window, "a"),
        "restarting and switching to tour.alt must restore hidden node `a`",
    );
}

// ---------------------------------------------------------------------------
// 3. session.json
// ---------------------------------------------------------------------------

#[gpui::test]
fn session_json_newer_version_is_never_overwritten(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let file = paths.session_file();
    let original = br#"{ "version": 99, "windows": [], "future": "keep-session-bytes" }
"#;
    write_bytes(&file, original);

    let mut app = cx.new_app();
    let window = boot(&mut app, &paths);
    assert_eq!(fs::read(&file).unwrap(), original);
    assert!(!corrupt_backup_path(&file).exists());

    // Trigger both layout and bounds changes, let the 100 ms debounce fire, then quit.
    let host = tour(&app);
    window
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", true);
        })
        .unwrap();
    app.simulate_window_resize(window, size(px(960.), px(640.)));
    settle(&app, Duration::from_millis(500));
    assert_eq!(
        fs::read(&file).unwrap(),
        original,
        "session.json with version 99 must stay byte for byte after debounced save",
    );

    window
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "b", true);
        })
        .unwrap();
    app.quit();
    app.run_until_parked();
    assert_eq!(
        fs::read(&file).unwrap(),
        original,
        "session.json with version 99 must stay byte for byte after quit",
    );
    assert!(!corrupt_backup_path(&file).exists());
}

#[gpui::test]
fn session_json_corrupt_is_backed_up_and_replaced_with_fresh_state(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let file = paths.session_file();
    let corrupt = b"not json session bytes !!!";
    write_bytes(&file, corrupt);

    let mut app = cx.new_app();
    let window = boot(&mut app, &paths);
    assert_eq!(
        fs::read(corrupt_backup_path(&file)).unwrap(),
        corrupt,
        "corrupt session.json must be moved to session.json.corrupt.bak with its exact bytes",
    );

    let host = tour(&app);
    window
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", true);
        })
        .unwrap();
    settle(&app, Duration::from_millis(500));
    app.quit();
    app.run_until_parked();

    let saved = read_json(&file);
    assert_eq!(saved["version"], json!(1));
    assert_eq!(saved["windows"].as_array().unwrap().len(), 1);
    assert_eq!(fs::read(corrupt_backup_path(&file)).unwrap(), corrupt);
}

#[gpui::test]
fn session_json_missing_behaves_as_today(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let file = paths.session_file();
    assert!(!file.exists());

    let mut app = cx.new_app();
    let window = boot(&mut app, &paths);
    let host = tour(&app);
    window
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", true);
        })
        .unwrap();
    settle(&app, Duration::from_millis(500));
    app.quit();
    app.run_until_parked();

    let saved = read_json(&file);
    assert_eq!(saved["version"], json!(1));
    assert_eq!(saved["windows"].as_array().unwrap().len(), 1);
    assert!(!corrupt_backup_path(&file).exists());

    // Remove layout.json so the second start restores the hidden node strictly from session.json.
    let _ = fs::remove_file(paths.layout_file());
    let mut restart = cx.new_app();
    let window = boot(&mut restart, &paths);
    assert!(
        is_node_hidden(&mut restart, window, "a"),
        "restarting with saved session.json must restore hidden node `a`",
    );
}

#[gpui::test]
fn valid_session_restored_with_newer_layout_and_window_leaves_both_untouched(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let session_file = paths.session_file();
    let layout_file = paths.layout_file();
    let window_file = paths.window_file();

    let valid_session = json!({
        "version": 1,
        "windows": [
            {
                "bounds": {
                    "state": "windowed",
                    "x": 0.0,
                    "y": 0.0,
                    "width": 900.0,
                    "height": 600.0,
                },
                "display": null,
                "layout": "yard.default",
                "layers": {},
            },
        ],
    })
    .to_string();
    let original_layout =
        br#"{ "version": 99, "operations": [], "future": "keep-layout-with-session" }
"#;
    let original_window = br#"{ "version": 99, "display": "00000000-0000-0000-0000-000000000000", "future": "keep-window-with-session" }
"#;
    write_bytes(&session_file, valid_session.as_bytes());
    write_bytes(&layout_file, original_layout);
    write_bytes(&window_file, original_window);

    let mut app = cx.new_app();
    let window = boot(&mut app, &paths);
    assert!(
        window
            .update(&mut app, |_, window, _| window.is_window_active())
            .unwrap(),
        "restored main session window must be active so bounds saves run",
    );
    assert_eq!(fs::read(&layout_file).unwrap(), original_layout);
    assert_eq!(fs::read(&window_file).unwrap(), original_window);
    assert!(!corrupt_backup_path(&layout_file).exists());
    assert!(!corrupt_backup_path(&window_file).exists());

    // Mutate layout and resize the window, then wait past the debounce timers.
    let host = tour(&app);
    window
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", true);
        })
        .unwrap();
    app.simulate_window_resize(window, size(px(1024.), px(768.)));
    settle(&app, Duration::from_millis(500));

    assert_eq!(
        fs::read(&layout_file).unwrap(),
        original_layout,
        "newer layout.json must stay byte for byte after changes and debounce when restored from a valid session",
    );
    assert_eq!(
        fs::read(&window_file).unwrap(),
        original_window,
        "newer window.json must stay byte for byte after resize and debounce when restored from a valid session",
    );
    // Confirm the writable session.json actually saved our changes.
    let saved_session = read_json(&session_file);
    assert_eq!(saved_session["version"], json!(1));
    assert_eq!(
        saved_session["windows"][0]["bounds"]["width"],
        json!(1024.0)
    );
    assert_eq!(
        saved_session["windows"][0]["bounds"]["height"],
        json!(768.0)
    );

    // Queue another layout change and resize right before quitting so quit flushes run too.
    window
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "b", true);
        })
        .unwrap();
    app.simulate_window_resize(window, size(px(1140.), px(820.)));
    app.quit();
    app.run_until_parked();

    assert_eq!(
        fs::read(&layout_file).unwrap(),
        original_layout,
        "newer layout.json must stay byte for byte after quit when restored from a valid session",
    );
    assert_eq!(
        fs::read(&window_file).unwrap(),
        original_window,
        "newer window.json must stay byte for byte after quit when restored from a valid session",
    );
    assert!(!corrupt_backup_path(&layout_file).exists());
    assert!(!corrupt_backup_path(&window_file).exists());
}

// ---------------------------------------------------------------------------
// 4. window.json
// ---------------------------------------------------------------------------

#[gpui::test]
fn window_json_newer_version_is_never_overwritten(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let file = paths.window_file();
    let original = br#"{ "version": 99, "display": "00000000-0000-0000-0000-000000000000", "future": "keep-window" }
"#;
    write_bytes(&file, original);

    let mut app = cx.new_app();
    let window = boot(&mut app, &paths);
    assert!(
        window
            .update(&mut app, |_, window, _| window.is_window_active())
            .unwrap(),
        "startup window should be active so bounds saves would run",
    );
    assert_eq!(fs::read(&file).unwrap(), original);
    assert!(!corrupt_backup_path(&file).exists());

    app.simulate_window_resize(window, size(px(1024.), px(768.)));
    settle(&app, Duration::from_millis(500));
    assert_eq!(
        fs::read(&file).unwrap(),
        original,
        "window.json with version 99 must stay byte for byte after debounced bounds save",
    );

    // Queue another resize right before quitting so the quit flush also runs.
    app.simulate_window_resize(window, size(px(1140.), px(820.)));
    app.quit();
    app.run_until_parked();
    assert_eq!(
        fs::read(&file).unwrap(),
        original,
        "window.json with version 99 must stay byte for byte after quit flush",
    );
    assert!(!corrupt_backup_path(&file).exists());
}

#[gpui::test]
fn window_json_corrupt_is_backed_up_and_replaced_with_fresh_state(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let file = paths.window_file();
    let corrupt = b"corrupt window bounds payload";
    write_bytes(&file, corrupt);

    let mut app = cx.new_app();
    let window = boot(&mut app, &paths);
    assert_eq!(
        fs::read(corrupt_backup_path(&file)).unwrap(),
        corrupt,
        "corrupt window.json must be moved to window.json.corrupt.bak with its exact bytes",
    );

    app.simulate_window_resize(window, size(px(1024.), px(768.)));
    settle(&app, Duration::from_millis(500));
    app.quit();
    app.run_until_parked();

    let saved = read_json(&file);
    assert_eq!(saved["version"], json!(1));
    assert_eq!(saved["bounds"]["width"], json!(1024.0));
    assert_eq!(saved["bounds"]["height"], json!(768.0));
    assert_eq!(fs::read(corrupt_backup_path(&file)).unwrap(), corrupt);
}

#[gpui::test]
fn window_json_missing_behaves_as_today(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let file = paths.window_file();
    assert!(!file.exists());

    let mut app = cx.new_app();
    let window = boot(&mut app, &paths);
    let expected_display = app.read(|cx| {
        cx.displays()
            .into_iter()
            .next()
            .expect("test app has a display")
            .uuid()
            .unwrap()
            .to_string()
    });
    app.simulate_window_resize(window, size(px(1024.), px(768.)));
    settle(&app, Duration::from_millis(500));

    let restored = app.read(|cx| yard_shell::saved_window_bounds(cx, &file));
    let (bounds, _) = restored.expect("saved window.json must restore bounds on the same display");
    assert_eq!(
        bounds.get_bounds().size,
        size(px(1024.), px(768.)),
        "saved window.json must restore the saved size",
    );

    app.quit();
    app.run_until_parked();

    let saved = read_json(&file);
    assert_eq!(saved["version"], json!(1));
    assert_eq!(saved["display"], json!(expected_display));
    assert_eq!(saved["bounds"]["width"], json!(1024.0));
    assert_eq!(saved["bounds"]["height"], json!(768.0));
    assert!(!corrupt_backup_path(&file).exists());
}

// ---------------------------------------------------------------------------
// 5. state.json
// ---------------------------------------------------------------------------

#[gpui::test]
fn state_json_newer_version_is_never_overwritten(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let file = paths.state_file();
    let original = br#"{ "version": 99, "windows": [], "future": "keep-state-bytes" }
"#;
    write_bytes(&file, original);

    let mut app = cx.new_app();
    let _window = boot(&mut app, &paths);
    assert_eq!(card_count(&app, "a"), 0);
    assert_eq!(fs::read(&file).unwrap(), original);
    assert!(!corrupt_backup_path(&file).exists());

    set_card_count(&mut app, "a", 42);
    settle(&app, Duration::from_millis(500));
    assert_eq!(
        fs::read(&file).unwrap(),
        original,
        "state.json with version 99 must stay byte for byte after debounced state save",
    );

    set_card_count(&mut app, "a", 99);
    app.quit();
    app.run_until_parked();
    assert_eq!(
        fs::read(&file).unwrap(),
        original,
        "state.json with version 99 must stay byte for byte after quit flush",
    );
    assert!(!corrupt_backup_path(&file).exists());
}

#[gpui::test]
fn state_json_corrupt_is_backed_up_and_replaced_with_fresh_state(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let file = paths.state_file();
    let corrupt = b"not json state bytes";
    write_bytes(&file, corrupt);

    let mut app = cx.new_app();
    let _window = boot(&mut app, &paths);
    assert_eq!(
        fs::read(corrupt_backup_path(&file)).unwrap(),
        corrupt,
        "corrupt state.json must be moved to state.json.corrupt.bak with its exact bytes",
    );

    set_card_count(&mut app, "a", 42);
    settle(&app, Duration::from_millis(500));
    app.quit();
    app.run_until_parked();

    let saved = read_json(&file);
    assert_eq!(saved["version"], json!(1));
    assert_eq!(saved["windows"][0]["a"]["state"]["count"], json!(42));
    assert_eq!(fs::read(corrupt_backup_path(&file)).unwrap(), corrupt);
}

#[gpui::test]
fn state_json_missing_behaves_as_today(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let file = paths.state_file();
    assert!(!file.exists());

    let mut app = cx.new_app();
    let _window = boot(&mut app, &paths);
    assert_eq!(card_count(&app, "a"), 0);
    assert!(!corrupt_backup_path(&file).exists());

    set_card_count(&mut app, "a", 42);
    settle(&app, Duration::from_millis(500));
    app.quit();
    app.run_until_parked();

    let saved = read_json(&file);
    assert_eq!(saved["version"], json!(1));
    assert_eq!(saved["windows"][0]["a"]["state"]["count"], json!(42));
    assert!(!corrupt_backup_path(&file).exists());

    let mut restart = cx.new_app();
    let _window = boot(&mut restart, &paths);
    assert_eq!(
        card_count(&restart, "a"),
        42,
        "restarting with saved state.json must restore node state",
    );
}

// ---------------------------------------------------------------------------
// 6. store/<extension>.json
// ---------------------------------------------------------------------------

#[gpui::test]
fn store_json_newer_version_is_never_overwritten(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let tour_file = paths.store_dir().join("tour.json");
    let other_file = paths.store_dir().join("other.json");
    let original = br#"{ "version": 99, "values": { "count": 500 }, "future": "keep-store" }
"#;
    write_bytes(&tour_file, original);

    let mut app = cx.new_app();
    let _window = boot(&mut app, &paths);
    assert_eq!(
        app.read(|cx| cx.global::<Harness>().tour_initial_stored.clone()),
        None
    );
    assert_eq!(fs::read(&tour_file).unwrap(), original);
    assert!(!corrupt_backup_path(&tour_file).exists());

    let tour_ext = tour(&app);
    let other_ext = other(&app);
    app.update(|cx| {
        tour_ext.store(cx, "count", json!(7));
        other_ext.store(cx, "count", json!(2));
    });
    assert_eq!(
        app.update(|cx| tour_ext.stored(cx, "count")),
        Some(json!(7))
    );
    settle(&app, Duration::from_millis(500));
    assert_eq!(
        fs::read(&tour_file).unwrap(),
        original,
        "store/tour.json with version 99 must stay byte for byte after debounced save",
    );

    app.update(|cx| tour_ext.store(cx, "count", json!(11)));
    app.quit();
    app.run_until_parked();
    assert_eq!(
        fs::read(&tour_file).unwrap(),
        original,
        "store/tour.json with version 99 must stay byte for byte after quit flush",
    );
    assert!(!corrupt_backup_path(&tour_file).exists());

    // Writability is per extension store: `other` must still save its own file.
    let other_saved = read_json(&other_file);
    assert_eq!(other_saved["version"], json!(1));
    assert_eq!(other_saved["values"]["count"], json!(2));
}

#[gpui::test]
fn store_json_newer_version_survives_unstore(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let tour_file = paths.store_dir().join("tour.json");
    let original =
        br#"{ "version": 99, "values": { "count": 500 }, "future": "keep-after-unstore" }
"#;
    write_bytes(&tour_file, original);

    let mut app = cx.new_app();
    let _window = boot(&mut app, &paths);
    let tour_ext = tour(&app);

    // Populate a key in memory so `unstore` actually removes a present entry and triggers a save.
    app.update(|cx| tour_ext.store(cx, "count", json!(7)));
    settle(&app, Duration::from_millis(500));
    assert_eq!(fs::read(&tour_file).unwrap(), original);

    app.update(|cx| tour_ext.unstore(cx, "count"));
    assert_eq!(app.update(|cx| tour_ext.stored(cx, "count")), None);
    settle(&app, Duration::from_millis(500));
    assert_eq!(
        fs::read(&tour_file).unwrap(),
        original,
        "unstore on a protected store must leave store/tour.json byte for byte after debounce",
    );

    // Also queue an unstore immediately before quit so the quit flush runs.
    app.update(|cx| {
        tour_ext.store(cx, "temp", json!(1));
        tour_ext.unstore(cx, "temp");
    });
    app.quit();
    app.run_until_parked();
    assert_eq!(
        fs::read(&tour_file).unwrap(),
        original,
        "unstore on a protected store must leave store/tour.json byte for byte after quit",
    );
    assert!(!corrupt_backup_path(&tour_file).exists());
}

#[gpui::test]
fn store_json_corrupt_is_backed_up_and_replaced_with_fresh_state(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let file = paths.store_dir().join("tour.json");
    let corrupt = b"{ broken extension store json";
    write_bytes(&file, corrupt);

    let mut app = cx.new_app();
    let _window = boot(&mut app, &paths);
    assert_eq!(
        fs::read(corrupt_backup_path(&file)).unwrap(),
        corrupt,
        "corrupt store/tour.json must be moved to store/tour.json.corrupt.bak with its exact bytes",
    );

    let tour_ext = tour(&app);
    app.update(|cx| tour_ext.store(cx, "count", json!(11)));
    settle(&app, Duration::from_millis(500));
    app.quit();
    app.run_until_parked();

    let saved = read_json(&file);
    assert_eq!(saved["version"], json!(1));
    assert_eq!(saved["values"]["count"], json!(11));
    assert_eq!(fs::read(corrupt_backup_path(&file)).unwrap(), corrupt);
}

#[gpui::test]
fn store_json_missing_behaves_as_today(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let file = paths.store_dir().join("tour.json");
    assert!(!file.exists());

    let mut app = cx.new_app();
    let _window = boot(&mut app, &paths);
    assert_eq!(
        app.read(|cx| cx.global::<Harness>().tour_initial_stored.clone()),
        None
    );
    assert!(!corrupt_backup_path(&file).exists());

    let tour_ext = tour(&app);
    app.update(|cx| tour_ext.store(cx, "count", json!(11)));
    settle(&app, Duration::from_millis(500));
    app.quit();
    app.run_until_parked();

    let saved = read_json(&file);
    assert_eq!(saved["version"], json!(1));
    assert_eq!(saved["values"]["count"], json!(11));
    assert!(!corrupt_backup_path(&file).exists());

    let mut restart = cx.new_app();
    let _window = boot(&mut restart, &paths);
    assert_eq!(
        restart.read(|cx| cx.global::<Harness>().tour_initial_stored.clone()),
        Some(json!(11)),
        "restarting with saved store/tour.json must read back stored values",
    );
}
