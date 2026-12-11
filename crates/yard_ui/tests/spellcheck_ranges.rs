#![cfg(feature = "dev")]
#![allow(clippy::single_range_in_vec_init)] // A single misspelling is a one-element range list.
//! Ranges for `yard_ui/spellcheck` (#78 part A): the system counts in UTF-16,
//! Rust in UTF-8 bytes. Misspellings come back as UTF-8 byte ranges of the text
//! given; a word asked for suggestions goes to the system as a UTF-16 range.
//! Bad ranges from the system are dropped, never panicking.
//!
//! The memory backend holds checks (`set_manual(true)`) so each test replies with
//! the exact UTF-16 ranges a system would send. The assumed API and seams are
//! listed in `support/spellcheck.rs`.

#[allow(dead_code)]
#[path = "support/spellcheck.rs"]
mod support;

use gpui::{Entity, TestAppContext};
use std::ops::Range;
use support::*;
use tempfile::TempDir;
use yard_ui::{SpellcheckBackend, SpellcheckField, SpellcheckOp};

/// "vườnn" decomposed: v, u + horn, o + horn + grave, n, n.
const VUONN_NFD: &str = "vu\u{31B}o\u{31B}\u{300}nn";
/// "vườnn" composed: v, ư, ờ, n, n.
const VUONN_NFC: &str = "v\u{1B0}\u{1EDD}nn";

fn setup(
    cx: &mut TestAppContext,
    tag: &str,
) -> (SpellcheckBackend, Entity<SpellcheckField>, TempDir) {
    let backend = memory(&[tag]);
    backend.set_manual(true);
    let data = TempDir::new().unwrap();
    install(cx, &backend, data.path());
    let field = ready_field(cx, tag);
    (backend, field, data)
}

/// Checks `text`, replies with `utf16` as the system, and waits for `expected`
/// (never empty, so the reply is known to have been handled).
fn check_with_reply(
    cx: &mut TestAppContext,
    backend: &SpellcheckBackend,
    field: &Entity<SpellcheckField>,
    text: &str,
    utf16: Vec<Range<usize>>,
    expected: &[Range<usize>],
) {
    assert!(!expected.is_empty());
    type_and_wait(cx, field, text);
    let pending = take_pending(cx, backend);
    assert_eq!(pending.text(), text, "the system receives the text given");
    pending.reply_utf16(utf16);
    wait_for_misspellings(cx, field, expected);
    settle(cx);
    assert_eq!(misspellings(cx, field), expected);
}

fn suggest_ranges(backend: &SpellcheckBackend) -> Vec<(String, Range<usize>)> {
    backend
        .calls()
        .into_iter()
        .filter_map(|call| match call.op {
            SpellcheckOp::Suggest {
                text, range_utf16, ..
            } => Some((text, range_utf16)),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn ranges_after_emoji_map_to_utf8(cx: &mut TestAppContext) {
    let (backend, field, _data) = setup(cx, "en-US");
    // UTF-16: 😀 0..2, speling 3..10, 👍🏽 11..15, teh 16..19.
    // UTF-8:  😀 0..4, speling 5..12, 👍🏽 13..21, teh 22..25.
    let text = "😀 speling 👍🏽 teh";

    check_with_reply(
        cx,
        &backend,
        &field,
        text,
        vec![3..10, 16..19],
        &[5..12, 22..25],
    );

    assert_eq!(&text[5..12], "speling");
    assert_eq!(&text[22..25], "teh");
}

#[gpui::test]
fn ranges_in_composed_vietnamese_map_to_utf8(cx: &mut TestAppContext) {
    let (backend, field, _data) = setup(cx, "vi-VN");
    // UTF-16: Tôi 0..3, yêu 4..7, vườnn 8..13.
    // UTF-8:  Tôi 0..4, yêu 5..9, vườnn 10..18.
    let text = format!("T\u{F4}i y\u{EA}u {VUONN_NFC}");

    check_with_reply(cx, &backend, &field, &text, vec![8..13], &[10..18]);

    assert_eq!(&text[10..18], VUONN_NFC);
}

#[gpui::test]
fn ranges_in_decomposed_vietnamese_map_to_utf8(cx: &mut TestAppContext) {
    let (backend, field, _data) = setup(cx, "vi-VN");
    // UTF-16: Tôi 0..4, yêu 5..9, vườnn 10..18.
    // UTF-8:  Tôi 0..5, yêu 6..11, vườnn 12..23.
    let text = format!("To\u{302}i ye\u{302}u {VUONN_NFD}");

    check_with_reply(
        cx,
        &backend,
        &field,
        &text,
        vec![0..4, 10..18],
        &[0..5, 12..23],
    );

    assert_eq!(&text[0..5], "To\u{302}i");
    assert_eq!(&text[12..23], VUONN_NFD);
}

#[gpui::test]
fn out_of_bounds_and_non_boundary_ranges_from_the_system_are_dropped(cx: &mut TestAppContext) {
    let (backend, field, _data) = setup(cx, "vi-VN");
    // UTF-16 (19 units): 😀 0..2, vườnn 3..11 (v 3, u 4, horn 5, ...), speling 12..19.
    // UTF-8 (24 bytes):  😀 0..4, vườnn 5..16, speling 17..24.
    let text = format!("😀 {VUONN_NFD} speling");

    check_with_reply(
        cx,
        &backend,
        &field,
        &text,
        vec![
            0..1,                         // half of the emoji's surrogate pair
            1..11,                        // starts inside the surrogate pair
            3..5,                         // "vu" without its horn: splits a character
            12..40,                       // runs past the end
            19..25,                       // starts at the end
            Range { start: 15, end: 12 }, // reversed
            7..7,                         // empty
            usize::MAX - 1..usize::MAX,   // far out of bounds
            12..19,                       // the one good range: speling
        ],
        &[17..24],
    );

    assert_eq!(&text[17..24], "speling");
}

#[gpui::test]
fn a_word_asked_for_suggestions_reaches_the_system_as_utf16(cx: &mut TestAppContext) {
    let (backend, field, _data) = setup(cx, "vi-VN");
    backend.misspell("vi-VN", VUONN_NFD, &["v\u{1B0}\u{1EDD}n"]);
    let text = format!("😀 {VUONN_NFD} speling");
    check_with_reply(cx, &backend, &field, &text, vec![3..11], &[5..16]);

    let suggested = suggestions(cx, &field, 5..16);

    assert_eq!(suggested, tags(&["v\u{1B0}\u{1EDD}n"]));
    assert_eq!(suggest_ranges(&backend), vec![(text, 3..11)]);
}

#[gpui::test]
fn bad_suggestion_ranges_ask_nothing_and_never_panic(cx: &mut TestAppContext) {
    let (backend, field, _data) = setup(cx, "vi-VN");
    backend.misspell("vi-VN", VUONN_NFD, &["v\u{1B0}\u{1EDD}n"]);
    let text = format!("😀 {VUONN_NFD} speling");
    check_with_reply(cx, &backend, &field, &text, vec![3..11], &[5..16]);

    let valid = action_target(cx, &field, 5..16).expect("marked word has an action target");
    for range in [
        1..4,                        // inside the emoji
        5..7,                        // "vu" splits u from its horn
        8..16,                       // starts inside the horn's two bytes
        17..99,                      // past the end
        Range { start: 16, end: 5 }, // reversed
        9..9,                        // empty
    ] {
        assert!(
            action_target(cx, &field, range.clone()).is_none(),
            "{range:?} is not a marked word of the text"
        );
        let mut bad = valid.clone();
        bad.range = range.clone();
        assert!(
            suggestions_for_target(cx, &field, &bad).is_empty(),
            "{range:?} is not a word of the text"
        );
    }

    assert!(
        suggest_ranges(&backend).is_empty(),
        "a bad range must not reach the system"
    );
}

#[gpui::test]
fn cross_word_and_partial_word_ranges_from_the_system_are_dropped(cx: &mut TestAppContext) {
    let (backend, field, _data) = setup(cx, "en-US");
    // UTF-16 & UTF-8: "correct" 0..7, "words" 8..13, "speling" 14..21.
    let text = "correct words speling";

    check_with_reply(
        cx,
        &backend,
        &field,
        text,
        vec![
            0..13,  // crosses word boundary ("correct words")
            0..8,   // includes trailing space ("correct ")
            7..13,  // includes leading space (" words")
            1..5,   // interior of a word ("orre")
            0..4,   // prefix of a word ("corr")
            3..7,   // suffix of a word ("rect")
            9..12,  // interior of second word ("ord")
            14..21, // the one exact whole-word range: "speling"
        ],
        &[14..21],
    );

    assert_eq!(&text[14..21], "speling");
}

#[gpui::test]
fn overlapping_ranges_from_the_system_are_dropped(cx: &mut TestAppContext) {
    let (backend, field, _data) = setup(cx, "en-US");

    // Overlapping spans inside and across words must never survive into marks.
    let text = "abcdef speling";
    check_with_reply(
        cx,
        &backend,
        &field,
        text,
        vec![
            0..4,  // "abcd" (partial and overlaps 2..6)
            2..6,  // "cdef" (partial and overlaps 0..4)
            7..14, // "speling"
        ],
        &[7..14],
    );

    // Contradictory/overlapping spans that include a whole word alongside a wider span
    // must never publish overlapping marks.
    let text_two = "foo-bar words speling";
    type_and_wait(cx, &field, text_two);
    let pending = take_pending(cx, &backend);
    pending.reply_utf16(vec![
        0..7,   // "foo-bar" overlaps both 0..3 and 4..7
        0..3,   // "foo"
        4..7,   // "bar"
        8..13,  // "words"
        8..21,  // "words speling" crosses words and overlaps 8..13 and 14..21
        14..21, // "speling"
    ]);
    settle(cx);
    let marks = misspellings(cx, &field);
    assert!(
        !marks.contains(&(8..21)),
        "a range crossing words must be dropped: {marks:?}"
    );
    for pair in marks.windows(2) {
        assert!(
            pair[0].end <= pair[1].start,
            "published marks must never overlap: {marks:?}"
        );
    }
    assert!(
        !(marks.contains(&(0..7)) && (marks.contains(&(0..3)) || marks.contains(&(4..7)))),
        "overlapping spans on a hyphenated token must never both survive: {marks:?}"
    );

    // Duplicate/overlapping identical spans for the same word are dropped as contradictory.
    let text_three = "hello speling";
    check_with_reply(
        cx,
        &backend,
        &field,
        text_three,
        vec![0..5, 0..5, 6..13],
        &[6..13],
    );
}
