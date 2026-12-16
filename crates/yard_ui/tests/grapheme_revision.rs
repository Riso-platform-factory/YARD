// Exercise the pure editing state directly, beside its existing unit tests.
#[allow(dead_code)]
#[path = "../src/text_input/editing.rs"]
mod editing;

use editing::{Edit, Editing};
use unicode_segmentation::UnicodeSegmentation;

fn check(editing: &Editing) {
    let text = editing.text();
    let starts: Vec<usize> = text.grapheme_indices(true).map(|(at, _)| at).collect();
    for offset in text.char_indices().map(|(at, _)| at).chain([text.len()]) {
        let floor = if offset == text.len() {
            offset
        } else {
            starts
                .iter()
                .copied()
                .take_while(|at| *at <= offset)
                .last()
                .unwrap_or(0)
        };
        assert_eq!(editing.grapheme_boundary(offset), floor, "floor {offset}");
        assert_eq!(
            editing.previous_grapheme(offset),
            starts
                .iter()
                .copied()
                .take_while(|at| *at < offset)
                .last()
                .unwrap_or(0),
            "previous {offset}"
        );
        assert_eq!(
            editing.next_grapheme(offset),
            starts
                .iter()
                .copied()
                .find(|at| *at > offset)
                .unwrap_or(text.len()),
            "next {offset}"
        );
    }
}

#[test]
fn long_combining_and_flag_runs_keep_unicode_boundaries() {
    for text in [format!("a{}z", "\u{301}".repeat(2048)), "🇻🇳".repeat(1024)] {
        let mut editing = Editing::new();
        editing.set_text(text);
        check(&editing);
        check(&editing); // Repeat reads of the same revision.
    }
}

#[test]
fn boundaries_refresh_after_replace_ime_cancel_undo_redo_and_set_text() {
    let mut editing = Editing::new();
    editing.set_text("🇻🇳".repeat(1024));
    check(&editing);
    // Inserting one regional indicator changes all subsequent flag pairings.
    editing.replace(Some(0..0), "🇯", Edit::Other);
    check(&editing);
    assert!(editing.undo());
    check(&editing);
    assert!(editing.redo());
    check(&editing);
    editing.compose_bytes(Some(0..4), "a\u{301}", None);
    check(&editing);
    assert!(editing.cancel_composition());
    check(&editing);
    editing.set_text(format!("a{}z", "\u{301}".repeat(2048)));
    check(&editing);
    editing.replace(Some(0..1), "ab", Edit::Other);
    check(&editing);
}
