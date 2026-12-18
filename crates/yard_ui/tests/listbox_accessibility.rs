use gpui::{
    InteractiveElement, IntoElement, ParentElement, Role, ScrollDelta, ScrollEvent,
    StatefulInteractiveElement, Styled, TestAppContext, TouchPhase, UniformListScrollHandle,
    VisualTestContext,
    accesskit::{Node, NodeId, TreeUpdate},
    div, point, px, size,
};
use yard_ui::{Label, ListBoxState, ListItem, ScrollList, v_flex};

type Options = Vec<(usize, gpui::SharedString)>;

struct Listbox {
    state: ListBoxState,
    options: Options,
    selected: usize,
    scroll: UniformListScrollHandle,
}

impl gpui::Render for Listbox {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        self.state
            .set_options(self.options.clone(), Some(self.selected));
        let state = self.state.clone();
        let options = self.options.clone();
        let count = options.len();
        let selected = self.selected;
        v_flex().size_full().child(
            self.state.element(
                div().id("listbox").role(Role::ListBox).child(
                    ScrollList::new("rows", count, &self.scroll, move |range, _, _| {
                        range
                            .map(|index| {
                                let (key, label) = &options[index];
                                div()
                                    .h(px(28.))
                                    .debug_selector(move || format!("ROW-{index}"))
                                    .child(
                                        ListItem::new(("option", *key))
                                            .listbox_option(&state, index)
                                            .aria_label(label.clone())
                                            .aria_description("Option details")
                                            .aria_selected(*key == selected)
                                            .child(Label::new(label.clone())),
                                    )
                                    .into_any_element()
                            })
                            .collect()
                    })
                    .h(px(140.))
                    .w(px(300.)),
                ),
            ),
        )
    }
}

fn open(cx: &mut TestAppContext) -> (gpui::Entity<Listbox>, VisualTestContext) {
    cx.update(yard_ui::init);
    let window = cx.open_window(size(px(400.), px(300.)), |_, _| Listbox {
        state: ListBoxState::default(),
        options: (0..30)
            .map(|index| (index, format!("Option {index:02}").into()))
            .collect(),
        selected: 0,
        scroll: UniformListScrollHandle::new(),
    });
    let entity = window.root(cx).unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(yard_ui::debug_enable_production_a11y);
    draw(&mut visual);
    (entity, visual)
}

fn draw(visual: &mut VisualTestContext) {
    for _ in 0..3 {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            let _ = window.draw(cx);
        });
        visual.run_until_parked();
    }
}

fn snapshot(visual: &mut VisualTestContext) -> TreeUpdate {
    visual
        .update(yard_ui::debug_take_production_a11y_updates)
        .pop()
        .expect("production payload")
}

fn node(tree: &TreeUpdate, id: NodeId) -> &Node {
    let matches: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(candidate, _)| *candidate == id)
        .collect();
    assert_eq!(matches.len(), 1, "each option is published exactly once");
    &matches[0].1
}

fn listbox(tree: &TreeUpdate) -> &Node {
    let roots: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::ListBox)
        .collect();
    assert_eq!(roots.len(), 1);
    &roots[0].1
}

fn assert_options(tree: &TreeUpdate, expected: &[usize], selected: Option<usize>) {
    let root = listbox(tree);
    assert_eq!(root.children().len(), expected.len());
    assert_eq!(
        tree.nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::ListBoxOption)
            .count(),
        expected.len()
    );
    for (position, (id, key)) in root.children().iter().zip(expected).enumerate() {
        let option = node(tree, *id);
        assert_eq!(option.role(), Role::ListBoxOption);
        assert_eq!(
            option.label(),
            Some(format!("Option {key:02}").as_str()),
            "result order"
        );
        assert_eq!(option.is_selected(), Some(Some(*key) == selected));
        assert_eq!(
            option.position_in_set(),
            Some(position),
            "zero-based raw AccessKit index"
        );
    }
    assert_eq!(
        root.size_of_set(),
        Some(expected.len()),
        "container includes offscreen options"
    );
}

#[gpui::test]
fn listbox_options_use_zero_based_positions_for_drawn_and_offscreen_rows(cx: &mut TestAppContext) {
    let (_, mut visual) = open(cx);
    assert!(visual.debug_bounds("ROW-0").is_some());
    assert!(visual.debug_bounds("ROW-29").is_none());
    assert_options(
        &snapshot(&mut visual),
        &(0..30).collect::<Vec<_>>(),
        Some(0),
    );
}

#[gpui::test]
fn listbox_container_count_tracks_filter_and_empty_results(cx: &mut TestAppContext) {
    let (entity, mut visual) = open(cx);
    assert_eq!(listbox(&snapshot(&mut visual)).size_of_set(), Some(30));
    visual.update(|_, cx| {
        entity.update(cx, |view, cx| {
            view.options.retain(|(key, _)| *key >= 25);
            view.selected = 25;
            cx.notify();
        })
    });
    draw(&mut visual);
    assert_options(&snapshot(&mut visual), &[25, 26, 27, 28, 29], Some(25));
    visual.update(|_, cx| {
        entity.update(cx, |view, cx| {
            view.options.clear();
            cx.notify();
        })
    });
    draw(&mut visual);
    assert_options(&snapshot(&mut visual), &[], None);
}

#[gpui::test]
fn scrolled_listbox_preserves_positions_count_selection_and_child_order(cx: &mut TestAppContext) {
    let (_, mut visual) = open(cx);
    let first = visual.debug_bounds("ROW-0").unwrap();
    visual.simulate_event(ScrollEvent {
        position: first.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-280.))),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    });
    draw(&mut visual);
    assert!(
        visual.debug_bounds("ROW-0").is_none(),
        "selected option is offscreen after scrolling"
    );
    assert!(
        visual.debug_bounds("ROW-10").is_some(),
        "middle rows are drawn"
    );
    assert_options(
        &snapshot(&mut visual),
        &(0..30).collect::<Vec<_>>(),
        Some(0),
    );
}

#[gpui::test]
fn listbox_item_description_is_on_its_own_accessibility_node(cx: &mut TestAppContext) {
    let (_, mut visual) = open(cx);
    let tree = snapshot(&mut visual);
    let first = node(&tree, listbox(&tree).children()[0]);
    assert_eq!(first.role(), Role::ListBoxOption);
    assert_eq!(first.label(), Some("Option 00"));
    assert_eq!(first.description(), Some("Option details"));
}
