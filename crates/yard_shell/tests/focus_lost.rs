use gpui::{
    AppContext, DismissEvent, EventEmitter, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, Render, Role, StatefulInteractiveElement, Styled, TestAppContext,
    VisualTestContext, Window, WindowHandle, WindowOptions, div, px, size,
};
use std::{cell::Cell, rc::Rc};
use yard_layout::NodeId;
use yard_shell::{Extension, Shell};

gpui::actions!(focus_lost_test, [ListPing]);

struct ListCard {
    node: String,
    focus: FocusHandle,
    buttons: Vec<(&'static str, FocusHandle)>,
    pings: Rc<Cell<usize>>,
}

impl ListCard {
    fn new(
        node: String,
        focus: FocusHandle,
        pings: Rc<Cell<usize>>,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let buttons = ["row-0", "row-1"]
            .into_iter()
            .map(|id| (id, cx.focus_handle().tab_index(0).tab_stop(true)))
            .collect();
        Self {
            node,
            focus,
            buttons,
            pings,
        }
    }

    fn remove_first(&mut self, cx: &mut gpui::Context<Self>) {
        self.buttons.remove(0);
        cx.notify();
    }
}

impl Render for ListCard {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        let pings = self.pings.clone();
        div()
            .id(self.node.clone())
            .key_context("TestList")
            .track_focus(&self.focus)
            .debug_selector(move || format!("CARD-{node}"))
            .size_full()
            .flex()
            .flex_col()
            .on_action(move |_: &ListPing, _, _| pings.set(pings.get() + 1))
            .children(self.buttons.iter().map(|(label, handle)| {
                let label = *label;
                let handle = handle.clone();
                div()
                    .id(label)
                    .track_focus(&handle)
                    .debug_selector(move || label.to_string())
                    .h(px(28.))
                    .w(px(120.))
                    .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                        handle.focus(window, cx);
                        cx.stop_propagation();
                    })
                    .child(label)
            }))
    }
}

struct PlainCard {
    node: String,
    focus: FocusHandle,
}

impl Render for PlainCard {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        div()
            .id(self.node.clone())
            .track_focus(&self.focus)
            .debug_selector(move || format!("CARD-{node}"))
            .size_full()
    }
}

struct RemovableModal {
    focus: FocusHandle,
    buttons: Vec<(&'static str, FocusHandle)>,
}

impl RemovableModal {
    fn new(cx: &mut gpui::Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let buttons = ["modal-btn-0", "modal-btn-1"]
            .into_iter()
            .map(|id| (id, cx.focus_handle().tab_index(0).tab_stop(true)))
            .collect();
        Self { focus, buttons }
    }

    fn remove_first(&mut self, cx: &mut gpui::Context<Self>) {
        self.buttons.remove(0);
        cx.notify();
    }
}

impl Focusable for RemovableModal {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<DismissEvent> for RemovableModal {}

impl yard_ui::ModalView for RemovableModal {}

impl Render for RemovableModal {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .id("removable-modal")
            .role(Role::Dialog)
            .aria_label("removable-modal")
            .debug_selector(|| "MODAL-REMOVABLE".to_string())
            .track_focus(&self.focus)
            .w(px(240.))
            .h(px(120.))
            .children(self.buttons.iter().map(|(label, handle)| {
                let label = *label;
                let handle = handle.clone();
                div()
                    .id(label)
                    .track_focus(&handle)
                    .debug_selector(move || label.to_string())
                    .h(px(28.))
                    .w(px(120.))
                    .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                        handle.focus(window, cx);
                        cx.stop_propagation();
                    })
                    .child(label)
            }))
    }
}

fn id(name: &str) -> NodeId {
    NodeId::parse(name).unwrap()
}

fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

#[gpui::test]
fn removing_a_focused_button_keeps_the_focus_in_its_node(cx: &mut TestAppContext) {
    let pings = Rc::new(Cell::new(0));
    let card_entity: Rc<std::cell::RefCell<Option<gpui::Entity<ListCard>>>> = Default::default();
    let window = {
        let pings = pings.clone();
        let card_entity = card_entity.clone();
        cx.update(|cx| {
            yard_ui::init(cx);
            let host = Extension::new(cx, "tour").unwrap();
            host.bind_keys(cx, &[("f9", Box::new(ListPing), "TestList")]);
            host.register(cx, "tour.list", &[], move |node, _, _, cx| {
                let focus = yard_shell::focus_handle(cx, node.as_str())
                    .expect("node focus handle")
                    .tab_index(0)
                    .tab_stop(true);
                let entity = cx.new(|cx| ListCard::new(node.to_string(), focus, pings.clone(), cx));
                *card_entity.borrow_mut() = Some(entity.clone());
                entity.into()
            });
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "a", "tour.list", "root", "children");
            cx.open_window(WindowOptions::default(), yard_shell::new_shell)
                .unwrap()
        })
    };
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    draw(window, cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    let row0 = visual.debug_bounds("row-0").expect("row-0 bounds").center();
    visual.simulate_mouse_down(row0, gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_up(row0, gpui::MouseButton::Left, Default::default());
    draw(window, cx);
    assert_eq!(
        visual.update(|window, cx| yard_shell::focused_node(window, cx)),
        Some(id("a"))
    );

    let entity = card_entity.borrow().clone().unwrap();
    cx.update(|cx| entity.update(cx, |card, cx| card.remove_first(cx)));
    draw(window, cx);
    assert_eq!(
        visual.update(|window, cx| yard_shell::focused_node(window, cx)),
        Some(id("a")),
        "removing a focused button inside a node must keep focus in that node"
    );

    visual.simulate_keystrokes("f9");
    draw(window, cx);
    assert_eq!(
        pings.get(),
        1,
        "the node's key binding must still run after its focused button is removed"
    );
}

// Guard: when the whole focused node is removed, focus returns to the window
// root and is never placed on a `yard.row`, `yard.column`, or `yard.tabs` container.
#[gpui::test]
fn removing_the_whole_focused_node_still_returns_to_the_window(cx: &mut TestAppContext) {
    for container in ["yard.row", "yard.column", "yard.tabs"] {
        let mut app = cx.new_app();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            let host = Extension::new(cx, "tour").unwrap();
            host.register(cx, "tour.plain", &[], |node, _, _, cx| {
                let focus = yard_shell::focus_handle(cx, node.as_str())
                    .expect("node focus handle")
                    .tab_index(0)
                    .tab_stop(true);
                let node = node.to_string();
                cx.new(|_| PlainCard { node, focus }).into()
            });
            host.place_root(cx, "root", container);
            host.place(cx, "a", "tour.plain", "root", "children");
            host.place(cx, "b", "tour.plain", "root", "children");
            host
        });
        let window = app.update(|cx| {
            cx.open_window(WindowOptions::default(), yard_shell::new_shell)
                .unwrap()
        });
        app.simulate_window_resize(window.into(), size(px(800.), px(600.)));
        draw(window, &mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);

        let container_handle = visual.update(|_, cx| yard_shell::node_focus_handle(cx, "root"));
        let card_a = visual
            .debug_bounds("CARD-a")
            .expect("CARD-a bounds")
            .center();
        visual.simulate_click(card_a, Default::default());
        draw(window, &mut app);
        assert_eq!(
            visual.update(|window, cx| yard_shell::focused_node(window, cx)),
            Some(id("a")),
            "{container}"
        );

        app.update(|cx| ext.remove(cx, "a"));
        draw(window, &mut app);
        let (focused_node, focused_handle) =
            visual.update(|window, cx| (yard_shell::focused_node(window, cx), window.focused(cx)));
        assert_eq!(
            focused_node, None,
            "removing whole node from {container} must return focus to the window root"
        );
        assert!(focused_handle.is_some(), "{container}");
        if let Some(container_handle) = container_handle {
            assert_ne!(
                focused_handle.as_ref(),
                Some(&container_handle),
                "focus must never be put on the {container} container"
            );
        }
    }
}

// Guard: while a modal is open, removing a focused control inside it keeps focus in the modal.
#[gpui::test]
fn a_removed_control_in_a_modal_stays_in_the_modal(cx: &mut TestAppContext) {
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        let host = Extension::new(cx, "tour").unwrap();
        host.register(cx, "tour.plain", &[], |node, _, _, cx| {
            let focus = yard_shell::focus_handle(cx, node.as_str())
                .expect("node focus handle")
                .tab_index(0)
                .tab_stop(true);
            let node = node.to_string();
            cx.new(|_| PlainCard { node, focus }).into()
        });
        host.place_root(cx, "root", "yard.row");
        host.place(cx, "a", "tour.plain", "root", "children");
        host
    });
    let window = cx.update(|cx| {
        cx.open_window(WindowOptions::default(), yard_shell::new_shell)
            .unwrap()
    });
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    draw(window, cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    let card_a = visual
        .debug_bounds("CARD-a")
        .expect("CARD-a bounds")
        .center();
    visual.simulate_click(card_a, Default::default());
    draw(window, cx);

    let modal_cell: Rc<std::cell::RefCell<Option<gpui::Entity<RemovableModal>>>> =
        Default::default();
    let modal_focus = gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            let modal_cell = modal_cell.clone();
            let mut out = None;
            ext.toggle_modal::<RemovableModal>(window, cx, |_, cx| {
                let modal = RemovableModal::new(cx);
                out = Some(modal.focus.clone());
                *modal_cell.borrow_mut() = Some(cx.entity().clone());
                modal
            });
            out.unwrap()
        })
        .unwrap();
    draw(window, cx);

    let btn0 = visual
        .debug_bounds("modal-btn-0")
        .expect("modal-btn-0 bounds")
        .center();
    visual.simulate_mouse_down(btn0, gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_up(btn0, gpui::MouseButton::Left, Default::default());
    draw(window, cx);
    assert!(visual.update(|window, cx| {
        window
            .focused(cx)
            .is_some_and(|focused| modal_focus.contains(&focused, window))
    }));

    let entity = modal_cell.borrow().clone().unwrap();
    cx.update(|cx| entity.update(cx, |modal, cx| modal.remove_first(cx)));
    draw(window, cx);

    let stayed_in_modal = visual.update(|window, cx| {
        window
            .focused(cx)
            .is_some_and(|focused| modal_focus.contains(&focused, window))
    });
    assert!(
        stayed_in_modal,
        "removing a focused control inside a modal must keep focus inside the modal"
    );
    assert_eq!(
        visual.update(|window, cx| yard_shell::focused_node(window, cx)),
        None
    );
}
