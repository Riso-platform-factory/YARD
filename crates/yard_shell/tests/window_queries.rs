use gpui::{
    AnyWindowHandle, App, AppContext, Context, Entity, Global, InteractiveElement, IntoElement,
    Modifiers, ParentElement, Pixels, Render, SharedString, Size, StatefulInteractiveElement,
    Styled, TestAppContext, VisualTestContext, Window, WindowHandle, div, px, size,
};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::atomic::{AtomicUsize, Ordering},
};
use yard_shell::{
    self as shell, Emptiable, Extension, NodeInfo, Origin, Page, Shell, SideBar, Slots, View,
};

struct Names(Vec<SharedString>);

impl shell::Items for Names {
    fn items(&self) -> Vec<SharedString> {
        self.0.clone()
    }
}

struct ScopeTag(String);

struct WindowNote(&'static str);

#[derive(Default)]
struct Created {
    panels: RefCell<BTreeMap<(u64, String), gpui::WeakEntity<Panel>>>,
    names: RefCell<Vec<Entity<Names>>>,
    clicks: RefCell<Option<CallbackSnapshot>>,
}

impl Global for Created {}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CallbackSnapshot {
    first_ids: Vec<String>,
    first_hidden: bool,
    first_zoomed: Option<String>,
    first_pages: Vec<String>,
    second_ids: Vec<String>,
    second_hidden: bool,
    second_zoomed: Option<String>,
    second_pages: Vec<String>,
}

struct Panel {
    node: String,
    slots: Option<Slots>,
    empty: bool,
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| format!("PANEL-{}", self.node))
            .size_full()
            .flex()
            .flex_row()
            .children(self.slots.iter().flat_map(|slots| {
                slots
                    .views("children")
                    .into_iter()
                    .map(|view| div().flex_1().min_w_0().min_h_0().child(view))
            }))
    }
}

impl Emptiable for Panel {
    fn is_empty(&self, _: &App) -> bool {
        self.empty
    }
}

struct ProbePage {
    other: AnyWindowHandle,
}

impl Render for ProbePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let other = self.other;
        div().size_full().child(
            div()
                .id("probe-button")
                .debug_selector(|| "PROBE-BUTTON".to_owned())
                .w(px(120.))
                .h(px(40.))
                .on_click(cx.listener(move |_, _, window, cx| {
                    let second_ids = ids(&shell::inspect(window, cx));
                    let second_hidden = shell::is_hidden(window, cx, "a");
                    let second_zoomed = shell::zoomed(window, cx);
                    let second_pages = shell::open_pages(window, cx);
                    let (first_ids, first_hidden, first_zoomed, first_pages) = other
                        .update(cx, |_, first_window, cx| {
                            (
                                ids(&shell::inspect(first_window, cx)),
                                shell::is_hidden(first_window, cx, "a"),
                                shell::zoomed(first_window, cx),
                                shell::open_pages(first_window, cx),
                            )
                        })
                        .unwrap();
                    *cx.default_global::<Created>().clicks.borrow_mut() = Some(CallbackSnapshot {
                        first_ids,
                        first_hidden,
                        first_zoomed,
                        first_pages,
                        second_ids,
                        second_hidden,
                        second_zoomed,
                        second_pages,
                    });
                })),
        )
    }
}

fn ids(nodes: &[NodeInfo]) -> Vec<String> {
    nodes.iter().map(|node| node.id.to_string()).collect()
}

fn setup(cx: &mut TestAppContext) -> Extension {
    let scope_seq = Rc::new(AtomicUsize::new(0));
    cx.update(|cx| {
        yard_ui::init(cx);
        cx.set_global(Created::default());
        let ext = Extension::new(cx, "tour").unwrap();
        ext.register(
            cx,
            "tour.panel",
            &["children"],
            |node, slots, window, cx| {
                let panel = cx.new(|_| Panel {
                    node: node.to_string(),
                    slots: Some(slots),
                    empty: false,
                });
                cx.default_global::<Created>().panels.borrow_mut().insert(
                    (
                        window.window_handle().window_id().as_u64(),
                        node.to_string(),
                    ),
                    panel.downgrade(),
                );
                panel.into()
            },
        );
        ext.register_empty::<Panel>(cx, "tour.panel");
        ext.register(cx, "tour.scope", &["children"], |node, slots, _, cx| {
            cx.new(|_| Panel {
                node: node.to_string(),
                slots: Some(slots),
                empty: false,
            })
            .into()
        });
        let seq = scope_seq.clone();
        ext.provide::<ScopeTag>(cx, "tour.scope", move |node, cx| {
            let n = seq.fetch_add(1, Ordering::Relaxed) + 1;
            cx.new(|_| ScopeTag(format!("{node}-{n}")))
        });
        ext.provide::<Names>(cx, "tour.scope", |_, cx| {
            let model = cx.new(|_| Names(Vec::new()));
            cx.default_global::<Created>()
                .names
                .borrow_mut()
                .push(model.clone());
            model
        });
        let note = cx.new(|_| WindowNote("shared-window"));
        ext.provide_window(cx, note);
        ext
    })
}

async fn open(cx: &mut TestAppContext, dims: Size<Pixels>) -> WindowHandle<Shell> {
    let window = cx
        .update(|cx| cx.open_window(Default::default(), shell::new_shell))
        .await
        .unwrap();
    cx.simulate_window_resize(window.into(), dims);
    draw(window, cx);
    window
}

fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn activate(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
}

fn window_update<R>(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| f(window, cx))
        .unwrap()
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    visual.simulate_click(bounds.center(), Modifiers::default());
}

#[gpui::test]
async fn tree_state_queries_read_the_given_inactive_window(cx: &mut TestAppContext) {
    let ext = setup(cx);
    cx.update(|cx| {
        ext.place_root(cx, "root", "tour.panel");
        ext.place(cx, "a", "tour.panel", "root", "children");
        ext.place(cx, "b", "tour.panel", "root", "children");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        ext.place(cx, "t1", "tour.panel", "tabs", "children");
        ext.place(cx, "t2", "tour.panel", "tabs", "children");
    });
    let first = open(cx, size(px(900.), px(600.))).await;
    let second = open(cx, size(px(1200.), px(700.))).await;

    activate(first, cx);
    window_update(first, cx, |window, cx| {
        ext.add(window, cx, "extra_first", "tour.panel", "root", "children");
    });
    AnyWindowHandle::from(first)
        .update(cx, |_, window, cx| ext.set_hidden(window, cx, "a", true))
        .unwrap();
    let first_b = cx.read(|cx| {
        cx.global::<Created>()
            .panels
            .borrow()
            .get(&(first.window_id().as_u64(), "b".to_owned()))
            .and_then(|weak| weak.upgrade())
            .unwrap()
    });
    cx.update(|cx| {
        first_b.update(cx, |panel, cx| {
            panel.empty = true;
            cx.notify();
        });
    });
    let mut first_visual = VisualTestContext::from_window(first.into(), cx);
    click(&mut first_visual, "TAB-t2");
    draw(first, cx);

    activate(second, cx);
    window_update(second, cx, |window, cx| {
        ext.add(window, cx, "extra_second", "tour.panel", "root", "children");
    });
    draw(second, cx);

    // `second` is active; every query below asks about `first`.
    window_update(first, cx, |window, cx| {
        let first_ids = ids(&shell::inspect(window, cx));
        assert!(
            first_ids.contains(&"extra_first".to_owned()),
            "{first_ids:?}"
        );
        assert!(
            !first_ids.contains(&"extra_second".to_owned()),
            "{first_ids:?}"
        );
        assert!(shell::is_hidden(window, cx, "a"));
        assert!(shell::is_empty(window, cx, "b"));
        assert_eq!(shell::user_layer_len(window, cx), 2);
        assert_eq!(
            shell::selected_tab(window, cx, "tabs").map(|id| id.to_string()),
            Some("t2".to_owned())
        );
    });

    activate(first, cx);
    // `first` is active; every query below asks about `second`.
    window_update(second, cx, |window, cx| {
        let second_ids = ids(&shell::inspect(window, cx));
        assert!(
            second_ids.contains(&"extra_second".to_owned()),
            "{second_ids:?}"
        );
        assert!(
            !second_ids.contains(&"extra_first".to_owned()),
            "{second_ids:?}"
        );
        assert!(!shell::is_hidden(window, cx, "a"));
        assert!(!shell::is_empty(window, cx, "b"));
        assert_eq!(shell::user_layer_len(window, cx), 1);
        assert_eq!(
            shell::selected_tab(window, cx, "tabs").map(|id| id.to_string()),
            Some("t1".to_owned())
        );
    });
}

#[gpui::test]
async fn zoom_bounds_and_focus_queries_read_the_given_inactive_window(cx: &mut TestAppContext) {
    let ext = setup(cx);
    cx.update(|cx| {
        ext.place_root(cx, "root", "tour.panel");
        ext.place(cx, "a", "tour.panel", "root", "children");
        ext.place(cx, "b", "tour.panel", "root", "children");
        ext.place(cx, "c", "tour.panel", "root", "children");
    });
    let first = open(cx, size(px(900.), px(600.))).await;
    let second = open(cx, size(px(1300.), px(700.))).await;

    activate(first, cx);
    AnyWindowHandle::from(first)
        .update(cx, |_, window, cx| ext.set_hidden(window, cx, "a", true))
        .unwrap();
    draw(first, cx);
    draw(second, cx);

    // `first` is active; compare bounds and focus handles across both windows.
    let second_b_bounds = window_update(second, cx, |window, cx| {
        shell::node_bounds(window, cx, "b").unwrap()
    });
    let second_a_focus = window_update(second, cx, |window, cx| {
        shell::node_focus_handle(window, cx, "a")
    });
    let second_b_focus = window_update(second, cx, |window, cx| {
        shell::focus_handle(window, cx, "b").unwrap()
    });
    let second_c_focus = window_update(second, cx, |window, cx| {
        shell::node_focus_handle(window, cx, "c").unwrap()
    });

    activate(second, cx);
    window_update(first, cx, |window, cx| {
        let first_b_bounds = shell::node_bounds(window, cx, "b").unwrap();
        assert_ne!(first_b_bounds, second_b_bounds);
        assert!(shell::node_bounds(window, cx, "a").is_none());
        assert!(shell::node_focus_handle(window, cx, "a").is_none());
        assert!(second_a_focus.is_some());
        let first_b_focus = shell::focus_handle(window, cx, "b").unwrap();
        let first_c_focus = shell::node_focus_handle(window, cx, "c").unwrap();
        assert_ne!(first_b_focus, second_b_focus);
        assert_ne!(first_c_focus, second_c_focus);
    });

    // Zoom `first` on `b` and leave `second` unzoomed.
    activate(first, cx);
    AnyWindowHandle::from(first)
        .update(cx, |_, window, cx| ext.set_zoomed(window, cx, "b"))
        .unwrap();
    draw(first, cx);
    activate(second, cx);
    assert_eq!(
        window_update(first, cx, |window, cx| shell::zoomed(window, cx)),
        Some("b".to_owned())
    );
    assert_eq!(
        window_update(second, cx, |window, cx| shell::zoomed(window, cx)),
        None
    );

    // Zoom `second` on `a` while `first` stays zoomed on `b`.
    AnyWindowHandle::from(second)
        .update(cx, |_, window, cx| ext.set_zoomed(window, cx, "a"))
        .unwrap();
    draw(second, cx);
    assert_eq!(
        window_update(first, cx, |window, cx| shell::zoomed(window, cx)),
        Some("b".to_owned())
    );
    activate(first, cx);
    assert_eq!(
        window_update(second, cx, |window, cx| shell::zoomed(window, cx)),
        Some("a".to_owned())
    );
}

#[gpui::test]
async fn item_and_context_queries_read_the_given_inactive_window(cx: &mut TestAppContext) {
    let ext = setup(cx);
    cx.update(|cx| {
        ext.place_root(cx, "root", "tour.scope");
        ext.place(cx, "a", "tour.panel", "root", "children");
        ext.place(cx, "inner", "tour.scope", "root", "children");
        ext.place(cx, "deep", "tour.panel", "inner", "children");
        ext.place(cx, "slot", "yard.row", "root", "children");
        ext.item_slot::<Names>(cx, "slot", "children");
        ext.place(cx, "entry", "tour.panel", "slot", "children");
    });
    let first = open(cx, size(px(900.), px(600.))).await;
    let second = open(cx, size(px(1000.), px(600.))).await;

    let first_names = window_update(first, cx, |window, cx| {
        shell::context::<Names>(window, cx, "entry").unwrap()
    });
    let second_names = window_update(second, cx, |window, cx| {
        shell::context::<Names>(window, cx, "entry").unwrap()
    });
    assert_ne!(first_names.entity_id(), second_names.entity_id());

    cx.update(|cx| {
        first_names.update(cx, |names, cx| {
            names.0 = vec!["only-first".into()];
            cx.notify();
        });
        second_names.update(cx, |names, cx| {
            names.0 = vec!["only-second".into()];
            cx.notify();
        });
    });
    cx.run_until_parked();

    let (first_root_tag, first_inner_tag) = window_update(first, cx, |window, cx| {
        (
            shell::context::<ScopeTag>(window, cx, "a")
                .unwrap()
                .read(cx)
                .0
                .clone(),
            shell::context::<ScopeTag>(window, cx, "deep")
                .unwrap()
                .read(cx)
                .0
                .clone(),
        )
    });
    assert_ne!(first_root_tag, first_inner_tag);

    activate(second, cx);
    window_update(first, cx, |window, cx| {
        assert_eq!(
            shell::item(window, cx, "entry@only-first"),
            Some("only-first".into())
        );
        assert_eq!(shell::item(window, cx, "entry@only-second"), None);
        assert_eq!(
            shell::context::<ScopeTag>(window, cx, "a").map(|m| m.read(cx).0.clone()),
            Some(first_root_tag.clone())
        );
        // Nearest ancestor wins over `root`.
        assert_eq!(
            shell::context::<ScopeTag>(window, cx, "deep").map(|m| m.read(cx).0.clone()),
            Some(first_inner_tag.clone())
        );
        // Falls back to the model given with `provide_window`.
        assert_eq!(
            shell::context::<WindowNote>(window, cx, "deep").map(|m| m.read(cx).0),
            Some("shared-window")
        );
    });

    activate(first, cx);
    window_update(second, cx, |window, cx| {
        assert_eq!(
            shell::item(window, cx, "entry@only-second"),
            Some("only-second".into())
        );
        assert_eq!(shell::item(window, cx, "entry@only-first"), None);
        let second_root_tag = shell::context::<ScopeTag>(window, cx, "a")
            .unwrap()
            .read(cx)
            .0
            .clone();
        let second_inner_tag = shell::context::<ScopeTag>(window, cx, "deep")
            .unwrap()
            .read(cx)
            .0
            .clone();
        assert_ne!(second_root_tag, first_root_tag);
        assert_ne!(second_inner_tag, first_inner_tag);
        assert_ne!(second_root_tag, second_inner_tag);
        assert_eq!(
            shell::context::<WindowNote>(window, cx, "deep").map(|m| m.read(cx).0),
            Some("shared-window")
        );
    });
}

#[gpui::test]
async fn pages_and_side_bars_read_the_given_inactive_window(cx: &mut TestAppContext) {
    let ext = setup(cx);
    cx.update(|cx| {
        ext.place_root(cx, "root", "tour.panel");
        for id in ["page-one", "page-two"] {
            ext.register_page(cx, Page::new(id).title(id), |_, cx| {
                cx.new(|_| Panel {
                    node: id.to_owned(),
                    slots: None,
                    empty: false,
                })
                .into()
            });
        }
        for id in ["left-one", "left-two"] {
            ext.register_view(cx, View::new(id).at(SideBar::Left).title(id), |_, cx| {
                cx.new(|_| Panel {
                    node: id.to_owned(),
                    slots: None,
                    empty: false,
                })
                .into()
            });
        }
    });
    let first = open(cx, size(px(1000.), px(600.))).await;
    let second = open(cx, size(px(1000.), px(600.))).await;

    window_update(first, cx, |window, cx| {
        ext.open_page(window, cx, "page-one");
        ext.show_view(window, cx, "left-one");
    });
    window_update(second, cx, |window, cx| {
        ext.open_page(window, cx, "page-two");
        ext.show_view(window, cx, "left-two");
        ext.toggle_view(window, cx, "left-two");
    });
    cx.run_until_parked();

    activate(second, cx);
    window_update(first, cx, |window, cx| {
        assert_eq!(shell::open_pages(window, cx), ["page-one"]);
        let state = shell::side_bar_state(window, cx, SideBar::Left).unwrap();
        assert!(state.open);
        assert_eq!(state.view.as_deref(), Some("left-one"));
    });

    activate(first, cx);
    window_update(second, cx, |window, cx| {
        assert_eq!(shell::open_pages(window, cx), ["page-two"]);
        let state = shell::side_bar_state(window, cx, SideBar::Left).unwrap();
        assert!(!state.open);
        assert_eq!(state.view.as_deref(), Some("left-two"));
    });
}

#[gpui::test]
async fn queries_inside_another_windows_click_read_the_given_window(cx: &mut TestAppContext) {
    let ext = setup(cx);
    cx.update(|cx| {
        ext.place_root(cx, "root", "tour.panel");
        ext.place(cx, "a", "tour.panel", "root", "children");
        ext.place(cx, "b", "tour.panel", "root", "children");
        ext.register_page(cx, Page::new("page-one").title("One"), |_, cx| {
            cx.new(|_| Panel {
                node: "page-one".to_owned(),
                slots: None,
                empty: false,
            })
            .into()
        });
    });
    let first = open(cx, size(px(1000.), px(600.))).await;
    let first_handle: AnyWindowHandle = first.into();
    cx.update(|cx| {
        ext.register_page(cx, Page::new("page-two").title("Two"), move |_, cx| {
            cx.new(|_| ProbePage {
                other: first_handle,
            })
            .into()
        });
    });
    let second = open(cx, size(px(1000.), px(600.))).await;

    activate(first, cx);
    window_update(first, cx, |window, cx| {
        ext.add(window, cx, "only-first", "tour.panel", "root", "children");
        ext.open_page(window, cx, "page-one");
    });
    AnyWindowHandle::from(first)
        .update(cx, |_, window, cx| {
            ext.set_hidden(window, cx, "a", true);
            ext.set_zoomed(window, cx, "b");
        })
        .unwrap();

    activate(second, cx);
    window_update(second, cx, |window, cx| {
        ext.add(window, cx, "only-second", "tour.panel", "root", "children");
        ext.open_page(window, cx, "page-two");
    });
    draw(second, cx);

    let mut second_visual = VisualTestContext::from_window(second.into(), cx);
    click(&mut second_visual, "PROBE-BUTTON");
    cx.run_until_parked();

    let snapshot = cx
        .read(|cx| cx.global::<Created>().clicks.borrow().clone())
        .expect("probe click ran");
    assert!(snapshot.first_ids.contains(&"only-first".to_owned()));
    assert!(!snapshot.first_ids.contains(&"only-second".to_owned()));
    assert!(snapshot.first_hidden);
    assert_eq!(snapshot.first_zoomed.as_deref(), Some("b"));
    assert_eq!(snapshot.first_pages, ["page-one"]);

    assert!(snapshot.second_ids.contains(&"only-second".to_owned()));
    assert!(!snapshot.second_ids.contains(&"only-first".to_owned()));
    assert!(!snapshot.second_hidden);
    assert_eq!(snapshot.second_zoomed, None);
    assert_eq!(snapshot.second_pages, ["page-two"]);
}

#[gpui::test]
async fn observe_layout_is_scoped_to_its_window_and_receives_it(cx: &mut TestAppContext) {
    let ext = setup(cx);
    cx.update(|cx| {
        ext.place_root(cx, "root", "tour.scope");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        ext.place(cx, "t1", "tour.panel", "tabs", "children");
        ext.place(cx, "t2", "tour.panel", "tabs", "children");
        ext.place(cx, "slot", "yard.row", "root", "children");
        ext.item_slot::<Names>(cx, "slot", "children");
        ext.place(cx, "entry", "tour.panel", "slot", "children");
        ext.named_layout(cx, "tour.alt", |layout| {
            layout.add("alt-node", "tour.panel", "root", "children");
        });
    });
    let first = open(cx, size(px(900.), px(600.))).await;
    let second = open(cx, size(px(900.), px(600.))).await;

    let first_names = window_update(first, cx, |window, cx| {
        shell::context::<Names>(window, cx, "entry").unwrap()
    });
    let second_names = window_update(second, cx, |window, cx| {
        shell::context::<Names>(window, cx, "entry").unwrap()
    });

    let first_seen = Rc::new(RefCell::new(Vec::<Vec<String>>::new()));
    let second_observer_calls = Rc::new(Cell::new(0usize));
    let added_from_observer = Rc::new(Cell::new(false));

    let seen_a = first_seen.clone();
    let added_flag = added_from_observer.clone();
    let ext_for_observer = ext.clone();
    let first_id = first.window_id();
    let sub_a = window_update(first, cx, |window, cx| {
        shell::observe_layout(window, cx, move |window, cx| {
            assert_eq!(window.window_handle().window_id(), first_id);
            let snapshot = ids(&shell::inspect(window, cx));
            seen_a.borrow_mut().push(snapshot.clone());
            // The callback receives `first`'s window, so it can mutate `first` itself.
            if !added_flag.get() && snapshot.iter().any(|id| id == "op-first") {
                added_flag.set(true);
                ext_for_observer.add(
                    window,
                    cx,
                    "from-observer",
                    "tour.panel",
                    "root",
                    "children",
                );
            }
        })
    });

    let calls_b = second_observer_calls.clone();
    let sub_b = window_update(first, cx, |window, cx| {
        shell::observe_layout(window, cx, move |_, _| {
            calls_b.set(calls_b.get() + 1);
        })
    });

    // Changes in `second` never call `first`'s observers.
    activate(second, cx);
    window_update(second, cx, |window, cx| {
        ext.add(window, cx, "op-second", "tour.panel", "root", "children");
        ext.show_layout(window, cx, "tour.alt");
    });
    cx.update(|cx| {
        second_names.update(cx, |names, cx| {
            names.0 = vec!["bob".into()];
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert!(first_seen.borrow().is_empty());
    assert_eq!(second_observer_calls.get(), 0);

    // 1. Operation in `first` (while `second` stays active) runs both observers,
    //    and the follow-up add from the first observer runs them once more.
    window_update(first, cx, |window, cx| {
        ext.add(window, cx, "op-first", "tour.panel", "root", "children");
    });
    cx.run_until_parked();
    assert_eq!(first_seen.borrow().len(), 2);
    assert!(first_seen.borrow()[0].contains(&"op-first".to_owned()));
    assert!(first_seen.borrow()[1].contains(&"from-observer".to_owned()));
    assert_eq!(second_observer_calls.get(), 2);

    // 2. Selecting a tab is view state: no observer call.
    activate(first, cx);
    draw(first, cx);
    let mut first_visual = VisualTestContext::from_window(first.into(), cx);
    click(&mut first_visual, "TAB-t2");
    draw(first, cx);
    assert_eq!(first_seen.borrow().len(), 2);
    assert_eq!(second_observer_calls.get(), 2);

    // 3. Reset in `first` calls both observers once.
    window_update(first, cx, |window, cx| ext.reset_layout(window, cx));
    cx.run_until_parked();
    assert_eq!(first_seen.borrow().len(), 3);
    assert!(!first_seen.borrow()[2].contains(&"op-first".to_owned()));
    assert_eq!(second_observer_calls.get(), 3);

    // 4. Switching to a named layout calls both observers once.
    window_update(first, cx, |window, cx| {
        ext.show_layout(window, cx, "tour.alt");
    });
    cx.run_until_parked();
    assert_eq!(first_seen.borrow().len(), 4);
    assert!(first_seen.borrow()[3].contains(&"alt-node".to_owned()));
    assert_eq!(second_observer_calls.get(), 4);

    // 5. Updating `first`'s item-slot model calls both observers once with the new copy.
    cx.update(|cx| {
        first_names.update(cx, |names, cx| {
            names.0 = vec!["ada".into()];
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert_eq!(first_seen.borrow().len(), 5);
    assert!(first_seen.borrow()[4].contains(&"entry@ada".to_owned()));
    assert_eq!(second_observer_calls.get(), 5);

    // Dropping one subscription stops only that observer.
    drop(sub_b);
    window_update(first, cx, |window, cx| {
        ext.add(window, cx, "after-drop", "tour.panel", "root", "children");
    });
    cx.run_until_parked();
    assert_eq!(first_seen.borrow().len(), 6);
    assert_eq!(second_observer_calls.get(), 5);

    // Closing `first` stops its remaining observer from ever running again.
    first
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    window_update(second, cx, |window, cx| {
        ext.add(window, cx, "after-close", "tour.panel", "root", "children");
    });
    cx.run_until_parked();
    assert_eq!(first_seen.borrow().len(), 6);
    drop(sub_a);
}

#[gpui::test]
async fn default_layout_reflects_only_declared_nodes(cx: &mut TestAppContext) {
    let ext = setup(cx);
    assert!(cx.read(shell::default_layout).is_empty());

    cx.update(|cx| {
        ext.place_root(cx, "root", "tour.panel");
        ext.place_with_props(
            cx,
            "a",
            "tour.panel",
            "root",
            "children",
            json!({ "title": "alpha" }),
        );
        ext.place(cx, "b", "tour.panel", "root", "children");
        ext.named_layout(cx, "tour.alt", |layout| {
            layout.add("alt-only", "tour.panel", "root", "children");
        });
    });

    let before_window = cx.read(shell::default_layout);
    assert_eq!(ids(&before_window), ["root", "a", "b"]);
    assert!(
        before_window
            .iter()
            .all(|node| node.origin == Origin::Default && !node.hidden)
    );
    assert_eq!(before_window[1].props, json!({ "title": "alpha" }));

    let window = open(cx, size(px(900.), px(600.))).await;
    activate(window, cx);
    window_update(window, cx, |window, cx| {
        ext.add(window, cx, "runtime", "tour.panel", "root", "children");
    });
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.set_hidden(window, cx, "a", true))
        .unwrap();
    assert_eq!(cx.read(shell::default_layout), before_window);

    window_update(window, cx, |window, cx| {
        ext.show_layout(window, cx, "tour.alt");
    });
    assert_eq!(cx.read(shell::default_layout), before_window);
}
