#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/rich_text_selectable.rs"]
mod support;

use accesskit_consumer::{Tree, common_filter};
use gpui::{
    TestAppContext,
    accesskit::{Action, Node, NodeId, Role, TextPosition, TextSelection, TreeUpdate},
    px,
};
use std::{cell::RefCell, rc::Rc};
use support::{SelectableFixture, range_of};
use yard_ui::{RichText, SelectableRichText, Span};

fn find_node(update: &TreeUpdate, id: NodeId) -> &Node {
    &update
        .nodes
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .expect("referenced child node exists in TreeUpdate")
        .1
}

fn tree_update(fixture: &mut SelectableFixture) -> TreeUpdate {
    fixture.update(|text, window, _| text.a11y_tree_update(window))
}

fn set_a11y_selection(fixture: &mut SelectableFixture, selection: TextSelection) -> bool {
    let ok =
        fixture.update(|text, window, cx| text.set_a11y_selection_by_id(selection, window, cx));
    fixture.draw();
    ok
}

#[gpui::test]
fn selectable_rich_text_exposes_read_only_document_with_runs_and_current_selection(
    cx: &mut TestAppContext,
) {
    let content = RichText::new()
        .text("Run ")
        .code("cargo test")
        .text(" on ")
        .bold("café👩‍💻")
        .text("\nSecond line with wrapping words across visual rows.");

    let mut fixture = SelectableFixture::open(cx, 180., |window, cx| {
        SelectableRichText::new(content, window, cx).label("Release notes")
    });
    let plain = fixture.plain_text();
    let rows = fixture.read(SelectableRichText::visual_rows);
    assert!(
        rows.len() >= 3,
        "content should wrap across multiple visual rows: {rows:?}"
    );

    let runs = fixture.update(|text, window, _| text.a11y_runs(window));
    assert_eq!(runs.len(), rows.len());
    assert_eq!(
        runs.iter().map(|run| run.text.as_str()).collect::<String>(),
        plain,
        "concatenating TextRun values in logical order must reproduce plain_text"
    );
    for run in &runs {
        let sum: usize = run.character_lengths.iter().map(|n| usize::from(*n)).sum();
        assert_eq!(
            sum,
            run.text.len(),
            "run character_lengths must sum to byte length: {run:?}"
        );
    }

    // Root node: read-only Document with name, SetTextSelection, and NO SetValue.
    let update = tree_update(&mut fixture);
    let root_id = update.tree.as_ref().expect("tree root").root;
    let root = find_node(&update, root_id);
    assert_eq!(root.role(), Role::Document);
    assert!(root.is_read_only(), "Document node must be read-only");
    assert_eq!(root.label(), Some("Release notes"));
    assert!(
        root.supports_action(Action::SetTextSelection),
        "Document node must advertise Action::SetTextSelection"
    );
    assert!(
        !root.supports_action(Action::SetValue),
        "read-only SelectableRichText must not advertise Action::SetValue"
    );

    let tree = Tree::new(update, true);
    let consumer_root = tree.state().root();
    assert_eq!(consumer_root.role(), Role::Document);
    assert_eq!(consumer_root.document_range().text(), plain);

    // 1. Forward selection across styles and lines is reflected in the Document tree.
    let start = range_of(&plain, "cargo").start;
    let end = range_of(&plain, "Second").end;
    let from = fixture.left_edge_at_byte(start);
    let to = fixture.left_edge_at_byte(end);
    fixture.drag(from, to);
    assert_eq!(fixture.selection(), start..end);

    let forward_update = tree_update(&mut fixture);
    let forward_tree = Tree::new(forward_update, true);
    let forward_root = forward_tree.state().root();
    let forward_sel = forward_root
        .text_selection()
        .expect("Document exposes current text selection");
    assert_eq!(forward_sel.text(), &plain[start..end]);

    // 2. Reversed selection keeps anchor after focus.
    fixture.drag(to, from);
    assert!(fixture.selection_reversed());
    let reversed_update = tree_update(&mut fixture);
    let reversed_tree = Tree::new(reversed_update, true);
    let reversed_root = reversed_tree.state().root();
    assert_eq!(
        reversed_root.text_selection().unwrap().text(),
        &plain[start..end]
    );
    assert!(
        reversed_root
            .text_selection_anchor()
            .unwrap()
            .to_global_utf16_index()
            > reversed_root
                .text_selection_focus()
                .unwrap()
                .to_global_utf16_index(),
        "reversed selection must report anchor after focus"
    );

    // 3. Select All exposes the entire document as selected.
    fixture.shortcut("a");
    let all_update = tree_update(&mut fixture);
    let all_tree = Tree::new(all_update, true);
    assert_eq!(
        all_tree.state().root().text_selection().unwrap().text(),
        plain
    );
}

#[gpui::test]
fn set_text_selection_from_assistive_technology_round_trips_and_refuses_stale_ids(
    cx: &mut TestAppContext,
) {
    let mut fixture = SelectableFixture::open(cx, 160., |window, cx| {
        SelectableRichText::new(
            RichText::new()
                .text("Alpha ")
                .bold("beta")
                .text(" gamma delta\n")
                .code("epsilon")
                .text(" zeta"),
            window,
            cx,
        )
        .label("Doc")
    });
    let plain = fixture.plain_text();
    let update = tree_update(&mut fixture);
    let root_id = update.tree.as_ref().expect("tree root").root;
    let root = find_node(&update, root_id);
    let run_nodes: Vec<(NodeId, &Node)> = root
        .children()
        .iter()
        .map(|id| (*id, find_node(&update, *id)))
        .filter(|(_, node)| node.role() == Role::TextRun)
        .collect();
    assert!(
        run_nodes.len() >= 2,
        "expected multiple TextRun nodes across lines/wraps: {run_nodes:?}"
    );

    let (first_id, first_run) = run_nodes[0];
    let (last_id, last_run) = *run_nodes.last().unwrap();
    let first_chars = first_run.character_lengths().len();
    let last_chars = last_run.character_lengths().len();
    assert!(first_chars >= 2 && last_chars >= 2);

    // 1. Forward SetTextSelection from assistive technology.
    let forward = TextSelection {
        anchor: TextPosition {
            node: first_id,
            character_index: 1,
        },
        focus: TextPosition {
            node: last_id,
            character_index: last_chars - 1,
        },
    };
    assert!(set_a11y_selection(&mut fixture, forward));
    assert!(!fixture.selection_reversed());
    let expected_slice = &plain[1..plain.len() - 1];
    assert_eq!(fixture.selected_text(), expected_slice);

    let after_forward = Tree::new(tree_update(&mut fixture), true);
    assert_eq!(
        after_forward
            .state()
            .root()
            .text_selection()
            .unwrap()
            .text(),
        expected_slice
    );

    // 2. Reversed SetTextSelection from assistive technology, then Copy.
    let reversed = TextSelection {
        anchor: forward.focus,
        focus: forward.anchor,
    };
    assert!(set_a11y_selection(&mut fixture, reversed));
    assert!(fixture.selection_reversed());
    assert_eq!(fixture.selected_text(), expected_slice);
    fixture.shortcut("c");
    assert_eq!(fixture.clipboard().as_deref(), Some(expected_slice));

    // 3. Invalid character index and unknown NodeId are refused without changing selection.
    let before_invalid = fixture.selection();
    assert!(!set_a11y_selection(
        &mut fixture,
        TextSelection {
            anchor: TextPosition {
                node: NodeId(999_999),
                character_index: 0,
            },
            focus: forward.focus,
        },
    ));
    assert!(!set_a11y_selection(
        &mut fixture,
        TextSelection {
            anchor: forward.anchor,
            focus: TextPosition {
                node: first_id,
                character_index: first_chars + 10,
            },
        },
    ));
    assert_eq!(
        fixture.selection(),
        before_invalid,
        "invalid SetTextSelection must leave selection unchanged"
    );

    // 4. Stale NodeIds from before set_content are refused without changing selection.
    fixture.update(|text, _, cx| {
        text.set_content(RichText::new().text("Replacement content"), cx);
    });
    fixture.draw();
    assert!(fixture.selection().is_empty());
    assert!(
        !set_a11y_selection(&mut fixture, forward),
        "stale TextRun NodeIds from an earlier revision must be refused"
    );
    assert!(fixture.selection().is_empty());
}

#[gpui::test]
fn wide_row_splits_text_runs_at_accesskit_slot_limit(cx: &mut TestAppContext) {
    let value = "a ".repeat(400);
    let mut fixture =
        SelectableFixture::open_content(cx, 10_000., RichText::new().text(value.clone()));
    assert_eq!(fixture.read(SelectableRichText::visual_rows).len(), 1);

    let update = tree_update(&mut fixture);
    let root_id = update.tree.as_ref().expect("tree root").root;
    let root = find_node(&update, root_id);
    let run_ids: Vec<NodeId> = root
        .children()
        .iter()
        .copied()
        .filter(|id| find_node(&update, *id).role() == Role::TextRun)
        .collect();
    assert!(
        run_ids.len() > 1,
        "row over 255 characters must split into multiple TextRun nodes"
    );
    for (index, id) in run_ids.iter().enumerate() {
        let run = find_node(&update, *id);
        assert!((1..=255).contains(&run.character_lengths().len()));
        assert_eq!(run.next_on_line(), run_ids.get(index + 1).copied());
        assert_eq!(
            run.previous_on_line(),
            index.checked_sub(1).map(|i| run_ids[i])
        );
    }

    let tree = Tree::new(update, true);
    assert_eq!(tree.state().root().document_range().text(), value);
}

#[gpui::test]
fn document_exposes_link_children_with_name_url_and_click_and_focus_actions(
    cx: &mut TestAppContext,
) {
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let opened_cb = opened.clone();
    let mut fixture = SelectableFixture::open(cx, 480., move |window, cx| {
        let opened = opened_cb.clone();
        SelectableRichText::new(
            RichText::new()
                .text("Read the ")
                .span(
                    Span::new("upgrade guide")
                        .bold()
                        .link("https://example.com/guide"),
                )
                .text(" or email ")
                .link("support", "mailto:support@example.com")
                .text(".")
                .truncate(),
            window,
            cx,
        )
        .label("Help note")
        .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });

    let expected_plain = "Read the upgrade guide or email support.";
    let update = tree_update(&mut fixture);
    let root_id = update.tree.as_ref().expect("tree root").root;
    let root = find_node(&update, root_id);
    assert_eq!(root.role(), Role::Document);
    assert!(root.is_read_only());

    let link_nodes: Vec<(NodeId, &Node)> = root
        .children()
        .iter()
        .map(|id| (*id, find_node(&update, *id)))
        .filter(|(_, node)| node.role() == Role::Link)
        .collect();
    let expected_links = [
        ("upgrade guide", "https://example.com/guide"),
        ("support", "mailto:support@example.com"),
    ];
    assert_eq!(link_nodes.len(), expected_links.len());

    let mut link_ids = Vec::new();
    for ((id, node), (name, url)) in link_nodes.iter().zip(expected_links) {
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
        link_ids.push(*id);
    }

    // AccessKit consumer exposes full plain text via TextRuns AND keeps Link children visible via common_filter.
    let tree = Tree::new(update, true);
    let consumer_root = tree.state().root();
    assert_eq!(consumer_root.role(), Role::Document);
    assert_eq!(consumer_root.document_range().text(), expected_plain);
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

    // Dispatch Action::Click on link 0 -> opens URL.
    let clicked = fixture.update(|text, window, cx| {
        text.dispatch_a11y_link_action(link_ids[0], Action::Click, window, cx)
    });
    assert!(clicked);
    assert_eq!(&*opened.borrow(), &["https://example.com/guide"]);

    // Dispatch Action::Focus on link 1 -> moves window focus onto link 1 so Enter activates it.
    fixture.focus_before();
    let focused = fixture.update(|text, window, cx| {
        text.dispatch_a11y_link_action(link_ids[1], Action::Focus, window, cx)
    });
    fixture.draw();
    assert!(focused);
    assert_ne!(fixture.focused(), Some(fixture.before.clone()));
    fixture.key("enter");
    assert_eq!(
        &*opened.borrow(),
        &["https://example.com/guide", "mailto:support@example.com"]
    );
}

#[gpui::test]
fn set_content_with_shorter_text_clears_entity_and_accesskit_selection(cx: &mut TestAppContext) {
    let mut fixture = SelectableFixture::open(cx, 420., |window, cx| {
        SelectableRichText::new(
            RichText::new()
                .text("Long initial content with ")
                .bold("multiple words")
                .text(" and a ")
                .link("guide", "https://example.com/guide"),
            window,
            cx,
        )
        .label("Status")
    });

    let old_plain = fixture.plain_text();
    fixture.shortcut("a");
    assert_eq!(fixture.selection(), 0..old_plain.len());
    let before_tree = Tree::new(tree_update(&mut fixture), true);
    assert_eq!(
        before_tree
            .state()
            .root()
            .text_selection()
            .expect("select-all publishes selection before replacement")
            .text(),
        old_plain
    );

    // Replace with much shorter text.
    fixture.update(|text, _, cx| {
        text.set_content(RichText::new().text("Short"), cx);
    });
    fixture.draw();

    assert!(
        fixture.selection().is_empty(),
        "entity selection must be empty after set_content, got {:?}",
        fixture.selection()
    );

    let after_update = tree_update(&mut fixture);
    let root_id = after_update.tree.as_ref().expect("tree root").root;
    let root = find_node(&after_update, root_id);
    if let Some(selection) = root.text_selection() {
        assert_eq!(
            selection.anchor, selection.focus,
            "next AccessKit tree must not publish a non-empty selection after set_content: {selection:?}"
        );
        assert_eq!(
            selection.anchor.character_index, 0,
            "next AccessKit tree must not retain a stale offset after set_content: {selection:?}"
        );
    }

    let after_tree = Tree::new(after_update, true);
    let consumer_root = after_tree.state().root();
    assert_eq!(consumer_root.document_range().text(), "Short");
    if let Some(selection) = consumer_root.text_selection() {
        assert!(
            selection.is_degenerate() && selection.text().is_empty(),
            "next AccessKit tree must publish no selected text after set_content, got {:?}",
            selection.text()
        );
    }
}

#[gpui::test]
fn stale_text_run_selection_is_refused_after_set_content_even_with_same_line_text(
    cx: &mut TestAppContext,
) {
    let mut fixture = SelectableFixture::open(cx, 420., |window, cx| {
        SelectableRichText::new(
            RichText::new().text("Same first line\nOld second line"),
            window,
            cx,
        )
        .label("Notes")
    });

    let old_update = tree_update(&mut fixture);
    let old_root = find_node(
        &old_update,
        old_update.tree.as_ref().expect("tree root").root,
    );
    let old_first_run = old_root
        .children()
        .iter()
        .copied()
        .find(|id| find_node(&old_update, *id).role() == Role::TextRun)
        .expect("old first TextRun node");

    let old_selection = TextSelection {
        anchor: TextPosition {
            node: old_first_run,
            character_index: 0,
        },
        focus: TextPosition {
            node: old_first_run,
            character_index: 4,
        },
    };
    assert!(set_a11y_selection(&mut fixture, old_selection));
    assert_eq!(fixture.selected_text(), "Same");

    // Replace content keeping the exact same first-line text, then publish the new tree.
    fixture.update(|text, _, cx| {
        text.set_content(RichText::new().text("Same first line\nNew second line"), cx);
    });
    fixture.draw();

    let new_update = tree_update(&mut fixture);
    let new_root = find_node(
        &new_update,
        new_update.tree.as_ref().expect("tree root").root,
    );
    let new_first_run = new_root
        .children()
        .iter()
        .copied()
        .find(|id| find_node(&new_update, *id).role() == Role::TextRun)
        .expect("new first TextRun node");

    // After the new tree is published, SetTextSelection aimed at the old run id must be refused.
    assert!(
        !set_a11y_selection(&mut fixture, old_selection),
        "SetTextSelection aimed at an old TextRun NodeId must be refused after set_content even when line text is unchanged"
    );
    assert!(
        fixture.selection().is_empty(),
        "refused stale SetTextSelection must keep selection empty, got {:?}",
        fixture.selection()
    );

    // The newly published run id must be distinct and accepted.
    assert_ne!(
        new_first_run, old_first_run,
        "set_content must not reuse TextRun NodeIds from the replaced content"
    );
    let new_selection = TextSelection {
        anchor: TextPosition {
            node: new_first_run,
            character_index: 0,
        },
        focus: TextPosition {
            node: new_first_run,
            character_index: 4,
        },
    };
    assert!(set_a11y_selection(&mut fixture, new_selection));
    assert_eq!(fixture.selected_text(), "Same");
}

#[gpui::test]
fn stale_link_click_is_refused_after_set_content_even_at_same_link_index(cx: &mut TestAppContext) {
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let opened_cb = opened.clone();
    let mut fixture = SelectableFixture::open(cx, 420., move |window, cx| {
        let opened = opened_cb.clone();
        SelectableRichText::new(
            RichText::new()
                .text("Open ")
                .link("Docs", "https://example.com/old"),
            window,
            cx,
        )
        .label("Links")
        .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });

    let old_update = tree_update(&mut fixture);
    let old_link_id = old_update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Link)
        .expect("old Link node")
        .0;

    assert!(fixture.update(|text, window, cx| {
        text.dispatch_a11y_link_action(old_link_id, Action::Click, window, cx)
    }));
    assert_eq!(&*opened.borrow(), &["https://example.com/old"]);
    opened.borrow_mut().clear();

    // Replace content with a link at the exact same index (0) pointing to another URL, then publish the new tree.
    fixture.update(|text, _, cx| {
        text.set_content(
            RichText::new()
                .text("Open ")
                .link("Docs", "https://example.com/new"),
            cx,
        );
    });
    fixture.draw();

    let new_update = tree_update(&mut fixture);
    let (new_link_id, new_link_node) = new_update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Link)
        .expect("new Link node");
    let new_link_id = *new_link_id;
    assert_eq!(new_link_node.url(), Some("https://example.com/new"));

    // After the new tree is published, Action::Click aimed at the old link id must be refused.
    let stale_clicked = fixture.update(|text, window, cx| {
        text.dispatch_a11y_link_action(old_link_id, Action::Click, window, cx)
    });
    assert!(
        !stale_clicked,
        "Action::Click aimed at an old Link NodeId must be refused after set_content even when the new content has a link at the same index"
    );
    assert!(
        opened.borrow().is_empty(),
        "refused stale Link Click must not open the old or new URL: {:?}",
        *opened.borrow()
    );

    // The newly published link id must be distinct and activate the new URL.
    assert_ne!(
        new_link_id, old_link_id,
        "set_content must not reuse Link NodeIds from the replaced content"
    );
    assert!(fixture.update(|text, window, cx| {
        text.dispatch_a11y_link_action(new_link_id, Action::Click, window, cx)
    }));
    assert_eq!(&*opened.borrow(), &["https://example.com/new"]);
}

#[gpui::test]
fn clipped_multiline_selectable_exposes_only_whole_rows_in_a11y_while_keyboard_copies_all(
    cx: &mut TestAppContext,
) {
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let opened_cb = opened.clone();
    let mut fixture = SelectableFixture::open(cx, 480., move |window, cx| {
        let opened = opened_cb.clone();
        SelectableRichText::new(
            RichText::new()
                .text("First row ")
                .link("Row one", "https://example.com/row1")
                .text("\nSecond row ")
                .link("Row two", "https://example.com/row2"),
            window,
            cx,
        )
        .label("Clipped doc")
        .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });

    let full_plain = fixture.plain_text();
    assert_eq!(full_plain, "First row Row one\nSecond row Row two");
    let rows = fixture.read(SelectableRichText::visual_rows);
    assert_eq!(rows.len(), 2, "expected 2 visual rows: {rows:?}");

    let row1_bounds = fixture.bounds_for_bytes(range_of(&full_plain, "First row"))[0];
    let row2_bounds = fixture.bounds_for_bytes(range_of(&full_plain, "Second row"))[0];
    assert!(
        row2_bounds.top() >= row1_bounds.bottom() - px(0.5),
        "second row {row2_bounds:?} must sit below first row {row1_bounds:?}"
    );

    // Before clipping: both rows' runs and both links are published.
    let unclipped = tree_update(&mut fixture);
    let unclipped_links: Vec<(NodeId, &Node)> = unclipped
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Link)
        .map(|(id, node)| (*id, node))
        .collect();
    assert_eq!(unclipped_links.len(), 2);
    let row2_link_id = unclipped_links
        .iter()
        .find(|(_, node)| node.label() == Some("Row two"))
        .expect("row 2 link node")
        .0;
    let unclipped_tree = Tree::new(unclipped, true);
    assert_eq!(
        unclipped_tree.state().root().document_range().text(),
        full_plain
    );

    // Constrain container height to cut mid-second-row (1.5 rows).
    let mid_second_row = row1_bounds.size.height + (row2_bounds.size.height * 0.5).floor();
    fixture.set_height(Some(mid_second_row));
    let container_bounds = fixture.bounds("srt-container");
    assert!(
        (container_bounds.size.height - mid_second_row).abs() <= px(0.5),
        "container must cut mid-second-row ({mid_second_row:?}): {container_bounds:?}"
    );

    let clipped = tree_update(&mut fixture);
    let clipped_root_id = clipped.tree.as_ref().expect("tree root").root;
    let clipped_root = find_node(&clipped, clipped_root_id);
    let clipped_root_bounds = clipped_root.bounds().expect("Document node has bounds");
    let scale = f64::from(fixture.visual.update(|window, _| window.scale_factor()));
    let published_height = (clipped_root_bounds.y1 - clipped_root_bounds.y0) / scale;
    assert!(
        (published_height - f64::from(f32::from(mid_second_row))).abs() <= 0.5,
        "SelectableRichText bounds must be clipped to mid-second-row ({mid_second_row:?}), got {published_height}"
    );

    // 1. Accessibility runs and tree publish ONLY the whole first row (and only row 1's link).
    let clipped_runs = fixture.update(|text, window, _| text.a11y_runs(window));
    assert_eq!(
        clipped_runs.len(),
        1,
        "only the whole first row should be published in a11y_runs when row 2 is cut: {clipped_runs:?}"
    );
    assert_eq!(
        clipped_runs[0].text.trim_end_matches('\n'),
        "First row Row one"
    );

    let run_nodes: Vec<&Node> = clipped_root
        .children()
        .iter()
        .map(|id| find_node(&clipped, *id))
        .filter(|node| node.role() == Role::TextRun)
        .collect();
    assert_eq!(
        run_nodes.len(),
        1,
        "clipped Document must publish TextRun nodes only for the whole first row: {run_nodes:?}"
    );
    assert_eq!(
        run_nodes[0]
            .value()
            .map(|value| value.trim_end_matches('\n')),
        Some("First row Row one")
    );

    let link_nodes: Vec<(NodeId, &Node)> = clipped_root
        .children()
        .iter()
        .map(|id| (*id, find_node(&clipped, *id)))
        .filter(|(_, node)| node.role() == Role::Link)
        .collect();
    assert_eq!(
        link_nodes.len(),
        1,
        "clipped Document must publish Link children only for the whole first row: {link_nodes:?}"
    );
    let clipped_row1_link_id = link_nodes[0].0;
    assert_eq!(link_nodes[0].1.label(), Some("Row one"));
    assert_eq!(link_nodes[0].1.url(), Some("https://example.com/row1"));
    assert!(
        clipped.nodes.iter().all(|(id, _)| *id != row2_link_id),
        "cut second row's Link NodeId must not remain in the published tree"
    );
    assert!(
        !fixture.update(|text, window, cx| {
            text.dispatch_a11y_link_action(row2_link_id, Action::Click, window, cx)
        }),
        "cut second row's link must not be activatable via AccessKit"
    );
    assert!(opened.borrow().is_empty());

    let consumer = Tree::new(clipped, true);
    let consumer_root = consumer.state().root();
    assert_eq!(
        consumer_root.document_range().text().trim_end_matches('\n'),
        "First row Row one"
    );
    let consumer_links: Vec<_> = consumer_root
        .filtered_children(&common_filter)
        .filter(|node| node.role() == Role::Link)
        .collect();
    assert_eq!(consumer_links.len(), 1);
    assert_eq!(consumer_links[0].label().as_deref(), Some("Row one"));

    // Row 1's link remains activatable via AccessKit.
    assert!(fixture.update(|text, window, cx| {
        text.dispatch_a11y_link_action(clipped_row1_link_id, Action::Click, window, cx)
    }));
    assert_eq!(&*opened.borrow(), &["https://example.com/row1"]);

    // 2. Keyboard Select All and Copy still cover the whole text (both rows).
    fixture.focus_text();
    fixture.shortcut("a");
    assert_eq!(
        fixture.selection(),
        0..full_plain.len(),
        "keyboard Select All must still cover the whole text when height-clipped"
    );
    fixture.shortcut("c");
    assert_eq!(
        fixture.clipboard().as_deref(),
        Some(full_plain.as_str()),
        "keyboard Copy must still copy the whole text when height-clipped"
    );

    // Publishing the AccessKit tree with a full-document selection while clipped still exposes only row 1.
    let after_select_all = tree_update(&mut fixture);
    let after_select_all_tree = Tree::new(after_select_all, true);
    assert_eq!(
        after_select_all_tree
            .state()
            .root()
            .document_range()
            .text()
            .trim_end_matches('\n'),
        "First row Row one"
    );
}
