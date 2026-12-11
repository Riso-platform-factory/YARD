#![cfg(feature = "dev")]
#![allow(clippy::single_range_in_vec_init)] // A single misspelling is a one-element range list.
//! The checker service of `yard_ui/spellcheck` (#78 part A): checks wait
//! `SPELLCHECK_DELAY` (250 ms) after the last change, at most
//! `SPELLCHECK_MAX_WAIT` during continuous changes; only the text given is
//! checked, off the UI thread, one check at a time per field, newest first; a
//! late result for older text is dropped. Suggestions are asked off the UI
//! thread: up to five, in the system's order.
//!
//! The assumed API and seams are listed in `support/spellcheck.rs`.

#[allow(dead_code)]
#[path = "support/spellcheck.rs"]
mod support;

use gpui::TestAppContext;
use std::{thread, time::Duration};
use support::*;
use tempfile::TempDir;
use yard_ui::{
    SPELLCHECK_DELAY, SPELLCHECK_MAX_WAIT, Spellcheck, SpellcheckBackend, SpellcheckOp,
    SpellcheckStatus,
};

const MS: Duration = Duration::from_millis(1);

fn setup(cx: &mut TestAppContext, backend: &SpellcheckBackend) -> TempDir {
    let data = TempDir::new().unwrap();
    install(cx, backend, data.path());
    data
}

fn english() -> SpellcheckBackend {
    let backend = memory(&["en-US", "vi-VN"]);
    backend.misspell("en-US", "speling", &["spelling"]);
    backend.misspell("en-US", "teh", &["the"]);
    backend.misspell("vi-VN", "speling", &[]);
    backend
}

fn texts(backend: &SpellcheckBackend) -> Vec<String> {
    checks(backend).into_iter().map(|(_, text)| text).collect()
}

#[test]
fn the_delay_is_250_ms_and_the_maximum_wait_is_longer() {
    assert_eq!(SPELLCHECK_DELAY, Duration::from_millis(250));
    assert!(
        SPELLCHECK_MAX_WAIT > SPELLCHECK_DELAY + Duration::from_millis(100),
        "the maximum wait bounds continuous changes, so it is longer than the delay"
    );
}

#[gpui::test]
fn a_check_waits_250_ms_after_the_last_change(cx: &mut TestAppContext) {
    let backend = english();
    let _data = setup(cx, &backend);
    let field = ready_field(cx, "en-US");

    set_text(cx, &field, "a speling");
    cx.executor().advance_clock(100 * MS);
    set_text(cx, &field, "a speling teh");
    cx.executor().advance_clock(SPELLCHECK_DELAY - MS);
    settle(cx);
    assert!(
        checks(&backend).is_empty(),
        "no check before 250 ms have passed since the last change"
    );

    cx.executor().advance_clock(MS);
    wait_for_checks(cx, &backend, 1);
    assert_eq!(texts(&backend), vec!["a speling teh"]);
    wait_for_misspellings(cx, &field, &[2..9, 10..13]);
}

#[gpui::test]
fn continuous_changes_are_checked_after_the_maximum_wait(cx: &mut TestAppContext) {
    let backend = english();
    let _data = setup(cx, &backend);
    let field = ready_field(cx, "en-US");
    let step = 100 * MS;

    let mut text = String::from("speling");
    set_text(cx, &field, &text);
    let mut elapsed = Duration::ZERO;
    while elapsed + step < SPELLCHECK_MAX_WAIT {
        cx.executor().advance_clock(step);
        elapsed += step;
        text.push('!');
        set_text(cx, &field, &text);
        settle(cx);
        assert!(
            checks(&backend).is_empty(),
            "no check before the maximum wait ({elapsed:?} of continuous changes)"
        );
    }

    cx.executor().advance_clock(SPELLCHECK_MAX_WAIT - elapsed);
    wait_for_checks(cx, &backend, 1);
    assert_eq!(
        texts(&backend),
        vec![text],
        "the check after the maximum wait takes the newest text"
    );
}

#[gpui::test]
fn only_the_text_given_is_checked_off_the_ui_thread(cx: &mut TestAppContext) {
    let backend = english();
    let _data = setup(cx, &backend);
    let field = ready_field(cx, "en-US");
    let visible = "second visible line with speling\nthird visible line";

    type_and_wait(cx, &field, visible);
    wait_for_checks(cx, &backend, 1);

    assert_eq!(
        checks(&backend),
        vec![("en-US".to_owned(), visible.to_owned())]
    );
    let ui_thread = thread::current().id();
    for call in backend.calls() {
        if matches!(call.op, SpellcheckOp::Check { .. }) {
            assert_ne!(call.thread, ui_thread, "a check must run off the UI thread");
        }
    }
    wait_for_misspellings(cx, &field, &[25..32]);
}

#[gpui::test]
fn one_check_at_a_time_newest_first_and_late_results_dropped(cx: &mut TestAppContext) {
    let backend = english();
    backend.set_manual(true);
    let _data = setup(cx, &backend);
    let field = ready_field(cx, "en-US");

    type_and_wait(cx, &field, "first speling");
    let first = take_pending(cx, &backend);
    assert_eq!(first.text(), "first speling");

    type_and_wait(cx, &field, "second");
    type_and_wait(cx, &field, "third speling");
    settle(cx);
    assert!(
        backend.take_pending_check().is_none(),
        "a field has one check at a time"
    );

    // 6..13 would fit the newest text too: the result is dropped because its text is older.
    first.reply_utf16(vec![6..13]);
    settle(cx);
    assert!(
        misspellings(cx, &field).is_empty(),
        "a late result for older text must be dropped"
    );

    let next = take_pending(cx, &backend);
    assert_eq!(
        next.text(),
        "third speling",
        "the next check takes the newest text, skipping the ones in between"
    );
    next.reply_utf16(vec![6..13]);
    wait_for_misspellings(cx, &field, &[6..13]);

    assert_eq!(texts(&backend), vec!["first speling", "third speling"]);
}

#[gpui::test]
fn a_late_result_after_spelling_is_turned_off_is_dropped(cx: &mut TestAppContext) {
    let backend = english();
    backend.set_manual(true);
    let _data = setup(cx, &backend);
    let field = ready_field(cx, "en-US");

    type_and_wait(cx, &field, "a speling");
    let pending = take_pending(cx, &backend);
    set_spellcheck(cx, &field, Spellcheck::Off);
    pending.reply_utf16(vec![2..9]);
    settle(cx);

    assert_eq!(status(cx, &field), SpellcheckStatus::Off);
    assert!(misspellings(cx, &field).is_empty());
}

#[gpui::test]
fn fields_are_checked_independently(cx: &mut TestAppContext) {
    let backend = english();
    let _data = setup(cx, &backend);
    let first = ready_field(cx, "en-US");
    let second = ready_field(cx, "en-US");

    set_text(cx, &first, "speling here");
    set_text(cx, &second, "here is teh");
    cx.executor().advance_clock(SPELLCHECK_DELAY);
    wait_for_checks(cx, &backend, 2);

    wait_for_misspellings(cx, &first, &[0..7]);
    wait_for_misspellings(cx, &second, &[8..11]);
}

#[gpui::test]
fn turning_spelling_on_off_and_to_another_language_live(cx: &mut TestAppContext) {
    let backend = english();
    let _data = setup(cx, &backend);
    let field = field(cx, Spellcheck::Off);
    type_and_wait(cx, &field, "a speling");
    settle(cx);
    assert!(checks(&backend).is_empty());

    set_spellcheck(cx, &field, language("en-US"));
    wait_for_status(cx, &field, available("en-US"));
    cx.executor().advance_clock(SPELLCHECK_DELAY);
    wait_for_checks(cx, &backend, 1);
    wait_for_misspellings(cx, &field, &[2..9]);

    set_spellcheck(cx, &field, Spellcheck::Off);
    cx.run_until_parked();
    assert_eq!(status(cx, &field), SpellcheckStatus::Off);
    assert!(
        misspellings(cx, &field).is_empty(),
        "turning spelling off clears the marks"
    );

    set_spellcheck(cx, &field, language("vi-VN"));
    wait_for_status(cx, &field, available("vi-VN"));
    cx.executor().advance_clock(SPELLCHECK_DELAY);
    wait_for_checks(cx, &backend, 2);
    assert_eq!(
        checks(&backend)[1],
        ("vi-VN".to_owned(), "a speling".to_owned())
    );
    wait_for_misspellings(cx, &field, &[2..9]);
}

#[gpui::test]
fn suggestions_are_up_to_five_in_the_systems_order_off_the_ui_thread(cx: &mut TestAppContext) {
    let backend = memory(&["en-US"]);
    backend.misspell(
        "en-US",
        "speling",
        &[
            "spelling", "spieling", "spewing", "sapling", "spilling", "peeling", "spelding",
        ],
    );
    backend.misspell("en-US", "teh", &["the", "tech"]);
    backend.misspell("en-US", "qzx", &[]);
    let _data = setup(cx, &backend);
    let field = ready_field(cx, "en-US");
    type_and_wait(cx, &field, "speling teh qzx");
    wait_for_misspellings(cx, &field, &[0..7, 8..11, 12..15]);

    assert_eq!(
        suggestions(cx, &field, 0..7),
        tags(&["spelling", "spieling", "spewing", "sapling", "spilling"])
    );
    assert_eq!(suggestions(cx, &field, 8..11), tags(&["the", "tech"]));
    assert!(suggestions(cx, &field, 12..15).is_empty());

    let ui_thread = thread::current().id();
    let suggests: Vec<_> = backend
        .calls()
        .into_iter()
        .filter(|call| matches!(call.op, SpellcheckOp::Suggest { .. }))
        .collect();
    assert_eq!(suggests.len(), 3);
    for call in suggests {
        assert_ne!(
            call.thread, ui_thread,
            "suggestions must be asked off the UI thread"
        );
        let SpellcheckOp::Suggest { language, .. } = call.op else {
            unreachable!()
        };
        assert_eq!(
            language, "en-US",
            "suggestions come in the field's language"
        );
    }
}

#[gpui::test]
fn a_viewport_edge_cutting_a_long_word_never_sends_a_partial_word(cx: &mut TestAppContext) {
    let backend = english();
    let _data = setup(cx, &backend);
    let field = ready_field(cx, "en-US");

    // 1. Right viewport edge cuts a 256-letter + "'s" word (258 bytes) at 0..1.
    // The provider must either receive the whole 258-byte word or skip it, never the 256-byte prefix.
    let stem = "a".repeat(256);
    let long_word = format!("{stem}'s");
    set_visible_text(cx, &field, &long_word, 0..1, 1);
    cx.run_until_parked();
    cx.executor().advance_clock(SPELLCHECK_DELAY);
    settle(cx);

    for sent in texts(&backend) {
        assert_eq!(
            sent, long_word,
            "a right viewport edge cutting a long word must send the whole word or skip it, never a partial prefix"
        );
    }

    // 2. Left viewport edge cuts a long word ("x'" + 256 letters) followed by a visible misspelling.
    let before = checks(&backend).len();
    let left_word = format!("x'{stem}");
    let doc = format!("{left_word} speling");
    let visible_start = left_word.len() - 1;
    let speling_start = left_word.len() + 1;
    set_visible_text(cx, &field, &doc, visible_start..doc.len(), 2);
    cx.run_until_parked();
    cx.executor().advance_clock(SPELLCHECK_DELAY);
    wait_for_checks(cx, &backend, before + 1);

    let sent = &texts(&backend)[before];
    assert!(
        sent == &doc || sent == "speling" || sent == " speling",
        "a left viewport edge cutting a long word must send the whole word or skip it, never a partial slice: got len={} ({:?}...)",
        sent.len(),
        &sent[..sent.len().min(32)]
    );
    wait_for_misspellings(cx, &field, &[speling_start..doc.len()]);

    // 3. Normal word cut by both viewport edges is expanded to the whole word and marked in document coordinates.
    let before = checks(&backend).len();
    let normal_doc = "prefix speling suffix";
    set_visible_text(cx, &field, normal_doc, 9..12, 3);
    cx.run_until_parked();
    cx.executor().advance_clock(SPELLCHECK_DELAY);
    wait_for_checks(cx, &backend, before + 1);
    assert_eq!(
        texts(&backend)[before],
        "speling",
        "a normal word cut by the viewport edges must be read whole"
    );
    wait_for_misspellings(cx, &field, &[7..14]);
}
