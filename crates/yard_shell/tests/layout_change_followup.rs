//! Checks the single post-change follow-up for operations, splits, named
//! layouts, resets, and refused changes.

use gpui::{
    AnyWindowHandle, AppContext as _, Context, EntityId, IntoElement, MouseButton, ParentElement,
    Render, Styled, TestAppContext, VisualTestContext, Window, WindowHandle, WindowOptions, px,
    size,
};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    path::Path,
    rc::Rc,
    time::Duration,
};
use yard_shell::{self as shell, Extension, Origin, Shell, Slots};

struct Project;

type Cards = Rc<RefCell<BTreeMap<String, gpui::Entity<Card>>>>;

struct Card {
    slots: Slots,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::div().size_full().children(self.slots.views("body"))
    }
}

type TreeSnapshot = Vec<(
    String,
    usize,
    Option<String>,
    String,
    String,
    Value,
    bool,
    Origin,
)>;

fn snapshot(window: &gpui::Window, cx: &gpui::App) -> TreeSnapshot {
    shell::inspect(window, cx)
        .into_iter()
        .map(|node| {
            (
                node.id.to_string(),
                node.depth,
                node.slot.map(|slot| slot.to_string()),
                node.component.to_string(),
                node.extension.to_string(),
                node.props,
                node.hidden,
                node.origin,
            )
        })
        .collect()
}

fn view_ids(cards: &Cards) -> BTreeMap<String, EntityId> {
    cards
        .borrow()
        .iter()
        .map(|(id, entity)| (id.clone(), entity.entity_id()))
        .collect()
}

fn draw(window: WindowHandle<Shell>, app: &mut TestAppContext) {
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    app.run_until_parked();
}

fn open_and_draw(app: &mut TestAppContext) -> WindowHandle<Shell> {
    let open = app.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    app.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    app.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    app.simulate_window_resize(window.into(), size(px(1200.), px(800.)));
    draw(window, app);
    window
}

fn read_ops(path: &Path) -> Value {
    let bytes = fs::read(path).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn flush_saves(app: &mut TestAppContext) {
    app.executor().advance_clock(Duration::from_millis(150));
    app.run_until_parked();
}

fn drag(
    window: WindowHandle<Shell>,
    app: &mut TestAppContext,
    from: &'static str,
    target: &str,
    zone: &str,
) {
    let bounds = window
        .update(app, |_, window, cx| {
            shell::node_bounds(window, cx, target).unwrap()
        })
        .unwrap();
    let end = match zone {
        "top" => gpui::point(bounds.center().x, bounds.top() + px(8.)),
        "right" => gpui::point(bounds.right() - px(8.), bounds.center().y),
        "bottom" => gpui::point(bounds.center().x, bounds.bottom() - px(8.)),
        _ => bounds.center(),
    };
    let mut visual = VisualTestContext::from_window(window.into(), &*app);
    let start = visual.debug_bounds(from).unwrap().center();
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        gpui::point(start.x + px(5.), start.y),
        MouseButton::Left,
        Default::default(),
    );
    draw(window, app);
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    draw(window, app);
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    draw(window, app);
}

fn setup_base(app: &mut TestAppContext, layout_file: &Path) -> (Extension, Cards) {
    let cards = Cards::default();
    let created = cards.clone();
    let ext = app.update(|cx| {
        yard_ui::init(cx);
        shell::set_layout_file(cx, layout_file.to_path_buf());
        let ext = Extension::new(cx, "rules").unwrap();
        for component in [
            "rules.card",
            "rules.provider",
            "rules.needs",
            "rules.frame",
            "rules.req",
        ] {
            let created = created.clone();
            ext.register(cx, component, &["body"], move |node, slots, _, cx| {
                let card = cx.new(|_| Card { slots });
                created.borrow_mut().insert(node.to_string(), card.clone());
                card.into()
            });
        }
        ext.provide::<Project>(cx, "rules.provider", |_, cx| cx.new(|_| Project));
        ext.require_context::<Project>(cx, "rules.needs");
        ext.slot_for_one(cx, "rules.frame", "body");
        ext.require(cx, "rules.req");

        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "provider", "rules.provider", "root", "children");
        ext.place(cx, "left", "yard.tabs", "provider", "body");
        ext.place(cx, "a", "rules.card", "left", "children");
        ext.place(cx, "b", "rules.needs", "left", "children");
        ext.place(cx, "c", "rules.card", "left", "children");
        ext.place(cx, "right", "yard.tabs", "root", "children");
        ext.place(cx, "d", "rules.card", "right", "children");
        ext.place(cx, "req", "rules.req", "root", "children");
        ext.place(cx, "frame", "rules.frame", "root", "children");
        ext.place(cx, "inside", "yard.tabs", "frame", "body");
        ext.place(cx, "e", "rules.card", "inside", "children");
        ext
    });
    (ext, cards)
}

fn focus_node(window: WindowHandle<Shell>, app: &mut TestAppContext, node: &str) {
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            shell::node_focus_handle(window, cx, node)
                .unwrap()
                .focus(window, cx);
        })
        .unwrap();
    draw(window, app);
}

#[gpui::test]
fn operation_notifies_once_saves_once_updates_zoom_and_focus(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (ext, _cards) = setup_base(&mut app, &file);
    let window = open_and_draw(&mut app);

    let calls = Rc::new(Cell::new(0usize));
    let counter = calls.clone();
    let _sub = window
        .update(&mut app, |_, window, cx| {
            shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
        })
        .unwrap();

    // Zoom and focus `a`. Hiding unrelated `d` keeps zoom on `a`.
    window
        .update(&mut app, |_, window, cx| {
            ext.set_zoomed(window, cx, "a");
        })
        .unwrap();
    draw(window, &mut app);
    focus_node(window, &mut app, "a");
    window
        .update(&mut app, |_, window, cx| {
            assert_eq!(shell::zoomed(window, cx).as_deref(), Some("a"));
            ext.set_hidden(window, cx, "d", true);
        })
        .unwrap();
    draw(window, &mut app);
    assert_eq!(calls.get(), 1);
    assert_eq!(
        window
            .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
            .unwrap()
            .as_deref(),
        Some("a")
    );
    flush_saves(&mut app);
    assert_eq!(
        read_ops(&file),
        json!({ "version": 1, "operations": [{ "op": "hide", "node": "d" }] })
    );

    // Hiding zoomed and focused `a` (inside `yard.tabs` `left`) clears zoom and
    // moves focus to the `yard.tabs` container `left` (docs/src/layout.md).
    calls.set(0);
    window
        .update(&mut app, |_, window, cx| {
            ext.set_hidden(window, cx, "a", true)
        })
        .unwrap();
    draw(window, &mut app);
    assert_eq!(calls.get(), 1);
    assert_eq!(
        window
            .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
            .unwrap(),
        None
    );
    let focused = AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| shell::focused_node(window, cx))
        .unwrap();
    assert_eq!(focused.as_ref().map(|id| id.as_str()), Some("left"));
    flush_saves(&mut app);
    assert_eq!(read_ops(&file)["operations"].as_array().unwrap().len(), 2);

    // Inside a `yard.row`, hiding/removing a focused child moves focus to its
    // next shown sibling, else previous shown sibling.
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.add(window, cx, "row", "yard.row", "root", "children");
            ext.add(window, cx, "r1", "rules.card", "row", "children");
            ext.add(window, cx, "r2", "rules.card", "row", "children");
            ext.add(window, cx, "r3", "rules.card", "row", "children");
        })
        .unwrap();
    draw(window, &mut app);
    focus_node(window, &mut app, "r1");
    calls.set(0);
    window
        .update(&mut app, |_, window, cx| {
            ext.set_hidden(window, cx, "r1", true)
        })
        .unwrap();
    draw(window, &mut app);
    assert_eq!(calls.get(), 1);
    let focused = AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| shell::focused_node(window, cx))
        .unwrap();
    assert_eq!(focused.as_ref().map(|id| id.as_str()), Some("r2"));

    calls.set(0);
    window
        .update(&mut app, |_, window, cx| ext.remove(window, cx, "r2"))
        .unwrap();
    draw(window, &mut app);
    assert_eq!(calls.get(), 1);
    let focused = AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| shell::focused_node(window, cx))
        .unwrap();
    assert_eq!(focused.as_ref().map(|id| id.as_str()), Some("r3"));
}

#[gpui::test]
fn split_by_drop_notifies_once_saves_four_ops_and_keeps_zoom_when_shown(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let ext = app.update(|cx| {
        yard_ui::init(cx);
        shell::set_layout_file(cx, file.clone());
        let ext = Extension::new(cx, "rules").unwrap();
        ext.register(cx, "rules.card", &["body"], |_, slots, _, cx| {
            cx.new(|_| Card { slots }).into()
        });
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "main", "yard.row", "root", "children");
        ext.place(cx, "left", "yard.tabs", "main", "children");
        ext.place(cx, "a", "rules.card", "left", "children");
        ext.place(cx, "b", "rules.card", "left", "children");
        ext.place(cx, "target", "rules.card", "main", "children");
        ext.place(cx, "aside", "rules.card", "root", "children");
        ext
    });
    let window = open_and_draw(&mut app);
    window
        .update(&mut app, |_, window, cx| ext.set_zoomed(window, cx, "main"))
        .unwrap();
    draw(window, &mut app);
    assert_eq!(
        window
            .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
            .unwrap()
            .as_deref(),
        Some("main")
    );

    let calls = Rc::new(Cell::new(0usize));
    let counter = calls.clone();
    let _sub = window
        .update(&mut app, |_, window, cx| {
            shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
        })
        .unwrap();

    drag(window, &mut app, "TAB-a", "target", "top");
    assert_eq!(calls.get(), 1);
    assert_eq!(
        window
            .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
            .unwrap()
            .as_deref(),
        Some("main")
    );

    flush_saves(&mut app);
    let saved = read_ops(&file);
    let ops = saved["operations"].as_array().unwrap();
    assert_eq!(ops.len(), 4, "{saved}");
    assert_eq!(ops[0]["op"], "add");
    assert_eq!(ops[0]["node"], "split-1");
    assert_eq!(ops[1]["op"], "move");
    assert_eq!(ops[1]["node"], "target");
    assert_eq!(ops[2]["op"], "add");
    assert_eq!(ops[2]["node"], "tabs-1");
    assert_eq!(ops[3]["op"], "move");
    assert_eq!(ops[3]["node"], "a");
}

#[gpui::test]
fn named_layout_switch_notifies_once_clears_zoom_and_updates_focus(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let default_file = dir.path().join("layout.json");
    let focus_file = dir.path().join("focus.json");
    let mut app = cx.new_app();
    let (ext, _cards) = setup_base(&mut app, &default_file);
    app.update(|cx| {
        let focus_file = focus_file.clone();
        shell::set_named_layout_files(cx, move |name| {
            assert_eq!(name, "rules.focus");
            focus_file.clone()
        });
        ext.named_layout(cx, "rules.focus", |layout| {
            layout.set_hidden("d", true);
            layout.add("extra", "rules.card", "root", "children");
        });
    });
    let window = open_and_draw(&mut app);

    let calls = Rc::new(Cell::new(0usize));
    let counter = calls.clone();
    let _sub = window
        .update(&mut app, |_, window, cx| {
            shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
        })
        .unwrap();

    // Switch while zoomed and focused on `a` (kept visible in `rules.focus`).
    window
        .update(&mut app, |_, window, cx| ext.set_zoomed(window, cx, "a"))
        .unwrap();
    draw(window, &mut app);
    focus_node(window, &mut app, "a");

    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.show_layout(window, cx, "rules.focus");
        })
        .unwrap();
    draw(window, &mut app);
    assert_eq!(calls.get(), 1);
    assert_eq!(
        window
            .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
            .unwrap(),
        None
    );
    let focused = AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| shell::focused_node(window, cx))
        .unwrap();
    assert_eq!(focused.as_ref().map(|id| id.as_str()), Some("a"));
    flush_saves(&mut app);
    assert!(!focus_file.exists(), "clean switch must not write a file");

    // Edit in `rules.focus` writes only `focus.json`.
    calls.set(0);
    window
        .update(&mut app, |_, window, cx| {
            ext.set_hidden(window, cx, "c", true)
        })
        .unwrap();
    draw(window, &mut app);
    assert_eq!(calls.get(), 1);
    flush_saves(&mut app);
    assert!(!default_file.exists());
    assert_eq!(
        read_ops(&focus_file),
        json!({ "version": 1, "operations": [{ "op": "hide", "node": "c" }] })
    );

    // Focus and zoom `extra` (absent in `yard.default`), switch back:
    // zoom clears and focus returns to window (`focused_node` is `None`).
    calls.set(0);
    window
        .update(&mut app, |_, window, cx| {
            ext.set_zoomed(window, cx, "extra")
        })
        .unwrap();
    draw(window, &mut app);
    focus_node(window, &mut app, "extra");
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.show_layout(window, cx, "yard.default");
        })
        .unwrap();
    draw(window, &mut app);
    assert_eq!(calls.get(), 1);
    assert_eq!(
        window
            .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
            .unwrap(),
        None
    );
    let focused = AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| shell::focused_node(window, cx))
        .unwrap();
    assert_eq!(focused, None);
}

#[gpui::test]
fn reset_layout_notifies_once_writes_empty_layer_and_clears_zoom(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (ext, _cards) = setup_base(&mut app, &file);
    let window = open_and_draw(&mut app);

    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.add(window, cx, "extra", "rules.card", "root", "children");
            ext.set_hidden(window, cx, "d", true);
        })
        .unwrap();
    draw(window, &mut app);
    flush_saves(&mut app);
    assert_eq!(read_ops(&file)["operations"].as_array().unwrap().len(), 2);

    window
        .update(&mut app, |_, window, cx| {
            ext.set_zoomed(window, cx, "extra")
        })
        .unwrap();
    draw(window, &mut app);
    focus_node(window, &mut app, "extra");

    let calls = Rc::new(Cell::new(0usize));
    let counter = calls.clone();
    let _sub = window
        .update(&mut app, |_, window, cx| {
            shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
        })
        .unwrap();

    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| ext.reset_layout(window, cx))
        .unwrap();
    draw(window, &mut app);
    assert_eq!(calls.get(), 1);
    window
        .update(&mut app, |_, window, cx| {
            assert_eq!(shell::zoomed(window, cx), None);
            assert_eq!(shell::user_layer_len(window, cx), 0);
        })
        .unwrap();
    flush_saves(&mut app);
    assert_eq!(read_ops(&file), json!({ "version": 1, "operations": [] }));

    // Zoom-only reset clears zoom without notifying layout or writing layout.json.
    calls.set(0);
    window
        .update(&mut app, |_, window, cx| ext.set_zoomed(window, cx, "a"))
        .unwrap();
    draw(window, &mut app);
    let before = fs::read(&file).unwrap();
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| ext.reset_layout(window, cx))
        .unwrap();
    draw(window, &mut app);
    assert_eq!(
        window
            .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
            .unwrap(),
        None
    );
    assert_eq!(calls.get(), 0);
    flush_saves(&mut app);
    assert_eq!(fs::read(&file).unwrap(), before);

    // Clean reset without zoom is a no-op.
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| ext.reset_layout(window, cx))
        .unwrap();
    draw(window, &mut app);
    assert_eq!(calls.get(), 0);
    flush_saves(&mut app);
    assert_eq!(fs::read(&file).unwrap(), before);
}

#[gpui::test]
fn refused_operation_has_no_followup_or_state_change(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (ext, cards) = setup_base(&mut app, &file);
    let window = open_and_draw(&mut app);

    window
        .update(&mut app, |_, window, cx| {
            ext.set_hidden(window, cx, "d", true)
        })
        .unwrap();
    draw(window, &mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    let tab_b = visual.debug_bounds("TAB-b").unwrap().center();
    visual.simulate_click(tab_b, Default::default());
    draw(window, &mut app);
    window
        .update(&mut app, |_, window, cx| ext.set_zoomed(window, cx, "b"))
        .unwrap();
    draw(window, &mut app);
    focus_node(window, &mut app, "b");
    flush_saves(&mut app);

    let before_file = fs::read(&file).unwrap();
    let (before_tree, before_selected, before_bounds, before_focus, before_zoom) = window
        .update(&mut app, |_, window, cx| {
            (
                snapshot(window, cx),
                shell::selected_tab(window, cx, "left"),
                shell::node_bounds(window, cx, "b"),
                shell::focused_node(window, cx),
                shell::zoomed(window, cx),
            )
        })
        .unwrap();
    let before_views = view_ids(&cards);

    let calls = Rc::new(Cell::new(0usize));
    let counter = calls.clone();
    let _sub = window
        .update(&mut app, |_, window, cx| {
            shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
        })
        .unwrap();

    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.remove(window, cx, "req");
            ext.set_hidden(window, cx, "root", true);
            ext.move_node(window, cx, "b", "right", "children", 0);
            ext.add(window, cx, "extra", "rules.card", "frame", "body");
            ext.remove(window, cx, "body");
        })
        .unwrap();
    draw(window, &mut app);
    flush_saves(&mut app);

    assert_eq!(calls.get(), 0);
    assert_eq!(fs::read(&file).unwrap(), before_file);
    assert_eq!(view_ids(&cards), before_views);
    window
        .update(&mut app, |_, window, cx| {
            assert_eq!(shell::user_layer_len(window, cx), 1);
            assert_eq!(snapshot(window, cx), before_tree);
            assert_eq!(shell::selected_tab(window, cx, "left"), before_selected);
            assert_eq!(shell::node_bounds(window, cx, "b"), before_bounds);
            assert_eq!(shell::focused_node(window, cx), before_focus);
            assert_eq!(shell::zoomed(window, cx), before_zoom);
        })
        .unwrap();
}

#[gpui::test]
fn refused_splits_have_no_followup_or_state_change(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (ext, cards) = setup_base(&mut app, &file);
    let window = open_and_draw(&mut app);

    window
        .update(&mut app, |_, window, cx| {
            ext.set_hidden(window, cx, "c", true)
        })
        .unwrap();
    draw(window, &mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    let tab_b = visual.debug_bounds("TAB-b").unwrap().center();
    visual.simulate_click(tab_b, Default::default());
    draw(window, &mut app);
    flush_saves(&mut app);

    let before_file = fs::read(&file).unwrap();
    let (
        before_tree,
        before_left,
        before_inside,
        before_b_bounds,
        before_d_bounds,
        before_focus,
        before_zoom,
    ) = window
        .update(&mut app, |_, window, cx| {
            (
                snapshot(window, cx),
                shell::selected_tab(window, cx, "left"),
                shell::selected_tab(window, cx, "inside"),
                shell::node_bounds(window, cx, "b"),
                shell::node_bounds(window, cx, "d"),
                shell::focused_node(window, cx),
                shell::zoomed(window, cx),
            )
        })
        .unwrap();
    let before_views = view_ids(&cards);

    let calls = Rc::new(Cell::new(0usize));
    let counter = calls.clone();
    let _sub = window
        .update(&mut app, |_, window, cx| {
            shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
        })
        .unwrap();

    // First step refused: `frame.body` is slot_for_one and already holds `inside`.
    drag(window, &mut app, "TAB-a", "e", "bottom");
    // Last step refused: `b` requires `Project`, which `d` does not have.
    drag(window, &mut app, "TAB-b", "d", "top");
    // Drop onto center of own container (edge split is accepted when another shown tab remains).
    drag(window, &mut app, "TAB-b", "b", "center");
    flush_saves(&mut app);

    assert_eq!(calls.get(), 0);
    assert_eq!(fs::read(&file).unwrap(), before_file);
    assert_eq!(view_ids(&cards), before_views);
    window
        .update(&mut app, |_, window, cx| {
            assert_eq!(shell::user_layer_len(window, cx), 1);
            assert_eq!(snapshot(window, cx), before_tree);
            assert_eq!(shell::selected_tab(window, cx, "left"), before_left);
            assert_eq!(shell::selected_tab(window, cx, "inside"), before_inside);
            assert_eq!(shell::node_bounds(window, cx, "b"), before_b_bounds);
            assert_eq!(shell::node_bounds(window, cx, "d"), before_d_bounds);
            assert_eq!(shell::focused_node(window, cx), before_focus);
            assert_eq!(shell::zoomed(window, cx), before_zoom);
        })
        .unwrap();
}
