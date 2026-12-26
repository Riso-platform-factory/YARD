use gpui::{
    AppContext, Bounds, IntoElement, MouseButton, ParentElement, Pixels, Point, Render, Styled,
    TestAppContext, VisualTestContext, Window, WindowHandle, WindowOptions, div, point, px, size,
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use yard_shell::{Extension, Shell};

type CardBoundsMap = Rc<RefCell<BTreeMap<String, Bounds<Pixels>>>>;

const CARD_COUNT: usize = 20;
// root (yard.row) -> c0 (yard.tabs) -> dragged (tour.card)
const TREE_DEPTH: usize = 3;

struct Card {
    node: String,
    bounds: CardBoundsMap,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        let bounds_map = self.bounds.clone();
        div().size_full().child(
            gpui::canvas(
                move |bounds, _, _| {
                    bounds_map.borrow_mut().insert(node, bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
    }
}

fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn setup_row_of_cards(cx: &mut TestAppContext) -> (WindowHandle<Shell>, CardBoundsMap) {
    let bounds_map = CardBoundsMap::default();
    cx.update(|cx| {
        yard_ui::init(cx);
        let host = Extension::new(cx, "tour").unwrap();
        let bounds_map = bounds_map.clone();
        host.register(cx, "tour.card", &[], move |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
                bounds: bounds_map.clone(),
            })
            .into()
        });
        host.place_root(cx, "root", "yard.row");
        host.place(cx, "c0", "yard.tabs", "root", "children");
        host.place(cx, "dragged", "tour.card", "c0", "children");
        host.place(cx, "stay", "tour.card", "c0", "children");
        for index in 1..CARD_COUNT {
            host.place(cx, &format!("c{index}"), "tour.card", "root", "children");
        }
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
    cx.simulate_window_resize(window.into(), size(px(2000.), px(600.)));
    draw(window, cx);
    (window, bounds_map)
}

fn start_drag(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
) {
    let start = visual
        .debug_bounds("TAB-dragged")
        .expect("TAB-dragged bounds")
        .center();
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(start.x + px(5.), start.y),
        MouseButton::Left,
        Default::default(),
    );
    draw(window, cx);
}

fn drawn_overlays(visual: &mut VisualTestContext) -> Vec<(&'static str, Bounds<Pixels>)> {
    [
        "DROP-OVERLAY-left",
        "DROP-OVERLAY-right",
        "DROP-OVERLAY-top",
        "DROP-OVERLAY-bottom",
        "DROP-OVERLAY-center",
    ]
    .into_iter()
    .filter_map(|selector| {
        visual
            .debug_bounds(selector)
            .map(|bounds| (selector, bounds))
    })
    .collect()
}

fn card_edge(bounds_map: &CardBoundsMap, name: &str, right: bool) -> Point<Pixels> {
    let rect = bounds_map
        .borrow()
        .get(name)
        .copied()
        .unwrap_or_else(|| panic!("missing bounds for {name}"));
    let x = if right {
        rect.right() - px(4.)
    } else {
        rect.left() + px(4.)
    };
    point(x, rect.center().y)
}

// Requires `yard_shell::debug_drop_target_searches() -> usize` (debug / test-support seam in `shell/debug.rs`).
#[gpui::test]
fn a_drag_move_searches_only_the_nodes_under_the_pointer(cx: &mut TestAppContext) {
    let (window, bounds_map) = setup_row_of_cards(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    start_drag(window, cx, &mut visual);

    let first = card_edge(&bounds_map, "c10", true);
    visual.simulate_mouse_move(first, MouseButton::Left, Default::default());
    draw(window, cx);

    let before = yard_shell::debug_drop_target_searches();
    let second = card_edge(&bounds_map, "c11", true);
    visual.simulate_mouse_move(second, MouseButton::Left, Default::default());
    draw(window, cx);
    let searches = yard_shell::debug_drop_target_searches() - before;

    assert!(
        searches <= TREE_DEPTH,
        "one drag move in a row of {CARD_COUNT} cards made {searches} drop-target searches (tree depth {TREE_DEPTH})"
    );
    visual.simulate_mouse_up(second, MouseButton::Left, Default::default());
}

// Guard: moving from one card's edge to another's leaves exactly one overlay.
#[gpui::test]
fn leaving_a_node_clears_its_zone(cx: &mut TestAppContext) {
    let (window, bounds_map) = setup_row_of_cards(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    start_drag(window, cx, &mut visual);

    let from_edge = card_edge(&bounds_map, "c5", true);
    visual.simulate_mouse_move(from_edge, MouseButton::Left, Default::default());
    draw(window, cx);
    let first_overlays = drawn_overlays(&mut visual);
    assert_eq!(first_overlays.len(), 1, "{first_overlays:?}");
    assert_eq!(first_overlays[0].0, "DROP-OVERLAY-right");

    let to_edge = card_edge(&bounds_map, "c12", false);
    visual.simulate_mouse_move(to_edge, MouseButton::Left, Default::default());
    draw(window, cx);
    let second_overlays = drawn_overlays(&mut visual);
    assert_eq!(second_overlays.len(), 1, "{second_overlays:?}");
    assert_eq!(second_overlays[0].0, "DROP-OVERLAY-left");
    let c12 = bounds_map.borrow()["c12"];
    assert!(
        c12.contains(&second_overlays[0].1.center()),
        "overlay {:?} must lie inside c12 {:?}",
        second_overlays[0].1,
        c12
    );
    visual.simulate_mouse_up(to_edge, MouseButton::Left, Default::default());
}
