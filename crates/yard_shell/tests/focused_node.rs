use gpui::{
    AppContext, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    TestAppContext,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

struct Card {
    node: String,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

/// A card whose view holds a control with its own focus handle.
struct ControlCard {
    node: String,
    control: gpui::FocusHandle,
}

impl gpui::Render for ControlCard {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
            .child(
                gpui::div()
                    .debug_selector(|| format!("CONTROL-{}", self.node))
                    .track_focus(&self.control)
                    .size_full(),
            )
    }
}

fn draw(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

/// Opens a window over the `tour.card` layout that `place` builds.
fn open_cards_app(
    cx: &mut TestAppContext,
    place: impl FnOnce(&mut gpui::App, &yard_shell::Extension),
) -> (yard_shell::Extension, gpui::WindowHandle<yard_shell::Shell>) {
    let ext = cx.update(|cx| {
        let ext = yard_shell::Extension::new(cx, "tour").unwrap();
        ext.register(cx, "tour.card", &[], |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
            })
            .into()
        });
        place(cx, &ext);
        ext
    });
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    cx.simulate_window_resize(window.into(), gpui::size(gpui::px(640.), gpui::px(480.)));
    draw(window, cx);
    (ext, window)
}

fn row_of_three(cx: &mut gpui::App, ext: &yard_shell::Extension) {
    ext.place_root(cx, "root", "yard.row");
    for node in ["a", "b", "c"] {
        ext.place(cx, node, "tour.card", "root", "children");
    }
}

/// The node the shell says has the focus, if any.
fn focused(visual: &mut gpui::VisualTestContext) -> Option<String> {
    visual.update(|window, cx| yard_shell::focused_node(window, cx).map(|node| node.to_string()))
}

/// `(is_focused, contains_focused)` for `node`, or `None` when it has no handle.
fn focus_flags(visual: &mut gpui::VisualTestContext, node: &str) -> Option<(bool, bool)> {
    visual.update(|window, cx| {
        yard_shell::node_focus_handle(window, cx, node).map(|handle| {
            (
                handle.is_focused(window),
                handle.contains_focused(window, cx),
            )
        })
    })
}

/// Clicks the center of the element with `selector` and returns its bounds.
fn click(
    visual: &mut gpui::VisualTestContext,
    selector: &'static str,
) -> gpui::Bounds<gpui::Pixels> {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
    bounds
}

#[gpui::test]
fn no_node_is_focused_when_the_window_opens(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (_, window) = open_cards_app(cx, row_of_three);
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    assert_eq!(focused(&mut visual), None);
}

#[gpui::test]
fn a_click_focuses_a_card_in_a_row(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (_, window) = open_cards_app(cx, row_of_three);
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-b");
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("b"));
    assert_eq!(focus_flags(&mut visual, "b"), Some((true, true)));
    click(&mut visual, "CARD-c");
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("c"));
    assert_eq!(focus_flags(&mut visual, "b"), Some((false, false)));
}

#[gpui::test]
fn containers_contain_the_focus_without_having_it(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (_, window) = open_cards_app(cx, |cx, ext| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.card", "root", "children");
        ext.place(cx, "right", "yard.column", "root", "children");
        for node in ["b", "c"] {
            ext.place(cx, node, "tour.card", "right", "children");
        }
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-c");
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("c"));
    assert_eq!(focus_flags(&mut visual, "c"), Some((true, true)));
    assert_eq!(focus_flags(&mut visual, "right"), Some((false, true)));
    assert_eq!(focus_flags(&mut visual, "root"), Some((false, true)));
    assert_eq!(focus_flags(&mut visual, "a"), Some((false, false)));
}

#[gpui::test]
fn a_click_on_the_tab_bar_focuses_the_tabs_node(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (_, window) = open_cards_app(cx, |cx, ext| {
        ext.place_root(cx, "tabs", "yard.tabs");
        for node in ["a", "b"] {
            ext.place(cx, node, "tour.card", "tabs", "children");
        }
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    let card = click(&mut visual, "CARD-a");
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
    assert_eq!(focus_flags(&mut visual, "tabs"), Some((false, true)));
    // The bar sits just above the selected card; its middle is outside every tab.
    visual.simulate_click(
        gpui::point(card.center().x, card.origin.y - gpui::px(1.)),
        gpui::Modifiers::default(),
    );
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("tabs"));
    assert_eq!(focus_flags(&mut visual, "a"), Some((false, false)));
}

#[gpui::test]
fn moving_the_focused_node_to_an_unselected_tab_focuses_the_container_it_left(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let (ext, window) = open_cards_app(cx, |cx, ext| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "left", "yard.tabs", "root", "children");
        ext.place(cx, "right", "yard.tabs", "root", "children");
        for (node, parent) in [("a", "left"), ("b", "left"), ("c", "right")] {
            ext.place(cx, node, "tour.card", parent, "children");
        }
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-a");
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
    // `a` keeps its view and stays shown, but `right` keeps `c` selected.
    visual.update(|window, cx| ext.move_node(window, cx, "a", "right", "children", usize::MAX));
    draw(window, cx);
    assert_eq!(focused(&mut visual), Some("left".into()));
}

#[gpui::test]
fn hiding_the_focused_node_focuses_the_next_card(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (ext, window) = open_cards_app(cx, row_of_three);
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-b");
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("b"));
    visual.update(|window, cx| ext.set_hidden(window, cx, "b", true));
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("c"));
    assert_eq!(focus_flags(&mut visual, "c"), Some((true, true)));
}

#[gpui::test]
fn removing_the_focused_node_focuses_the_next_card(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (ext, window) = open_cards_app(cx, row_of_three);
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-b");
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("b"));
    visual.update(|window, cx| ext.remove(window, cx, "b"));
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("c"));
    assert_eq!(focus_flags(&mut visual, "c"), Some((true, true)));
    assert_eq!(focus_flags(&mut visual, "b"), None);
}

#[gpui::test]
fn focus_handle_is_none_for_a_node_not_in_the_tree(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (_, window) = open_cards_app(cx, |cx, ext| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.card", "root", "children");
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    assert_eq!(focus_flags(&mut visual, "nope"), None);
    assert_eq!(focus_flags(&mut visual, "a"), Some((false, false)));
}

#[gpui::test]
fn focus_handle_is_none_for_a_hidden_node(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (ext, window) = open_cards_app(cx, row_of_three);
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    assert_eq!(focus_flags(&mut visual, "b"), Some((false, false)));
    visual.update(|window, cx| ext.set_hidden(window, cx, "b", true));
    draw(window, cx);
    assert_eq!(focus_flags(&mut visual, "b"), None);
}

#[gpui::test]
fn a_control_inside_a_card_keeps_the_focus(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let control: Rc<RefCell<Option<gpui::FocusHandle>>> = Rc::new(RefCell::new(None));
    let captured = control.clone();
    let (_, window) = open_cards_app(cx, move |cx, ext| {
        ext.register(cx, "tour.control", &[], move |node, _, _, cx| {
            let captured = captured.clone();
            cx.new(|cx| {
                let handle = cx.focus_handle();
                *captured.borrow_mut() = Some(handle.clone());
                ControlCard {
                    node: node.to_string(),
                    control: handle,
                }
            })
            .into()
        });
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.control", "root", "children");
    });
    let control = control.borrow().clone().unwrap();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CONTROL-a");
    draw(window, cx);
    draw(window, cx);
    visual.update(|window, cx| {
        assert!(control.is_focused(window));
        assert_eq!(window.focused(cx).as_ref(), Some(&control));
    });
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
    assert_eq!(focus_flags(&mut visual, "a"), Some((false, true)));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FocusOwner {
    Shell,
    Taken,
    Component,
}

struct FocusOwnerCard {
    node: String,
    owner: Rc<Cell<FocusOwner>>,
    control: gpui::FocusHandle,
}

impl gpui::Render for FocusOwnerCard {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let control = gpui::div()
            .id("separate-control")
            .role(gpui::Role::Group)
            .track_focus(&self.control)
            .debug_selector(|| "OWNERSHIP-CONTROL".into())
            .size(gpui::px(32.));
        let mut target = gpui::div()
            .id("component-focus")
            .role(gpui::Role::Group)
            .size(gpui::px(32.));
        if self.owner.get() != FocusOwner::Shell {
            let handle = yard_shell::focus_handle(window, cx, &self.node).unwrap();
            if self.owner.get() == FocusOwner::Component {
                target = target.track_focus(&handle);
            }
        }
        gpui::div()
            .debug_selector(|| "OWNERSHIP-CARD".into())
            .size_full()
            .flex()
            .child(control)
            .child(target)
    }
}

#[gpui::test]
fn taking_focus_releases_the_wrapper_in_the_same_frame(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let owner = Rc::new(Cell::new(FocusOwner::Shell));
    let card_owner = owner.clone();
    let (_, window) = open_cards_app(cx, move |cx, ext| {
        ext.register(cx, "tour.focus_owner", &[], move |node, _, _, cx| {
            cx.new(|cx| FocusOwnerCard {
                node: node.to_string(),
                owner: card_owner.clone(),
                control: cx.focus_handle(),
            })
            .into()
        });
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.focus_owner", "root", "children");
        ext.place(cx, "b", "tour.card", "root", "children");
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "OWNERSHIP-CONTROL");
    draw(window, cx);
    let handle =
        visual.update(|window, cx| yard_shell::node_focus_handle(window, cx, "a").unwrap());
    assert!(visual.update(|window, cx| handle.contains_focused(window, cx)));

    // Leave the taken handle untracked for this frame to detect any residual
    // wrapper registration in the keyboard dispatch tree.
    owner.set(FocusOwner::Taken);
    draw(window, cx);
    assert!(!visual.update(|window, cx| handle.contains_focused(window, cx)));

    owner.set(FocusOwner::Component);
    draw(window, cx);
    click(&mut visual, "OWNERSHIP-CARD");
    draw(window, cx);
    assert!(visual.update(|window, _| handle.is_focused(window)));
    assert!(visual.update(|window, cx| window.is_action_available(&yard_shell::Hide, cx)));
    visual.dispatch_action(yard_shell::Hide);
    assert!(visual.update(|window, cx| yard_shell::is_hidden(window, cx, "a")));
}
