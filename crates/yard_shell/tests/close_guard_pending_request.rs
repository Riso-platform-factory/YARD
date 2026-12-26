//! YARD#46: native dismissal precedes foreground consumption of the answer.

use gpui::{
    AnyWindowHandle, PromptLevel, TestAppContext, VisualTestContext, WindowOptions, px, size,
};
use std::{cell::Cell, rc::Rc};
use yard_shell::{
    CloseDecision, CloseOutcome, Extension, Prompt, bind_default_keys, handle_quit, new_shell,
};

#[gpui::test]
fn dismissed_cancel_replays_one_coalesced_close_request(cx: &mut TestAppContext) {
    exercise_dismissed_answer(cx, "Keep");
}

#[gpui::test]
fn dismissed_accept_does_not_replay_a_close_for_the_disposed_window(cx: &mut TestAppContext) {
    exercise_dismissed_answer(cx, "Discard");
}

fn exercise_dismissed_answer(cx: &mut TestAppContext, answer: &str) {
    let mut app = cx.new_app();
    app.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        handle_quit(cx);
    });
    let calls = Rc::new(Cell::new(0));
    let seen = calls.clone();
    app.update(|cx| {
        Extension::new(cx, "pending-close")
            .unwrap()
            .on_close_request(cx, move |_, _, _| {
                seen.set(seen.get() + 1);
                CloseDecision::prompt(
                    Prompt::new(PromptLevel::Warning, "Close?", &["Keep", "Discard"]),
                    |answer, _, _| {
                        if answer == Some(1) {
                            CloseOutcome::Allow
                        } else {
                            CloseOutcome::Cancel
                        }
                    },
                )
            });
    });
    let window = {
        let __yard_open = app.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        app.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        app.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    app.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    assert!(!visual.simulate_close());
    app.run_until_parked();
    assert!(app.has_pending_prompt());
    // This only resolves the native sender; do not pump foreground tasks yet.
    app.simulate_prompt_answer(answer);
    assert!(!app.has_pending_prompt());
    assert!(!visual.simulate_close());
    assert!(!visual.simulate_close());
    app.run_until_parked();
    if answer == "Discard" {
        assert_eq!(
            calls.get(),
            1,
            "accepted close must discard pending intents"
        );
        assert!(!app.has_pending_prompt());
        assert!(app.read(|cx| cx.windows().is_empty()));
        return;
    }
    assert_eq!(
        calls.get(),
        2,
        "dismissed prompt must replay exactly one pending intent"
    );
    assert!(app.has_pending_prompt());
    app.simulate_prompt_answer("Keep");
    app.run_until_parked();
    assert!(
        !app.has_pending_prompt(),
        "coalesced requests must not produce a third prompt"
    );
    assert_eq!(app.read(|cx| cx.windows().len()), 1);
}

#[gpui::test]
fn cancel_second_guard_discards_duplicate_from_first_prompt(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    app.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        handle_quit(cx);
        for id in ["first-guard", "second-guard"] {
            Extension::new(cx, id)
                .unwrap()
                .on_close_request(cx, move |_, _, _| {
                    CloseDecision::prompt(
                        Prompt::new(PromptLevel::Warning, id, &["Keep", "Discard"]),
                        |answer, _, _| {
                            if answer == Some(1) {
                                CloseOutcome::Allow
                            } else {
                                CloseOutcome::Cancel
                            }
                        },
                    )
                });
        }
    });
    let window = {
        let __yard_open = app.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        app.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        app.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    app.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    assert!(!visual.simulate_close());
    app.run_until_parked();
    assert!(app.has_pending_prompt());
    app.simulate_prompt_answer("Discard");
    // Duplicate lands after native dismissal and before foreground consumption.
    assert!(!visual.simulate_close());
    app.run_until_parked();
    assert!(app.has_pending_prompt(), "second guard must prompt");
    app.simulate_prompt_answer("Keep");
    app.run_until_parked();
    assert_eq!(app.read(|cx| cx.windows().len()), 1);
    assert!(
        !app.has_pending_prompt(),
        "Cancel on the second guard must not replay the first prompt's duplicate close"
    );
    app.run_until_parked();
    assert!(!app.has_pending_prompt());
}
