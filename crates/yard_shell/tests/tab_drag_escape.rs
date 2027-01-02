use gpui::{
    AppContext, DismissEvent, EventEmitter, FocusHandle, Focusable, InteractiveElement,
    IntoElement, MouseButton, ParentElement, Render, Role, StatefulInteractiveElement, Styled,
    TestAppContext, VisualTestContext, Window, WindowHandle, WindowOptions, div, point, px, size,
};
use std::{cell::RefCell, rc::Rc};
use yard_layout::NodeId;
use yard_shell::{Bar, Click, Extension, Item, Shell};
use yard_ui::IconName;

type CardBox = Rc<RefCell<Option<gpui::Bounds<gpui::Pixels>>>>;

struct Card {
    node: String,
    bounds: CardBox,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        let bounds_cell = self.bounds.clone();
        div()
            .size_full()
            .debug_selector(move || format!("CARD-{node}"))
            .child(
                gpui::canvas(
                    move |bounds, _, _| *bounds_cell.borrow_mut() = Some(bounds),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
    }
}

struct PopupPanel {
    focus: FocusHandle,
}

impl Focusable for PopupPanel {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<DismissEvent> for PopupPanel {}

impl Render for PopupPanel {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .id("drag-popup-panel")
            .track_focus(&self.focus)
            .w(px(120.))
            .h(px(60.))
    }
}

struct TestModal {
    focus: FocusHandle,
}

impl Focusable for TestModal {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<DismissEvent> for TestModal {}

impl yard_ui::ModalView for TestModal {}

impl Render for TestModal {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .id("escape-test-modal")
            .role(Role::Dialog)
            .aria_label("escape-test-modal")
            .debug_selector(|| "MODAL-TEST".to_string())
            .track_focus(&self.focus)
            .w(px(200.))
            .h(px(100.))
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

fn setup_two_tabs(cx: &mut TestAppContext, with_popup: bool) -> (Extension, CardBox) {
    let c_bounds = CardBox::default();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, yard_shell::Bars::default());
        let host = Extension::new(cx, "tour").unwrap();
        let c_bounds = c_bounds.clone();
        host.register(cx, "tour.card", &[], move |node, _, _, cx| {
            let bounds = if node.as_str() == "c" {
                c_bounds.clone()
            } else {
                CardBox::default()
            };
            cx.new(|_| Card {
                node: node.to_string(),
                bounds,
            })
            .into()
        });
        host.place_root(cx, "root", "yard.row");
        host.place(cx, "left", "yard.tabs", "root", "children");
        host.place(cx, "right", "yard.tabs", "root", "children");
        host.place(cx, "a", "tour.card", "left", "children");
        host.place(cx, "b", "tour.card", "left", "children");
        host.place(cx, "c", "tour.card", "right", "children");
        host.place(cx, "d", "tour.card", "right", "children");
        if with_popup {
            host.register_item(
                cx,
                Item::new("tab-popup")
                    .at(Bar::tabs("left"))
                    .icon(IconName::Check.into())
                    .tooltip("Popup")
                    .on_click(Click::popup(|_, cx| {
                        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                        cx.new(|_| PopupPanel { focus }).into()
                    })),
            );
        }
        host
    });
    (ext, c_bounds)
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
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
    cx.simulate_window_resize(window.into(), size(px(1200.), px(600.)));
    draw(window, cx);
    window
}

fn overlay_count(visual: &mut VisualTestContext) -> usize {
    [
        "DROP-OVERLAY-left",
        "DROP-OVERLAY-right",
        "DROP-OVERLAY-top",
        "DROP-OVERLAY-bottom",
        "DROP-OVERLAY-center",
    ]
    .into_iter()
    .filter(|selector| visual.debug_bounds(selector).is_some())
    .count()
}

fn tree_snapshot(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
) -> Vec<(String, usize, Option<String>)> {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            yard_shell::inspect(window, cx)
                .into_iter()
                .map(|node| {
                    (
                        node.id.to_string(),
                        node.depth,
                        node.slot.map(|slot| slot.to_string()),
                    )
                })
                .collect()
        })
        .unwrap()
}

fn start_drag_to_c_right_edge(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    c_bounds: &CardBox,
) -> gpui::Point<gpui::Pixels> {
    let start = visual.debug_bounds("TAB-a").expect("TAB-a bounds").center();
    let c_rect = c_bounds.borrow().expect("card c bounds");
    let target = point(c_rect.right() - px(10.), c_rect.center().y);
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(start.x + px(5.), start.y),
        MouseButton::Left,
        Default::default(),
    );
    draw(window, cx);
    visual.simulate_mouse_move(target, MouseButton::Left, Default::default());
    draw(window, cx);
    assert!(
        visual.debug_bounds("DROP-OVERLAY-right").is_some(),
        "expected DROP-OVERLAY-right while dragging over c's right edge"
    );
    target
}

#[gpui::test]
fn escape_cancels_a_tab_drag(cx: &mut TestAppContext) {
    let (_ext, c_bounds) = setup_two_tabs(cx, false);
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let before_tree = tree_snapshot(window, cx);
    let before_left = visual.update(|window, cx| yard_shell::selected_tab(window, cx, "left"));
    let before_right = visual.update(|window, cx| yard_shell::selected_tab(window, cx, "right"));

    let target = start_drag_to_c_right_edge(window, cx, &mut visual, &c_bounds);
    visual.simulate_keystrokes("escape");
    draw(window, cx);
    assert_eq!(
        overlay_count(&mut visual),
        0,
        "escape must clear the drop overlay"
    );
    visual.simulate_mouse_up(target, MouseButton::Left, Default::default());
    draw(window, cx);

    assert_eq!(overlay_count(&mut visual), 0);
    assert_eq!(tree_snapshot(window, cx), before_tree);
    assert_eq!(
        visual.update(|window, cx| yard_shell::user_layer_len(window, cx)),
        0
    );
    assert_eq!(
        visual.update(|window, cx| yard_shell::selected_tab(window, cx, "left")),
        before_left
    );
    assert_eq!(
        visual.update(|window, cx| yard_shell::selected_tab(window, cx, "right")),
        before_right
    );
}

#[gpui::test]
fn moving_on_after_escape_does_not_start_another_drag(cx: &mut TestAppContext) {
    let (_ext, c_bounds) = setup_two_tabs(cx, false);
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let before_tree = tree_snapshot(window, cx);

    let _target = start_drag_to_c_right_edge(window, cx, &mut visual, &c_bounds);
    visual.simulate_keystrokes("escape");
    draw(window, cx);
    assert!(!cx.update(|cx| cx.has_active_drag()));

    let c_rect = c_bounds.borrow().expect("card c bounds");
    let next = point(c_rect.left() + px(10.), c_rect.center().y);
    visual.simulate_mouse_move(next, MouseButton::Left, Default::default());
    draw(window, cx);
    assert!(
        !cx.update(|cx| cx.has_active_drag()),
        "moving after escape must not start a new drag"
    );
    assert_eq!(
        overlay_count(&mut visual),
        0,
        "moving after escape must not draw any drop overlay"
    );
    visual.simulate_mouse_up(next, MouseButton::Left, Default::default());
    draw(window, cx);
    assert_eq!(tree_snapshot(window, cx), before_tree);
    assert_eq!(
        visual.update(|window, cx| yard_shell::user_layer_len(window, cx)),
        0
    );
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = gpui::Keystroke::parse_with_os(key, os)
        .expect("valid keystroke")
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(gpui::KeyUpEvent { keystroke });
}

#[gpui::test]
fn escape_during_a_drag_leaves_a_popup_open(cx: &mut TestAppContext) {
    let (_ext, c_bounds) = setup_two_tabs(cx, true);
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    let _target = start_drag_to_c_right_edge(window, cx, &mut visual, &c_bounds);
    // Move keyboard focus from the selected tab to the trailing popup item and
    // open the popup via keyboard so the active mouse drag stays alive.
    let item_bounds = visual
        .debug_bounds("yard-item-tab-popup")
        .expect("popup item bounds");
    assert!(item_bounds.size.width > px(0.));
    press_key(&mut visual, "tab");
    draw(window, cx);
    press_key(&mut visual, "enter");
    draw(window, cx);
    for _ in 0..3 {
        if visual.debug_bounds("yard-popup-tab-popup").is_some() {
            break;
        }
        press_key(&mut visual, "tab");
        draw(window, cx);
        press_key(&mut visual, "enter");
        draw(window, cx);
    }
    assert!(
        visual.debug_bounds("yard-popup-tab-popup").is_some(),
        "popup must be open before the first escape"
    );
    assert!(
        cx.update(|cx| cx.has_active_drag()),
        "drag must still be active when the popup opens"
    );

    // First escape cancels the drag and leaves the popup open.
    visual.simulate_keystrokes("escape");
    draw(window, cx);
    assert_eq!(overlay_count(&mut visual), 0);
    assert!(!cx.update(|cx| cx.has_active_drag()));
    assert!(
        visual.debug_bounds("yard-popup-tab-popup").is_some(),
        "first escape must cancel only the drag and leave the popup open"
    );

    // Second escape closes the popup.
    visual.simulate_keystrokes("escape");
    draw(window, cx);
    assert!(
        visual.debug_bounds("yard-popup-tab-popup").is_none(),
        "second escape must close the popup"
    );
}

// Guard: Escape with no active drag still closes an open modal.
#[gpui::test]
fn escape_without_a_drag_still_closes_a_modal(cx: &mut TestAppContext) {
    let (ext, _c_bounds) = setup_two_tabs(cx, false);
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let card_a = visual
        .debug_bounds("CARD-a")
        .expect("CARD-a bounds")
        .center();
    visual.simulate_click(card_a, Default::default());
    draw(window, cx);
    assert_eq!(
        visual.update(|window, cx| yard_shell::focused_node(window, cx)),
        Some(id("a"))
    );
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.toggle_modal::<TestModal>(window, cx, |_, cx| {
                let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                TestModal { focus }
            });
        })
        .unwrap();
    draw(window, cx);
    assert!(visual.debug_bounds("MODAL-TEST").is_some());

    visual.simulate_keystrokes("escape");
    draw(window, cx);
    assert!(visual.debug_bounds("MODAL-TEST").is_none());
    assert_eq!(
        visual.update(|window, cx| yard_shell::focused_node(window, cx)),
        Some(id("a"))
    );
}

// Guard: Escape in a second window must not cancel an active drag in the first.
#[gpui::test]
fn escape_in_another_window_keeps_the_drag(cx: &mut TestAppContext) {
    let (_ext, c_bounds) = setup_two_tabs(cx, false);
    let first = open_window(cx);
    let second = open_window(cx);
    let mut visual_first = VisualTestContext::from_window(first.into(), cx);
    let mut visual_second = VisualTestContext::from_window(second.into(), cx);

    let target = start_drag_to_c_right_edge(first, cx, &mut visual_first, &c_bounds);
    visual_second.simulate_keystrokes("escape");
    draw(first, cx);
    draw(second, cx);
    assert!(
        cx.update(|cx| cx.has_active_drag()),
        "escape in another window must keep the drag active"
    );
    assert!(
        visual_first.debug_bounds("DROP-OVERLAY-right").is_some(),
        "escape in another window must keep the drop overlay in the dragging window"
    );
    visual_first.simulate_mouse_up(target, MouseButton::Left, Default::default());
    draw(first, cx);
    assert_eq!(overlay_count(&mut visual_first), 0);
}
