#[path = "support/virtual_list.rs"]
mod base;
#[path = "support/virtual_list_interaction.rs"]
mod interaction;

use accesskit_consumer::{FilterResult, Tree as ConsumerTree};
use base::{bounds, mixed_height, open_list, wheel};
use gpui::{
    AppContext, ElementId, InteractiveElement, ParentElement, Role, Styled, TestAppContext,
    accesskit::{Node, NodeId, TreeUpdate},
    div, px,
};
use interaction::{draw, focus_list, press_key};
use yard_ui::{Label, Reveal, VirtualList, VirtualListRow};

fn node(tree: &TreeUpdate, id: NodeId) -> &Node {
    &tree
        .nodes
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .unwrap_or_else(|| panic!("missing AccessKit node {id:?}"))
        .1
}

fn list_node(tree: &TreeUpdate) -> (NodeId, &Node) {
    let (id, node) = tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::List)
        .expect("List root node");
    (*id, node)
}

#[gpui::test]
fn accesskit_tree_exposes_list_items_labels_positions_and_active_descendant(
    cx: &mut TestAppContext,
) {
    let list = cx.update(|cx| {
        yard_ui::init(cx);
        cx.new(|cx| {
            VirtualList::new(
                "a11y-list",
                "Messages",
                10,
                |index, _| ElementId::Name(format!("msg-{index}").into()),
                |index, _, _, _| {
                    let body = div()
                        .debug_selector(move || format!("ROW/{index}"))
                        .w_full()
                        .h(px(30.))
                        .child(Label::new(format!("Row text {index}")));
                    if index % 2 == 0 {
                        VirtualListRow::new(body).aria_label(format!("Explicit label {index}"))
                    } else {
                        VirtualListRow::new(body)
                    }
                },
                cx,
            )
        })
    });
    let mut visual = open_list(cx, list.clone(), 320., 360.);
    visual.simulate_accessibility_activation();
    draw(&mut visual);
    focus_list(&mut visual, &list);

    visual.update(|window, _| {
        let tree = window.last_a11y_tree_update().unwrap();
        let (_, root) = list_node(tree);
        assert_eq!(root.children().len(), 10);
        for (index, &id) in root.children().iter().enumerate() {
            assert_eq!(node(tree, id).position_in_set(), Some(index));
        }
    });

    let update = visual.update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
    let (_, root) = list_node(&update);
    assert_eq!(root.role(), Role::List);
    assert_eq!(root.label(), Some("Messages"));
    assert_eq!(root.size_of_set(), Some(10));
    assert_eq!(root.children().len(), 10);

    for (index, &child_id) in root.children().iter().enumerate() {
        let item = node(&update, child_id);
        assert_eq!(item.role(), Role::ListItem);
        assert_eq!(item.position_in_set(), Some(index));
        let expected_label = if index % 2 == 0 {
            format!("Explicit label {index}")
        } else {
            format!("Item {} of 10", index + 1)
        };
        assert_eq!(
            item.label(),
            Some(expected_label.as_str()),
            "row {index} label must use VirtualListRow::aria_label when set or fall back to its localized position"
        );
        if index == 0 {
            assert_eq!(
                item.description(),
                Some("Item 1 of 10"),
                "active row must carry localized position description"
            );
        } else {
            assert!(
                item.description().is_none_or(str::is_empty),
                "inactive row {index} should not carry active position description: {:?}",
                item.description()
            );
        }
    }

    let first_id = root.children()[0];
    assert_eq!(root.active_descendant(), Some(first_id));
    assert_eq!(update.focus, first_id);

    // Validate through accesskit_consumer: set size resolves from container, focus resolves to active item.
    let consumer = ConsumerTree::new(update.clone(), true);
    let consumer_root = consumer.state().root();
    assert_eq!(consumer_root.role(), Role::List);
    assert_eq!(consumer_root.size_of_set(), Some(10));
    let items: Vec<_> = consumer_root.items(|_| FilterResult::Include).collect();
    assert_eq!(items.len(), 10);
    assert_eq!(
        consumer.state().focus().expect("focused node").id(),
        items[0].id()
    );
    for (index, item) in items.iter().enumerate() {
        assert_eq!(item.position_in_set(), Some(index));
        assert_eq!(
            item.size_of_set_from_container(&|_| FilterResult::Include),
            Some(10)
        );
    }

    // Moving active row updates active_descendant and moves the description to the new active row.
    press_key(&mut visual, "down");
    let moved = visual.update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
    let (_, moved_root) = list_node(&moved);
    let second_id = moved_root.children()[1];
    assert_eq!(moved_root.active_descendant(), Some(second_id));
    assert_eq!(moved.focus, second_id);
    assert!(
        node(&moved, moved_root.children()[0])
            .description()
            .is_none_or(str::is_empty),
        "previous active row must clear its position description"
    );
    assert_eq!(node(&moved, second_id).description(), Some("Item 2 of 10"));
}

#[gpui::test]
fn active_row_description_is_localized_in_en_and_vi(cx: &mut TestAppContext) {
    fn catalog(source: &str) -> serde_json::Map<String, serde_json::Value> {
        serde_json::from_str(source).unwrap()
    }
    let en = catalog(include_str!("../locales/en.json"));
    let vi = catalog(include_str!("../locales/vi.json"));
    assert_eq!(en.len(), vi.len(), "en.json and vi.json must stay in sync");
    assert!(en.keys().all(|key| vi.contains_key(key)));
    assert_eq!(
        en.get("list_item_position").and_then(|v| v.as_str()),
        Some("Item {position} of {total}"),
        "en.json must define list_item_position"
    );
    let vi_template = vi
        .get("list_item_position")
        .and_then(|v| v.as_str())
        .expect("vi.json must define list_item_position");
    assert!(
        vi_template.contains("{position}") && vi_template.contains("{total}"),
        "vi list_item_position must preserve placeholders: {vi_template:?}"
    );
    assert_ne!(
        vi_template, "Item {position} of {total}",
        "vi list_item_position must be localized"
    );

    let list = cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        cx.new(|cx| {
            VirtualList::new(
                "i18n-list",
                "Localized list",
                20,
                |index, _| ElementId::Integer(index as u64),
                |index, _, _, _| {
                    VirtualListRow::new(
                        div()
                            .w_full()
                            .h(px(30.))
                            .child(Label::new(format!("Item {index}"))),
                    )
                    .aria_label(format!("Item {index}"))
                },
                cx,
            )
        })
    });
    let mut visual = open_list(cx, list.clone(), 320., 240.);
    draw(&mut visual);
    focus_list(&mut visual, &list);
    visual
        .update(|_, cx| list.update(cx, |list, cx| list.set_active(Some(4), Reveal::Nearest, cx)));
    draw(&mut visual);

    let expected_vi = vi_template
        .replace("{position}", "5")
        .replace("{total}", "20");
    for (locale, expected) in [("en", "Item 5 of 20"), ("vi", expected_vi.as_str())] {
        visual.update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some(locale)));
        draw(&mut visual);
        visual.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), locale));
        let update = visual.update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
        let (_, root) = list_node(&update);
        let active_id = root
            .active_descendant()
            .expect("active row must be active descendant");
        assert_eq!(
            node(&update, active_id).description(),
            Some(expected),
            "locale {locale} description mismatch"
        );
    }
}

#[gpui::test]
fn far_scroll_keeps_only_built_rows_with_exact_positions_and_total(cx: &mut TestAppContext) {
    let total = 100_000;
    let list = cx.update(|cx| {
        yard_ui::init(cx);
        cx.new(|cx| {
            VirtualList::new(
                "virtual-a11y-list",
                "Events",
                total,
                |index, _| ElementId::Integer(index as u64),
                |index, _, _, _| {
                    let h = mixed_height(index);
                    VirtualListRow::new(
                        div()
                            .debug_selector(move || format!("ROW/{index}"))
                            .w_full()
                            .h(px(h))
                            .child(Label::new(format!("Event {index}"))),
                    )
                    .aria_label(format!("Event {index}"))
                },
                cx,
            )
        })
    });
    let mut visual = open_list(cx, list.clone(), 320., 220.);
    draw(&mut visual);
    focus_list(&mut visual, &list);

    // Jump to row 50,000 and verify only built rows appear, with exact positions and total.
    visual.update(|_, cx| {
        list.update(cx, |list, cx| {
            list.set_active(Some(50_000), Reveal::Nearest, cx)
        })
    });
    draw(&mut visual);

    let mid = visual.update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
    let (_, mid_root) = list_node(&mid);
    assert_eq!(mid_root.label(), Some("Events"));
    assert_eq!(mid_root.size_of_set(), Some(total));
    assert!(
        (1..40).contains(&mid_root.children().len()),
        "only built rows should appear in AccessKit after far scroll, got {}",
        mid_root.children().len()
    );
    let positions: Vec<usize> = mid_root
        .children()
        .iter()
        .map(|&id| {
            let item = node(&mid, id);
            assert_eq!(item.role(), Role::ListItem);
            item.position_in_set().expect("position_in_set")
        })
        .collect();
    assert!(
        positions.windows(2).all(|pair| pair[1] == pair[0] + 1),
        "built row positions must be contiguous and increasing: {positions:?}"
    );
    assert!(
        positions.contains(&50_000),
        "built positions must contain active row 50,000: {positions:?}"
    );
    let active_id = mid_root
        .active_descendant()
        .expect("active row 50,000 is built and must be active_descendant");
    let active_node = node(&mid, active_id);
    assert_eq!(active_node.position_in_set(), Some(50_000));
    assert_eq!(active_node.label(), Some("Event 50000"));
    assert_eq!(active_node.description(), Some("Item 50001 of 100000"));
    let _ = ConsumerTree::new(mid, true);

    // Jump to the very last row (99,999).
    press_key(&mut visual, "end");
    let end = visual.update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
    let (_, end_root) = list_node(&end);
    assert_eq!(end_root.size_of_set(), Some(total));
    assert!(
        (1..40).contains(&end_root.children().len()),
        "built row count at end must stay bounded: {}",
        end_root.children().len()
    );
    let last_active = end_root
        .active_descendant()
        .expect("last row is built and active");
    assert_eq!(node(&end, last_active).position_in_set(), Some(99_999));
    assert_eq!(
        node(&end, last_active).description(),
        Some("Item 100000 of 100000")
    );
    let _ = ConsumerTree::new(end, true);

    // Wheel-scrolling the active row completely off-screen must not emit a dangling active_descendant.
    let area = bounds(&mut visual, "LIST");
    for _ in 0..8 {
        wheel(&mut visual, area.center(), 0., 240.);
    }
    let offscreen = visual.update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
    let (_, offscreen_root) = list_node(&offscreen);
    let has_last_built = offscreen_root
        .children()
        .iter()
        .any(|&id| node(&offscreen, id).position_in_set() == Some(99_999));
    assert!(
        !has_last_built,
        "wheel scroll should move row 99,999 out of the built set"
    );
    assert_eq!(
        offscreen_root.active_descendant(),
        None,
        "active_descendant must never point at an unbuilt row"
    );
    let consumer = ConsumerTree::new(offscreen, true);
    assert_eq!(
        consumer.state().focus().expect("focused node").id(),
        consumer.state().root().id()
    );

    // Empty list produces a valid AccessKit tree with size_of_set = 0 and no children.
    visual.update(|_, cx| list.update(cx, |list, cx| list.reset(0, cx)));
    draw(&mut visual);
    let empty = visual.update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
    let (_, empty_root) = list_node(&empty);
    assert_eq!(empty_root.size_of_set(), Some(0));
    assert!(empty_root.children().is_empty());
    assert_eq!(empty_root.active_descendant(), None);
    let consumer = ConsumerTree::new(empty, true);
    assert_eq!(
        consumer.state().focus().expect("focused node").id(),
        consumer.state().root().id()
    );
}
