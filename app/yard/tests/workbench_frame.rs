mod workbench_support;

use gpui::{Keystroke, TestAppContext, point, px};
use workbench_support::*;
use yard_shell::{inspect, is_hidden, node_bounds, node_focus_handle, window_user_layer_len};
use yard_test::{TestApp, press_key};

#[gpui::test]
fn workbench_shorthand_keeps_the_original_anchor_bounds(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .application(yard_app::application!().workbench())
        .extension("probe", with_bars)
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    let mut visual = app.visual(cx);
    show_panel_and_secondary(&mut visual);
    app.draw(cx);
    assert_default_geometry(&mut visual, cx.read(yard_ui::ui_font_size));
}

#[gpui::test]
fn without_opt_in_the_application_root_stays_at_the_top_and_toggles_are_absent(
    cx: &mut TestAppContext,
) {
    let app = TestApp::builder().extension("probe", root).boot(cx);
    app.visual(cx).update(|window, cx| {
        let tree = inspect(cx);
        assert_eq!(
            tree.iter()
                .map(|n| (n.id.as_str(), n.depth, n.slot.as_ref().map(|s| s.as_str())))
                .collect::<Vec<_>>(),
            [
                ("app-root", 0, None),
                ("document", 1, Some("children")),
                ("other-document", 1, Some("children"))
            ],
        );
        let actions = window.available_actions(cx);
        for (action, _, _, _) in TOGGLES {
            assert!(
                !actions.iter().any(|candidate| candidate.name() == action),
                "{action}"
            );
            if let Ok(action) = cx.build_action(action, None) {
                assert_eq!(
                    cx.key_bindings()
                        .borrow()
                        .bindings_for_action(action.as_ref())
                        .count(),
                    0
                );
            }
        }
    });
}

#[gpui::test]
fn sample_startup_installs_the_frame_for_the_first_and_a_new_window(cx: &mut TestAppContext) {
    let app = large_app(cx, root);
    assert_tree(app.window().into(), cx);
    dispatch(&mut app.visual(cx), "yard::NewWindow");
    cx.run_until_parked();
    let windows = cx.windows();
    assert_eq!(windows.len(), 2);
    for window in windows {
        draw(window, cx);
        assert_tree(window, cx);
    }
}

#[gpui::test]
fn a_sample_window_without_an_application_root_keeps_its_anchors(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .application(yard::startup::application())
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    app.visual(cx).update(|_, cx| {
        let tree = inspect(cx);
        let ids: Vec<_> = tree.iter().map(|node| node.id.as_str()).collect();
        assert_eq!(
            ids,
            [FRAME, ACTIVITY, PRIMARY, CENTER, EDITOR, PANEL, SECONDARY]
        );
        for part in [ACTIVITY, PRIMARY, PANEL, SECONDARY] {
            assert!(node_bounds(cx, part).is_none(), "{part} is empty");
        }
    });
}

#[gpui::test]
fn extension_init_can_place_content_in_all_three_tab_parts(cx: &mut TestAppContext) {
    let app = large_app(cx, populated);
    let mut visual = app.visual(cx);
    dispatch(&mut visual, "yard::TogglePanel");
    dispatch(&mut visual, "yard::ToggleSecondarySideBar");
    app.draw(cx);
    for (part, card) in [
        (PRIMARY, "files"),
        (PANEL, "output"),
        (SECONDARY, "outline"),
    ] {
        visual.update(|_, cx| {
            let tree = inspect(cx);
            let index = tree.iter().position(|n| n.id == part).unwrap();
            assert_eq!(tree[index + 1].id, card);
            assert_eq!(tree[index + 1].depth, tree[index].depth + 1);
            assert_eq!(tree[index + 1].slot.as_ref().unwrap().as_str(), "children");
            let part_bounds = node_bounds(cx, part).unwrap();
            let card_bounds = node_bounds(cx, card).unwrap();
            assert!(
                part_bounds.contains(&card_bounds.center()),
                "{card} draws in {part}"
            );
        });
    }
}

#[gpui::test]
fn toggles_are_available_to_the_palette_reversible_bound_and_saved(cx: &mut TestAppContext) {
    let app = large_app(cx, root);
    let mut visual = app.visual(cx);
    for (name, part, initially_shown, keys) in TOGGLES {
        let key = keys.map(|(mac, other)| {
            if cfg!(target_os = "macos") {
                mac
            } else {
                other
            }
        });
        visual.update(|window, cx| {
            let action = window
                .available_actions(cx)
                .into_iter()
                .find(|action| action.name() == name)
                .unwrap_or_else(|| panic!("{name} is unavailable to the palette"));
            let keymap = cx.key_bindings();
            let keymap = keymap.borrow();
            let bindings: Vec<_> = keymap.bindings_for_action(action.as_ref()).collect();
            assert_eq!(bindings.len(), usize::from(key.is_some()), "{name}");
            if let Some(key) = key {
                let os = cx.platform_info().os;
                let expected = Keystroke::parse_with_os(key, os).unwrap().unparse(os);
                let actual: Vec<_> = bindings[0]
                    .keystrokes()
                    .iter()
                    .map(|key| key.unparse(os))
                    .collect();
                assert_eq!(actual, [expected], "{name}");
            }
            assert_eq!(is_hidden(cx, part), !initially_shown);
        });

        let before = visual.update(|window, cx| window_user_layer_len(window, cx));
        dispatch(&mut visual, name);
        app.draw(cx);
        visual.update(|window, cx| {
            assert_eq!(is_hidden(cx, part), initially_shown);
            assert!(
                window_user_layer_len(window, cx) > before,
                "{name} writes the user layer"
            );
        });
        if let Some(key) = key {
            press_key(&mut visual, key);
        } else {
            dispatch(&mut visual, name);
        }
        app.draw(cx);
        visual.update(|window, cx| {
            assert_eq!(is_hidden(cx, part), !initially_shown);
            assert!(window_user_layer_len(window, cx) >= before + 2);
        });
    }

    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(app.paths().layout_file()).unwrap()).unwrap();
    let operations = saved["operations"].as_array().unwrap();
    for (_, part, _, _) in TOGGLES {
        for op in ["hide", "show"] {
            assert!(
                operations
                    .iter()
                    .any(|entry| entry["node"] == part && entry["op"] == op),
                "{op} {part}: {operations:?}"
            );
        }
    }
}

#[gpui::test]
fn an_edge_drop_cannot_wrap_a_part_but_its_tab_bar_accepts_the_tab(cx: &mut TestAppContext) {
    let app = large_app(cx, tabs_in_editor);
    let mut visual = app.visual(cx);
    let side = bounds(&mut visual, PRIMARY);
    let edge = point(side.left() + px(8.), side.center().y);
    let before = visual.update(|_, cx| inspect(cx));
    drag_tab(cx, &app, &mut visual, "TAB-draft", edge);
    visual.update(|window, cx| {
        assert_eq!(inspect(cx), before);
        assert_eq!(window_user_layer_len(window, cx), 0);
    });

    let bar = visual
        .debug_bounds("TABBAR-yard-primary-side-bar")
        .expect("primary tab bar");
    drag_tab(
        cx,
        &app,
        &mut visual,
        "TAB-draft",
        point(bar.right() - px(10.), bar.center().y),
    );
    visual.update(|window, cx| {
        let tree = inspect(cx);
        let side = tree.iter().position(|n| n.id == PRIMARY).unwrap();
        let children: Vec<_> = tree[side + 1..]
            .iter()
            .take_while(|n| n.depth > tree[side].depth)
            .map(|n| n.id.as_str())
            .collect();
        assert!(children.contains(&"draft"), "{children:?}");
        assert!(window_user_layer_len(window, cx) > 0);
    });
}

#[gpui::test]
fn all_frame_nodes_resist_remove_and_move_and_parts_still_zoom(cx: &mut TestAppContext) {
    let app = large_app(cx, populated);
    let mut visual = app.visual(cx);
    visual.update(|_, cx| {
        let ext = cx.global::<Probe>().0.clone();
        let before = inspect(cx);
        for id in [FRAME, ACTIVITY, PRIMARY, CENTER, EDITOR, PANEL, SECONDARY] {
            ext.remove(cx, id);
            ext.move_node(cx, id, "app-root", "children", 0);
            assert_eq!(inspect(cx), before, "{id}");
        }
        ext.set_zoomed(cx, PRIMARY);
        assert_eq!(yard_shell::zoomed(cx).as_deref(), Some(PRIMARY));
    });
    app.draw(cx);
    visual.update(|_, cx| {
        assert!(node_bounds(cx, EDITOR).is_none());
        assert!(node_bounds(cx, PRIMARY).is_some());
        cx.global::<Probe>().0.clone().zoom_out(cx);
    });
    app.draw(cx);
    visual.update(|_, cx| assert!(node_bounds(cx, EDITOR).is_some()));
}

#[gpui::test]
fn hide_action_and_a_panel_sash_cannot_hide_the_editor_area(cx: &mut TestAppContext) {
    let app = large_app(cx, populated);
    let mut visual = app.visual(cx);
    visual.update(|window, cx| {
        let focus = node_focus_handle(cx, EDITOR).expect("editor area action target");
        focus.focus(window, cx);
    });
    app.draw(cx);
    dispatch(&mut visual, "yard::Hide");
    app.draw(cx);
    visual.update(|window, cx| {
        assert!(!node(cx, EDITOR).hidden);
        assert_eq!(window_user_layer_len(window, cx), 0);
    });
    dispatch(&mut visual, "yard::TogglePanel");
    app.draw(cx);
    let start = sash(&mut visual, PANEL);
    let editor = bounds(&mut visual, EDITOR);
    drag(&mut visual, start, point(start.x, editor.top() + px(1.)));
    app.draw(cx);
    visual.update(|_, cx| assert!(!node(cx, EDITOR).hidden));
    assert!(bounds(&mut visual, EDITOR).size.height > px(0.));
}
