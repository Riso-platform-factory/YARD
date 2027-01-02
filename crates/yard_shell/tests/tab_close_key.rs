//! Contract tests for `yard::CloseTab` and its default key (`cmd-w` / `ctrl-w`).

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, InteractiveElement, IntoElement, ParentElement, Pixels, Render,
    SharedString, Styled, TestAppContext, VisualTestContext, Window, WindowHandle, WindowOptions,
    div, px, size,
};
use std::{cell::RefCell, rc::Rc};
use yard_layout::NodeId;
use yard_shell::{
    self as shell, ClosePage, Extension, ItemTabs, Items, Page, Shell, bind_default_keys,
    focused_node, inspect, new_shell, open_pages, selected_tab, text_input::TextInput,
    user_layer_len,
};
use yard_test::press_key;

#[cfg(target_os = "macos")]
const CLOSE_KEY: &str = "cmd-w";
#[cfg(not(target_os = "macos"))]
const CLOSE_KEY: &str = "ctrl-w";

#[cfg(target_os = "macos")]
const CLOSE_WINDOW_KEY: &str = "cmd-shift-w";
#[cfg(not(target_os = "macos"))]
const CLOSE_WINDOW_KEY: &str = "ctrl-shift-w";

fn id(value: &str) -> NodeId {
    NodeId::parse(value).unwrap()
}

struct Card {
    node: String,
    focus: FocusHandle,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        div()
            .id(SharedString::from(format!("card-{node}")))
            .debug_selector(move || format!("CARD-{node}"))
            .track_focus(&self.focus)
            .size_full()
    }
}

struct FieldCard {
    node: String,
    input: Entity<TextInput>,
}

impl Render for FieldCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        div()
            .id(SharedString::from(format!("field-card-{node}")))
            .debug_selector(move || format!("FIELD-{node}"))
            .size_full()
            .child(self.input.clone())
    }
}

struct TestModal {
    focus: FocusHandle,
}

impl Focusable for TestModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<DismissEvent> for TestModal {}
impl yard_ui::ModalView for TestModal {}

impl Render for TestModal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("modal-test")
            .debug_selector(|| "MODAL-TEST".into())
            .track_focus(&self.focus)
            .w(px(200.))
            .h(px(120.))
    }
}

struct DocItems {
    keys: Vec<SharedString>,
    closed: Rc<RefCell<Vec<SharedString>>>,
}

impl Items for DocItems {
    fn items(&self) -> Vec<SharedString> {
        self.keys.clone()
    }
}

impl ItemTabs for DocItems {
    fn close_item(&mut self, key: &SharedString, _: &mut Window, cx: &mut Context<Self>) {
        self.closed.borrow_mut().push(key.clone());
        if key.as_str() != "ada" {
            self.keys.retain(|item| item != key);
        }
        cx.notify();
    }

    fn new_item(&mut self, _: &mut Window, _: &mut Context<Self>) {}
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
    let open = cx.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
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
    cx.simulate_window_resize(window.into(), size(px(900.), px(600.)));
    draw(window, cx);
    window
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector}"))
}

fn dispatch_action(window: WindowHandle<Shell>, cx: &mut TestAppContext, name: &str) {
    let action = cx
        .update(|cx| cx.build_action(name, None))
        .unwrap_or_else(|_| panic!("missing action {name}"));
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| window.dispatch_action(action, cx))
        .unwrap();
    draw(window, cx);
}

fn register_base(cx: &mut App, ext: &Extension) {
    ext.register(cx, "tour.card", &[], |node, _, window, cx| {
        let focus = shell::focus_handle(window, cx, node.as_str())
            .unwrap()
            .tab_index(0)
            .tab_stop(true);
        cx.new(|_| Card {
            node: node.to_string(),
            focus,
        })
        .into()
    });
    ext.register(cx, "tour.required", &[], |node, _, window, cx| {
        let focus = shell::focus_handle(window, cx, node.as_str())
            .unwrap()
            .tab_index(0)
            .tab_stop(true);
        cx.new(|_| Card {
            node: node.to_string(),
            focus,
        })
        .into()
    });
    ext.require(cx, "tour.required");
    ext.register(cx, "tour.field", &[], |node, _, window, cx| {
        let input = cx.new(|cx| TextInput::new(window, cx).label("Title"));
        cx.new(|_| FieldCard {
            node: node.to_string(),
            input,
        })
        .into()
    });
}

#[gpui::test]
fn close_tab_action_closes_innermost_focused_tabs_container(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_base(cx, &ext);
        ext.place_root(cx, "outer", "yard.tabs");
        ext.place(cx, "inner", "yard.tabs", "outer", "children");
        ext.place(cx, "outer-other", "tour.card", "outer", "children");
        ext.place(cx, "in-a", "tour.card", "inner", "children");
        ext.place(cx, "in-b", "tour.card", "inner", "children");
        ext.place(cx, "in-c", "tour.card", "inner", "children");
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    let in_a = bounds(&mut visual, "CARD-in-a").center();
    visual.simulate_click(in_a, Default::default());
    draw(window, cx);
    assert_eq!(
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| focused_node(window, cx))
            .unwrap(),
        Some(id("in-a"))
    );

    // Key closes the inner selected tab, leaving outer intact.
    press_key(&mut visual, CLOSE_KEY);
    draw(window, cx);
    assert!(
        visual.update(|window, cx| !inspect(window, cx).iter().any(|n| n.id.as_str() == "in-a"))
    );
    assert!(
        visual.update(|window, cx| inspect(window, cx).iter().any(|n| n.id.as_str() == "inner"))
    );
    assert!(visual.update(|window, cx| {
        inspect(window, cx)
            .iter()
            .any(|n| n.id.as_str() == "outer-other")
    }));
    assert_eq!(
        visual.update(|window, cx| selected_tab(window, cx, "inner")),
        Some(id("in-b"))
    );

    // Action by name closes the next inner selected tab.
    dispatch_action(window, cx, "yard::CloseTab");
    assert!(
        visual.update(|window, cx| !inspect(window, cx).iter().any(|n| n.id.as_str() == "in-b"))
    );
    assert!(
        visual.update(|window, cx| inspect(window, cx).iter().any(|n| n.id.as_str() == "inner"))
    );
    assert_eq!(
        visual.update(|window, cx| selected_tab(window, cx, "inner")),
        Some(id("in-c"))
    );
}

#[gpui::test]
fn close_tab_works_with_focus_in_text_field_and_on_tabs_container(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_base(cx, &ext);
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "field", "tour.field", "tabs", "children");
        ext.place(cx, "second", "tour.card", "tabs", "children");
        ext.place(cx, "third", "tour.card", "tabs", "children");
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    // Focus in text field inside `field` tab.
    let field_center = bounds(&mut visual, "FIELD-field").center();
    visual.simulate_click(field_center, Default::default());
    draw(window, cx);
    assert_eq!(
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| focused_node(window, cx))
            .unwrap(),
        Some(id("field"))
    );
    press_key(&mut visual, CLOSE_KEY);
    draw(window, cx);
    assert!(
        visual.update(|window, cx| !inspect(window, cx).iter().any(|n| n.id.as_str() == "field"))
    );
    assert_eq!(
        visual.update(|window, cx| selected_tab(window, cx, "tabs")),
        Some(id("second"))
    );

    // Focus directly on the `tabs` container itself.
    let tabs_focus = visual
        .update(|window, cx| shell::node_focus_handle(window, cx, "tabs"))
        .expect("tabs container focus");
    // The next frame passes focus to the selected tab's control.
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            tabs_focus.focus(window, cx);
            assert_eq!(focused_node(window, cx), Some(id("tabs")));
            let key = gpui::Keystroke::parse_with_os(CLOSE_KEY, cx.platform_info().os)
                .unwrap()
                .with_simulated_ime();
            window.dispatch_keystroke(key, cx);
        })
        .unwrap();
    draw(window, cx);
    assert!(visual.update(|window, cx| {
        !inspect(window, cx)
            .iter()
            .any(|n| n.id.as_str() == "second")
    }));
    assert_eq!(
        visual.update(|window, cx| selected_tab(window, cx, "tabs")),
        Some(id("third"))
    );
}

#[gpui::test]
fn with_a_page_open_close_tab_closes_only_the_page(cx: &mut TestAppContext) {
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_base(cx, &ext);
        ext.register_page(cx, Page::new("settings").title("Settings"), |_, cx| {
            let focus = cx.focus_handle().tab_index(0).tab_stop(true);
            cx.new(|_| Card {
                node: "page".into(),
                focus,
            })
            .into()
        });
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "alpha", "tour.card", "tabs", "children");
        ext.place(cx, "beta", "tour.card", "tabs", "children");
        ext
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.open_page(window, cx, "settings"))
        .unwrap();
    draw(window, cx);
    assert_eq!(
        visual.update(|window, cx| open_pages(window, cx)),
        ["settings"]
    );

    press_key(&mut visual, CLOSE_KEY);
    draw(window, cx);
    assert!(
        visual
            .update(|window, cx| open_pages(window, cx))
            .is_empty(),
        "key must close the open page"
    );
    assert_eq!(
        visual.update(|window, cx| user_layer_len(window, cx)),
        0,
        "layout must not change"
    );
    assert!(
        visual.update(|window, cx| inspect(window, cx).iter().any(|n| n.id.as_str() == "alpha"))
    );
    assert_eq!(
        visual.update(|window, cx| selected_tab(window, cx, "tabs")),
        Some(id("alpha"))
    );
}

#[gpui::test]
fn with_a_modal_open_close_tab_does_nothing(cx: &mut TestAppContext) {
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_base(cx, &ext);
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "alpha", "tour.card", "tabs", "children");
        ext.place(cx, "beta", "tour.card", "tabs", "children");
        ext
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let alpha = bounds(&mut visual, "CARD-alpha").center();
    visual.simulate_click(alpha, Default::default());
    draw(window, cx);

    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.toggle_modal::<TestModal>(window, cx, |_, cx| TestModal {
                focus: cx.focus_handle().tab_index(0).tab_stop(true),
            });
        })
        .unwrap();
    draw(window, cx);
    assert!(visual.debug_bounds("MODAL-TEST").is_some());

    press_key(&mut visual, CLOSE_KEY);
    draw(window, cx);
    dispatch_action(window, cx, "yard::CloseTab");

    assert!(visual.debug_bounds("MODAL-TEST").is_some());
    assert!(
        visual.update(|window, cx| inspect(window, cx).iter().any(|n| n.id.as_str() == "alpha"))
    );
    assert_eq!(visual.update(|window, cx| user_layer_len(window, cx)), 0);
}

#[gpui::test]
fn focus_outside_tabs_or_required_tab_closes_nothing_and_not_outer_or_window(
    cx: &mut TestAppContext,
) {
    // 1. Focus outside every tabs container.
    {
        let mut app = cx.new_app();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_base(cx, &ext);
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "side", "tour.card", "root", "children");
            ext.place(cx, "tabs", "yard.tabs", "root", "children");
            ext.place(cx, "alpha", "tour.card", "tabs", "children");
        });
        let window = open_window(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        let side = bounds(&mut visual, "CARD-side").center();
        visual.simulate_click(side, Default::default());
        draw(window, &mut app);
        press_key(&mut visual, CLOSE_KEY);
        draw(window, &mut app);
        assert_eq!(app.read(|cx| cx.windows().len()), 1);
        assert!(
            visual.update(|window, cx| inspect(window, cx).iter().any(|n| n.id.as_str() == "side"))
        );
        assert!(
            visual
                .update(|window, cx| inspect(window, cx).iter().any(|n| n.id.as_str() == "alpha"))
        );
    }

    // 2. Required tab inside outer tabs: neither required nor outer nor window closes.
    {
        let mut app = cx.new_app();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_base(cx, &ext);
            ext.place_root(cx, "outer", "yard.tabs");
            ext.place(cx, "inner", "yard.tabs", "outer", "children");
            ext.place(cx, "outer-other", "tour.card", "outer", "children");
            ext.place(cx, "pinned", "tour.required", "inner", "children");
        });
        let window = open_window(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        let pinned = bounds(&mut visual, "CARD-pinned").center();
        visual.simulate_click(pinned, Default::default());
        draw(window, &mut app);
        press_key(&mut visual, CLOSE_KEY);
        draw(window, &mut app);
        assert_eq!(app.read(|cx| cx.windows().len()), 1);
        assert!(visual.update(|window, cx| {
            inspect(window, cx)
                .iter()
                .any(|n| n.id.as_str() == "pinned")
        }));
        assert!(
            visual
                .update(|window, cx| inspect(window, cx).iter().any(|n| n.id.as_str() == "inner"))
        );
        assert!(visual.update(|window, cx| {
            inspect(window, cx)
                .iter()
                .any(|n| n.id.as_str() == "outer-other")
        }));
        assert_eq!(visual.update(|window, cx| user_layer_len(window, cx)), 0);
    }
}

#[gpui::test]
fn close_tab_on_item_tab_asks_model_which_may_refuse(cx: &mut TestAppContext) {
    let closed = Rc::new(RefCell::new(Vec::<SharedString>::new()));
    let closed_in_model = closed.clone();
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_base(cx, &ext);
        let model = cx.new(|_| DocItems {
            keys: vec!["ada".into(), "bob".into()],
            closed: closed_in_model,
        });
        ext.provide_window(cx, model);
        ext.place_root(cx, "items", "yard.tabs");
        ext.item_tabs::<DocItems>(cx, "items");
        ext.place(cx, "doc", "tour.card", "items", "children");
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    // `ada` is refused by the model and stays.
    let ada = bounds(&mut visual, "CARD-doc@ada").center();
    visual.simulate_click(ada, Default::default());
    draw(window, cx);
    press_key(&mut visual, CLOSE_KEY);
    draw(window, cx);
    assert_eq!(*closed.borrow(), vec![SharedString::from("ada")]);
    assert!(visual.update(|window, cx| {
        inspect(window, cx)
            .iter()
            .any(|n| n.id.as_str() == "doc@ada")
    }));

    // `bob` is allowed by the model and closes.
    let bob_tab = bounds(&mut visual, "TAB-doc@bob").center();
    visual.simulate_click(bob_tab, Default::default());
    draw(window, cx);
    let bob = bounds(&mut visual, "CARD-doc@bob").center();
    visual.simulate_click(bob, Default::default());
    draw(window, cx);
    press_key(&mut visual, CLOSE_KEY);
    draw(window, cx);
    assert_eq!(
        *closed.borrow(),
        vec![SharedString::from("ada"), SharedString::from("bob")]
    );
    assert!(visual.update(|window, cx| {
        !inspect(window, cx)
            .iter()
            .any(|n| n.id.as_str() == "doc@bob")
    }));
}

#[gpui::test]
fn close_page_stays_as_action_without_default_key_and_close_window_key_still_works(
    cx: &mut TestAppContext,
) {
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        assert_eq!(
            cx.key_bindings()
                .borrow()
                .bindings_for_action(&ClosePage)
                .count(),
            0,
            "yard::ClosePage must have no default key"
        );
        let ext = Extension::new(cx, "tour").unwrap();
        register_base(cx, &ext);
        ext.register_page(cx, Page::new("one").title("One"), |_, cx| {
            let focus = cx.focus_handle().tab_index(0).tab_stop(true);
            cx.new(|_| Card {
                node: "page".into(),
                focus,
            })
            .into()
        });
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "alpha", "tour.card", "tabs", "children");
        ext
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.open_page(window, cx, "one"))
        .unwrap();
    draw(window, cx);
    visual.dispatch_action(ClosePage);
    draw(window, cx);
    assert!(
        visual
            .update(|window, cx| open_pages(window, cx))
            .is_empty(),
        "ClosePage action still closes the page"
    );
    assert_eq!(cx.read(|cx| cx.windows().len()), 1);

    press_key(&mut visual, CLOSE_WINDOW_KEY);
    cx.run_until_parked();
    assert!(
        cx.read(|cx| cx.windows().is_empty()),
        "{CLOSE_WINDOW_KEY} must still close the window"
    );
}
