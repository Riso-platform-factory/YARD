#![cfg(feature = "dev")]

mod undo_stack_support;

use std::convert::Infallible;
use undo_stack_support::{Doc, FakeClock, add, add_keyed, items, recorded, stack};
use yard_shell::{EditOutcome, UndoBreak, UndoStack};

fn first_keyed(stack: &mut UndoStack<Doc>) {
    assert!(recorded(&add_keyed(stack, "move-item", 1, "a")));
}

fn second_keyed(stack: &mut UndoStack<Doc>) -> EditOutcome {
    add_keyed(stack, "move-item", 1, "b")
}

#[test]
fn same_label_and_key_in_time_with_nothing_between_is_one_entry_with_a_revision_each() {
    let (mut stack, clock) = stack();
    first_keyed(&mut stack);
    assert_eq!(stack.revision(), 1);
    clock.advance_ms(100);
    assert_eq!(second_keyed(&mut stack), EditOutcome::Grouped);
    assert_eq!(stack.revision(), 2);
    clock.advance_ms(100);
    assert_eq!(
        add_keyed(&mut stack, "move-item", 1, "c"),
        EditOutcome::Grouped
    );
    assert_eq!(stack.revision(), 3);
    assert_eq!(stack.undo_len(), 1);
    assert_eq!(items(&stack), ["a", "b", "c"]);

    assert!(stack.undo());
    assert_eq!((items(&stack), stack.revision()), (vec![], 0));
    assert!(!stack.can_undo());
    assert!(stack.redo());
    assert_eq!((items(&stack), stack.revision()), (vec!["a", "b", "c"], 3));
}

#[test]
fn the_interval_counts_from_the_previous_edit_not_the_first() {
    let (mut stack, clock) = stack();
    first_keyed(&mut stack);
    for _ in 0..5 {
        clock.advance_ms(250);
        assert_eq!(second_keyed(&mut stack), EditOutcome::Grouped);
    }
    assert_eq!(stack.undo_len(), 1);
}

#[test]
fn a_different_label_breaks_the_group() {
    let (mut stack, _) = stack();
    first_keyed(&mut stack);
    assert!(recorded(&add_keyed(&mut stack, "rename-item", 1, "b")));
    assert_eq!(stack.undo_len(), 2);
    assert_eq!(stack.undo_label(), Some("rename-item"));
}

#[test]
fn a_different_key_breaks_the_group() {
    let (mut stack, _) = stack();
    first_keyed(&mut stack);
    assert!(recorded(&add_keyed(&mut stack, "move-item", 2, "b")));
    assert_eq!(stack.undo_len(), 2);
}

#[test]
fn an_edit_with_no_key_never_groups() {
    let (mut stack, _) = stack();
    first_keyed(&mut stack);
    assert!(recorded(&add(&mut stack, "move-item", "b")));
    assert!(recorded(&add(&mut stack, "move-item", "c")));
    assert_eq!(stack.undo_len(), 3);
    // And a keyed edit after an unkeyed one starts its own entry.
    assert!(recorded(&add_keyed(&mut stack, "move-item", 1, "d")));
    assert_eq!(stack.undo_len(), 4);
}

#[test]
fn two_hundred_ninety_nine_ms_groups_and_three_hundred_ms_does_not() {
    let (mut stack, clock) = stack();
    first_keyed(&mut stack);
    clock.advance_ms(299);
    assert_eq!(second_keyed(&mut stack), EditOutcome::Grouped);
    assert_eq!(stack.undo_len(), 1);

    let (mut stack, clock) = self::stack();
    first_keyed(&mut stack);
    clock.advance_ms(300);
    assert!(recorded(&second_keyed(&mut stack)));
    assert_eq!(stack.undo_len(), 2);
}

#[test]
fn each_break_reason_ends_the_group() {
    for reason in [
        UndoBreak::GestureEnded,
        UndoBreak::FocusLeft,
        UndoBreak::Saved,
    ] {
        let (mut stack, _) = stack();
        first_keyed(&mut stack);
        stack.break_group(reason);
        assert!(
            recorded(&second_keyed(&mut stack)),
            "{reason:?} must break the group"
        );
        assert_eq!(stack.undo_len(), 2, "{reason:?}");
        assert_eq!(stack.revision(), 2);
    }
}

#[test]
fn a_break_on_an_empty_stack_changes_nothing() {
    let (mut stack, _) = stack();
    stack.break_group(UndoBreak::Saved);
    stack.break_group(UndoBreak::FocusLeft);
    assert_eq!((stack.undo_len(), stack.revision()), (0, 0));
}

#[test]
fn an_undo_breaks_the_group() {
    // Without the undo, the last edit would join the entry now on top.
    let (mut stack, _) = stack();
    assert!(recorded(&add_keyed(&mut stack, "move-item", 1, "a")));
    assert!(recorded(&add_keyed(&mut stack, "rename-item", 1, "b")));
    assert!(stack.undo());
    assert!(recorded(&add_keyed(&mut stack, "move-item", 1, "c")));
    assert_eq!(stack.undo_len(), 2);
    assert_eq!(items(&stack), ["a", "c"]);
}

#[test]
fn a_redo_breaks_the_group() {
    let (mut stack, _) = stack();
    assert!(recorded(&add_keyed(&mut stack, "rename-item", 1, "a")));
    assert!(recorded(&add_keyed(&mut stack, "move-item", 1, "b")));
    assert!(stack.undo());
    assert!(stack.redo());
    assert!(recorded(&add_keyed(&mut stack, "move-item", 1, "c")));
    assert_eq!(stack.undo_len(), 3);
}

#[test]
fn redo_with_nothing_to_redo_breaks_the_open_group() {
    let (mut stack, _) = stack();
    first_keyed(&mut stack);
    assert!(!stack.can_redo());
    assert!(!stack.redo());
    assert_eq!(
        second_keyed(&mut stack),
        EditOutcome::Recorded { dropped: 0 }
    );
    assert_eq!((stack.undo_len(), stack.revision()), (2, 2));
    assert_eq!(items(&stack), ["a", "b"]);
}

#[test]
fn a_backwards_clock_reading_starts_a_new_group_without_panicking() {
    let (mut stack, clock) = stack();
    clock.set_ms(500);
    assert_eq!(
        add_keyed(&mut stack, "move-item", 1, "a"),
        EditOutcome::Recorded { dropped: 0 }
    );
    clock.set_ms(400);
    assert_eq!(
        add_keyed(&mut stack, "move-item", 1, "b"),
        EditOutcome::Recorded { dropped: 0 }
    );
    clock.set_ms(450);
    assert_eq!(
        add_keyed(&mut stack, "move-item", 1, "c"),
        EditOutcome::Grouped
    );
    assert_eq!((stack.undo_len(), stack.revision()), (2, 3));
    assert_eq!(items(&stack), ["a", "b", "c"]);

    assert!(stack.undo());
    assert_eq!((items(&stack), stack.revision()), (vec!["a"], 1));
    assert!(stack.undo());
    assert_eq!((items(&stack), stack.revision()), (vec![], 0));
}

#[test]
fn another_edit_between_breaks_the_group() {
    let (mut stack, _) = stack();
    first_keyed(&mut stack);
    assert!(recorded(&add_keyed(&mut stack, "rename-item", 1, "x")));
    assert!(recorded(&second_keyed(&mut stack)));
    assert_eq!(stack.undo_len(), 3);
}

#[test]
fn a_refused_or_unchanged_edit_in_between_does_not_break_the_group() {
    let (mut stack, clock): (_, FakeClock) = self::stack();
    first_keyed(&mut stack);
    clock.advance_ms(100);
    let refused = stack.edit_keyed("move-item", 1, |doc| {
        doc.items.push("lost".into());
        Err::<(), _>("refused")
    });
    assert_eq!(refused, Err("refused"));
    let same = stack
        .edit_keyed("move-item", 1, |_| Ok::<(), Infallible>(()))
        .unwrap();
    assert_eq!(same, EditOutcome::Unchanged);
    clock.advance_ms(100);
    assert_eq!(second_keyed(&mut stack), EditOutcome::Grouped);
    assert_eq!(stack.undo_len(), 1);
}

#[test]
fn refused_and_unchanged_edits_inside_an_open_group_leave_it_open() {
    // Refused edits (unkeyed or with another label/key) leave the open group intact.
    let (mut stack, clock) = stack();
    first_keyed(&mut stack);
    clock.advance_ms(100);
    assert_eq!(
        stack.edit("other-label", |doc| {
            doc.items.push("dropped".into());
            Err::<(), _>("refused")
        }),
        Err("refused")
    );
    assert_eq!(
        stack.edit_keyed("other-label", 99, |doc| {
            doc.items.push("dropped".into());
            Err::<(), _>("refused")
        }),
        Err("refused")
    );
    clock.advance_ms(100);
    assert_eq!(second_keyed(&mut stack), EditOutcome::Grouped);
    assert_eq!((stack.undo_len(), stack.revision()), (1, 2));
    assert_eq!(items(&stack), ["a", "b"]);

    // Unchanged edits (unkeyed or with another label/key) also leave the open group intact.
    let (mut stack, clock) = self::stack();
    first_keyed(&mut stack);
    clock.advance_ms(100);
    assert_eq!(
        stack
            .edit("other-label", |_| Ok::<(), Infallible>(()))
            .unwrap(),
        EditOutcome::Unchanged
    );
    assert_eq!(
        stack
            .edit_keyed("other-label", 99, |_| Ok::<(), Infallible>(()))
            .unwrap(),
        EditOutcome::Unchanged
    );
    clock.advance_ms(100);
    assert_eq!(second_keyed(&mut stack), EditOutcome::Grouped);
    assert_eq!((stack.undo_len(), stack.revision()), (1, 2));
    assert_eq!(items(&stack), ["a", "b"]);
}
