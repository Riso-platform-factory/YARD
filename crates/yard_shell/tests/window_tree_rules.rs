#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{
    AppContext, InteractiveElement, IntoElement, ParentElement, SharedString, Styled,
    TestAppContext, px,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell as shell;

yard_log_capture::install_before_main!();

type Handle = gpui::WindowHandle<shell::Shell>;

struct Card(String);
impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.0))
            .size_full()
    }
}

struct Container(shell::Slots);
impl gpui::Render for Container {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full().flex().children(
            self.0
                .views("children")
                .into_iter()
                .map(|view| gpui::div().flex_1().min_w_0().child(view)),
        )
    }
}

struct Names(Vec<SharedString>);
impl shell::Items for Names {
    fn items(&self) -> Vec<SharedString> {
        self.0.clone()
    }
}
impl shell::ItemTabs for Names {
    fn close_item(
        &mut self,
        key: &SharedString,
        _: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.0.retain(|item| item != key);
        cx.notify();
    }
    fn new_item(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        self.0.push("new".into());
        cx.notify();
    }
}

fn setup(app: &mut TestAppContext) -> shell::Extension {
    app.update(|cx| {
        yard_ui::init(cx);
        let extension = shell::Extension::new(cx, "tour").unwrap();
        extension.register(cx, "tour.card", &[], |node, _, _, cx| {
            cx.new(|_| Card(node.to_string())).into()
        });
        extension.register(cx, "tour.container", &["children"], |_, slots, _, cx| {
            cx.new(|_| Container(slots)).into()
        });
        extension.place_root(cx, "root", "tour.container");
        extension
    })
}
fn draw(window: Handle, app: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}
fn open(app: &mut TestAppContext) -> Handle {
    let window = {
        let __yard_open = app.update(|cx| cx.open_window(Default::default(), shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        app.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        app.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    app.simulate_window_resize(window.into(), gpui::size(px(900.), px(600.)));
    draw(window, app);
    window
}
// A GPUI window without a shell.
fn open_plain(app: &mut TestAppContext) -> gpui::WindowHandle<gpui::Empty> {
    let __yard_open =
        app.update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(|_| gpui::Empty)));
    let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let __yard_out = __yard_slot.clone();
    app.update(|__yard_cx| {
        __yard_cx
            .spawn(async move |_| {
                *__yard_out.borrow_mut() = Some(__yard_open.await);
            })
            .detach();
    });
    app.run_until_parked();
    __yard_slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap()
}
fn activate(window: Handle, app: &mut TestAppContext) {
    window
        .update(app, |_, window, _| window.activate_window())
        .unwrap();
    app.run_until_parked();
}
fn click(window: Handle, app: &mut TestAppContext, selector: &'static str) {
    let mut visual = gpui::VisualTestContext::from_window(window.into(), app);
    let at = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
        .center();
    visual.simulate_click(at, Default::default());
    app.run_until_parked();
    draw(window, app);
}
fn ids(window: Handle, app: &mut TestAppContext) -> Vec<String> {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            shell::inspect(window, cx)
                .into_iter()
                .map(|node| node.id.to_string())
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn cold_reads_are_empty_and_closing_does_not_reopen_startup_placement(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let probe = open_plain(&mut app);
    probe
        .update(&mut app, |_, window, cx| {
            assert!(shell::inspect(window, cx).is_empty());
            assert_eq!(shell::user_layer_len(window, cx), 0);
            assert!(!shell::is_hidden(window, cx, "a"));
            assert!(!shell::is_empty(window, cx, "a"));
            assert!(shell::zoomed(window, cx).is_none());
            assert!(shell::selected_tab(window, cx, "tabs").is_none());
            assert!(shell::node_bounds(window, cx, "a").is_none());
            assert!(shell::focus_handle(window, cx, "a").is_none());
            assert!(shell::context::<Names>(window, cx, "a").is_none());
            assert!(shell::item(window, cx, "a@ada").is_none());
        })
        .unwrap();
    let extension = setup(&mut app);
    app.update(|cx| extension.place(cx, "a", "tour.card", "root", "children"));
    let window = open(&mut app);
    window
        .update(&mut app, |_, window, _| window.remove_window())
        .unwrap();
    app.run_until_parked();
    probe
        .update(&mut app, |_, window, cx| {
            extension.set_zoomed(window, cx, "a");
            extension.zoom_out(window, cx);
            extension.place(cx, "late", "tour.card", "root", "children");
            extension.place_root(cx, "late-root", "tour.card");
            assert!(shell::inspect(window, cx).is_empty());
            assert!(shell::zoomed(window, cx).is_none());
        })
        .unwrap();
    let window = open(&mut app);
    activate(window, &mut app);
    assert!(!ids(window, &mut app).contains(&"late".to_string()));
    assert!(!ids(window, &mut app).contains(&"late-root".to_string()));
    assert!(
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
            .unwrap()
            .is_none()
    );
}

#[gpui::test]
fn dragging_in_the_second_window_keeps_the_first_tree_and_focus(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let extension = setup(&mut app);
    app.update(|cx| {
        for tabs in ["left", "right"] {
            extension.place(cx, tabs, "yard.tabs", "root", "children");
        }
        extension.place(cx, "a", "tour.card", "left", "children");
        extension.place(cx, "b", "tour.card", "right", "children");
    });
    let first = open(&mut app);
    let second = open(&mut app);
    activate(first, &mut app);
    first
        .update(&mut app, |_, window, cx| {
            shell::node_focus_handle(window, cx, "a")
                .unwrap()
                .focus(window, cx)
        })
        .unwrap();
    activate(second, &mut app);
    second
        .update(&mut app, |_, window, cx| {
            shell::node_focus_handle(window, cx, "b")
                .unwrap()
                .focus(window, cx)
        })
        .unwrap();
    assert_eq!(
        second
            .update(&mut app, |_, window, cx| shell::focused_node(window, cx))
            .unwrap()
            .unwrap()
            .as_str(),
        "b"
    );
    let mut visual = gpui::VisualTestContext::from_window(second.into(), &app);
    let from = visual.debug_bounds("TAB-a").unwrap().center();
    let to = visual.debug_bounds("TABBAR-right").unwrap().center();
    visual.simulate_mouse_move(from, None, Default::default());
    visual.simulate_mouse_down(from, gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        gpui::point(from.x + px(5.), from.y),
        gpui::MouseButton::Left,
        Default::default(),
    );
    draw(second, &mut app);
    visual.simulate_mouse_move(to, gpui::MouseButton::Left, Default::default());
    draw(second, &mut app);
    visual.simulate_mouse_up(to, gpui::MouseButton::Left, Default::default());
    app.run_until_parked();
    assert_eq!(
        gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap(),
        1
    );
    assert_eq!(ids(second, &mut app), ["root", "left", "right", "b", "a"]);
    activate(first, &mut app);
    assert_eq!(ids(first, &mut app), ["root", "left", "a", "right", "b"]);
    assert_eq!(
        gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap(),
        0
    );
    assert_eq!(
        first
            .update(&mut app, |_, window, cx| shell::focused_node(window, cx))
            .unwrap()
            .unwrap()
            .as_str(),
        "a"
    );
    activate(second, &mut app);
    assert_eq!(
        second
            .update(&mut app, |_, window, cx| shell::focused_node(window, cx))
            .unwrap()
            .unwrap()
            .as_str(),
        "left"
    );
}

#[gpui::test]
fn toggles_and_item_tabs_use_their_own_window_even_when_another_is_active(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let extension = setup(&mut app);
    app.update(|cx| {
        // The root provides each window's independent model for its item tabs.
        extension.provide::<Names>(cx, "tour.container", |_, cx| {
            cx.new(|_| Names(vec!["ada".into(), "bob".into()]))
        });
        extension.place(cx, "tabs", "yard.tabs", "root", "children");
        extension.item_tabs::<Names>(cx, "tabs");
        extension.place(cx, "name", "tour.card", "tabs", "children");
        extension.place(cx, "card", "tour.card", "root", "children");
        extension.place_with_props(
            cx,
            "toggle",
            "yard.toggle",
            "root",
            "children",
            serde_json::json!({"node":"card", "icon":"info"}),
        );
    });
    let first = open(&mut app);
    let second = open(&mut app);
    activate(first, &mut app);
    let first_model = gpui::AnyWindowHandle::from(first)
        .update(&mut app, |_, window, cx| {
            shell::context::<Names>(window, cx, "name").unwrap()
        })
        .unwrap();
    activate(second, &mut app);
    let second_model = gpui::AnyWindowHandle::from(second)
        .update(&mut app, |_, window, cx| {
            shell::context::<Names>(window, cx, "name").unwrap()
        })
        .unwrap();
    assert_ne!(first_model.entity_id(), second_model.entity_id());
    activate(first, &mut app);
    draw(second, &mut app);
    click(second, &mut app, "NEW-tabs");
    app.update(|cx| {
        assert_eq!(first_model.read(cx).0.len(), 2);
        assert_eq!(second_model.read(cx).0.len(), 3);
    });
    assert!(!ids(first, &mut app).contains(&"name@new".into()));
    activate(second, &mut app);
    assert!(ids(second, &mut app).contains(&"name@new".into()));
    assert_eq!(
        gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| shell::selected_tab(
                window, cx, "tabs"
            ))
            .unwrap()
            .unwrap()
            .as_str(),
        "name@new"
    );
    activate(first, &mut app);
    let mut visual = gpui::VisualTestContext::from_window(second.into(), &app);
    let icon = visual.debug_bounds("ICON-Info").unwrap();
    visual.simulate_click(
        gpui::point(icon.left() + px(8.), icon.top() + px(8.)),
        Default::default(),
    );
    app.run_until_parked();
    app.run_until_parked();
    assert!(
        !gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| shell::is_hidden(
                window, cx, "card"
            ))
            .unwrap()
    );
    activate(second, &mut app);
    assert!(
        gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| shell::is_hidden(
                window, cx, "card"
            ))
            .unwrap()
    );
    activate(first, &mut app);
    assert!(!ids(first, &mut app).contains(&"name@new".into()));
    assert!(
        !gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| shell::is_hidden(
                window, cx, "card"
            ))
            .unwrap()
    );
    assert_eq!(
        gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| shell::selected_tab(
                window, cx, "tabs"
            ))
            .unwrap()
            .unwrap()
            .as_str(),
        "name@ada"
    );
}

#[gpui::test]
fn secondary_named_layers_stay_in_memory_and_pending_model_work_dies_on_close(
    cx: &mut TestAppContext,
) {
    let mut app = cx.new_app();
    let extension = setup(&mut app);
    app.update(|cx| {
        extension.provide::<Names>(cx, "tour.container", |_, cx| {
            cx.new(|_| Names(vec!["ada".into()]))
        });
        extension.place(cx, "tabs", "yard.tabs", "root", "children");
        extension.item_tabs::<Names>(cx, "tabs");
        extension.place(cx, "name", "tour.card", "tabs", "children");
        extension.place(cx, "a", "tour.card", "root", "children");
        extension.named_layout(cx, "tour.other", |_| {});
        let path = std::env::temp_dir().join(format!(
            "yard-window-tree-never-read-{}-{:?}.json",
            std::process::id(),
            std::time::SystemTime::now()
        ));
        shell::set_named_layout_files(cx, move |_| path.clone());
    });
    let first = open(&mut app);
    let second = open(&mut app);
    activate(second, &mut app);
    second
        .update(&mut app, |_, window, cx| {
            extension.show_layout(window, cx, "tour.other")
        })
        .unwrap();
    gpui::AnyWindowHandle::from(second)
        .update(&mut app, |_, window, cx| {
            extension.set_hidden(window, cx, "a", true)
        })
        .unwrap();
    second
        .update(&mut app, |_, window, cx| {
            extension.show_layout(window, cx, "yard.default");
            assert!(!shell::is_hidden(window, cx, "a"));
            extension.show_layout(window, cx, "tour.other");
            assert!(shell::is_hidden(window, cx, "a"));
        })
        .unwrap();
    let model = gpui::AnyWindowHandle::from(second)
        .update(&mut app, |_, window, cx| {
            shell::context::<Names>(window, cx, "name").unwrap()
        })
        .unwrap();
    let calls = Rc::new(RefCell::new(0));
    let observed = calls.clone();
    let _subscription = gpui::AnyWindowHandle::from(second)
        .update(&mut app, |_, window, cx| {
            shell::observe_layout(window, cx, move |_, _| *observed.borrow_mut() += 1)
        })
        .unwrap();
    second
        .update(&mut app, |_, window, cx| {
            extension.set_hidden(window, cx, "a", false);
            model.update(cx, |model, cx| {
                model.0.push("pending".into());
                cx.notify();
            });
            window.remove_window();
        })
        .unwrap();
    app.run_until_parked();
    let before = *calls.borrow();
    app.update(|cx| model.update(cx, |_, cx| cx.notify()));
    app.run_until_parked();
    assert_eq!(*calls.borrow(), before);
    activate(first, &mut app);
    assert!(!ids(first, &mut app).contains(&"name@pending".into()));
}

#[gpui::test]
fn an_inactive_windows_items_and_commands_reach_only_that_window(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let extension = setup(&mut app);
    app.update(|cx| {
        extension.provide::<Names>(cx, "tour.container", |_, cx| {
            cx.new(|_| Names(vec!["ada".into()]))
        });
        extension.place(cx, "tabs", "yard.tabs", "root", "children");
        extension.item_tabs::<Names>(cx, "tabs");
        extension.place(cx, "name", "tour.card", "tabs", "children");
        extension.place(cx, "a", "tour.card", "root", "children");
    });
    let first = open(&mut app);
    let second = open(&mut app);
    let model = gpui::AnyWindowHandle::from(second)
        .update(&mut app, |_, window, cx| {
            shell::context::<Names>(window, cx, "name").unwrap()
        })
        .unwrap();
    activate(first, &mut app);
    let [first_snapshots, second_snapshots] =
        [(); 2].map(|_| Rc::new(RefCell::new(Vec::<Vec<shell::NodeInfo>>::new())));
    let _subscriptions =
        [(first, &first_snapshots), (second, &second_snapshots)].map(|(window, snapshots)| {
            let captured = snapshots.clone();
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    shell::observe_layout(window, cx, move |window, cx| {
                        captured.borrow_mut().push(shell::inspect(window, cx));
                    })
                })
                .unwrap()
        });
    app.update(|cx| {
        model.update(cx, |model, cx| {
            model.0.push("background".into());
            cx.notify();
        })
    });
    app.run_until_parked();
    assert!(first_snapshots.borrow().is_empty());
    assert_eq!(second_snapshots.borrow().len(), 1);
    assert!(
        second_snapshots.borrow()[0]
            .iter()
            .any(|node| node.id == "name@background")
    );
    assert!(!ids(first, &mut app).contains(&"name@background".into()));

    let mut visual = gpui::VisualTestContext::from_window(first.into(), &app);
    visual.deactivate_window();
    app.run_until_parked();
    assert!(app.update(|cx| cx.active_window().is_none()));
    gpui::AnyWindowHandle::from(second)
        .update(&mut app, |_, window, cx| {
            extension.set_hidden(window, cx, "a", true);
            assert!(shell::is_hidden(window, cx, "a"));
        })
        .unwrap();
    gpui::AnyWindowHandle::from(first)
        .update(&mut app, |_, window, cx| {
            assert!(!shell::is_hidden(window, cx, "a"));
        })
        .unwrap();
}

#[gpui::test]
fn closing_main_after_a_save_discards_deferred_model_sync(cx: &mut TestAppContext) {
    struct SavedLayout(std::path::PathBuf);
    impl Drop for SavedLayout {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let directory = std::env::temp_dir().join(format!(
        ".window-tree-rules-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    ));
    std::fs::create_dir(&directory).unwrap();
    let saved = SavedLayout(directory);
    let file = saved.0.join("layout.json");
    let mut app = cx.new_app();
    let extension = setup(&mut app);
    app.update(|cx| {
        shell::set_layout_file(cx, file.clone());
        extension.provide::<Names>(cx, "tour.container", |_, cx| {
            cx.new(|_| Names(vec!["ada".into()]))
        });
        extension.place(cx, "tabs", "yard.tabs", "root", "children");
        extension.item_tabs::<Names>(cx, "tabs");
        extension.place(cx, "name", "tour.card", "tabs", "children");
        extension.place(cx, "a", "tour.card", "root", "children");
    });
    let main = open(&mut app);
    let survivor = open(&mut app);
    activate(main, &mut app);
    let model = gpui::AnyWindowHandle::from(main)
        .update(&mut app, |_, window, cx| {
            shell::context::<Names>(window, cx, "name").unwrap()
        })
        .unwrap();
    main.update(&mut app, |_, window, cx| {
        extension.set_hidden(window, cx, "a", true);
        assert!(!file.exists(), "the main window's save is still pending");
        model.update(cx, |model, cx| {
            model.0.push("pending".into());
            cx.notify();
        });
        window.remove_window();
    })
    .unwrap();
    app.run_until_parked();
    activate(survivor, &mut app);
    assert!(
        !gpui::AnyWindowHandle::from(survivor)
            .update(&mut app, |_, window, cx| shell::is_hidden(window, cx, "a"))
            .unwrap()
    );
    assert!(!ids(survivor, &mut app).contains(&"name@pending".into()));
    app.executor()
        .advance_clock(std::time::Duration::from_millis(150));
    let operations = yard_layout::decode(&std::fs::read_to_string(file).unwrap()).unwrap();
    assert_eq!(operations.len(), 1);
    assert!(
        matches!(&operations[0], yard_layout::Operation::SetHidden { node, hidden: true } if node.as_str() == "a")
    );
}

#[gpui::test]
fn item_slot_and_item_tabs_declare_on_inactive_second_window_node(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let extension = setup(&mut app);
        app.update(|cx| {
            extension.provide::<Names>(cx, "tour.container", |_, cx| {
                cx.new(|_| Names(vec!["ada".into(), "bob".into()]))
            });
        });
        let first = open(&mut app);
        let second = open(&mut app);
        gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                extension.add(window, cx, "extra_row", "yard.row", "root", "children");
                extension.add(window, cx, "extra_tabs", "yard.tabs", "root", "children");
            })
            .unwrap();
        draw(second, &mut app);
        activate(first, &mut app);

        let before = trace.records().len();
        app.update(|cx| {
            extension.item_slot::<Names>(cx, "extra_row", "children");
            extension.item_tabs::<Names>(cx, "extra_tabs");
        });
        let errors: Vec<String> = trace.records()[before..]
            .iter()
            .filter(|r| r.target.starts_with("yard_shell") && r.level == log::Level::Error)
            .map(|r| r.message.clone())
            .collect();
        assert!(errors.is_empty(), "unexpected errors: {errors:#?}");

        gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                extension.add(
                    window,
                    cx,
                    "extra_card",
                    "tour.card",
                    "extra_row",
                    "children",
                );
                extension.add(
                    window,
                    cx,
                    "extra_tab",
                    "tour.card",
                    "extra_tabs",
                    "children",
                );
            })
            .unwrap();
        app.run_until_parked();
        draw(second, &mut app);

        let second_ids = ids(second, &mut app);
        assert!(second_ids.contains(&"extra_card@ada".into()));
        assert!(second_ids.contains(&"extra_card@bob".into()));
        assert!(second_ids.contains(&"extra_tab@ada".into()));
        assert!(second_ids.contains(&"extra_tab@bob".into()));
        let first_ids = ids(first, &mut app);
        assert!(!first_ids.contains(&"extra_row".into()));
        assert!(!first_ids.contains(&"extra_tabs".into()));

        let mut visual = gpui::VisualTestContext::from_window(second.into(), &app);
        assert!(visual.debug_bounds("CARD-extra_card@ada").is_some());
        assert!(visual.debug_bounds("CARD-extra_card@bob").is_some());
        assert!(visual.debug_bounds("TAB-extra_tab@ada").is_some());
        assert!(visual.debug_bounds("TAB-extra_tab@bob").is_some());
    });
}

#[gpui::test]
fn item_slot_declares_on_default_layout_after_all_windows_close(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let extension = setup(&mut app);
        app.update(|cx| {
            extension.provide::<Names>(cx, "tour.container", |_, cx| {
                cx.new(|_| Names(vec!["ada".into(), "bob".into()]))
            });
            extension.place(cx, "row", "yard.row", "root", "children");
            extension.place(cx, "card", "tour.card", "row", "children");
        });
        let window = open(&mut app);
        window
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        app.run_until_parked();

        let before = trace.records().len();
        app.update(|cx| extension.item_slot::<Names>(cx, "row", "children"));
        let errors: Vec<String> = trace.records()[before..]
            .iter()
            .filter(|r| r.target.starts_with("yard_shell") && r.level == log::Level::Error)
            .map(|r| r.message.clone())
            .collect();
        assert!(errors.is_empty(), "unexpected errors: {errors:#?}");

        let reopened = open(&mut app);
        let reopened_ids = ids(reopened, &mut app);
        assert!(reopened_ids.contains(&"card@ada".into()));
        assert!(reopened_ids.contains(&"card@bob".into()));
        let mut visual = gpui::VisualTestContext::from_window(reopened.into(), &app);
        assert!(visual.debug_bounds("CARD-card@ada").is_some());
        assert!(visual.debug_bounds("CARD-card@bob").is_some());
    });
}

#[gpui::test]
fn registering_component_forgets_invalid_item_slot_across_windows(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let extension = setup(&mut app);
        app.update(|cx| {
            extension.place(cx, "late", "tour.late", "root", "children");
            extension.item_slot::<Names>(cx, "late", "nope");
        });
        let _first = open(&mut app);
        let _second = open(&mut app);

        let before_register = trace.records().len();
        app.update(|cx| {
            extension.register(cx, "tour.late", &["content"], |_, slots, _, cx| {
                cx.new(|_| Container(slots)).into()
            });
        });
        let register_errors: Vec<String> = trace.records()[before_register..]
            .iter()
            .filter(|r| r.target.starts_with("yard_shell") && r.level == log::Level::Error)
            .map(|r| r.message.clone())
            .collect();
        assert_eq!(
            register_errors,
            vec!["component tour.late does not declare slot nope".to_string()],
            "expected invalid slot error once on register: {register_errors:#?}"
        );

        let before_redeclare = trace.records().len();
        app.update(|cx| extension.item_slot::<Names>(cx, "late", "nope"));
        let redeclare_errors: Vec<String> = trace.records()[before_redeclare..]
            .iter()
            .filter(|r| r.target.starts_with("yard_shell") && r.level == log::Level::Error)
            .map(|r| r.message.clone())
            .collect();
        assert_eq!(
            redeclare_errors,
            vec!["component tour.late does not declare slot nope".to_string()]
        );

        let before_content = trace.records().len();
        app.update(|cx| extension.item_slot::<Names>(cx, "late", "content"));
        let content_errors: Vec<String> = trace.records()[before_content..]
            .iter()
            .filter(|r| r.target.starts_with("yard_shell") && r.level == log::Level::Error)
            .map(|r| r.message.clone())
            .collect();
        assert!(
            content_errors.is_empty(),
            "unexpected errors declaring content slot: {content_errors:#?}"
        );
    });
}

#[gpui::test]
fn late_item_declarations_and_component_registration_reach_both_windows(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let extension = setup(&mut app);
    app.update(|cx| {
        extension.provide::<Names>(cx, "tour.container", |_, cx| {
            cx.new(|_| Names(vec!["ada".into(), "bob".into()]))
        });
        extension.place(cx, "a", "tour.card", "root", "children");
        extension.place(cx, "late", "tour.late", "root", "children");
    });
    let first = open(&mut app);
    let second = open(&mut app);
    activate(first, &mut app);
    app.update(|cx| extension.item_slot::<Names>(cx, "root", "children"));
    for window in [first, second] {
        activate(window, &mut app);
        assert!(ids(window, &mut app).contains(&"a@ada".into()));
        draw(window, &mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        assert!(visual.debug_bounds("CARD-a@ada").is_some());
        assert!(visual.debug_bounds("CARD-late@ada").is_none());
    }
    activate(first, &mut app);
    app.update(|cx| {
        extension.register(cx, "tour.late", &[], |node, _, _, cx| {
            cx.new(|_| Card(node.to_string())).into()
        })
    });
    for window in [first, second] {
        draw(window, &mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        assert!(visual.debug_bounds("CARD-late@ada").is_some());
        assert!(visual.debug_bounds("CARD-late@bob").is_some());
    }
}

#[gpui::test]
fn window_models_registered_after_open_reach_existing_and_later_windows(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let extension = setup(&mut app);
    app.update(|cx| extension.place(cx, "a", "tour.card", "root", "children"));
    let first = open(&mut app);
    let second = open(&mut app);
    activate(first, &mut app);
    let model = app.update(|cx| {
        let model = cx.new(|_| Names(vec!["shared".into()]));
        extension.provide_window(cx, model.clone());
        model
    });
    let later = open(&mut app);
    for window in [first, second, later] {
        activate(window, &mut app);
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::context::<Names>(
                    window, cx, "a"
                ))
                .unwrap()
                .unwrap()
                .entity_id(),
            model.entity_id()
        );
    }
}

fn collect_stacks(trace: &Trace) -> Vec<Vec<String>> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
    groups
        .iter()
        .map(|group| {
            let mut stack = vec![trace_text::group_label(
                group,
                trace_text::GroupFormat::NAME_STRIP_ALL,
            )];
            let mut parent = group.parent;
            while let Some(id) = parent {
                let Some(ancestor) = by_id.get(&id) else {
                    break;
                };
                stack.push(trace_text::group_label(
                    ancestor,
                    trace_text::GroupFormat::NAME_STRIP_ALL,
                ));
                parent = ancestor.parent;
            }
            stack.reverse();
            stack
        })
        .collect()
}

#[gpui::test]
fn observer_work_on_another_window_has_one_group_with_that_windows_id(cx: &mut TestAppContext) {
    yard_log_capture::capture_trace(|trace| {
        let mut app = cx.new_app();
        let extension = setup(&mut app);
        app.update(|cx| extension.place(cx, "a", "tour.card", "root", "children"));
        let first = open(&mut app);
        let second = open(&mut app);
        activate(first, &mut app);
        let once = Rc::new(Cell::new(false));
        let observer_extension = extension.clone();
        let _subscription = gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                shell::observe_layout(window, cx, move |_, cx| {
                    if !once.replace(true) {
                        second
                            .update(cx, |_, window, cx| {
                                observer_extension.reset_layout(window, cx)
                            })
                            .unwrap();
                    }
                })
            })
            .unwrap();
        let mark = collect_stacks(trace).len();
        gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                extension.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        let stacks = collect_stacks(trace);
        let stack = stacks[mark..]
            .iter()
            .find(|stack| {
                stack
                    .last()
                    .is_some_and(|label| label.starts_with("layout-reset"))
            })
            .expect("observer reset logged");
        assert_eq!(
            stack,
            &[
                format!("window id={}", second.window_id().as_u64()),
                "layout-reset extension=tour".into()
            ]
        );
    });
}

#[gpui::test]
fn every_read_and_layout_entry_point_logs_no_window_after_the_last_close(cx: &mut TestAppContext) {
    yard_log_capture::capture_trace(|trace| {
        let mut app = cx.new_app();
        let extension = setup(&mut app);
        app.update(|cx| {
            extension.place(cx, "a", "tour.card", "root", "children");
            extension.named_layout(cx, "tour.other", |_| {});
        });
        let window = open(&mut app);
        window
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        app.run_until_parked();
        let probe = open_plain(&mut app);
        let mut check = |call: &mut dyn FnMut(&mut gpui::Window, &mut gpui::App)| {
            let before = trace.lines().len();
            probe
                .update(&mut app, |_, window, cx| call(window, cx))
                .unwrap();
            let lines = trace.lines();
            assert!(
                lines[before..].iter().any(|line| {
                    line.level == tracing::Level::INFO
                        && (line.message.contains("no window")
                            || line.fields.values().any(|v| v.contains("no window")))
                }),
                "missing no window INFO"
            );
        };
        check(&mut |window, cx| {
            assert!(shell::inspect(window, cx).is_empty());
        });
        check(&mut |window, cx| {
            assert_eq!(shell::user_layer_len(window, cx), 0);
        });
        check(&mut |window, cx| {
            assert!(!shell::is_hidden(window, cx, "a"));
        });
        check(&mut |window, cx| {
            assert!(!shell::is_empty(window, cx, "a"));
        });
        check(&mut |window, cx| {
            assert!(shell::zoomed(window, cx).is_none());
        });
        check(&mut |window, cx| {
            assert!(shell::selected_tab(window, cx, "tabs").is_none());
        });
        check(&mut |window, cx| {
            assert!(shell::node_bounds(window, cx, "a").is_none());
        });
        check(&mut |window, cx| {
            assert!(shell::focus_handle(window, cx, "a").is_none());
        });
        check(&mut |window, cx| {
            assert!(shell::context::<Names>(window, cx, "a").is_none());
        });
        check(&mut |window, cx| {
            assert!(shell::item(window, cx, "a@ada").is_none());
        });
        check(&mut |window, cx| extension.set_zoomed(window, cx, "a"));
        check(&mut |_, cx| extension.place(cx, "late", "tour.card", "root", "children"));
        check(&mut |_, cx| extension.place_root(cx, "late-root", "tour.card"));
        check(&mut |window, cx| {
            assert_eq!(shell::shown_layout(cx, window).as_str(), "yard.default");
        });
        check(&mut |window, cx| {
            assert!(shell::focused_node(window, cx).is_none());
        });
        check(&mut |window, cx| extension.show_layout(window, cx, "tour.other"));
        check(&mut |window, cx| extension.reset_layout(window, cx));
    });
}

#[gpui::test]
fn close_releases_focus_typed_views_and_node_contexts(cx: &mut TestAppContext) {
    struct Typed;
    impl gpui::Render for Typed {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            gpui::div().size_full()
        }
    }
    impl shell::PropsView<serde_json::Value> for Typed {
        fn set_props(&mut self, _: serde_json::Value, _: &mut gpui::Context<Self>) {}
    }
    let mut app = cx.new_app();
    let extension = setup(&mut app);
    let views = Rc::new(RefCell::new(Vec::new()));
    let captured = views.clone();
    app.update(|cx| {
        extension.provide::<Names>(cx, "tour.container", |_, cx| cx.new(|_| Names(Vec::new())));
        extension.register_with_props::<serde_json::Value, Typed>(
            cx,
            "tour.typed",
            &[],
            move |_, _, _, _, cx| {
                captured.borrow_mut().push(cx.entity().downgrade());
                Typed
            },
        );
        extension.place(cx, "typed", "tour.typed", "root", "children");
    });
    let window = open(&mut app);
    activate(window, &mut app);
    let (focus, context) = gpui::AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            (
                shell::focus_handle(window, cx, "typed")
                    .unwrap()
                    .downgrade(),
                shell::context::<Names>(window, cx, "typed")
                    .unwrap()
                    .downgrade(),
            )
        })
        .unwrap();
    assert!(focus.upgrade().is_some());
    assert!(context.upgrade().is_some());
    assert!(views.borrow()[0].upgrade().is_some());
    window
        .update(&mut app, |_, window, _| window.remove_window())
        .unwrap();
    app.run_until_parked();
    assert!(
        focus.upgrade().is_none(),
        "closed window retains focus handle"
    );
    assert!(
        context.upgrade().is_none(),
        "closed window retains node context"
    );
    assert!(
        views.borrow()[0].upgrade().is_none(),
        "closed window retains props view/teller"
    );
}
