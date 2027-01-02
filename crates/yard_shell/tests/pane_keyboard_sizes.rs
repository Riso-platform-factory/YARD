//! Contract tests for growing, shrinking, and resetting pane sizes with the keyboard.

#[path = "support/pane_keyboard.rs"]
mod support;

use gpui::{Pixels, TestAppContext, WindowHandle, point, px, rems, size};
use serde_json::json;
use std::{cell::Cell, path::Path, rc::Rc};
use support::*;
use yard_shell::{self as shell, Extension, Shell, SizeHints};

fn hints(min_w: f32, min_h: f32, pref_w: Option<f32>) -> SizeHints {
    SizeHints {
        min: size(rems(min_w), rems(min_h)),
        preferred: size(pref_w.map(rems), None),
    }
}

fn setup_split_of_three(
    cx: &mut TestAppContext,
    layout_file: &Path,
    axis: &str,
) -> (Extension, Cards) {
    let cards = Cards::default();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        shell::bind_default_keys(cx);
        shell::set_layout_file(cx, layout_file.to_path_buf());
        let ext = Extension::new(cx, "tour").unwrap();
        register_card(cx, &ext, "tour.card", &cards);
        register_page(cx, &ext, "p1");
        ext.place_root(cx, "root", axis);
        for node in ["a", "b", "c"] {
            ext.place(cx, node, "tour.card", "root", "children");
        }
        ext
    });
    (ext, cards)
}

fn setup_nested(cx: &mut TestAppContext, layout_file: &Path) -> (Extension, Cards) {
    let cards = Cards::default();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        shell::bind_default_keys(cx);
        shell::set_layout_file(cx, layout_file.to_path_buf());
        let ext = Extension::new(cx, "tour").unwrap();
        register_card(cx, &ext, "tour.card", &cards);
        register_page(cx, &ext, "p1");
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "left", "tour.card", "root", "children");
        ext.place(cx, "col", "yard.column", "root", "children");
        ext.place(cx, "top", "tour.card", "col", "children");
        ext.place(cx, "bottom", "tour.card", "col", "children");
        ext
    });
    (ext, cards)
}

fn setup_fixed(cx: &mut TestAppContext, layout_file: &Path) -> (Extension, Cards) {
    let cards = Cards::default();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        shell::bind_default_keys(cx);
        shell::set_layout_file(cx, layout_file.to_path_buf());
        let ext = Extension::new(cx, "tour").unwrap();
        ext.size_hints(cx, "tour.panel", hints(5., 6.25, Some(15.)));
        register_card(cx, &ext, "tour.panel", &cards);
        register_card(cx, &ext, "tour.card", &cards);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "panel", "tour.panel", "root", "children");
        ext.place(cx, "main", "tour.card", "root", "children");
        ext
    });
    (ext, cards)
}

fn setup_minimums(cx: &mut TestAppContext, layout_file: &Path) -> (Extension, Cards) {
    let cards = Cards::default();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        shell::bind_default_keys(cx);
        shell::set_layout_file(cx, layout_file.to_path_buf());
        let ext = Extension::new(cx, "tour").unwrap();
        ext.size_hints(cx, "tour.wide", hints(20., 6.25, None));
        register_card(cx, &ext, "tour.wide", &cards);
        register_card(cx, &ext, "tour.card", &cards);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "wide", "tour.wide", "root", "children");
        ext.place(cx, "plain", "tour.card", "root", "children");
        ext
    });
    (ext, cards)
}

fn widths(window: WindowHandle<Shell>, cx: &mut TestAppContext, nodes: &[&str]) -> Vec<Pixels> {
    nodes
        .iter()
        .map(|node| {
            node_bounds(window, cx, node)
                .unwrap_or_else(|| panic!("missing bounds for {node}"))
                .size
                .width
        })
        .collect()
}

fn heights(window: WindowHandle<Shell>, cx: &mut TestAppContext, nodes: &[&str]) -> Vec<Pixels> {
    nodes
        .iter()
        .map(|node| {
            node_bounds(window, cx, node)
                .unwrap_or_else(|| panic!("missing bounds for {node}"))
                .size
                .height
        })
        .collect()
}

#[gpui::test]
fn grow_and_shrink_width_for_first_middle_and_last_child_match_mouse_drag(cx: &mut TestAppContext) {
    let step = px(32.);
    for (node, handle_after, sign) in [
        ("a", "a", 1.0_f32),
        ("b", "b", 1.0_f32),
        ("c", "b", -1.0_f32),
    ] {
        for (action, delta) in [
            ("yard::GrowPaneWidth", step * sign),
            ("yard::ShrinkPaneWidth", step * -sign),
        ] {
            // Mouse half: drag the handle by the same length.
            let mouse_widths = {
                let dir = tempfile::tempdir().unwrap();
                let file = dir.path().join("layout.json");
                let mut app = cx.new_app();
                let (_ext, _cards) = setup_split_of_three(&mut app, &file, "yard.row");
                let window = open_window(&mut app, size(px(900.), px(600.)));
                let hb = node_bounds(window, &mut app, handle_after).unwrap();
                let from = point(hb.right(), hb.center().y);
                let to = point(from.x + delta, from.y);
                drag_handle(window, &mut app, from, to);
                widths(window, &mut app, &["a", "b", "c"])
            };

            // Keyboard half.
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("layout.json");
            let mut app = cx.new_app();
            let (_ext, _cards) = setup_split_of_three(&mut app, &file, "yard.row");
            let window = open_window(&mut app, size(px(900.), px(600.)));
            assert_eq!(
                widths(window, &mut app, &["a", "b", "c"]),
                [px(300.), px(300.), px(300.)]
            );
            focus_card(window, &mut app, node);
            dispatch_action(window, &mut app, action);
            let kb_widths = widths(window, &mut app, &["a", "b", "c"]);
            for (child, (actual, expected)) in ["a", "b", "c"]
                .iter()
                .zip(kb_widths.iter().zip(&mouse_widths))
            {
                assert_near(
                    *actual,
                    *expected,
                    0.5,
                    &format!("{action} on {node}: width of {child}"),
                );
            }
        }
    }
}

#[gpui::test]
fn grow_and_shrink_height_for_first_middle_and_last_child_match_mouse_drag(
    cx: &mut TestAppContext,
) {
    let step = px(32.);
    for (node, handle_after, sign) in [
        ("a", "a", 1.0_f32),
        ("b", "b", 1.0_f32),
        ("c", "b", -1.0_f32),
    ] {
        for (action, delta) in [
            ("yard::GrowPaneHeight", step * sign),
            ("yard::ShrinkPaneHeight", step * -sign),
        ] {
            // Mouse half: drag the horizontal divider between the vertical siblings.
            let mouse_heights = {
                let dir = tempfile::tempdir().unwrap();
                let file = dir.path().join("layout.json");
                let mut app = cx.new_app();
                let (_ext, _cards) = setup_split_of_three(&mut app, &file, "yard.column");
                let window = open_window(&mut app, size(px(900.), px(900.)));
                let hb = node_bounds(window, &mut app, handle_after).unwrap();
                let from = point(hb.center().x, hb.bottom());
                let to = point(from.x, from.y + delta);
                drag_handle(window, &mut app, from, to);
                heights(window, &mut app, &["a", "b", "c"])
            };

            // Keyboard half.
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("layout.json");
            let mut app = cx.new_app();
            let (_ext, _cards) = setup_split_of_three(&mut app, &file, "yard.column");
            let window = open_window(&mut app, size(px(900.), px(900.)));
            focus_card(window, &mut app, node);
            dispatch_action(window, &mut app, action);
            let kb_heights = heights(window, &mut app, &["a", "b", "c"]);
            for (child, (actual, expected)) in ["a", "b", "c"]
                .iter()
                .zip(kb_heights.iter().zip(&mouse_heights))
            {
                assert_near(
                    *actual,
                    *expected,
                    0.5,
                    &format!("{action} on {node}: height of {child}"),
                );
            }
        }
    }
}

#[gpui::test]
fn nested_column_in_row_resizes_row_for_width_and_column_for_height(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (_ext, _cards) = setup_nested(&mut app, &file);
    let window = open_window(&mut app, size(px(900.), px(600.)));

    let before_left_w = node_bounds(window, &mut app, "left").unwrap().size.width;
    let before_col_w = node_bounds(window, &mut app, "col").unwrap().size.width;
    let before_top_h = node_bounds(window, &mut app, "top").unwrap().size.height;
    let before_bottom_h = node_bounds(window, &mut app, "bottom").unwrap().size.height;

    focus_card(window, &mut app, "top");

    // Width acts on the outer row (`col` is the last child, so the handle before it moves left).
    dispatch_action(window, &mut app, "yard::GrowPaneWidth");
    assert_near(
        node_bounds(window, &mut app, "col").unwrap().size.width,
        before_col_w + px(32.),
        0.5,
        "col grows by 2 rem",
    );
    assert_near(
        node_bounds(window, &mut app, "left").unwrap().size.width,
        before_left_w - px(32.),
        0.5,
        "left shrinks by 2 rem",
    );
    assert_near(
        node_bounds(window, &mut app, "top").unwrap().size.height,
        before_top_h,
        0.5,
        "width resize leaves top height alone",
    );

    // Height acts on the inner column (`top` is the first child, so the handle after it moves down).
    dispatch_action(window, &mut app, "yard::GrowPaneHeight");
    assert_near(
        node_bounds(window, &mut app, "top").unwrap().size.height,
        before_top_h + px(32.),
        0.5,
        "top grows by 2 rem",
    );
    assert_near(
        node_bounds(window, &mut app, "bottom").unwrap().size.height,
        before_bottom_h - px(32.),
        0.5,
        "bottom shrinks by 2 rem",
    );
    assert_near(
        node_bounds(window, &mut app, "col").unwrap().size.width,
        before_col_w + px(32.),
        0.5,
        "height resize leaves col width alone",
    );
}

#[gpui::test]
fn single_drawn_inner_row_in_column_resizes_outer_row_for_width(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let cards = Cards::default();
    app.update(|cx| {
        yard_ui::init(cx);
        shell::bind_default_keys(cx);
        shell::set_layout_file(cx, file.clone());
        let ext = Extension::new(cx, "tour").unwrap();
        register_card(cx, &ext, "tour.card", &cards);
        ext.place_root(cx, "outer", "yard.row");
        ext.place(cx, "side", "tour.card", "outer", "children");
        ext.place(cx, "col", "yard.column", "outer", "children");
        ext.place(cx, "inner", "yard.row", "col", "children");
        ext.place(cx, "sole", "tour.card", "inner", "children");
        ext.place(cx, "hidden_sibling", "tour.card", "inner", "children");
        ext.hide_at_start(cx, "hidden_sibling");
    });
    let window = open_window(&mut app, size(px(900.), px(600.)));

    let side_w = node_bounds(window, &mut app, "side").unwrap().size.width;
    let col_w = node_bounds(window, &mut app, "col").unwrap().size.width;
    let sole_w = node_bounds(window, &mut app, "sole").unwrap().size.width;

    focus_card(window, &mut app, "sole");
    dispatch_action(window, &mut app, "yard::GrowPaneWidth");

    assert_near(
        node_bounds(window, &mut app, "col").unwrap().size.width,
        col_w + px(32.),
        0.5,
        "outer row gives 2 rem to col",
    );
    assert_near(
        node_bounds(window, &mut app, "sole").unwrap().size.width,
        sole_w + px(32.),
        0.5,
        "sole grows with col",
    );
    assert_near(
        node_bounds(window, &mut app, "side").unwrap().size.width,
        side_w - px(32.),
        0.5,
        "side shrinks by 2 rem",
    );
}

#[gpui::test]
fn fixed_size_child_resizes_like_drag_and_stays_fixed_on_window_resize(cx: &mut TestAppContext) {
    let mouse_widths = {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (_ext, _cards) = setup_fixed(&mut app, &file);
        let window = open_window(&mut app, size(px(900.), px(600.)));
        assert_eq!(
            widths(window, &mut app, &["panel", "main"]),
            [px(240.), px(660.)]
        );
        let hb = node_bounds(window, &mut app, "panel").unwrap();
        let from = point(hb.right(), hb.center().y);
        drag_handle(window, &mut app, from, point(from.x + px(32.), from.y));
        widths(window, &mut app, &["panel", "main"])
    };

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (_ext, _cards) = setup_fixed(&mut app, &file);
    let window = open_window(&mut app, size(px(900.), px(600.)));
    focus_card(window, &mut app, "panel");
    dispatch_action(window, &mut app, "yard::GrowPaneWidth");

    let kb_widths = widths(window, &mut app, &["panel", "main"]);
    assert_near(kb_widths[0], mouse_widths[0], 0.5, "panel matches drag");
    assert_near(kb_widths[1], mouse_widths[1], 0.5, "main matches drag");
    assert_near(kb_widths[0], px(272.), 0.5, "panel grew by 2 rem");

    // Fixed: widening the window gives the extra space to `main`.
    app.simulate_window_resize(window.into(), size(px(1200.), px(600.)));
    draw(window, &mut app);
    assert_near(
        node_bounds(window, &mut app, "panel").unwrap().size.width,
        px(272.),
        0.5,
        "panel stays fixed on window resize",
    );
    assert_near(
        node_bounds(window, &mut app, "main").unwrap().size.width,
        px(928.),
        0.5,
        "main absorbs window growth",
    );

    dispatch_action(window, &mut app, "yard::ShrinkPaneWidth");
    assert_near(
        node_bounds(window, &mut app, "panel").unwrap().size.width,
        px(240.),
        0.5,
        "panel shrinks back by 2 rem",
    );
}

#[gpui::test]
fn resize_stops_at_minimums_without_hiding_and_no_room_saves_nothing(cx: &mut TestAppContext) {
    // Near minimums: `wide` min 20 rem (320 px), `plain` min 5 rem (80 px).
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (_ext, _cards) = setup_minimums(&mut app, &file);
        let window = open_window(&mut app, size(px(420.), px(600.)));
        focus_card(window, &mut app, "wide");

        // Equal flex shares clamp `wide` to its 320 px minimum and leave 100 px for `plain`.
        assert_eq!(
            widths(window, &mut app, &["wide", "plain"]),
            [px(320.), px(100.)]
        );

        // Grow stops when `plain` hits 80 px.
        dispatch_action(window, &mut app, "yard::GrowPaneWidth");
        assert_near(
            node_bounds(window, &mut app, "wide").unwrap().size.width,
            px(340.),
            0.5,
            "wide stops at 340 px",
        );
        assert_near(
            node_bounds(window, &mut app, "plain").unwrap().size.width,
            px(80.),
            0.5,
            "plain stops at its 5 rem minimum",
        );
        assert!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !shell::is_hidden(
                    window, cx, "plain"
                ))
                .unwrap()
        );
        assert!(node_bounds(window, &mut app, "plain").is_some());

        let at_max = Baseline::capture(window, &mut app, &file);
        dispatch_action(window, &mut app, "yard::GrowPaneWidth");
        at_max.assert_unchanged(&mut app, "no room to grow past plain minimum");

        // Shrink stops when `wide` hits 320 px without hiding `wide`.
        dispatch_action(window, &mut app, "yard::ShrinkPaneWidth");
        assert_near(
            node_bounds(window, &mut app, "wide").unwrap().size.width,
            px(320.),
            0.5,
            "wide stops at its 20 rem minimum",
        );
        assert!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !shell::is_hidden(
                    window, cx, "wide"
                ))
                .unwrap()
        );
        assert!(node_bounds(window, &mut app, "wide").is_some());

        let at_min = Baseline::capture(window, &mut app, &file);
        dispatch_action(window, &mut app, "yard::ShrinkPaneWidth");
        at_min.assert_unchanged(&mut app, "no room to shrink past wide minimum");
    }

    // Exactly the sum of minimums (320 + 80 = 400): neither grow nor shrink saves anything.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (ext, _cards) = setup_minimums(&mut app, &file);
        let window = open_window(&mut app, size(px(400.), px(600.)));
        save_baseline_file(window, &mut app, &ext, &file, "plain");
        focus_card(window, &mut app, "wide");

        let before = Baseline::capture(window, &mut app, &file);
        for action in ["yard::GrowPaneWidth", "yard::ShrinkPaneWidth"] {
            dispatch_action(window, &mut app, action);
            before.assert_unchanged(&mut app, action);
        }
    }
}

#[gpui::test]
fn interface_size_changes_the_resize_step(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (_ext, _cards) = setup_split_of_three(&mut app, &file, "yard.row");
    let window = open_window(&mut app, size(px(900.), px(600.)));

    // 100% -> 150% (five 10% increases): 16 px * 1.5 = 24 px rem, so 2 rem = 48 px.
    app.update(|cx| {
        for _ in 0..5 {
            yard_ui::change_interface_scale(cx, yard_ui::InterfaceScale::Increase);
        }
        assert_eq!(yard_ui::ui_font_size(cx), px(24.));
    });
    draw(window, &mut app);
    assert_eq!(
        widths(window, &mut app, &["a", "b", "c"]),
        [px(300.), px(300.), px(300.)]
    );

    focus_card(window, &mut app, "a");
    dispatch_action(window, &mut app, "yard::GrowPaneWidth");
    assert_near(
        node_bounds(window, &mut app, "a").unwrap().size.width,
        px(348.),
        0.5,
        "2 rem at 24 px rem size is 48 px",
    );
    assert_near(
        node_bounds(window, &mut app, "b").unwrap().size.width,
        px(252.),
        0.5,
        "adjacent sibling shrinks by 48 px",
    );
}

#[gpui::test]
fn hidden_or_empty_sibling_is_not_counted_in_resize(cx: &mut TestAppContext) {
    // Hidden middle sibling: `a` and `c` split the row and resize by 2 rem.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (ext, _cards) = setup_split_of_three(&mut app, &file, "yard.row");
        let window = open_window(&mut app, size(px(900.), px(600.)));
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.set_hidden(window, cx, "b", true)
            })
            .unwrap();
        draw(window, &mut app);
        assert_eq!(widths(window, &mut app, &["a", "c"]), [px(450.), px(450.)]);

        focus_card(window, &mut app, "a");
        dispatch_action(window, &mut app, "yard::GrowPaneWidth");
        assert_near(
            node_bounds(window, &mut app, "a").unwrap().size.width,
            px(482.),
            0.5,
            "a grows",
        );
        assert_near(
            node_bounds(window, &mut app, "c").unwrap().size.width,
            px(418.),
            0.5,
            "c shrinks",
        );
        assert!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::is_hidden(window, cx, "b"))
                .unwrap()
        );
    }

    // Empty middle sibling: `a` and `c` split the row and resize by 2 rem.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (_ext, cards) = setup_split_of_three(&mut app, &file, "yard.row");
        let window = open_window(&mut app, size(px(900.), px(600.)));
        let b = cards.borrow()["b"].clone();
        app.update(|cx| {
            b.update(cx, |card, cx| {
                card.empty = true;
                cx.notify();
            });
        });
        draw(window, &mut app);
        assert_eq!(widths(window, &mut app, &["a", "c"]), [px(450.), px(450.)]);

        focus_card(window, &mut app, "a");
        dispatch_action(window, &mut app, "yard::GrowPaneWidth");
        assert_near(
            node_bounds(window, &mut app, "a").unwrap().size.width,
            px(482.),
            0.5,
            "a grows",
        );
        assert_near(
            node_bounds(window, &mut app, "c").unwrap().size.width,
            px(418.),
            0.5,
            "c shrinks",
        );
    }

    // Only one shown sibling left: resize is refused and nothing is saved.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (ext, _cards) = setup_split_of_three(&mut app, &file, "yard.row");
        let window = open_window(&mut app, size(px(900.), px(600.)));
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.set_hidden(window, cx, "b", true);
                ext.set_hidden(window, cx, "c", true);
            })
            .unwrap();
        draw(window, &mut app);
        focus_card(window, &mut app, "a");
        let before = Baseline::capture(window, &mut app, &file);
        dispatch_action(window, &mut app, "yard::GrowPaneWidth");
        before.assert_unchanged(&mut app, "single shown sibling");
    }
}

#[gpui::test]
fn reset_pane_sizes_evens_ancestor_splits_keeps_siblings_and_fixed_sizes_and_saves_once(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let cards = Cards::default();
    app.update(|cx| {
        yard_ui::init(cx);
        shell::bind_default_keys(cx);
        shell::set_layout_file(cx, file.clone());
        let ext = Extension::new(cx, "tour").unwrap();
        ext.size_hints(cx, "tour.panel", hints(5., 6.25, Some(15.)));
        register_card(cx, &ext, "tour.card", &cards);
        register_card(cx, &ext, "tour.panel", &cards);
        ext.place_root_with_props(
            cx,
            "root",
            "yard.row",
            json!({"shares": {"left_col": 2, "side_col": 1}, "sizes": {"panel": 240}}),
        );
        ext.place(cx, "panel", "tour.panel", "root", "children");
        ext.place_with_props(
            cx,
            "left_col",
            "yard.column",
            "root",
            "children",
            json!({"shares": {"a": 3, "b": 1}}),
        );
        ext.place(cx, "a", "tour.card", "left_col", "children");
        ext.place(cx, "b", "tour.card", "left_col", "children");
        ext.place_with_props(
            cx,
            "side_col",
            "yard.column",
            "root",
            "children",
            json!({"shares": {"c": 1, "d": 3}}),
        );
        ext.place(cx, "c", "tour.card", "side_col", "children");
        ext.place(cx, "d", "tour.card", "side_col", "children");
    });
    let window = open_window(&mut app, size(px(1140.), px(600.)));

    let side_c_before = node_bounds(window, &mut app, "c").unwrap().size.height;
    let side_d_before = node_bounds(window, &mut app, "d").unwrap().size.height;
    let panel_before = node_bounds(window, &mut app, "panel").unwrap().size.width;
    let len_before = gpui::AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
        .unwrap();

    let calls = Rc::new(Cell::new(0usize));
    let counter = calls.clone();
    let _sub = gpui::AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
        })
        .unwrap();

    focus_card(window, &mut app, "a");
    dispatch_action(window, &mut app, "yard::ResetPaneSizes");

    // One batched layout change, one layout notification, saved once.
    assert!(
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap()
            > len_before,
        "reset must record operations in the user layer"
    );
    assert_eq!(calls.get(), 1, "reset notifies layout observers once");

    // Ancestor splits (`left_col` and `root`) are equal again.
    let a_h = node_bounds(window, &mut app, "a").unwrap().size.height;
    let b_h = node_bounds(window, &mut app, "b").unwrap().size.height;
    assert_near(a_h, b_h, 0.5, "left_col children are equal");

    let left_w = node_bounds(window, &mut app, "left_col")
        .unwrap()
        .size
        .width;
    let side_w = node_bounds(window, &mut app, "side_col")
        .unwrap()
        .size
        .width;
    assert_near(left_w, side_w, 0.5, "root flex children are equal");

    // Fixed sibling stays at 240 px.
    assert_near(
        node_bounds(window, &mut app, "panel").unwrap().size.width,
        panel_before,
        0.5,
        "fixed sibling keeps its width",
    );

    // Non-ancestor split `side_col` keeps its own unequal shares.
    assert_near(
        node_bounds(window, &mut app, "c").unwrap().size.height,
        side_c_before,
        0.5,
        "side_col c keeps its share",
    );
    assert_near(
        node_bounds(window, &mut app, "d").unwrap().size.height,
        side_d_before,
        0.5,
        "side_col d keeps its share",
    );

    // Nothing left to reset: second ResetPaneSizes is refused.
    let after_reset = Baseline::capture(window, &mut app, &file);
    dispatch_action(window, &mut app, "yard::ResetPaneSizes");
    after_reset.assert_unchanged(&mut app, "nothing left to reset");
}

#[gpui::test]
fn size_actions_are_refused_when_zoomed_under_a_page_or_unfocused(cx: &mut TestAppContext) {
    const ALL_SIZE_ACTIONS: &[&str] = &[
        "yard::GrowPaneWidth",
        "yard::ShrinkPaneWidth",
        "yard::GrowPaneHeight",
        "yard::ShrinkPaneHeight",
        "yard::ResetPaneSizes",
    ];

    // No focused node.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (ext, _cards) = setup_nested(&mut app, &file);
        let window = open_window(&mut app, size(px(900.), px(600.)));
        save_baseline_file(window, &mut app, &ext, &file, "left");
        assert_eq!(focused(window, &mut app), None);

        let before = Baseline::capture(window, &mut app, &file);
        for &action in ALL_SIZE_ACTIONS {
            dispatch_action(window, &mut app, action);
            before.assert_unchanged(&mut app, &format!("unfocused {action}"));
        }
    }

    // Zoomed.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (ext, _cards) = setup_nested(&mut app, &file);
        let window = open_window(&mut app, size(px(900.), px(600.)));
        focus_card(window, &mut app, "top");
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| ext.set_zoomed(window, cx, "col"))
            .unwrap();
        draw(window, &mut app);
        save_baseline_file(window, &mut app, &ext, &file, "left");

        let before = Baseline::capture(window, &mut app, &file);
        for &action in ALL_SIZE_ACTIONS {
            dispatch_action(window, &mut app, action);
            before.assert_unchanged(&mut app, &format!("zoomed {action}"));
        }
    }

    // Under an open page.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (ext, _cards) = setup_nested(&mut app, &file);
        let window = open_window(&mut app, size(px(900.), px(600.)));
        save_baseline_file(window, &mut app, &ext, &file, "left");
        focus_card(window, &mut app, "top");
        open_page(window, &mut app, &ext, "p1");

        let before = Baseline::capture(window, &mut app, &file);
        for &action in ALL_SIZE_ACTIONS {
            dispatch_action(window, &mut app, action);
            before.assert_unchanged(&mut app, &format!("under page {action}"));
        }
    }
}

#[gpui::test]
fn resized_and_reset_sizes_survive_restart(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");

    let (after_resize_tree, after_resize_w, after_resize_h) = {
        let mut app = cx.new_app();
        let (_ext, _cards) = setup_nested(&mut app, &file);
        let window = open_window(&mut app, size(px(900.), px(600.)));
        focus_card(window, &mut app, "top");
        dispatch_action(window, &mut app, "yard::GrowPaneWidth");
        dispatch_action(window, &mut app, "yard::GrowPaneHeight");
        flush_saves(&mut app);
        (
            snapshot(window, &mut app),
            node_bounds(window, &mut app, "col").unwrap().size.width,
            node_bounds(window, &mut app, "top").unwrap().size.height,
        )
    };

    {
        let mut restart = cx.new_app();
        let (_ext, _cards) = setup_nested(&mut restart, &file);
        let window = open_window(&mut restart, size(px(900.), px(600.)));
        assert_eq!(snapshot(window, &mut restart), after_resize_tree);
        assert_near(
            node_bounds(window, &mut restart, "col").unwrap().size.width,
            after_resize_w,
            0.5,
            "col width after restart",
        );
        assert_near(
            node_bounds(window, &mut restart, "top")
                .unwrap()
                .size
                .height,
            after_resize_h,
            0.5,
            "top height after restart",
        );

        focus_card(window, &mut restart, "top");
        dispatch_action(window, &mut restart, "yard::ResetPaneSizes");
        flush_saves(&mut restart);
    }

    let mut restart2 = cx.new_app();
    let (_ext, _cards) = setup_nested(&mut restart2, &file);
    let window = open_window(&mut restart2, size(px(900.), px(600.)));
    assert_near(
        node_bounds(window, &mut restart2, "left")
            .unwrap()
            .size
            .width,
        node_bounds(window, &mut restart2, "col")
            .unwrap()
            .size
            .width,
        0.5,
        "row stays equal after reset restart",
    );
    assert_near(
        node_bounds(window, &mut restart2, "top")
            .unwrap()
            .size
            .height,
        node_bounds(window, &mut restart2, "bottom")
            .unwrap()
            .size
            .height,
        0.5,
        "col stays equal after reset restart",
    );
}

#[gpui::test]
fn default_resize_keys_match_table_and_act(cx: &mut TestAppContext) {
    assert_action_bindings(
        cx,
        &[
            ("yard::GrowPaneWidth", &["ctrl-alt-="]),
            ("yard::ShrinkPaneWidth", &["ctrl-alt--"]),
            ("yard::GrowPaneHeight", &["ctrl-alt-+"]),
            ("yard::ShrinkPaneHeight", &["ctrl-alt-_"]),
            ("yard::ResetPaneSizes", &["ctrl-alt-0"]),
        ],
    );

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (_ext, _cards) = setup_nested(&mut app, &file);
    let window = open_window(&mut app, size(px(900.), px(600.)));
    let col_w = node_bounds(window, &mut app, "col").unwrap().size.width;
    let top_h = node_bounds(window, &mut app, "top").unwrap().size.height;

    focus_card(window, &mut app, "top");

    press_keys(window, &mut app, "ctrl-alt-=");
    assert_near(
        node_bounds(window, &mut app, "col").unwrap().size.width,
        col_w + px(32.),
        0.5,
        "ctrl-alt-= grows width",
    );

    press_keys(window, &mut app, "ctrl-alt--");
    assert_near(
        node_bounds(window, &mut app, "col").unwrap().size.width,
        col_w,
        0.5,
        "ctrl-alt-- shrinks width",
    );

    press_keys(window, &mut app, "ctrl-alt-+");
    assert_near(
        node_bounds(window, &mut app, "top").unwrap().size.height,
        top_h + px(32.),
        0.5,
        "ctrl-alt-+ grows height",
    );

    press_keys(window, &mut app, "ctrl-alt-_");
    assert_near(
        node_bounds(window, &mut app, "top").unwrap().size.height,
        top_h,
        0.5,
        "ctrl-alt-_ shrinks height",
    );

    press_keys(window, &mut app, "ctrl-alt-=");
    press_keys(window, &mut app, "ctrl-alt-0");
    assert_near(
        node_bounds(window, &mut app, "col").unwrap().size.width,
        col_w,
        0.5,
        "ctrl-alt-0 resets sizes",
    );
}
