#![cfg(feature = "dev")]
#![allow(clippy::single_range_in_vec_init)]
//! Per-field document tag lifecycle tests for `yard_ui/spellcheck` (#78 part A):
//! each field allocates its own non-zero document tag, passes that tag on
//! checks and suggestions, and closes the tag on the worker thread after the
//! field drops and its queued work settles.
//!
//! # Assumed fake seam on `SpellcheckBackend` / `SpellcheckOp`
//!
//! On `SpellcheckOp` (recorded in `SpellcheckBackend::calls()`):
//! - `SpellcheckOp::Check { language: String, text: String, document_tag: isize }`
//! - `SpellcheckOp::Suggest { language: String, text: String, range_utf16: Range<usize>, document_tag: isize }`
//! - `SpellcheckOp::CloseDocument { document_tag: isize }`
//!
//! In `SpellcheckBackend::memory()`, each `SpellcheckField` receives a distinct
//! non-zero `document_tag: isize` (mirroring `NSSpellChecker::uniqueSpellDocumentTag`),
//! and dropping the field queues `SpellcheckOp::CloseDocument { document_tag }`
//! on the worker thread after the field's queued checks and suggestions.

#[allow(dead_code)]
#[path = "support/spellcheck.rs"]
mod support;

use gpui::TestAppContext;
use std::thread;
use support::*;
use tempfile::TempDir;
use yard_ui::{SPELLCHECK_DELAY, SpellcheckBackend, SpellcheckOp};

fn setup(cx: &mut TestAppContext, backend: &SpellcheckBackend) -> TempDir {
    let data = TempDir::new().unwrap();
    install(cx, backend, data.path());
    data
}

fn check_tags(backend: &SpellcheckBackend) -> Vec<(String, isize)> {
    backend
        .calls()
        .into_iter()
        .filter_map(|call| match call.op {
            SpellcheckOp::Check {
                text, document_tag, ..
            } => Some((text, document_tag)),
            _ => None,
        })
        .collect()
}

fn suggest_tags(backend: &SpellcheckBackend) -> Vec<(String, isize)> {
    backend
        .calls()
        .into_iter()
        .filter_map(|call| match call.op {
            SpellcheckOp::Suggest {
                text, document_tag, ..
            } => Some((text, document_tag)),
            _ => None,
        })
        .collect()
}

fn closed_tags(backend: &SpellcheckBackend) -> Vec<(isize, thread::ThreadId)> {
    backend
        .calls()
        .into_iter()
        .filter_map(|call| match call.op {
            SpellcheckOp::CloseDocument { document_tag } => Some((document_tag, call.thread)),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn each_field_gets_a_distinct_nonzero_document_tag_for_checks_and_suggestions(
    cx: &mut TestAppContext,
) {
    let backend = memory(&["en-US"]);
    backend.misspell("en-US", "speling", &["spelling"]);
    backend.misspell("en-US", "teh", &["the"]);
    let _data = setup(cx, &backend);

    let first = ready_field(cx, "en-US");
    let second = ready_field(cx, "en-US");

    set_text(cx, &first, "speling");
    set_text(cx, &second, "teh");
    cx.executor().advance_clock(SPELLCHECK_DELAY);
    wait_for_checks(cx, &backend, 2);
    wait_for_misspellings(cx, &first, &[0..7]);
    wait_for_misspellings(cx, &second, &[0..3]);

    assert_eq!(suggestions(cx, &first, 0..7), tags(&["spelling"]));
    assert_eq!(suggestions(cx, &second, 0..3), tags(&["the"]));

    // A second check on the first field reuses the same document tag.
    type_and_wait(cx, &first, "speling again");
    wait_for_checks(cx, &backend, 3);

    let checks = check_tags(&backend);
    let first_tag = checks
        .iter()
        .find(|(text, _)| text == "speling")
        .map(|(_, tag)| *tag)
        .expect("first field check tag");
    let first_second_tag = checks
        .iter()
        .find(|(text, _)| text == "speling again")
        .map(|(_, tag)| *tag)
        .expect("first field second check tag");
    let second_tag = checks
        .iter()
        .find(|(text, _)| text == "teh")
        .map(|(_, tag)| *tag)
        .expect("second field check tag");

    assert_ne!(first_tag, 0, "document tag 0 is reserved by AppKit");
    assert_ne!(second_tag, 0, "document tag 0 is reserved by AppKit");
    assert_ne!(
        first_tag, second_tag,
        "each field must have its own document tag"
    );
    assert_eq!(
        first_tag, first_second_tag,
        "a field must keep the same document tag across checks"
    );

    let suggests = suggest_tags(&backend);
    assert_eq!(
        suggests
            .iter()
            .find(|(text, _)| text == "speling")
            .map(|(_, tag)| *tag),
        Some(first_tag),
        "suggestions must pass the field's own document tag"
    );
    assert_eq!(
        suggests
            .iter()
            .find(|(text, _)| text == "teh")
            .map(|(_, tag)| *tag),
        Some(second_tag),
        "suggestions must pass the second field's own document tag"
    );
    assert!(
        closed_tags(&backend).is_empty(),
        "live fields must not close their document tags early"
    );
}

#[gpui::test]
fn dropping_a_field_closes_only_its_document_tag_on_the_worker(cx: &mut TestAppContext) {
    let backend = memory(&["en-US"]);
    backend.misspell("en-US", "speling", &["spelling"]);
    backend.misspell("en-US", "teh", &["the"]);
    let _data = setup(cx, &backend);
    let ui_thread = thread::current().id();

    let first = ready_field(cx, "en-US");
    let second = ready_field(cx, "en-US");

    set_text(cx, &first, "speling");
    set_text(cx, &second, "teh");
    cx.executor().advance_clock(SPELLCHECK_DELAY);
    wait_for_checks(cx, &backend, 2);

    let checks = check_tags(&backend);
    let first_tag = checks
        .iter()
        .find(|(text, _)| text == "speling")
        .map(|(_, tag)| *tag)
        .unwrap();
    let second_tag = checks
        .iter()
        .find(|(text, _)| text == "teh")
        .map(|(_, tag)| *tag)
        .unwrap();

    drop(first);
    cx.update(|_| {});
    cx.run_until_parked();
    wait_until(cx, "first field document tag closed", |_| {
        closed_tags(&backend)
            .iter()
            .any(|(tag, _)| *tag == first_tag)
    });
    settle(cx);

    let closed_after_first = closed_tags(&backend);
    assert_eq!(
        closed_after_first
            .iter()
            .filter(|(tag, _)| *tag == first_tag)
            .count(),
        1,
        "dropped field's document tag must be closed once"
    );
    for (_, thread) in &closed_after_first {
        assert_ne!(
            *thread, ui_thread,
            "document tags must be closed on the worker thread, not the UI thread"
        );
    }
    assert!(
        !closed_after_first.iter().any(|(tag, _)| *tag == second_tag),
        "dropping one field must not close another live field's document tag"
    );

    // Second field remains usable with its own tag until dropped.
    type_and_wait(cx, &second, "teh again");
    wait_for_checks(cx, &backend, 3);
    assert_eq!(
        check_tags(&backend).last().map(|(_, tag)| *tag),
        Some(second_tag)
    );

    drop(second);
    cx.update(|_| {});
    cx.run_until_parked();
    wait_until(cx, "second field document tag closed", |_| {
        closed_tags(&backend)
            .iter()
            .any(|(tag, _)| *tag == second_tag)
    });
    settle(cx);

    let all_closed = closed_tags(&backend);
    assert_eq!(
        all_closed
            .iter()
            .filter(|(tag, _)| *tag == second_tag)
            .count(),
        1
    );
    for (_, thread) in &all_closed {
        assert_ne!(*thread, ui_thread);
    }
}

#[gpui::test]
fn dropping_a_field_closes_its_document_tag_after_queued_work_settles(cx: &mut TestAppContext) {
    let backend = memory(&["en-US"]);
    backend.set_manual(true);
    let _data = setup(cx, &backend);
    let ui_thread = thread::current().id();

    let field = ready_field(cx, "en-US");
    type_and_wait(cx, &field, "speling");
    let pending = take_pending(cx, &backend);

    drop(field);
    cx.update(|_| {});
    cx.run_until_parked();
    pending.reply_utf16(vec![0..7]);

    let tag = check_tags(&backend)
        .first()
        .map(|(_, tag)| *tag)
        .expect("check recorded document tag");
    assert_ne!(tag, 0);

    wait_until(cx, "document tag closed after drop", |_| {
        closed_tags(&backend)
            .iter()
            .any(|(closed, _)| *closed == tag)
    });
    settle(cx);

    let calls = backend.calls();
    let check_index = calls
        .iter()
        .position(|call| matches!(call.op, SpellcheckOp::Check { document_tag, .. } if document_tag == tag))
        .expect("check call index");
    let close_index = calls
        .iter()
        .position(|call| matches!(call.op, SpellcheckOp::CloseDocument { document_tag } if document_tag == tag))
        .expect("close call index");
    assert!(
        close_index > check_index,
        "document tag must close after the field's queued check"
    );
    assert_ne!(calls[close_index].thread, ui_thread);
}
