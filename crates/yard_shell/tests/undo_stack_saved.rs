#![cfg(feature = "dev")]
//! undo-stack (#73) part B: the saved point of an `UndoStack`.
//!
//! Assumed API (dev part `yard_shell/undo_stack`), kept small:
//! - `saved_revision(&self) -> Option<u64>`: the revision the last successful save recorded, or
//!   `None` once the history can no longer reach it. A new stack counts as saved at its first
//!   revision, 0, as a freshly tracked document is clean.
//! - `is_saved(&self) -> bool`: `saved_revision() == Some(revision())`.
//! - `begin_save(&mut self) -> UndoSave`: called when a save starts. Returns the token for the
//!   revision being saved and breaks the open group. A failed save drops the token.
//! - `saved(&mut self, token: UndoSave)`: called when the save for that revision succeeded. Records it
//!   as the saved revision and breaks the open group. The history stays.
//! - `reset()` keeps the saved revision only when the current state is the saved one.
//!   Assumption from the contract: `reset` clears the history, so a saved state that is not the
//!   current one can no longer be reached by undo or redo.
//! - A saved revision is reachable while it is the current revision or a state of some entry
//!   (before or after) still in the history. Otherwise `saved_revision()` is `None`.

mod undo_stack_support;

use undo_stack_support::{MIB, add, add_keyed, set_weight, stack};
use yard_shell::EditOutcome;

#[test]
fn a_new_stack_is_saved_at_revision_zero() {
    let (stack, _) = stack();
    assert_eq!(stack.saved_revision(), Some(0));
    assert!(stack.is_saved());
}

#[test]
fn a_save_records_its_revision_only_once_it_succeeded() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    assert!(!stack.is_saved());
    assert_eq!(stack.revision(), 1);
    let token = stack.begin_save();
    assert_eq!(stack.saved_revision(), Some(0), "begin records nothing");
    assert!(!stack.is_saved());
    stack.saved(token);
    assert_eq!(stack.saved_revision(), Some(1));
    assert!(stack.is_saved());
}

#[test]
fn a_failed_save_records_nothing() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    let _failed = stack.begin_save();
    assert_eq!(stack.saved_revision(), Some(0));
    assert!(!stack.is_saved());
    add(&mut stack, "add-item", "b");
    assert_eq!(stack.saved_revision(), Some(0));
    assert!(!stack.is_saved());
}

#[test]
fn the_history_stays_after_a_save() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    add(&mut stack, "move-item", "b");
    assert!(stack.undo());
    let revision = stack.begin_save();
    stack.saved(revision);
    assert_eq!((stack.undo_len(), stack.redo_len()), (1, 1));
    assert_eq!(stack.undo_label(), Some("add-item"));
    assert_eq!(stack.redo_label(), Some("move-item"));
}

#[test]
fn undo_away_from_the_saved_state_is_unsaved_and_redo_back_is_saved() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    add(&mut stack, "add-item", "b");
    let revision = stack.begin_save();
    stack.saved(revision);
    assert!(stack.is_saved());

    assert!(stack.undo());
    assert!(!stack.is_saved());
    assert_eq!(stack.saved_revision(), Some(2), "undo keeps the record");
    assert!(stack.undo());
    assert!(!stack.is_saved());

    assert!(stack.redo());
    assert!(!stack.is_saved());
    assert!(stack.redo());
    assert!(stack.is_saved());
}

#[test]
fn undo_to_the_start_is_saved_when_the_start_was_the_saved_state() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    assert!(!stack.is_saved());
    assert!(stack.undo());
    assert!(stack.is_saved());
    assert_eq!(stack.saved_revision(), Some(0));
}

#[test]
fn an_edit_that_is_undone_and_redone_still_counts_as_the_saved_state_after_a_save_in_between() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    assert!(stack.undo());
    // Saving at the start (revision 0) while a redo exists.
    let revision = stack.begin_save();
    stack.saved(revision);
    assert!(stack.is_saved());
    assert!(stack.redo());
    assert!(!stack.is_saved());
    assert!(stack.undo());
    assert!(stack.is_saved());
}

#[test]
fn an_edit_during_a_save_leaves_the_stack_unsaved() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    let revision = stack.begin_save();
    add(&mut stack, "add-item", "b");
    stack.saved(revision);
    assert_eq!(
        stack.saved_revision(),
        Some(1),
        "the older revision was saved"
    );
    assert_eq!(stack.revision(), 2);
    assert!(!stack.is_saved());
    // The edit made during the save can still be undone back to what was saved.
    assert!(stack.undo());
    assert!(stack.is_saved());
}

#[test]
fn a_late_save_result_never_matches_a_revision_issued_after_an_undo() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    add(&mut stack, "add-item", "b");
    assert_eq!(stack.revision(), 2);
    let token = stack.begin_save();
    assert!(stack.undo());
    // A new branch gets a revision never issued before, not 2 again.
    add(&mut stack, "add-item", "c");
    assert_eq!(stack.revision(), 3);
    stack.saved(token);
    assert!(!stack.is_saved());
}

#[test]
fn a_save_breaks_an_open_group() {
    let (mut stack, clock) = stack();
    add_keyed(&mut stack, "move-item", 1, "a");
    clock.advance_ms(100);
    let revision = stack.begin_save();
    clock.advance_ms(100);
    let outcome = add_keyed(&mut stack, "move-item", 1, "b");
    assert_eq!(outcome, EditOutcome::Recorded { dropped: 0 });
    assert_eq!(stack.undo_len(), 2);
    stack.saved(revision);
    assert!(!stack.is_saved());
}

#[test]
fn a_finished_save_breaks_an_open_group_too() {
    let (mut stack, clock) = stack();
    add_keyed(&mut stack, "move-item", 1, "a");
    let token = stack.begin_save();
    clock.advance_ms(100);
    add_keyed(&mut stack, "move-item", 1, "b");
    stack.saved(token);
    assert_eq!(stack.saved_revision(), Some(1));
    clock.advance_ms(100);
    let outcome = add_keyed(&mut stack, "move-item", 1, "c");
    assert_eq!(outcome, EditOutcome::Recorded { dropped: 0 });
    assert_eq!(stack.undo_len(), 3);
    assert!(stack.undo());
    assert!(!stack.is_saved());
    assert!(stack.undo());
    assert!(
        stack.is_saved(),
        "the saved state is its own entry boundary"
    );
}

#[test]
fn a_new_branch_after_undoing_past_the_saved_point_drops_the_saved_entry() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    let revision = stack.begin_save();
    stack.saved(revision);
    add(&mut stack, "add-item", "b");
    assert!(stack.undo());
    assert!(stack.undo());
    assert!(!stack.is_saved());
    add(&mut stack, "add-item", "c");

    assert_eq!(stack.saved_revision(), None);
    assert!(!stack.is_saved());
    // Neither undo nor redo can reach the saved state any more.
    assert!(stack.undo());
    assert!(!stack.is_saved());
    assert!(!stack.undo());
    assert!(stack.redo());
    assert!(!stack.is_saved());
}

#[test]
fn a_new_branch_made_at_the_saved_state_keeps_it_reachable() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    let revision = stack.begin_save();
    stack.saved(revision);
    add(&mut stack, "add-item", "b");
    assert!(stack.undo());
    assert!(stack.is_saved());
    add(&mut stack, "add-item", "c");
    assert!(!stack.is_saved());
    assert_eq!(stack.saved_revision(), Some(1));
    assert!(stack.undo());
    assert!(stack.is_saved());
}

#[test]
fn the_next_save_after_a_dropped_saved_entry_makes_it_saved_again() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    let revision = stack.begin_save();
    stack.saved(revision);
    assert!(stack.undo());
    add(&mut stack, "add-item", "b");
    // The new branch dropped the saved revision.
    assert_eq!(stack.saved_revision(), None);
    let revision = stack.begin_save();
    stack.saved(revision);
    assert!(stack.is_saved());
    assert_eq!(stack.saved_revision(), Some(stack.revision()));
}

#[test]
fn the_hundred_entry_limit_dropping_the_saved_entry_leaves_it_unsaved() {
    let (mut stack, _) = stack();
    for n in 0..100 {
        add(&mut stack, "add-item", &n.to_string());
    }
    assert_eq!(stack.undo_len(), 100);
    // The initial state (revision 0, saved) is the before of the oldest entry.
    assert_eq!(stack.saved_revision(), Some(0));
    let outcome = add(&mut stack, "add-item", "100");
    assert_eq!(outcome, EditOutcome::Recorded { dropped: 1 });
    assert_eq!(stack.saved_revision(), None);
    assert!(!stack.is_saved());
    while stack.undo() {}
    assert!(!stack.is_saved(), "undo cannot reach the dropped state");
    while stack.redo() {}
    assert!(!stack.is_saved());
}

#[test]
fn a_saved_state_still_held_by_the_oldest_entry_survives_the_hundred_entry_limit() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "first");
    let revision = stack.begin_save();
    stack.saved(revision);
    for n in 0..99 {
        add(&mut stack, "add-item", &n.to_string());
    }
    assert_eq!(stack.undo_len(), 100);
    // Revision 1 is the after of the oldest entry; the next entry drops it, the one
    // after that drops its last holder.
    let outcome = add(&mut stack, "add-item", "x");
    assert_eq!(outcome, EditOutcome::Recorded { dropped: 1 });
    assert_eq!(
        stack.saved_revision(),
        Some(1),
        "the next entry holds it as its before"
    );
    while stack.undo() {}
    assert!(stack.is_saved());
    while stack.redo() {}
    let outcome = add(&mut stack, "add-item", "y");
    assert_eq!(outcome, EditOutcome::Recorded { dropped: 1 });
    assert_eq!(stack.saved_revision(), None);
    assert!(!stack.is_saved());
    while stack.undo() {}
    assert!(!stack.is_saved());
}

#[test]
fn the_four_mib_limit_dropping_the_saved_entry_leaves_it_unsaved() {
    let (mut stack, _) = stack();
    for n in 0..4 {
        set_weight(&mut stack, if n % 2 == 0 { MIB } else { 0 });
    }
    assert_eq!((stack.undo_len(), stack.size()), (4, 4 * MIB));
    while stack.undo() {}
    assert!(
        stack.is_saved(),
        "revision 0 is still the before of the oldest entry"
    );
    while stack.redo() {}
    assert_eq!(
        set_weight(&mut stack, MIB),
        EditOutcome::Recorded { dropped: 1 }
    );
    assert_eq!(stack.saved_revision(), None);
    assert!(!stack.is_saved());
    while stack.undo() {}
    assert!(!stack.is_saved());
}

#[test]
fn an_oversized_edit_leaves_the_document_unsaved_with_no_history() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    let revision = stack.begin_save();
    stack.saved(revision);
    assert!(stack.is_saved());
    let outcome = set_weight(&mut stack, 5 * MIB);
    assert_eq!(outcome, EditOutcome::Recorded { dropped: 1 });
    assert!(!stack.can_undo() && !stack.can_redo());
    assert_eq!(stack.saved_revision(), None);
    assert!(!stack.is_saved());
    // The next save marks the oversized state saved.
    let revision = stack.begin_save();
    stack.saved(revision);
    assert!(stack.is_saved());
}

#[test]
fn reset_keeps_the_saved_revision_when_the_state_is_still_the_saved_one() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    let revision = stack.begin_save();
    stack.saved(revision);
    stack.reset();
    assert_eq!(stack.saved_revision(), Some(1));
    assert!(stack.is_saved());
    assert!(!stack.can_undo());
}

#[test]
fn reset_after_an_undo_back_to_the_saved_state_keeps_it_saved() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    let revision = stack.begin_save();
    stack.saved(revision);
    add(&mut stack, "add-item", "b");
    assert!(stack.undo());
    stack.reset();
    assert!(stack.is_saved());
    assert_eq!(stack.revision(), 1);
}

#[test]
fn reset_from_an_unsaved_state_forgets_the_saved_revision() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    let revision = stack.begin_save();
    stack.saved(revision);
    add(&mut stack, "add-item", "b");
    stack.reset();
    assert_eq!(stack.saved_revision(), None);
    assert!(!stack.is_saved());
    // Nothing can reach the saved state any more, and revisions are not reissued.
    add(&mut stack, "add-item", "c");
    assert_eq!(stack.revision(), 3);
    assert!(stack.undo());
    assert!(!stack.is_saved());
}

#[test]
fn reset_with_an_undone_unsaved_state_forgets_the_saved_revision() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    let revision = stack.begin_save();
    stack.saved(revision);
    add(&mut stack, "add-item", "b");
    assert!(stack.undo());
    assert!(stack.undo());
    stack.reset();
    assert!(!stack.is_saved());
    assert_eq!(stack.saved_revision(), None);
}

#[test]
fn a_token_from_another_stack_is_ignored_even_at_equal_revisions() {
    let (mut stack_a, _) = stack();
    let (mut stack_b, _) = stack();

    add(&mut stack_a, "add-item", "a1");
    add(&mut stack_b, "add-item", "b1");
    assert_eq!(stack_a.revision(), 1);
    assert_eq!(stack_b.revision(), 1);

    let token_a = stack_a.begin_save();
    stack_b.saved(token_a);
    assert_eq!(stack_b.saved_revision(), Some(0));
    assert!(!stack_b.is_saved());

    let token_b = stack_b.begin_save();
    stack_b.saved(token_b);
    assert_eq!(stack_b.saved_revision(), Some(1));

    add(&mut stack_a, "add-item", "a2");
    add(&mut stack_b, "add-item", "b2");
    assert_eq!(stack_a.revision(), 2);
    assert_eq!(stack_b.revision(), 2);

    let token_a2 = stack_a.begin_save();
    stack_b.saved(token_a2);
    assert_eq!(stack_b.saved_revision(), Some(1));
    assert!(!stack_b.is_saved());
}

#[test]
fn a_token_from_before_replace_is_ignored() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    let stale = stack.begin_save();

    stack.replace(Default::default());
    let reloaded_revision = stack.revision();
    assert_eq!(stack.saved_revision(), Some(reloaded_revision));
    assert!(stack.is_saved());

    add(&mut stack, "add-item", "b");
    assert!(!stack.is_saved());
    stack.saved(stale.clone());
    assert_eq!(stack.saved_revision(), Some(reloaded_revision));
    assert!(!stack.is_saved());

    // Even when back at the reloaded state, an earlier token cannot change saved_revision.
    assert!(stack.undo());
    stack.saved(stale);
    assert_eq!(stack.saved_revision(), Some(reloaded_revision));
    assert!(stack.is_saved());
}

#[test]
fn an_ignored_token_leaves_an_open_keyed_group_open() {
    // Foreign token from another stack.
    let (mut stack_a, _) = stack();
    let (mut stack_b, clock_b) = stack();
    add(&mut stack_a, "add-item", "a");
    let foreign = stack_a.begin_save();

    assert_eq!(
        add_keyed(&mut stack_b, "move-item", 1, "x"),
        EditOutcome::Recorded { dropped: 0 }
    );
    clock_b.advance_ms(100);
    stack_b.saved(foreign);
    clock_b.advance_ms(100);
    assert_eq!(
        add_keyed(&mut stack_b, "move-item", 1, "y"),
        EditOutcome::Grouped
    );
    assert_eq!(stack_b.undo_len(), 1);
    assert_eq!(stack_b.saved_revision(), Some(0));

    // Stale token from before `replace`.
    let (mut stack, clock) = stack();
    add(&mut stack, "add-item", "a");
    let stale = stack.begin_save();
    stack.replace(Default::default());
    let reloaded_revision = stack.revision();

    assert_eq!(
        add_keyed(&mut stack, "move-item", 1, "x"),
        EditOutcome::Recorded { dropped: 0 }
    );
    clock.advance_ms(100);
    stack.saved(stale);
    clock.advance_ms(100);
    assert_eq!(
        add_keyed(&mut stack, "move-item", 1, "y"),
        EditOutcome::Grouped
    );
    assert_eq!(stack.undo_len(), 1);
    assert_eq!(stack.saved_revision(), Some(reloaded_revision));
}

#[test]
fn completing_a_dropped_save_clears_saved_revision_and_forgets_earlier_saved_points() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    let save_1 = stack.begin_save();
    stack.saved(save_1);
    assert_eq!(stack.saved_revision(), Some(1));

    add(&mut stack, "add-item", "b");
    assert_eq!(stack.revision(), 2);
    let save_2 = stack.begin_save();

    assert!(stack.undo());
    assert_eq!(stack.revision(), 1);
    add(&mut stack, "add-item", "c");
    assert_eq!(stack.revision(), 3);

    stack.saved(save_2);
    assert_eq!(stack.saved_revision(), None);
    assert!(!stack.is_saved());

    assert!(stack.undo());
    assert_eq!(stack.revision(), 1);
    assert!(!stack.is_saved(), "old saved point at 1 must not survive");
    assert!(stack.undo());
    assert_eq!(stack.revision(), 0);
    assert!(!stack.is_saved(), "old saved point at 0 must not survive");
    assert!(stack.redo());
    assert!(!stack.is_saved());
    assert!(stack.redo());
    assert!(!stack.is_saved());
}

#[test]
fn an_in_flight_save_with_only_an_undo_becomes_saved_after_redo() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    add(&mut stack, "add-item", "b");
    assert_eq!(stack.revision(), 2);

    let save_2 = stack.begin_save();
    assert!(stack.undo());
    assert_eq!(stack.revision(), 1);

    stack.saved(save_2);
    assert_eq!(stack.saved_revision(), Some(2));
    assert!(!stack.is_saved());

    assert!(stack.redo());
    assert_eq!(stack.revision(), 2);
    assert!(stack.is_saved());
}

#[test]
fn a_grouped_away_intermediate_revision_is_unreachable_and_begin_save_preserves_its_own() {
    // Part 1: grouping removes the intermediate revision from undo/redo.
    let (mut stack, clock) = stack();
    assert_eq!(
        add_keyed(&mut stack, "move-item", 1, "a"),
        EditOutcome::Recorded { dropped: 0 }
    );
    assert_eq!(stack.revision(), 1);
    clock.advance_ms(100);
    assert_eq!(
        add_keyed(&mut stack, "move-item", 1, "b"),
        EditOutcome::Grouped
    );
    assert_eq!(stack.revision(), 2);

    let save_2 = stack.begin_save();
    stack.saved(save_2);
    assert_eq!(stack.saved_revision(), Some(2));
    assert!(stack.undo());
    assert_eq!(
        stack.revision(),
        0,
        "grouped-away revision 1 cannot be reached by undo"
    );
    assert!(!stack.is_saved());
    assert!(stack.redo());
    assert_eq!(stack.revision(), 2);
    assert!(stack.is_saved());

    // Part 2: `begin_save` closes the open group so the captured revision is not grouped away.
    clock.advance_ms(100);
    assert_eq!(
        add_keyed(&mut stack, "move-item", 1, "c"),
        EditOutcome::Recorded { dropped: 0 }
    );
    let save_3_revision = stack.revision();
    clock.advance_ms(100);
    let save_3 = stack.begin_save();
    clock.advance_ms(100);
    assert_eq!(
        add_keyed(&mut stack, "move-item", 1, "d"),
        EditOutcome::Recorded { dropped: 0 }
    );
    stack.saved(save_3);
    assert_eq!(stack.saved_revision(), Some(save_3_revision));
    assert!(stack.undo());
    assert_eq!(stack.revision(), save_3_revision);
    assert!(stack.is_saved());
}

#[test]
fn a_token_whose_stack_was_dropped_is_ignored_by_a_new_stack_at_the_same_revision() {
    let (mut old, _) = stack();
    add(&mut old, "add-item", "a");
    let token = old.begin_save();
    assert_eq!(old.revision(), 1);
    drop(old);

    let (mut new, _) = stack();
    add(&mut new, "add-item", "b");
    assert_eq!(new.revision(), 1);
    new.saved(token);
    assert_eq!(new.saved_revision(), Some(0));
    assert!(!new.is_saved());
}
