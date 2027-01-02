//! Checks item-slot synchronization during model updates, before shell
//! creation, and when `observe_layout` fires.

use gpui::{
    AnyWindowHandle, AppContext as _, Context, InteractiveElement, IntoElement, Modifiers,
    MouseButton, MouseUpEvent, ParentElement, PlatformInput, Render, SharedString, Styled,
    TestAppContext, VisualTestContext, Window, WindowHandle, WindowOptions, point, px, size,
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use yard_layout::Position;
use yard_shell::{self as shell, Extension, Shell, Slots};

struct Names(Vec<SharedString>);

impl shell::Items for Names {
    fn items(&self) -> Vec<SharedString> {
        self.0.clone()
    }
}

type Created = Rc<RefCell<Vec<String>>>;

struct Container {
    slots: Slots,
}

impl Render for Container {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::div().size_full().flex().flex_col().children(
            self.slots
                .views("children")
                .into_iter()
                .map(|view| gpui::div().flex_1().min_h_0().child(view)),
        )
    }
}

struct Card {
    node: String,
    slots: Slots,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        gpui::div()
            .debug_selector(move || format!("CARD-{node}"))
            .size_full()
            .flex()
            .flex_col()
            .children(
                self.slots
                    .views("body")
                    .into_iter()
                    .map(|view| gpui::div().flex_1().min_h_0().child(view)),
            )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Observed {
    ids: Vec<String>,
    items: BTreeMap<String, Option<String>>,
}

type Observations = Rc<RefCell<Vec<Observed>>>;

fn observe(
    window: WindowHandle<Shell>,
    app: &mut TestAppContext,
    candidates: &'static [&'static str],
) -> (Observations, gpui::Subscription) {
    let seen = Observations::default();
    let out = seen.clone();
    let sub = window
        .update(app, |_, window, cx| {
            shell::observe_layout(window, cx, move |window, cx| {
                let ids = shell::inspect(window, cx)
                    .into_iter()
                    .map(|node| node.id.to_string())
                    .collect();
                let items = candidates
                    .iter()
                    .map(|id| {
                        (
                            id.to_string(),
                            shell::item(window, cx, id).map(|k| k.to_string()),
                        )
                    })
                    .collect();
                out.borrow_mut().push(Observed { ids, items });
            })
        })
        .unwrap();
    (seen, sub)
}

fn copy_ids(window: &gpui::Window, cx: &mut gpui::App) -> Vec<String> {
    shell::inspect(window, cx)
        .into_iter()
        .filter(|node| node.id.contains('@'))
        .map(|node| node.id.to_string())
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
    app.simulate_window_resize(window.into(), size(px(1000.), px(700.)));
    draw(window, app);
    window
}

fn register_base(cx: &mut gpui::App, created: &Created) -> Extension {
    yard_ui::init(cx);
    let ext = Extension::new(cx, "tour").unwrap();
    let log_names = created.clone();
    ext.register(
        cx,
        "tour.names",
        &["children"],
        move |node, slots, _, cx| {
            log_names.borrow_mut().push(node.to_string());
            cx.new(|_| Container { slots }).into()
        },
    );
    let log_card = created.clone();
    ext.register(cx, "tour.card", &["body"], move |node, slots, _, cx| {
        log_card.borrow_mut().push(node.to_string());
        cx.new(|_| Card {
            node: node.to_string(),
            slots,
        })
        .into()
    });
    ext.provide::<Names>(cx, "tour.names", |_, cx| {
        cx.new(|_| Names(vec!["ada".into(), "bob".into()]))
    });
    ext
}

fn setup(app: &mut TestAppContext) -> (Extension, Created) {
    let created = Created::default();
    let ext = app.update(|cx| {
        let ext = register_base(cx, &created);
        ext.place_root(cx, "root", "tour.names");
        ext.place(cx, "row", "yard.row", "root", "children");
        ext.item_slot::<Names>(cx, "row", "children");
        ext.place(cx, "name", "tour.card", "row", "children");
        ext
    });
    (ext, created)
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
        "top" => point(bounds.center().x, bounds.top() + px(8.)),
        "right" => point(bounds.right() - px(8.), bounds.center().y),
        "bottom" => point(bounds.center().x, bounds.bottom() - px(8.)),
        _ => bounds.center(),
    };
    let mut visual = VisualTestContext::from_window(window.into(), app);
    let start = visual.debug_bounds(from).unwrap().center();
    visual.simulate_mouse_move(start, None, Modifiers::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_move(
        point(start.x + px(5.), start.y),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(window, app);
    visual.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
    draw(window, app);
    visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    draw(window, app);
}

#[gpui::test]
fn add_inside_item_model_update_matches_final_keys(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let (ext, _) = setup(&mut app);
    let window = open_and_draw(&mut app);
    let names = window
        .update(&mut app, |_, window, cx| {
            assert_eq!(copy_ids(window, cx), ["name@ada", "name@bob"]);
            shell::context::<Names>(window, cx, "name").unwrap()
        })
        .unwrap();

    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            names.update(cx, |model, cx| {
                ext.add(window, cx, "extra", "tour.card", "row", "children");
                model.0 = vec!["bob".into(), "cy".into()];
                cx.notify();
            });
        })
        .unwrap();
    draw(window, &mut app);

    window
        .update(&mut app, |_, window, cx| {
            assert_eq!(
                copy_ids(window, cx),
                ["name@bob", "extra@bob", "name@cy", "extra@cy"]
            );
            assert_eq!(shell::item(window, cx, "name@ada"), None);
            assert_eq!(shell::item(window, cx, "extra@ada"), None);
            assert_eq!(shell::item(window, cx, "extra@cy").as_deref(), Some("cy"));
        })
        .unwrap();
}

#[gpui::test]
fn remove_inside_item_model_update_matches_final_keys(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let (ext, _) = setup(&mut app);
    app.update(|cx| ext.place(cx, "extra", "tour.card", "row", "children"));
    let window = open_and_draw(&mut app);
    let names = window
        .update(&mut app, |_, window, cx| {
            assert_eq!(
                copy_ids(window, cx),
                ["name@ada", "extra@ada", "name@bob", "extra@bob"]
            );
            shell::context::<Names>(window, cx, "name").unwrap()
        })
        .unwrap();

    window
        .update(&mut app, |_, window, cx| {
            names.update(cx, |model, cx| {
                ext.remove(window, cx, "extra");
                model.0 = vec!["bob".into(), "cy".into()];
                cx.notify();
            });
        })
        .unwrap();
    draw(window, &mut app);

    window
        .update(&mut app, |_, window, cx| {
            assert_eq!(copy_ids(window, cx), ["name@bob", "name@cy"]);
            assert_eq!(shell::item(window, cx, "extra@bob"), None);
            assert_eq!(shell::item(window, cx, "extra@cy"), None);
            assert_eq!(shell::item(window, cx, "name@ada"), None);
        })
        .unwrap();
}

#[gpui::test]
fn set_hidden_inside_item_model_update_matches_final_keys(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let (ext, _) = setup(&mut app);
    app.update(|cx| ext.place(cx, "extra", "tour.card", "row", "children"));
    let window = open_and_draw(&mut app);
    let names = window
        .update(&mut app, |_, window, cx| {
            shell::context::<Names>(window, cx, "name").unwrap()
        })
        .unwrap();

    window
        .update(&mut app, |_, window, cx| {
            names.update(cx, |model, cx| {
                ext.set_hidden(window, cx, "extra", true);
                model.0 = vec!["bob".into(), "cy".into()];
                cx.notify();
            });
        })
        .unwrap();
    draw(window, &mut app);

    window
        .update(&mut app, |_, window, cx| {
            assert!(shell::is_hidden(window, cx, "extra"));
            // `extra` was hidden before `cy` appeared, so `extra@cy` is not created.
            assert_eq!(copy_ids(window, cx), ["name@bob", "extra@bob", "name@cy"]);
            assert_eq!(shell::item(window, cx, "extra@ada"), None);
            assert_eq!(shell::item(window, cx, "extra@cy"), None);
        })
        .unwrap();
}

#[gpui::test]
fn move_to_inside_item_model_update_matches_final_keys(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let (ext, _) = setup(&mut app);
    app.update(|cx| ext.place(cx, "other", "tour.card", "root", "children"));
    let window = open_and_draw(&mut app);
    let names = window
        .update(&mut app, |_, window, cx| {
            shell::context::<Names>(window, cx, "name").unwrap()
        })
        .unwrap();

    window
        .update(&mut app, |_, window, cx| {
            names.update(cx, |model, cx| {
                ext.move_to(window, cx, "other", "row", "children", Position::Last);
                model.0 = vec!["bob".into(), "cy".into()];
                cx.notify();
            });
        })
        .unwrap();
    draw(window, &mut app);

    window
        .update(&mut app, |_, window, cx| {
            assert_eq!(
                copy_ids(window, cx),
                ["name@bob", "other@bob", "name@cy", "other@cy"]
            );
            assert_eq!(shell::item(window, cx, "other@ada"), None);
            assert_eq!(shell::item(window, cx, "other@cy").as_deref(), Some("cy"));
        })
        .unwrap();
}

#[gpui::test]
fn split_on_drop_inside_item_model_update_matches_final_keys(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let created = Created::default();
    let _ext = app.update(|cx| {
        let ext = register_base(cx, &created);
        ext.place_root(cx, "root", "tour.names");
        ext.place(cx, "row", "yard.row", "root", "children");
        ext.item_slot::<Names>(cx, "row", "children");
        ext.place(cx, "name", "tour.card", "row", "children");
        ext.place(cx, "main", "yard.row", "root", "children");
        ext.place(cx, "tabs", "yard.tabs", "main", "children");
        ext.place(cx, "a", "tour.card", "tabs", "children");
        ext.place(cx, "b", "tour.card", "tabs", "children");
        ext.place(cx, "target", "tour.card", "main", "children");
        ext
    });
    let window = open_and_draw(&mut app);
    let (names, bounds) = window
        .update(&mut app, |_, window, cx| {
            (
                shell::context::<Names>(window, cx, "name").unwrap(),
                shell::node_bounds(window, cx, "target").unwrap(),
            )
        })
        .unwrap();
    let end = point(bounds.center().x, bounds.top() + px(8.));
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    let start = visual.debug_bounds("TAB-a").unwrap().center();
    visual.simulate_mouse_move(start, None, Modifiers::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_move(
        point(start.x + px(5.), start.y),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(window, &mut app);
    visual.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
    draw(window, &mut app);

    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            names.update(cx, |model, cx| {
                window.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: end,
                        modifiers: Modifiers::default(),
                        click_count: 1,
                    }),
                    cx,
                );
                model.0 = vec!["bob".into(), "cy".into()];
                cx.notify();
            });
        })
        .unwrap();
    draw(window, &mut app);

    window
        .update(&mut app, |_, window, cx| {
            assert!(shell::node_bounds(window, cx, "split-1").is_some());
            assert!(shell::node_bounds(window, cx, "tabs-1").is_some());
            assert_eq!(copy_ids(window, cx), ["name@bob", "name@cy"]);
            assert_eq!(shell::item(window, cx, "name@ada"), None);
            assert_eq!(shell::item(window, cx, "name@cy").as_deref(), Some("cy"));
        })
        .unwrap();
}

#[gpui::test]
fn add_before_shell_creates_no_view_and_changes_nothing(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let (ext, created) = setup(&mut app);
    let before_shell = Rc::new(RefCell::new(Vec::new()));
    let captured = before_shell.clone();
    let open = app.update(|cx| {
        cx.open_window(WindowOptions::default(), move |window, cx| {
            ext.add(window, cx, "extra", "tour.card", "row", "children");
            *captured.borrow_mut() = created.borrow().clone();
            shell::new_shell(window, cx)
        })
    });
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
    draw(window, &mut app);

    assert!(
        before_shell.borrow().is_empty(),
        "no view should be created before shell creation, got {:?}",
        *before_shell.borrow()
    );
    assert_eq!(
        window
            .update(&mut app, |_, window, cx| copy_ids(window, cx))
            .unwrap(),
        ["name@ada", "name@bob"]
    );
}

#[gpui::test]
fn observer_sees_copies_after_add_and_remove(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let (ext, _) = setup(&mut app);
    let window = open_and_draw(&mut app);
    let (seen, _sub) = observe(
        window,
        &mut app,
        &["name@ada", "name@bob", "extra@ada", "extra@bob"],
    );

    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.add(window, cx, "extra", "tour.card", "row", "children");
        })
        .unwrap();
    draw(window, &mut app);

    assert_eq!(seen.borrow().len(), 1);
    let after_add = seen.borrow()[0].clone();
    assert!(after_add.ids.contains(&"extra".to_string()));
    assert!(after_add.ids.contains(&"extra@ada".to_string()));
    assert!(after_add.ids.contains(&"extra@bob".to_string()));
    assert_eq!(after_add.items["name@ada"].as_deref(), Some("ada"));
    assert_eq!(after_add.items["name@bob"].as_deref(), Some("bob"));
    assert_eq!(after_add.items["extra@ada"].as_deref(), Some("ada"));
    assert_eq!(after_add.items["extra@bob"].as_deref(), Some("bob"));

    seen.borrow_mut().clear();
    window
        .update(&mut app, |_, window, cx| ext.remove(window, cx, "extra"))
        .unwrap();
    draw(window, &mut app);

    assert_eq!(seen.borrow().len(), 1);
    let after_remove = seen.borrow()[0].clone();
    assert!(!after_remove.ids.contains(&"extra".to_string()));
    assert!(!after_remove.ids.contains(&"extra@ada".to_string()));
    assert!(!after_remove.ids.contains(&"extra@bob".to_string()));
    assert_eq!(after_remove.items["name@ada"].as_deref(), Some("ada"));
    assert_eq!(after_remove.items["name@bob"].as_deref(), Some("bob"));
    assert_eq!(after_remove.items["extra@ada"], None);
    assert_eq!(after_remove.items["extra@bob"], None);
}

#[gpui::test]
fn observer_sees_copies_after_move_out_and_into_slot(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let (ext, _) = setup(&mut app);
    app.update(|cx| ext.place(cx, "other", "tour.card", "root", "children"));
    let window = open_and_draw(&mut app);
    let (seen, _sub) = observe(
        window,
        &mut app,
        &["name@ada", "name@bob", "other@ada", "other@bob"],
    );

    // Move `name` out of the item slot.
    window
        .update(&mut app, |_, window, cx| {
            ext.move_to(window, cx, "name", "root", "children", Position::Last)
        })
        .unwrap();
    draw(window, &mut app);

    assert_eq!(seen.borrow().len(), 1);
    let moved_out = seen.borrow()[0].clone();
    assert!(moved_out.ids.contains(&"name".to_string()));
    assert!(!moved_out.ids.contains(&"name@ada".to_string()));
    assert!(!moved_out.ids.contains(&"name@bob".to_string()));
    assert_eq!(moved_out.items["name@ada"], None);
    assert_eq!(moved_out.items["name@bob"], None);

    // Move `name` back into the item slot.
    seen.borrow_mut().clear();
    window
        .update(&mut app, |_, window, cx| {
            ext.move_to(window, cx, "name", "row", "children", Position::Last)
        })
        .unwrap();
    draw(window, &mut app);

    assert_eq!(seen.borrow().len(), 1);
    let moved_back = seen.borrow()[0].clone();
    assert!(moved_back.ids.contains(&"name@ada".to_string()));
    assert!(moved_back.ids.contains(&"name@bob".to_string()));
    assert_eq!(moved_back.items["name@ada"].as_deref(), Some("ada"));
    assert_eq!(moved_back.items["name@bob"].as_deref(), Some("bob"));

    // Move a plain node `other` into the item slot.
    seen.borrow_mut().clear();
    window
        .update(&mut app, |_, window, cx| {
            ext.move_to(window, cx, "other", "row", "children", Position::Last)
        })
        .unwrap();
    draw(window, &mut app);

    assert_eq!(seen.borrow().len(), 1);
    let moved_in = seen.borrow()[0].clone();
    assert!(moved_in.ids.contains(&"other@ada".to_string()));
    assert!(moved_in.ids.contains(&"other@bob".to_string()));
    assert_eq!(moved_in.items["other@ada"].as_deref(), Some("ada"));
    assert_eq!(moved_in.items["other@bob"].as_deref(), Some("bob"));
}

#[gpui::test]
fn observer_sees_copies_after_split_on_drop(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let created = Created::default();
    let _ext = app.update(|cx| {
        let ext = register_base(cx, &created);
        ext.register(cx, "tour.other", &["children"], |_, slots, _, cx| {
            cx.new(|_| Container { slots }).into()
        });
        ext.provide::<Names>(cx, "tour.other", |_, cx| {
            cx.new(|_| Names(vec!["cy".into()]))
        });
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "left_scope", "tour.names", "root", "children");
        ext.place(cx, "tabs", "yard.tabs", "left_scope", "children");
        ext.place(cx, "a", "tour.card", "tabs", "children");
        ext.place(cx, "b", "tour.card", "tabs", "children");
        ext.place(cx, "row", "yard.row", "a", "body");
        ext.item_slot::<Names>(cx, "row", "children");
        ext.place(cx, "name", "tour.card", "row", "children");
        ext.place(cx, "right_scope", "tour.other", "root", "children");
        ext.place(cx, "right_row", "yard.row", "right_scope", "children");
        ext.place(cx, "target", "tour.card", "right_row", "children");
        ext
    });
    let window = open_and_draw(&mut app);
    assert_eq!(
        window
            .update(&mut app, |_, window, cx| copy_ids(window, cx))
            .unwrap(),
        ["name@ada", "name@bob"]
    );

    let (seen, _sub) = observe(window, &mut app, &["name@ada", "name@bob", "name@cy"]);
    drag(window, &mut app, "TAB-a", "target", "top");

    assert_eq!(seen.borrow().len(), 1);
    let after_split = &seen.borrow()[0];
    assert!(after_split.ids.contains(&"split-1".to_string()));
    assert!(after_split.ids.contains(&"tabs-1".to_string()));
    assert!(!after_split.ids.contains(&"name@ada".to_string()));
    assert!(!after_split.ids.contains(&"name@bob".to_string()));
    assert!(after_split.ids.contains(&"name@cy".to_string()));
    assert_eq!(after_split.items["name@ada"], None);
    assert_eq!(after_split.items["name@bob"], None);
    assert_eq!(after_split.items["name@cy"].as_deref(), Some("cy"));
}

#[gpui::test]
fn observer_sees_copies_after_named_layout_switch(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let default_file = dir.path().join("layout.json");
    let alt_file = dir.path().join("alt.json");
    let mut app = cx.new_app();
    let (ext, _) = setup(&mut app);
    app.update(|cx| {
        shell::set_layout_file(cx, default_file);
        shell::set_named_layout_files(cx, move |name| {
            assert_eq!(name, "tour.alt");
            alt_file.clone()
        });
        ext.place(cx, "gone", "tour.card", "row", "children");
        ext.named_layout(cx, "tour.alt", |layout| {
            layout.remove("gone");
            layout.add("extra", "tour.card", "row", "children");
        });
    });
    let window = open_and_draw(&mut app);
    assert_eq!(
        window
            .update(&mut app, |_, window, cx| copy_ids(window, cx))
            .unwrap(),
        ["name@ada", "gone@ada", "name@bob", "gone@bob"]
    );

    let (seen, _sub) = observe(
        window,
        &mut app,
        &[
            "name@ada",
            "name@bob",
            "gone@ada",
            "gone@bob",
            "extra@ada",
            "extra@bob",
        ],
    );
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.show_layout(window, cx, "tour.alt");
        })
        .unwrap();
    draw(window, &mut app);

    assert_eq!(seen.borrow().len(), 1);
    let to_alt = seen.borrow()[0].clone();
    assert!(!to_alt.ids.contains(&"gone@ada".to_string()));
    assert!(!to_alt.ids.contains(&"gone@bob".to_string()));
    assert!(to_alt.ids.contains(&"extra@ada".to_string()));
    assert!(to_alt.ids.contains(&"extra@bob".to_string()));
    assert_eq!(to_alt.items["gone@ada"], None);
    assert_eq!(to_alt.items["gone@bob"], None);
    assert_eq!(to_alt.items["extra@ada"].as_deref(), Some("ada"));
    assert_eq!(to_alt.items["extra@bob"].as_deref(), Some("bob"));

    seen.borrow_mut().clear();
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.show_layout(window, cx, "yard.default");
        })
        .unwrap();
    draw(window, &mut app);

    assert_eq!(seen.borrow().len(), 1);
    let to_default = seen.borrow()[0].clone();
    assert!(to_default.ids.contains(&"gone@ada".to_string()));
    assert!(to_default.ids.contains(&"gone@bob".to_string()));
    assert!(!to_default.ids.contains(&"extra@ada".to_string()));
    assert!(!to_default.ids.contains(&"extra@bob".to_string()));
    assert_eq!(to_default.items["gone@ada"].as_deref(), Some("ada"));
    assert_eq!(to_default.items["gone@bob"].as_deref(), Some("bob"));
    assert_eq!(to_default.items["extra@ada"], None);
    assert_eq!(to_default.items["extra@bob"], None);
}

#[gpui::test]
fn observer_sees_copies_after_reset(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    let (ext, _) = setup(&mut app);
    app.update(|cx| {
        shell::set_layout_file(cx, file);
        ext.place(cx, "kept", "tour.card", "row", "children");
    });
    let window = open_and_draw(&mut app);

    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.add(window, cx, "extra", "tour.card", "row", "children");
            ext.remove(window, cx, "kept");
        })
        .unwrap();
    draw(window, &mut app);
    assert_eq!(
        window
            .update(&mut app, |_, window, cx| copy_ids(window, cx))
            .unwrap(),
        ["name@ada", "extra@ada", "name@bob", "extra@bob"]
    );

    let (seen, _sub) = observe(
        window,
        &mut app,
        &[
            "name@ada",
            "name@bob",
            "kept@ada",
            "kept@bob",
            "extra@ada",
            "extra@bob",
        ],
    );
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| ext.reset_layout(window, cx))
        .unwrap();
    draw(window, &mut app);

    assert_eq!(seen.borrow().len(), 1);
    let after_reset = &seen.borrow()[0];
    assert!(after_reset.ids.contains(&"kept@ada".to_string()));
    assert!(after_reset.ids.contains(&"kept@bob".to_string()));
    assert!(!after_reset.ids.contains(&"extra@ada".to_string()));
    assert!(!after_reset.ids.contains(&"extra@bob".to_string()));
    assert_eq!(after_reset.items["name@ada"].as_deref(), Some("ada"));
    assert_eq!(after_reset.items["name@bob"].as_deref(), Some("bob"));
    assert_eq!(after_reset.items["kept@ada"].as_deref(), Some("ada"));
    assert_eq!(after_reset.items["kept@bob"].as_deref(), Some("bob"));
    assert_eq!(after_reset.items["extra@ada"], None);
    assert_eq!(after_reset.items["extra@bob"], None);
}
