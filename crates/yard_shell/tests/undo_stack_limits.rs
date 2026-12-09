#![cfg(feature = "dev")]

mod undo_stack_support;

use std::convert::Infallible;
use undo_stack_support::{MIB, add, items, recorded, set_weight, set_weight_keyed, stack};
use yard_shell::EditOutcome;

#[test]
fn the_hundred_and_first_entry_drops_the_oldest() {
    let (mut stack, _) = stack();
    for n in 0..100 {
        let outcome = add(&mut stack, "add-item", &n.to_string());
        assert_eq!(outcome, EditOutcome::Recorded { dropped: 0 }, "edit {n}");
    }
    assert_eq!(stack.undo_len(), 100);
    let outcome = add(&mut stack, "add-item", "100");
    assert_eq!(outcome, EditOutcome::Recorded { dropped: 1 });
    assert_eq!(stack.undo_len(), 100);
    assert_eq!(stack.state().items.len(), 101);

    let mut undone = 0;
    while stack.undo() {
        undone += 1;
    }
    assert_eq!(undone, 100);
    // The oldest entry (adding "0") is gone, so "0" stays.
    assert_eq!(items(&stack), ["0"]);
}

#[test]
fn four_mib_fit_and_the_next_entry_drops_the_oldest_by_reported_size() {
    let (mut stack, _) = stack();
    // Each edit flips the weight between 0 and 1 MiB, so every entry costs 1 MiB
    // (its before size plus its after size).
    for n in 0..4 {
        let weight = if n % 2 == 0 { MIB } else { 0 };
        assert_eq!(
            set_weight(&mut stack, weight),
            EditOutcome::Recorded { dropped: 0 }
        );
    }
    assert_eq!((stack.undo_len(), stack.size()), (4, 4 * MIB));
    assert_eq!(
        set_weight(&mut stack, MIB),
        EditOutcome::Recorded { dropped: 1 }
    );
    assert_eq!((stack.undo_len(), stack.size()), (4, 4 * MIB));
}

#[test]
fn a_big_edit_drops_as_many_of_the_oldest_as_it_needs() {
    let (mut stack, _) = stack();
    for n in 0..4 {
        set_weight(&mut stack, if n % 2 == 0 { MIB } else { 0 });
    }
    // Costs 0 + 3 MiB: 7 MiB in all, so the three oldest go.
    assert_eq!(
        set_weight(&mut stack, 3 * MIB),
        EditOutcome::Recorded { dropped: 3 }
    );
    assert_eq!((stack.undo_len(), stack.size()), (2, 4 * MIB));
    assert!(stack.undo());
    assert!(stack.undo());
    assert!(!stack.undo());
    assert_eq!(
        stack.state().weight,
        MIB,
        "the oldest kept entry starts from 1 MiB"
    );
}

#[test]
fn undo_and_redo_together_stay_inside_the_limit_and_undo_drops_nothing() {
    let (mut stack, _) = stack();
    for n in 0..4 {
        set_weight(&mut stack, if n % 2 == 0 { MIB } else { 0 });
    }
    while stack.undo() {}
    assert_eq!((stack.undo_len(), stack.redo_len()), (0, 4));
    assert_eq!(stack.size(), 4 * MIB, "redo entries count too");
    while stack.redo() {}
    assert_eq!((stack.undo_len(), stack.redo_len()), (4, 0));
    assert_eq!(stack.size(), 4 * MIB);
    // Split between undo and redo, the total is the same.
    assert!(stack.undo());
    assert!(stack.undo());
    assert_eq!(stack.size(), 4 * MIB);
}

#[test]
fn dropping_a_redo_branch_at_the_entry_limit_is_not_counted_as_dropped() {
    let (mut stack, _) = stack();
    for n in 0..100 {
        assert_eq!(
            add(&mut stack, "add-item", &n.to_string()),
            EditOutcome::Recorded { dropped: 0 }
        );
    }
    assert!(stack.undo());
    assert!(stack.undo());
    assert_eq!((stack.undo_len(), stack.redo_len()), (98, 2));

    let outcome = add(&mut stack, "add-item", "branch");
    assert_eq!(outcome, EditOutcome::Recorded { dropped: 0 });
    assert_eq!((stack.undo_len(), stack.redo_len()), (99, 0));
}

#[test]
fn an_edit_too_big_to_fit_alone_is_applied_clears_history_and_is_not_kept() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    add(&mut stack, "add-item", "b");
    assert!(stack.undo());
    assert_eq!((stack.undo_len(), stack.redo_len()), (1, 1));

    let outcome = stack
        .edit("oversized", |doc| {
            doc.items.push("huge".into());
            doc.weight = 5 * MIB;
            Ok::<(), Infallible>(())
        })
        .unwrap();
    // Only the 1 prior undo entry was removed by the limit; the redo branch does not count.
    assert_eq!(outcome, EditOutcome::Recorded { dropped: 1 });
    assert_eq!(items(&stack), ["a", "huge"]);
    assert_eq!(stack.state().weight, 5 * MIB);
    assert_eq!(stack.revision(), 3);
    assert!(!stack.can_undo());
    assert_eq!(stack.undo_len(), 0);
    assert_eq!(stack.undo_label(), None);
    assert!(!stack.can_redo());
    assert_eq!(stack.redo_len(), 0);
    assert_eq!(stack.redo_label(), None);
    assert_eq!(stack.size(), 0);
    assert!(!stack.undo());
    assert!(!stack.redo());
    assert_eq!(items(&stack), ["a", "huge"]);
    assert_eq!(stack.state().weight, 5 * MIB);
}

#[test]
fn the_oversized_edit_reports_only_the_history_entries_it_cleared() {
    let (mut stack, _) = stack();
    assert_eq!(
        set_weight(&mut stack, 5 * MIB),
        EditOutcome::Recorded { dropped: 0 }
    );
    assert!(!stack.can_undo() && !stack.can_redo());
    assert_eq!(
        (stack.undo_len(), stack.redo_len(), stack.size()),
        (0, 0, 0)
    );
    assert_eq!(stack.state().weight, 5 * MIB);

    let (mut stack, _) = self::stack();
    for n in 0..5 {
        assert!(recorded(&add(&mut stack, "add-item", &n.to_string())));
    }
    assert!(stack.undo());
    assert!(stack.undo());
    assert_eq!((stack.undo_len(), stack.redo_len()), (3, 2));
    assert_eq!(
        set_weight(&mut stack, 5 * MIB),
        EditOutcome::Recorded { dropped: 3 }
    );
    assert!(!stack.can_undo() && !stack.can_redo());
    assert_eq!(
        (stack.undo_len(), stack.redo_len(), stack.size()),
        (0, 0, 0)
    );
    assert_eq!(stack.state().weight, 5 * MIB);
}

#[test]
fn a_single_entry_at_four_mib_fits_and_one_byte_over_is_not_kept() {
    let (mut stack, _) = stack();
    assert_eq!(
        set_weight(&mut stack, 2 * MIB),
        EditOutcome::Recorded { dropped: 0 }
    );
    // Costs 2 MiB (before) + 2 MiB (after) = 4 MiB: drops the older 2 MiB entry and fits alone.
    assert_eq!(
        add(&mut stack, "add-item", "a"),
        EditOutcome::Recorded { dropped: 1 }
    );
    assert!(stack.can_undo());
    assert_eq!((stack.undo_len(), stack.size()), (1, 4 * MIB));

    // Costs 2 MiB (before) + (2 MiB + 1) (after) = 4 MiB + 1: too big to fit alone.
    assert_eq!(
        set_weight(&mut stack, 2 * MIB + 1),
        EditOutcome::Recorded { dropped: 1 }
    );
    assert_eq!(items(&stack), ["a"]);
    assert_eq!(stack.state().weight, 2 * MIB + 1);
    assert!(!stack.can_undo() && !stack.can_redo());
    assert_eq!(
        (stack.undo_len(), stack.redo_len(), stack.size()),
        (0, 0, 0)
    );

    // A later edit within 4 MiB (2 MiB + 1 -> 0) is kept normally.
    assert_eq!(
        set_weight(&mut stack, 0),
        EditOutcome::Recorded { dropped: 0 }
    );
    assert!(stack.can_undo());
    assert_eq!((stack.undo_len(), stack.size()), (1, 2 * MIB + 1));
}

#[test]
fn a_grouped_entry_counts_only_its_first_before_and_latest_after_sizes() {
    let (mut stack, clock) = stack();
    assert_eq!(
        set_weight_keyed(&mut stack, "resize", 1, 3 * MIB),
        EditOutcome::Recorded { dropped: 0 }
    );
    assert_eq!((stack.revision(), stack.size()), (1, 3 * MIB));

    clock.advance_ms(100);
    // Intermediate transition would be 3 MiB + 1.5 MiB = 4.5 MiB, but the grouped
    // entry is 0 + 1.5 MiB and fits.
    let one_and_half_mib = 3 * MIB / 2;
    assert_eq!(
        set_weight_keyed(&mut stack, "resize", 1, one_and_half_mib),
        EditOutcome::Grouped
    );
    assert_eq!(stack.state().weight, one_and_half_mib);
    assert_eq!(
        (stack.undo_len(), stack.redo_len(), stack.size()),
        (1, 0, one_and_half_mib)
    );
    assert_eq!(stack.revision(), 2);

    assert!(stack.undo());
    assert_eq!((stack.state().weight, stack.revision()), (0, 0));
    assert!(!stack.can_undo());
}

#[test]
fn a_grouped_entry_at_four_mib_fits_and_over_four_mib_clears_history_and_breaks_group() {
    // Exactly 4 MiB after grouping (0 + 4 MiB) fits even though the discarded
    // intermediate state was 3 MiB.
    let (mut stack, clock) = stack();
    assert_eq!(
        set_weight_keyed(&mut stack, "resize", 1, 3 * MIB),
        EditOutcome::Recorded { dropped: 0 }
    );
    clock.advance_ms(100);
    assert_eq!(
        set_weight_keyed(&mut stack, "resize", 1, 4 * MIB),
        EditOutcome::Grouped
    );
    assert_eq!(stack.state().weight, 4 * MIB);
    assert_eq!(
        (stack.undo_len(), stack.redo_len(), stack.size()),
        (1, 0, 4 * MIB)
    );
    assert_eq!(stack.revision(), 2);
    assert!(stack.undo());
    assert_eq!((stack.state().weight, stack.revision()), (0, 0));

    // Over 4 MiB after grouping (1 MiB before + 3 MiB + 1 after) is applied,
    // clears all history, keeps nothing, and breaks the open group.
    let (mut stack, clock) = self::stack();
    assert_eq!(
        set_weight(&mut stack, MIB),
        EditOutcome::Recorded { dropped: 0 }
    );
    assert_eq!(
        set_weight_keyed(&mut stack, "resize", 1, 2 * MIB),
        EditOutcome::Recorded { dropped: 0 }
    );
    assert_eq!((stack.undo_len(), stack.size()), (2, 4 * MIB));

    clock.advance_ms(100);
    assert_eq!(
        set_weight_keyed(&mut stack, "resize", 1, 3 * MIB + 1),
        EditOutcome::Recorded { dropped: 2 }
    );
    assert_eq!(stack.state().weight, 3 * MIB + 1);
    assert_eq!(stack.revision(), 3);
    assert!(!stack.can_undo() && !stack.can_redo());
    assert_eq!(
        (stack.undo_len(), stack.redo_len(), stack.size()),
        (0, 0, 0)
    );
    assert_eq!((stack.undo_label(), stack.redo_label()), (None, None));

    // A matching keyed edit immediately after gets a fresh revision and starts
    // a new entry rather than joining the cleared group.
    clock.advance_ms(100);
    assert_eq!(
        set_weight_keyed(&mut stack, "resize", 1, 0),
        EditOutcome::Recorded { dropped: 0 }
    );
    assert_eq!(stack.revision(), 4);
    assert_eq!((stack.undo_len(), stack.size()), (1, 3 * MIB + 1));
    assert!(stack.undo());
    assert_eq!((stack.state().weight, stack.revision()), (3 * MIB + 1, 3));
    assert!(!stack.can_undo());
}

#[test]
fn a_grouped_edit_that_grows_past_the_byte_limit_drops_only_the_oldest_entries() {
    let (mut stack, clock) = stack();
    assert_eq!(
        set_weight(&mut stack, MIB),
        EditOutcome::Recorded { dropped: 0 }
    );
    assert_eq!(
        set_weight(&mut stack, 0),
        EditOutcome::Recorded { dropped: 0 }
    );
    assert_eq!(
        set_weight_keyed(&mut stack, "resize", 1, MIB),
        EditOutcome::Recorded { dropped: 0 }
    );
    assert_eq!((stack.undo_len(), stack.size()), (3, 3 * MIB));

    clock.advance_ms(100);
    let two_and_half_mib = 5 * MIB / 2;
    let three_and_half_mib = 7 * MIB / 2;
    // Grouped entry costs 0 + 2.5 MiB. Total becomes 1 + 1 + 2.5 = 4.5 MiB,
    // so only the oldest entry (0 -> 1 MiB) is dropped, leaving 3.5 MiB.
    assert_eq!(
        set_weight_keyed(&mut stack, "resize", 1, two_and_half_mib),
        EditOutcome::Grouped
    );
    assert_eq!(stack.state().weight, two_and_half_mib);
    assert_eq!(
        (stack.undo_len(), stack.redo_len(), stack.size()),
        (2, 0, three_and_half_mib)
    );
    assert_eq!(stack.revision(), 4);

    assert!(stack.undo());
    assert_eq!((stack.state().weight, stack.revision()), (0, 2));
    assert!(stack.undo());
    assert_eq!((stack.state().weight, stack.revision()), (MIB, 1));
    assert!(!stack.can_undo());
}
