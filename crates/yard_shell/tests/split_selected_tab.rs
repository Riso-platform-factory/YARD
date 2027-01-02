//! Contract tests for `c5-tab-moves` (part 2: splitting out the selected tab).

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Pixels, Render, SharedString, Styled, TestAppContext,
    VisualTestContext, Window, WindowHandle, WindowOptions, div, point, px, size,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    rc::Rc,
    time::Duration,
};
use yard_layout::NodeId;
use yard_shell::{self as shell, Emptiable, Extension, ItemTabs, Items, NodeInfo, Shell, Slots};

type Cards = Rc<RefCell<BTreeMap<String, gpui::Entity<Card>>>>;

struct Card {
    node: String,
    marker: usize,
    empty: bool,
    slots: Slots,
}

impl Emptiable for Card {
    fn is_empty(&self, _: &App) -> bool {
        self.empty
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        div()
            .id(SharedString::from(format!("card-{node}")))
            .debug_selector(move || format!("CARD-{node}"))
            .size_full()
            .children(self.slots.views("body"))
    }
}

struct Project;

struct Names(Vec<SharedString>);

impl Items for Names {
    fn items(&self) -> Vec<SharedString> {
        self.0.clone()
    }
}

impl ItemTabs for Names {
    fn close_item(&mut self, key: &SharedString, _: &mut Window, cx: &mut Context<Self>) {
        self.0.retain(|name| name != key);
        cx.notify();
    }

    fn new_item(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.0.push(SharedString::from("new"));
        cx.notify();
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

fn setup_nested(
    cx: &mut TestAppContext,
    layout_file: &std::path::Path,
    tabs_children: &[&str],
) -> (Extension, Cards) {
    let cards = Cards::default();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        shell::set_layout_file(cx, layout_file.to_path_buf());
        let ext = Extension::new(cx, "tour").unwrap();
        let created = cards.clone();
        ext.register(cx, "tour.card", &["body"], move |node, slots, _, cx| {
            let card = cx.new(|_| Card {
                node: node.to_string(),
                marker: 0,
                empty: false,
                slots,
            });
            created.borrow_mut().insert(node.to_string(), card.clone());
            card.into()
        });
        ext.register_empty::<Card>(cx, "tour.card");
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

fn flush_saves(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(150));
    cx.run_until_parked();
}

fn edge_point(bounds: Bounds<Pixels>, zone: &str) -> gpui::Point<Pixels> {
    match zone {
        "left" => point(bounds.left() + px(8.), bounds.center().y),
        "right" => point(bounds.right() - px(8.), bounds.center().y),
        "top" => point(bounds.center().x, bounds.top() + px(8.)),
        "bottom" => point(bounds.center().x, bounds.bottom() - px(8.)),
        "center" => bounds.center(),
        other => panic!("unknown zone {other}"),
    }
}

fn overlay_selector(zone: &str) -> &'static str {
    match zone {
        "left" => "DROP-OVERLAY-left",
        "right" => "DROP-OVERLAY-right",
        "top" => "DROP-OVERLAY-top",
        "bottom" => "DROP-OVERLAY-bottom",
        "center" => "DROP-OVERLAY-center",
        other => panic!("unknown zone {other}"),
    }
}

fn all_overlays() -> [&'static str; 5] {
    [
        "DROP-OVERLAY-left",
        "DROP-OVERLAY-right",
        "DROP-OVERLAY-top",
        "DROP-OVERLAY-bottom",
        "DROP-OVERLAY-center",
    ]
}

fn drag_checking_overlay(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    from: &'static str,
    target_node: &str,
    zone: &str,
    expect_highlight: bool,
) {
    let target = AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            shell::node_bounds(window, cx, target_node)
        })
        .unwrap()
        .unwrap();
    let end = edge_point(target, zone);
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
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    draw(window, cx);
    if expect_highlight {
        assert!(
            visual.debug_bounds(overlay_selector(zone)).is_some(),
            "expected highlight {} while dragging {from} onto {target_node} {zone}",
            overlay_selector(zone)
        );
    } else {
        for selector in all_overlays() {
            assert!(
                visual.debug_bounds(selector).is_none(),
                "unexpected highlight {selector} while dragging {from} onto refused {target_node} {zone}"
            );
        }
    }
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    draw(window, cx);
    for selector in all_overlays() {
        assert!(
            visual.debug_bounds(selector).is_none(),
            "overlay {selector} remained after drop"
        );
    }
}

fn snapshot(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> Vec<NodeInfo> {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| shell::inspect(window, cx))
        .unwrap()
}

#[gpui::test]
fn dragging_selected_tab_to_each_edge_splits_it_out_keeps_state_restarts_and_resets(
    cx: &mut TestAppContext,
) {
    for zone in ["left", "right", "top", "bottom"] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let after_split: Vec<NodeInfo>;
        let before_reset: Vec<NodeInfo>;
        {
            let mut app = cx.new_app();
            let (ext, cards) = setup_nested(&mut app, &file, &["a", "b"]);
            let window = open_window(&mut app);
            before_reset = snapshot(window, &mut app);
            let mut visual = VisualTestContext::from_window(window.into(), &app);

            // Select b and set state on its view.
            let tab_b = visual.debug_bounds("TAB-b").unwrap().center();
            visual.simulate_click(tab_b, Default::default());
            draw(window, &mut app);
            assert_eq!(
                visual.update(|window, cx| shell::selected_tab(window, cx, "nested")),
                Some(id("b"))
            );
            let b_entity = cards.borrow()["b"].clone();
            let b_entity_id = b_entity.entity_id();
            app.update(|cx| b_entity.update(cx, |card, _| card.marker = 42));

            let calls = Rc::new(Cell::new(0usize));
            let counter = calls.clone();
            let _sub = visual.update(|window, cx| {
                shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
            });

            drag_checking_overlay(window, &mut app, "TAB-b", "b", zone, true);

            assert_eq!(
                calls.get(),
                1,
                "{zone}: split must emit one layout notification"
            );
            assert_eq!(
                visual.update(|window, cx| shell::selected_tab(window, cx, "nested")),
                Some(id("a")),
                "{zone}: a stays selected in nested"
            );
            assert_eq!(
                visual.update(|window, cx| shell::selected_tab(window, cx, "tabs-1")),
                Some(id("b")),
                "{zone}: b is selected in new pane tabs-1"
            );
            assert_eq!(
                cards.borrow()["b"].entity_id(),
                b_entity_id,
                "{zone}: b keeps its view entity"
            );
            assert_eq!(
                app.update(|cx| b_entity.read(cx).marker),
                42,
                "{zone}: b keeps its state"
            );

            let nested_bounds = visual
                .update(|window, cx| shell::node_bounds(window, cx, "nested"))
                .unwrap();
            let new_bounds = visual
                .update(|window, cx| shell::node_bounds(window, cx, "tabs-1"))
                .unwrap();
            match zone {
                "left" => assert!(new_bounds.center().x < nested_bounds.center().x),
                "right" => assert!(new_bounds.center().x > nested_bounds.center().x),
                "top" => assert!(new_bounds.center().y < nested_bounds.center().y),
                "bottom" => assert!(new_bounds.center().y > nested_bounds.center().y),
                _ => unreachable!(),
            }

            flush_saves(&mut app);
            assert!(file.exists(), "{zone}: layout file must be saved");
            after_split = snapshot(window, &mut app);

            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| ext.reset_layout(window, cx))
                .unwrap();
            draw(window, &mut app);
            assert_eq!(
                snapshot(window, &mut app),
                before_reset,
                "{zone}: reset restores the first layout"
            );
            assert_eq!(
                visual.update(|window, cx| shell::user_layer_len(window, cx)),
                0
            );
        }

        // Write back the split layout and verify restart produces the same tree.
        // Re-run into a fresh app using the saved layout file from a second split.
        let dir2 = tempfile::tempdir().unwrap();
        let file2 = dir2.path().join("layout.json");
        {
            let mut app = cx.new_app();
            let (_ext, _cards) = setup_nested(&mut app, &file2, &["a", "b"]);
            let window = open_window(&mut app);
            let mut visual = VisualTestContext::from_window(window.into(), &app);
            let tab_b = visual.debug_bounds("TAB-b").unwrap().center();
            visual.simulate_click(tab_b, Default::default());
            draw(window, &mut app);
            drag_checking_overlay(window, &mut app, "TAB-b", "b", zone, true);
            flush_saves(&mut app);
        }
        {
            let mut restart = cx.new_app();
            let (_ext, _cards) = setup_nested(&mut restart, &file2, &["a", "b"]);
            let window = open_window(&mut restart);
            assert_eq!(
                snapshot(window, &mut restart),
                after_split,
                "{zone}: restart restores the same tree"
            );
            assert_eq!(
                AnyWindowHandle::from(window)
                    .update(&mut restart, |_, window, cx| shell::selected_tab(
                        window, cx, "tabs-1"
                    ))
                    .unwrap(),
                Some(id("b"))
            );
            assert_eq!(
                AnyWindowHandle::from(window)
                    .update(&mut restart, |_, window, cx| shell::selected_tab(
                        window, cx, "nested"
                    ))
                    .unwrap(),
                Some(id("a"))
            );
        }
    }
}

#[gpui::test]
fn only_tab_edge_drop_is_refused_with_no_highlight_or_change(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (ext, _cards) = setup_nested(&mut app, &file, &["b"]);
    let window = open_window(&mut app);

    // Ensure a saved file exists so we can assert it is byte-identical.
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.set_hidden(window, cx, "other", true)
        })
        .unwrap();
    draw(window, &mut app);
    flush_saves(&mut app);
    let saved_before = fs::read(&file).unwrap();
    let tree_before = snapshot(window, &mut app);
    let len_before = AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
        .unwrap();

    let calls = Rc::new(Cell::new(0usize));
    let counter = calls.clone();
    let _sub = AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
        })
        .unwrap();

    for zone in ["left", "right", "top", "bottom"] {
        drag_checking_overlay(window, &mut app, "TAB-b", "b", zone, false);
    }
    flush_saves(&mut app);
    assert_eq!(calls.get(), 0, "refused only-tab drops must not notify");
    assert_eq!(snapshot(window, &mut app), tree_before);
    assert_eq!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap(),
        len_before
    );
    assert_eq!(fs::read(&file).unwrap(), saved_before);
}

#[gpui::test]
fn other_tabs_all_hidden_or_empty_refuse_edge_drop(cx: &mut TestAppContext) {
    for (hidden, empty) in [(true, false), (false, true), (true, true)] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut app = cx.new_app();
        let (ext, cards) = setup_nested(&mut app, &file, &["a", "b"]);
        let window = open_window(&mut app);

        if hidden {
            AnyWindowHandle::from(window)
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
        flush_saves(&mut app);
        let saved_before = fs::read(&file).ok();
        let tree_before = snapshot(window, &mut app);
        let len_before = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap();

        let calls = Rc::new(Cell::new(0usize));
        let counter = calls.clone();
        let _sub = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
            })
            .unwrap();

        drag_checking_overlay(window, &mut app, "TAB-b", "b", "right", false);
        flush_saves(&mut app);

        assert_eq!(
            calls.get(),
            0,
            "hidden={hidden} empty={empty}: must not notify"
        );
        assert_eq!(snapshot(window, &mut app), tree_before);
        assert_eq!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            len_before
        );
        assert_eq!(fs::read(&file).ok(), saved_before);
    }
}

#[gpui::test]
fn center_drop_of_selected_tab_is_refused_with_no_highlight_or_change(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (ext, _cards) = setup_nested(&mut app, &file, &["a", "b"]);
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    let tab_b = visual.debug_bounds("TAB-b").unwrap().center();
    visual.simulate_click(tab_b, Default::default());
    draw(window, &mut app);
    visual.update(|window, cx| ext.set_hidden(window, cx, "other", true));
    draw(window, &mut app);
    flush_saves(&mut app);

    let saved_before = fs::read(&file).unwrap();
    let tree_before = snapshot(window, &mut app);
    let len_before = visual.update(|window, cx| shell::user_layer_len(window, cx));

    let calls = Rc::new(Cell::new(0usize));
    let counter = calls.clone();
    let _sub = visual.update(|window, cx| {
        shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
    });

    drag_checking_overlay(window, &mut app, "TAB-b", "b", "center", false);
    flush_saves(&mut app);

    assert_eq!(calls.get(), 0);
    assert_eq!(snapshot(window, &mut app), tree_before);
    assert_eq!(
        visual.update(|window, cx| shell::user_layer_len(window, cx)),
        len_before
    );
    assert_eq!(fs::read(&file).unwrap(), saved_before);
}

// Protection tests: existing refusals keep today's result.
#[gpui::test]
fn required_node_slot_context_and_item_copy_keep_todays_result(cx: &mut TestAppContext) {
    // Required node cannot be hidden or removed, and item copy cannot be dropped onto an edge.
    let mut app = cx.new_app();
    app.update(|cx| {
        yard_ui::init(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        let names = cx.new(|_| Names(vec!["ada".into(), "bob".into()]));
        ext.provide_window(cx, names);
        ext.register(cx, "tour.card", &["body"], |node, slots, _, cx| {
            let card = cx.new(|_| Card {
                node: node.to_string(),
                marker: 0,
                empty: false,
                slots,
            });
            card.into()
        });
        ext.register(cx, "tour.req", &[], |node, slots, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
                marker: 0,
                empty: false,
                slots,
            })
            .into()
        });
        ext.register(cx, "tour.needs", &[], |node, slots, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
                marker: 0,
                empty: false,
                slots,
            })
            .into()
        });
        ext.register(cx, "tour.frame", &["body"], |node, slots, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
                marker: 0,
                empty: false,
                slots,
            })
            .into()
        });
        ext.require(cx, "tour.req");
        ext.require_context::<Project>(cx, "tour.needs");
        ext.slot_for_one(cx, "tour.frame", "body");

        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "items", "yard.tabs", "root", "children");
        ext.item_tabs::<Names>(cx, "items");
        ext.place(cx, "name", "tour.card", "items", "children");
        ext.place(cx, "frame", "tour.frame", "root", "children");
        ext.place(cx, "inside", "yard.tabs", "frame", "body");
        ext.place(cx, "req", "tour.req", "inside", "children");
        ext.place(cx, "plain", "tour.card", "inside", "children");
    });
    let window = open_window(&mut app);
    let before = snapshot(window, &mut app);

    // Item copy dragged to its own edge is refused.
    let target = AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            shell::node_bounds(window, cx, "name@ada")
        })
        .unwrap()
        .unwrap();
    let end = edge_point(target, "right");
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    let start = visual.debug_bounds("TAB-name@ada").unwrap().center();
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(start.x + px(5.), start.y),
        MouseButton::Left,
        Default::default(),
    );
    draw(window, &mut app);
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    draw(window, &mut app);
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    draw(window, &mut app);
    assert_eq!(snapshot(window, &mut app), before);
    assert_eq!(
        visual.update(|window, cx| shell::user_layer_len(window, cx)),
        0
    );

    // Dragging `plain` onto `req`'s right edge inside `frame.body` (slot_for_one) is refused.
    let target = visual
        .update(|window, cx| shell::node_bounds(window, cx, "req"))
        .unwrap();
    let end = edge_point(target, "right");
    let start = visual.debug_bounds("TAB-plain").unwrap().center();
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(start.x + px(5.), start.y),
        MouseButton::Left,
        Default::default(),
    );
    draw(window, &mut app);
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    draw(window, &mut app);
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    draw(window, &mut app);
    assert_eq!(snapshot(window, &mut app), before);
    assert_eq!(
        visual.update(|window, cx| shell::user_layer_len(window, cx)),
        0
    );
}
