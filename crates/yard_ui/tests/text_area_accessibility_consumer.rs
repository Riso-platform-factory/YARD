#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/text_area.rs"]
mod support;

#[allow(dead_code)]
#[path = "support/text_area_text_system.rs"]
mod text_system;

use accesskit_consumer::Tree;
use gpui::{
    TestAppContext,
    accesskit::{Role, TextPosition, TextSelection, TreeUpdate},
};
use std::sync::Arc;
use support::Fixture;
use yard_ui::TextArea;

fn tree_update(f: &mut Fixture) -> TreeUpdate {
    f.update(|area, window, _| area.a11y_tree_update(window))
}

fn set_selection(f: &mut Fixture, selection: TextSelection) -> bool {
    f.update(|area, window, cx| area.set_a11y_selection_by_id(selection, window, cx))
}

#[gpui::test]
fn oversized_grapheme_has_utf8_safe_slots_that_snap_to_the_cluster_start(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 4000., Some(3), false);
    let cluster = format!("é{}", "\u{301}".repeat(130));
    let value = format!("a{cluster}z");
    assert!(cluster.len() > u8::MAX as usize);
    f.set_text(&value);
    let update = tree_update(&mut f);
    let mut inside = None;
    for (id, node) in &update.nodes {
        if node.role() != Role::TextRun {
            continue;
        }
        let text = node.value().expect("text run value");
        let mut byte = 0;
        for (index, length) in node.character_lengths().iter().copied().enumerate() {
            byte += usize::from(length);
            assert!(
                text.is_char_boundary(byte),
                "slot {} ends inside a scalar",
                index + 1
            );
            if text.contains(cluster.as_str()) && byte > 1 && byte < 1 + cluster.len() {
                inside = Some(TextPosition {
                    node: *id,
                    character_index: index + 1,
                });
            }
        }
        assert_eq!(byte, text.len());
    }
    let inside = inside.expect("long grapheme needs a slot inside it");
    let tree = Tree::new(update, true);
    let root = tree.state().root();
    let mut range = root.document_range();
    assert_eq!(range.text(), value);
    range.set_end(root.text_position_from_global_utf16_index(1).unwrap());
    assert_eq!(range.text(), "a");
    let mut rest = root.document_range();
    rest.set_start(root.text_position_from_global_utf16_index(1).unwrap());
    assert_eq!(rest.text(), format!("{cluster}z"));

    let selection = TextSelection {
        anchor: inside,
        focus: inside,
    };
    assert!(set_selection(&mut f, selection));
    assert_eq!(f.read(TextArea::selection), 1..1);
    let tree = Tree::new(tree_update(&mut f), true);
    let root = tree.state().root();
    assert_eq!(
        root.text_selection_anchor()
            .unwrap()
            .to_global_utf16_index(),
        1
    );
    assert_eq!(
        root.text_selection_focus().unwrap().to_global_utf16_index(),
        1
    );
}

#[gpui::test]
fn the_consumer_reads_wrapped_rtl_rows_in_logical_order_and_round_trips_selection(
    cx: &mut TestAppContext,
) {
    let mut headless = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(text_system::TestTextSystem::BackwardHebrew),
    );
    let mut f = Fixture::new(&mut headless, 80., Some(2), false);
    let hebrew = "אבגדהוזחטיכלמנסעפצקרשת".repeat(2);
    let value = format!("{hebrew}\nnext");
    f.set_text(&value);
    let rows = f.read(TextArea::visual_rows);
    assert!(rows.len() > 3);
    f.shortcut("a");
    let before = f.update(|area, window, _| area.a11y_selection(window));
    let update = tree_update(&mut f);
    let raw_parent = update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::MultilineTextInput)
        .unwrap();
    let ordered_runs: Vec<_> = raw_parent
        .1
        .children()
        .iter()
        .map(|id| {
            &update
                .nodes
                .iter()
                .find(|(candidate, _)| candidate == id)
                .unwrap()
                .1
        })
        .collect();
    let newline_runs: Vec<_> = ordered_runs
        .iter()
        .filter_map(|run| run.value().and_then(|text| text.strip_suffix('\n')))
        .collect();
    assert_eq!(newline_runs.len(), 1);
    assert!(!newline_runs[0].is_empty());
    assert!(
        hebrew.ends_with(newline_runs[0]),
        "LF follows the logical end"
    );
    let reported = *raw_parent
        .1
        .text_selection()
        .expect("parent text selection");

    let tree = Tree::new(update, true);
    let root = tree.state().root();
    assert_eq!(root.document_range().text(), value);
    assert_eq!(root.text_selection().unwrap().text(), value);
    assert!(set_selection(&mut f, reported));
    assert_eq!(
        f.update(|area, window, _| area.a11y_selection(window)),
        before
    );
    let tree = Tree::new(tree_update(&mut f), true);
    assert_eq!(tree.state().root().text_selection().unwrap().text(), value);
}

#[gpui::test]
fn wrapping_inside_a_cluster_publishes_no_selection_slot_inside_it(cx: &mut TestAppContext) {
    let mut headless = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(text_system::TestTextSystem::SplitEmojiGlyphs),
    );
    let mut f = Fixture::new(&mut headless, 28., Some(8), false);
    let cluster = "👩‍💻";
    let value = format!("a{cluster}b");
    f.set_text(&value);
    assert!(f.read(TextArea::visual_rows).len() > 1);
    let mut offset = 0;
    let runs = f.update(|area, window, _| area.a11y_runs(window));
    assert!(runs.iter().any(|run| run.text.contains(cluster)));
    for run in &runs {
        for length in &run.character_lengths {
            offset += usize::from(*length);
            assert!(
                [1, 1 + cluster.len(), value.len()].contains(&offset),
                "slot at byte {offset}"
            );
        }
    }
    assert_eq!(offset, value.len());

    f.keys("left shift-left");
    assert_eq!(f.read(TextArea::selection), 1..1 + cluster.len());
    let before = f.update(|area, window, _| area.a11y_selection(window));
    let update = tree_update(&mut f);
    let reported = *update
        .nodes
        .iter()
        .find_map(|(_, node)| node.text_selection())
        .unwrap();
    let tree = Tree::new(update, true);
    assert_eq!(
        tree.state().root().text_selection().unwrap().text(),
        cluster
    );
    assert!(set_selection(&mut f, reported));
    assert_eq!(
        f.update(|area, window, _| area.a11y_selection(window)),
        before
    );
}

#[gpui::test]
fn a_wide_row_splits_at_accesskit_slot_limit_and_links_runs_for_word_movement(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::new(cx, 10_000., Some(2), false);
    let value = "a ".repeat(400);
    f.set_text(&value);
    assert_eq!(f.read(TextArea::visual_rows).len(), 1);
    let update = tree_update(&mut f);
    let parent = update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::MultilineTextInput)
        .unwrap();
    let children = parent.1.children();
    assert!(children.len() > 1);
    for (index, child) in children.iter().enumerate() {
        let run = &update.nodes.iter().find(|(id, _)| id == child).unwrap().1;
        assert_eq!(run.role(), Role::TextRun);
        assert!((1..=255).contains(&run.character_lengths().len()));
        assert_eq!(run.next_on_line(), children.get(index + 1).copied());
        assert_eq!(
            run.previous_on_line(),
            index.checked_sub(1).map(|index| children[index])
        );
    }

    let tree = Tree::new(update, true);
    let root = tree.state().root();
    assert_eq!(root.document_range().text(), value);
    for index in [254, 256, 258] {
        let before = root.text_position_from_global_utf16_index(index).unwrap();
        assert_eq!(
            before.forward_to_word_start().to_global_utf16_index(),
            index + 2
        );
    }
}

fn check_scalar_aligned_slot_limit(cx: &mut TestAppContext, prefix_len: usize, marks: usize) {
    // The test shaper advances even for combining marks. Give it enough
    // width to keep this entire value on one visual row.
    let mut f = Fixture::new(cx, 500_000., Some(2), false);
    let prefix = "a".repeat(prefix_len);
    let cluster = format!("é{}", "\u{301}".repeat(marks));
    let value = format!("{prefix}{cluster} z");
    f.set_text(&value);
    assert_eq!(f.read(TextArea::visual_rows).len(), 1);

    let mut update = tree_update(&mut f);
    let parent = update
        .nodes
        .iter()
        .position(|(_, node)| node.role() == Role::MultilineTextInput)
        .unwrap();
    let children = update.nodes[parent].1.children();
    assert!(children.len() > 1, "the slot limit requires multiple runs");
    let first_run = children[0];
    let mut byte = 0;
    let mut inside = None;
    let mut first_run_end = None;
    for id in children {
        let run = &update
            .nodes
            .iter()
            .find(|(candidate, _)| candidate == id)
            .unwrap()
            .1;
        let text = run.value().unwrap();
        let lengths = run.character_lengths();
        assert!(
            (1..=255).contains(&lengths.len()),
            "published {} slots",
            lengths.len()
        );
        let mut local = 0;
        for (index, length) in lengths.iter().copied().enumerate() {
            if byte + local > prefix_len && byte + local < prefix_len + cluster.len() {
                // Keep the last interior position to exercise a continuation
                // run when the cluster is larger than a whole run.
                inside = Some(TextPosition {
                    node: *id,
                    character_index: index,
                });
            }
            local += usize::from(length);
            assert!(
                text.is_char_boundary(local),
                "slot ends inside a UTF-8 scalar"
            );
        }
        assert_eq!(local, text.len());
        byte += local;
        if *id == first_run {
            first_run_end = Some(TextPosition {
                node: *id,
                character_index: lengths.len(),
            });
        }
    }
    assert_eq!(byte, value.len());
    let inside = inside.expect("at least one published slot lies inside the grapheme");
    let run_end = first_run_end.unwrap();
    update.nodes[parent].1.set_text_selection(TextSelection {
        anchor: run_end,
        focus: run_end,
    });
    let tree = Tree::new(update, true);
    let root = tree.state().root();
    assert_eq!(root.document_range().text(), value);
    let position = root.text_selection_focus().unwrap();
    let next_word = prefix_len + cluster.encode_utf16().count() + 1;
    assert!(position.to_global_utf16_index() < next_word);
    assert_eq!(
        position.forward_to_word_start().to_global_utf16_index(),
        next_word
    );

    assert!(set_selection(
        &mut f,
        TextSelection {
            anchor: inside,
            focus: inside
        }
    ));
    assert_eq!(f.read(TextArea::selection), prefix_len..prefix_len);
    let tree = Tree::new(tree_update(&mut f), true);
    assert_eq!(
        tree.state()
            .root()
            .text_selection_focus()
            .unwrap()
            .to_global_utf16_index(),
        prefix_len
    );
}

#[gpui::test]
fn scalar_alignment_counts_all_pieces_before_filling_a_run(cx: &mut TestAppContext) {
    // ceil(510 / 255) is two, but these two-byte scalars require three pieces.
    check_scalar_aligned_slot_limit(cx, 253, 254);
}

#[gpui::test]
fn a_grapheme_larger_than_one_run_keeps_all_pieces_and_snaps_continuations(
    cx: &mut TestAppContext,
) {
    // At most 127 of these scalars fit per slot. This grapheme needs 256 pieces.
    check_scalar_aligned_slot_limit(cx, 1, 127 * 255);
}

#[gpui::test]
fn building_narrow_runs_for_regional_indicators_scans_proportionally_to_text(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::new(cx, 100., Some(2), false);
    let text = "🇦".repeat(25_600);
    assert_eq!(text.len(), 100 * 1024);
    let before = f.read(TextArea::a11y_grapheme_bytes_scanned);
    f.set_text(&text);
    let runs = f.update(|area, window, _| area.a11y_runs(window));
    assert!(runs.len() > 1_000);
    assert_eq!(
        runs.iter()
            .map(|run| run.character_lengths.len())
            .sum::<usize>(),
        12_800
    );
    let scanned = f.read(TextArea::a11y_grapheme_bytes_scanned) - before;
    assert!(
        (text.len()..=text.len() * 4).contains(&scanned),
        "building runs visited {scanned} bytes for {} input bytes",
        text.len()
    );
}
