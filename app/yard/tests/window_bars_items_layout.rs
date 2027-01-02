use gpui::{App, AppContext, TestAppContext, VisualTestContext};
use serde_json::{Value, json};
use std::{cell::RefCell, fs, time::Duration};
use tracing::Level;
use yard_app::{Bars, Init};
use yard_shell::{AutostartBackend, Extension, SecretStore, TrayBackend};
use yard_test::{TestApp, TestAppBuilder, Trace, capture_trace};

yard_test::install_before_main!();

const MOVED: [&str; 2] = ["moved-title", "moved-status"];
const ADDED: [&str; 2] = ["added-title", "added-status"];
const SLOTS: [(&str, &str, &str); 6] = [
    ("bad-title-left", "title_bar", "left"),
    ("bad-title-center", "title_bar", "center"),
    ("bad-title-right", "title_bar", "right"),
    ("bad-status-left", "status_bar", "left"),
    ("bad-status-center", "status_bar", "center"),
    ("bad-status-right", "status_bar", "right"),
];

struct LayoutExtension(Extension);
impl gpui::Global for LayoutExtension {}

fn builder(init: Init) -> TestAppBuilder {
    TestApp::builder()
        .application(yard::startup::application().bars(Bars::default()))
        .extension("probe", init)
}

fn document(cx: &mut App, ext: &Extension) {
    cx.set_global(LayoutExtension(ext.clone()));
    ext.place_root(cx, "document", "yard.row");
}

fn refused_placements(cx: &mut App, ext: &Extension) {
    document(cx, ext);
    for (id, bar, slot) in SLOTS {
        ext.place(cx, id, "yard.row", bar, slot);
    }
}

fn assert_single_info(trace: &Trace, group: &str, node: &str) {
    let groups = trace.groups();
    let matches: Vec<_> = groups
        .iter()
        .filter(|g| g.name == group && g.fields.get("node").is_some_and(|id| id == node))
        .collect();
    assert_eq!(matches.len(), 1, "{group}/{node}");
    let lines = trace.lines_in(matches[0]);
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.level == Level::INFO)
            .count(),
        1,
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .all(|line| line.level != Level::WARN && line.level != Level::ERROR),
        "{lines:?}"
    );
}

#[gpui::test]
fn place_refuses_free_nodes_in_all_six_bar_slots(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let app = builder(refused_placements).boot(cx);
        app.draw(cx);
        let mut visual = app.visual(cx);
        for (id, _, _) in SLOTS {
            assert_single_info(trace, "node-place", id);
        }
        visual.update(|window, cx| {
            let nodes = yard_shell::inspect(window, cx);
            assert!(
                nodes
                    .iter()
                    .all(|node| SLOTS.iter().all(|(id, _, _)| node.id != *id))
            );
        });
        assert!(visual.debug_bounds("yard-title-bar").is_some());
        assert!(visual.debug_bounds("yard-status-bar").is_none());
        trace.assert_no_errors();
    });
}

fn optional(cx: &mut App, ext: &Extension) {
    ext.register(cx, "optional.node", &[], |_, _, _, cx| {
        cx.new(|_| gpui::Empty).into()
    });
    for id in MOVED {
        ext.place(cx, id, "optional.node", "document", "children");
    }
}

#[gpui::test]
fn legacy_bar_adds_and_moves_are_dropped_with_all_extensions_enabled(cx: &mut TestAppContext) {
    assert_legacy_bars_dropped(cx, true);
}

#[gpui::test]
fn legacy_bar_adds_and_moves_are_dropped_with_the_owning_extension_disabled(
    cx: &mut TestAppContext,
) {
    assert_legacy_bars_dropped(cx, false);
}

fn assert_legacy_bars_dropped(cx: &mut TestAppContext, enabled: bool) {
    let mut setup = cx.new_app();
    let home = builder(document)
        .settings(json!({"extensions":{"optional":enabled}}))
        .boot(&mut setup);
    let file = home.paths().layout_file();
    let old = include_bytes!("fixtures/window-bars-legacy-items-layout.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, old).unwrap();

    capture_trace(|trace| {
        let running = cx.new_app();
        running.update(|cx| {
            let app = yard::startup::application().bars(Bars::default());
            let extensions: &[(&str, Init)] = &[("probe", document), ("optional", optional)];
            yard_app::init_with_backends(
                cx,
                app,
                home.paths(),
                extensions,
                |_, _| Vec::new(),
                &RefCell::new(yard_app::OpenUrls::default()),
                yard_app::Backends {
                    secret_store: Some(SecretStore::memory()),
                    tray_backend: Some(TrayBackend::memory()),
                    autostart_backend: Some(AutostartBackend::memory()),
                },
            );
            yard_app::open_initial_windows(cx, app, home.paths());
        });
        running.run_until_parked();
        let window = running.windows()[0];
        let mut visual = VisualTestContext::from_window(window, &running);
        visual.update(|window, cx| {
            let tree = yard_shell::inspect(window, cx);
            assert_eq!(
                tree.iter()
                    .find(|node| node.id == "document")
                    .unwrap()
                    .props["restored"],
                true
            );
            assert!(tree.iter().any(|node| node.id == "added-body"));
            for id in ADDED {
                assert!(tree.iter().all(|node| node.id != id));
            }
            for id in MOVED {
                let node = tree.iter().find(|node| node.id == id);
                assert_eq!(node.is_some(), enabled, "{id}");
                if let Some(node) = node {
                    assert_eq!(node.depth, 1);
                    assert_eq!(node.slot.as_deref(), Some("children"));
                }
            }
            assert_eq!(yard_shell::user_layer_len(window, cx), 2);
        });
        for (op, id) in ADDED
            .map(|id| ("add", id))
            .into_iter()
            .chain(MOVED.map(|id| ("move", id)))
        {
            let skipped: Vec<_> = trace
                .lines()
                .into_iter()
                .filter(|line| {
                    line.level == Level::INFO
                        && line.message.contains("skipped")
                        && line.fields.get("node").is_some_and(|node| node == id)
                        && line.fields.get("op").is_some_and(|value| value == op)
                })
                .collect();
            assert_eq!(
                skipped.len(),
                1,
                "{op}/{id}, enabled={enabled}: {skipped:?}"
            );
        }
        visual.update(|window, cx| {
            cx.global::<LayoutExtension>().0.clone().set_props(
                window,
                cx,
                "document",
                json!({"next-save":true}),
            )
        });
        running.executor().advance_clock(Duration::from_secs(1));
        running.run_until_parked();
        let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        let operations = saved["operations"].as_array().unwrap();
        assert_eq!(operations.len(), 3, "{saved}");
        for id in ADDED.into_iter().chain(MOVED) {
            assert!(operations.iter().all(|op| op["node"] != id), "{saved}");
        }
        assert!(
            operations.iter().any(|op| op["props"]["next-save"] == true),
            "{saved}"
        );
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn session_replay_drops_legacy_bar_operations_in_the_shown_layer(cx: &mut TestAppContext) {
    assert_session_bar_cleanup(cx, "yard.default");
}

#[gpui::test]
fn session_replay_drops_legacy_bar_operations_in_an_unshown_layer(cx: &mut TestAppContext) {
    assert_session_bar_cleanup(cx, "probe.unshown");
}

fn assert_session_bar_cleanup(cx: &mut TestAppContext, layer: &str) {
    fn named(cx: &mut App, ext: &Extension) {
        document(cx, ext);
        ext.place(cx, "body-stays", "yard.row", "document", "children");
        ext.named_layout(cx, "probe.unshown", |_| {});
    }
    let mut setup = cx.new_app();
    let home = builder(named).boot(&mut setup);
    let file = home.paths().session_file();
    let mut snapshot = json!({
        "version": 1,
        "windows": [{
            "bounds":{"state":"windowed","x":0,"y":0,"width":1200,"height":900},
            "display":null,"layout":"yard.default","layers":{}
        }]
    });
    let keep = json!({"op":"props","node":"document","props":{"keep":true}});
    let operations = json!([
        {"op":"add","node":"legacy","component":"yard.column","extension":"probe","parent":"title_bar","slot":"left"},
        {"op":"move","node":"body-stays","parent":"status_bar","slot":"right","index":0},
        {"op":"props","node":"legacy","props":{"legacy":true}},
        {"op":"hide","node":"legacy"},
        {"op":"add","node":"legacy-child","component":"yard.row","extension":"probe","parent":"legacy","slot":"children"},
        {"op":"add","node":"before","component":"yard.row","extension":"probe","parent":"document","slot":"children","before":"legacy"},
        {"op":"add","node":"after","component":"yard.row","extension":"probe","parent":"document","slot":"children","after":"legacy"},
        keep
    ]);
    snapshot["windows"][0]["layers"][layer] = operations.clone();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, snapshot.to_string()).unwrap();
    capture_trace(|trace| {
        let running = cx.new_app();
        running.update(|cx| {
            let app = yard::startup::application().bars(Bars::default());
            yard_app::init_with_backends(
                cx,
                app,
                home.paths(),
                &[("probe", named)],
                |_, _| Vec::new(),
                &RefCell::new(yard_app::OpenUrls::default()),
                yard_app::Backends {
                    secret_store: Some(SecretStore::memory()),
                    tray_backend: Some(TrayBackend::memory()),
                    autostart_backend: Some(AutostartBackend::memory()),
                },
            );
            yard_app::open_initial_windows(cx, app, home.paths());
        });
        running.run_until_parked();
        let mut visual = VisualTestContext::from_window(running.windows()[0], &running);
        visual.update(|window, cx| {
            assert_eq!(yard_shell::shown_layout(cx, window), "yard.default");
            let tree = yard_shell::inspect(window, cx);
            assert!(tree.iter().any(|node| node.id == "body-stays"));
            assert!(
                tree.iter()
                    .all(|node| !["legacy", "legacy-child", "before", "after"]
                        .contains(&node.id.as_ref())),
                "{tree:?}"
            );
            assert_eq!(
                tree.iter()
                    .find(|node| node.id == "document")
                    .unwrap()
                    .props["keep"]
                    == true,
                layer == "yard.default"
            );
            cx.global::<LayoutExtension>().0.clone().set_props(
                window,
                cx,
                "document",
                json!({"save":true}),
            );
        });
        running.executor().advance_clock(Duration::from_secs(1));
        running.run_until_parked();
        let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        let mut expected = vec![keep];
        if layer == "yard.default" {
            expected.push(json!({"op":"props","node":"document","props":{"save":true}}));
        }
        assert_eq!(
            saved["windows"][0]["layers"][layer],
            json!(expected),
            "{saved}"
        );
        for op in &operations.as_array().unwrap()[..7] {
            assert!(
                trace.lines().iter().any(|line| {
                    line.level == Level::INFO
                        && line.message.contains("skipped")
                        && line.fields.get("node").map(String::as_str) == op["node"].as_str()
                        && line.fields.get("op").map(String::as_str) == op["op"].as_str()
                }),
                "no skip logged for {op} in {layer}"
            );
        }
    });
}
