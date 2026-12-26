//! Acceptance tests for #81 part B: close guards that see revision changes.

use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, PromptLevel, TestAppContext, VisualTestContext, WindowHandle, WindowId,
    WindowOptions, px, size,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};
use tracing::Level;
use yard_shell::{
    CloseDecision, CloseIntent, CloseOutcome, Extension, Prompt, Quit, Shell, bind_default_keys,
    handle_quit, new_shell,
};
use yard_test::{Trace, TraceGroup, capture_logs};

yard_test::install_before_main!();

fn setup_shell(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        handle_quit(cx);
    });
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let window = {
        let __yard_open = cx.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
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
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    window
}

fn activate(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
}

fn request_close(window: WindowHandle<Shell>, cx: &TestAppContext) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert!(
        !visual.simulate_close(),
        "the shell handles closing itself rather than letting the platform close directly"
    );
    visual.run_until_parked();
}

fn dispatch_quit(cx: &TestAppContext) {
    cx.update(|cx| cx.dispatch_action(&Quit));
    cx.run_until_parked();
}

fn discard_prompt() -> Prompt {
    Prompt::new(
        PromptLevel::Warning,
        "Discard unsaved draft?",
        &["Keep Draft", "Discard"],
    )
}

fn quit_groups(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "app-quit")
        .collect()
}

fn quit_committed(trace: &Trace, group: &TraceGroup) -> bool {
    trace
        .lines_in(group)
        .iter()
        .any(|line| line.level == Level::DEBUG && line.message == "quitting")
}

fn quit_cancelled(trace: &Trace, group: &TraceGroup) -> bool {
    trace
        .lines_in(group)
        .iter()
        .any(|line| line.level == Level::INFO && line.message == "cancelled")
}

fn quit_info(trace: &Trace, group: &TraceGroup, message: &str) -> bool {
    trace
        .lines_in(group)
        .iter()
        .any(|line| line.level == Level::INFO && line.message.contains(message))
}

fn window_id(window: WindowHandle<Shell>) -> WindowId {
    AnyWindowHandle::from(window).window_id()
}

// 1a. A guard registered with `on_close_request` (without a revision) behaves
// exactly as today: once it allows a window, it is not asked again in that pass
// even if that window's state changes while another window's prompt is open.
#[gpui::test]
fn guard_without_revision_behaves_as_today_when_state_changes_during_quit(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let first = open_window(cx);
        let second = open_window(cx);
        let first_id = window_id(first);
        let second_id = window_id(second);
        activate(first, cx);
        assert_eq!(
            cx.read(|cx| cx.active_window()),
            Some(AnyWindowHandle::from(first))
        );

        let dirty = Rc::new(RefCell::new(BTreeMap::from([
            (first_id, false),
            (second_id, true),
        ])));
        let calls: Rc<RefCell<Vec<(WindowId, CloseIntent)>>> = Rc::new(RefCell::new(Vec::new()));

        let dirty_in_guard = dirty.clone();
        let calls_in_guard = calls.clone();
        cx.update(move |cx| {
            let ext = Extension::new(cx, "plain").unwrap();
            ext.on_close_request(cx, move |intent, window, _| {
                let id = window.window_handle().window_id();
                calls_in_guard.borrow_mut().push((id, intent));
                if dirty_in_guard.borrow().get(&id).copied().unwrap_or(false) {
                    CloseDecision::prompt(discard_prompt(), |answer, _, _| match answer {
                        Some(1) => CloseOutcome::Allow,
                        _ => CloseOutcome::Cancel,
                    })
                } else {
                    CloseDecision::Allow
                }
            });
        });

        dispatch_quit(cx);
        assert!(cx.has_pending_prompt());
        assert_eq!(
            *calls.borrow(),
            vec![
                (first_id, CloseIntent::Quit),
                (second_id, CloseIntent::Quit),
            ]
        );

        // Mutate A's state while B's prompt is open.
        dirty.borrow_mut().insert(first_id, true);

        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert_eq!(
            *calls.borrow(),
            vec![
                (first_id, CloseIntent::Quit),
                (second_id, CloseIntent::Quit),
            ],
            "a guard without a revision must not be asked again after it allowed"
        );
        let quits = quit_groups(trace);
        assert_eq!(quits.len(), 1);
        assert!(quit_committed(trace, &quits[0]));
        assert!(!quit_cancelled(trace, &quits[0]));
        trace.assert_no_errors();
    });
}

// 1b. When a window has both a plain guard (no revision) and a revision guard,
// only the revision guard is asked again when its revision changes.
#[gpui::test]
fn guard_without_revision_is_not_reasked_when_another_extensions_revision_changes(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        setup_shell(cx);
        let first = open_window(cx);
        let second = open_window(cx);
        let first_id = window_id(first);
        let second_id = window_id(second);
        activate(first, cx);
        assert_eq!(
            cx.read(|cx| cx.active_window()),
            Some(AnyWindowHandle::from(first))
        );

        let plain_calls: Rc<RefCell<Vec<WindowId>>> = Rc::new(RefCell::new(Vec::new()));
        let rev_calls: Rc<RefCell<Vec<WindowId>>> = Rc::new(RefCell::new(Vec::new()));
        let revisions = Rc::new(RefCell::new(BTreeMap::from([
            (first_id, 0u64),
            (second_id, 1u64),
        ])));

        let plain_calls_in_guard = plain_calls.clone();
        let rev_calls_in_guard = rev_calls.clone();
        let rev_reader = revisions.clone();
        let rev_in_guard = revisions.clone();
        cx.update(move |cx| {
            let plain = Extension::new(cx, "plain").unwrap();
            plain.on_close_request(cx, move |_, window, _| {
                plain_calls_in_guard
                    .borrow_mut()
                    .push(window.window_handle().window_id());
                CloseDecision::Allow
            });

            let drafts = Extension::new(cx, "drafts").unwrap();
            drafts.on_close_request_with_revision(
                cx,
                move |window, _| {
                    rev_reader
                        .borrow()
                        .get(&window.window_handle().window_id())
                        .copied()
                        .unwrap_or(0)
                },
                move |_, window, _| {
                    let id = window.window_handle().window_id();
                    rev_calls_in_guard.borrow_mut().push(id);
                    if rev_in_guard.borrow().get(&id).copied().unwrap_or(0) > 0 {
                        CloseDecision::prompt(discard_prompt(), |answer, _, _| match answer {
                            Some(1) => CloseOutcome::Allow,
                            _ => CloseOutcome::Cancel,
                        })
                    } else {
                        CloseDecision::Allow
                    }
                },
            );
        });

        dispatch_quit(cx);
        assert!(cx.has_pending_prompt());
        assert_eq!(*plain_calls.borrow(), vec![first_id, second_id]);
        assert_eq!(*rev_calls.borrow(), vec![first_id, second_id]);

        // Change A's revision for `drafts` while B's prompt is open.
        revisions.borrow_mut().insert(first_id, 1);

        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "drafts must ask window A again");
        assert_eq!(
            *plain_calls.borrow(),
            vec![first_id, second_id],
            "plain guard without a revision must not be asked again"
        );
        assert_eq!(*rev_calls.borrow(), vec![first_id, second_id, first_id]);

        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert_eq!(*plain_calls.borrow(), vec![first_id, second_id]);
        let quits = quit_groups(trace);
        assert_eq!(quits.len(), 1);
        assert!(quit_committed(trace, &quits[0]));
        trace.assert_no_errors();
    });
}

// 2a. Quit with windows A and B: A allows, A's revision changes while B's prompt
// is open, B allows: A is asked again (B is not); quit happens only after A's
// new answer allows.
#[gpui::test]
fn quit_asks_allowed_window_again_when_revision_changes_during_other_prompt(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        setup_shell(cx);
        let first = open_window(cx);
        let second = open_window(cx);
        let first_id = window_id(first);
        let second_id = window_id(second);
        activate(first, cx);
        assert_eq!(
            cx.read(|cx| cx.active_window()),
            Some(AnyWindowHandle::from(first))
        );

        let revisions = Rc::new(RefCell::new(BTreeMap::from([
            (first_id, 0u64),
            (second_id, 1u64),
        ])));
        let calls: Rc<RefCell<Vec<(WindowId, CloseIntent)>>> = Rc::new(RefCell::new(Vec::new()));

        let rev_reader = revisions.clone();
        let rev_in_guard = revisions.clone();
        let calls_in_guard = calls.clone();
        cx.update(move |cx| {
            let ext = Extension::new(cx, "drafts").unwrap();
            ext.on_close_request_with_revision(
                cx,
                move |window, _| {
                    rev_reader
                        .borrow()
                        .get(&window.window_handle().window_id())
                        .copied()
                        .unwrap_or(0)
                },
                move |intent, window, _| {
                    let id = window.window_handle().window_id();
                    calls_in_guard.borrow_mut().push((id, intent));
                    if rev_in_guard.borrow().get(&id).copied().unwrap_or(0) > 0 {
                        CloseDecision::prompt(discard_prompt(), |answer, _, _| match answer {
                            Some(1) => CloseOutcome::Allow,
                            _ => CloseOutcome::Cancel,
                        })
                    } else {
                        CloseDecision::Allow
                    }
                },
            );
        });

        dispatch_quit(cx);
        assert!(cx.has_pending_prompt());
        assert_eq!(
            *calls.borrow(),
            vec![
                (first_id, CloseIntent::Quit),
                (second_id, CloseIntent::Quit),
            ]
        );
        let quits = quit_groups(trace);
        assert_eq!(quits.len(), 1);
        assert!(!quit_committed(trace, &quits[0]));

        // A's work changes while B's prompt is open.
        revisions.borrow_mut().insert(first_id, 1);

        // B allows: quit must NOT happen yet; A must be asked again, and B must not.
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(
            cx.has_pending_prompt(),
            "A must be prompted after its revision changed while B's prompt was open"
        );
        assert_eq!(
            *calls.borrow(),
            vec![
                (first_id, CloseIntent::Quit),
                (second_id, CloseIntent::Quit),
                (first_id, CloseIntent::Quit),
            ]
        );
        assert!(
            !quit_committed(trace, &quits[0]),
            "quit must wait for A's new answer"
        );
        assert!(!quit_cancelled(trace, &quits[0]));

        // A's new answer allows: now quit commits without re-asking B.
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert_eq!(
            *calls.borrow(),
            vec![
                (first_id, CloseIntent::Quit),
                (second_id, CloseIntent::Quit),
                (first_id, CloseIntent::Quit),
            ]
        );
        assert!(quit_committed(trace, &quits[0]));
        assert!(!quit_cancelled(trace, &quits[0]));
        trace.assert_no_errors();
    });
}

// 2b. When a re-asked window cancels, the entire quit cancels, all windows stay
// open, and a later quit runs normally.
#[gpui::test]
fn quit_cancels_when_reasked_window_cancels_and_allows_later_quit(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let first = open_window(cx);
        let second = open_window(cx);
        let first_id = window_id(first);
        let second_id = window_id(second);
        activate(first, cx);
        assert_eq!(
            cx.read(|cx| cx.active_window()),
            Some(AnyWindowHandle::from(first))
        );

        let revisions = Rc::new(RefCell::new(BTreeMap::from([
            (first_id, 0u64),
            (second_id, 1u64),
        ])));
        let rev_reader = revisions.clone();
        let rev_in_guard = revisions.clone();
        cx.update(move |cx| {
            let ext = Extension::new(cx, "drafts").unwrap();
            ext.on_close_request_with_revision(
                cx,
                move |window, _| {
                    rev_reader
                        .borrow()
                        .get(&window.window_handle().window_id())
                        .copied()
                        .unwrap_or(0)
                },
                move |_, window, _| {
                    let id = window.window_handle().window_id();
                    if rev_in_guard.borrow().get(&id).copied().unwrap_or(0) > 0 {
                        CloseDecision::prompt(discard_prompt(), |answer, _, _| match answer {
                            Some(1) => CloseOutcome::Allow,
                            _ => CloseOutcome::Cancel,
                        })
                    } else {
                        CloseDecision::Allow
                    }
                },
            );
        });

        dispatch_quit(cx);
        assert!(cx.has_pending_prompt());
        revisions.borrow_mut().insert(first_id, 1);

        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());

        cx.simulate_prompt_answer("Keep Draft");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert_eq!(cx.read(|cx| cx.windows().len()), 2);
        let quits = quit_groups(trace);
        assert_eq!(quits.len(), 1);
        assert!(quit_cancelled(trace, &quits[0]));
        assert!(!quit_committed(trace, &quits[0]));

        // A later quit is not blocked and succeeds when both windows discard.
        dispatch_quit(cx);
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());

        let quits = quit_groups(trace);
        assert_eq!(quits.len(), 2);
        assert!(!quit_info(trace, &quits[1], "already in progress"));
        assert!(quit_committed(trace, &quits[1]));
        trace.assert_no_errors();
    });
}

// 2c. An unchanged window is not asked again after it answered Discard, even
// though its draft is still there and another window triggers another round.
#[gpui::test]
fn quit_does_not_ask_unchanged_window_again_after_discard_even_with_draft(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let first = open_window(cx);
        let second = open_window(cx);
        let first_id = window_id(first);
        let second_id = window_id(second);
        activate(first, cx);
        assert_eq!(
            cx.read(|cx| cx.active_window()),
            Some(AnyWindowHandle::from(first))
        );

        // Both windows keep their drafts even after Discard (revision stays > 0).
        let revisions = Rc::new(RefCell::new(BTreeMap::from([
            (first_id, 1u64),
            (second_id, 1u64),
        ])));
        let calls: Rc<RefCell<Vec<WindowId>>> = Rc::new(RefCell::new(Vec::new()));

        let rev_reader = revisions.clone();
        let rev_in_guard = revisions.clone();
        let calls_in_guard = calls.clone();
        cx.update(move |cx| {
            let ext = Extension::new(cx, "drafts").unwrap();
            ext.on_close_request_with_revision(
                cx,
                move |window, _| {
                    rev_reader
                        .borrow()
                        .get(&window.window_handle().window_id())
                        .copied()
                        .unwrap_or(0)
                },
                move |_, window, _| {
                    let id = window.window_handle().window_id();
                    calls_in_guard.borrow_mut().push(id);
                    if rev_in_guard.borrow().get(&id).copied().unwrap_or(0) > 0 {
                        CloseDecision::prompt(discard_prompt(), |answer, _, _| match answer {
                            Some(1) => CloseOutcome::Allow,
                            _ => CloseOutcome::Cancel,
                        })
                    } else {
                        CloseDecision::Allow
                    }
                },
            );
        });

        // A prompts first (active).
        dispatch_quit(cx);
        assert!(cx.has_pending_prompt());
        assert_eq!(*calls.borrow(), vec![first_id]);

        // A answers Discard; its draft remains at rev 1. B prompts next.
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        assert_eq!(*calls.borrow(), vec![first_id, second_id]);

        // B answers Discard; neither A nor B is asked twice despite their drafts still existing.
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert_eq!(
            *calls.borrow(),
            vec![first_id, second_id],
            "unchanged windows must not be asked again after Discard"
        );
        let quits = quit_groups(trace);
        assert_eq!(quits.len(), 1);
        assert!(quit_committed(trace, &quits[0]));

        // Now force another round via B changing during its own prompt while A
        // stays unchanged at rev 1 (draft still present): A must still not be asked again.
        calls.borrow_mut().clear();
        activate(first, cx);
        dispatch_quit(cx);
        assert!(cx.has_pending_prompt());
        assert_eq!(*calls.borrow(), vec![first_id]);

        // A discards (rev 1 unchanged). B prompts next.
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        assert_eq!(*calls.borrow(), vec![first_id, second_id]);

        // B's revision changes during its own prompt so another round runs.
        revisions.borrow_mut().insert(second_id, 2);
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());

        assert_eq!(
            *calls.borrow(),
            vec![first_id, second_id, second_id],
            "unchanged window A must not be asked again even across revalidation rounds"
        );
        let quits = quit_groups(trace);
        assert_eq!(quits.len(), 2);
        assert!(quit_committed(trace, &quits[1]));
        trace.assert_no_errors();
    });
}

// 2d. A window that answered Discard IS asked again if its draft changes further
// (revision advances while already dirty) before quit commits.
#[gpui::test]
fn quit_asks_discarded_window_again_when_its_revision_changes_further(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let first = open_window(cx);
        let second = open_window(cx);
        let first_id = window_id(first);
        let second_id = window_id(second);
        activate(first, cx);
        assert_eq!(
            cx.read(|cx| cx.active_window()),
            Some(AnyWindowHandle::from(first))
        );

        let revisions = Rc::new(RefCell::new(BTreeMap::from([
            (first_id, 1u64),
            (second_id, 1u64),
        ])));
        let calls: Rc<RefCell<Vec<WindowId>>> = Rc::new(RefCell::new(Vec::new()));

        let rev_reader = revisions.clone();
        let calls_in_guard = calls.clone();
        cx.update(move |cx| {
            let ext = Extension::new(cx, "drafts").unwrap();
            ext.on_close_request_with_revision(
                cx,
                move |window, _| {
                    rev_reader
                        .borrow()
                        .get(&window.window_handle().window_id())
                        .copied()
                        .unwrap_or(0)
                },
                move |_, window, _| {
                    calls_in_guard
                        .borrow_mut()
                        .push(window.window_handle().window_id());
                    CloseDecision::prompt(discard_prompt(), |answer, _, _| match answer {
                        Some(1) => CloseOutcome::Allow,
                        _ => CloseOutcome::Cancel,
                    })
                },
            );
        });

        dispatch_quit(cx);
        assert!(cx.has_pending_prompt());
        assert_eq!(*calls.borrow(), vec![first_id]);

        // A discards rev 1; B prompts next.
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        assert_eq!(*calls.borrow(), vec![first_id, second_id]);

        // A's draft is edited further (rev 1 -> 2) while B's prompt is open.
        revisions.borrow_mut().insert(first_id, 2);

        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(
            cx.has_pending_prompt(),
            "A must be asked again after rev 1 -> 2 even though it already discarded rev 1"
        );
        assert_eq!(*calls.borrow(), vec![first_id, second_id, first_id]);
        let quits = quit_groups(trace);
        assert!(!quit_committed(trace, &quits[0]));

        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert!(quit_committed(trace, &quits[0]));
        trace.assert_no_errors();
    });
}

// 3a. A change during A's own prompt (revision read before the prompt) causes A
// to be asked again before quit commits.
#[gpui::test]
fn quit_asks_again_when_revision_changes_during_own_prompt(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let window = open_window(cx);
        let id = window_id(window);

        let rev = Rc::new(Cell::new(1u64));
        let calls = Rc::new(Cell::new(0usize));

        let rev_reader = rev.clone();
        let calls_in_guard = calls.clone();
        cx.update(move |cx| {
            let ext = Extension::new(cx, "drafts").unwrap();
            ext.on_close_request_with_revision(
                cx,
                move |window, _| {
                    assert_eq!(window.window_handle().window_id(), id);
                    rev_reader.get()
                },
                move |_, _, _| {
                    calls_in_guard.set(calls_in_guard.get() + 1);
                    CloseDecision::prompt(discard_prompt(), |answer, _, _| match answer {
                        Some(1) => CloseOutcome::Allow,
                        _ => CloseOutcome::Cancel,
                    })
                },
            );
        });

        dispatch_quit(cx);
        assert!(cx.has_pending_prompt());
        assert_eq!(calls.get(), 1);

        // Revision changes while A's own prompt is open.
        rev.set(2);

        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        let quits = quit_groups(trace);
        assert_eq!(quits.len(), 1);
        assert!(
            !quit_committed(trace, &quits[0]),
            "Discard for rev 1 must not authorize rev 2"
        );
        assert!(cx.has_pending_prompt());
        assert_eq!(calls.get(), 2);

        // Second Discard with rev unchanged at 2 allows quit.
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert_eq!(calls.get(), 2);
        assert!(quit_committed(trace, &quits[0]));
        trace.assert_no_errors();
    });
}

// 3b. A change during a `Wait` task (revision read before Wait) asks the window
// again before quit commits.
#[gpui::test]
fn quit_asks_again_when_revision_changes_during_wait(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let _window = open_window(cx);

        let rev = Rc::new(Cell::new(1u64));
        let calls = Rc::new(Cell::new(0usize));
        let wait_tx: Rc<RefCell<Option<oneshot::Sender<bool>>>> = Rc::new(RefCell::new(None));

        let rev_reader = rev.clone();
        let calls_in_guard = calls.clone();
        let wait_in_guard = wait_tx.clone();
        cx.update(move |cx| {
            let ext = Extension::new(cx, "drafts").unwrap();
            ext.on_close_request_with_revision(
                cx,
                move |_, _| rev_reader.get(),
                move |_, _, cx| {
                    let n = calls_in_guard.get() + 1;
                    calls_in_guard.set(n);
                    if n == 1 {
                        let (tx, rx) = oneshot::channel();
                        *wait_in_guard.borrow_mut() = Some(tx);
                        CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
                    } else {
                        CloseDecision::Allow
                    }
                },
            );
        });

        dispatch_quit(cx);
        assert_eq!(calls.get(), 1);
        let quits = quit_groups(trace);
        assert_eq!(quits.len(), 1);
        assert!(!quit_committed(trace, &quits[0]));

        // Revision advances while the Wait task is still running.
        rev.set(2);
        wait_tx.borrow_mut().take().unwrap().send(true).unwrap();
        cx.run_until_parked();

        assert_eq!(
            calls.get(),
            2,
            "a revision change during Wait must ask the guard again"
        );
        assert!(quit_committed(trace, &quits[0]));
        assert!(!quit_cancelled(trace, &quits[0]));
        trace.assert_no_errors();
    });
}

// 4a. A window closed during the quit pass is skipped even if its revision
// changed while another window's prompt was open.
#[gpui::test]
fn quit_skips_changed_window_closed_before_recheck(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let first = open_window(cx);
        let second = open_window(cx);
        let first_id = window_id(first);
        let second_id = window_id(second);
        activate(first, cx);
        assert_eq!(
            cx.read(|cx| cx.active_window()),
            Some(AnyWindowHandle::from(first))
        );

        let revisions = Rc::new(RefCell::new(BTreeMap::from([
            (first_id, 0u64),
            (second_id, 1u64),
        ])));
        let calls: Rc<RefCell<Vec<WindowId>>> = Rc::new(RefCell::new(Vec::new()));

        let rev_reader = revisions.clone();
        let rev_in_guard = revisions.clone();
        let calls_in_guard = calls.clone();
        cx.update(move |cx| {
            let ext = Extension::new(cx, "drafts").unwrap();
            ext.on_close_request_with_revision(
                cx,
                move |window, _| {
                    rev_reader
                        .borrow()
                        .get(&window.window_handle().window_id())
                        .copied()
                        .unwrap_or(0)
                },
                move |_, window, _| {
                    let id = window.window_handle().window_id();
                    calls_in_guard.borrow_mut().push(id);
                    if rev_in_guard.borrow().get(&id).copied().unwrap_or(0) > 0 {
                        CloseDecision::prompt(discard_prompt(), |answer, _, _| match answer {
                            Some(1) => CloseOutcome::Allow,
                            _ => CloseOutcome::Cancel,
                        })
                    } else {
                        CloseDecision::Allow
                    }
                },
            );
        });

        dispatch_quit(cx);
        assert!(cx.has_pending_prompt());
        assert_eq!(*calls.borrow(), vec![first_id, second_id]);

        // A changes revision, then closes before B answers.
        revisions.borrow_mut().insert(first_id, 1);
        first
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();

        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert_eq!(
            *calls.borrow(),
            vec![first_id, second_id],
            "a window closed during the pass must be skipped, not asked again"
        );
        let quits = quit_groups(trace);
        assert_eq!(quits.len(), 1);
        assert!(quit_committed(trace, &quits[0]));
        assert!(!quit_cancelled(trace, &quits[0]));
        trace.assert_no_errors();
    });
}

// 4b. A window closed while its re-check prompt is open is skipped and quit commits.
#[gpui::test]
fn quit_skips_window_closed_during_recheck_prompt(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let first = open_window(cx);
        let second = open_window(cx);
        let first_id = window_id(first);
        let second_id = window_id(second);
        activate(first, cx);
        assert_eq!(
            cx.read(|cx| cx.active_window()),
            Some(AnyWindowHandle::from(first))
        );

        let revisions = Rc::new(RefCell::new(BTreeMap::from([
            (first_id, 0u64),
            (second_id, 1u64),
        ])));
        let rev_reader = revisions.clone();
        let rev_in_guard = revisions.clone();
        cx.update(move |cx| {
            let ext = Extension::new(cx, "drafts").unwrap();
            ext.on_close_request_with_revision(
                cx,
                move |window, _| {
                    rev_reader
                        .borrow()
                        .get(&window.window_handle().window_id())
                        .copied()
                        .unwrap_or(0)
                },
                move |_, window, _| {
                    let id = window.window_handle().window_id();
                    if rev_in_guard.borrow().get(&id).copied().unwrap_or(0) > 0 {
                        CloseDecision::prompt(discard_prompt(), |answer, _, _| match answer {
                            Some(1) => CloseOutcome::Allow,
                            _ => CloseOutcome::Cancel,
                        })
                    } else {
                        CloseDecision::Allow
                    }
                },
            );
        });

        dispatch_quit(cx);
        assert!(cx.has_pending_prompt());
        revisions.borrow_mut().insert(first_id, 1);

        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "re-check prompt must open on A");

        // Close A while its re-check prompt is open.
        first
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();

        let quits = quit_groups(trace);
        assert_eq!(quits.len(), 1);
        assert!(
            quit_committed(trace, &quits[0]),
            "removing A during its re-check prompt must skip it and finish quitting"
        );
        assert!(!quit_cancelled(trace, &quits[0]));

        // Drain GPUI's simulated prompt before teardown.
        if cx.has_pending_prompt() {
            cx.simulate_prompt_answer("Keep Draft");
            cx.run_until_parked();
        }
        trace.assert_no_errors();
    });
}

// 4c. The 8-round limit cancels the quit with `info` `windows keep changing`,
// leaves windows open, and clears in-progress state so a later quit runs.
#[gpui::test]
fn quit_round_limit_cancels_with_windows_keep_changing_and_allows_later_quit(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        const CAP: usize = 50;

        setup_shell(cx);
        let first = open_window(cx);
        let second = open_window(cx);
        let first_id = window_id(first);
        let second_id = window_id(second);
        activate(first, cx);
        assert_eq!(
            cx.read(|cx| cx.active_window()),
            Some(AnyWindowHandle::from(first))
        );

        let revisions = Rc::new(RefCell::new(BTreeMap::from([
            (first_id, 0u64),
            (second_id, 0u64),
        ])));
        let keep_changing = Rc::new(Cell::new(true));
        let calls = Rc::new(Cell::new(0usize));

        let rev_reader = revisions.clone();
        let rev_in_guard = revisions.clone();
        let keep_changing_in_guard = keep_changing.clone();
        let calls_in_guard = calls.clone();
        cx.update(move |cx| {
            let ext = Extension::new(cx, "drafts").unwrap();
            ext.on_close_request_with_revision(
                cx,
                move |window, _| {
                    rev_reader
                        .borrow()
                        .get(&window.window_handle().window_id())
                        .copied()
                        .unwrap_or(0)
                },
                move |intent, window, cx| {
                    let id = window.window_handle().window_id();
                    if intent == CloseIntent::Quit {
                        let count = calls_in_guard.get() + 1;
                        calls_in_guard.set(count);
                        let other = if id == first_id { second_id } else { first_id };
                        let rev_in_task = rev_in_guard.clone();
                        let keep = keep_changing_in_guard.clone();
                        return CloseDecision::Wait(cx.spawn(async move |_| {
                            if keep.get() && count <= CAP {
                                let mut map = rev_in_task.borrow_mut();
                                let entry = map.entry(other).or_insert(0);
                                *entry += 1;
                            }
                            true
                        }));
                    }
                    CloseDecision::Allow
                },
            );
        });

        dispatch_quit(cx);
        let quits = quit_groups(trace);
        assert_eq!(quits.len(), 1);
        assert!(
            quit_info(trace, &quits[0], "windows keep changing"),
            "exceeding 8 rounds of revision changes must log INFO `windows keep changing`: {:#?}",
            trace.lines_in(&quits[0])
        );
        assert!(
            quit_cancelled(trace, &quits[0]),
            "exceeding 8 rounds must log `cancelled`: {:#?}",
            trace.lines_in(&quits[0])
        );
        assert!(
            !quit_committed(trace, &quits[0]),
            "exceeding 8 rounds must not quit: {:#?}",
            trace.lines_in(&quits[0])
        );
        assert!(
            calls.get() >= 3 && calls.get() <= 16,
            "guard must stop at the 8-round bound, was called {} times",
            calls.get()
        );
        assert_eq!(cx.read(|cx| cx.windows().len()), 2);

        // Once revisions stop changing, a later quit runs and commits.
        keep_changing.set(false);
        dispatch_quit(cx);
        let quits = quit_groups(trace);
        assert_eq!(quits.len(), 2);
        assert!(!quit_info(trace, &quits[1], "already in progress"));
        assert!(quit_committed(trace, &quits[1]));
        assert!(!quit_cancelled(trace, &quits[1]));
        trace.assert_no_errors();
    });
}

// 5a. Closing a single window: a revision change during its prompt asks again,
// and closing completes only once the new answer allows an unchanged revision.
#[gpui::test]
fn close_window_asks_again_when_revision_changes_during_prompt(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let window = open_window(cx);

        let rev = Rc::new(Cell::new(1u64));
        let calls = Rc::new(Cell::new(0usize));

        let rev_reader = rev.clone();
        let calls_in_guard = calls.clone();
        cx.update(move |cx| {
            let ext = Extension::new(cx, "drafts").unwrap();
            ext.on_close_request_with_revision(
                cx,
                move |_, _| rev_reader.get(),
                move |intent, _, _| {
                    assert_eq!(intent, CloseIntent::CloseWindow);
                    calls_in_guard.set(calls_in_guard.get() + 1);
                    CloseDecision::prompt(discard_prompt(), |answer, _, _| match answer {
                        Some(1) => CloseOutcome::Allow,
                        _ => CloseOutcome::Cancel,
                    })
                },
            );
        });

        request_close(window, cx);
        assert!(cx.has_pending_prompt());
        assert_eq!(calls.get(), 1);
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);

        // Revision changes while the prompt is open.
        rev.set(2);

        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| cx.windows().len()),
            1,
            "window must not close when its revision changed during its prompt"
        );
        assert!(
            cx.has_pending_prompt(),
            "changing revision during a single-window close prompt must ask again"
        );
        assert_eq!(calls.get(), 2);

        // Answering Discard with revision unchanged closes the window.
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert_eq!(calls.get(), 2);
        assert!(cx.read(|cx| cx.windows().is_empty()));
        trace.assert_no_errors();
    });
}

// 5b. Closing a single window: cancelling the re-asked prompt keeps the window
// open and clears the in-progress state for later close requests.
#[gpui::test]
fn close_window_cancels_when_reasked_prompt_is_cancelled(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let window = open_window(cx);

        let rev = Rc::new(Cell::new(1u64));
        let rev_reader = rev.clone();
        cx.update(move |cx| {
            let ext = Extension::new(cx, "drafts").unwrap();
            ext.on_close_request_with_revision(
                cx,
                move |_, _| rev_reader.get(),
                move |_, _, _| {
                    CloseDecision::prompt(discard_prompt(), |answer, _, _| match answer {
                        Some(1) => CloseOutcome::Allow,
                        _ => CloseOutcome::Cancel,
                    })
                },
            );
        });

        request_close(window, cx);
        assert!(cx.has_pending_prompt());
        rev.set(2);

        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());

        cx.simulate_prompt_answer("Keep Draft");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);

        // A later close request still works cleanly.
        request_close(window, cx);
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert!(cx.read(|cx| cx.windows().is_empty()));
        trace.assert_no_errors();
    });
}

// 5c. Closing a single window: a revision change during `Wait` asks again before
// removing the window.
#[gpui::test]
fn close_window_asks_again_when_revision_changes_during_wait(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let window = open_window(cx);

        let rev = Rc::new(Cell::new(1u64));
        let calls = Rc::new(Cell::new(0usize));
        let wait_tx: Rc<RefCell<Option<oneshot::Sender<bool>>>> = Rc::new(RefCell::new(None));

        let rev_reader = rev.clone();
        let calls_in_guard = calls.clone();
        let wait_in_guard = wait_tx.clone();
        cx.update(move |cx| {
            let ext = Extension::new(cx, "drafts").unwrap();
            ext.on_close_request_with_revision(
                cx,
                move |_, _| rev_reader.get(),
                move |_, _, cx| {
                    let n = calls_in_guard.get() + 1;
                    calls_in_guard.set(n);
                    if n == 1 {
                        let (tx, rx) = oneshot::channel();
                        *wait_in_guard.borrow_mut() = Some(tx);
                        CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
                    } else {
                        CloseDecision::Allow
                    }
                },
            );
        });

        request_close(window, cx);
        assert_eq!(calls.get(), 1);
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);

        rev.set(2);
        wait_tx.borrow_mut().take().unwrap().send(true).unwrap();
        cx.run_until_parked();

        assert_eq!(calls.get(), 2);
        assert!(cx.read(|cx| cx.windows().is_empty()));
        trace.assert_no_errors();
    });
}

// 5d. Closing a single window without a revision does not ask again when state
// changes during its prompt.
#[gpui::test]
fn close_window_without_revision_does_not_ask_again_during_prompt(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let window = open_window(cx);

        let version = Rc::new(Cell::new(1u64));
        let calls = Rc::new(Cell::new(0usize));
        let calls_in_guard = calls.clone();
        cx.update(move |cx| {
            let ext = Extension::new(cx, "plain").unwrap();
            ext.on_close_request(cx, move |_, _, _| {
                calls_in_guard.set(calls_in_guard.get() + 1);
                CloseDecision::prompt(discard_prompt(), |answer, _, _| match answer {
                    Some(1) => CloseOutcome::Allow,
                    _ => CloseOutcome::Cancel,
                })
            });
        });

        request_close(window, cx);
        assert!(cx.has_pending_prompt());
        version.set(2);

        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert_eq!(calls.get(), 1);
        assert!(cx.read(|cx| cx.windows().is_empty()));
        trace.assert_no_errors();
    });
}

// 6. Registering a second guard on the same extension with
// `on_close_request_with_revision` is refused with an ERROR and keeps the first.
#[gpui::test]
fn second_guard_registration_with_revision_is_refused(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let first_calls = Rc::new(Cell::new(0usize));
        let second_calls = Rc::new(Cell::new(0usize));
        let first_in_guard = first_calls.clone();
        let second_in_guard = second_calls.clone();

        cx.update(move |cx| {
            let ext = Extension::new(cx, "drafts").unwrap();
            ext.on_close_request_with_revision(
                cx,
                |_, _| 1,
                move |_, _, _| {
                    first_in_guard.set(first_in_guard.get() + 1);
                    CloseDecision::Cancel
                },
            );
            ext.on_close_request_with_revision(
                cx,
                |_, _| 2,
                move |_, _, _| {
                    second_in_guard.set(second_in_guard.get() + 1);
                    CloseDecision::Allow
                },
            );
        });

        let errors: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.level == log::Level::Error)
            .collect();
        assert_eq!(
            errors.len(),
            1,
            "second close-guard registration must log one diagnostic ERROR: {errors:#?}"
        );

        let window = open_window(cx);
        request_close(window, cx);
        assert_eq!(first_calls.get(), 1);
        assert_eq!(second_calls.get(), 0);
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);
    });
}
