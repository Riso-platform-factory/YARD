//! A second close or quit request while a prompt is open or a guard's wait is
//! pending activates the waiting window, without stacking a prompt or
//! re-running the guard.
//!
//! GPUI's `TestPlatform::active_window()` returns the window last passed to
//! `window.activate_window()` (`TestWindow::is_active()` always returns false).

use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, PromptLevel, TestAppContext, VisualTestContext, WindowHandle, WindowOptions,
    px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use yard_shell::{
    CloseDecision, CloseOutcome, Extension, JobResult, JobSpec, Prompt, Quit, Shell,
    bind_default_keys, handle_quit, install_background_jobs_status, new_shell,
};

fn setup_shell(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        handle_quit(cx);
    });
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let window = {
        let open = cx.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
        let slot = Rc::new(RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(open.await);
            })
            .detach();
        });
        cx.run_until_parked();
        slot.borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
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

fn active_window(cx: &TestAppContext) -> Option<AnyWindowHandle> {
    cx.read(|cx| cx.active_window())
}

fn request_close(window: WindowHandle<Shell>, cx: &TestAppContext) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert!(!visual.simulate_close());
    visual.run_until_parked();
}

fn dispatch_quit(cx: &TestAppContext) {
    cx.update(|cx| cx.dispatch_action(&Quit));
    cx.run_until_parked();
}

fn save_prompt() -> Prompt {
    Prompt::new(
        PromptLevel::Warning,
        "Save changes?",
        &["Save", "Don't Save", "Cancel"],
    )
}

#[gpui::test]
fn second_close_request_activates_window_with_open_prompt(cx: &mut TestAppContext) {
    setup_shell(cx);
    let calls = Rc::new(Cell::new(0usize));
    let calls_in_guard = calls.clone();
    cx.update(move |cx| {
        let ext = Extension::new(cx, "notes").unwrap();
        ext.on_close_request(cx, move |_, _, _| {
            calls_in_guard.set(calls_in_guard.get() + 1);
            CloseDecision::prompt(save_prompt(), |answer, _, _| match answer {
                Some(1) => CloseOutcome::Allow,
                _ => CloseOutcome::Cancel,
            })
        });
    });
    let first = open_window(cx);
    let second = open_window(cx);
    let first_handle = AnyWindowHandle::from(first);
    let second_handle = AnyWindowHandle::from(second);

    request_close(first, cx);
    assert!(cx.has_pending_prompt());
    assert_eq!(calls.get(), 1);

    activate(second, cx);
    assert_eq!(active_window(cx), Some(second_handle));

    request_close(first, cx);
    assert_eq!(
        active_window(cx),
        Some(first_handle),
        "a second close request must activate the window whose question is open"
    );
    assert_eq!(calls.get(), 1, "guard must run only once");
    assert!(cx.has_pending_prompt());

    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert_eq!(cx.read(|cx| cx.windows().len()), 2);
}

#[gpui::test]
fn quit_during_window_close_activates_window_with_open_prompt(cx: &mut TestAppContext) {
    setup_shell(cx);
    let calls = Rc::new(Cell::new(0usize));
    let calls_in_guard = calls.clone();
    cx.update(move |cx| {
        let ext = Extension::new(cx, "notes").unwrap();
        ext.on_close_request(cx, move |_, _, _| {
            calls_in_guard.set(calls_in_guard.get() + 1);
            CloseDecision::prompt(save_prompt(), |answer, _, _| match answer {
                Some(1) => CloseOutcome::Allow,
                _ => CloseOutcome::Cancel,
            })
        });
    });
    let first = open_window(cx);
    let second = open_window(cx);
    let first_handle = AnyWindowHandle::from(first);
    let second_handle = AnyWindowHandle::from(second);

    request_close(first, cx);
    assert!(cx.has_pending_prompt());
    assert_eq!(calls.get(), 1);

    activate(second, cx);
    assert_eq!(active_window(cx), Some(second_handle));

    dispatch_quit(cx);
    assert_eq!(
        active_window(cx),
        Some(first_handle),
        "Quit during a window close must activate the window whose question is open"
    );
    assert_eq!(calls.get(), 1, "guard must run only once");
    assert!(cx.has_pending_prompt());

    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert_eq!(cx.read(|cx| cx.windows().len()), 2);
}

#[gpui::test]
fn second_quit_during_quit_activates_window_with_open_prompt(cx: &mut TestAppContext) {
    setup_shell(cx);
    let first = open_window(cx);
    let second = open_window(cx);
    let first_handle = AnyWindowHandle::from(first);
    let second_handle = AnyWindowHandle::from(second);

    let calls = Rc::new(Cell::new(0usize));
    let calls_in_guard = calls.clone();
    cx.update(move |cx| {
        let ext = Extension::new(cx, "notes").unwrap();
        ext.on_close_request(cx, move |_, window, _| {
            if window.window_handle() == first_handle {
                calls_in_guard.set(calls_in_guard.get() + 1);
                CloseDecision::prompt(save_prompt(), |answer, _, _| match answer {
                    Some(1) => CloseOutcome::Allow,
                    _ => CloseOutcome::Cancel,
                })
            } else {
                CloseDecision::Allow
            }
        });
    });

    activate(first, cx);
    dispatch_quit(cx);
    assert!(cx.has_pending_prompt());
    assert_eq!(calls.get(), 1);

    activate(second, cx);
    assert_eq!(active_window(cx), Some(second_handle));

    dispatch_quit(cx);
    assert_eq!(
        active_window(cx),
        Some(first_handle),
        "a second Quit during Quit must activate the window whose question is open"
    );
    assert_eq!(calls.get(), 1, "guard must run only once");
    assert!(cx.has_pending_prompt());

    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert_eq!(cx.read(|cx| cx.windows().len()), 2);
}

#[gpui::test]
fn repeat_requests_while_wait_pending_activate_waiting_window(cx: &mut TestAppContext) {
    setup_shell(cx);
    let first = open_window(cx);
    let second = open_window(cx);
    let first_handle = AnyWindowHandle::from(first);
    let second_handle = AnyWindowHandle::from(second);

    let pending: Rc<RefCell<Option<oneshot::Sender<bool>>>> = Rc::new(RefCell::new(None));
    let calls = Rc::new(Cell::new(0usize));
    let pending_in_guard = pending.clone();
    let calls_in_guard = calls.clone();
    cx.update(move |cx| {
        let ext = Extension::new(cx, "notes").unwrap();
        ext.on_close_request(cx, move |_, window, cx| {
            if window.window_handle() == first_handle {
                calls_in_guard.set(calls_in_guard.get() + 1);
                let (tx, rx) = oneshot::channel::<bool>();
                *pending_in_guard.borrow_mut() = Some(tx);
                CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
            } else {
                CloseDecision::Allow
            }
        });
    });

    // Wait during CloseWindow.
    request_close(first, cx);
    assert_eq!(calls.get(), 1);
    assert!(pending.borrow().is_some());
    activate(second, cx);
    assert_eq!(active_window(cx), Some(second_handle));

    request_close(first, cx);
    assert_eq!(
        active_window(cx),
        Some(first_handle),
        "second close while Wait is pending must activate the waiting window"
    );
    activate(second, cx);
    assert_eq!(active_window(cx), Some(second_handle));
    dispatch_quit(cx);
    assert_eq!(
        active_window(cx),
        Some(first_handle),
        "Quit while close Wait is pending must activate the waiting window"
    );
    assert_eq!(calls.get(), 1);

    pending.borrow_mut().take().unwrap().send(false).unwrap();
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| cx.windows().len()), 2);

    // Wait during Quit.
    calls.set(0);
    activate(first, cx);
    dispatch_quit(cx);
    assert_eq!(calls.get(), 1);
    assert!(pending.borrow().is_some());
    activate(second, cx);
    assert_eq!(active_window(cx), Some(second_handle));

    dispatch_quit(cx);
    assert_eq!(
        active_window(cx),
        Some(first_handle),
        "second Quit while Wait is pending must activate the waiting window"
    );
    activate(second, cx);
    assert_eq!(active_window(cx), Some(second_handle));
    request_close(first, cx);
    assert_eq!(
        active_window(cx),
        Some(first_handle),
        "close request while Quit Wait is pending must activate the waiting window"
    );
    assert_eq!(calls.get(), 1);

    pending.borrow_mut().take().unwrap().send(false).unwrap();
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| cx.windows().len()), 2);
}

#[gpui::test]
fn repeat_request_during_prompt_wait_outcome_activates_waiting_window(cx: &mut TestAppContext) {
    setup_shell(cx);
    let first = open_window(cx);
    let second = open_window(cx);
    let first_handle = AnyWindowHandle::from(first);
    let second_handle = AnyWindowHandle::from(second);

    let pending: Rc<RefCell<Option<oneshot::Sender<bool>>>> = Rc::new(RefCell::new(None));
    let pending_in_guard = pending.clone();
    cx.update(move |cx| {
        let ext = Extension::new(cx, "notes").unwrap();
        ext.on_close_request(cx, move |_, window, _| {
            if window.window_handle() == first_handle {
                let pending = pending_in_guard.clone();
                CloseDecision::prompt(save_prompt(), move |answer, _, cx| match answer {
                    Some(0) => {
                        let (tx, rx) = oneshot::channel::<bool>();
                        *pending.borrow_mut() = Some(tx);
                        CloseOutcome::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
                    }
                    Some(1) => CloseOutcome::Allow,
                    _ => CloseOutcome::Cancel,
                })
            } else {
                CloseDecision::Allow
            }
        });
    });

    request_close(first, cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Save");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert!(pending.borrow().is_some());

    activate(second, cx);
    assert_eq!(active_window(cx), Some(second_handle));

    request_close(first, cx);
    assert_eq!(
        active_window(cx),
        Some(first_handle),
        "second close while prompt's Wait outcome is pending must activate the waiting window"
    );
    activate(second, cx);
    assert_eq!(active_window(cx), Some(second_handle));
    dispatch_quit(cx);
    assert_eq!(
        active_window(cx),
        Some(first_handle),
        "Quit while prompt's Wait outcome is pending must activate the waiting window"
    );

    pending.borrow_mut().take().unwrap().send(false).unwrap();
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| cx.windows().len()), 2);
}

#[gpui::test]
fn quit_after_closing_job_prompt_host_asks_again_and_activates_new_host(cx: &mut TestAppContext) {
    let ext = cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        yard_ui::init(cx);
        bind_default_keys(cx);
        handle_quit(cx);
        yard_shell::install_prompt_renderer(cx);
        install_background_jobs_status(cx);
        Extension::new(cx, "jobs-repeat").unwrap()
    });
    let first = open_window(cx);
    let second = open_window(cx);
    let third = open_window(cx);
    let second_handle = AnyWindowHandle::from(second);
    let third_handle = AnyWindowHandle::from(third);

    let (finish, gate) = oneshot::channel();
    let _job = cx.update(|cx| {
        ext.start_job(cx, JobSpec::new("held", "Held job"), |_| async {
            let _ = gate.await;
            JobResult::Ok(())
        })
        .unwrap()
    });

    activate(first, cx);
    dispatch_quit(cx);
    assert!(
        first
            .update(cx, |_, window, _| window.has_active_prompt())
            .unwrap(),
        "initial quit must open background jobs prompt on first window"
    );

    // Close the prompt host window by code while its question is open.
    first
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| cx.windows().len()), 2);

    activate(second, cx);
    dispatch_quit(cx);
    assert!(
        second
            .update(cx, |_, window, _| window.has_active_prompt())
            .unwrap(),
        "a later quit must ask again as usual on second window"
    );

    activate(third, cx);
    assert_eq!(active_window(cx), Some(third_handle));

    dispatch_quit(cx);
    assert_eq!(
        active_window(cx),
        Some(second_handle),
        "a repeated quit must activate the window of the new question"
    );

    // Dismiss the drawn prompt on second window with Escape (Keep Open has cancel role).
    let mut visual = VisualTestContext::from_window(second.into(), cx);
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert!(
        !second
            .update(cx, |_, window, _| window.has_active_prompt())
            .unwrap()
    );
    let _ = finish.send(());
    cx.run_until_parked();
}
