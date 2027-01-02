//! Contract tests for splitting and moving tabs with the keyboard.

#[path = "support/pane_keyboard.rs"]
mod support;

use gpui::{AppContext, SharedString, TestAppContext, px, size};
use std::{cell::Cell, path::Path, rc::Rc};
use support::*;
use yard_shell::{self as shell, Extension, ItemTabs, Items, NodeInfo};

struct Project;

struct Names(Vec<SharedString>);

impl Items for Names {
    fn items(&self) -> Vec<SharedString> {
        self.0.clone()
    }
}

impl ItemTabs for Names {
    fn close_item(
        &mut self,
        key: &SharedString,
        _: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.0.retain(|name| name != key);
        cx.notify();
    }

    fn new_item(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        self.0.push(SharedString::from("new"));
        cx.notify();
    }
}

fn setup_nested(
    cx: &mut TestAppContext,
    layout_file: &Path,
    tabs_children: &[&str],
) -> (Extension, Cards) {
    let cards = Cards::default();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        shell::bind_default_keys(cx);
        shell::set_layout_file(cx, layout_file.to_path_buf());
        let ext = Extension::new(cx, "tour").unwrap();
        register_card(cx, &ext, "tour.card", &cards);
        register_page(cx, &ext, "p1");
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "nested", "yard.tabs", "root", "children");
        for node in tabs_children {
            ext.place(cx, node, "tour.card", "nested", "children");
        }
        ext.place(cx, "other", "tour.card", "root", "children");
        ext
    });
    (ext, cards)
}

fn setup_cross(cx: &mut TestAppContext, layout_file: &Path) -> (Extension, Cards) {
    let cards = Cards::default();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        shell::bind_default_keys(cx);
        shell::set_layout_file(cx, layout_file.to_path_buf());
        let ext = Extension::new(cx, "tour").unwrap();
        register_card(cx, &ext, "tour.card", &cards);
        register_page(cx, &ext, "p1");
        ext.place_root(cx, "root", "yard.column");
        ext.place(cx, "top", "yard.tabs", "root", "children");
        ext.place(cx, "t1", "tour.card", "top", "children");
        ext.place(cx, "mid", "yard.row", "root", "children");
        ext.place(cx, "left", "yard.tabs", "mid", "children");
        ext.place(cx, "l1", "tour.card", "left", "children");
        ext.place(cx, "center", "yard.tabs", "mid", "children");
        ext.place(cx, "a", "tour.card", "center", "children");
        ext.place(cx, "b", "tour.card", "center", "children");
        ext.place(cx, "right", "yard.tabs", "mid", "children");
        ext.place(cx, "r1", "tour.card", "right", "children");
        ext.place(cx, "bottom", "yard.tabs", "root", "children");
        ext.place(cx, "bt1", "tour.card", "bottom", "children");
        ext
    });
    (ext, cards)
}

fn setup_two_tabs(
    cx: &mut TestAppContext,
    layout_file: &Path,
    left_children: &[&str],
) -> (Extension, Cards) {
    let cards = Cards::default();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        shell::bind_default_keys(cx);
        shell::set_layout_file(cx, layout_file.to_path_buf());
        let ext = Extension::new(cx, "tour").unwrap();
        register_card(cx, &ext, "tour.card", &cards);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "left", "yard.tabs", "root", "children");
        for node in left_children {
            ext.place(cx, node, "tour.card", "left", "children");
        }
        ext.place(cx, "right", "yard.tabs", "root", "children");
        ext.place(cx, "r1", "tour.card", "right", "children");
        ext
    });
    (ext, cards)
}

fn tree_structure(
    nodes: &[NodeInfo],
) -> Vec<(
    SharedString,
    usize,
    Option<SharedString>,
    SharedString,
    SharedString,
    bool,
)> {
    nodes
        .iter()
        .map(|node| {
            (
                node.id.clone(),
                node.depth,
                node.slot.clone(),
                node.component.clone(),
                node.extension.clone(),
                node.hidden,
            )
        })
        .collect()
}

#[gpui::test]
fn split_actions_match_mouse_edge_drops_keep_focus_and_restart(cx: &mut TestAppContext) {
    for (zone, action) in [
        ("left", "yard::SplitLeft"),
        ("right", "yard::SplitRight"),
        ("top", "yard::SplitUp"),
        ("bottom", "yard::SplitDown"),
    ] {
        // Mouse half: record the exact node list produced by dragging `b` to each edge.
        let mouse_tree = {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("layout.json");
            let mut app = cx.new_app();
            let (_ext, _cards) = setup_nested(&mut app, &file, &["a", "b"]);
            let window = open_window(&mut app, size(px(1200.), px(800.)));
            select_and_focus_tab(window, &mut app, "nested", "b");
            drag_tab_to_node(window, &mut app, "b", "b", zone);
            assert_eq!(selected(window, &mut app, "nested").as_deref(), Some("a"));
            assert_eq!(selected(window, &mut app, "tabs-1").as_deref(), Some("b"));
            snapshot(window, &mut app)
        };

        // Keyboard half: dispatching the split action must match the mouse drop.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let state_file = dir.path().join("state.json");
        let after_split = {
            let mut app = cx.new_app();
            let (_ext, cards) = setup_nested(&mut app, &file, &["a", "b"]);
            app.update(|cx| shell::set_state_file(cx, state_file.clone()));
            let window = open_window(&mut app, size(px(1200.), px(800.)));
            select_and_focus_tab(window, &mut app, "nested", "b");
            let b_entity = cards.borrow()["b"].clone();
            let b_entity_id = b_entity.entity_id();
            app.update(|cx| b_entity.update(cx, |card, _| card.marker = 42));

            let calls = Rc::new(Cell::new(0usize));
            let counter = calls.clone();
            let _sub = gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
                })
                .unwrap();

            dispatch_action(window, &mut app, action);

            assert_eq!(
                calls.get(),
                1,
                "{zone}: split emits one layout notification"
            );
            assert_eq!(
                snapshot(window, &mut app),
                mouse_tree,
                "{zone}: matches mouse edge drop"
            );
            assert_eq!(selected(window, &mut app, "nested").as_deref(), Some("a"));
            assert_eq!(selected(window, &mut app, "tabs-1").as_deref(), Some("b"));
            assert_eq!(
                focused(window, &mut app).as_deref(),
                Some("b"),
                "{zone}: focus stays in moved tab"
            );
            assert_eq!(cards.borrow()["b"].entity_id(), b_entity_id);
            assert_eq!(app.update(|cx| b_entity.read(cx).marker), 42);

            // A second key press acts on the moved tab again: splitting the sole tab
            // in `tabs-1` is refused because focus stayed in `b`.
            let split_tree = snapshot(window, &mut app);
            let split_len = gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap();
            dispatch_action(window, &mut app, action);
            assert_eq!(
                snapshot(window, &mut app),
                split_tree,
                "{zone}: second split is refused"
            );
            assert_eq!(
                gpui::AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                    .unwrap(),
                split_len
            );
            assert_eq!(focused(window, &mut app).as_deref(), Some("b"));

            flush_state_saves(&mut app);
            assert!(file.exists(), "{zone}: layout file must be saved");
            assert!(state_file.exists(), "{zone}: state file must be saved");
            split_tree
        };

        // Restart from the saved layout and state files.
        let mut restart = cx.new_app();
        let (_ext, _cards) = setup_nested(&mut restart, &file, &["a", "b"]);
        restart.update(|cx| shell::set_state_file(cx, state_file.clone()));
        let window = open_window(&mut restart, size(px(1200.), px(800.)));
        assert_eq!(
            snapshot(window, &mut restart),
            after_split,
            "{zone}: restart restores the split layout"
        );
        assert_eq!(
            selected(window, &mut restart, "nested").as_deref(),
            Some("a")
        );
        assert_eq!(
            selected(window, &mut restart, "tabs-1").as_deref(),
            Some("b")
        );
    }
}

#[gpui::test]
fn split_refuses_single_tab_hidden_or_empty_siblings_and_no_tabs_container(
    cx: &mut TestAppContext,
) {
    // One shown tab: all four split actions are refused.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (ext, _cards) = setup_nested(&mut app, &file, &["b"]);
        let window = open_window(&mut app, size(px(1200.), px(800.)));
        save_baseline_file(window, &mut app, &ext, &file, "other");
        select_and_focus_tab(window, &mut app, "nested", "b");

        let before = Baseline::capture(window, &mut app, &file);

        for action in [
            "yard::SplitLeft",
            "yard::SplitRight",
            "yard::SplitUp",
            "yard::SplitDown",
        ] {
            dispatch_action(window, &mut app, action);
            before.assert_unchanged(&mut app, action);
        }
    }

    // Other tab hidden, empty, or both.
    for (hidden, empty) in [(true, false), (false, true), (true, true)] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (ext, cards) = setup_nested(&mut app, &file, &["a", "b"]);
        let window = open_window(&mut app, size(px(1200.), px(800.)));
        save_baseline_file(window, &mut app, &ext, &file, "other");
        select_and_focus_tab(window, &mut app, "nested", "b");

        if hidden {
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    ext.set_hidden(window, cx, "a", true)
                })
                .unwrap();
        }
        if empty {
            let a = cards.borrow()["a"].clone();
            app.update(|cx| {
                a.update(cx, |card, cx| {
                    card.empty = true;
                    cx.notify();
                });
            });
        }
        draw(window, &mut app);

        let before = Baseline::capture(window, &mut app, &file);
        dispatch_action(window, &mut app, "yard::SplitRight");
        before.assert_unchanged(&mut app, &format!("hidden={hidden} empty={empty}"));
    }

    // Focused node has no tabs container around it.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (ext, _cards) = setup_nested(&mut app, &file, &["a", "b"]);
        let window = open_window(&mut app, size(px(1200.), px(800.)));
        save_baseline_file(window, &mut app, &ext, &file, "other");
        focus_card(window, &mut app, "other");

        let before = Baseline::capture(window, &mut app, &file);
        dispatch_action(window, &mut app, "yard::SplitRight");
        before.assert_unchanged(&mut app, "no tabs container");
    }
}

#[gpui::test]
fn move_tab_to_container_in_each_direction_matches_mouse_keeps_focus_and_restarts(
    cx: &mut TestAppContext,
) {
    for (target, action, reverse_action, initial_tab) in [
        ("left", "yard::MoveTabLeft", "yard::MoveTabRight", "l1"),
        ("right", "yard::MoveTabRight", "yard::MoveTabLeft", "r1"),
        ("top", "yard::MoveTabUp", "yard::MoveTabDown", "t1"),
        ("bottom", "yard::MoveTabDown", "yard::MoveTabUp", "bt1"),
    ] {
        // Mouse half: dragging `b` to the center of the neighbouring tabs container.
        let mouse_tree = {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("layout.json");
            let mut app = cx.new_app();
            let (_ext, _cards) = setup_cross(&mut app, &file);
            let window = open_window(&mut app, size(px(1200.), px(900.)));
            select_and_focus_tab(window, &mut app, "center", "b");
            drag_tab_to_node(window, &mut app, "b", initial_tab, "center");
            assert_eq!(selected(window, &mut app, "center").as_deref(), Some("a"));
            assert_eq!(selected(window, &mut app, target).as_deref(), Some("b"));
            snapshot(window, &mut app)
        };

        // Keyboard half.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let after_move = {
            let mut app = cx.new_app();
            let (_ext, _cards) = setup_cross(&mut app, &file);
            let window = open_window(&mut app, size(px(1200.), px(900.)));
            select_and_focus_tab(window, &mut app, "center", "b");

            dispatch_action(window, &mut app, action);

            assert_eq!(
                snapshot(window, &mut app),
                mouse_tree,
                "{target}: matches mouse center drop"
            );
            assert_eq!(selected(window, &mut app, "center").as_deref(), Some("a"));
            assert_eq!(selected(window, &mut app, target).as_deref(), Some("b"));
            assert_eq!(
                focused(window, &mut app).as_deref(),
                Some("b"),
                "{target}: focus follows moved tab"
            );

            // `b` is last in `target`'s children.
            let target_children: Vec<_> = snapshot(window, &mut app)
                .into_iter()
                .filter(|node| node.component == "tour.card")
                .map(|node| node.id)
                .collect();
            let initial_pos = target_children
                .iter()
                .position(|id| id == initial_tab)
                .unwrap();
            let b_pos = target_children.iter().position(|id| id == "b").unwrap();
            assert_eq!(b_pos, initial_pos + 1, "{target}: moved tab is last");

            let saved = snapshot(window, &mut app);
            flush_saves(&mut app);

            // Second key press immediately acts on `b` again and moves it back to `center`.
            dispatch_action(window, &mut app, reverse_action);
            assert_eq!(selected(window, &mut app, "center").as_deref(), Some("b"));
            assert_eq!(
                selected(window, &mut app, target).as_deref(),
                Some(initial_tab)
            );
            assert_eq!(focused(window, &mut app).as_deref(), Some("b"));

            saved
        };

        // Restart check on the first move's saved layout and state.
        let dir2 = tempfile::tempdir().unwrap();
        let file2 = dir2.path().join("layout.json");
        let state_file2 = dir2.path().join("state.json");
        {
            let mut app = cx.new_app();
            let (_ext, _cards) = setup_cross(&mut app, &file2);
            app.update(|cx| shell::set_state_file(cx, state_file2.clone()));
            let window = open_window(&mut app, size(px(1200.), px(900.)));
            select_and_focus_tab(window, &mut app, "center", "b");
            dispatch_action(window, &mut app, action);
            flush_state_saves(&mut app);
            assert!(file2.exists(), "{target}: layout file must be saved");
            assert!(state_file2.exists(), "{target}: state file must be saved");
        }
        let mut restart = cx.new_app();
        let (_ext, _cards) = setup_cross(&mut restart, &file2);
        restart.update(|cx| shell::set_state_file(cx, state_file2.clone()));
        let window = open_window(&mut restart, size(px(1200.), px(900.)));
        assert_eq!(
            snapshot(window, &mut restart),
            after_move,
            "{target}: restart restores moved tab"
        );
        assert_eq!(selected(window, &mut restart, target).as_deref(), Some("b"));
    }
}

#[gpui::test]
fn move_tab_back_prunes_split_container_and_restores_first_layout(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (_ext, _cards) = setup_nested(&mut app, &file, &["a", "b"]);
    let window = open_window(&mut app, size(px(1200.), px(800.)));
    let initial_structure = tree_structure(&snapshot(window, &mut app));

    select_and_focus_tab(window, &mut app, "nested", "b");
    dispatch_action(window, &mut app, "yard::SplitRight");
    assert!(node_bounds(window, &mut app, "tabs-1").is_some());
    assert!(node_bounds(window, &mut app, "split-1").is_some());
    assert_eq!(focused(window, &mut app).as_deref(), Some("b"));

    // Move `b` back left: `tabs-1` empties and both generated containers are pruned.
    dispatch_action(window, &mut app, "yard::MoveTabLeft");
    assert!(node_bounds(window, &mut app, "tabs-1").is_none());
    assert!(node_bounds(window, &mut app, "split-1").is_none());
    assert_eq!(
        tree_structure(&snapshot(window, &mut app)),
        initial_structure,
        "first layout structure is restored when generated container empties"
    );
    assert_eq!(selected(window, &mut app, "nested").as_deref(), Some("b"));
    assert_eq!(focused(window, &mut app).as_deref(), Some("b"));
}

#[gpui::test]
fn move_tab_with_no_tabs_neighbour_splits_or_refuses_sole_tab(cx: &mut TestAppContext) {
    // Two tabs, bare card `other` on the right (not a tabs container): splits instead.
    {
        let mouse_tree = {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("layout.json");
            let mut app = cx.new_app();
            let (_ext, _cards) = setup_nested(&mut app, &file, &["a", "b"]);
            let window = open_window(&mut app, size(px(1200.), px(800.)));
            select_and_focus_tab(window, &mut app, "nested", "b");
            drag_tab_to_node(window, &mut app, "b", "b", "right");
            snapshot(window, &mut app)
        };

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (_ext, _cards) = setup_nested(&mut app, &file, &["a", "b"]);
        let window = open_window(&mut app, size(px(1200.), px(800.)));
        select_and_focus_tab(window, &mut app, "nested", "b");
        dispatch_action(window, &mut app, "yard::MoveTabRight");
        assert_eq!(
            snapshot(window, &mut app),
            mouse_tree,
            "bare card on the right counts as nothing there, so MoveTabRight splits"
        );
        assert_eq!(selected(window, &mut app, "tabs-1").as_deref(), Some("b"));
        assert_eq!(focused(window, &mut app).as_deref(), Some("b"));
    }

    // Two tabs, nothing on the left: MoveTabLeft splits.
    {
        let mouse_tree = {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("layout.json");
            let mut app = cx.new_app();
            let (_ext, _cards) = setup_nested(&mut app, &file, &["a", "b"]);
            let window = open_window(&mut app, size(px(1200.), px(800.)));
            select_and_focus_tab(window, &mut app, "nested", "b");
            drag_tab_to_node(window, &mut app, "b", "b", "left");
            snapshot(window, &mut app)
        };

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (_ext, _cards) = setup_nested(&mut app, &file, &["a", "b"]);
        let window = open_window(&mut app, size(px(1200.), px(800.)));
        select_and_focus_tab(window, &mut app, "nested", "b");
        dispatch_action(window, &mut app, "yard::MoveTabLeft");
        assert_eq!(snapshot(window, &mut app), mouse_tree);
        assert_eq!(focused(window, &mut app).as_deref(), Some("b"));
    }

    // One tab, bare card on the right or nothing on the left: refused.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (ext, _cards) = setup_nested(&mut app, &file, &["b"]);
        let window = open_window(&mut app, size(px(1200.), px(800.)));
        save_baseline_file(window, &mut app, &ext, &file, "other");
        select_and_focus_tab(window, &mut app, "nested", "b");

        let before = Baseline::capture(window, &mut app, &file);

        for action in [
            "yard::MoveTabLeft",
            "yard::MoveTabRight",
            "yard::MoveTabUp",
            "yard::MoveTabDown",
        ] {
            dispatch_action(window, &mut app, action);
            before.assert_unchanged(&mut app, action);
        }
    }
}

#[gpui::test]
fn move_tab_right_inside_nested_row_does_not_escape_into_enclosing_tabs(cx: &mut TestAppContext) {
    fn setup_enclosing(
        cx: &mut TestAppContext,
        layout_file: &Path,
        inner_children: &[&str],
    ) -> (Extension, Cards) {
        let cards = Cards::default();
        let ext = cx.update(|cx| {
            yard_ui::init(cx);
            shell::bind_default_keys(cx);
            shell::set_layout_file(cx, layout_file.to_path_buf());
            let ext = Extension::new(cx, "tour").unwrap();
            register_card(cx, &ext, "tour.card", &cards);
            ext.place_root(cx, "outer", "yard.tabs");
            ext.place(cx, "row", "yard.row", "outer", "children");
            ext.place(cx, "inner", "yard.tabs", "row", "children");
            for node in inner_children {
                ext.place(cx, node, "tour.card", "inner", "children");
            }
            ext.place(cx, "bare", "tour.card", "row", "children");
            ext.place(cx, "sibling", "tour.card", "outer", "children");
            ext
        });
        (ext, cards)
    }

    // Two inner tabs: MoveTabRight splits inside `row`, matching SplitRight;
    // nothing enters `outer`.
    {
        let split_tree = {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("layout.json");
            let mut app = cx.new_app();
            let (_ext, _cards) = setup_enclosing(&mut app, &file, &["a", "b"]);
            let window = open_window(&mut app, size(px(1200.), px(800.)));
            select_and_focus_tab(window, &mut app, "inner", "b");
            dispatch_action(window, &mut app, "yard::SplitRight");
            assert_eq!(selected(window, &mut app, "inner").as_deref(), Some("a"));
            assert_eq!(selected(window, &mut app, "tabs-1").as_deref(), Some("b"));
            assert_eq!(selected(window, &mut app, "outer").as_deref(), Some("row"));
            snapshot(window, &mut app)
        };

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (_ext, _cards) = setup_enclosing(&mut app, &file, &["a", "b"]);
        let window = open_window(&mut app, size(px(1200.), px(800.)));
        select_and_focus_tab(window, &mut app, "inner", "b");
        dispatch_action(window, &mut app, "yard::MoveTabRight");
        assert_eq!(
            snapshot(window, &mut app),
            split_tree,
            "MoveTabRight must split inside row, matching SplitRight, without entering outer"
        );
        assert_eq!(selected(window, &mut app, "inner").as_deref(), Some("a"));
        assert_eq!(selected(window, &mut app, "tabs-1").as_deref(), Some("b"));
        assert_eq!(selected(window, &mut app, "outer").as_deref(), Some("row"));
        assert_eq!(focused(window, &mut app).as_deref(), Some("b"));
    }

    // One inner tab: MoveTabRight is refused and nothing changes.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (ext, _cards) = setup_enclosing(&mut app, &file, &["b"]);
        let window = open_window(&mut app, size(px(1200.), px(800.)));
        save_baseline_file(window, &mut app, &ext, &file, "bare");
        select_and_focus_tab(window, &mut app, "inner", "b");

        let before = Baseline::capture(window, &mut app, &file);
        dispatch_action(window, &mut app, "yard::MoveTabRight");
        before.assert_unchanged(
            &mut app,
            "sole inner tab with bare neighbour inside outer tabs",
        );
    }
}

#[gpui::test]
fn focused_tabs_bar_splits_and_moves_its_selected_tab_and_focuses_it(cx: &mut TestAppContext) {
    struct PlainCard {
        node: String,
    }

    impl gpui::Render for PlainCard {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            use gpui::{InteractiveElement as _, Styled as _};
            gpui::div()
                .debug_selector(|| format!("CARD-{}", self.node))
                .size_full()
        }
    }

    // Split from a focused tab bar moves its selected tab out and focuses that tab.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        app.update(|cx| {
            yard_ui::init(cx);
            shell::bind_default_keys(cx);
            shell::set_layout_file(cx, file.clone());
            let ext = Extension::new(cx, "tour").unwrap();
            ext.register(cx, "tour.plain", &[], |node, _, _, cx| {
                cx.new(|_| PlainCard {
                    node: node.to_string(),
                })
                .into()
            });
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "nested", "yard.tabs", "root", "children");
            ext.place(cx, "a", "tour.plain", "nested", "children");
            ext.place(cx, "b", "tour.plain", "nested", "children");
            ext.place(cx, "other", "tour.plain", "root", "children");
        });
        let window = open_window(&mut app, size(px(1200.), px(800.)));

        click_selector(window, &mut app, "TAB-b");
        assert_eq!(selected(window, &mut app, "nested").as_deref(), Some("b"));
        click_selector(window, &mut app, "TABBAR-nested");
        assert_eq!(focused(window, &mut app).as_deref(), Some("nested"));

        dispatch_action(window, &mut app, "yard::SplitRight");
        assert_eq!(selected(window, &mut app, "nested").as_deref(), Some("a"));
        assert_eq!(selected(window, &mut app, "tabs-1").as_deref(), Some("b"));
        assert_eq!(focused(window, &mut app).as_deref(), Some("b"));
    }

    // Move left from a focused tab bar moves its selected tab into the left container
    // and focuses that tab.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        app.update(|cx| {
            yard_ui::init(cx);
            shell::bind_default_keys(cx);
            shell::set_layout_file(cx, file.clone());
            let ext = Extension::new(cx, "tour").unwrap();
            ext.register(cx, "tour.plain", &[], |node, _, _, cx| {
                cx.new(|_| PlainCard {
                    node: node.to_string(),
                })
                .into()
            });
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "left", "yard.tabs", "root", "children");
            ext.place(cx, "l1", "tour.plain", "left", "children");
            ext.place(cx, "center", "yard.tabs", "root", "children");
            ext.place(cx, "a", "tour.plain", "center", "children");
            ext.place(cx, "b", "tour.plain", "center", "children");
        });
        let window = open_window(&mut app, size(px(1200.), px(900.)));

        click_selector(window, &mut app, "TAB-b");
        assert_eq!(selected(window, &mut app, "center").as_deref(), Some("b"));
        click_selector(window, &mut app, "TABBAR-center");
        assert_eq!(focused(window, &mut app).as_deref(), Some("center"));

        dispatch_action(window, &mut app, "yard::MoveTabLeft");
        assert_eq!(selected(window, &mut app, "center").as_deref(), Some("a"));
        assert_eq!(selected(window, &mut app, "left").as_deref(), Some("b"));
        assert_eq!(focused(window, &mut app).as_deref(), Some("b"));
    }
}

#[gpui::test]
fn required_context_and_item_copy_rules_match_mouse_drops(cx: &mut TestAppContext) {
    fn setup_rules(cx: &mut TestAppContext, file: &Path) -> Extension {
        cx.update(|cx| {
            yard_ui::init(cx);
            shell::bind_default_keys(cx);
            shell::set_layout_file(cx, file.to_path_buf());
            let ext = Extension::new(cx, "rules").unwrap();
            let names = cx.new(|_| Names(vec!["ada".into(), "bob".into()]));
            ext.provide_window(cx, names);
            let cards = Cards::default();
            for component in [
                "rules.card",
                "rules.req",
                "rules.provider",
                "rules.needs",
                "rules.frame",
            ] {
                register_card(cx, &ext, component, &cards);
            }
            ext.require(cx, "rules.req");
            ext.provide::<Project>(cx, "rules.provider", |_, cx| cx.new(|_| Project));
            ext.require_context::<Project>(cx, "rules.needs");
            ext.slot_for_one(cx, "rules.frame", "body");

            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "items", "yard.tabs", "root", "children");
            ext.item_tabs::<Names>(cx, "items");
            ext.place(cx, "name", "rules.card", "items", "children");

            ext.place(cx, "provider", "rules.provider", "root", "children");
            ext.place(cx, "ctx_tabs", "yard.tabs", "provider", "body");
            ext.place(cx, "ctx_a", "rules.card", "ctx_tabs", "children");
            ext.place(cx, "ctx_needs", "rules.needs", "ctx_tabs", "children");

            ext.place(cx, "other_tabs", "yard.tabs", "root", "children");
            ext.place(cx, "other_a", "rules.card", "other_tabs", "children");

            ext.place(cx, "frame", "rules.frame", "root", "children");
            ext.place(cx, "inside", "yard.tabs", "frame", "body");
            ext.place(cx, "req", "rules.req", "inside", "children");
            ext.place(cx, "plain", "rules.card", "inside", "children");
            ext
        })
    }

    // Mouse half: all three rule-violating drops keep the layout and user layer unchanged.
    let mouse_results = {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let _ext = setup_rules(&mut app, &file);
        let window = open_window(&mut app, size(px(1200.), px(800.)));
        let before = snapshot(window, &mut app);

        select_and_focus_tab(window, &mut app, "items", "name@ada");
        drag_tab_to_node(window, &mut app, "name@ada", "name@ada", "right");
        let after_item_split = snapshot(window, &mut app);
        assert_eq!(after_item_split, before);

        select_and_focus_tab(window, &mut app, "ctx_tabs", "ctx_needs");
        drag_tab_to_node(window, &mut app, "ctx_needs", "other_a", "center");
        let after_context_move = snapshot(window, &mut app);
        assert_eq!(after_context_move, before);

        select_and_focus_tab(window, &mut app, "inside", "plain");
        drag_tab_to_node(window, &mut app, "plain", "plain", "right");
        let after_required_split = snapshot(window, &mut app);
        assert_eq!(after_required_split, before);

        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            0
        );
        (after_item_split, after_context_move, after_required_split)
    };

    // Keyboard half: actions must produce the same result as the mouse drops.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let _ext = setup_rules(&mut app, &file);
    let window = open_window(&mut app, size(px(1200.), px(800.)));

    select_and_focus_tab(window, &mut app, "items", "name@ada");
    dispatch_action(window, &mut app, "yard::SplitRight");
    assert_eq!(snapshot(window, &mut app), mouse_results.0);
    assert_eq!(
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap(),
        0
    );

    select_and_focus_tab(window, &mut app, "ctx_tabs", "ctx_needs");
    dispatch_action(window, &mut app, "yard::MoveTabRight");
    assert_eq!(snapshot(window, &mut app), mouse_results.1);
    assert_eq!(
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap(),
        0
    );

    select_and_focus_tab(window, &mut app, "inside", "plain");
    dispatch_action(window, &mut app, "yard::SplitRight");
    assert_eq!(snapshot(window, &mut app), mouse_results.2);
    assert_eq!(
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap(),
        0
    );
}

#[gpui::test]
fn tab_actions_are_refused_when_zoomed_under_a_page_or_unfocused(cx: &mut TestAppContext) {
    const ALL_TAB_ACTIONS: &[&str] = &[
        "yard::SplitLeft",
        "yard::SplitRight",
        "yard::SplitUp",
        "yard::SplitDown",
        "yard::MoveTabLeft",
        "yard::MoveTabRight",
        "yard::MoveTabUp",
        "yard::MoveTabDown",
    ];

    // No focused node.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (ext, _cards) = setup_two_tabs(&mut app, &file, &["a", "b"]);
        let window = open_window(&mut app, size(px(1200.), px(800.)));
        save_baseline_file(window, &mut app, &ext, &file, "r1");
        assert_eq!(focused(window, &mut app), None);
        let before = Baseline::capture(window, &mut app, &file);

        for &action in ALL_TAB_ACTIONS {
            dispatch_action(window, &mut app, action);
            before.assert_unchanged(&mut app, &format!("unfocused {action}"));
        }
    }

    // Zoomed.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (ext, _cards) = setup_two_tabs(&mut app, &file, &["a", "b"]);
        let window = open_window(&mut app, size(px(1200.), px(800.)));
        select_and_focus_tab(window, &mut app, "left", "b");
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| ext.set_zoomed(window, cx, "left"))
            .unwrap();
        draw(window, &mut app);
        save_baseline_file(window, &mut app, &ext, &file, "r1");

        let before = Baseline::capture(window, &mut app, &file);

        for &action in ALL_TAB_ACTIONS {
            dispatch_action(window, &mut app, action);
            before.assert_unchanged(&mut app, &format!("zoomed {action}"));
        }
    }

    // Under an open page.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (ext, _cards) = setup_nested(&mut app, &file, &["a", "b"]);
        let window = open_window(&mut app, size(px(1200.), px(800.)));
        save_baseline_file(window, &mut app, &ext, &file, "other");
        select_and_focus_tab(window, &mut app, "nested", "b");
        open_page(window, &mut app, &ext, "p1");

        let before = Baseline::capture(window, &mut app, &file);

        for &action in ALL_TAB_ACTIONS {
            dispatch_action(window, &mut app, action);
            before.assert_unchanged(&mut app, &format!("under page {action}"));
        }
    }
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn default_split_and_move_keys_match_macos_table_and_act(cx: &mut TestAppContext) {
    assert_action_bindings(
        cx,
        &[
            ("yard::SplitLeft", &["cmd-k left"]),
            ("yard::SplitRight", &["cmd-k right"]),
            ("yard::SplitUp", &["cmd-k up"]),
            ("yard::SplitDown", &["cmd-k down"]),
            ("yard::MoveTabLeft", &["cmd-k shift-left"]),
            ("yard::MoveTabRight", &["cmd-k shift-right"]),
            ("yard::MoveTabUp", &["cmd-k shift-up"]),
            ("yard::MoveTabDown", &["cmd-k shift-down"]),
        ],
    );

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (_ext, _cards) = setup_nested(&mut app, &file, &["a", "b"]);
    let window = open_window(&mut app, size(px(1200.), px(800.)));
    select_and_focus_tab(window, &mut app, "nested", "b");

    press_keys(window, &mut app, "cmd-k right");
    assert_eq!(selected(window, &mut app, "tabs-1").as_deref(), Some("b"));
    assert_eq!(focused(window, &mut app).as_deref(), Some("b"));

    press_keys(window, &mut app, "cmd-k shift-left");
    assert!(node_bounds(window, &mut app, "tabs-1").is_none());
    assert_eq!(selected(window, &mut app, "nested").as_deref(), Some("b"));
    assert_eq!(focused(window, &mut app).as_deref(), Some("b"));
}

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn default_split_and_move_keys_match_non_macos_table_and_act(cx: &mut TestAppContext) {
    assert_action_bindings(
        cx,
        &[
            ("yard::SplitLeft", &["ctrl-k left"]),
            ("yard::SplitRight", &["ctrl-k right"]),
            ("yard::SplitUp", &["ctrl-k up"]),
            ("yard::SplitDown", &["ctrl-k down"]),
            ("yard::MoveTabLeft", &["ctrl-k shift-left"]),
            ("yard::MoveTabRight", &["ctrl-k shift-right"]),
            ("yard::MoveTabUp", &["ctrl-k shift-up"]),
            ("yard::MoveTabDown", &["ctrl-k shift-down"]),
        ],
    );

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (_ext, _cards) = setup_nested(&mut app, &file, &["a", "b"]);
    let window = open_window(&mut app, size(px(1200.), px(800.)));
    select_and_focus_tab(window, &mut app, "nested", "b");

    press_keys(window, &mut app, "ctrl-k right");
    assert_eq!(selected(window, &mut app, "tabs-1").as_deref(), Some("b"));
    assert_eq!(focused(window, &mut app).as_deref(), Some("b"));

    press_keys(window, &mut app, "ctrl-k shift-left");
    assert!(node_bounds(window, &mut app, "tabs-1").is_none());
    assert_eq!(selected(window, &mut app, "nested").as_deref(), Some("b"));
    assert_eq!(focused(window, &mut app).as_deref(), Some("b"));
}
