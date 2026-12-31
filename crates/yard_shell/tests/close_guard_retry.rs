//! Additional Slice 1 close-guard tests for recovery paths not covered by
//! `close_guard.rs`, `close_guard_revision.rs`, or `quit_drain.rs`.

use gpui::{
    AnyWindowHandle, TestAppContext, VisualTestContext, WindowHandle, WindowOptions, px, size,
};
use std::{cell::Cell, fs, rc::Rc};
use tracing::Level;
use yard_shell::{
    CloseDecision, Extension, LastWindowPolicy, Shell, bind_default_keys, handle_quit,
    install_prompt_renderer, new_shell, set_last_window_policy, set_state_file,
};
use yard_test::capture_logs;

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
        let open = cx.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
        let slot = Rc::new(std::cell::RefCell::new(None));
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
    draw(window, cx);
    window
}

fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
}

fn request_close(window: WindowHandle<Shell>, cx: &TestAppContext) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert!(
        !visual.simulate_close(),
        "the shell handles closing itself rather than letting the platform close directly"
    );
    visual.run_until_parked();
}

#[gpui::test]
fn guard_cancel_decision_allows_a_later_close_request(cx: &mut TestAppContext) {
    setup_shell(cx);
    let cancel = Rc::new(Cell::new(true));
    let calls = Rc::new(Cell::new(0usize));
    let cancel_in_guard = cancel.clone();
    let calls_in_guard = calls.clone();
    cx.update(move |cx| {
        let ext = Extension::new(cx, "notes").unwrap();
        ext.on_close_request(cx, move |_, _, _| {
            calls_in_guard.set(calls_in_guard.get() + 1);
            if cancel_in_guard.get() {
                CloseDecision::Cancel
            } else {
                CloseDecision::Allow
            }
        });
    });
    let window = open_window(cx);

    request_close(window, cx);
    assert_eq!(calls.get(), 1);
    assert_eq!(cx.read(|cx| cx.windows().len()), 1);

    cancel.set(false);
    request_close(window, cx);
    assert_eq!(calls.get(), 2);
    assert!(cx.read(|cx| cx.windows().is_empty()));
}

#[gpui::test]
fn single_window_close_revision_round_limit_allows_later_close(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        const CAP: usize = 50;

        setup_shell(cx);
        let revision = Rc::new(Cell::new(0u64));
        let keep_changing = Rc::new(Cell::new(true));
        let calls = Rc::new(Cell::new(0usize));
        let rev_reader = revision.clone();
        let rev_in_guard = revision.clone();
        let keep_in_guard = keep_changing.clone();
        let calls_in_guard = calls.clone();
        cx.update(move |cx| {
            let ext = Extension::new(cx, "drafts").unwrap();
            ext.on_close_request_with_revision(
                cx,
                move |_, _| rev_reader.get(),
                move |_, _, cx| {
                    let count = calls_in_guard.get() + 1;
                    calls_in_guard.set(count);
                    let rev = rev_in_guard.clone();
                    let keep = keep_in_guard.clone();
                    CloseDecision::Wait(cx.spawn(async move |_| {
                        if keep.get() && count <= CAP {
                            rev.set(rev.get() + 1);
                        }
                        true
                    }))
                },
            );
        });
        let window = open_window(cx);

        request_close(window, cx);
        assert_eq!(
            cx.read(|cx| cx.windows().len()),
            1,
            "window must stay open after exhausting single-window close revision rounds"
        );
        assert_eq!(
            calls.get(),
            8,
            "single-window close must stop after 8 revision rounds"
        );
        let close_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "window-close-request")
            .collect();
        assert!(
            close_groups.iter().any(|group| {
                trace.lines_in(group).iter().any(|line| {
                    line.level == Level::INFO && line.message == "windows keep changing"
                })
            }),
            "exhausting revision rounds must log INFO `windows keep changing`"
        );

        keep_changing.set(false);
        request_close(window, cx);
        assert!(
            cx.read(|cx| cx.windows().is_empty()),
            "a fresh close request must close the window after revision rounds were exhausted"
        );
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn last_window_close_after_failed_drain_allows_later_close(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let state_file = dir.path().join("state.json");

    setup_shell(cx);
    cx.update(|cx| {
        install_prompt_renderer(cx);
        set_last_window_policy(cx, LastWindowPolicy::Quit);
        set_state_file(cx, state_file.clone());
        let ext = Extension::new(cx, "notes").unwrap();
        ext.on_close_request(cx, |_, _, _| CloseDecision::Allow);
    });
    // Obstruct state.json after set_state_file so the drain fails instead of
    // load_state recording the path as unreadable during startup.
    fs::create_dir(&state_file).unwrap();
    let window = open_window(cx);

    request_close(window, cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert!(
        visual.update(|window, _| window.has_active_prompt()),
        "failed drain on the last window must show the save warning prompt"
    );
    draw(window, cx);
    // Neither Retry nor Quit Anyway has the cancel role, so Escape dismisses
    // the drawn prompt with None and cancels the drain.
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert!(
        !visual.update(|window, _| window.has_active_prompt()),
        "Escape must dismiss the drain prompt"
    );
    assert_eq!(
        cx.read(|cx| cx.windows().len()),
        1,
        "cancelling a failed drain must keep the last window open"
    );

    fs::remove_dir(&state_file).unwrap();
    request_close(window, cx);
    assert!(
        cx.read(|cx| cx.windows().is_empty()),
        "a fresh close request must succeed after the failed drain obstruction is removed"
    );
    assert!(
        state_file.is_file(),
        "the second close must drain and save the state file"
    );
}
