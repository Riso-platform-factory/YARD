//! Verifies that reusing a node ID starts with clean runtime state, moving a
//! node preserves its runtime state, and a failed factory can retry after the
//! node is removed and added again.

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, EntityId, IntoElement, Render,
    SharedString, Styled, TestAppContext, WeakEntity, Window, WindowHandle, WindowOptions, px,
    size,
};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use yard_shell::{self as shell, Emptiable, Extension, ItemTabs, Items, NodeState, Shell, Titled};
use yard_test::capture_logs;

yard_test::install_before_main!();

struct Tag;

struct Card;

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

struct Expected;

impl Render for Expected {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

impl Titled for Expected {
    fn title(&self, _: &App) -> SharedString {
        "Expected".into()
    }
}

impl Emptiable for Expected {
    fn is_empty(&self, _: &App) -> bool {
        false
    }
}

impl NodeState for Expected {
    fn save_state(&self, _: &App) -> Value {
        json!(null)
    }

    fn restore_state(&mut self, _: Value, _: &mut Window, _: &mut Context<Self>) {}
}

struct TabItems(Vec<SharedString>);

impl Items for TabItems {
    fn items(&self) -> Vec<SharedString> {
        self.0.clone()
    }
}

impl ItemTabs for TabItems {
    fn close_item(&mut self, key: &SharedString, _: &mut Window, cx: &mut Context<Self>) {
        self.0.retain(|item| item != key);
        cx.notify();
    }

    fn new_item(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.0.push("one".into());
        cx.notify();
    }
}

type Created = Rc<RefCell<BTreeMap<String, Vec<EntityId>>>>;
type Models = Rc<RefCell<BTreeMap<String, Vec<WeakEntity<Tag>>>>>;

fn last_view(created: &Created, node: &str) -> EntityId {
    *created.borrow()[node].last().expect("view created")
}

fn last_model(models: &Models, node: &str) -> WeakEntity<Tag> {
    models.borrow()[node].last().expect("model created").clone()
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

fn count_errors(trace: &yard_test::Trace, message: &str) -> usize {
    trace
        .errors()
        .into_iter()
        .filter(|error| error == message)
        .count()
}

fn setup(app: &mut TestAppContext, state_file: &std::path::Path) -> (Extension, Created, Models) {
    let created = Created::default();
    let seen = created.clone();
    let models = Models::default();
    let seen_models = models.clone();
    let ext = app.update(|cx| {
        yard_ui::init(cx);
        shell::set_state_file(cx, state_file.to_path_buf());
        let ext = Extension::new(cx, "reuse").unwrap();
        let seen_card = seen.clone();
        ext.register(cx, "reuse.card", &["body"], move |node, _, _, cx| {
            let entity = cx.new(|_| Card);
            seen_card
                .borrow_mut()
                .entry(node.to_string())
                .or_default()
                .push(entity.entity_id());
            entity.into()
        });
        ext.register(cx, "reuse.wrong", &[], move |node, _, _, cx| {
            let entity = cx.new(|_| Card);
            seen.borrow_mut()
                .entry(node.to_string())
                .or_default()
                .push(entity.entity_id());
            entity.into()
        });
        ext.provide::<Tag>(cx, "reuse.wrong", move |node, cx| {
            let model = cx.new(|_| Tag);
            seen_models
                .borrow_mut()
                .entry(node.to_string())
                .or_default()
                .push(model.downgrade());
            model
        });
        ext.register_title::<Expected>(cx, "reuse.wrong");
        ext.register_empty::<Expected>(cx, "reuse.wrong");
        ext.register_state::<Expected>(cx, "reuse.wrong");
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "left", "yard.tabs", "root", "children");
        ext.place(cx, "right", "yard.tabs", "root", "children");
        ext.place(cx, "keep", "reuse.card", "left", "children");
        ext
    });
    (ext, created, models)
}

fn assert_mismatch_counts(trace: &yard_test::Trace, node: &str, expected: usize) {
    assert_eq!(
        count_errors(
            trace,
            &format!("view of node {node} is not the type that gives its title")
        ),
        expected,
        "title mismatch count for {node}: {:?}",
        trace.errors()
    );
    assert_eq!(
        count_errors(
            trace,
            &format!("view of node {node} is not the type that says whether it is empty")
        ),
        expected,
        "empty mismatch count for {node}: {:?}",
        trace.errors()
    );
    assert_eq!(
        count_errors(
            trace,
            &format!("view of node {node} is not the type that gives its state")
        ),
        expected,
        "state mismatch count for {node}: {:?}",
        trace.errors()
    );
}

#[gpui::test]
fn removed_and_readded_node_by_operation_starts_clean(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let state_file = dir.path().join("state.json");
    capture_logs(|trace| {
        let mut app = cx.new_app();
        let (ext, created, models) = setup(&mut app, &state_file);
        let window = open_and_draw(&mut app);

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.add(window, cx, "x", "reuse.wrong", "right", "children");
            })
            .unwrap();
        draw(window, &mut app);
        let old_view = last_view(&created, "x");
        let old_model = last_model(&models, "x");
        let old_model_id = old_model.entity_id();
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_focus_handle(window, cx, "x")
                    .unwrap()
                    .focus(window, cx);
            })
            .unwrap();
        draw(window, &mut app);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::node_bounds(
                    window, cx, "x"
                ))
                .unwrap()
                .is_some()
        );
        assert_mismatch_counts(trace, "x", 1);

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.remove(window, cx, "x");
                assert!(shell::node_bounds(window, cx, "x").is_none());
                assert!(old_model.upgrade().is_none(), "old model must be dropped");
                assert!(shell::node_focus_handle(window, cx, "x").is_none());
            })
            .unwrap();

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.add(window, cx, "x", "reuse.wrong", "right", "children");
                // Before drawing the new view, no old bounds exist.
                assert!(shell::node_bounds(window, cx, "x").is_none());
            })
            .unwrap();
        assert_ne!(last_view(&created, "x"), old_view);
        assert_ne!(last_model(&models, "x").entity_id(), old_model_id);
        let focused = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::focused_node(window, cx))
            .unwrap();
        assert_ne!(focused.as_ref().map(|id| id.as_str()), Some("x"));

        draw(window, &mut app);
        assert_mismatch_counts(trace, "x", 2);
    });
}

#[gpui::test]
fn removed_and_readded_node_by_reset_starts_clean(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let state_file = dir.path().join("state.json");
    capture_logs(|trace| {
        let mut app = cx.new_app();
        let (ext, created, models) = setup(&mut app, &state_file);
        let window = open_and_draw(&mut app);

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.add(window, cx, "x", "reuse.wrong", "right", "children");
            })
            .unwrap();
        draw(window, &mut app);
        let old_view = last_view(&created, "x");
        let old_model = last_model(&models, "x");
        let old_model_id = old_model.entity_id();
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_focus_handle(window, cx, "x")
                    .unwrap()
                    .focus(window, cx);
            })
            .unwrap();
        draw(window, &mut app);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::node_bounds(
                    window, cx, "x"
                ))
                .unwrap()
                .is_some()
        );
        assert_mismatch_counts(trace, "x", 1);

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.reset_layout(window, cx);
                assert!(shell::node_bounds(window, cx, "x").is_none());
                assert!(old_model.upgrade().is_none(), "old model must be dropped");
                assert!(shell::node_focus_handle(window, cx, "x").is_none());
            })
            .unwrap();

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.add(window, cx, "x", "reuse.wrong", "right", "children");
                assert!(shell::node_bounds(window, cx, "x").is_none());
            })
            .unwrap();
        assert_ne!(last_view(&created, "x"), old_view);
        assert_ne!(last_model(&models, "x").entity_id(), old_model_id);
        let focused = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::focused_node(window, cx))
            .unwrap();
        assert_ne!(focused.as_ref().map(|id| id.as_str()), Some("x"));

        draw(window, &mut app);
        assert_mismatch_counts(trace, "x", 2);
    });
}

#[gpui::test]
fn removed_and_readded_node_by_named_layout_starts_clean(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let state_file = dir.path().join("state.json");
    capture_logs(|trace| {
        let mut app = cx.new_app();
        let (ext, created, models) = setup(&mut app, &state_file);
        app.update(|cx| {
            ext.place(cx, "x", "reuse.wrong", "right", "children");
            ext.named_layout(cx, "reuse.without", |layout| {
                layout.remove("x");
            });
        });
        let window = open_and_draw(&mut app);

        let old_view = last_view(&created, "x");
        let old_model = last_model(&models, "x");
        let old_model_id = old_model.entity_id();
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_focus_handle(window, cx, "x")
                    .unwrap()
                    .focus(window, cx);
            })
            .unwrap();
        draw(window, &mut app);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::node_bounds(
                    window, cx, "x"
                ))
                .unwrap()
                .is_some()
        );
        assert_mismatch_counts(trace, "x", 1);

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.show_layout(window, cx, "reuse.without");
                assert!(shell::node_bounds(window, cx, "x").is_none());
                assert!(old_model.upgrade().is_none(), "old model must be dropped");
                assert!(shell::node_focus_handle(window, cx, "x").is_none());
            })
            .unwrap();

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.show_layout(window, cx, "yard.default");
                assert!(shell::node_bounds(window, cx, "x").is_none());
            })
            .unwrap();
        assert_ne!(last_view(&created, "x"), old_view);
        assert_ne!(last_model(&models, "x").entity_id(), old_model_id);
        let focused = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::focused_node(window, cx))
            .unwrap();
        assert_ne!(focused.as_ref().map(|id| id.as_str()), Some("x"));

        draw(window, &mut app);
        assert_mismatch_counts(trace, "x", 2);
    });
}

#[gpui::test]
fn removed_and_readded_copy_by_closed_item_starts_clean(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let state_file = dir.path().join("state.json");
    capture_logs(|trace| {
        let mut app = cx.new_app();
        let (ext, created, models) = setup(&mut app, &state_file);
        let model: Entity<TabItems> = app.update(|cx| {
            let model = cx.new(|_| TabItems(vec!["one".into()]));
            ext.provide_window(cx, model.clone());
            ext.item_tabs::<TabItems>(cx, "right");
            ext.place(cx, "tpl", "reuse.wrong", "right", "children");
            model
        });
        let window = open_and_draw(&mut app);

        let old_view = last_view(&created, "tpl@one");
        let old_model = last_model(&models, "tpl@one");
        let old_model_id = old_model.entity_id();
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_focus_handle(window, cx, "tpl@one")
                    .unwrap()
                    .focus(window, cx);
            })
            .unwrap();
        draw(window, &mut app);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    shell::node_bounds(window, cx, "tpl@one")
                })
                .unwrap()
                .is_some()
        );
        assert_mismatch_counts(trace, "tpl@one", 1);

        // Close item "one".
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                model.update(cx, |items, cx| items.close_item(&"one".into(), window, cx));
            })
            .unwrap();
        app.run_until_parked();
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                assert!(shell::node_bounds(window, cx, "tpl@one").is_none());
                assert!(old_model.upgrade().is_none(), "old model must be dropped");
                assert!(shell::node_focus_handle(window, cx, "tpl@one").is_none());
            })
            .unwrap();

        // Re-add item "one" (wait for `sync_items` to instantiate the fresh copy).
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                model.update(cx, |items, cx| items.new_item(window, cx));
            })
            .unwrap();
        app.run_until_parked();
        assert_ne!(last_view(&created, "tpl@one"), old_view);
        assert_ne!(last_model(&models, "tpl@one").entity_id(), old_model_id);
        let focused = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::focused_node(window, cx))
            .unwrap();
        assert_ne!(focused.as_ref().map(|id| id.as_str()), Some("tpl@one"));

        draw(window, &mut app);
        assert_mismatch_counts(trace, "tpl@one", 2);
    });
}

#[gpui::test]
fn moved_node_keeps_view_focus_and_model(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let state_file = dir.path().join("state.json");
    capture_logs(|_trace| {
        let mut app = cx.new_app();
        let (ext, created, models) = setup(&mut app, &state_file);
        app.update(|cx| {
            ext.place(cx, "mover", "reuse.wrong", "right", "children");
        });
        let window = open_and_draw(&mut app);

        let before_view = last_view(&created, "mover");
        let before_model = last_model(&models, "mover").entity_id();
        let before_handle = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_focus_handle(window, cx, "mover")
            })
            .unwrap()
            .unwrap();
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                before_handle.focus(window, cx);
            })
            .unwrap();
        draw(window, &mut app);

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.move_node(window, cx, "mover", "root", "children", 0);
            })
            .unwrap();
        draw(window, &mut app);

        assert_eq!(last_view(&created, "mover"), before_view);
        assert_eq!(last_model(&models, "mover").entity_id(), before_model);
        assert_eq!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    shell::node_focus_handle(window, cx, "mover")
                })
                .unwrap()
                .unwrap(),
            before_handle
        );
        let focused = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::focused_node(window, cx))
            .unwrap();
        assert_eq!(focused.as_ref().map(|id| id.as_str()), Some("mover"));
    });
}

#[gpui::test]
fn failed_factory_retries_after_remove_and_add(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let state_file = dir.path().join("state.json");
    capture_logs(|trace| {
        let mut app = cx.new_app();
        let (ext, created, _models) = setup(&mut app, &state_file);
        app.update(|cx| {
            ext.place(cx, "broken", "reuse.missing", "right", "children");
        });
        let window = open_and_draw(&mut app);

        assert_eq!(
            count_errors(
                trace,
                "node broken names unregistered component reuse.missing"
            ),
            1,
            "{:?}",
            trace.errors()
        );
        assert!(created.borrow().get("broken").is_none());

        // Reset clears the failure record so `broken` is retried and logs again.
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.set_hidden(window, cx, "keep", true);
                ext.reset_layout(window, cx);
            })
            .unwrap();
        draw(window, &mut app);
        assert_eq!(
            count_errors(
                trace,
                "node broken names unregistered component reuse.missing"
            ),
            2,
            "{:?}",
            trace.errors()
        );

        // Removing and adding `broken` with a registered component runs its factory cleanly.
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.remove(window, cx, "broken");
                ext.add(window, cx, "broken", "reuse.card", "right", "children");
            })
            .unwrap();
        draw(window, &mut app);
        assert_eq!(created.borrow()["broken"].len(), 1);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    shell::node_bounds(window, cx, "broken")
                })
                .unwrap()
                .is_some()
        );
    });
}
