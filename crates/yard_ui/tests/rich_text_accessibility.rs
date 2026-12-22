#[allow(dead_code)]
#[path = "support/rich_text.rs"]
mod support;

use accesskit_consumer::{Tree, common_filter};
use gpui::{
    IntoElement, TestAppContext,
    accesskit::{Action, Node, NodeId, Role, TreeUpdate},
    div, point, px,
};
use std::{cell::RefCell, rc::Rc};
use support::{Fixture, accessible_text};
use yard_ui::{LabelSize, RichText, Span};

fn find_node(update: &TreeUpdate, id: NodeId) -> &Node {
    &update
        .nodes
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .expect("referenced child node exists in TreeUpdate")
        .1
}

#[gpui::test]
fn link_free_rich_text_with_id_is_a_label_with_plain_text_and_without_id_has_no_node(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(cx, 400., |_, _| div().into_any_element());

    fixture.visual.update(|window, cx| {
        let without_id = RichText::new().text("Anonymous ").bold("text");
        assert!(
            without_id
                .debug_a11y_snapshot(px(400.), window, cx)
                .is_none(),
            "RichText without an id must not emit an accessibility node"
        );
        let linked_without_id = RichText::new()
            .text("Anonymous ")
            .link("link", "https://example.com/anon");
        assert!(
            linked_without_id
                .debug_a11y_snapshot(px(400.), window, cx)
                .is_none(),
            "RichText with links but no explicit id must not emit static accessibility nodes"
        );

        let labelled = RichText::new()
            .id("status-note")
            .text("Run ")
            .code("cargo test")
            .text("\r\nand check results.");
        let update = labelled
            .debug_a11y_snapshot(px(400.), window, cx)
            .expect("RichText with id produces a TreeUpdate");

        let root_id = update.tree.as_ref().expect("tree root").root;
        let root = find_node(&update, root_id);
        assert_eq!(root.role(), Role::Label);
        assert_eq!(root.value(), Some("Run cargo test\nand check results."));
        assert!(
            update
                .nodes
                .iter()
                .all(|(_, node)| node.role() != Role::Link),
            "link-free RichText must emit no Link nodes"
        );

        let tree = Tree::new(update, true);
        let consumer_root = tree.state().root();
        assert_eq!(consumer_root.role(), Role::Label);
        assert_eq!(
            consumer_root.value().as_deref(),
            Some("Run cargo test\nand check results.")
        );
    });
}

#[gpui::test]
fn rich_text_with_links_is_a_group_with_link_children_carrying_name_url_and_actions(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(cx, 480., |_, _| div().into_any_element());

    fixture.visual.update(|window, cx| {
        let rich = RichText::new()
            .id("release-links")
            .text("Read the ")
            .span(
                Span::new("upgrade guide")
                    .bold()
                    .link("https://example.com/guide"),
            )
            .text(" or email ")
            .link("support", "mailto:support@example.com")
            .text(".");

        let update = rich
            .debug_a11y_snapshot(px(480.), window, cx)
            .expect("RichText with id and links produces a TreeUpdate");

        let root_id = update.tree.as_ref().expect("tree root").root;
        let root = find_node(&update, root_id);
        assert_eq!(root.role(), Role::Group);

        // The group holds the plain text in its children, in source order: a
        // `Label` for each piece of text around the links, and the links. It
        // has no name and no value of its own, which would repeat their words.
        let expected_text = "Read the upgrade guide or email support.";
        assert_eq!(
            root.label(),
            None,
            "the group must not be named with words its children hold"
        );
        assert_eq!(
            root.value(),
            None,
            "the group must not hold as its value the words its children hold"
        );
        let pieces: Vec<(Role, &str)> = root
            .children()
            .iter()
            .map(|id| {
                let child = find_node(&update, *id);
                let text = match child.role() {
                    Role::Label => child.value(),
                    _ => child.label(),
                };
                (child.role(), text.unwrap_or_default())
            })
            .collect();
        assert_eq!(
            pieces,
            vec![
                (Role::Label, "Read the "),
                (Role::Link, "upgrade guide"),
                (Role::Label, " or email "),
                (Role::Link, "support"),
                (Role::Label, "."),
            ],
            "the group's children must hold its text in source order: {update:#?}"
        );
        assert_eq!(accessible_text(&update), expected_text);

        let link_nodes: Vec<&Node> = root
            .children()
            .iter()
            .map(|id| find_node(&update, *id))
            .filter(|node| node.role() == Role::Link)
            .collect();
        assert_eq!(link_nodes.len(), 2);

        let expected_links = [
            ("upgrade guide", "https://example.com/guide"),
            ("support", "mailto:support@example.com"),
        ];
        for (node, (name, url)) in link_nodes.iter().zip(expected_links) {
            assert_eq!(node.label(), Some(name));
            assert_eq!(node.url(), Some(url));
            assert!(
                node.supports_action(Action::Click),
                "Link `{name}` must support Action::Click"
            );
            assert!(
                node.supports_action(Action::Focus),
                "Link `{name}` must support Action::Focus"
            );
        }

        // Verify AccessKit's consumer filter keeps every Link child visible and actionable.
        let tree = Tree::new(update, true);
        let consumer_root = tree.state().root();
        assert_eq!(consumer_root.role(), Role::Group);
        let consumer_links: Vec<_> = consumer_root
            .filtered_children(&common_filter)
            .filter(|node| node.role() == Role::Link)
            .collect();
        assert_eq!(consumer_links.len(), 2);
        for (node, (name, url)) in consumer_links.iter().zip(expected_links) {
            assert_eq!(node.label().as_deref(), Some(name));
            assert_eq!(node.url(), Some(url));
            assert!(node.is_clickable(&common_filter));
            assert!(node.supports_action(Action::Click, &common_filter));
            assert!(node.supports_action(Action::Focus, &common_filter));
        }
    });
}

#[gpui::test]
fn truncated_rich_text_accessibility_clips_cut_link_label_and_drops_links_past_cut(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(cx, 480., |_, _| div().into_any_element());

    fixture.visual.update(|window, cx| {
        let rich = RichText::new()
            .id("clipped-a11y")
            .text("See ")
            .link(
                "documentation-for-very-long-link-target",
                "https://example.com/first",
            )
            .text(" and ")
            .link("second", "https://example.com/second")
            .truncate();

        let layout = rich.layout(px(130.), window, cx);
        assert!(layout.truncated);
        assert_eq!(layout.links.len(), 1);

        let update = rich
            .debug_a11y_snapshot(px(130.), window, cx)
            .expect("truncated RichText with id produces a TreeUpdate");
        let root_id = update.tree.as_ref().expect("tree root").root;
        let root = find_node(&update, root_id);
        assert_eq!(root.role(), Role::Group);

        let link_nodes: Vec<&Node> = root
            .children()
            .iter()
            .map(|id| find_node(&update, *id))
            .filter(|node| node.role() == Role::Link)
            .collect();
        assert_eq!(
            link_nodes.len(),
            1,
            "second link past the cut must be absent from the accessibility tree"
        );
        assert_eq!(link_nodes[0].label(), Some(layout.links[0].label.as_ref()));
        assert_eq!(link_nodes[0].url(), Some("https://example.com/first"));
        assert!(link_nodes[0].supports_action(Action::Click));
        assert!(link_nodes[0].supports_action(Action::Focus));
    });
}

#[gpui::test]
fn clipped_multiline_rich_text_drops_hidden_line_link_from_hitboxes_tab_order_and_accessibility(
    cx: &mut TestAppContext,
) {
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let opened_cb = opened.clone();
    let mut fixture = Fixture::open(cx, 320., move |_, _| {
        let opened = opened_cb.clone();
        RichText::new()
            .id("clipped-multiline")
            .link("First line", "https://example.com/line1")
            .text("\n")
            .link("Second line", "https://example.com/line2")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
            .into_any_element()
    });

    // At full height, both lines and both links are rendered and exposed in accessibility.
    let first_bounds = fixture.bounds("clipped-multiline/link/0");
    let second_bounds = fixture.bounds("clipped-multiline/link/1");
    assert!(
        second_bounds.top() >= first_bounds.bottom() - px(0.5),
        "second link {second_bounds:?} must sit on a line below first link {first_bounds:?}"
    );
    let second_node_id = fixture.visual.update(|window, cx| {
        let tree = RichText::rendered_a11y_tree("clipped-multiline", window, cx)
            .expect("unclipped RichText with id exposes a rendered accessibility tree");
        let links: Vec<(NodeId, &Node)> = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Link)
            .map(|(id, node)| (*id, node))
            .collect();
        assert_eq!(links.len(), 2, "both links are exposed before clipping");
        links
            .iter()
            .find(|(_, node)| node.label() == Some("Second line"))
            .expect("second link node exists before clipping")
            .0
    });

    // Shrink the container to one visible line.
    let one_line = first_bounds.size.height;
    fixture.set_height(Some(one_line));
    let container_bounds = fixture.bounds("rt-container");
    assert!(
        container_bounds.size.height <= one_line + px(0.5),
        "container must shrink to one visible line ({one_line:?}): {container_bounds:?}"
    );

    // 1. Line 1's link remains clickable; hidden line 2's link has no hit area.
    let visible_first = fixture.bounds("clipped-multiline/link/0");
    assert!(visible_first.bottom() <= container_bounds.bottom() + px(0.5));
    assert!(
        fixture
            .visual
            .debug_bounds("clipped-multiline/link/1")
            .is_none(),
        "hidden line's link must have no hit area when container clips to one line"
    );
    fixture.click("clipped-multiline/link/0");
    assert_eq!(&*opened.borrow(), &["https://example.com/line1"]);
    fixture.click_at(second_bounds.center());
    assert_eq!(
        opened.borrow().len(),
        1,
        "clicking where the clipped second line was must not activate its link"
    );

    // 2. Tab order visits only: before -> link 0 -> after (hidden line 2 has no tab stop).
    fixture.visual.update(|window, cx| {
        window.focus(&fixture.before, cx);
    });
    fixture.draw();
    fixture.key("tab");
    let link_0_focus = fixture.focused().expect("visible line 1 link takes focus");
    assert_ne!(link_0_focus, fixture.before);
    assert_ne!(link_0_focus, fixture.after);
    fixture.key("enter");
    assert_eq!(
        &*opened.borrow(),
        &["https://example.com/line1", "https://example.com/line1"]
    );
    fixture.key("tab");
    assert_eq!(
        fixture.focused(),
        Some(fixture.after.clone()),
        "hidden line's link must have no tab stop"
    );

    // 3. Hidden line 2's link has no AccessKit node and cannot be activated.
    fixture.visual.update(|window, cx| {
        let tree = RichText::rendered_a11y_tree("clipped-multiline", window, cx)
            .expect("clipped RichText with id still exposes its visible accessibility tree");
        let links: Vec<(NodeId, &Node)> = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Link)
            .map(|(id, node)| (*id, node))
            .collect();
        assert_eq!(
            links.len(),
            1,
            "hidden line's link must have no AccessKit node: {tree:#?}"
        );
        assert_eq!(links[0].1.label(), Some("First line"));
        assert_eq!(links[0].1.url(), Some("https://example.com/line1"));
        assert!(
            tree.nodes.iter().all(|(id, _)| *id != second_node_id),
            "clipped link's previous NodeId must not remain in the rendered tree"
        );
        assert!(
            !RichText::dispatch_a11y_action(
                "clipped-multiline",
                second_node_id,
                Action::Click,
                window,
                cx,
            ),
            "clipped link must not be activatable via AccessKit"
        );
    });
    assert_eq!(opened.borrow().len(), 2);
}

#[gpui::test]
fn accesskit_click_activates_rendered_links_and_cannot_activate_truncated_link(
    cx: &mut TestAppContext,
) {
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let opened_cb = opened.clone();
    let mut fixture = Fixture::open(cx, 720., move |_, _| {
        let opened = opened_cb.clone();
        RichText::new()
            .id("a11y-click")
            .link("One", "https://example.com/one")
            .text(" and a long filler sentence that definitely overflows at a narrow width before ")
            .link("Two", "https://example.com/two")
            .truncate()
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
            .into_any_element()
    });

    // At 720 px, both links are visible in the rendered accessibility tree and respond to Action::Click.
    let (one_id, two_id) = fixture.visual.update(|window, cx| {
        let tree = RichText::rendered_a11y_tree("a11y-click", window, cx)
            .expect("rendered RichText with id exposes an accessibility tree");
        let links: Vec<(NodeId, &Node)> = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Link)
            .map(|(id, node)| (*id, node))
            .collect();
        assert_eq!(links.len(), 2, "both links must be visible at 720 px");
        let (one_id, one_node) = links
            .iter()
            .find(|(_, node)| node.label() == Some("One"))
            .expect("link One node");
        let (two_id, two_node) = links
            .iter()
            .find(|(_, node)| node.label() == Some("Two"))
            .expect("link Two node");
        assert!(one_node.supports_action(Action::Click));
        assert!(two_node.supports_action(Action::Click));

        assert!(RichText::dispatch_a11y_action(
            "a11y-click",
            *two_id,
            Action::Click,
            window,
            cx,
        ));
        assert!(RichText::dispatch_a11y_action(
            "a11y-click",
            *one_id,
            Action::Click,
            window,
            cx,
        ));
        assert!(!RichText::dispatch_a11y_action(
            "a11y-click",
            NodeId(u64::MAX),
            Action::Click,
            window,
            cx,
        ));
        (*one_id, *two_id)
    });
    assert_eq!(
        &*opened.borrow(),
        &["https://example.com/two", "https://example.com/one"]
    );

    // Narrow the container so `.truncate()` removes link "Two".
    fixture.set_width(px(140.));
    fixture.visual.update(|window, cx| {
        let tree = RichText::rendered_a11y_tree("a11y-click", window, cx)
            .expect("truncated RichText with id still exposes its rendered accessibility tree");
        let links: Vec<(NodeId, &Node)> = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Link)
            .map(|(id, node)| (*id, node))
            .collect();
        assert_eq!(
            links.len(),
            1,
            "link removed by truncation must be absent from the rendered accessibility tree"
        );
        assert_eq!(links[0].1.label(), Some("One"));
        assert_eq!(links[0].1.url(), Some("https://example.com/one"));

        assert!(
            !RichText::dispatch_a11y_action("a11y-click", two_id, Action::Click, window, cx),
            "link removed by truncation must not be activatable via AccessKit Action::Click"
        );
        assert!(
            RichText::dispatch_a11y_action("a11y-click", one_id, Action::Click, window, cx),
            "still-visible link must remain activatable via AccessKit Action::Click"
        );
    });
    assert_eq!(
        &*opened.borrow(),
        &[
            "https://example.com/two",
            "https://example.com/one",
            "https://example.com/one",
        ]
    );
}

#[gpui::test]
fn height_clipped_to_one_row_plus_one_pixel_excludes_partial_second_row_link(
    cx: &mut TestAppContext,
) {
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let opened_cb = opened.clone();
    let mut fixture = Fixture::open(cx, 320., move |_, _| {
        let opened = opened_cb.clone();
        RichText::new()
            .id("partial-row-links")
            .link("First row", "https://example.com/row1")
            .text("\n")
            .link("Second row", "https://example.com/row2")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
            .into_any_element()
    });

    // At full height, both rows' links are rendered and exposed in accessibility.
    let first_bounds = fixture.bounds("partial-row-links/link/0");
    let second_bounds = fixture.bounds("partial-row-links/link/1");
    assert!(
        second_bounds.top() >= first_bounds.bottom() - px(0.5),
        "second link {second_bounds:?} must sit below first link {first_bounds:?}"
    );
    let second_node_id = fixture.visual.update(|window, cx| {
        let tree = RichText::rendered_a11y_tree("partial-row-links", window, cx)
            .expect("unclipped RichText with id exposes a rendered accessibility tree");
        let links: Vec<(NodeId, &Node)> = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Link)
            .map(|(id, node)| (*id, node))
            .collect();
        assert_eq!(links.len(), 2, "both links are exposed before clipping");
        links
            .iter()
            .find(|(_, node)| node.label() == Some("Second row"))
            .expect("second link node exists before clipping")
            .0
    });

    // Constrain height to one full row plus one pixel: row 2 peeks in by 1 px, so it is not whole.
    let one_row_plus_one = first_bounds.size.height + px(1.);
    fixture.set_height(Some(one_row_plus_one));
    let container_bounds = fixture.bounds("rt-container");
    assert!(
        (container_bounds.size.height - one_row_plus_one).abs() <= px(0.5),
        "container must be one full row plus one pixel ({one_row_plus_one:?}): {container_bounds:?}"
    );

    // 1. Row 1's link remains clickable; partial row 2's link has no hit area.
    fixture.click("partial-row-links/link/0");
    assert_eq!(&*opened.borrow(), &["https://example.com/row1"]);
    assert!(
        fixture
            .visual
            .debug_bounds("partial-row-links/link/1")
            .is_none(),
        "second row cut to 1 px must have no link hit area"
    );
    let peeking_strip = point(
        second_bounds.center().x,
        container_bounds.bottom() - px(0.5),
    );
    fixture.click_at(peeking_strip);
    fixture.click_at(second_bounds.center());
    assert_eq!(
        opened.borrow().len(),
        1,
        "clicking row 2's 1 px peeking strip must not activate its link"
    );

    // 2. Tab order visits only: before -> row 1 link -> after (partial row 2 has no tab stop).
    fixture.visual.update(|window, cx| {
        window.focus(&fixture.before, cx);
    });
    fixture.draw();
    fixture.key("tab");
    let link_0_focus = fixture.focused().expect("whole row 1 link takes focus");
    assert_ne!(link_0_focus, fixture.before);
    assert_ne!(link_0_focus, fixture.after);
    fixture.key("enter");
    assert_eq!(
        &*opened.borrow(),
        &["https://example.com/row1", "https://example.com/row1"]
    );
    fixture.key("tab");
    assert_eq!(
        fixture.focused(),
        Some(fixture.after.clone()),
        "second row cut to 1 px must have no tab stop"
    );

    // 3. Partial row 2 has no accessible text, no AccessKit Link node, and cannot be activated.
    fixture.visual.update(|window, cx| {
        let tree = RichText::rendered_a11y_tree("partial-row-links", window, cx)
            .expect("clipped RichText with id still exposes its rendered accessibility tree");
        let root_id = tree.tree.as_ref().expect("tree root").root;
        let root = find_node(&tree, root_id);
        assert_eq!(root.role(), Role::Group);
        assert_eq!(
            accessible_text(&tree),
            "First row",
            "partial second row must be excluded from accessible text"
        );
        let links: Vec<(NodeId, &Node)> = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Link)
            .map(|(id, node)| (*id, node))
            .collect();
        assert_eq!(
            links.len(),
            1,
            "second row cut to 1 px must have no AccessKit Link node: {tree:#?}"
        );
        assert_eq!(links[0].1.label(), Some("First row"));
        assert_eq!(links[0].1.url(), Some("https://example.com/row1"));
        assert!(
            tree.nodes.iter().all(|(id, _)| *id != second_node_id),
            "partial second row's previous NodeId must not remain in the rendered tree"
        );
        assert!(
            !RichText::dispatch_a11y_action(
                "partial-row-links",
                second_node_id,
                Action::Click,
                window,
                cx,
            ),
            "partial second row's link must not be activatable via AccessKit"
        );
    });
    assert_eq!(opened.borrow().len(), 2);
}

#[gpui::test]
fn wrapped_link_in_one_row_plus_one_pixel_container_exposes_only_row_one_text_as_accessible_name(
    cx: &mut TestAppContext,
) {
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let opened_cb = opened.clone();
    let mut fixture = Fixture::open(cx, 480., move |_, _| {
        let opened = opened_cb.clone();
        RichText::new()
            .id("wrapped-row-clip")
            .text("See ")
            .link("firsthalf-secondhalf", "https://example.com/wrapped")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
            .into_any_element()
    });

    // Pick a width wide enough for "See firsthalf-" (row 1) so the link soft-wraps after '-'
    // onto row 2 ("secondhalf"), without trailing whitespace at the wrap boundary.
    let wrap_width = fixture.visual.update(|window, cx| {
        let font_size = LabelSize::Default
            .rems()
            .to_pixels(yard_ui::ui_font_size(cx));
        let row1 = RichText::new()
            .text("See ")
            .link("firsthalf-", "https://example.com/wrapped");
        let row1_width = window
            .text_system()
            .shape_line(
                row1.plain_text().to_owned().into(),
                font_size,
                &row1.runs(cx),
                None,
            )
            .width();
        let full = RichText::new()
            .text("See ")
            .link("firsthalf-secondhalf", "https://example.com/wrapped");
        let full_width = window
            .text_system()
            .shape_line(
                full.plain_text().to_owned().into(),
                font_size,
                &full.runs(cx),
                None,
            )
            .width();
        assert!(
            row1_width < full_width,
            "expected row1 ({row1_width:?}) < full ({full_width:?})"
        );
        row1_width + (full_width - row1_width) * 0.35
    });

    fixture.set_width(wrap_width);

    // At full height, the link wraps across exactly rows 1 and 2 and exposes its full label.
    let frag_0 = fixture.bounds("wrapped-row-clip/link/0");
    let frag_1 = fixture.bounds("wrapped-row-clip/link/0/1");
    assert!(
        fixture
            .visual
            .debug_bounds("wrapped-row-clip/link/0/2")
            .is_none(),
        "wrapped link should span exactly two rows"
    );
    assert!(
        frag_1.top() >= frag_0.bottom() - px(0.5),
        "second fragment {frag_1:?} must sit on row 2 below first fragment {frag_0:?}"
    );
    fixture.visual.update(|window, cx| {
        let tree = RichText::rendered_a11y_tree("wrapped-row-clip", window, cx)
            .expect("unclipped wrapped RichText with id exposes an accessibility tree");
        let links: Vec<&Node> = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Link)
            .map(|(_, node)| node)
            .collect();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].label(), Some("firsthalf-secondhalf"));
    });

    // Constrain height to one full row plus one pixel.
    let one_row_plus_one = frag_0.size.height + px(1.);
    fixture.set_height(Some(one_row_plus_one));
    let container_bounds = fixture.bounds("rt-container");
    assert!(
        (container_bounds.size.height - one_row_plus_one).abs() <= px(0.5),
        "container must be one full row plus one pixel ({one_row_plus_one:?}): {container_bounds:?}"
    );

    // Row 1 fragment remains clickable; row 2 fragment has no hit area.
    fixture.click("wrapped-row-clip/link/0");
    assert_eq!(&*opened.borrow(), &["https://example.com/wrapped"]);
    assert!(
        fixture
            .visual
            .debug_bounds("wrapped-row-clip/link/0/1")
            .is_none(),
        "wrapped link's partial row-2 fragment must have no hit area"
    );
    let peeking_strip = point(frag_1.center().x, container_bounds.bottom() - px(0.5));
    fixture.click_at(peeking_strip);
    assert_eq!(
        opened.borrow().len(),
        1,
        "clicking the 1 px peeking strip of row 2 must not activate the wrapped link"
    );

    // Tab order visits link 0 once (row 1) and exits cleanly to `after`.
    fixture.visual.update(|window, cx| {
        window.focus(&fixture.before, cx);
    });
    fixture.draw();
    fixture.key("tab");
    let link_focus = fixture
        .focused()
        .expect("wrapped link's whole row-1 fragment takes focus");
    assert_ne!(link_focus, fixture.before);
    assert_ne!(link_focus, fixture.after);
    fixture.key("enter");
    assert_eq!(
        &*opened.borrow(),
        &["https://example.com/wrapped", "https://example.com/wrapped"]
    );
    fixture.key("tab");
    assert_eq!(
        fixture.focused(),
        Some(fixture.after.clone()),
        "wrapped link must have a single tab stop on row 1 and none on partial row 2"
    );

    // The wrapped link exposes only its row-1 text as its accessible name (and the group holds row 1 only).
    fixture.visual.update(|window, cx| {
        let tree = RichText::rendered_a11y_tree("wrapped-row-clip", window, cx)
            .expect("clipped wrapped RichText with id still exposes its rendered accessibility tree");
        let root_id = tree.tree.as_ref().expect("tree root").root;
        let root = find_node(&tree, root_id);
        assert_eq!(root.role(), Role::Group);
        assert_eq!(
            accessible_text(&tree),
            "See firsthalf-",
            "the accessible text must contain only whole row 1"
        );
        let links: Vec<(NodeId, &Node)> = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Link)
            .map(|(id, node)| (*id, node))
            .collect();
        assert_eq!(links.len(), 1);
        assert_eq!(
            links[0].1.label(),
            Some("firsthalf-"),
            "wrapped link clipped to row 1 + 1 px must expose only its row-1 text as its accessible name"
        );
        assert_eq!(links[0].1.url(), Some("https://example.com/wrapped"));
        assert!(links[0].1.supports_action(Action::Click));
        assert!(links[0].1.supports_action(Action::Focus));
        assert!(RichText::dispatch_a11y_action(
            "wrapped-row-clip",
            links[0].0,
            Action::Click,
            window,
            cx,
        ));
    });
    assert_eq!(
        &*opened.borrow(),
        &[
            "https://example.com/wrapped",
            "https://example.com/wrapped",
            "https://example.com/wrapped",
        ]
    );
}
