//! undo-stack (#73) part B: an `UndoStack` linked to a `documents` `TrackedDocument`.
//!
//! Assumed seams in `yard_shell`, kept small:
//! - `UndoStack::track(&mut self, document: TrackedDocument)`: links the stack to one document
//!   (a later call links another and stops updating the first).
//! - `UndoStack::sync(&self, cx: &mut App)`: pushes the stack's revision and its saved flag to
//!   the linked document: the document's revision becomes `stack.revision()`, and it is dirty
//!   exactly when `!stack.is_saved()`; the edited marker and the close check follow. A stack
//!   method has no `App`, so the caller syncs after linking, a successful edit, undo, redo,
//!   recording a successful save, or replacement. Beginning a save or resetting the history
//!   leaves the document's revision and unsaved state unchanged.
//!   A stack that is not linked ignores `sync`.
//! - `TrackedDocument::revision(&self, cx: &App) -> u64`: the document's current revision.
//! - `UndoStack::replace(&mut self, state: M)`: the model was replaced or reloaded. Clears the
//!   history, makes `state` current with a revision never issued before (`latest + 1`, never
//!   0 again), and treats it as the saved state (a document loaded from disk is clean). A save
//!   result still in flight for an older revision therefore cannot match it.

mod undo_stack_support;

use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, Task, TestAppContext, VisualTestContext, WindowHandle, WindowOptions, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use undo_stack_support::{Doc, MIB, add, add_keyed, set_weight, stack};
use yard_shell::{
    CloseDecision, EditOutcome, Extension, SaveResult, Shell, TrackedDocument, UndoStack,
    bind_default_keys, handle_quit, is_window_edited, new_shell,
};

const TITLE: &str = "Groceries.list";

fn setup(cx: &TestAppContext) {
    cx.update(|app| {
        yard_settings::init(app);
        yard_i18n::init(app);
        yard_i18n::set_system_locale_for_tests(app, Some("en"));
        yard_ui::init(app);
        bind_default_keys(app);
        handle_quit(app);
    });
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let window = {
        let __yard_open = cx.update(|app| app.open_window(WindowOptions::default(), new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            window.activate_window();
            window.refresh();
            window.draw(app).clear(app);
        })
        .unwrap();
    cx.run_until_parked();
    window
}

/// A window with a tracked document and a stack linked to it.
fn linked(
    cx: &mut TestAppContext,
) -> (
    WindowHandle<Shell>,
    TrackedDocument,
    UndoStack<Doc>,
    undo_stack_support::FakeClock,
) {
    setup(cx);
    let notes = cx.update(|app| Extension::new(app, "notes").unwrap());
    let window = open_window(cx);
    let document = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            notes.track_document(window, app, TITLE, |_, _| Task::ready(SaveResult::Saved))
        })
        .unwrap();
    let (mut stack, clock) = stack();
    stack.track(document.clone());
    (window, document, stack, clock)
}

fn sync(stack: &UndoStack<Doc>, cx: &TestAppContext) {
    cx.update(|app| stack.sync(app));
    cx.run_until_parked();
}

fn edit(stack: &mut UndoStack<Doc>, item: &str, cx: &TestAppContext) {
    add(stack, "add-item", item);
    sync(stack, cx);
}

fn undo(stack: &mut UndoStack<Doc>, cx: &TestAppContext) {
    assert!(stack.undo());
    sync(stack, cx);
}

fn redo(stack: &mut UndoStack<Doc>, cx: &TestAppContext) {
    assert!(stack.redo());
    sync(stack, cx);
}

/// A save that succeeded.
fn save(stack: &mut UndoStack<Doc>, cx: &TestAppContext) {
    let revision = stack.begin_save();
    stack.saved(revision);
    sync(stack, cx);
}

fn dirty(document: &TrackedDocument, cx: &TestAppContext) -> bool {
    cx.read(|app| document.is_dirty(app))
}

fn revision(document: &TrackedDocument, cx: &TestAppContext) -> u64 {
    cx.read(|app| document.revision(app))
}

fn edited(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> bool {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, app| is_window_edited(window, app))
        .unwrap()
}

fn request_close(window: WindowHandle<Shell>, cx: &TestAppContext) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert!(
        !visual.simulate_close(),
        "YARD owns the window close commit"
    );
    visual.run_until_parked();
}

/// What the close check lists: the prompt's text when the window asks, else `None`.
fn close_check(window: WindowHandle<Shell>, cx: &TestAppContext) -> Option<String> {
    request_close(window, cx);
    let (message, detail) = cx.pending_prompt()?;
    let text = format!("{message}\n{detail}");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    Some(text)
}

fn window_open(window: WindowHandle<Shell>, cx: &TestAppContext) -> bool {
    cx.read(|app| app.windows().contains(&AnyWindowHandle::from(window)))
}

#[gpui::test]
fn the_documents_revision_is_the_stacks_revision(cx: &mut TestAppContext) {
    let (_, document, mut stack, _) = linked(cx);
    assert_eq!(revision(&document, cx), 0);
    assert!(!dirty(&document, cx));
    edit(&mut stack, "a", cx);
    assert_eq!(revision(&document, cx), 1);
    edit(&mut stack, "b", cx);
    assert_eq!(revision(&document, cx), 2);
    undo(&mut stack, cx);
    assert_eq!(revision(&document, cx), stack.revision());
    assert_eq!(revision(&document, cx), 1);
    redo(&mut stack, cx);
    assert_eq!(revision(&document, cx), 2);
}

#[gpui::test]
fn edit_undo_and_redo_update_the_edited_marker(cx: &mut TestAppContext) {
    let (window, document, mut stack, _) = linked(cx);
    assert!(!edited(window, cx));

    edit(&mut stack, "a", cx);
    assert!(dirty(&document, cx));
    assert!(edited(window, cx));

    save(&mut stack, cx);
    assert!(!dirty(&document, cx));
    assert!(!edited(window, cx));

    edit(&mut stack, "b", cx);
    assert!(edited(window, cx));
    undo(&mut stack, cx);
    assert!(!dirty(&document, cx), "back at the saved state");
    assert!(!edited(window, cx));
    redo(&mut stack, cx);
    assert!(dirty(&document, cx));
    assert!(edited(window, cx));
}

#[gpui::test]
fn undo_before_the_saved_state_is_unsaved_and_redo_to_it_is_saved(cx: &mut TestAppContext) {
    let (window, document, mut stack, _) = linked(cx);
    edit(&mut stack, "a", cx);
    save(&mut stack, cx);
    undo(&mut stack, cx);
    assert!(dirty(&document, cx));
    assert!(edited(window, cx));
    redo(&mut stack, cx);
    assert!(!dirty(&document, cx));
    assert!(!edited(window, cx));
}

#[gpui::test]
fn the_close_check_lists_the_document_only_when_unsaved(cx: &mut TestAppContext) {
    let (window, _, mut stack, _) = linked(cx);
    edit(&mut stack, "a", cx);
    let text = close_check(window, cx).expect("an unsaved document asks before closing");
    assert!(text.contains(TITLE), "the prompt names it: {text}");
    assert!(window_open(window, cx));

    save(&mut stack, cx);
    // Nothing unsaved: the window closes with no prompt.
    request_close(window, cx);
    assert!(!cx.has_pending_prompt());
    assert!(!window_open(window, cx));
}

#[gpui::test]
fn undo_back_to_the_saved_point_clears_the_marker_and_the_close_check(cx: &mut TestAppContext) {
    let (window, _, mut stack, _) = linked(cx);
    edit(&mut stack, "a", cx);
    save(&mut stack, cx);
    edit(&mut stack, "b", cx);
    assert!(close_check(window, cx).is_some());
    assert!(edited(window, cx));

    undo(&mut stack, cx);
    assert!(!edited(window, cx));
    request_close(window, cx);
    assert!(!cx.has_pending_prompt(), "no prompt at the saved point");
    assert!(!window_open(window, cx));
}

#[gpui::test]
fn a_failed_save_leaves_the_document_unsaved(cx: &mut TestAppContext) {
    let (window, document, mut stack, _) = linked(cx);
    edit(&mut stack, "a", cx);
    let _failed = stack.begin_save();
    sync(&stack, cx);
    assert!(dirty(&document, cx));
    assert!(edited(window, cx));
    assert!(close_check(window, cx).is_some());
}

#[gpui::test]
fn an_edit_during_a_save_leaves_the_document_unsaved(cx: &mut TestAppContext) {
    let (window, document, mut stack, _) = linked(cx);
    edit(&mut stack, "a", cx);
    let saving = stack.begin_save();
    edit(&mut stack, "b", cx);
    stack.saved(saving);
    sync(&stack, cx);
    assert!(dirty(&document, cx));
    assert!(edited(window, cx));
    undo(&mut stack, cx);
    assert!(
        !dirty(&document, cx),
        "undoing the edit made during the save"
    );
}

#[gpui::test]
fn a_dropped_saved_entry_leaves_the_document_unsaved_until_the_next_save(cx: &mut TestAppContext) {
    let (window, document, mut stack, _) = linked(cx);
    for n in 0..100 {
        edit(&mut stack, &n.to_string(), cx);
    }
    assert!(dirty(&document, cx));
    save(&mut stack, cx);
    // Go back to the start of the history, with the saved state at its far end.
    while stack.undo() {}
    sync(&stack, cx);
    assert_eq!(stack.saved_revision(), Some(100));
    // A new branch from the start drops everything, the saved state with it.
    edit(&mut stack, "branch", cx);
    assert_eq!(stack.saved_revision(), None);
    assert!(dirty(&document, cx));
    assert!(edited(window, cx));
    undo(&mut stack, cx);
    assert!(
        dirty(&document, cx),
        "undo cannot reach the saved state any more"
    );
    assert!(close_check(window, cx).is_some());

    save(&mut stack, cx);
    assert!(!dirty(&document, cx));
    assert!(!edited(window, cx));
}

#[gpui::test]
fn the_limit_dropping_the_saved_entry_marks_the_document_unsaved(cx: &mut TestAppContext) {
    let (_, document, mut stack, _) = linked(cx);
    for n in 0..4 {
        set_weight(&mut stack, if n % 2 == 0 { MIB } else { 0 });
        sync(&stack, cx);
    }
    undo(&mut stack, cx);
    undo(&mut stack, cx);
    undo(&mut stack, cx);
    undo(&mut stack, cx);
    assert!(
        !dirty(&document, cx),
        "the initial state is still reachable"
    );
    while stack.redo() {}
    assert_eq!(
        set_weight(&mut stack, MIB),
        EditOutcome::Recorded { dropped: 1 }
    );
    sync(&stack, cx);
    assert!(dirty(&document, cx));
    while stack.undo() {}
    sync(&stack, cx);
    assert!(dirty(&document, cx));
}

#[gpui::test]
fn a_replaced_model_gets_a_revision_never_seen_and_ignores_a_stale_save(cx: &mut TestAppContext) {
    let (window, document, mut stack, _) = linked(cx);
    edit(&mut stack, "a", cx);
    let saving_revision = stack.revision();
    let in_flight = stack.begin_save();
    assert_eq!(saving_revision, 1);

    // The file is reloaded while the save is still running.
    stack.replace(Doc::default());
    sync(&stack, cx);
    assert_ne!(stack.revision(), 0);
    assert_ne!(stack.revision(), saving_revision);
    assert_eq!(revision(&document, cx), stack.revision());
    assert!(!dirty(&document, cx), "a reloaded model is the saved state");
    assert!(!stack.can_undo() && !stack.can_redo());

    let reloaded = stack.revision();
    edit(&mut stack, "b", cx);
    assert!(dirty(&document, cx));

    // The stale result arrives: it cannot mark the new model saved.
    stack.saved(in_flight);
    sync(&stack, cx);
    assert!(dirty(&document, cx));
    assert!(edited(window, cx));
    assert_ne!(stack.revision(), saving_revision);
    assert!(stack.revision() > reloaded);
}

#[gpui::test]
fn a_stale_save_result_after_a_replace_leaves_a_saved_model_saved(cx: &mut TestAppContext) {
    let (window, document, mut stack, _) = linked(cx);
    edit(&mut stack, "a", cx);
    let in_flight = stack.begin_save();
    stack.replace(Doc::default());
    stack.saved(in_flight);
    sync(&stack, cx);
    assert!(!dirty(&document, cx), "the reloaded model stays saved");
    assert!(!edited(window, cx));
    assert!(stack.is_saved());
}

#[gpui::test]
fn a_replace_never_reissues_a_revision_of_the_old_history(cx: &mut TestAppContext) {
    let (_, _, mut stack, _) = linked(cx);
    edit(&mut stack, "a", cx);
    edit(&mut stack, "b", cx);
    undo(&mut stack, cx);
    let before = stack.revision();
    stack.replace(Doc::default());
    // Revision 2 sat on the redo branch; the replacement goes past it.
    assert!(stack.revision() > before + 1);
}

#[gpui::test]
fn a_document_that_replaces_another_keeps_revisions_growing(cx: &mut TestAppContext) {
    let (window, first, mut stack, _) = linked(cx);
    edit(&mut stack, "a", cx);
    let second = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            let notes = Extension::new(app, "notes-reopened").unwrap();
            notes.track_document(window, app, TITLE, |_, _| Task::ready(SaveResult::Saved))
        })
        .unwrap();
    cx.update(|app| first.remove(app));
    stack.track(second.clone());
    sync(&stack, cx);
    assert_eq!(revision(&second, cx), stack.revision());
    assert!(dirty(&second, cx));
    save(&mut stack, cx);
    assert!(!dirty(&second, cx));
}

#[gpui::test]
fn a_token_from_another_stack_leaves_saved_point_and_marker_unchanged(cx: &mut TestAppContext) {
    setup(cx);
    let notes = cx.update(|app| Extension::new(app, "notes").unwrap());
    let window = open_window(cx);
    let doc_a = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            notes.track_document(window, app, "Alpha.list", |_, _| {
                Task::ready(SaveResult::Saved)
            })
        })
        .unwrap();
    let doc_b = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            notes.track_document(window, app, "Beta.list", |_, _| {
                Task::ready(SaveResult::Saved)
            })
        })
        .unwrap();

    let (mut stack_a, _) = stack();
    let (mut stack_b, _) = stack();
    stack_a.track(doc_a.clone());
    stack_b.track(doc_b.clone());

    edit(&mut stack_a, "a", cx);
    edit(&mut stack_b, "b", cx);
    assert_eq!(revision(&doc_a, cx), 1);
    assert_eq!(revision(&doc_b, cx), 1);

    let token_a = stack_a.begin_save();
    stack_b.saved(token_a);
    sync(&stack_b, cx);

    assert_eq!(stack_b.saved_revision(), Some(0));
    assert!(!stack_b.is_saved());
    assert!(dirty(&doc_b, cx));
    assert!(dirty(&doc_a, cx));
    assert!(edited(window, cx));
}

#[gpui::test]
fn a_token_from_before_track_is_ignored_and_leaves_group_open(cx: &mut TestAppContext) {
    // Re-tracking to a second document invalidates an in-flight save token.
    let (window, doc_a, mut stack, clock) = linked(cx);
    edit(&mut stack, "a", cx);
    let stale_before_retrack = stack.begin_save();

    let doc_b = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            let notes = Extension::new(app, "notes-second").unwrap();
            notes.track_document(window, app, "Second.list", |_, _| {
                Task::ready(SaveResult::Saved)
            })
        })
        .unwrap();
    cx.update(|app| doc_a.remove(app));
    stack.track(doc_b.clone());
    sync(&stack, cx);

    assert_eq!(
        add_keyed(&mut stack, "move-item", 1, "x"),
        EditOutcome::Recorded { dropped: 0 }
    );
    sync(&stack, cx);
    clock.advance_ms(100);
    stack.saved(stale_before_retrack);
    sync(&stack, cx);

    assert_eq!(stack.saved_revision(), Some(0));
    assert!(!stack.is_saved());
    assert!(dirty(&doc_b, cx));
    assert!(edited(window, cx));

    clock.advance_ms(100);
    assert_eq!(
        add_keyed(&mut stack, "move-item", 1, "y"),
        EditOutcome::Grouped
    );
    sync(&stack, cx);
    assert_eq!(stack.undo_len(), 2);

    // A token created on an unlinked stack is also invalidated by `track`.
    let doc_c = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            let notes = Extension::new(app, "notes-third").unwrap();
            notes.track_document(window, app, "Third.list", |_, _| {
                Task::ready(SaveResult::Saved)
            })
        })
        .unwrap();
    let (mut unlinked, _) = undo_stack_support::stack();
    add(&mut unlinked, "add-item", "u");
    let stale_before_first_track = unlinked.begin_save();
    unlinked.track(doc_c.clone());
    sync(&unlinked, cx);
    unlinked.saved(stale_before_first_track);
    sync(&unlinked, cx);
    assert_eq!(unlinked.saved_revision(), Some(0));
    assert!(!unlinked.is_saved());
    assert!(dirty(&doc_c, cx));
}

#[gpui::test]
fn after_track_set_dirty_and_set_clean_change_nothing_and_pre_link_token_cannot_clean(
    cx: &mut TestAppContext,
) {
    setup(cx);
    let notes = cx.update(|app| Extension::new(app, "notes").unwrap());
    let window = open_window(cx);
    let document = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            notes.track_document(window, app, TITLE, |_, _| Task::ready(SaveResult::Saved))
        })
        .unwrap();

    // Standalone token issued before linking.
    let pre_link_token = cx.update(|app| document.set_dirty(app));
    assert_eq!(revision(&document, cx), 1);
    assert!(dirty(&document, cx));

    let (mut stack, _) = stack();
    stack.track(document.clone());
    sync(&stack, cx);
    assert_eq!(revision(&document, cx), 0);
    assert!(!dirty(&document, cx));

    // Stack edits to revision 1; pre-link token (also revision 1) must not clean it.
    edit(&mut stack, "a", cx);
    assert_eq!(revision(&document, cx), 1);
    assert!(dirty(&document, cx));
    cx.update(|app| document.set_clean(app, pre_link_token));
    assert!(dirty(&document, cx));
    assert!(edited(window, cx));
    assert_eq!(revision(&document, cx), 1);

    // `set_dirty` while linked and dirty changes nothing.
    let refused_while_dirty = cx.update(|app| document.set_dirty(app));
    assert_eq!(revision(&document, cx), 1);
    assert!(dirty(&document, cx));

    // Save through stack, then `set_dirty` while linked and clean changes nothing.
    save(&mut stack, cx);
    assert!(!dirty(&document, cx));
    assert!(!edited(window, cx));
    let refused_while_clean = cx.update(|app| document.set_dirty(app));
    assert_eq!(revision(&document, cx), 1);
    assert!(!dirty(&document, cx));
    assert!(!edited(window, cx));

    // Edit to revision 2, then `set_clean` with any document token changes nothing.
    edit(&mut stack, "b", cx);
    assert_eq!(revision(&document, cx), 2);
    assert!(dirty(&document, cx));
    cx.update(|app| {
        document.set_clean(app, pre_link_token);
        document.set_clean(app, refused_while_dirty);
        document.set_clean(app, refused_while_clean);
    });
    assert!(dirty(&document, cx));
    assert!(edited(window, cx));
    assert_eq!(revision(&document, cx), 2);
}

#[gpui::test]
fn linked_stack_undo_to_zero_set_dirty_and_redo_cannot_reuse_revision(cx: &mut TestAppContext) {
    let (window, document, mut stack, _) = linked(cx);
    edit(&mut stack, "a", cx);
    assert_eq!(revision(&document, cx), 1);
    assert!(dirty(&document, cx));

    undo(&mut stack, cx);
    assert_eq!(revision(&document, cx), 0);
    assert!(!dirty(&document, cx));
    assert!(!edited(window, cx));

    // `set_dirty` after undoing to 0 must not advance or taint revision 1.
    let refused = cx.update(|app| document.set_dirty(app));
    assert_eq!(revision(&document, cx), 0);
    assert!(!dirty(&document, cx));
    assert!(!edited(window, cx));

    redo(&mut stack, cx);
    assert_eq!(revision(&document, cx), 1);
    assert!(dirty(&document, cx));
    assert!(edited(window, cx));

    cx.update(|app| document.set_clean(app, refused));
    assert!(dirty(&document, cx));

    // Save at 1, undo to 0, try `set_dirty`, redo back to 1 -> clean at 1.
    save(&mut stack, cx);
    assert!(!dirty(&document, cx));
    undo(&mut stack, cx);
    assert_eq!(revision(&document, cx), 0);
    assert!(dirty(&document, cx));
    let _ = cx.update(|app| document.set_dirty(app));
    assert_eq!(revision(&document, cx), 0);
    redo(&mut stack, cx);
    assert_eq!(revision(&document, cx), 1);
    assert!(!dirty(&document, cx));
    assert!(!edited(window, cx));
}

#[gpui::test]
fn save_all_with_real_stack_callback_closes_the_window(cx: &mut TestAppContext) {
    setup(cx);
    let notes = cx.update(|app| Extension::new(app, "notes").unwrap());
    let window = open_window(cx);
    let (raw_stack, _) = stack();
    let shared_stack = Rc::new(RefCell::new(raw_stack));
    let stack_cb = shared_stack.clone();

    let document = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            notes.track_document(window, app, TITLE, move |_, cx| {
                let token = stack_cb.borrow_mut().begin_save();
                let stack_done = stack_cb.clone();
                cx.spawn(async move |cx| {
                    stack_done.borrow_mut().saved(token);
                    cx.update(|app| stack_done.borrow().sync(app));
                    SaveResult::Saved
                })
            })
        })
        .unwrap();

    shared_stack.borrow_mut().track(document.clone());
    add(&mut shared_stack.borrow_mut(), "add-item", "a");
    sync(&shared_stack.borrow(), cx);
    assert!(dirty(&document, cx));
    assert!(edited(window, cx));

    request_close(window, cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Save All");
    cx.run_until_parked();

    assert!(!cx.has_pending_prompt());
    assert!(!window_open(window, cx));
    assert!(shared_stack.borrow().is_saved());
}

#[gpui::test]
fn save_all_callback_returning_saved_without_recording_keeps_window_open_and_marker_dirty(
    cx: &mut TestAppContext,
) {
    let (window, document, mut stack, _) = linked(cx);
    edit(&mut stack, "a", cx);
    assert!(dirty(&document, cx));
    assert!(edited(window, cx));

    request_close(window, cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Save All");
    cx.run_until_parked();

    assert!(
        window_open(window, cx),
        "Save All must not close when the stack did not record the save"
    );
    assert!(!stack.is_saved());
    assert!(dirty(&document, cx));
    assert!(edited(window, cx));

    // Once saved properly through the stack, closing succeeds without a prompt.
    save(&mut stack, cx);
    assert!(!dirty(&document, cx));
    assert!(!edited(window, cx));
    request_close(window, cx);
    assert!(!cx.has_pending_prompt());
    assert!(!window_open(window, cx));
}

#[gpui::test]
fn save_all_suspended_save_followed_by_undo_then_completion_leaves_document_unsaved(
    cx: &mut TestAppContext,
) {
    setup(cx);
    let notes = cx.update(|app| Extension::new(app, "notes").unwrap());
    let window = open_window(cx);
    let (raw_stack, _) = stack();
    let shared_stack = Rc::new(RefCell::new(raw_stack));
    let stack_cb = shared_stack.clone();
    let pending: Rc<RefCell<Option<oneshot::Sender<SaveResult>>>> = Rc::new(RefCell::new(None));
    let pending_cb = pending.clone();

    let document = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            notes.track_document(window, app, TITLE, move |_, cx| {
                let token = stack_cb.borrow_mut().begin_save();
                let (tx, rx) = oneshot::channel();
                *pending_cb.borrow_mut() = Some(tx);
                let stack_done = stack_cb.clone();
                cx.spawn(async move |cx| {
                    let result = rx.await.unwrap_or(SaveResult::Failed);
                    if result == SaveResult::Saved {
                        stack_done.borrow_mut().saved(token);
                        cx.update(|app| stack_done.borrow().sync(app));
                    }
                    result
                })
            })
        })
        .unwrap();

    shared_stack.borrow_mut().track(document.clone());
    add(&mut shared_stack.borrow_mut(), "add-item", "a");
    sync(&shared_stack.borrow(), cx);
    assert_eq!(shared_stack.borrow().revision(), 1);
    assert!(dirty(&document, cx));

    request_close(window, cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Save All");
    cx.run_until_parked();
    assert!(pending.borrow().is_some());
    assert!(window_open(window, cx));

    // Undo back to revision 0 while the save of revision 1 is still suspended.
    assert!(shared_stack.borrow_mut().undo());
    sync(&shared_stack.borrow(), cx);
    assert_eq!(shared_stack.borrow().revision(), 0);
    assert!(!dirty(&document, cx));

    // The suspended save of revision 1 completes: current state (0) is now unsaved.
    pending
        .borrow_mut()
        .take()
        .unwrap()
        .send(SaveResult::Saved)
        .unwrap();
    cx.run_until_parked();

    assert!(window_open(window, cx));
    assert_eq!(shared_stack.borrow().saved_revision(), Some(1));
    assert!(!shared_stack.borrow().is_saved());
    assert!(dirty(&document, cx));
    assert!(edited(window, cx));

    // Redoing back to revision 1 makes it saved again and allows closing.
    assert!(shared_stack.borrow_mut().redo());
    sync(&shared_stack.borrow(), cx);
    assert!(shared_stack.borrow().is_saved());
    assert!(!dirty(&document, cx));
    assert!(!edited(window, cx));
    request_close(window, cx);
    assert!(!cx.has_pending_prompt());
    assert!(!window_open(window, cx));
}

#[gpui::test]
fn syncing_a_removed_handle_while_another_document_is_open_changes_nothing_for_the_other(
    cx: &mut TestAppContext,
) {
    setup(cx);
    let notes = cx.update(|app| Extension::new(app, "notes").unwrap());
    let window = open_window(cx);
    let doc_a = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            notes.track_document(window, app, "Alpha.list", |_, _| {
                Task::ready(SaveResult::Saved)
            })
        })
        .unwrap();
    let doc_b = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            notes.track_document(window, app, "Beta.list", |_, _| {
                Task::ready(SaveResult::Saved)
            })
        })
        .unwrap();

    let (mut stack_a, _) = stack();
    let (mut stack_b, _) = stack();
    stack_a.track(doc_a.clone());
    stack_b.track(doc_b.clone());

    edit(&mut stack_a, "a1", cx);
    edit(&mut stack_b, "b1", cx);
    assert!(dirty(&doc_a, cx));
    assert!(dirty(&doc_b, cx));

    cx.update(|app| doc_a.remove(app));
    cx.run_until_parked();

    // Saving and syncing the removed handle leaves the remaining document dirty at rev 1.
    save(&mut stack_a, cx);
    assert_eq!(revision(&doc_a, cx), 0);
    assert!(!dirty(&doc_a, cx));
    assert_eq!(revision(&doc_b, cx), 1);
    assert!(dirty(&doc_b, cx));
    assert!(edited(window, cx));

    // Saving `doc_b` cleans it; editing + syncing the removed handle leaves `doc_b` clean.
    save(&mut stack_b, cx);
    assert!(!dirty(&doc_b, cx));
    assert!(!edited(window, cx));

    edit(&mut stack_a, "a2", cx);
    assert_eq!(revision(&doc_a, cx), 0);
    assert!(!dirty(&doc_a, cx));
    assert_eq!(revision(&doc_b, cx), 1);
    assert!(!dirty(&doc_b, cx));
    assert!(!edited(window, cx));
}

#[gpui::test]
fn two_documents_in_one_window_at_equal_revisions_keep_saves_and_syncs_separate(
    cx: &mut TestAppContext,
) {
    setup(cx);
    let (alpha, beta) = cx.update(|app| {
        (
            Extension::new(app, "alpha").unwrap(),
            Extension::new(app, "beta").unwrap(),
        )
    });
    let window = open_window(cx);
    let doc_a = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            alpha.track_document(window, app, "Alpha.list", |_, _| {
                Task::ready(SaveResult::Saved)
            })
        })
        .unwrap();
    let doc_b = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            beta.track_document(window, app, "Beta.list", |_, _| {
                Task::ready(SaveResult::Saved)
            })
        })
        .unwrap();

    let (mut stack_a, _) = stack();
    let (mut stack_b, _) = stack();
    stack_a.track(doc_a.clone());
    stack_b.track(doc_b.clone());

    edit(&mut stack_a, "a1", cx);
    edit(&mut stack_b, "b1", cx);
    assert_eq!(revision(&doc_a, cx), 1);
    assert_eq!(revision(&doc_b, cx), 1);
    assert!(dirty(&doc_a, cx));
    assert!(dirty(&doc_b, cx));

    // Save A: only doc_a cleans; doc_b stays dirty at revision 1.
    save(&mut stack_a, cx);
    assert!(!dirty(&doc_a, cx));
    assert!(stack_a.is_saved());
    assert!(dirty(&doc_b, cx));
    assert!(!stack_b.is_saved());
    assert_eq!(revision(&doc_b, cx), 1);
    assert!(edited(window, cx));
    let prompt = close_check(window, cx).expect("Beta.list is still unsaved");
    assert!(prompt.contains("Beta.list"), "{prompt}");
    assert!(!prompt.contains("Alpha.list"), "{prompt}");

    // Edit A (rev 2) and save B (rev 1): only doc_b cleans; doc_a stays dirty at rev 2.
    edit(&mut stack_a, "a2", cx);
    save(&mut stack_b, cx);
    assert!(!dirty(&doc_b, cx));
    assert!(stack_b.is_saved());
    assert_eq!(revision(&doc_b, cx), 1);
    assert!(dirty(&doc_a, cx));
    assert!(!stack_a.is_saved());
    assert_eq!(revision(&doc_a, cx), 2);
    assert!(edited(window, cx));
    let prompt = close_check(window, cx).expect("Alpha.list is still unsaved");
    assert!(prompt.contains("Alpha.list"), "{prompt}");
    assert!(!prompt.contains("Beta.list"), "{prompt}");

    // Save A: both are clean and window closes with no prompt.
    save(&mut stack_a, cx);
    assert!(!dirty(&doc_a, cx));
    assert!(!dirty(&doc_b, cx));
    assert!(!edited(window, cx));
    request_close(window, cx);
    assert!(!cx.has_pending_prompt());
    assert!(!window_open(window, cx));
}

// ---- Second review regressions -------------------------------------------------------------

fn assert_send_sync<T: Send + Sync>() {}

/// A document in `window` that saves by returning `Saved`.
fn plain(
    window: WindowHandle<Shell>,
    name: &str,
    title: &str,
    cx: &mut TestAppContext,
) -> TrackedDocument {
    let extension = cx.update(|app| Extension::new(app, name).unwrap());
    let title = title.to_owned();
    AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            extension.track_document(window, app, title, |_, _| Task::ready(SaveResult::Saved))
        })
        .unwrap()
}

#[test]
fn the_tracked_document_handle_is_send_and_sync() {
    assert_send_sync::<TrackedDocument>();
}

#[gpui::test]
fn a_standalone_document_clears_its_unsaved_state_only_with_its_own_token(cx: &mut TestAppContext) {
    setup(cx);
    let window = open_window(cx);
    let document = plain(window, "notes", TITLE, cx);

    let first = cx.update(|app| document.set_dirty(app));
    assert!(dirty(&document, cx));
    assert!(edited(window, cx));
    cx.update(|app| document.set_clean(app, first));
    assert!(!dirty(&document, cx));
    let after_save = revision(&document, cx);

    // The next edit never reuses the number of the save that just cleaned.
    let second = cx.update(|app| document.set_dirty(app));
    assert!(revision(&document, cx) > after_save);
    assert!(dirty(&document, cx));
    // The old save's token cannot clean the new edit.
    cx.update(|app| document.set_clean(app, first));
    assert!(dirty(&document, cx), "a token of an older edit cleaned it");
    assert!(edited(window, cx));
    assert!(close_check(window, cx).is_some());

    // An unlinked stack's sync writes nothing to it.
    let (stack, _) = stack();
    sync(&stack, cx);
    assert!(dirty(&document, cx));

    cx.update(|app| document.set_clean(app, second));
    assert!(!dirty(&document, cx));
    assert!(!edited(window, cx));
}

/// How the claim of a linked document ends.
#[derive(Clone, Copy, Debug)]
enum Release {
    Dropped,
    TrackedElsewhere,
}

/// Links A in window one to a stack, then ends the claim by the given way, leaving A registered.
/// `edit_first`: A is dirty (revision 1) when it is released, else clean.
fn release(
    how: Release,
    edit_first: bool,
    cx: &mut TestAppContext,
) -> (
    WindowHandle<Shell>,
    TrackedDocument,
    DocumentRevisionPair,
    Option<UndoStack<Doc>>,
) {
    let window = open_window(cx);
    let other = open_window(cx);
    let a = plain(window, &format!("notes-{}", how as u8), TITLE, cx);
    let b = plain(other, &format!("other-{}", how as u8), "Other.list", cx);
    // A token issued before the link, while A is standalone.
    let before = cx.update(|app| a.set_dirty(app));
    let (mut stack, _) = stack();
    stack.track(a.clone());
    sync(&stack, cx);
    assert!(!dirty(&a, cx));
    // And one handed out during the claim (refused).
    let during = cx.update(|app| a.set_dirty(app));
    if edit_first {
        edit(&mut stack, "x", cx);
        assert!(dirty(&a, cx));
    }
    let kept = match how {
        Release::Dropped => {
            drop(stack);
            None
        }
        Release::TrackedElsewhere => {
            stack.track(b);
            sync(&stack, cx);
            Some(stack)
        }
    };
    (window, a, (before, during), kept)
}

type DocumentRevisionPair = (yard_shell::DocumentRevision, yard_shell::DocumentRevision);

#[gpui::test]
fn a_released_document_keeps_its_last_unsaved_state_and_works_standalone_again(
    cx: &mut TestAppContext,
) {
    setup(cx);
    for how in [Release::Dropped, Release::TrackedElsewhere] {
        let (window, a, (before, during), _kept) = release(how, true, cx);
        let at_release = revision(&a, cx);
        assert!(dirty(&a, cx), "{how:?}: the last unsaved state is kept");
        assert!(edited(window, cx), "{how:?}");

        // Tokens from before or during the claim do not clean it.
        cx.update(|app| {
            a.set_clean(app, before);
            a.set_clean(app, during);
        });
        assert!(dirty(&a, cx), "{how:?}: an old token cleaned it");
        assert!(edited(window, cx), "{how:?}");
        assert_eq!(revision(&a, cx), at_release, "{how:?}");

        // Its own writers work again.
        let token = cx.update(|app| a.set_dirty(app));
        assert!(dirty(&a, cx), "{how:?}");
        cx.update(|app| a.set_clean(app, token));
        assert!(
            !dirty(&a, cx),
            "{how:?}: a standalone save did not clean it"
        );
        assert!(!edited(window, cx), "{how:?}");
        let again = cx.update(|app| a.set_dirty(app));
        assert!(dirty(&a, cx), "{how:?}");
        assert!(edited(window, cx), "{how:?}");
        cx.update(|app| a.set_clean(app, again));
    }
}

#[gpui::test]
fn a_released_documents_window_closes_after_a_standalone_save_all(cx: &mut TestAppContext) {
    setup(cx);
    for how in [Release::Dropped, Release::TrackedElsewhere] {
        let (window, a, _, _kept) = release(how, true, cx);
        assert!(close_check(window, cx).is_some(), "{how:?}");
        request_close(window, cx);
        assert!(cx.has_pending_prompt(), "{how:?}");
        cx.simulate_prompt_answer("Save All");
        cx.run_until_parked();
        assert!(
            !window_open(window, cx),
            "{how:?}: Save All left the window open"
        );
        drop(a);
    }
}

#[gpui::test]
fn a_released_clean_document_is_marked_correctly_after_its_next_edit(cx: &mut TestAppContext) {
    setup(cx);
    for how in [Release::Dropped, Release::TrackedElsewhere] {
        let (window, a, _, _kept) = release(how, false, cx);
        assert!(!dirty(&a, cx), "{how:?}");
        assert!(!edited(window, cx), "{how:?}");
        let token = cx.update(|app| a.set_dirty(app));
        assert!(dirty(&a, cx), "{how:?}");
        assert!(edited(window, cx), "{how:?}: the window is not marked");
        assert!(
            close_check(window, cx).is_some(),
            "{how:?}: close without a prompt"
        );
        cx.update(|app| a.set_clean(app, token));
        assert!(!edited(window, cx), "{how:?}");
    }
}

#[gpui::test]
fn a_former_owner_cannot_release_or_write_the_successors_claim(cx: &mut TestAppContext) {
    setup(cx);
    for how in [Release::Dropped, Release::TrackedElsewhere] {
        let window = open_window(cx);
        let other = open_window(cx);
        let a = plain(window, &format!("notes-{}", how as u8), TITLE, cx);
        let b = plain(other, &format!("other-{}", how as u8), "Other.list", cx);

        let (mut former, _) = stack();
        former.track(a.clone());
        edit(&mut former, "f", cx);
        assert!(dirty(&a, cx));
        let (mut successor, _) = stack();
        successor.track(a.clone());
        sync(&successor, cx);
        assert!(!dirty(&a, cx), "{how:?}: the successor owns it now");

        // The former owner writes nothing.
        edit(&mut former, "g", cx);
        sync(&former, cx);
        assert!(!dirty(&a, cx), "{how:?}: a former owner wrote");
        assert_eq!(revision(&a, cx), 0, "{how:?}");

        // Ending the former binding does not release the successor's claim.
        match how {
            Release::Dropped => drop(former),
            Release::TrackedElsewhere => {
                former.track(b.clone());
                sync(&former, cx);
                assert_eq!(revision(&b, cx), former.revision());
            }
        }
        let refused = cx.update(|app| a.set_dirty(app));
        assert!(
            !dirty(&a, cx),
            "{how:?}: the successor's claim was released"
        );
        cx.update(|app| a.set_clean(app, refused));
        edit(&mut successor, "s", cx);
        assert!(dirty(&a, cx), "{how:?}");
        assert_eq!(revision(&a, cx), 1, "{how:?}");
        cx.update(|app| a.set_clean(app, refused));
        assert!(
            dirty(&a, cx),
            "{how:?}: the standalone token cleaned a stack-owned one"
        );
        save(&mut successor, cx);
        assert!(!dirty(&a, cx), "{how:?}");
    }
}

/// A close guard on `extension` that records its calls in `events` and answers with `decision`.
fn recording_guard(
    extension: &Extension,
    events: &Rc<RefCell<Vec<&'static str>>>,
    decision: impl Fn() -> CloseDecision + 'static,
    cx: &mut TestAppContext,
) {
    let events = events.clone();
    cx.update(|app| {
        extension.on_close_request(app, move |_, _, _| {
            events.borrow_mut().push("guard");
            decision()
        });
    });
}

#[gpui::test]
fn a_mixed_window_save_all_cleans_the_standalone_document_and_not_the_linked_one(
    cx: &mut TestAppContext,
) {
    setup(cx);
    let (linked_ext, plain_ext, guard_ext) = cx.update(|app| {
        (
            Extension::new(app, "linked").unwrap(),
            Extension::new(app, "plain").unwrap(),
            Extension::new(app, "zguard").unwrap(),
        )
    });
    let events: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    recording_guard(&guard_ext, &events, || CloseDecision::Cancel, cx);
    let window = open_window(cx);

    let (raw, _) = stack();
    let shared = Rc::new(RefCell::new(raw));
    let record = Rc::new(Cell::new(false));
    let (stack_cb, record_cb, events_l) = (shared.clone(), record.clone(), events.clone());
    let linked_doc = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            linked_ext.track_document(window, app, "Linked.list", move |_, cx| {
                events_l.borrow_mut().push("save-linked");
                if !record_cb.get() {
                    return Task::ready(SaveResult::Saved);
                }
                let token = stack_cb.borrow_mut().begin_save();
                let done = stack_cb.clone();
                cx.spawn(async move |cx| {
                    done.borrow_mut().saved(token);
                    cx.update(|app| done.borrow().sync(app));
                    SaveResult::Saved
                })
            })
        })
        .unwrap();
    let events_p = events.clone();
    let plain_doc = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            plain_ext.track_document(window, app, "Plain.list", move |_, _| {
                events_p.borrow_mut().push("save-plain");
                Task::ready(SaveResult::Saved)
            })
        })
        .unwrap();
    shared.borrow_mut().track(linked_doc.clone());
    add(&mut shared.borrow_mut(), "add-item", "a");
    sync(&shared.borrow(), cx);
    let _ = cx.update(|app| plain_doc.set_dirty(app));

    // Pass 1: the linked callback saves nothing through the stack.
    request_close(window, cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Save All");
    cx.run_until_parked();
    assert!(window_open(window, cx));
    assert!(
        !dirty(&plain_doc, cx),
        "the standalone document is auto-cleaned"
    );
    assert!(
        dirty(&linked_doc, cx),
        "the linked document is never auto-cleaned"
    );
    assert!(edited(window, cx));
    assert!(!events.borrow().contains(&"guard"), "{:?}", events.borrow());
    events.borrow_mut().clear();
    let _ = cx.update(|app| plain_doc.set_dirty(app));

    // Pass 2: the linked callback saves through the stack; the guard then refuses.
    record.set(true);
    request_close(window, cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Save All");
    cx.run_until_parked();
    let log = events.borrow().clone();
    assert_eq!(log.last(), Some(&"guard"), "{log:?}");
    assert_eq!(log.iter().filter(|e| **e == "guard").count(), 1, "{log:?}");
    assert!(
        log.contains(&"save-linked") && log.contains(&"save-plain"),
        "{log:?}"
    );
    assert!(window_open(window, cx), "the guard refused");
    assert!(!dirty(&linked_doc, cx));
    assert!(!dirty(&plain_doc, cx));
    assert!(shared.borrow().is_saved());
    assert!(!edited(window, cx));
}

#[gpui::test]
fn discard_all_does_not_close_when_the_document_changes_owner_at_the_same_revision(
    cx: &mut TestAppContext,
) {
    setup(cx);
    let (notes, guard_ext) = cx.update(|app| {
        (
            Extension::new(app, "notes").unwrap(),
            Extension::new(app, "zguard").unwrap(),
        )
    });
    let (tx, rx) = oneshot::channel::<bool>();
    let pending = Rc::new(RefCell::new(Some(rx)));
    cx.update(|app| {
        guard_ext.on_close_request(app, move |_, _, cx| match pending.borrow_mut().take() {
            Some(rx) => CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false))),
            None => CloseDecision::Allow,
        });
    });
    let window = open_window(cx);
    let a = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            notes.track_document(window, app, TITLE, |_, _| {
                panic!("Discard All must not save")
            })
        })
        .unwrap();
    let (mut first, _) = stack();
    first.track(a.clone());
    edit(&mut first, "one", cx);
    assert_eq!(revision(&a, cx), 1);

    request_close(window, cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Discard All");
    cx.run_until_parked();
    assert!(window_open(window, cx), "paused at the guard");

    // A different stack takes the document, dirty at the same revision number.
    drop(first);
    let (mut second, _) = stack();
    second.track(a.clone());
    edit(&mut second, "two", cx);
    assert_eq!(revision(&a, cx), 1);
    assert!(dirty(&a, cx));

    tx.send(true).unwrap();
    cx.run_until_parked();
    assert!(
        window_open(window, cx),
        "the discarded edit is not the current one"
    );
    assert!(dirty(&a, cx));
    assert!(edited(window, cx));
}

#[gpui::test]
fn a_suspended_standalone_save_all_cannot_clean_an_edit_made_after_a_link(cx: &mut TestAppContext) {
    setup(cx);
    let notes = cx.update(|app| Extension::new(app, "notes").unwrap());
    let window = open_window(cx);
    let pending: Rc<RefCell<Option<oneshot::Sender<SaveResult>>>> = Rc::default();
    let pending_cb = pending.clone();
    let a = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            notes.track_document(window, app, TITLE, move |_, cx| {
                let (tx, rx) = oneshot::channel();
                *pending_cb.borrow_mut() = Some(tx);
                cx.spawn(async move |_| rx.await.unwrap_or(SaveResult::Failed))
            })
        })
        .unwrap();
    let _ = cx.update(|app| a.set_dirty(app));
    request_close(window, cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Save All");
    cx.run_until_parked();
    assert!(pending.borrow().is_some());

    let (mut stack, _) = stack();
    stack.track(a.clone());
    edit(&mut stack, "linked", cx);
    assert!(dirty(&a, cx));

    pending
        .borrow_mut()
        .take()
        .unwrap()
        .send(SaveResult::Saved)
        .unwrap();
    cx.run_until_parked();
    assert!(
        dirty(&a, cx),
        "a late standalone save cleaned a linked edit"
    );
    assert!(edited(window, cx));
    assert!(window_open(window, cx));
    assert!(!stack.is_saved());
}
