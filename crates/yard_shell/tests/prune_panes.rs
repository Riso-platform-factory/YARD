//! Contract tests for `c5-tab-moves` (part 3: pruning generated panes).

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, EntityId, FocusHandle, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, Pixels, Render, SharedString, Styled, TestAppContext,
    VisualTestContext, Window, WindowHandle, WindowOptions, div, point, px, size,
};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    rc::Rc,
    time::Duration,
};
use yard_layout::NodeId;
use yard_shell::{self as shell, Emptiable, Extension, NodeInfo, Shell};

type Cards = Rc<RefCell<BTreeMap<String, gpui::Entity<Card>>>>;

struct Card {
    node: String,
    marker: usize,
    empty: bool,
    focus: FocusHandle,
    keys: Vec<String>,
}

impl Emptiable for Card {
    fn is_empty(&self, _: &App) -> bool {
        self.empty
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        div()
            .id(SharedString::from(format!("card-{node}")))
            .debug_selector(move || format!("CARD-{node}"))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|card, event: &KeyDownEvent, _, _| {
                card.keys.push(event.keystroke.key.clone());
            }))
            .size_full()
    }
}

fn id(value: &str) -> NodeId {
    NodeId::parse(value).unwrap()
}

fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    cx.run_until_parked();
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let open = cx.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    cx.simulate_window_resize(window.into(), size(px(1200.), px(800.)));
    draw(window, cx);
    window
}

fn setup_two_tabs(cx: &mut TestAppContext, layout_file: &std::path::Path) -> (Extension, Cards) {
    let cards = Cards::default();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        shell::set_layout_file(cx, layout_file.to_path_buf());
        let ext = Extension::new(cx, "tour").unwrap();
        let created = cards.clone();
        ext.register(cx, "tour.card", &[], move |node, _, _, cx| {
            let focus = cx.focus_handle().tab_stop(true);
            let card = cx.new(|_| Card {
                node: node.to_string(),
                marker: 0,
                empty: false,
                focus,
                keys: Vec::new(),
            });
            created.borrow_mut().insert(node.to_string(), card.clone());
            card.into()
        });
        ext.register_empty::<Card>(cx, "tour.card");
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "left", "yard.tabs", "root", "children");
        ext.place(cx, "right", "yard.tabs", "root", "children");
        ext.place(cx, "a", "tour.card", "left", "children");
        ext.place(cx, "b", "tour.card", "left", "children");
        ext.place(cx, "c", "tour.card", "right", "children");
        ext.place(cx, "d", "tour.card", "right", "children");
        ext
    });
    (ext, cards)
}

fn flush_saves(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(150));
    cx.run_until_parked();
}

fn snapshot(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> Vec<NodeInfo> {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| shell::inspect(window, cx))
        .unwrap()
}

fn view_ids(cards: &Cards) -> BTreeMap<String, EntityId> {
    cards
        .borrow()
        .iter()
        .map(|(node, entity)| (node.clone(), entity.entity_id()))
        .collect()
}

fn drag_to_point(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    from: &'static str,
    to: gpui::Point<Pixels>,
) {
    let mut visual = VisualTestContext::from_window(window.into(), &*cx);
    let start = visual.debug_bounds(from).unwrap().center();
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(start.x + px(5.), start.y),
        MouseButton::Left,
        Default::default(),
    );
    draw(window, cx);
    visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
    draw(window, cx);
    visual.simulate_mouse_up(to, MouseButton::Left, Default::default());
    draw(window, cx);
}

fn drag_divider(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    from: gpui::Point<Pixels>,
    to: gpui::Point<Pixels>,
) {
    let mut visual = VisualTestContext::from_window(window.into(), &*cx);
    visual.simulate_mouse_move(from, None, Default::default());
    visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(to, MouseButton::Left, Default::default());
    draw(window, cx);
}

fn click_close_tab(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    tab_selector: &'static str,
    close_selector: &'static str,
) {
    let mut visual = VisualTestContext::from_window(window.into(), &*cx);
    let tab = visual.debug_bounds(tab_selector).unwrap().center();
    visual.simulate_mouse_move(tab, None, Default::default());
    draw(window, cx);
    let close = visual.debug_bounds(close_selector).unwrap().center();
    visual.simulate_click(close, Default::default());
    draw(window, cx);
}

fn split_b_onto_right_edge(window: WindowHandle<Shell>, cx: &mut TestAppContext, zone: &str) {
    let right = AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| shell::node_bounds(window, cx, "right"))
        .unwrap()
        .unwrap();
    let target = match zone {
        "bottom" => point(right.center().x, right.bottom() - px(8.)),
        "right" => point(right.right() - px(8.), right.center().y),
        other => panic!("unsupported zone {other}"),
    };
    drag_to_point(window, cx, "TAB-b", target);
    assert!(
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| shell::node_bounds(
                window, cx, "split-1"
            ))
            .unwrap()
            .is_some()
    );
    assert!(
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| shell::node_bounds(window, cx, "tabs-1"))
            .unwrap()
            .is_some()
    );
}

fn assert_bounds_near(actual: Bounds<Pixels>, expected: Bounds<Pixels>, label: &str) {
    let tol = 1.0_f32;
    assert!(
        (f32::from(actual.origin.x - expected.origin.x)).abs() <= tol
            && (f32::from(actual.origin.y - expected.origin.y)).abs() <= tol
            && (f32::from(actual.size.width - expected.size.width)).abs() <= tol
            && (f32::from(actual.size.height - expected.size.height)).abs() <= tol,
        "{label}: actual={actual:?} expected={expected:?}"
    );
}

#[gpui::test]
fn split_tab_out_and_drag_back_restores_first_tree_views_and_selection(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let first_tree: Vec<NodeInfo>;
    {
        let mut app = cx.new_app();
        let (_ext, cards) = setup_two_tabs(&mut app, &file);
        let window = open_window(&mut app);

        first_tree = snapshot(window, &mut app);
        let first_views = view_ids(&cards);
        let first_left = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::selected_tab(window, cx, "left")
            })
            .unwrap();
        let first_right = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::selected_tab(window, cx, "right")
            })
            .unwrap();
        let b_entity = cards.borrow()["b"].clone();
        app.update(|cx| b_entity.update(cx, |card, _| card.marker = 99));

        split_b_onto_right_edge(window, &mut app, "bottom");

        // Drag b back onto the end of left's tab bar (restoring index 1 after a).
        let bar_end = {
            let mut visual = VisualTestContext::from_window(window.into(), &app);
            let bar = visual.debug_bounds("TABBAR-left").unwrap();
            point(bar.right() - px(10.), bar.center().y)
        };
        drag_to_point(window, &mut app, "TAB-b", bar_end);

        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::node_bounds(
                    window, cx, "tabs-1"
                ))
                .unwrap()
                .is_none()
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::node_bounds(
                    window, cx, "split-1"
                ))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            snapshot(window, &mut app),
            first_tree,
            "tree (ids, order, props, hidden, origin) must equal the first"
        );
        assert_eq!(
            view_ids(&cards),
            first_views,
            "all views must keep identity"
        );
        assert_eq!(app.update(|cx| b_entity.read(cx).marker), 99);
        assert_eq!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::selected_tab(
                    window, cx, "left"
                ))
                .unwrap(),
            first_left
        );
        assert_eq!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::selected_tab(
                    window, cx, "right"
                ))
                .unwrap(),
            first_right
        );
        flush_saves(&mut app);
    }

    // Restart from saved layout.json: must also match the first tree.
    {
        let mut restart = cx.new_app();
        let (_ext, _cards) = setup_two_tabs(&mut restart, &file);
        let window = open_window(&mut restart);
        assert_eq!(
            snapshot(window, &mut restart),
            first_tree,
            "restarted tree must equal the first"
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut restart, |_, window, cx| shell::node_bounds(
                    window, cx, "tabs-1"
                ))
                .unwrap()
                .is_none()
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut restart, |_, window, cx| shell::node_bounds(
                    window, cx, "split-1"
                ))
                .unwrap()
                .is_none()
        );
    }
}

#[gpui::test]
fn closing_last_tab_of_made_pane_collapses_split_and_preserves_size(cx: &mut TestAppContext) {
    // 1. Default shares.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (_ext, _cards) = setup_two_tabs(&mut app, &file);
        let window = open_window(&mut app);
        let right_before = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_bounds(window, cx, "right")
            })
            .unwrap()
            .unwrap();

        split_b_onto_right_edge(window, &mut app, "bottom");
        let split_bounds = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_bounds(window, cx, "split-1")
            })
            .unwrap()
            .unwrap();
        assert_bounds_near(split_bounds, right_before, "split-1 takes right's area");

        let calls = Rc::new(Cell::new(0usize));
        let counter = calls.clone();
        let _sub = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
            })
            .unwrap();

        click_close_tab(window, &mut app, "TAB-b", "CLOSE-b");
        assert_eq!(calls.get(), 1, "close + prune must emit one notification");
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::node_bounds(
                    window, cx, "tabs-1"
                ))
                .unwrap()
                .is_none()
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::node_bounds(
                    window, cx, "split-1"
                ))
                .unwrap()
                .is_none()
        );
        assert_bounds_near(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    shell::node_bounds(window, cx, "right")
                })
                .unwrap()
                .unwrap(),
            right_before,
            "right takes back split-1's full bounds",
        );
    }

    // 2. With the made split row resized before closing b.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (_ext, _cards) = setup_two_tabs(&mut app, &file);
        let window = open_window(&mut app);
        let right_before = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_bounds(window, cx, "right")
            })
            .unwrap()
            .unwrap();

        split_b_onto_right_edge(window, &mut app, "right");
        let right_mid = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_bounds(window, cx, "right")
            })
            .unwrap()
            .unwrap();
        let divider_x = right_mid.right();
        drag_divider(
            window,
            &mut app,
            point(divider_x, right_mid.center().y),
            point(divider_x + px(100.), right_mid.center().y),
        );
        let right_resized = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_bounds(window, cx, "right")
            })
            .unwrap()
            .unwrap();
        assert!(
            right_resized.size.width > right_mid.size.width + px(50.),
            "split row divider drag took effect"
        );

        click_close_tab(window, &mut app, "TAB-b", "CLOSE-b");
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::node_bounds(
                    window, cx, "tabs-1"
                ))
                .unwrap()
                .is_none()
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::node_bounds(
                    window, cx, "split-1"
                ))
                .unwrap()
                .is_none()
        );
        assert_bounds_near(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    shell::node_bounds(window, cx, "right")
                })
                .unwrap()
                .unwrap(),
            right_before,
            "right takes the full area split-1 had",
        );
    }

    // 3. With the parent split resized before closing b.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (_ext, _cards) = setup_two_tabs(&mut app, &file);
        let window = open_window(&mut app);

        let left_initial = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_bounds(window, cx, "left")
            })
            .unwrap()
            .unwrap();
        drag_divider(
            window,
            &mut app,
            point(left_initial.right(), left_initial.center().y),
            point(left_initial.right() - px(200.), left_initial.center().y),
        );
        let left_resized = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_bounds(window, cx, "left")
            })
            .unwrap()
            .unwrap();
        let right_resized = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_bounds(window, cx, "right")
            })
            .unwrap()
            .unwrap();
        assert!(
            left_resized.size.width < left_initial.size.width - px(100.),
            "parent split divider drag took effect"
        );

        split_b_onto_right_edge(window, &mut app, "bottom");
        click_close_tab(window, &mut app, "TAB-b", "CLOSE-b");

        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::node_bounds(
                    window, cx, "tabs-1"
                ))
                .unwrap()
                .is_none()
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::node_bounds(
                    window, cx, "split-1"
                ))
                .unwrap()
                .is_none()
        );
        assert_bounds_near(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    shell::node_bounds(window, cx, "left")
                })
                .unwrap()
                .unwrap(),
            left_resized,
            "left keeps its resized width",
        );
        assert_bounds_near(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    shell::node_bounds(window, cx, "right")
                })
                .unwrap()
                .unwrap(),
            right_resized,
            "right keeps the parent split's resized width",
        );
    }
}

#[gpui::test]
fn nested_splits_made_by_two_drops_collapse_in_one_change(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (ext, _cards) = setup_two_tabs(&mut app, &file);
    let window = open_window(&mut app);

    // Add a third tab `e` in `left` so both drops leave another tab in `left`.
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.add(window, cx, "e", "tour.card", "left", "children");
        })
        .unwrap();
    draw(window, &mut app);

    // First drop: split b onto right's bottom edge -> split-1(col: [right, tabs-1(b)]).
    split_b_onto_right_edge(window, &mut app, "bottom");

    // Second drop: split e onto b's right edge -> split-2(row: [tabs-1(b), tabs-2(e)]).
    let b_bounds = AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            shell::node_bounds(window, cx, "b")
        })
        .unwrap()
        .unwrap();
    drag_to_point(
        window,
        &mut app,
        "TAB-e",
        point(b_bounds.right() - px(8.), b_bounds.center().y),
    );
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::node_bounds(
                window, cx, "split-2"
            ))
            .unwrap()
            .is_some()
    );
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::node_bounds(
                window, cx, "tabs-2"
            ))
            .unwrap()
            .is_some()
    );

    let calls = Rc::new(Cell::new(0usize));
    let counter = calls.clone();
    let _sub = AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
        })
        .unwrap();

    // Closing b removes tabs-1 AND collapses split-2 in one change, promoting tabs-2 into split-1.
    click_close_tab(window, &mut app, "TAB-b", "CLOSE-b");
    assert_eq!(calls.get(), 1, "nested collapse must emit one notification");
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::node_bounds(
                window, cx, "tabs-1"
            ))
            .unwrap()
            .is_none()
    );
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::node_bounds(
                window, cx, "split-2"
            ))
            .unwrap()
            .is_none()
    );
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::node_bounds(
                window, cx, "split-1"
            ))
            .unwrap()
            .is_some()
    );
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::node_bounds(
                window, cx, "tabs-2"
            ))
            .unwrap()
            .is_some()
    );
    assert_eq!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::selected_tab(
                window, cx, "tabs-2"
            ))
            .unwrap(),
        Some(id("e"))
    );

    // Closing e removes tabs-2 AND collapses split-1 in one change.
    calls.set(0);
    click_close_tab(window, &mut app, "TAB-e", "CLOSE-e");
    assert_eq!(calls.get(), 1, "outer collapse must emit one notification");
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::node_bounds(
                window, cx, "tabs-2"
            ))
            .unwrap()
            .is_none()
    );
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::node_bounds(
                window, cx, "split-1"
            ))
            .unwrap()
            .is_none()
    );
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::node_bounds(
                window, cx, "right"
            ))
            .unwrap()
            .is_some()
    );
}

#[gpui::test]
fn extensions_empty_container_including_tabs_1_is_not_removed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    app.update(|cx| {
        yard_ui::init(cx);
        shell::set_layout_file(cx, file.clone());
        let ext = Extension::new(cx, "tour").unwrap();
        ext.register(cx, "tour.card", &[], |node, _, _, cx| {
            let focus = cx.focus_handle().tab_stop(true);
            cx.new(|_| Card {
                node: node.to_string(),
                marker: 0,
                empty: false,
                focus,
                keys: Vec::new(),
            })
            .into()
        });
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "left", "yard.tabs", "root", "children");
        ext.place(cx, "tabs-1", "yard.tabs", "root", "children");
        ext.place(cx, "a", "tour.card", "left", "children");
        ext.place(cx, "x", "tour.card", "tabs-1", "children");
    });
    let window = open_window(&mut app);

    click_close_tab(window, &mut app, "TAB-x", "CLOSE-x");
    assert!(
        snapshot(window, &mut app)
            .iter()
            .any(|node| node.id.as_str() == "tabs-1"),
        "extension-declared tabs-1 must stay even after its last tab closes"
    );
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::node_bounds(
                window, cx, "tabs-1"
            ))
            .unwrap()
            .is_some(),
        "extension-declared tabs-1 remains drawn"
    );
}

#[gpui::test]
fn made_pane_with_hidden_or_empty_reporting_node_is_not_removed(cx: &mut TestAppContext) {
    // Hidden sibling stays in tabs-1.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (ext, _cards) = setup_two_tabs(&mut app, &file);
        let window = open_window(&mut app);

        split_b_onto_right_edge(window, &mut app, "bottom");
        let b_center = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_bounds(window, cx, "b")
            })
            .unwrap()
            .unwrap()
            .center();
        drag_to_point(window, &mut app, "TAB-c", b_center);
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.set_hidden(window, cx, "b", true)
            })
            .unwrap();
        draw(window, &mut app);

        click_close_tab(window, &mut app, "TAB-c", "CLOSE-c");
        assert!(
            snapshot(window, &mut app)
                .iter()
                .any(|node| node.id.as_str() == "tabs-1"),
            "made pane holding hidden b must not be removed"
        );
        assert!(
            snapshot(window, &mut app)
                .iter()
                .any(|node| node.id.as_str() == "split-1")
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::is_hidden(window, cx, "b"))
                .unwrap()
        );
    }

    // Empty-reporting sibling stays in tabs-1.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (_ext, cards) = setup_two_tabs(&mut app, &file);
        let window = open_window(&mut app);

        split_b_onto_right_edge(window, &mut app, "bottom");
        let b_center = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_bounds(window, cx, "b")
            })
            .unwrap()
            .unwrap()
            .center();
        drag_to_point(window, &mut app, "TAB-c", b_center);
        let b = cards.borrow()["b"].clone();
        app.update(|cx| {
            b.update(cx, |card, cx| {
                card.empty = true;
                cx.notify();
            });
        });
        draw(window, &mut app);

        click_close_tab(window, &mut app, "TAB-c", "CLOSE-c");
        assert!(
            snapshot(window, &mut app)
                .iter()
                .any(|node| node.id.as_str() == "tabs-1"),
            "made pane holding empty-reporting b must not be removed"
        );
        assert!(
            snapshot(window, &mut app)
                .iter()
                .any(|node| node.id.as_str() == "split-1")
        );
        app.update(|cx| {
            b.update(cx, |card, cx| {
                card.empty = false;
                cx.notify();
            });
        });
        draw(window, &mut app);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::node_bounds(
                    window, cx, "b"
                ))
                .unwrap()
                .is_some()
        );
    }
}

#[gpui::test]
fn extension_remove_of_last_tab_does_not_prune(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (ext, _cards) = setup_two_tabs(&mut app, &file);
    let window = open_window(&mut app);

    split_b_onto_right_edge(window, &mut app, "bottom");
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| ext.remove(window, cx, "b"))
        .unwrap();
    draw(window, &mut app);

    assert!(
        snapshot(window, &mut app)
            .iter()
            .any(|node| node.id.as_str() == "tabs-1"),
        "extension remove must not prune a made pane"
    );
    assert!(
        snapshot(window, &mut app)
            .iter()
            .any(|node| node.id.as_str() == "split-1")
    );
}

#[gpui::test]
fn legacy_saved_user_layer_with_blank_tabs_1_loads_and_keeps_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    fs::write(
        &file,
        json!({
            "version": 1,
            "operations": [
                {
                    "op": "add",
                    "node": "split-1",
                    "component": "yard.column",
                    "extension": "yard",
                    "parent": "root",
                    "slot": "children",
                    "index": 1,
                    "props": { "shares": { "right": 1, "tabs-1": 1 } }
                },
                {
                    "op": "move",
                    "node": "right",
                    "parent": "split-1",
                    "slot": "children"
                },
                {
                    "op": "add",
                    "node": "tabs-1",
                    "component": "yard.tabs",
                    "extension": "yard",
                    "parent": "split-1",
                    "slot": "children"
                },
                {
                    "op": "move",
                    "node": "b",
                    "parent": "tabs-1",
                    "slot": "children"
                },
                {
                    "op": "remove",
                    "node": "b"
                }
            ]
        })
        .to_string(),
    )
    .unwrap();

    let mut app = cx.new_app();
    let (_ext, _cards) = setup_two_tabs(&mut app, &file);
    let window = open_window(&mut app);

    let tree = snapshot(window, &mut app);
    assert!(
        tree.iter().any(|node| node.id.as_str() == "tabs-1"),
        "legacy blank tabs-1 must load and stay: {tree:?}"
    );
    assert!(tree.iter().any(|node| node.id.as_str() == "split-1"));
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::node_bounds(
                window, cx, "tabs-1"
            ))
            .unwrap()
            .is_some()
    );
}

fn assert_parent_split_resized_after_drop(cx: &mut TestAppContext, drag_back: bool) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let left_resized: Bounds<Pixels>;
    let split_resized: Bounds<Pixels>;
    {
        let mut app = cx.new_app();
        let (_ext, _cards) = setup_two_tabs(&mut app, &file);
        let window = open_window(&mut app);
        let left_initial = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_bounds(window, cx, "left")
            })
            .unwrap()
            .unwrap();

        split_b_onto_right_edge(window, &mut app, "bottom");
        let split_initial = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_bounds(window, cx, "split-1")
            })
            .unwrap()
            .unwrap();
        assert_bounds_near(
            split_initial,
            Bounds {
                origin: point(left_initial.right(), left_initial.top()),
                size: split_initial.size,
            },
            "divider sits between left and split-1",
        );

        drag_divider(
            window,
            &mut app,
            point(left_initial.right(), split_initial.center().y),
            point(left_initial.right() - px(200.), split_initial.center().y),
        );
        left_resized = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_bounds(window, cx, "left")
            })
            .unwrap()
            .unwrap();
        split_resized = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_bounds(window, cx, "split-1")
            })
            .unwrap()
            .unwrap();
        assert!(
            left_resized.size.width < left_initial.size.width - px(100.),
            "drag_back={drag_back}: resizing parent split after drop took effect"
        );

        if drag_back {
            let bar_end = {
                let mut visual = VisualTestContext::from_window(window.into(), &app);
                let bar = visual.debug_bounds("TABBAR-left").unwrap();
                point(bar.right() - px(10.), bar.center().y)
            };
            drag_to_point(window, &mut app, "TAB-b", bar_end);
        } else {
            click_close_tab(window, &mut app, "TAB-b", "CLOSE-b");
        }

        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::node_bounds(
                    window, cx, "tabs-1"
                ))
                .unwrap()
                .is_none(),
            "drag_back={drag_back}: tabs-1 removed"
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::node_bounds(
                    window, cx, "split-1"
                ))
                .unwrap()
                .is_none(),
            "drag_back={drag_back}: split-1 collapsed"
        );
        assert_bounds_near(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    shell::node_bounds(window, cx, "left")
                })
                .unwrap()
                .unwrap(),
            left_resized,
            "left keeps its resized bounds after drop",
        );
        assert_bounds_near(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    shell::node_bounds(window, cx, "right")
                })
                .unwrap()
                .unwrap(),
            split_resized,
            "right takes the bounds split-1 had",
        );
        flush_saves(&mut app);
    }

    // Restart from saved layout.json: bounds stay the same.
    {
        let mut restart = cx.new_app();
        let (_ext, _cards) = setup_two_tabs(&mut restart, &file);
        let window = open_window(&mut restart);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut restart, |_, window, cx| shell::node_bounds(
                    window, cx, "tabs-1"
                ))
                .unwrap()
                .is_none(),
            "drag_back={drag_back}: restart keeps tabs-1 gone"
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut restart, |_, window, cx| shell::node_bounds(
                    window, cx, "split-1"
                ))
                .unwrap()
                .is_none(),
            "drag_back={drag_back}: restart keeps split-1 gone"
        );
        assert_bounds_near(
            AnyWindowHandle::from(window)
                .update(&mut restart, |_, window, cx| {
                    shell::node_bounds(window, cx, "left")
                })
                .unwrap()
                .unwrap(),
            left_resized,
            "restart keeps left's resized bounds",
        );
        assert_bounds_near(
            AnyWindowHandle::from(window)
                .update(&mut restart, |_, window, cx| {
                    shell::node_bounds(window, cx, "right")
                })
                .unwrap()
                .unwrap(),
            split_resized,
            "restart keeps right taking split-1's bounds",
        );
    }
}

#[gpui::test]
fn parent_split_resized_after_drop_keeps_bounds_on_close(cx: &mut TestAppContext) {
    assert_parent_split_resized_after_drop(cx, false);
}

#[gpui::test]
fn parent_split_resized_after_drop_keeps_bounds_on_drag_back(cx: &mut TestAppContext) {
    assert_parent_split_resized_after_drop(cx, true);
}

#[gpui::test]
fn focus_stays_with_surviving_view_when_closing_last_tab_of_made_pane(cx: &mut TestAppContext) {
    // Verified today: closing an unselected tab via its close button keeps focus on `c`.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (_ext, cards) = setup_two_tabs(&mut app, &file);
    let window = open_window(&mut app);
    split_b_onto_right_edge(window, &mut app, "bottom");

    let c = cards.borrow()["c"].clone();
    let c_focus = app.update(|cx| c.read(cx).focus.clone());
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| c_focus.focus(window, cx))
        .unwrap();
    draw(window, &mut app);
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, _| c_focus.is_focused(window))
            .unwrap()
    );

    click_close_tab(window, &mut app, "TAB-b", "CLOSE-b");
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::node_bounds(
                window, cx, "tabs-1"
            ))
            .unwrap()
            .is_none()
    );
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::node_bounds(
                window, cx, "split-1"
            ))
            .unwrap()
            .is_none()
    );
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, _| c_focus.is_focused(window))
            .unwrap(),
        "focus must stay on surviving view c after pruning tabs-1 and split-1"
    );
    {
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        visual.simulate_keystrokes("x");
        draw(window, &mut app);
    }
    assert_eq!(
        app.update(|cx| c.read(cx).keys.clone()),
        ["x"],
        "key press must reach surviving focused view c"
    );
}

#[gpui::test]
fn focus_inside_closed_last_tab_moves_to_a_live_node(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (_ext, cards) = setup_two_tabs(&mut app, &file);
    let window = open_window(&mut app);
    split_b_onto_right_edge(window, &mut app, "bottom");

    let b_focus = app.update(|cx| cards.borrow()["b"].read(cx).focus.clone());
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| b_focus.focus(window, cx))
        .unwrap();
    draw(window, &mut app);
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, _| b_focus.is_focused(window))
            .unwrap()
    );

    click_close_tab(window, &mut app, "TAB-b", "CLOSE-b");
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::node_bounds(
                window, cx, "tabs-1"
            ))
            .unwrap()
            .is_none()
    );
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::node_bounds(
                window, cx, "split-1"
            ))
            .unwrap()
            .is_none()
    );
    let focused_after = AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| shell::focused_node(window, cx))
        .unwrap();
    assert!(
        focused_after.is_some(),
        "closing focused last tab b must move focus to a live node, not nothing"
    );
}
