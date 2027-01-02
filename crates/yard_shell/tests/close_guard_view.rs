//! Acceptance tests for view-scoped close guards (`Extension::on_view_close_request`).

use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, AppContext as _, Entity, PromptLevel, TestAppContext, VisualTestContext,
    WindowHandle, WindowId, WindowOptions, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use tracing::Level;
use yard_shell::{
    CloseDecision, CloseIntent, CloseOutcome, Extension, Prompt, Quit, Shell, bind_default_keys,
    handle_quit, new_shell,
};
use yard_test::{Trace, TraceGroup, capture_logs};

yard_test::install_before_main!();

struct DropFlag(Rc<Cell<bool>>);

impl DropFlag {
    fn new() -> (Self, Rc<Cell<bool>>) {
        let flag = Rc::new(Cell::new(false));
        (Self(flag.clone()), flag)
    }
}

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.set(true);
    }
}

struct GuardView {
    label: &'static str,
    revision: u64,
    allow: bool,
    asked: usize,
    _dropped: Option<DropFlag>,
}

impl GuardView {
    fn new(label: &'static str, allow: bool) -> Self {
        Self {
            label,
            revision: 0,
            allow,
            asked: 0,
            _dropped: None,
        }
    }

    fn with_drop_flag(label: &'static str, allow: bool) -> (Self, Rc<Cell<bool>>) {
        let (flag, dropped) = DropFlag::new();
        (
            Self {
                label,
                revision: 0,
                allow,
                asked: 0,
                _dropped: Some(flag),
            },
            dropped,
        )
    }
}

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

fn deactivate_window(window: WindowHandle<Shell>, cx: &TestAppContext) {
    // GPUI's test platform retains the active window after removal unless it is blurred.
    VisualTestContext::from_window(window.into(), cx).deactivate_window();
}

fn release_view<V: 'static>(view: Entity<V>, cx: &mut TestAppContext) {
    drop(view);
    cx.update(|_| {});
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

fn window_id(window: WindowHandle<Shell>) -> WindowId {
    AnyWindowHandle::from(window).window_id()
}

fn save_prompt() -> Prompt {
    Prompt::new(
        PromptLevel::Warning,
        "Save changes?",
        &["Save", "Don't Save", "Cancel"],
    )
}

fn discard_prompt() -> Prompt {
    Prompt::new(
        PromptLevel::Warning,
        "Discard unsaved draft?",
        &["Keep Draft", "Discard"],
    )
}

fn new_view_with_guard(
    ext: &Extension,
    window: WindowHandle<Shell>,
    label: &'static str,
    allow: bool,
    calls: Rc<RefCell<Vec<(&'static str, CloseIntent)>>>,
    cx: &mut TestAppContext,
) -> Entity<GuardView> {
    let ext = ext.clone();
    window
        .update(cx, |_, window, cx| {
            let view = cx.new(|_| GuardView::new(label, allow));
            ext.on_view_close_request(
                &view,
                window,
                cx,
                |view, _| view.revision,
                move |view, intent, _, _| {
                    view.asked += 1;
                    calls.borrow_mut().push((view.label, intent));
                    if view.allow {
                        CloseDecision::Allow
                    } else {
                        CloseDecision::Cancel
                    }
                },
            );
            view
        })
        .unwrap()
}

fn new_view_with_prompt_guard(
    ext: &Extension,
    window: WindowHandle<Shell>,
    label: &'static str,
    calls: Rc<RefCell<Vec<&'static str>>>,
    cx: &mut TestAppContext,
) -> Entity<GuardView> {
    let ext = ext.clone();
    window
        .update(cx, |_, window, cx| {
            let view = cx.new(|_| GuardView::new(label, false));
            ext.on_view_close_request(
                &view,
                window,
                cx,
                |view, _| view.revision,
                move |view, _, _, _| {
                    view.asked += 1;
                    calls.borrow_mut().push(view.label);
                    CloseDecision::prompt(discard_prompt(), |answer, _, _| match answer {
                        Some(1) => CloseOutcome::Allow,
                        _ => CloseOutcome::Cancel,
                    })
                },
            );
            view
        })
        .unwrap()
}

fn quit_groups(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "app-quit")
        .collect()
}

fn quit_logged(trace: &Trace, group: &TraceGroup, level: Level, message: &str) -> bool {
    trace
        .lines_in(group)
        .iter()
        .any(|line| line.level == level && line.message == message)
}

fn diagnostic_errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_shell") && record.level == log::Level::Error
        })
        .map(|record| record.message)
        .collect()
}

fn close_request_spans_since(trace: &Trace, mark: usize) -> Vec<TraceGroup> {
    trace.groups()[mark..]
        .iter()
        .filter(|group| group.name == "window-close-request")
        .cloned()
        .collect()
}

fn has_per_guard_lines_since(trace: &Trace, mark: usize) -> bool {
    trace.lines()[mark..].iter().any(|line| {
        matches!(
            line.message.as_str(),
            "allowed" | "cancelled" | "prompted" | "waiting"
        )
    })
}

#[gpui::test]
fn view_guard_receives_state_and_close_window_intent_and_cancel_or_allow(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let ext = cx.update(|cx| Extension::new(cx, "notes").unwrap());
        let window = open_window(cx);
        let calls = Rc::new(RefCell::new(Vec::new()));
        let view = new_view_with_guard(&ext, window, "notes", false, calls.clone(), cx);

        request_close(window, cx);
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);
        assert_eq!(*calls.borrow(), vec![("notes", CloseIntent::CloseWindow)]);
        assert_eq!(cx.read(|cx| view.read(cx).asked), 1);

        cx.update(|cx| view.update(cx, |view, _| view.allow = true));
        request_close(window, cx);
        assert!(cx.read(|cx| cx.windows().is_empty()));
        assert_eq!(
            *calls.borrow(),
            vec![
                ("notes", CloseIntent::CloseWindow),
                ("notes", CloseIntent::CloseWindow),
            ]
        );
        assert_eq!(cx.read(|cx| view.read(cx).asked), 2);
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn two_windows_close_asks_only_closing_window_and_quit_asks_both(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let ext = cx.update(|cx| Extension::new(cx, "notes").unwrap());
        let first = open_window(cx);
        let second = open_window(cx);
        let calls = Rc::new(RefCell::new(Vec::new()));
        let view_a = new_view_with_guard(&ext, first, "first", false, calls.clone(), cx);
        let view_b = new_view_with_guard(&ext, second, "second", false, calls.clone(), cx);

        request_close(first, cx);
        assert_eq!(*calls.borrow(), vec![("first", CloseIntent::CloseWindow)]);
        assert_eq!(cx.read(|cx| cx.windows().len()), 2);

        calls.borrow_mut().clear();
        cx.update(|cx| view_a.update(cx, |view, _| view.allow = true));
        activate(first, cx);
        dispatch_quit(cx);
        assert_eq!(
            *calls.borrow(),
            vec![("first", CloseIntent::Quit), ("second", CloseIntent::Quit)]
        );
        assert_eq!(cx.read(|cx| cx.windows().len()), 2);
        let quits = quit_groups(trace);
        assert_eq!(quits.len(), 1);
        assert!(quit_logged(trace, &quits[0], Level::INFO, "cancelled"));

        calls.borrow_mut().clear();
        cx.update(|cx| view_b.update(cx, |view, _| view.allow = true));
        dispatch_quit(cx);
        assert_eq!(
            *calls.borrow(),
            vec![("first", CloseIntent::Quit), ("second", CloseIntent::Quit)]
        );
        let quits = quit_groups(trace);
        assert_eq!(quits.len(), 2);
        assert!(quit_logged(trace, &quits[1], Level::DEBUG, "quitting"));
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn two_views_of_one_extension_run_in_registration_order_and_stop_at_cancel(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        setup_shell(cx);
        let ext = cx.update(|cx| Extension::new(cx, "notes").unwrap());
        let window = open_window(cx);
        let calls = Rc::new(RefCell::new(Vec::new()));
        let first = new_view_with_guard(&ext, window, "first", false, calls.clone(), cx);
        let second = new_view_with_guard(&ext, window, "second", false, calls.clone(), cx);

        request_close(window, cx);
        assert_eq!(*calls.borrow(), vec![("first", CloseIntent::CloseWindow)]);
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);

        calls.borrow_mut().clear();
        cx.update(|cx| first.update(cx, |view, _| view.allow = true));
        request_close(window, cx);
        assert_eq!(
            *calls.borrow(),
            vec![
                ("first", CloseIntent::CloseWindow),
                ("second", CloseIntent::CloseWindow),
            ]
        );
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);

        calls.borrow_mut().clear();
        cx.update(|cx| second.update(cx, |view, _| view.allow = true));
        request_close(window, cx);
        assert_eq!(
            *calls.borrow(),
            vec![
                ("first", CloseIntent::CloseWindow),
                ("second", CloseIntent::CloseWindow),
            ]
        );
        assert!(cx.read(|cx| cx.windows().is_empty()));
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn extension_and_view_guards_run_in_extension_order_with_extension_guard_first(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        setup_shell(cx);
        let (alpha, beta) = cx.update(|cx| {
            (
                Extension::new(cx, "alpha").unwrap(),
                Extension::new(cx, "beta").unwrap(),
            )
        });
        let window = open_window(cx);
        let calls = Rc::new(RefCell::new(Vec::new()));
        let alpha_ext_allow = Rc::new(Cell::new(false));

        // Register beta's view before alpha's guards to verify extension order wins.
        let _beta_view = new_view_with_guard(&beta, window, "beta:v1", true, calls.clone(), cx);

        let calls_alpha = calls.clone();
        let allow_alpha = alpha_ext_allow.clone();
        let calls_beta = calls.clone();
        cx.update(|cx| {
            alpha.on_close_request(cx, move |intent, _, _| {
                calls_alpha.borrow_mut().push(("alpha:ext", intent));
                if allow_alpha.get() {
                    CloseDecision::Allow
                } else {
                    CloseDecision::Cancel
                }
            });
            beta.on_close_request(cx, move |intent, _, _| {
                calls_beta.borrow_mut().push(("beta:ext", intent));
                CloseDecision::Allow
            });
        });
        let _alpha_v1 = new_view_with_guard(&alpha, window, "alpha:v1", true, calls.clone(), cx);
        let _alpha_v2 = new_view_with_guard(&alpha, window, "alpha:v2", true, calls.clone(), cx);

        request_close(window, cx);
        assert_eq!(
            *calls.borrow(),
            vec![("alpha:ext", CloseIntent::CloseWindow)]
        );
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);

        calls.borrow_mut().clear();
        alpha_ext_allow.set(true);
        request_close(window, cx);
        assert_eq!(
            *calls.borrow(),
            vec![
                ("alpha:ext", CloseIntent::CloseWindow),
                ("alpha:v1", CloseIntent::CloseWindow),
                ("alpha:v2", CloseIntent::CloseWindow),
                ("beta:ext", CloseIntent::CloseWindow),
                ("beta:v1", CloseIntent::CloseWindow),
            ]
        );
        assert!(cx.read(|cx| cx.windows().is_empty()));
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn view_guard_does_not_keep_view_alive_and_closing_asks_nobody(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let ext = cx.update(|cx| Extension::new(cx, "notes").unwrap());
        let window = open_window(cx);
        let called = Rc::new(Cell::new(false));
        let called_in_guard = called.clone();
        let (view, view_dropped) = window
            .update(cx, |_, window, cx| {
                let (state, dropped) = GuardView::with_drop_flag("notes", false);
                let view = cx.new(|_| state);
                ext.on_view_close_request(
                    &view,
                    window,
                    cx,
                    |view, _| view.revision,
                    move |_, _, _, _| {
                        called_in_guard.set(true);
                        CloseDecision::Cancel
                    },
                );
                (view, dropped)
            })
            .unwrap();
        let weak = view.downgrade();

        release_view(view, cx);
        assert!(weak.upgrade().is_none(), "guard must hold the view weakly");
        assert!(view_dropped.get(), "view must have been dropped");

        request_close(window, cx);
        assert!(!called.get(), "released view's guard must not run");
        assert!(cx.read(|cx| cx.windows().is_empty()));
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn closed_window_drops_guard_closures_and_new_window_runs_only_new_guard(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let ext = cx.update(|cx| Extension::new(cx, "notes").unwrap());
        let first = open_window(cx);
        let old_rev_calls = Rc::new(Cell::new(0usize));
        let old_guard_calls = Rc::new(Cell::new(0usize));
        let (rev_flag, rev_dropped) = DropFlag::new();
        let (guard_flag, guard_dropped) = DropFlag::new();
        let rev_calls_cb = old_rev_calls.clone();
        let guard_calls_cb = old_guard_calls.clone();

        // Keep the strong Entity handle alive so only window close can drop the closures.
        let _kept_view = first
            .update(cx, |_, window, cx| {
                let view = cx.new(|_| GuardView::new("old", true));
                ext.on_view_close_request(
                    &view,
                    window,
                    cx,
                    move |view, _| {
                        let _ = &rev_flag;
                        rev_calls_cb.set(rev_calls_cb.get() + 1);
                        view.revision
                    },
                    move |_, _, _, _| {
                        let _ = &guard_flag;
                        guard_calls_cb.set(guard_calls_cb.get() + 1);
                        CloseDecision::Allow
                    },
                );
                view
            })
            .unwrap();

        request_close(first, cx);
        assert!(cx.read(|cx| cx.windows().is_empty()));
        assert_eq!(old_guard_calls.get(), 1);
        assert!(
            rev_dropped.get(),
            "closing the window must drop the revision closure"
        );
        assert!(
            guard_dropped.get(),
            "closing the window must drop the guard closure"
        );

        let rev_calls_after_close = old_rev_calls.get();
        let second = open_window(cx);
        let new_calls = Rc::new(RefCell::new(Vec::new()));
        let _new_view = new_view_with_guard(&ext, second, "new", true, new_calls.clone(), cx);

        request_close(second, cx);
        assert!(cx.read(|cx| cx.windows().is_empty()));
        assert_eq!(*new_calls.borrow(), vec![("new", CloseIntent::CloseWindow)]);
        assert_eq!(old_guard_calls.get(), 1);
        assert_eq!(old_rev_calls.get(), rev_calls_after_close);
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn view_released_while_own_prompt_is_open_finishes_on_prompt_answer(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let ext = cx.update(|cx| Extension::new(cx, "notes").unwrap());

        for (answer, other_allows) in [("Discard", false), ("Discard", true), ("Keep Draft", true)]
        {
            let window = open_window(cx);
            let calls = Rc::new(RefCell::new(Vec::new()));
            let first = new_view_with_prompt_guard(&ext, window, "first", calls.clone(), cx);
            let weak = first.downgrade();
            let second_calls = Rc::new(RefCell::new(Vec::new()));
            let _second = new_view_with_guard(
                &ext,
                window,
                "second",
                other_allows,
                second_calls.clone(),
                cx,
            );

            let mark = trace.lines().len();
            request_close(window, cx);
            assert!(cx.has_pending_prompt());
            assert_eq!(*calls.borrow(), vec!["first"]);

            release_view(first, cx);
            assert!(weak.upgrade().is_none());
            assert!(
                cx.has_pending_prompt(),
                "the open prompt must stay after its view is released"
            );
            assert_eq!(
                cx.read(|cx| cx.windows().len()),
                1,
                "the window must stay open while the prompt is open"
            );
            assert!(
                second_calls.borrow().is_empty(),
                "the sibling guard must not run before the prompt is answered"
            );

            if answer == "Discard" && other_allows {
                deactivate_window(window, cx);
            }
            cx.simulate_prompt_answer(answer);
            cx.run_until_parked();
            assert!(!cx.has_pending_prompt());

            if answer == "Discard" {
                assert_eq!(
                    *second_calls.borrow(),
                    vec![("second", CloseIntent::CloseWindow)]
                );
                if other_allows {
                    assert!(cx.read(|cx| cx.windows().is_empty()));
                } else {
                    assert_eq!(cx.read(|cx| cx.windows().len()), 1);
                }
            } else {
                assert_eq!(cx.read(|cx| cx.windows().len()), 1);
                assert!(
                    second_calls.borrow().is_empty(),
                    "the sibling guard must not run when the prompt cancels"
                );
            }
            assert!(
                !trace.lines()[mark..]
                    .iter()
                    .any(|line| line.message == "windows keep changing"),
                "released view must not exhaust close rounds"
            );
            if !cx.read(|cx| cx.windows().is_empty()) {
                deactivate_window(window, cx);
                window
                    .update(cx, |_, window, _| window.remove_window())
                    .unwrap();
                cx.run_until_parked();
            }
        }
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn view_released_while_other_guard_prompt_is_open_finishes_by_other_answer(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        setup_shell(cx);
        let ext = cx.update(|cx| Extension::new(cx, "notes").unwrap());

        for answer in ["Keep Draft", "Discard"] {
            let window = open_window(cx);
            let allow_calls = Rc::new(RefCell::new(Vec::new()));
            let prompt_calls = Rc::new(RefCell::new(Vec::new()));
            let first = new_view_with_guard(&ext, window, "first", true, allow_calls.clone(), cx);
            let weak = first.downgrade();
            let _second =
                new_view_with_prompt_guard(&ext, window, "second", prompt_calls.clone(), cx);

            let mark = trace.lines().len();
            request_close(window, cx);
            assert!(cx.has_pending_prompt());
            assert_eq!(
                *allow_calls.borrow(),
                vec![("first", CloseIntent::CloseWindow)]
            );
            assert_eq!(*prompt_calls.borrow(), vec!["second"]);

            release_view(first, cx);
            assert!(weak.upgrade().is_none());

            if answer == "Discard" {
                deactivate_window(window, cx);
            }
            cx.simulate_prompt_answer(answer);
            cx.run_until_parked();
            assert!(!cx.has_pending_prompt());
            assert_eq!(
                *allow_calls.borrow(),
                vec![("first", CloseIntent::CloseWindow)]
            );
            assert!(
                !trace.lines()[mark..]
                    .iter()
                    .any(|line| line.message == "windows keep changing"),
                "released allowed view must not exhaust close rounds"
            );
            if answer == "Discard" {
                assert!(cx.read(|cx| cx.windows().is_empty()));
            } else {
                assert_eq!(cx.read(|cx| cx.windows().len()), 1);
                deactivate_window(window, cx);
                window
                    .update(cx, |_, window, _| window.remove_window())
                    .unwrap();
                cx.run_until_parked();
            }
        }
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn quit_reasks_only_view_whose_revision_changed_during_other_prompt(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let ext = cx.update(|cx| Extension::new(cx, "notes").unwrap());
        let first = open_window(cx);
        let second = open_window(cx);
        activate(first, cx);
        let calls = Rc::new(RefCell::new(Vec::new()));

        let register_rev_view = |window: WindowHandle<Shell>, label: &'static str, rev: u64| {
            let ext = ext.clone();
            let calls = calls.clone();
            move |cx: &mut TestAppContext| {
                window
                    .update(cx, |_, window, cx| {
                        let view = cx.new(|_| {
                            let mut view = GuardView::new(label, true);
                            view.revision = rev;
                            view
                        });
                        ext.on_view_close_request(
                            &view,
                            window,
                            cx,
                            |view, _| view.revision,
                            move |view, _, _, _| {
                                view.asked += 1;
                                calls.borrow_mut().push(view.label);
                                if view.revision > 0 {
                                    CloseDecision::prompt(discard_prompt(), |answer, _, _| {
                                        match answer {
                                            Some(1) => CloseOutcome::Allow,
                                            _ => CloseOutcome::Cancel,
                                        }
                                    })
                                } else {
                                    CloseDecision::Allow
                                }
                            },
                        );
                        view
                    })
                    .unwrap()
            }
        };

        let view_a1 = register_rev_view(first, "a1", 0)(cx);
        let _view_a2 = register_rev_view(first, "a2", 0)(cx);
        let _view_b = register_rev_view(second, "b", 1)(cx);

        dispatch_quit(cx);
        assert!(cx.has_pending_prompt());
        assert_eq!(*calls.borrow(), vec!["a1", "a2", "b"]);

        // Change only a1's revision while b's prompt is open.
        cx.update(|cx| view_a1.update(cx, |view, _| view.revision = 1));

        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(
            cx.has_pending_prompt(),
            "a1 must be asked again after its revision changed"
        );
        assert_eq!(*calls.borrow(), vec!["a1", "a2", "b", "a1"]);
        let quits = quit_groups(trace);
        assert_eq!(quits.len(), 1);
        assert!(!quit_logged(trace, &quits[0], Level::DEBUG, "quitting"));

        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert_eq!(*calls.borrow(), vec!["a1", "a2", "b", "a1"]);
        assert!(quit_logged(trace, &quits[0], Level::DEBUG, "quitting"));
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn view_added_to_allowed_window_during_other_prompt_is_asked_before_quit(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let ext = cx.update(|cx| Extension::new(cx, "notes").unwrap());
        let first = open_window(cx);
        let second = open_window(cx);
        activate(first, cx);
        let calls = Rc::new(RefCell::new(Vec::new()));
        let prompt_calls = Rc::new(RefCell::new(Vec::new()));

        let _view_a = new_view_with_guard(&ext, first, "a", true, calls.clone(), cx);
        let _view_b = new_view_with_prompt_guard(&ext, second, "b", prompt_calls.clone(), cx);

        dispatch_quit(cx);
        assert!(cx.has_pending_prompt());
        assert_eq!(*calls.borrow(), vec![("a", CloseIntent::Quit)]);
        assert_eq!(*prompt_calls.borrow(), vec!["b"]);

        let _view_a_late =
            new_view_with_prompt_guard(&ext, first, "a_late", prompt_calls.clone(), cx);

        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(
            cx.has_pending_prompt(),
            "view added to already-allowed window must be asked before quitting"
        );
        assert_eq!(*prompt_calls.borrow(), vec!["b", "a_late"]);
        let quits = quit_groups(trace);
        assert_eq!(quits.len(), 1);
        assert!(!quit_logged(trace, &quits[0], Level::DEBUG, "quitting"));

        // Cancelling the late view keeps both windows open.
        cx.simulate_prompt_answer("Keep Draft");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert_eq!(cx.read(|cx| cx.windows().len()), 2);
        assert!(quit_logged(trace, &quits[0], Level::INFO, "cancelled"));

        // Quitting again asks all views and commits once both prompts allow.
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
        assert!(quit_logged(trace, &quits[1], Level::DEBUG, "quitting"));
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn view_guard_prompt_and_wait_decisions(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let ext = cx.update(|cx| Extension::new(cx, "notes").unwrap());

        // Prompt: Cancel keeps open; Save Wait(false) keeps open; Save Wait(true) closes.
        let window = open_window(cx);
        let pending: Rc<RefCell<Option<oneshot::Sender<bool>>>> = Rc::new(RefCell::new(None));
        let pending_in_guard = pending.clone();
        let _view = window
            .update(cx, |_, window, cx| {
                let view = cx.new(|_| GuardView::new("editor", false));
                ext.on_view_close_request(
                    &view,
                    window,
                    cx,
                    |view, _| view.revision,
                    move |_, _, _, _| {
                        let pending = pending_in_guard.clone();
                        CloseDecision::prompt(save_prompt(), move |answer, _, cx| match answer {
                            Some(0) => {
                                let (tx, rx) = oneshot::channel();
                                *pending.borrow_mut() = Some(tx);
                                CloseOutcome::Wait(
                                    cx.spawn(async move |_| rx.await.unwrap_or(false)),
                                )
                            }
                            Some(1) => CloseOutcome::Allow,
                            _ => CloseOutcome::Cancel,
                        })
                    },
                );
                view
            })
            .unwrap();

        request_close(window, cx);
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);

        request_close(window, cx);
        cx.simulate_prompt_answer("Save");
        cx.run_until_parked();
        assert!(pending.borrow().is_some());
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);
        pending.borrow_mut().take().unwrap().send(false).unwrap();
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);

        request_close(window, cx);
        cx.simulate_prompt_answer("Save");
        cx.run_until_parked();
        assert!(pending.borrow().is_some());
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);
        deactivate_window(window, cx);
        pending.borrow_mut().take().unwrap().send(true).unwrap();
        cx.run_until_parked();
        assert!(cx.read(|cx| cx.windows().is_empty()));

        // Prompt: Discard allows and closes.
        let window = open_window(cx);
        let _view = new_view_with_prompt_guard(
            &ext,
            window,
            "editor",
            Rc::new(RefCell::new(Vec::new())),
            cx,
        );
        request_close(window, cx);
        assert!(cx.has_pending_prompt());
        deactivate_window(window, cx);
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(cx.read(|cx| cx.windows().is_empty()));

        // Direct Wait: false keeps open, true closes after task completes.
        let window = open_window(cx);
        let direct_pending: Rc<RefCell<Option<oneshot::Sender<bool>>>> =
            Rc::new(RefCell::new(None));
        let direct_in_guard = direct_pending.clone();
        let _view = window
            .update(cx, |_, window, cx| {
                let view = cx.new(|_| GuardView::new("editor", false));
                ext.on_view_close_request(
                    &view,
                    window,
                    cx,
                    |view, _| view.revision,
                    move |_, _, _, cx| {
                        let (tx, rx) = oneshot::channel();
                        *direct_in_guard.borrow_mut() = Some(tx);
                        CloseDecision::Wait(cx.spawn(async move |_, _| rx.await.unwrap_or(false)))
                    },
                );
                view
            })
            .unwrap();

        request_close(window, cx);
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);
        direct_pending
            .borrow_mut()
            .take()
            .unwrap()
            .send(false)
            .unwrap();
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);

        request_close(window, cx);
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);
        direct_pending
            .borrow_mut()
            .take()
            .unwrap()
            .send(true)
            .unwrap();
        cx.run_until_parked();
        assert!(cx.read(|cx| cx.windows().is_empty()));
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn second_view_guard_for_same_view_in_same_window_is_refused(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let ext = cx.update(|cx| Extension::new(cx, "notes").unwrap());
        let window = open_window(cx);
        let first_calls = Rc::new(Cell::new(0usize));
        let second_calls = Rc::new(Cell::new(0usize));
        let first_cb = first_calls.clone();
        let second_cb = second_calls.clone();

        let _view = window
            .update(cx, |_, window, cx| {
                let view = cx.new(|_| GuardView::new("notes", false));
                ext.on_view_close_request(
                    &view,
                    window,
                    cx,
                    |view, _| view.revision,
                    move |_, _, _, _| {
                        first_cb.set(first_cb.get() + 1);
                        CloseDecision::Cancel
                    },
                );
                ext.on_view_close_request(
                    &view,
                    window,
                    cx,
                    |view, _| view.revision,
                    move |_, _, _, _| {
                        second_cb.set(second_cb.get() + 1);
                        CloseDecision::Allow
                    },
                );
                view
            })
            .unwrap();

        assert_eq!(diagnostic_errors(trace).len(), 1);

        request_close(window, cx);
        assert_eq!(first_calls.get(), 1);
        assert_eq!(second_calls.get(), 0);
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);
    });
}

#[gpui::test]
fn extension_guard_before_and_after_view_guard_and_duplicate_extension_guard_refused(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        setup_shell(cx);
        let (alpha, beta) = cx.update(|cx| {
            (
                Extension::new(cx, "alpha").unwrap(),
                Extension::new(cx, "beta").unwrap(),
            )
        });

        // Extension guard registered before view guard.
        let first = open_window(cx);
        let alpha_calls = Rc::new(RefCell::new(Vec::new()));
        let alpha_ext_cb = alpha_calls.clone();
        cx.update(|cx| {
            alpha.on_close_request(cx, move |intent, _, _| {
                alpha_ext_cb.borrow_mut().push(("alpha:ext", intent));
                CloseDecision::Allow
            });
        });
        let _alpha_view =
            new_view_with_guard(&alpha, first, "alpha:view", true, alpha_calls.clone(), cx);

        request_close(first, cx);
        assert_eq!(
            *alpha_calls.borrow(),
            vec![
                ("alpha:ext", CloseIntent::CloseWindow),
                ("alpha:view", CloseIntent::CloseWindow),
            ]
        );
        assert!(cx.read(|cx| cx.windows().is_empty()));
        assert!(diagnostic_errors(trace).is_empty());

        // Extension guard registered after view guard; duplicate extension guard refused.
        let second = open_window(cx);
        let beta_calls = Rc::new(RefCell::new(Vec::new()));
        let beta_dup_calls = Rc::new(Cell::new(0usize));
        let beta_view =
            new_view_with_guard(&beta, second, "beta:view", false, beta_calls.clone(), cx);
        let beta_ext_cb = beta_calls.clone();
        let beta_dup_cb = beta_dup_calls.clone();
        cx.update(|cx| {
            beta.on_close_request(cx, move |intent, _, _| {
                beta_ext_cb.borrow_mut().push(("beta:ext", intent));
                CloseDecision::Allow
            });
            beta.on_close_request(cx, move |_, _, _| {
                beta_dup_cb.set(beta_dup_cb.get() + 1);
                CloseDecision::Cancel
            });
        });
        assert_eq!(diagnostic_errors(trace).len(), 1);

        request_close(second, cx);
        assert_eq!(
            *beta_calls.borrow(),
            vec![
                ("beta:ext", CloseIntent::CloseWindow),
                ("beta:view", CloseIntent::CloseWindow),
            ]
        );
        assert_eq!(beta_dup_calls.get(), 0);
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);

        beta_calls.borrow_mut().clear();
        cx.update(|cx| beta_view.update(cx, |view, _| view.allow = true));
        request_close(second, cx);
        assert_eq!(
            *beta_calls.borrow(),
            vec![
                ("beta:ext", CloseIntent::CloseWindow),
                ("beta:view", CloseIntent::CloseWindow),
            ]
        );
        assert_eq!(beta_dup_calls.get(), 0);
        assert!(cx.read(|cx| cx.windows().is_empty()));
    });
}

#[gpui::test]
fn unguarded_closing_works_before_and_after_all_view_guards_are_gone(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let quits = Rc::new(Cell::new(0usize));
        let quits_cb = quits.clone();
        cx.update(|cx| {
            cx.on_window_closed(move |cx, _| {
                if cx.windows().is_empty() {
                    quits_cb.set(quits_cb.get() + 1);
                    cx.quit();
                }
            })
            .detach();
        });

        let check_unguarded_close = |window: WindowHandle<Shell>, cx: &mut TestAppContext| {
            let id = window_id(window).as_u64().to_string();
            let smark = trace.groups().len();
            let lmark = trace.lines().len();
            request_close(window, cx);
            assert!(!cx.has_pending_prompt());
            let spans = close_request_spans_since(trace, smark);
            assert!(
                spans
                    .iter()
                    .any(|span| span.fields.get("window").map(String::as_str) == Some(&id)),
                "missing window-close-request span for {id}: {spans:#?}"
            );
            assert!(
                spans.iter().all(|span| !span.fields.contains_key("intent")),
                "unguarded close must not enter guarded intent path: {spans:#?}"
            );
            assert!(
                !has_per_guard_lines_since(trace, lmark),
                "unguarded close must not log per-guard lines"
            );
        };

        // Before any guard has ever been registered.
        let first = open_window(cx);
        let second = open_window(cx);
        check_unguarded_close(first, cx);
        assert_eq!(
            cx.read(|cx| cx.windows()),
            vec![AnyWindowHandle::from(second)]
        );
        assert_eq!(quits.get(), 0);

        let before_quits = quit_groups(trace).len();
        dispatch_quit(cx);
        assert!(!cx.has_pending_prompt());
        let quits_now = quit_groups(trace);
        assert_eq!(quits_now.len(), before_quits + 1);
        assert!(quit_logged(
            trace,
            &quits_now[before_quits],
            Level::DEBUG,
            "quitting"
        ));

        // Register a view guard, release it, then close the remaining window unguarded.
        let ext = cx.update(|cx| Extension::new(cx, "notes").unwrap());
        let calls = Rc::new(RefCell::new(Vec::new()));
        let view = new_view_with_guard(&ext, second, "notes", false, calls.clone(), cx);
        release_view(view, cx);

        let third = open_window(cx);
        check_unguarded_close(second, cx);
        assert!(calls.borrow().is_empty());
        assert_eq!(quits.get(), 0);

        let before_quits = quit_groups(trace).len();
        dispatch_quit(cx);
        assert!(!cx.has_pending_prompt());
        let quits_now = quit_groups(trace);
        assert_eq!(quits_now.len(), before_quits + 1);
        assert!(quit_logged(
            trace,
            &quits_now[before_quits],
            Level::DEBUG,
            "quitting"
        ));

        // Closing a window that holds the last view guard leaves the next close unguarded.
        let fourth = open_window(cx);
        let _guarded = new_view_with_guard(&ext, third, "notes", true, calls.clone(), cx);
        request_close(third, cx);
        assert_eq!(*calls.borrow(), vec![("notes", CloseIntent::CloseWindow)]);
        assert_eq!(
            cx.read(|cx| cx.windows()),
            vec![AnyWindowHandle::from(fourth)]
        );

        calls.borrow_mut().clear();
        check_unguarded_close(fourth, cx);
        assert!(calls.borrow().is_empty());
        assert!(cx.read(|cx| cx.windows().is_empty()));
        assert_eq!(quits.get(), 1);
        trace.assert_no_errors();
    });
}
