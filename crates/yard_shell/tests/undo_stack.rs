#![cfg(feature = "dev")]

mod undo_stack_support;

use std::{
    convert::Infallible,
    panic::{AssertUnwindSafe, catch_unwind},
};
use undo_stack_support::{Doc, add, items, stack};
use yard_shell::{EditOutcome, UndoStack};

#[test]
fn a_new_stack_is_empty_at_revision_zero() {
    let (stack, _) = stack();
    assert!(!stack.can_undo() && !stack.can_redo());
    assert_eq!(stack.undo_label(), None);
    assert_eq!(stack.redo_label(), None);
    assert_eq!(stack.revision(), 0);
    assert_eq!(stack.state(), &Doc::default());
}

#[test]
fn an_edit_with_a_change_is_one_entry_with_a_new_revision() {
    let (mut stack, _) = stack();
    let outcome = add(&mut stack, "add-item", "a");
    assert_eq!(outcome, EditOutcome::Recorded { dropped: 0 });
    assert_eq!(items(&stack), ["a"]);
    assert_eq!(stack.revision(), 1);
    assert_eq!(stack.undo_len(), 1);
    assert!(stack.can_undo() && !stack.can_redo());
}

#[test]
fn several_changes_in_one_call_are_one_entry() {
    let (mut stack, _) = stack();
    stack
        .edit("add-two-items", |doc| {
            doc.items.push("a".into());
            doc.items.push("b".into());
            doc.items.remove(0);
            doc.items.push("c".into());
            Ok::<(), Infallible>(())
        })
        .unwrap();
    assert_eq!(items(&stack), ["b", "c"]);
    assert_eq!(stack.undo_len(), 1);
    assert_eq!(stack.revision(), 1);
    assert!(stack.undo());
    assert_eq!(items(&stack), Vec::<&str>::new());
    assert!(!stack.can_undo());
}

#[test]
fn an_edit_that_returns_an_error_changes_nothing() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    add(&mut stack, "move-item", "b");
    assert!(stack.undo());
    let before = (
        stack.state().clone(),
        stack.revision(),
        stack.undo_len(),
        stack.redo_len(),
    );
    let result = stack.edit("rename-item", |doc| {
        doc.items.push("half-done".into());
        doc.weight = 99;
        Err::<(), _>("refused")
    });
    assert_eq!(result, Err("refused"));
    assert_eq!(
        before,
        (
            stack.state().clone(),
            stack.revision(),
            stack.undo_len(),
            stack.redo_len()
        )
    );
    assert_eq!(stack.undo_label(), Some("add-item"));
    assert_eq!(stack.redo_label(), Some("move-item"));
    // The refused edit used no revision.
    add(&mut stack, "add-item", "c");
    assert_eq!(stack.revision(), 3);
}

#[test]
fn an_edit_that_panics_leaves_state_history_and_redo_unchanged() {
    let (mut stack, _) = stack();
    stack
        .edit("add-item", |doc| {
            doc.items.push("a".into());
            doc.weight = 100;
            Ok::<(), Infallible>(())
        })
        .unwrap();
    stack
        .edit("move-item", |doc| {
            doc.items.push("b".into());
            doc.weight = 250;
            Ok::<(), Infallible>(())
        })
        .unwrap();
    let expected_after_redo = stack.state().clone();
    assert!(stack.undo());

    let before_panic = (
        stack.state().clone(),
        stack.undo_label(),
        stack.redo_label(),
        stack.size(),
        stack.revision(),
        stack.undo_len(),
        stack.redo_len(),
    );

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let _ = stack.edit::<Infallible>("rename-item", |doc| {
            doc.items.push("half-done".into());
            doc.weight = 999;
            panic!("edit panicked mid-mutation");
        });
    }));
    assert!(outcome.is_err());

    assert_eq!(
        before_panic,
        (
            stack.state().clone(),
            stack.undo_label(),
            stack.redo_label(),
            stack.size(),
            stack.revision(),
            stack.undo_len(),
            stack.redo_len(),
        )
    );

    assert!(stack.redo());
    assert_eq!(stack.state(), &expected_after_redo);
    assert_eq!(stack.revision(), 2);
    assert_eq!((stack.undo_len(), stack.redo_len()), (2, 0));

    // The panicking edit used no revision.
    add(&mut stack, "add-item", "c");
    assert_eq!(stack.revision(), 3);
}

#[test]
fn an_edit_with_no_change_keeps_the_history_and_redo() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    add(&mut stack, "move-item", "b");
    assert!(stack.undo());
    let outcome = stack
        .edit("rename-item", |doc| {
            // Touches the draft but leaves it equal.
            let first = doc.items[0].clone();
            doc.items[0] = first;
            Ok::<(), Infallible>(())
        })
        .unwrap();
    assert_eq!(outcome, EditOutcome::Unchanged);
    assert_eq!((stack.undo_len(), stack.redo_len()), (1, 1));
    assert_eq!(stack.revision(), 1);
    assert_eq!(stack.undo_label(), Some("add-item"));
    assert_eq!(stack.redo_label(), Some("move-item"));
    assert!(stack.redo());
    assert_eq!(items(&stack), ["a", "b"]);
}

#[test]
fn undo_and_redo_run_in_order_to_both_ends() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    add(&mut stack, "move-item", "b");
    add(&mut stack, "delete-item", "c");
    assert_eq!(stack.undo_label(), Some("delete-item"));
    assert_eq!(stack.redo_label(), None);

    assert!(stack.undo());
    assert_eq!((items(&stack), stack.revision()), (vec!["a", "b"], 2));
    assert_eq!(stack.undo_label(), Some("move-item"));
    assert_eq!(stack.redo_label(), Some("delete-item"));
    assert!(stack.can_undo() && stack.can_redo());

    assert!(stack.undo());
    assert_eq!((items(&stack), stack.revision()), (vec!["a"], 1));
    assert_eq!(stack.undo_label(), Some("add-item"));
    assert_eq!(stack.redo_label(), Some("move-item"));

    assert!(stack.undo());
    assert_eq!((items(&stack), stack.revision()), (vec![], 0));
    assert!(!stack.can_undo() && stack.can_redo());
    assert_eq!(stack.undo_label(), None);
    assert_eq!(stack.redo_label(), Some("add-item"));

    assert!(stack.redo());
    assert_eq!((items(&stack), stack.revision()), (vec!["a"], 1));
    assert!(stack.redo());
    assert_eq!((items(&stack), stack.revision()), (vec!["a", "b"], 2));
    assert_eq!(stack.undo_label(), Some("move-item"));
    assert_eq!(stack.redo_label(), Some("delete-item"));
    assert!(stack.redo());
    assert_eq!((items(&stack), stack.revision()), (vec!["a", "b", "c"], 3));
    assert!(stack.can_undo() && !stack.can_redo());
    assert_eq!(stack.redo_label(), None);
}

#[test]
fn undo_and_redo_with_nothing_are_no_ops_that_return_false() {
    let (mut stack, _) = stack();
    assert!(!stack.undo());
    assert!(!stack.redo());
    assert_eq!(
        (stack.revision(), stack.undo_len(), stack.redo_len()),
        (0, 0, 0)
    );

    add(&mut stack, "add-item", "a");
    assert!(!stack.redo());
    assert_eq!(items(&stack), ["a"]);
    assert!(stack.undo());
    assert!(!stack.undo());
    assert_eq!((items(&stack), stack.revision()), (vec![], 0));
    assert_eq!(stack.redo_len(), 1);
}

#[test]
fn a_new_edit_after_an_undo_drops_the_redo_branch_and_revisions_are_never_reused() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    add(&mut stack, "move-item", "b");
    assert!(stack.undo());
    assert_eq!(stack.revision(), 1);
    assert!(stack.can_redo());

    assert_eq!(
        add(&mut stack, "rename-item", "x"),
        EditOutcome::Recorded { dropped: 0 },
        "dropping a redo branch does not count as dropped by the limits"
    );
    assert_eq!(items(&stack), ["a", "x"]);
    assert_eq!(
        stack.revision(),
        3,
        "revision 2 belonged to the dropped branch"
    );
    assert!(!stack.can_redo());
    assert_eq!(stack.redo_label(), None);
    assert!(!stack.redo());
    assert_eq!(stack.undo_len(), 2);

    assert!(stack.undo());
    assert_eq!(stack.revision(), 1);
    assert!(stack.undo());
    assert_eq!(stack.revision(), 0);
    add(&mut stack, "add-item", "y");
    assert_eq!(stack.revision(), 4);
    assert!(stack.undo());
    assert!(stack.redo());
    assert_eq!(stack.revision(), 4);
}

#[test]
fn reset_clears_undo_and_redo_and_keeps_the_state() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    add(&mut stack, "move-item", "b");
    assert!(stack.undo());
    let revision = stack.revision();
    assert_eq!(revision, 1);
    stack.reset();
    assert_eq!(items(&stack), ["a"]);
    assert_eq!(stack.revision(), revision);
    assert!(!stack.can_undo() && !stack.can_redo());
    assert_eq!(
        (stack.undo_len(), stack.redo_len(), stack.size()),
        (0, 0, 0)
    );
    assert!(!stack.undo() && !stack.redo());
    add(&mut stack, "add-item", "c");
    assert_eq!(
        stack.revision(),
        3,
        "reset must never reissue revision 2 from the cleared redo branch"
    );
}

#[test]
fn two_stacks_are_independent() {
    let (mut first, _) = stack();
    let mut second = UndoStack::new("window", Doc::default());
    add(&mut first, "add-item", "a");
    add(&mut second, "add-item", "z");
    add(&mut second, "move-item", "y");
    assert!(first.undo());
    assert_eq!(items(&first), Vec::<&str>::new());
    assert_eq!(items(&second), ["z", "y"]);
    assert_eq!((second.undo_len(), second.revision()), (2, 2));
    second.reset();
    assert!(first.can_redo());
    assert!(!second.can_undo());
}
