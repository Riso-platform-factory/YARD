#![cfg(feature = "dev")]
#![allow(clippy::single_range_in_vec_init)] // A single misspelling is a one-element range list.
//! Action target validation for `yard_ui/spellcheck` (#78 part A): every action
//! (suggestion, Ignore, Learn) carries a `SpellcheckTarget` with the field's
//! text revision, the word's range, and the language, and does nothing if any
//! of them changed.
//!
//! The assumed API and seams are listed in `support/spellcheck.rs`.

#[allow(dead_code)]
#[path = "support/spellcheck.rs"]
mod support;

use gpui::TestAppContext;
use std::fs;
use support::*;
use tempfile::TempDir;
use yard_ui::{SPELLCHECK_DELAY, SpellcheckBackend, SpellcheckError, SpellcheckOp};

fn setup(cx: &mut TestAppContext, backend: &SpellcheckBackend) -> TempDir {
    let data = TempDir::new().unwrap();
    install(cx, backend, data.path());
    data
}

fn backend_with_shared_typo() -> SpellcheckBackend {
    let backend = memory(&["en-US", "vi-VN"]);
    backend.misspell("en-US", "speling", &["spelling"]);
    backend.misspell("vi-VN", "speling", &["sua"]);
    backend.misspell("en-US", "teh", &["the"]);
    backend
}

fn suggest_count(backend: &SpellcheckBackend) -> usize {
    backend
        .calls()
        .into_iter()
        .filter(|call| matches!(call.op, SpellcheckOp::Suggest { .. }))
        .count()
}

fn has_any_file(root: &std::path::Path) -> bool {
    let Ok(entries) = fs::read_dir(root) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
            if has_any_file(&path) {
                return true;
            }
        } else {
            return true;
        }
    }
    false
}

#[gpui::test]
fn stale_target_after_language_change_does_nothing_for_suggest_ignore_and_learn(
    cx: &mut TestAppContext,
) {
    let backend = backend_with_shared_typo();
    let data = setup(cx, &backend);
    let field = ready_field(cx, "en-US");

    type_and_wait(cx, &field, "speling");
    wait_for_misspellings(cx, &field, &[0..7]);
    let en_target = action_target(cx, &field, 0..7).expect("en-US target");
    assert_eq!(en_target.range, 0..7);
    assert_eq!(en_target.language.as_str(), "en-US");
    assert!(is_current_target(cx, &field, &en_target));

    // Switch the field to Vietnamese: the exact same spelling is marked at the exact same range.
    set_spellcheck(cx, &field, language("vi-VN"));
    wait_for_status(cx, &field, available("vi-VN"));
    cx.executor().advance_clock(SPELLCHECK_DELAY);
    wait_for_misspellings(cx, &field, &[0..7]);

    assert!(
        !is_current_target(cx, &field, &en_target),
        "a target captured in en-US must be stale after switching to vi-VN"
    );

    assert!(
        suggestions_for_target(cx, &field, &en_target).is_empty(),
        "suggestions with a stale language target must return empty"
    );
    assert_eq!(
        suggest_count(&backend),
        0,
        "a stale language target must not reach the backend for suggestions"
    );

    ignore_target(cx, &field, &en_target);
    settle(cx);
    assert_eq!(
        misspellings(cx, &field),
        vec![0..7],
        "Ignore with a stale language target must not accept the Vietnamese mark"
    );

    assert_eq!(
        learn_target(cx, &field, &en_target),
        Err(SpellcheckError::Stale),
        "Learn with a stale language target must fail as stale"
    );
    settle(cx);
    assert_eq!(
        misspellings(cx, &field),
        vec![0..7],
        "Learn with a stale language target must leave the Vietnamese mark intact"
    );
    assert!(
        !has_any_file(data.path()),
        "Learn with a stale language target must write nothing to disk"
    );

    // A fresh target in the new language still works.
    let vi_target = action_target(cx, &field, 0..7).expect("vi-VN target");
    assert_eq!(vi_target.language.as_str(), "vi-VN");
    assert_eq!(
        suggestions_for_target(cx, &field, &vi_target),
        tags(&["sua"])
    );
    assert_eq!(suggest_count(&backend), 1);
}

#[gpui::test]
fn stale_target_after_text_revision_change_outside_viewport_does_nothing(cx: &mut TestAppContext) {
    let backend = backend_with_shared_typo();
    let data = setup(cx, &backend);
    let field = ready_field(cx, "en-US");

    let doc_v1 = "speling\n\n\n\noffscreen tail";
    set_visible_text(cx, &field, doc_v1, 0..7, 1);
    cx.run_until_parked();
    cx.executor().advance_clock(SPELLCHECK_DELAY);
    wait_for_misspellings(cx, &field, &[0..7]);

    let old_target = action_target(cx, &field, 0..7).expect("revision 1 target");
    assert_eq!(old_target.revision, 1);
    assert!(is_current_target(cx, &field, &old_target));

    // Edit text outside the unchanged viewport: visible slice "speling" (0..7) is identical,
    // but the document text revision advanced to 2.
    let doc_v2 = "speling\n\n\n\noffscreen tail edited";
    set_visible_text(cx, &field, doc_v2, 0..7, 2);
    cx.run_until_parked();

    assert!(
        !is_current_target(cx, &field, &old_target),
        "changing document revision outside an unchanged viewport must invalidate old targets"
    );

    assert!(
        suggestions_for_target(cx, &field, &old_target).is_empty(),
        "suggestions with an old text revision must return empty"
    );
    assert_eq!(
        suggest_count(&backend),
        0,
        "a stale revision target must not call the backend"
    );

    ignore_target(cx, &field, &old_target);
    settle(cx);
    assert_eq!(
        misspellings(cx, &field),
        vec![0..7],
        "Ignore with an old text revision must do nothing"
    );

    assert_eq!(
        learn_target(cx, &field, &old_target),
        Err(SpellcheckError::Stale),
        "Learn with an old text revision must fail as stale"
    );
    assert!(
        !has_any_file(data.path()),
        "Learn with an old text revision must write nothing to disk"
    );

    // Capturing a new target at revision 2 succeeds.
    let current = action_target(cx, &field, 0..7).expect("revision 2 target");
    assert_eq!(current.revision, 2);
    assert!(is_current_target(cx, &field, &current));
}

#[gpui::test]
fn stale_target_after_edit_and_revert_to_same_word_does_nothing(cx: &mut TestAppContext) {
    let backend = backend_with_shared_typo();
    let data = setup(cx, &backend);
    let field = ready_field(cx, "en-US");

    type_and_wait(cx, &field, "speling");
    wait_for_misspellings(cx, &field, &[0..7]);
    let old_target = action_target(cx, &field, 0..7).expect("initial target");

    type_and_wait(cx, &field, "other");
    wait_for_checks(cx, &backend, 2);
    type_and_wait(cx, &field, "speling");
    wait_for_misspellings(cx, &field, &[0..7]);

    assert!(!is_current_target(cx, &field, &old_target));
    assert!(suggestions_for_target(cx, &field, &old_target).is_empty());
    assert_eq!(suggest_count(&backend), 0);

    ignore_target(cx, &field, &old_target);
    settle(cx);
    assert_eq!(misspellings(cx, &field), vec![0..7]);

    assert_eq!(
        learn_target(cx, &field, &old_target),
        Err(SpellcheckError::Stale)
    );
    assert!(!has_any_file(data.path()));
}

#[gpui::test]
fn stale_target_after_range_moved_does_nothing_for_suggest_ignore_and_learn(
    cx: &mut TestAppContext,
) {
    let backend = backend_with_shared_typo();
    let data = setup(cx, &backend);
    let field = ready_field(cx, "en-US");

    type_and_wait(cx, &field, "speling");
    wait_for_misspellings(cx, &field, &[0..7]);
    let old_target = action_target(cx, &field, 0..7).expect("target before move");

    // Prepend text so the same word moves from 0..7 to 3..10.
    type_and_wait(cx, &field, "ok speling");
    wait_for_misspellings(cx, &field, &[3..10]);

    // Also construct a target with the current revision and language but the old range,
    // proving range validation works independently of revision checks.
    let current = action_target(cx, &field, 3..10).expect("moved target");
    let mut wrong_range = current.clone();
    wrong_range.range = 0..7;

    for stale in [&old_target, &wrong_range] {
        assert!(!is_current_target(cx, &field, stale));
        assert!(suggestions_for_target(cx, &field, stale).is_empty());
        ignore_target(cx, &field, stale);
        assert_eq!(learn_target(cx, &field, stale), Err(SpellcheckError::Stale));
    }

    settle(cx);
    assert_eq!(suggest_count(&backend), 0);
    assert_eq!(misspellings(cx, &field), vec![3..10]);
    assert!(!has_any_file(data.path()));
}

#[gpui::test]
fn in_flight_suggestions_are_dropped_when_text_revision_changes(cx: &mut TestAppContext) {
    let backend = backend_with_shared_typo();
    let _data = setup(cx, &backend);
    let field = ready_field(cx, "en-US");

    let doc_v1 = "speling\n\n\n\noffscreen";
    set_visible_text(cx, &field, doc_v1, 0..7, 1);
    cx.run_until_parked();
    cx.executor().advance_clock(SPELLCHECK_DELAY);
    wait_for_misspellings(cx, &field, &[0..7]);
    let target = action_target(cx, &field, 0..7).expect("target at rev 1");

    let pause = backend.pause_worker();
    let task = field.update(cx, |field, cx| field.suggestions(&target, cx));
    cx.run_until_parked();

    // Advance revision outside the viewport while the suggestion request is queued.
    let doc_v2 = "speling\n\n\n\noffscreen changed";
    set_visible_text(cx, &field, doc_v2, 0..7, 2);
    drop(pause);

    assert!(
        resolve(cx, task).is_empty(),
        "suggestions whose target became stale before completion must be dropped"
    );
}
