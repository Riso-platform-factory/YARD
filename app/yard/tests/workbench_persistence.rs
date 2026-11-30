mod workbench_support;

use gpui::{AnyWindowHandle, Pixels, TestAppContext, VisualTestContext, point, px};
use serde_json::Value;
use std::{cell::RefCell, fs, time::Duration};
use workbench_support::*;
use yard_shell::{AutostartBackend, LastWindowPolicy, SecretStore, TrayBackend, shown_layout};
use yard_test::{TestApp, capture_logs};

fn start(cx: &mut TestAppContext, home: &TestApp, open_saved_session: bool) {
    start_with_extension(cx, home, open_saved_session, root);
}

fn start_with_extension(
    cx: &mut TestAppContext,
    home: &TestApp,
    open_saved_session: bool,
    init: yard_app::Init,
) {
    cx.update(|cx| {
        let application = yard::startup::application();
        let mut extensions = yard::startup::EXTENSIONS.to_vec();
        extensions.push(("probe", init));
        yard_app::init_with_backends(
            cx,
            application,
            home.paths(),
            &extensions,
            |_, _| Vec::new(),
            &RefCell::new(yard_app::OpenUrls::default()),
            yard_app::Backends {
                secret_store: Some(SecretStore::memory()),
                tray_backend: Some(TrayBackend::memory()),
                autostart_backend: Some(AutostartBackend::memory()),
            },
        );
        yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive);
        if open_saved_session {
            yard_app::open_initial_windows(cx, application, home.paths());
        } else {
            yard_app::open_window(cx, application, None, None);
        }
    });
    cx.run_until_parked();
}

fn show(
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    layout: &str,
) {
    visual.update(|window, cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .show_layout(window, cx, layout);
        assert_eq!(shown_layout(cx, window), layout);
    });
    draw(window, cx);
}

fn grow_primary(window: AnyWindowHandle, cx: &mut TestAppContext, delta: f32) -> Pixels {
    let mut visual = VisualTestContext::from_window(window, cx);
    let before = bounds(&mut visual, PRIMARY).size.width;
    let from = sash(&mut visual, PRIMARY);
    drag(&mut visual, from, point(from.x + px(delta), from.y));
    draw(window, cx);
    let after = bounds(&mut visual, PRIMARY).size.width;
    assert!(after >= before + px(delta - 2.));
    after
}

fn part_state(visual: &mut VisualTestContext) -> (Pixels, bool, bool) {
    let primary = bounds(visual, PRIMARY).size.width;
    visual.update(|_, cx| {
        assert_eq!(node(cx, "app-root").depth, node(cx, EDITOR).depth + 1);
        assert_eq!(node(cx, "files").depth, node(cx, PRIMARY).depth + 1);
        (primary, node(cx, PANEL).hidden, node(cx, SECONDARY).hidden)
    })
}

#[gpui::test]
fn reopening_the_last_window_keeps_the_frame(cx: &mut TestAppContext) {
    let app = large_app(cx, root);
    cx.update(|cx| yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive));
    let mut visual = app.visual(cx);
    dispatch(&mut visual, "yard::CloseWindow");
    cx.run_until_parked();
    assert!(cx.windows().is_empty());

    cx.update(yard_shell::reopen);
    cx.run_until_parked();
    let reopened = first_window(cx);
    assert_ne!(
        AnyWindowHandle::from(reopened),
        AnyWindowHandle::from(app.window())
    );
    draw(reopened.into(), cx);
    assert_tree(reopened.into(), cx);
}

#[gpui::test]
fn restart_restores_distinct_sizes_and_visibility_per_window_and_named_layout(
    cx: &mut TestAppContext,
) {
    let home = TestApp::builder().boot(cx);
    let mut running = cx.new_app();
    start_with_extension(&mut running, &home, true, populated);
    let first = AnyWindowHandle::from(first_window(&running));
    resize(first, &mut running, 1200., 900.);
    let mut first_visual = VisualTestContext::from_window(first, &running);
    dispatch(&mut first_visual, "yard::TogglePanel");
    draw(first, &mut running);
    let first_default = grow_primary(first, &mut running, 35.);
    show(&mut first_visual, &mut running, first, "probe.review");
    dispatch(&mut first_visual, "yard::ToggleSecondarySideBar");
    draw(first, &mut running);
    let first_review = grow_primary(first, &mut running, 75.);

    dispatch(&mut first_visual, "yard::NewWindow");
    running.run_until_parked();
    let second = running
        .windows()
        .into_iter()
        .find(|window| *window != first)
        .unwrap();
    resize(second, &mut running, 1200., 900.);
    let mut second_visual = VisualTestContext::from_window(second, &running);
    let second_default = grow_primary(second, &mut running, 115.);
    assert_eq!(part_state(&mut second_visual), (second_default, true, true));
    running.executor().advance_clock(Duration::from_secs(1));
    running.run_until_parked();
    let saved: Value =
        serde_json::from_slice(&fs::read(home.paths().session_file()).unwrap()).unwrap();
    assert_eq!(saved["version"], 1);
    assert_eq!(saved["windows"].as_array().unwrap().len(), 2);
    drop(first_visual);
    drop(second_visual);
    drop(running);

    let mut restart = cx.new_app();
    start_with_extension(&mut restart, &home, true, populated);
    let windows = restart.windows();
    assert_eq!(windows.len(), 2);
    let mut seen = Vec::new();
    for window in windows {
        resize(window, &mut restart, 1200., 900.);
        let mut visual = VisualTestContext::from_window(window, &restart);
        visual.update(|window, _| window.activate_window());
        restart.run_until_parked();
        let name = visual.update(|window, cx| shown_layout(cx, window));
        seen.push(name);
        match seen.last().unwrap().as_str() {
            "probe.review" => {
                assert_eq!(part_state(&mut visual), (first_review, true, false));
                show(&mut visual, &mut restart, window, "yard.default");
                assert_eq!(part_state(&mut visual), (first_default, false, true));
                show(&mut visual, &mut restart, window, "probe.review");
                assert_eq!(part_state(&mut visual), (first_review, true, false));
            }
            "yard.default" => assert_eq!(part_state(&mut visual), (second_default, true, true)),
            other => panic!("unexpected layout {other}"),
        }
    }
    seen.sort_unstable();
    assert_eq!(
        seen.iter().map(|name| name.as_str()).collect::<Vec<_>>(),
        ["probe.review", "yard.default"]
    );
}

#[gpui::test]
fn pre_frame_layout_replays_compatible_ops_and_drops_stale_ops_on_the_next_save(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        let home = TestApp::builder().boot(cx);
        let file = home.paths().layout_file();
        let legacy = include_bytes!("fixtures/workbench-pre-frame-layout.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, legacy).unwrap();

        let mut restart = cx.new_app();
        start(&mut restart, &home, false);
        let window = first_window(&restart);
        let mut visual = VisualTestContext::from_window(window.into(), &restart);
        visual.update(|window, cx| {
            assert!(node(cx, "other-document").hidden);
            let root = node(cx, "app-root");
            assert_eq!(root.props["shares"]["document"], 2);
            assert_eq!(root.depth, node(cx, EDITOR).depth + 1);
            assert_eq!(yard_shell::window_user_layer_len(window, cx), 2);
        });
        assert!(
            trace
                .records()
                .iter()
                .any(|record| record.level == log::Level::Warn
                    && record.message.contains("app-root"))
                || trace
                    .lines()
                    .iter()
                    .any(|line| line.level == tracing::Level::WARN
                        && (line.message.contains("app-root")
                            || line.fields.values().any(|value| value == "app-root"))),
            "the stale root move warns: {:?} {:?}",
            trace.warnings(),
            trace.lines()
        );
        restart.executor().advance_clock(Duration::from_secs(1));
        restart.run_until_parked();
        assert_eq!(
            fs::read(&file).unwrap(),
            legacy,
            "startup leaves the file byte-for-byte"
        );

        dispatch(&mut visual, "yard::TogglePanel");
        draw(window.into(), &mut restart);
        let rewritten: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        assert_eq!(rewritten["version"], 1);
        let operations = rewritten["operations"].as_array().unwrap();
        assert_eq!(operations.len(), 3);
        assert!(operations.iter().any(|op| op["op"] == "props"
            && op["node"] == "app-root"
            && op["props"]["shares"]["document"] == 2));
        assert!(
            operations
                .iter()
                .any(|op| op["op"] == "hide" && op["node"] == "other-document")
        );
        assert!(
            operations
                .iter()
                .any(|op| op["op"] == "show" && op["node"] == PANEL)
        );
    });
}

fn warn_about_each_collision_operation(trace: &yard_test::Trace) {
    let ids = [PANEL, "stale-child", "document"];
    let diagnostics: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|record| {
            record.level == log::Level::Warn && ids.iter().any(|id| record.message.contains(id))
        })
        .collect();
    let lifecycle: Vec<_> = trace
        .lines()
        .into_iter()
        .filter(|line| {
            line.level == tracing::Level::WARN
                && ids.iter().any(|id| {
                    line.message.contains(id) || line.fields.values().any(|value| value == id)
                })
        })
        .collect();
    assert!(
        diagnostics.len().max(lifecycle.len()) >= 8,
        "each of the eight refused operations warns: {diagnostics:?} {lifecycle:?}"
    );
}

#[gpui::test]
fn saved_user_layer_cannot_modify_the_real_panel_through_a_colliding_add(cx: &mut TestAppContext) {
    let home = TestApp::builder().boot(cx);
    let file = home.paths().layout_file();
    let legacy = include_bytes!("fixtures/workbench-colliding-layout.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, legacy).unwrap();

    capture_logs(|trace| {
        let mut restart = cx.new_app();
        start(&mut restart, &home, false);
        let window = first_window(&restart);
        let mut visual = VisualTestContext::from_window(window.into(), &restart);
        visual.update(|window, cx| {
            assert_tree_structure(cx);
            assert!(node(cx, PANEL).hidden, "the real panel stays hidden");
            assert_eq!(node(cx, PANEL).props, Value::Null);
            assert_eq!(yard_shell::window_user_layer_len(window, cx), 0);
        });
        warn_about_each_collision_operation(trace);
        assert_eq!(fs::read(&file).unwrap(), legacy);
    });
}

fn define_colliding_layout(cx: &mut gpui::App, ext: &yard_shell::Extension) {
    root(cx, ext);
    ext.named_layout(cx, "probe.collision", |layout| {
        layout.add(PANEL, "probe.card", PRIMARY, "children");
        layout.set_hidden(PANEL, true);
        layout.set_hidden(PANEL, false);
        layout.set_props(PANEL, serde_json::json!({"title":"Stale panel"}));
        layout.move_node(PANEL, "app-root", "children", 0);
        layout.remove(PANEL);
        layout.add("stale-child", "probe.card", PANEL, "children");
        layout.move_node("document", PANEL, "children", 0);
    });
}

#[gpui::test]
fn named_layout_cannot_modify_the_real_panel_through_a_colliding_add(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let app = large_app(cx, define_colliding_layout);
        let mut visual = app.visual(cx);
        let before = visual.update(|_, cx| yard_shell::inspect(cx));
        show(&mut visual, cx, app.window().into(), "probe.collision");
        visual.update(|_, cx| assert_eq!(yard_shell::inspect(cx), before));
        warn_about_each_collision_operation(trace);
    });
}

const CROSS_LAYER_LAYOUT: &str = "probe.cross-layer";
const CROSS_LAYER_CHILD: &str = "cross-layer-child";

fn define_cross_layer_collision(cx: &mut gpui::App, ext: &yard_shell::Extension) {
    root(cx, ext);
    ext.named_layout(cx, CROSS_LAYER_LAYOUT, |layout| {
        layout.add(PANEL, "probe.card", PRIMARY, "children");
    });
}

fn cross_layer_operations() -> Value {
    serde_json::json!([
        {"op":"show", "node":PANEL},
        {"op":"add", "node":CROSS_LAYER_CHILD, "component":"probe.card", "extension":"probe",
            "parent":PANEL, "slot":"children"},
        {"op":"hide", "node":"other-document"}
    ])
}

fn assert_cross_layer_restore(visual: &mut VisualTestContext, trace: &yard_test::Trace) {
    visual.update(|window, cx| {
        assert_eq!(shown_layout(cx, window), CROSS_LAYER_LAYOUT);
        assert!(
            node(cx, "other-document").hidden,
            "the unrelated operation applies"
        );
        let injected = yard_shell::inspect(cx)
            .iter()
            .any(|node| node.id == CROSS_LAYER_CHILD);
        let state = (
            node(cx, PANEL).hidden,
            injected,
            yard_shell::window_user_layer_len(window, cx),
        );
        assert_eq!(
            state,
            (true, false, 1),
            "panel hidden, child injected, user operation count"
        );
        assert_tree_structure(cx);
    });
    let warnings = trace.warnings();
    let lines = trace.lines();
    for (op, node) in [("add", PANEL), ("show", PANEL), ("add", CROSS_LAYER_CHILD)] {
        assert!(
            warnings.iter().any(|warning| {
                warning.split_whitespace().any(|word| word == op) && warning.contains(node)
            }),
            "{op} {node} must warn: {warnings:?}"
        );
        assert!(
            lines.iter().any(|line| {
                line.level == tracing::Level::INFO
                    && line.fields.get("op").is_some_and(|value| value == op)
                    && line.fields.get("node").is_some_and(|value| value == node)
                    && line
                        .fields
                        .get("reason")
                        .is_some_and(|reason| !reason.is_empty())
            }),
            "{op} {node} must trace its reason: {lines:?}"
        );
    }
}

#[gpui::test]
fn switching_a_named_layout_refuses_saved_operations_on_a_colliding_definition(
    cx: &mut TestAppContext,
) {
    let app = large_app(cx, define_cross_layer_collision);
    let file = app.paths().named_layout_file(CROSS_LAYER_LAYOUT);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        file,
        serde_json::json!({"version":1, "operations":cross_layer_operations()}).to_string(),
    )
    .unwrap();

    capture_logs(|trace| {
        let mut visual = app.visual(cx);
        show(&mut visual, cx, app.window().into(), CROSS_LAYER_LAYOUT);
        assert_cross_layer_restore(&mut visual, trace);
    });
}

#[gpui::test]
fn restoring_a_session_refuses_saved_operations_on_a_colliding_definition(cx: &mut TestAppContext) {
    let home = TestApp::builder().boot(cx);
    let file = home.paths().session_file();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        file,
        serde_json::json!({
            "version":1,
            "windows":[{
                "bounds":{"state":"windowed", "x":0, "y":0, "width":1200, "height":900},
                "display":null,
                "layout":CROSS_LAYER_LAYOUT,
                "layers":{(CROSS_LAYER_LAYOUT):cross_layer_operations()}
            }]
        })
        .to_string(),
    )
    .unwrap();

    capture_logs(|trace| {
        let mut restart = cx.new_app();
        start_with_extension(&mut restart, &home, true, define_cross_layer_collision);
        let window = first_window(&restart);
        let mut visual = VisualTestContext::from_window(window.into(), &restart);
        assert_cross_layer_restore(&mut visual, trace);
    });
}

#[gpui::test]
fn a_collision_in_the_standalone_layer_blocks_session_references(cx: &mut TestAppContext) {
    let home = TestApp::builder().boot(cx);
    let layout_file = home.paths().named_layout_file(CROSS_LAYER_LAYOUT);
    fs::create_dir_all(layout_file.parent().unwrap()).unwrap();
    fs::write(
        &layout_file,
        serde_json::json!({"version":1, "operations":[
            {"op":"add", "node":PANEL, "component":"probe.card", "extension":"probe",
                "parent":PRIMARY, "slot":"children"},
            {"op":"hide", "node":"document"}
        ]})
        .to_string(),
    )
    .unwrap();
    fs::write(
        home.paths().session_file(),
        serde_json::json!({
            "version":1,
            "windows":[{
                "bounds":{"state":"windowed", "x":0, "y":0, "width":1200, "height":900},
                "display":null,
                "layout":CROSS_LAYER_LAYOUT,
                "layers":{(CROSS_LAYER_LAYOUT):cross_layer_operations()}
            }]
        })
        .to_string(),
    )
    .unwrap();

    capture_logs(|trace| {
        let mut restart = cx.new_app();
        start_with_extension(&mut restart, &home, true, |cx, extension| {
            root(cx, extension);
            extension.named_layout(cx, CROSS_LAYER_LAYOUT, |_| {});
        });
        let window = first_window(&restart);
        let mut visual = VisualTestContext::from_window(window.into(), &restart);
        assert_cross_layer_restore(&mut visual, trace);
        visual.update(|_, cx| {
            assert!(!node(cx, "document").hidden, "the session owns the layer");
        });
    });
}

#[gpui::test]
fn session_restore_refuses_zoom_of_an_empty_side_bar_or_activity_bar(cx: &mut TestAppContext) {
    let mut zooms = Vec::new();
    for part in [PRIMARY, ACTIVITY] {
        let mut owner = cx.new_app();
        let home = TestApp::builder().boot(&mut owner);
        let session = home.paths().session_file();
        fs::create_dir_all(session.parent().unwrap()).unwrap();
        fs::write(
            session,
            serde_json::json!({
                "version":1, "windows":[{
                    "bounds":{"state":"windowed", "x":0, "y":0, "width":1200, "height":900},
                    "display":null, "layout":"yard.default", "layers":{}
                }]
            })
            .to_string(),
        )
        .unwrap();
        fs::write(home.paths().state_file(), serde_json::json!({
            "version":1, "windows":[{"window":{"component":"yard.window","state":{"zoomed":part}}}]
        }).to_string()).unwrap();

        yard_test::capture_trace(|trace| {
            let mut restart = cx.new_app();
            start(&mut restart, &home, true);
            let window = first_window(&restart);
            let mut visual = VisualTestContext::from_window(window.into(), &restart);
            assert!(
                trace.lines().iter().any(|line| {
                    line.fields.get("node").is_some_and(|node| node == part)
                        && (line.message == "saved zoom not given" || line.message == "zoom given")
                }),
                "the session reads the saved zoom target {part}"
            );
            zooms.push((part, visual.update(|_, cx| yard_shell::zoomed(cx))));
        });
    }
    assert_eq!(zooms, [(PRIMARY, None), (ACTIVITY, None)]);
}
