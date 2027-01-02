mod window_bars_support;

use gpui::{AnyWindowHandle, TestAppContext, VisualTestContext, point, px};
use serde_json::{Value, json};
use std::{cell::RefCell, fs, path::Path, time::Duration};
use window_bars_support::*;
use yard_app::{Bars, Init, SideBar};
use yard_shell::{AutostartBackend, SecretStore, TrayBackend, inspect, user_layer_len};
use yard_test::{TestApp, capture_trace};

yard_test::install_before_main!();

fn restart(cx: &mut TestAppContext, home: &TestApp, bars: Bars, init: Init) {
    restart_with_extensions(cx, home, bars, &[("probe", init)]);
}

fn restart_with_extensions(
    cx: &mut TestAppContext,
    home: &TestApp,
    bars: Bars,
    extensions: &[(&'static str, Init)],
) {
    cx.update(|cx| {
        let app = yard::startup::application().bars(bars);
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
    cx.run_until_parked();
}

fn write(file: &Path, bytes: &[u8]) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, bytes).unwrap();
}

fn saved(file: &Path) -> Value {
    serde_json::from_slice(&fs::read(file).unwrap_or_else(|e| panic!("{}: {e}", file.display())))
        .unwrap()
}

fn settle(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
}

#[gpui::test]
fn layout_replay_skips_each_removed_anchor_and_the_next_save_drops_it(cx: &mut TestAppContext) {
    let home = builder(Bars::default(), root).boot(cx);
    let file = home.paths().layout_file();
    let old = include_bytes!("fixtures/window-bars-legacy-layout.json");
    write(&file, old);

    capture_trace(|trace| {
        let mut cx = cx.new_app();
        restart(&mut cx, &home, Bars::default(), populated);
        let window = cx.windows()[0];
        resize(window, &mut cx, 1200., 900.);
        let mut visual = VisualTestContext::from_window(window, &cx);
        visual.update(|window, cx| {
            assert_eq!(user_layer_len(window, cx), 1);
            let document = inspect(window, cx)
                .into_iter()
                .find(|node| node.id == "document")
                .unwrap();
            assert_eq!(document.props["probe"], true);
        });
        assert_legacy_descendants_skipped(trace);
        let lines = trace.lines();
        for id in REMOVED {
            let skipped: Vec<_> = lines
                .iter()
                .filter(|line| {
                    line.fields.get("node").is_some_and(|node| node == id)
                        && line.message.contains("skipped")
                })
                .collect();
            assert_eq!(skipped.len(), 1, "{id}: {skipped:?}");
            assert_eq!(skipped[0].level, tracing::Level::INFO, "{id}");
        }
        settle(&mut cx);
        assert_eq!(
            fs::read(&file).unwrap(),
            old,
            "replay leaves the file alone"
        );

        visual.update(|window, cx| {
            let ext = cx.global::<Probe>().0.clone();
            ext.set_props(window, cx, "document", json!({"next-save": true}));
        });
        settle(&mut cx);
        let updated = saved(&file);
        assert_eq!(updated["version"], 1);
        let operations = updated["operations"].as_array().unwrap();
        assert_eq!(operations.len(), 2, "{updated}");
        for op in operations {
            assert_eq!(op["node"], "document");
        }
        assert!(operations.iter().any(|op| op["props"]["probe"] == true));
        assert!(operations.iter().any(|op| op["props"]["next-save"] == true));
    });
}

fn open_visual(window: AnyWindowHandle, cx: &mut TestAppContext) -> VisualTestContext {
    resize(window, cx, 1200., 900.);
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.update(|window, _| window.activate_window());
    cx.run_until_parked();
    visual
}

fn resize_side(
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    sash: &'static str,
    delta_rems: f32,
) {
    let rem = cx.read(yard_ui::ui_font_size);
    let from = bounds(visual, sash).center();
    drag(visual, from, point(from.x + rem * delta_rems, from.y));
    draw(window, cx);
}

fn snapshot(visual: &mut VisualTestContext) -> [(bool, String, f32); 2] {
    [SideBar::Left, SideBar::Right].map(|side| {
        let side = state(visual, side);
        (side.open, side.view.unwrap(), side.width_rems)
    })
}

#[gpui::test]
fn per_window_sessions_round_trip_both_widths_selections_and_open_flags(cx: &mut TestAppContext) {
    let home = builder(Bars::default(), root).boot(cx);
    let mut running = cx.new_app();
    restart(&mut running, &home, both_open(), populated);
    let first = running.windows()[0];
    let mut first_visual = open_visual(first, &mut running);
    click(&mut first_visual, "yard-view-icon-search");
    click(&mut first_visual, "yard-view-icon-history");
    draw(first, &mut running);
    resize_side(&mut first_visual, &mut running, first, SASH_LEFT, 3.);
    resize_side(&mut first_visual, &mut running, first, SASH_RIGHT, -4.);
    click(&mut first_visual, TOGGLE_RIGHT);
    draw(first, &mut running);
    assert_state(&mut first_visual, SideBar::Left, true, "search");
    assert_state(&mut first_visual, SideBar::Right, false, "history");
    let first_saved = snapshot(&mut first_visual);
    assert!(first_saved[0].2 > 16. && first_saved[1].2 > 16.);

    dispatch(&mut first_visual, "yard::NewWindow");
    running.run_until_parked();
    let second = running
        .windows()
        .into_iter()
        .find(|window| *window != first)
        .unwrap();
    let mut second_visual = open_visual(second, &mut running);
    assert_state(&mut second_visual, SideBar::Left, true, "explorer");
    assert_state(&mut second_visual, SideBar::Right, true, "outline");
    resize_side(&mut second_visual, &mut running, second, SASH_RIGHT, -6.);
    click(&mut second_visual, TOGGLE_LEFT);
    draw(second, &mut running);
    let second_saved = snapshot(&mut second_visual);
    assert_ne!(second_saved, first_saved);
    assert!(!second_saved[0].0 && second_saved[1].0 && second_saved[1].2 > first_saved[1].2);
    first_visual.update(|window, _| window.activate_window());
    running.run_until_parked();
    assert_eq!(
        snapshot(&mut first_visual),
        first_saved,
        "an active window scopes the query"
    );

    settle(&mut running);
    assert_eq!(
        saved(&home.paths().session_file())["windows"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    drop(first_visual);
    drop(second_visual);
    drop(running);

    let mut restored = cx.new_app();
    restart(&mut restored, &home, Bars::default(), populated);
    let windows = restored.windows();
    assert_eq!(windows.len(), 2);
    let mut before = vec![first_saved, second_saved];
    let mut after = Vec::new();
    for window in windows {
        let mut visual = open_visual(window, &mut restored);
        let record: [(bool, String, f32); 2] = snapshot(&mut visual);
        for (index, side, region) in [(0, SideBar::Left, LEFT), (1, SideBar::Right, RIGHT)] {
            let (open, view, width) = &record[index];
            assert_state(&mut visual, side, *open, view.as_str());
            if *open {
                let rem = restored.read(yard_ui::ui_font_size);
                assert!((bounds(&mut visual, region).size.width - rem * *width).abs() <= px(2.));
            }
        }
        after.push(record);
    }
    before.sort_by_key(|window| window[0].1.clone());
    after.sort_by_key(|window| window[0].1.clone());
    assert_eq!(after, before);
}

#[gpui::test]
fn a_session_without_side_bar_entries_uses_the_application_defaults(cx: &mut TestAppContext) {
    let home = builder(Bars::default(), root).boot(cx);
    write(
        &home.paths().session_file(),
        json!({
            "version":1, "windows":[{
                "bounds":{"state":"windowed", "x":0, "y":0, "width":1200, "height":900},
                "display":null, "layout":"yard.default", "layers":{}
            }]
        })
        .to_string()
        .as_bytes(),
    );

    let mut restored = cx.new_app();
    restart(
        &mut restored,
        &home,
        Bars::default().open_at_first(SideBar::Right),
        populated,
    );
    let mut visual = open_visual(restored.windows()[0], &mut restored);
    assert_state(&mut visual, SideBar::Left, false, "explorer");
    assert_state(&mut visual, SideBar::Right, true, "outline");
    assert_eq!(snapshot(&mut visual).map(|side| side.2), [16., 16.]);
}

#[gpui::test]
fn a_missing_saved_view_falls_back_to_the_first_remaining_view(cx: &mut TestAppContext) {
    fn fewer_views(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        root(cx, ext);
        register(cx, ext, "favorites", SideBar::Left, "Favorites", 10);
        register(cx, ext, "explorer", SideBar::Left, "Explorer", 10);
    }

    let home = builder(Bars::default(), root).boot(cx);
    let mut running = cx.new_app();
    restart(&mut running, &home, Bars::default(), populated);
    let window = running.windows()[0];
    let mut visual = open_visual(window, &mut running);
    click(&mut visual, "yard-view-icon-search");
    draw(window, &mut running);
    resize_side(&mut visual, &mut running, window, SASH_LEFT, 3.);
    assert_state(&mut visual, SideBar::Left, true, "search");
    let width = state(&mut visual, SideBar::Left).width_rems;
    settle(&mut running);
    assert!(home.paths().session_file().exists());
    drop(visual);
    drop(running);

    let mut restored = cx.new_app();
    restart(&mut restored, &home, Bars::default(), fewer_views);
    let mut visual = open_visual(restored.windows()[0], &mut restored);
    assert_state(&mut visual, SideBar::Left, true, "explorer");
    assert_eq!(state(&mut visual, SideBar::Left).width_rems, width);
    bounds(&mut visual, "probe-view-explorer");
    absent(&mut visual, &["yard-view-icon-search", "probe-view-search"]);
}

fn assert_legacy_descendants_skipped(trace: &yard_test::Trace) {
    let lines = trace.lines();
    for (op, id) in [
        ("add", "dock"),
        ("add", "child"),
        ("props", "child"),
        ("hide", "child"),
        ("move", "child"),
    ] {
        let matching: Vec<_> = lines
            .iter()
            .filter(|line| {
                line.fields.get("op").is_some_and(|value| value == op)
                    && line.fields.get("node").is_some_and(|value| value == id)
                    && line.message.contains("skipped")
            })
            .collect();
        assert_eq!(matching.len(), 1, "{op} {id}: {matching:?}");
        assert_eq!(matching[0].level, tracing::Level::INFO);
    }
    trace.assert_no_errors();
}

fn extension_off(_: &mut gpui::App, _: &yard_shell::Extension) {
    panic!("this extension must be disabled");
}

#[gpui::test]
fn retired_descendants_are_not_kept_when_an_extension_is_disabled(cx: &mut TestAppContext) {
    let home = builder(Bars::default(), root).boot(cx);
    home.write_settings(cx, json!({"extensions":{"off":false}}));
    let file = home.paths().layout_file();
    write(
        &file,
        include_bytes!("fixtures/window-bars-legacy-layout.json"),
    );

    capture_trace(|trace| {
        let mut cx = cx.new_app();
        restart_with_extensions(
            &mut cx,
            &home,
            Bars::default(),
            &[("probe", root), ("off", extension_off)],
        );
        let mut visual = open_visual(cx.windows()[0], &mut cx);
        visual.update(|window, cx| {
            cx.global::<Probe>()
                .0
                .clone()
                .set_props(window, cx, "document", json!({"save":true}))
        });
        settle(&mut cx);
        let layout = saved(&file);
        let operations = layout["operations"].as_array().unwrap();
        assert_eq!(operations.len(), 2, "{layout}");
        assert!(
            operations
                .iter()
                .all(|operation| operation["node"] == "document")
        );
        assert_legacy_descendants_skipped(trace);
    });
}

fn session_window() -> Value {
    json!({
        "bounds":{"state":"windowed","x":0,"y":0,"width":1200,"height":900},
        "display":null,"layout":"yard.default","layers":{}
    })
}

#[gpui::test]
fn unshown_session_layers_drop_legacy_descendants_without_being_opened(cx: &mut TestAppContext) {
    fn with_other_layout(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        root(cx, ext);
        ext.named_layout(cx, "probe.unshown", |_| {});
    }

    let home = builder(Bars::default(), root).boot(cx);
    let file = home.paths().session_file();
    let mut window = session_window();
    let legacy: Value =
        serde_json::from_slice(include_bytes!("fixtures/window-bars-legacy-layout.json")).unwrap();
    window["layers"]["probe.unshown"] = legacy["operations"].clone();
    write(
        &file,
        json!({"version":1, "windows":[window]})
            .to_string()
            .as_bytes(),
    );
    capture_trace(|trace| {
        let mut cx = cx.new_app();
        restart(&mut cx, &home, Bars::default(), with_other_layout);
        let mut visual = open_visual(cx.windows()[0], &mut cx);
        visual.update(|window, cx| {
            assert_eq!(yard_shell::shown_layout(cx, window), "yard.default");
            cx.global::<Probe>()
                .0
                .clone()
                .set_props(window, cx, "document", json!({"save":true}));
        });
        settle(&mut cx);
        let updated = saved(&file);
        let unshown = &updated["windows"][0]["layers"]["probe.unshown"];
        assert_eq!(
            *unshown,
            json!([
                {"op":"props", "node":"document", "props":{"probe":true}}
            ]),
            "{updated}"
        );
        assert_legacy_descendants_skipped(trace);
    });
}

#[gpui::test]
fn a_disabled_views_saved_selection_survives_the_fallback_run(cx: &mut TestAppContext) {
    fn core_views(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        root(cx, ext);
        register(cx, ext, "explorer", SideBar::Left, "Explorer", 0);
    }
    fn optional_view(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        register(cx, ext, "search", SideBar::Left, "Search", 1);
    }

    let home = builder(Bars::default(), root).boot(cx);
    let extensions: &[(&str, Init)] = &[("probe", core_views), ("optional", optional_view)];
    let file = home.paths().session_file();

    let mut first = cx.new_app();
    restart_with_extensions(&mut first, &home, Bars::default(), extensions);
    let window = first.windows()[0];
    let mut visual = open_visual(window, &mut first);
    click(&mut visual, "yard-view-icon-search");
    draw(window, &mut first);
    assert_state(&mut visual, SideBar::Left, true, "search");
    settle(&mut first);
    assert_eq!(saved(&file)["windows"][0]["side_bars"][0]["view"], "search");
    drop(visual);
    drop(first);

    home.write_settings(cx, json!({"extensions":{"optional":false}}));
    let mut fallback = cx.new_app();
    restart_with_extensions(&mut fallback, &home, Bars::default(), extensions);
    let window = fallback.windows()[0];
    let mut visual = open_visual(window, &mut fallback);
    assert_state(&mut visual, SideBar::Left, true, "explorer");
    absent(&mut visual, &["yard-view-icon-search", "probe-view-search"]);
    // Write an unrelated session edit so the on-disk assertion cannot pass
    // just because the old file was left alone.
    visual.update(|window, cx| {
        cx.global::<Probe>().0.clone().set_props(
            window,
            cx,
            "document",
            json!({"fallback-run":true}),
        )
    });
    settle(&mut fallback);
    let frozen = saved(&file);
    assert!(
        frozen["windows"][0]["layers"]["yard.default"]
            .as_array()
            .unwrap()
            .iter()
            .any(|op| op["props"]["fallback-run"] == true)
    );
    let remembered = &frozen["windows"][0]["side_bars"][0]["view"];
    drop(visual);
    drop(fallback);

    home.write_settings(cx, json!({"extensions":{"optional":true}}));
    let mut reenabled = cx.new_app();
    restart_with_extensions(&mut reenabled, &home, Bars::default(), extensions);
    let mut visual = open_visual(reenabled.windows()[0], &mut reenabled);
    let restored = state(&mut visual, SideBar::Left);
    assert_eq!(
        (remembered.as_str(), restored.open, restored.view.as_deref()),
        (Some("search"), true, Some("search")),
        "the fallback run preserves the selection for the next launch"
    );
    bounds(&mut visual, "probe-view-search");
}

#[gpui::test]
fn invalid_session_widths_give_finite_default_or_minimum_geometry(cx: &mut TestAppContext) {
    let mut results = Vec::new();
    // 1e400 fails JSON decoding. 1e39 is valid JSON but overflows the stored f32.
    for saved_width in ["1e400", "1e39", "4"] {
        let mut home_context = cx.new_app();
        let home = builder(Bars::default(), root).boot(&mut home_context);
        let mut window = session_window();
        window["side_bars"] = json!([{
            "open":true, "view":"explorer", "width_rems":"WIDTH_TO_REPLACE"
        },null]);
        let raw = json!({"version":1,"windows":[window]})
            .to_string()
            .replace("\"WIDTH_TO_REPLACE\"", saved_width);
        write(&home.paths().session_file(), raw.as_bytes());

        let mut restored = cx.new_app();
        restart(
            &mut restored,
            &home,
            Bars::default().open_at_first(SideBar::Left),
            populated,
        );
        let rem = restored.read(yard_ui::ui_font_size);
        let mut visual = open_visual(restored.windows()[0], &mut restored);
        assert_state(&mut visual, SideBar::Left, true, "explorer");
        let remembered = state(&mut visual, SideBar::Left).width_rems;
        let drawn_rems = bounds(&mut visual, LEFT).size.width / rem;
        results.push((saved_width, remembered, drawn_rems));
    }
    assert_eq!(
        results,
        [("1e400", 16., 16.), ("1e39", 16., 16.), ("4", 10., 10.)]
    );
}

const LEGACY_NAMED_LAYOUT: &str = "probe.legacy";

fn legacy_named_layout(cx: &mut gpui::App, ext: &yard_shell::Extension) {
    root(cx, ext);
    ext.named_layout(cx, LEGACY_NAMED_LAYOUT, |layout| {
        layout.add("dock", "yard.column", "yard-primary-side-bar", "children");
    });
}

fn legacy_named_operations() -> Value {
    json!([
        {"op":"props", "node":"dock", "props":{"retired":true}},
        {"op":"add", "node":"child", "component":"probe.surface", "extension":"probe",
         "parent":"dock", "slot":"children"},
        {"op":"props", "node":"document", "props":{"kept":true}}
    ])
}

fn named_user_skips(trace: &yard_test::Trace) -> [usize; 2] {
    trace.assert_no_errors();
    let lines = trace.lines();
    [("props", "dock"), ("add", "child")].map(|(op, node)| {
        lines
            .iter()
            .filter(|line| {
                line.level == tracing::Level::INFO
                    && line.message.contains("skipped")
                    && line.fields.get("op").is_some_and(|value| value == op)
                    && line.fields.get("node").is_some_and(|value| value == node)
                    && line
                        .fields
                        .get("reason")
                        .is_some_and(|reason| reason.contains("anchor removed"))
            })
            .count()
    })
}

#[gpui::test]
fn retired_nodes_in_a_named_definition_are_skipped_in_its_separate_user_file(
    cx: &mut TestAppContext,
) {
    let mut observed = Vec::new();
    for disabled in [false, true] {
        let mut home_context = cx.new_app();
        let home = builder(Bars::default(), root).boot(&mut home_context);
        if disabled {
            home.write_settings(&mut home_context, json!({"extensions":{"off":false}}));
        }
        let file = home.paths().named_layout_file(LEGACY_NAMED_LAYOUT);
        write(
            &file,
            json!({"version":1, "operations":legacy_named_operations()})
                .to_string()
                .as_bytes(),
        );

        capture_trace(|trace| {
            let mut running = cx.new_app();
            let mut extensions: Vec<(&str, Init)> = vec![("probe", legacy_named_layout)];
            if disabled {
                extensions.push(("off", extension_off));
            }
            restart_with_extensions(&mut running, &home, Bars::default(), &extensions);
            let mut visual = open_visual(running.windows()[0], &mut running);
            visual.update(|window, cx| {
                let ext = cx.global::<Probe>().0.clone();
                ext.show_layout(window, cx, LEGACY_NAMED_LAYOUT);
                assert_eq!(yard_shell::shown_layout(cx, window), LEGACY_NAMED_LAYOUT);
                ext.set_props(window, cx, "document", json!({"save":true}));
            });
            settle(&mut running);
            let saved = saved(&file);
            observed.push((
                disabled,
                saved["operations"].clone(),
                named_user_skips(trace),
            ));
        });
    }
    let expected = json!([
        {"op":"props", "node":"document", "props":{"kept":true}},
        {"op":"props", "node":"document", "props":{"save":true}}
    ]);
    assert_eq!(
        observed,
        [(false, expected.clone(), [1, 1]), (true, expected, [1, 1])]
    );
}

#[gpui::test]
fn an_unshown_named_session_layer_tracks_retired_nodes_from_its_definition(
    cx: &mut TestAppContext,
) {
    let home = builder(Bars::default(), root).boot(cx);
    home.write_settings(cx, json!({"extensions":{"off":false}}));
    let file = home.paths().session_file();
    let mut window = session_window();
    window["layers"][LEGACY_NAMED_LAYOUT] = legacy_named_operations();
    write(
        &file,
        json!({"version":1,"windows":[window]})
            .to_string()
            .as_bytes(),
    );

    capture_trace(|trace| {
        let mut running = cx.new_app();
        restart_with_extensions(
            &mut running,
            &home,
            Bars::default(),
            &[("probe", legacy_named_layout), ("off", extension_off)],
        );
        let mut visual = open_visual(running.windows()[0], &mut running);
        visual.update(|window, cx| {
            assert_eq!(yard_shell::shown_layout(cx, window), "yard.default");
            cx.global::<Probe>()
                .0
                .clone()
                .set_props(window, cx, "document", json!({"save":true}));
        });
        settle(&mut running);
        let updated = saved(&file);
        assert_eq!(
            updated["windows"][0]["layers"][LEGACY_NAMED_LAYOUT],
            json!([{"op":"props", "node":"document", "props":{"kept":true}}]),
            "{updated}"
        );
        assert_eq!(named_user_skips(trace), [1, 1]);
    });
}

#[gpui::test]
fn a_remove_ends_retirement_of_an_id_for_the_next_add(cx: &mut TestAppContext) {
    fn root_with_children(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        cx.set_global(Probe(ext.clone()));
        ext.place_root(cx, "document", "yard.row");
    }
    let home = builder(Bars::default(), root_with_children).boot(cx);
    let file = home.paths().layout_file();
    let new_dock = json!({"op":"add","node":"dock","component":"yard.column","extension":"probe",
        "parent":"document","slot":"children"});
    let new_props = json!({"op":"props","node":"dock","props":{"reused":true}});
    write(&file, json!({"version":1,"operations":[
        {"op":"add","node":"dock","component":"yard.column","extension":"probe","parent":"yard-primary-side-bar","slot":"children"},
        {"op":"remove","node":"dock"},
        new_dock, new_props
    ]}).to_string().as_bytes());
    capture_trace(|trace| {
        let mut running = cx.new_app();
        restart(&mut running, &home, Bars::default(), root_with_children);
        let mut visual = open_visual(running.windows()[0], &mut running);
        let skips: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.level == tracing::Level::INFO
                    && line.message.contains("skipped")
                    && line.fields.get("node").is_some_and(|node| node == "dock")
            })
            .map(|line| line.fields["op"].clone())
            .collect();
        let reuse = visual.update(|window, cx| {
            inspect(window, cx)
                .into_iter()
                .find(|node| node.id == "dock")
        });
        let drawn =
            visual.update(|window, cx| yard_shell::node_bounds(window, cx, "dock").is_some());
        let save = json!({"op":"props","node":"document","props":{"save":true}});
        visual.update(|window, cx| {
            cx.global::<Probe>()
                .0
                .clone()
                .set_props(window, cx, "document", json!({"save":true}))
        });
        settle(&mut running);
        let updated = saved(&file);
        assert_eq!(skips, ["add", "remove"]);
        assert!(drawn, "the new dock is visible");
        assert_eq!(
            reuse.expect("the new dock was replayed").props["reused"],
            true
        );
        assert_eq!(updated["operations"], json!([new_dock, new_props, save]));
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn huge_finite_session_widths_are_clamped_before_laying_out_both_bars(cx: &mut TestAppContext) {
    let home = builder(Bars::default(), root).boot(cx);
    let mut window = session_window();
    window["side_bars"] = json!([
        {"open":true, "view":"explorer", "width_rems":3e38},
        {"open":true, "view":"outline", "width_rems":3e38}
    ]);
    write(
        &home.paths().session_file(),
        json!({"version":1,"windows":[window]})
            .to_string()
            .as_bytes(),
    );
    let mut restored = cx.new_app();
    restart(&mut restored, &home, Bars::default(), populated);
    let window = restored.windows()[0];
    let mut visual = open_visual(window, &mut restored);
    let rem = restored.read(yard_ui::ui_font_size);
    let wide = [LEFT, RIGHT].map(|selector| bounds(&mut visual, selector).size.width / rem);
    assert_state(&mut visual, SideBar::Left, true, "explorer");
    assert_state(&mut visual, SideBar::Right, true, "outline");
    let remembered =
        [SideBar::Left, SideBar::Right].map(|side| state(&mut visual, side).width_rems);
    resize(window, &mut restored, 480., 700.);
    let narrow = [LEFT, RIGHT].map(|selector| bounds(&mut visual, selector).size.width / rem);
    assert!(
        wide.into_iter()
            .zip(narrow)
            .all(|(wide, narrow)| narrow >= 10. && wide > narrow),
        "both bars shrink from sane widths: wide {wide:?}, narrow {narrow:?}"
    );
    assert_eq!(remembered, [100., 100.]);
    assert_eq!(
        [SideBar::Left, SideBar::Right].map(|side| state(&mut visual, side).width_rems),
        remembered
    );
}

fn dock_root(cx: &mut gpui::App, ext: &yard_shell::Extension) {
    cx.set_global(Probe(ext.clone()));
    ext.place_root(cx, "document", "yard.row");
}

#[gpui::test]
fn a_retired_named_add_does_not_shadow_the_live_dock_when_its_edit_is_replayed(
    cx: &mut TestAppContext,
) {
    fn layout_with_live_dock(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        dock_root(cx, ext);
        ext.place(cx, "dock", "yard.column", "document", "children");
        ext.named_layout(cx, LEGACY_NAMED_LAYOUT, |layout| {
            layout.add("dock", "yard.column", "yard-primary-side-bar", "children");
        });
    }

    let home = builder(Bars::default(), dock_root).boot(cx);
    let mut running = cx.new_app();
    restart(&mut running, &home, Bars::default(), layout_with_live_dock);
    let window = running.windows()[0];
    let mut visual = open_visual(window, &mut running);
    let edit = json!({"dock-note":"set after showing the named layout"});
    visual.update(|window, cx| {
        let ext = cx.global::<Probe>().0.clone();
        ext.show_layout(window, cx, LEGACY_NAMED_LAYOUT);
        assert_eq!(yard_shell::shown_layout(cx, window), LEGACY_NAMED_LAYOUT);
        ext.set_props(window, cx, "dock", edit.clone());
        let dock = inspect(window, cx)
            .into_iter()
            .find(|node| node.id == "dock")
            .unwrap();
        assert_eq!(dock.props, edit);
    });
    settle(&mut running);
    let operation = json!({"op":"props","node":"dock","props":edit});
    assert_eq!(
        saved(&home.paths().named_layout_file(LEGACY_NAMED_LAYOUT))["operations"],
        json!([operation])
    );
    let session = saved(&home.paths().session_file());
    assert_eq!(session["windows"][0]["layout"], LEGACY_NAMED_LAYOUT);
    assert_eq!(
        session["windows"][0]["layers"][LEGACY_NAMED_LAYOUT],
        json!([operation])
    );
    drop(visual);
    drop(running);

    let mut restored = cx.new_app();
    restart(&mut restored, &home, Bars::default(), layout_with_live_dock);
    let mut visual = open_visual(restored.windows()[0], &mut restored);
    visual.update(|window, cx| {
        assert_eq!(yard_shell::shown_layout(cx, window), LEGACY_NAMED_LAYOUT);
        assert!(
            yard_shell::node_bounds(window, cx, "dock").is_some(),
            "the live dock still draws"
        );
        let dock = inspect(window, cx)
            .into_iter()
            .find(|node| node.id == "dock")
            .unwrap();
        assert_eq!(
            dock.props, edit,
            "replaying the rejected Add must leave the live dock addressable"
        );
    });
}

fn dock_replacement_operations(parent: &str) -> [Value; 3] {
    [
        json!({"op":"add","node":"dock","component":"yard.column","extension":"probe",
            "parent":"yard-primary-side-bar","slot":"children"}),
        json!({"op":"add","node":"dock","component":"yard.column","extension":"probe",
            "parent":parent,"slot":"children"}),
        json!({"op":"props","node":"dock","props":{"reused":true}}),
    ]
}

#[gpui::test]
fn an_invalid_replacement_leaves_the_id_retired_and_drops_its_props_on_save(
    cx: &mut TestAppContext,
) {
    let home = builder(Bars::default(), dock_root).boot(cx);
    let file = home.paths().layout_file();
    let mut operations = dock_replacement_operations("document");
    operations[1]["slot"] = json!("nonexistent-slot");
    write(
        &file,
        json!({"version":1,"operations":operations})
            .to_string()
            .as_bytes(),
    );

    capture_trace(|trace| {
        let mut running = cx.new_app();
        restart(&mut running, &home, Bars::default(), dock_root);
        let mut visual = open_visual(running.windows()[0], &mut running);
        visual.update(|window, cx| {
            assert!(inspect(window, cx).iter().all(|node| node.id != "dock"));
            assert_eq!(user_layer_len(window, cx), 0);
            cx.global::<Probe>()
                .0
                .clone()
                .set_props(window, cx, "document", json!({"save":true}));
        });
        settle(&mut running);
        let updated = saved(&file);
        assert_eq!(
            updated["operations"],
            json!([
                {"op":"props","node":"document","props":{"save":true}}
            ]),
            "with all extensions on, the invalid replacement and its props are dropped"
        );
        let skipped = dock_replay_skips(trace);
        assert_eq!(
            skipped,
            [
                ("add".into(), "window layout anchor removed".into()),
                (
                    "add".into(),
                    "parent component does not declare slot".into()
                ),
                ("props".into(), "window layout anchor removed".into()),
            ],
            "{updated}"
        );
        trace.assert_no_errors();
    });
}

fn dock_replay_skips(trace: &yard_test::Trace) -> Vec<(String, String)> {
    trace
        .lines()
        .into_iter()
        .filter(|line| {
            line.message == "skipped" && line.fields.get("node").is_some_and(|node| node == "dock")
        })
        .map(|line| {
            assert_eq!(line.level, tracing::Level::INFO, "{line:?}");
            (line.fields["op"].clone(), line.fields["reason"].clone())
        })
        .collect()
}

#[gpui::test]
fn a_duplicate_replacement_does_not_shadow_the_live_docks_props(cx: &mut TestAppContext) {
    fn with_dock(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        dock_root(cx, ext);
        ext.place(cx, "dock", "yard.column", "document", "children");
    }

    let home = builder(Bars::default(), dock_root).boot(cx);
    let file = home.paths().layout_file();
    let mut operations = dock_replacement_operations("document");
    // Give the duplicate different props so accepting it cannot look like success.
    operations[1]["props"] = json!({"from-duplicate":true});
    write(
        &file,
        json!({"version":1,"operations":operations})
            .to_string()
            .as_bytes(),
    );

    capture_trace(|trace| {
        let mut running = cx.new_app();
        restart(&mut running, &home, Bars::default(), with_dock);
        let mut visual = open_visual(running.windows()[0], &mut running);
        visual.update(|window, cx| {
            let dock = inspect(window, cx)
                .into_iter()
                .find(|node| node.id == "dock")
                .unwrap();
            assert_eq!(dock.props, json!({"reused":true}));
            assert!(yard_shell::node_bounds(window, cx, "dock").is_some());
            assert_eq!(user_layer_len(window, cx), 1);
            cx.global::<Probe>()
                .0
                .clone()
                .set_props(window, cx, "document", json!({"save":true}));
        });
        settle(&mut running);
        assert_eq!(
            dock_replay_skips(trace),
            [
                ("add".into(), "window layout anchor removed".into()),
                ("add".into(), "the node ID is already in the tree".into()),
            ]
        );
        assert_eq!(
            saved(&file)["operations"],
            json!([
                operations[2], {"op":"props","node":"document","props":{"save":true}}
            ])
        );
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn a_successful_replacement_add_ends_retirement_without_needing_a_remove(cx: &mut TestAppContext) {
    let home = builder(Bars::default(), dock_root).boot(cx);
    let file = home.paths().layout_file();
    let operations = dock_replacement_operations("document");
    write(
        &file,
        json!({"version":1, "operations":operations})
            .to_string()
            .as_bytes(),
    );

    capture_trace(|trace| {
        let mut running = cx.new_app();
        restart(&mut running, &home, Bars::default(), dock_root);
        let mut visual = open_visual(running.windows()[0], &mut running);
        visual.update(|window, cx| {
            assert!(yard_shell::node_bounds(window, cx, "dock").is_some());
            let dock = inspect(window, cx)
                .into_iter()
                .find(|node| node.id == "dock")
                .unwrap();
            assert_eq!(dock.props["reused"], true);
            assert_eq!(user_layer_len(window, cx), 2);
            cx.global::<Probe>()
                .0
                .clone()
                .set_props(window, cx, "document", json!({"save":true}));
        });
        settle(&mut running);
        let skips: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.message.contains("skipped")
                    && line.fields.get("node").is_some_and(|node| node == "dock")
            })
            .collect();
        assert_eq!(skips.len(), 1, "{skips:?}");
        assert_eq!(skips[0].level, tracing::Level::INFO);
        assert_eq!(skips[0].fields["op"], "add");
        let updated = saved(&file);
        assert_eq!(
            updated["operations"],
            json!([
                operations[1], operations[2], {"op":"props","node":"document","props":{"save":true}}
            ])
        );
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn a_wide_window_caps_the_live_drag_and_persists_the_capped_width(cx: &mut TestAppContext) {
    const WINDOW_WIDTH: f32 = 2400.;
    const EXPECTED: (f32, f32) = (100., 1600.);

    let home = builder(Bars::default(), root)
        .settings(json!({"theme":{"ui_font_size":16}}))
        .boot(cx);
    let mut running = cx.new_app();
    let bars = Bars::default().open_at_first(SideBar::Left);
    restart(&mut running, &home, bars, populated);
    let window = running.windows()[0];
    let mut visual = open_visual(window, &mut running);
    resize(window, &mut running, WINDOW_WIDTH, 900.);
    assert_eq!(running.read(yard_ui::ui_font_size), px(16.));
    assert_state(&mut visual, SideBar::Left, true, "explorer");
    assert_eq!(state(&mut visual, SideBar::Left).width_rems, 16.);
    let width = |visual: &mut VisualTestContext| {
        (
            state(visual, SideBar::Left).width_rems,
            f32::from(bounds(visual, LEFT).size.width),
        )
    };

    let from = bounds(&mut visual, SASH_LEFT).center();
    let to = point(from.x + px((120. - 16.) * 16.), from.y);
    use gpui::MouseButton;
    visual.simulate_mouse_move(from, None, Default::default());
    visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
    draw(window, &mut running);
    let held_width = width(&mut visual);
    visual.simulate_mouse_up(to, MouseButton::Left, Default::default());
    draw(window, &mut running);
    let released_width = width(&mut visual);
    settle(&mut running);
    let on_disk = saved(&home.paths().session_file());
    let saved_width = on_disk["windows"][0]["side_bars"][0]["width_rems"].as_f64();
    drop(visual);
    drop(running);

    let mut restored = cx.new_app();
    restart(&mut restored, &home, Bars::default(), populated);
    let window = restored.windows()[0];
    let mut visual = open_visual(window, &mut restored);
    resize(window, &mut restored, WINDOW_WIDTH, 900.);
    assert_state(&mut visual, SideBar::Left, true, "explorer");
    assert_eq!(
        (held_width, released_width, saved_width, width(&mut visual)),
        (EXPECTED, EXPECTED, Some(100.), EXPECTED),
        "width while held, after release, saved on disk, and after reopening"
    );
}

fn named_layout_with_retired_dock(cx: &mut gpui::App, ext: &yard_shell::Extension) {
    use gpui::AppContext;

    dock_root(cx, ext);
    ext.register(cx, "probe.dock", &[], |_, _, _, cx| {
        cx.new(|_| gpui::Empty).into()
    });
    ext.named_layout(cx, LEGACY_NAMED_LAYOUT, |layout| {
        layout.add("dock", "yard.column", "yard-primary-side-bar", "children");
    });
}

struct OptionalDock(yard_shell::Extension);
impl gpui::Global for OptionalDock {}

fn register_optional_dock(cx: &mut gpui::App, ext: &yard_shell::Extension) {
    use gpui::AppContext;
    cx.set_global(OptionalDock(ext.clone()));
    ext.register(cx, "optional.dock", &[], |_, _, _, cx| {
        cx.new(|_| gpui::Empty).into()
    });
    // The optional extension contributes this body container at startup.
    ext.place(
        cx,
        "optional-container",
        "yard.column",
        "document",
        "children",
    );
}

#[derive(Clone, Copy)]
enum MissingOnReplay {
    DockComponent,
    ParentContainer,
}

fn retained_dock_round_trip(cx: &mut TestAppContext, shown: bool, missing: MissingOnReplay) {
    let home = builder(Bars::default(), dock_root).boot(cx);
    let extensions: &[(&str, Init)] = &[
        ("probe", named_layout_with_retired_dock),
        ("optional", register_optional_dock),
    ];
    let edit = json!({"dock-note":"keep with the replacement"});
    let session_file = home.paths().session_file();
    let expected_layout = if shown {
        LEGACY_NAMED_LAYOUT
    } else {
        "yard.default"
    };
    let (component, parent, owner) = match missing {
        MissingOnReplay::DockComponent => ("optional.dock", "document", "optional"),
        MissingOnReplay::ParentContainer => ("probe.dock", "optional-container", "probe"),
    };

    let mut running = cx.new_app();
    restart_with_extensions(&mut running, &home, Bars::default(), extensions);
    let mut visual = open_visual(running.windows()[0], &mut running);
    visual.update(|window, cx| {
        let probe = cx.global::<Probe>().0.clone();
        probe.show_layout(window, cx, LEGACY_NAMED_LAYOUT);
        assert_eq!(yard_shell::shown_layout(cx, window), LEGACY_NAMED_LAYOUT);
        let contributor = match missing {
            MissingOnReplay::DockComponent => cx.global::<OptionalDock>().0.clone(),
            MissingOnReplay::ParentContainer => probe.clone(),
        };
        contributor.add(window, cx, "dock", component, parent, "children");
        contributor.set_props(window, cx, "dock", edit.clone());
        let dock = inspect(window, cx)
            .into_iter()
            .find(|node| node.id == "dock")
            .unwrap();
        assert_eq!(dock.props, edit);
        if !shown {
            probe.show_layout(window, cx, "yard.default");
        }
    });
    settle(&mut running);
    let original_session = saved(&session_file);
    assert_eq!(original_session["windows"][0]["layout"], expected_layout);
    let original_layer = original_session["windows"][0]["layers"][LEGACY_NAMED_LAYOUT].clone();
    let original_ops = original_layer.as_array().unwrap();
    assert_eq!(original_ops.len(), 2);
    assert_eq!(
        original_ops[0],
        json!({
            "op":"add", "node":"dock", "component":component, "extension":owner,
            "parent":parent, "slot":"children"
        })
    );
    assert_eq!(
        original_ops[1],
        json!({"op":"props","node":"dock","props":edit})
    );
    drop(visual);
    drop(running);

    home.write_settings(cx, json!({"extensions":{"optional":false}}));
    let mut disabled = cx.new_app();
    restart_with_extensions(&mut disabled, &home, Bars::default(), extensions);
    let mut visual = open_visual(disabled.windows()[0], &mut disabled);
    visual.update(|window, cx| {
        assert!(
            !cx.has_global::<OptionalDock>(),
            "the optional extension is off"
        );
        assert_eq!(yard_shell::shown_layout(cx, window), expected_layout);
        assert!(
            inspect(window, cx)
                .iter()
                .all(|node| node.id != "dock" && node.id != "optional-container")
        );
        cx.global::<Probe>().0.clone().set_props(
            window,
            cx,
            "document",
            json!({"disabled-run":true}),
        );
    });
    settle(&mut disabled);
    let disabled_session = saved(&session_file);
    let disabled_layers = &disabled_session["windows"][0]["layers"];
    assert!(
        disabled_layers[expected_layout]
            .as_array()
            .unwrap()
            .iter()
            .any(|op| op["node"] == "document" && op["props"]["disabled-run"] == true),
        "the disabled run actually saved the session"
    );
    let disabled_dock_ops: Vec<_> = disabled_layers[LEGACY_NAMED_LAYOUT]
        .as_array()
        .unwrap()
        .iter()
        .filter(|op| op["node"] == "dock")
        .cloned()
        .collect();
    drop(visual);
    drop(disabled);

    home.write_settings(cx, json!({"extensions":{"optional":true}}));
    let mut restored = cx.new_app();
    restart_with_extensions(&mut restored, &home, Bars::default(), extensions);
    let window = restored.windows()[0];
    let mut visual = open_visual(window, &mut restored);
    visual.update(|window, cx| {
        assert_eq!(yard_shell::shown_layout(cx, window), expected_layout);
        if !shown {
            cx.global::<Probe>()
                .0
                .clone()
                .show_layout(window, cx, LEGACY_NAMED_LAYOUT);
        }
        assert_eq!(yard_shell::shown_layout(cx, window), LEGACY_NAMED_LAYOUT);
    });
    draw(window, &mut restored);
    let dock = visual
        .update(|window, cx| {
            assert!(
                cx.has_global::<OptionalDock>(),
                "the optional extension is on again"
            );
            let nodes = inspect(window, cx);
            if matches!(missing, MissingOnReplay::ParentContainer) {
                assert!(
                    nodes.iter().any(|node| node.id == parent),
                    "the container is back"
                );
            }
            nodes.into_iter().find(|node| node.id == "dock")
        })
        .expect("the replacement returns when its extension is enabled");
    assert_eq!(dock.component, component);
    assert_eq!(dock.extension, owner);
    assert_eq!(
        (disabled_dock_ops, dock.props),
        (original_ops.clone(), edit),
        "the disabled run must preserve both the replacement and its props"
    );
}

#[gpui::test]
fn kept_replacement_carries_its_edits_when_its_named_layout_is_shown(cx: &mut TestAppContext) {
    retained_dock_round_trip(cx, true, MissingOnReplay::DockComponent);
}

#[gpui::test]
fn kept_replacement_carries_its_edits_when_its_named_session_layer_is_unshown(
    cx: &mut TestAppContext,
) {
    retained_dock_round_trip(cx, false, MissingOnReplay::DockComponent);
}

#[gpui::test]
fn kept_replacement_inside_a_disabled_parents_container_preserves_edits_in_the_shown_layout(
    cx: &mut TestAppContext,
) {
    retained_dock_round_trip(cx, true, MissingOnReplay::ParentContainer);
}

#[gpui::test]
fn kept_replacement_inside_a_disabled_parents_container_preserves_edits_in_an_unshown_layer(
    cx: &mut TestAppContext,
) {
    retained_dock_round_trip(cx, false, MissingOnReplay::ParentContainer);
}

#[derive(Clone, Copy, Debug)]
enum PositionalReplay {
    Standalone,
    ExtensionOff,
    UnshownSessionLayer,
}

fn assert_positional_retirement(cx: &mut TestAppContext, position: &str, replay: PositionalReplay) {
    fn with_unshown_layout(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        dock_root(cx, ext);
        ext.named_layout(cx, LEGACY_NAMED_LAYOUT, |_| {});
    }

    let mut home_context = cx.new_app();
    let home = builder(Bars::default(), dock_root).boot(&mut home_context);
    let extensions_off = !matches!(replay, PositionalReplay::Standalone);
    if extensions_off {
        home.write_settings(&mut home_context, json!({"extensions":{"off":false}}));
    }
    let mut operations = json!([
        {"op":"add","node":"dock","component":"yard.column","extension":"probe",
         "parent":"yard-primary-side-bar","slot":"children"},
        {"op":"move","node":"dock","parent":"document","slot":"children","index":0},
        {"op":"add","node":"panel2","component":"yard.column","extension":"probe",
         "parent":"document","slot":"children"},
        {"op":"props","node":"panel2","props":{"legacy":true}},
        {"op":"props","node":"document","props":{"keep":true}}
    ]);
    operations[2][position] = json!("dock");
    let unshown = matches!(replay, PositionalReplay::UnshownSessionLayer);
    let file = if unshown {
        let mut window = session_window();
        window["layers"][LEGACY_NAMED_LAYOUT] = operations;
        let file = home.paths().session_file();
        write(
            &file,
            json!({"version":1,"windows":[window]})
                .to_string()
                .as_bytes(),
        );
        file
    } else {
        let file = home.paths().layout_file();
        write(
            &file,
            json!({"version":1,"operations":operations})
                .to_string()
                .as_bytes(),
        );
        file
    };

    capture_trace(|trace| {
        let mut running = cx.new_app();
        let mut extensions: Vec<(&str, Init)> = vec![("probe", with_unshown_layout)];
        if extensions_off {
            extensions.push(("off", extension_off));
        }
        restart_with_extensions(&mut running, &home, Bars::default(), &extensions);
        let mut visual = open_visual(running.windows()[0], &mut running);
        visual.update(|window, cx| {
            assert_eq!(yard_shell::shown_layout(cx, window), "yard.default");
            assert!(
                inspect(window, cx)
                    .iter()
                    .all(|node| node.id != "dock" && node.id != "panel2")
            );
            cx.global::<Probe>()
                .0
                .clone()
                .set_props(window, cx, "document", json!({"save":true}));
        });
        settle(&mut running);

        let updated = saved(&file);
        let actual_ops = if unshown {
            &updated["windows"][0]["layers"][LEGACY_NAMED_LAYOUT]
        } else {
            &updated["operations"]
        };
        let mut expected_ops = vec![json!({"op":"props","node":"document","props":{"keep":true}})];
        if !unshown {
            expected_ops.push(json!({"op":"props","node":"document","props":{"save":true}}));
        } else {
            assert_eq!(
                updated["windows"][0]["layers"]["yard.default"],
                json!([{"op":"props","node":"document","props":{"save":true}}])
            );
        }
        let skips: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.message == "skipped"
                    && line
                        .fields
                        .get("node")
                        .is_some_and(|node| node == "dock" || node == "panel2")
            })
            .map(|line| {
                assert_eq!(line.level, tracing::Level::INFO, "{line:?}");
                (
                    line.fields["op"].clone(),
                    line.fields["node"].clone(),
                    line.fields["reason"].clone(),
                )
            })
            .collect();
        let retired = [
            ("add", "dock"),
            ("move", "dock"),
            ("add", "panel2"),
            ("props", "panel2"),
        ]
        .map(|(op, node)| {
            (
                op.to_owned(),
                node.to_owned(),
                "window layout anchor removed".to_owned(),
            )
        });
        assert_eq!(
            (actual_ops, skips.as_slice()),
            (&json!(expected_ops), retired.as_slice()),
            "{replay:?}, position {position}"
        );
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn positional_retirement_propagates_in_standalone_restore(cx: &mut TestAppContext) {
    assert_positional_retirement(cx, "after", PositionalReplay::Standalone);
}

#[gpui::test]
fn positional_retirement_drops_later_props_while_an_extension_is_off(cx: &mut TestAppContext) {
    assert_positional_retirement(cx, "after", PositionalReplay::ExtensionOff);
}

#[gpui::test]
fn positional_retirement_drops_later_props_from_an_unshown_session_layer(cx: &mut TestAppContext) {
    assert_positional_retirement(cx, "after", PositionalReplay::UnshownSessionLayer);
}

#[gpui::test]
fn a_before_position_also_retires_the_id_of_the_rejected_add(cx: &mut TestAppContext) {
    assert_positional_retirement(cx, "before", PositionalReplay::ExtensionOff);
}
