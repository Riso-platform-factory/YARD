use gpui::{
    AppContext, DismissEvent, EventEmitter, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, Render, Role, StatefulInteractiveElement, Styled, TestAppContext,
    VisualTestContext, Window, WindowHandle, WindowOptions, div, px, size,
};
use std::{cell::Cell, rc::Rc};
use yard_layout::NodeId;
use yard_shell::{Bars, Extension, Hide, Shell, SideBar, View, configure_bars, side_bar_state};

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
        let slot = cx.update(|cx| {
            yard_ui::init(cx);
            let host = Extension::new(cx, "tour").unwrap();
            host.bind_keys(cx, &[("f9", Box::new(ListPing), "TestList")]);
            host.register(cx, "tour.list", &[], move |node, _, window, cx| {
                let focus = yard_shell::focus_handle(window, cx, node.as_str())
                    .expect("node focus handle")
                    .tab_index(0)
                    .tab_stop(true);
                let entity = cx.new(|cx| ListCard::new(node.to_string(), focus, pings.clone(), cx));
                *card_entity.borrow_mut() = Some(entity.clone());
                entity.into()
            });
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "a", "tour.list", "root", "children");
            let task = cx.open_window(WindowOptions::default(), yard_shell::new_shell);
            let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let out = slot.clone();
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
            slot
        });
        cx.run_until_parked();
        slot.borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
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

struct SideControlPanel {
    focus: FocusHandle,
}

impl Render for SideControlPanel {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        div()
            .id("side-control")
            .track_focus(&self.focus)
            .debug_selector(|| "SIDE-CONTROL".to_string())
            .size(px(120.))
            .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                focus.focus(window, cx);
                cx.stop_propagation();
            })
            .child("Side")
    }
}

type EntityCell<T> = Rc<std::cell::RefCell<Option<gpui::Entity<T>>>>;
type HandleCell = Rc<std::cell::RefCell<Option<FocusHandle>>>;

fn open_plain_layout(
    cx: &mut TestAppContext,
    place: impl FnOnce(&mut gpui::App, &Extension),
) -> (Extension, WindowHandle<Shell>, VisualTestContext) {
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        let host = Extension::new(cx, "tour").unwrap();
        host.register(cx, "tour.plain", &[], |node, _, window, cx| {
            let focus = yard_shell::focus_handle(window, cx, node.as_str())
                .expect("node focus handle")
                .tab_index(0)
                .tab_stop(true);
            let node = node.to_string();
            cx.new(|_| PlainCard { node, focus }).into()
        });
        place(cx, &host);
        host
    });
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(WindowOptions::default(), yard_shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    draw(window, cx);
    let visual = VisualTestContext::from_window(window.into(), cx);
    (ext, window, visual)
}

fn click_selector(visual: &mut VisualTestContext, selector: &'static str) {
    let center = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} bounds"))
        .center();
    visual.simulate_click(center, Default::default());
}

#[gpui::test]
fn hiding_a_focused_node_moves_focus_to_its_neighbour_or_container(cx: &mut TestAppContext) {
    // Middle/start in a row -> next shown sibling.
    {
        let mut app = cx.new_app();
        let (_, window, mut visual) = open_plain_layout(&mut app, |cx, host| {
            host.place_root(cx, "root", "yard.row");
            for node in ["a", "b", "c"] {
                host.place(cx, node, "tour.plain", "root", "children");
            }
        });
        click_selector(&mut visual, "CARD-a");
        draw(window, &mut app);
        visual.dispatch_action(Hide);
        draw(window, &mut app);
        assert!(visual.update(|window, cx| yard_shell::is_hidden(window, cx, "a")));
        assert_eq!(
            visual.update(|window, cx| yard_shell::focused_node(window, cx)),
            Some(id("b")),
            "hiding the first node in a row moves focus to the next node"
        );
    }

    // End of a row -> previous shown sibling.
    {
        let mut app = cx.new_app();
        let (_, window, mut visual) = open_plain_layout(&mut app, |cx, host| {
            host.place_root(cx, "root", "yard.row");
            for node in ["a", "b", "c"] {
                host.place(cx, node, "tour.plain", "root", "children");
            }
        });
        click_selector(&mut visual, "CARD-c");
        draw(window, &mut app);
        visual.dispatch_action(Hide);
        draw(window, &mut app);
        assert!(visual.update(|window, cx| yard_shell::is_hidden(window, cx, "c")));
        assert_eq!(
            visual.update(|window, cx| yard_shell::focused_node(window, cx)),
            Some(id("b")),
            "hiding the last node in a row moves focus to the previous node"
        );
    }

    // Only child in a nested row -> nearest shown node around, passing into a row's first child.
    {
        let mut app = cx.new_app();
        let (_, window, mut visual) = open_plain_layout(&mut app, |cx, host| {
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "mid", "yard.row", "root", "children");
            host.place(cx, "a", "tour.plain", "mid", "children");
            host.place(cx, "side_row", "yard.row", "root", "children");
            host.place(cx, "x", "tour.plain", "side_row", "children");
            host.place(cx, "y", "tour.plain", "side_row", "children");
        });
        click_selector(&mut visual, "CARD-a");
        draw(window, &mut app);
        visual.dispatch_action(Hide);
        draw(window, &mut app);
        assert!(visual.update(|window, cx| yard_shell::is_hidden(window, cx, "a")));
        assert_eq!(
            visual.update(|window, cx| yard_shell::focused_node(window, cx)),
            Some(id("x")),
            "hiding the only child climbs to the nearest sibling and enters a row"
        );
    }

    // Inside a tabs container -> the tabs container takes focus itself.
    {
        let mut app = cx.new_app();
        let (_, window, mut visual) = open_plain_layout(&mut app, |cx, host| {
            host.place_root(cx, "tabs", "yard.tabs");
            host.place(cx, "a", "tour.plain", "tabs", "children");
            host.place(cx, "b", "tour.plain", "tabs", "children");
        });
        click_selector(&mut visual, "CARD-a");
        draw(window, &mut app);
        visual.dispatch_action(Hide);
        draw(window, &mut app);
        assert!(visual.update(|window, cx| yard_shell::is_hidden(window, cx, "a")));
        assert_eq!(
            visual.update(|window, cx| yard_shell::focused_node(window, cx)),
            Some(id("b")),
            "hiding a tab inside yard.tabs moves focus to the tabs container"
        );
    }
}

#[gpui::test]
fn removing_the_focused_node_moves_focus_the_same_way(cx: &mut TestAppContext) {
    // Row start -> next, then row end -> previous.
    {
        let mut app = cx.new_app();
        let (ext, window, mut visual) = open_plain_layout(&mut app, |cx, host| {
            host.place_root(cx, "root", "yard.row");
            for node in ["a", "b", "c"] {
                host.place(cx, node, "tour.plain", "root", "children");
            }
        });
        click_selector(&mut visual, "CARD-a");
        draw(window, &mut app);
        visual.update(|window, cx| ext.remove(window, cx, "a"));
        draw(window, &mut app);
        assert_eq!(
            visual.update(|window, cx| yard_shell::focused_node(window, cx)),
            Some(id("b")),
            "removing the first node in a row moves focus to the next node"
        );

        click_selector(&mut visual, "CARD-c");
        draw(window, &mut app);
        visual.update(|window, cx| ext.remove(window, cx, "c"));
        draw(window, &mut app);
        assert_eq!(
            visual.update(|window, cx| yard_shell::focused_node(window, cx)),
            Some(id("b")),
            "removing the last node in a row moves focus to the previous node"
        );
    }

    // Column -> next shown sibling.
    {
        let mut app = cx.new_app();
        let (ext, window, mut visual) = open_plain_layout(&mut app, |cx, host| {
            host.place_root(cx, "root", "yard.column");
            host.place(cx, "a", "tour.plain", "root", "children");
            host.place(cx, "b", "tour.plain", "root", "children");
        });
        click_selector(&mut visual, "CARD-a");
        draw(window, &mut app);
        visual.update(|window, cx| ext.remove(window, cx, "a"));
        draw(window, &mut app);
        assert_eq!(
            visual.update(|window, cx| yard_shell::focused_node(window, cx)),
            Some(id("b")),
            "removing the first node in a column moves focus to the next node"
        );
    }

    // Only child in a nested column -> climbs to sibling row and passes to its first shown child.
    {
        let mut app = cx.new_app();
        let (ext, window, mut visual) = open_plain_layout(&mut app, |cx, host| {
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "mid", "yard.column", "root", "children");
            host.place(cx, "a", "tour.plain", "mid", "children");
            host.place(cx, "side_col", "yard.column", "root", "children");
            host.place(cx, "x", "tour.plain", "side_col", "children");
            host.place(cx, "y", "tour.plain", "side_col", "children");
        });
        click_selector(&mut visual, "CARD-a");
        draw(window, &mut app);
        visual.update(|window, cx| ext.remove(window, cx, "a"));
        draw(window, &mut app);
        assert_eq!(
            visual.update(|window, cx| yard_shell::focused_node(window, cx)),
            Some(id("x")),
            "removing the only child climbs to the nearest sibling and enters a column"
        );
    }

    // Inside a tabs container -> the tabs container takes focus itself.
    {
        let mut app = cx.new_app();
        let (ext, window, mut visual) = open_plain_layout(&mut app, |cx, host| {
            host.place_root(cx, "tabs", "yard.tabs");
            host.place(cx, "a", "tour.plain", "tabs", "children");
            host.place(cx, "b", "tour.plain", "tabs", "children");
        });
        click_selector(&mut visual, "CARD-a");
        draw(window, &mut app);
        visual.update(|window, cx| ext.remove(window, cx, "a"));
        draw(window, &mut app);
        assert_eq!(
            visual.update(|window, cx| yard_shell::focused_node(window, cx)),
            Some(id("b")),
            "removing a tab inside yard.tabs moves focus to the tabs container"
        );
    }
}

#[gpui::test]
fn pressing_hide_twice_hides_two_nodes(cx: &mut TestAppContext) {
    let (_, window, mut visual) = open_plain_layout(cx, |cx, host| {
        host.place_root(cx, "root", "yard.row");
        for node in ["a", "b", "c"] {
            host.place(cx, node, "tour.plain", "root", "children");
        }
    });
    click_selector(&mut visual, "CARD-a");
    draw(window, cx);
    visual.dispatch_action(Hide);
    draw(window, cx);
    visual.dispatch_action(Hide);
    draw(window, cx);
    assert!(visual.update(|window, cx| yard_shell::is_hidden(window, cx, "a")));
    assert!(visual.update(|window, cx| yard_shell::is_hidden(window, cx, "b")));
    assert!(!visual.update(|window, cx| yard_shell::is_hidden(window, cx, "c")));
    assert_eq!(
        visual.update(|window, cx| yard_shell::focused_node(window, cx)),
        Some(id("c"))
    );
}

#[gpui::test]
fn closing_a_focused_side_bar_returns_focus_to_the_body_control(cx: &mut TestAppContext) {
    let pings = Rc::new(Cell::new(0));
    let card_entity: EntityCell<ListCard> = Default::default();
    let side_focus: HandleCell = Default::default();
    let window = {
        let pings = pings.clone();
        let card_entity = card_entity.clone();
        let side_focus = side_focus.clone();
        let slot = cx.update(|cx| {
            yard_ui::init(cx);
            configure_bars(cx, Bars::default().open_at_first(SideBar::Left));
            let host = Extension::new(cx, "tour").unwrap();
            host.register(cx, "tour.list", &[], move |node, _, window, cx| {
                let focus = yard_shell::focus_handle(window, cx, node.as_str())
                    .expect("node focus handle")
                    .tab_index(0)
                    .tab_stop(true);
                let entity = cx.new(|cx| ListCard::new(node.to_string(), focus, pings.clone(), cx));
                *card_entity.borrow_mut() = Some(entity.clone());
                entity.into()
            });
            host.register_view(
                cx,
                View::new("explorer").at(SideBar::Left).title("Explorer"),
                move |_, cx| {
                    let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                    *side_focus.borrow_mut() = Some(focus.clone());
                    cx.new(|_| SideControlPanel { focus }).into()
                },
            );
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "a", "tour.list", "root", "children");
            let task = cx.open_window(WindowOptions::default(), yard_shell::new_shell);
            let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let out = slot.clone();
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
            slot
        });
        cx.run_until_parked();
        slot.borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(900.), px(600.)));
    draw(window, cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    let row1_handle = cx.read(|cx| {
        card_entity.borrow().as_ref().unwrap().read(cx).buttons[1]
            .1
            .clone()
    });
    let side_handle = side_focus.borrow().clone().unwrap();

    // Focus the second control in the body node.
    click_selector(&mut visual, "row-1");
    draw(window, cx);
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(row1_handle.clone())
    );
    assert_eq!(
        visual.update(|window, cx| yard_shell::focused_node(window, cx)),
        Some(id("a"))
    );

    // Move focus into the left side bar.
    click_selector(&mut visual, "SIDE-CONTROL");
    draw(window, cx);
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(side_handle)
    );
    assert_eq!(
        visual.update(|window, cx| yard_shell::focused_node(window, cx)),
        None
    );

    // Closing the side bar restores focus to the control that last had it in the body.
    click_selector(&mut visual, "yard-toggle-left");
    draw(window, cx);
    assert_eq!(
        visual
            .update(|window, cx| side_bar_state(window, cx, SideBar::Left).map(|state| state.open)),
        Some(false)
    );
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(row1_handle),
        "closing a focused side bar must restore focus to the body's last focused control"
    );
    assert_eq!(
        visual.update(|window, cx| yard_shell::focused_node(window, cx)),
        Some(id("a"))
    );
}

// Guard: while a modal is open, removing a focused control inside it keeps focus in the modal.
#[gpui::test]
fn a_removed_control_in_a_modal_stays_in_the_modal(cx: &mut TestAppContext) {
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        let host = Extension::new(cx, "tour").unwrap();
        host.register(cx, "tour.plain", &[], |node, _, window, cx| {
            let focus = yard_shell::focus_handle(window, cx, node.as_str())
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
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(WindowOptions::default(), yard_shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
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
            let slot = modal_cell.clone();
            ext.toggle_modal::<RemovableModal>(window, cx, move |_, cx| {
                let modal = RemovableModal::new(cx);
                *slot.borrow_mut() = Some(cx.entity());
                modal
            });
            modal_cell.borrow().as_ref().unwrap().read(cx).focus.clone()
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
