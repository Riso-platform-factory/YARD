//! #81 B logging acceptance tests, isolated in their own binary for 20x flake runs.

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
use yard_test::{Trace, TraceGroup, TraceLine, capture_logs};

yard_test::install_before_main!();

const PRIVATE_MEANING: &str = "PRIVATE_REVISION_MEANING_81B";
const PRIVATE_DETAIL: &str = "PRIVATE_PROMPT_DETAIL_81B";
const PRIVATE_KEEP: &str = "PRIVATE_KEEP_81B";
const PRIVATE_DISCARD: &str = "PRIVATE_DISCARD_81B";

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
    assert!(!visual.simulate_close());
    visual.run_until_parked();
}

fn dispatch_quit(cx: &TestAppContext) {
    cx.update(|cx| cx.dispatch_action(&Quit));
    cx.run_until_parked();
}

fn window_id(window: WindowHandle<Shell>) -> WindowId {
    AnyWindowHandle::from(window).window_id()
}

fn private_prompt() -> Prompt {
    Prompt::new(
        PromptLevel::Warning,
        PRIVATE_MEANING,
        &[PRIVATE_KEEP, PRIVATE_DISCARD],
    )
    .detail(PRIVATE_DETAIL)
}

fn group_chain(trace: &Trace, line: &TraceLine) -> Vec<TraceGroup> {
    let groups: BTreeMap<u64, TraceGroup> = trace
        .groups()
        .into_iter()
        .map(|group| (group.id, group))
        .collect();
    let mut chain = Vec::new();
    let mut current = line.group;
    while let Some(id) = current {
        let Some(group) = groups.get(&id) else {
            break;
        };
        chain.push(group.clone());
        current = group.parent;
    }
    chain
}

fn field_on_line_or_enclosing(trace: &Trace, line: &TraceLine, key: &str) -> Option<String> {
    if let Some(value) = line.fields.get(key) {
        return Some(value.clone());
    }
    group_chain(trace, line)
        .into_iter()
        .find_map(|group| group.fields.get(key).cloned())
}

#[gpui::test]
fn revision_changed_logs_debug_with_window_extension_round_and_no_meaning(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let first = open_window(cx);
        let second = open_window(cx);
        let first_id = window_id(first);
        let second_id = window_id(second);
        let first_id_str = first_id.as_u64().to_string();
        activate(first, cx);
        assert_eq!(
            cx.read(|cx| cx.active_window()),
            Some(AnyWindowHandle::from(first))
        );

        let revisions = Rc::new(RefCell::new(BTreeMap::from([
            (first_id, 100u64),
            (second_id, 200u64),
        ])));
        let rev_reader = revisions.clone();
        let rev_in_guard = revisions.clone();
        cx.update(move |cx| {
            let ext = Extension::new(cx, "alpha").unwrap();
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
                    let current = rev_in_guard.borrow().get(&id).copied().unwrap_or(0);
                    if current == 100 {
                        CloseDecision::Allow
                    } else {
                        CloseDecision::prompt(private_prompt(), |answer, _, _| match answer {
                            Some(1) => CloseOutcome::Allow,
                            _ => CloseOutcome::Cancel,
                        })
                    }
                },
            );
        });

        // 1. Multi-window quit: A allowed at 100, changes to 101 while B prompts.
        let before_quit = trace.lines().len();
        dispatch_quit(cx);
        assert!(cx.has_pending_prompt());
        revisions.borrow_mut().insert(first_id, 101);
        cx.simulate_prompt_answer(PRIVATE_DISCARD);
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer(PRIVATE_DISCARD);
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());

        let quit_lines = &trace.lines()[before_quit..];
        let quit_rev_changes: Vec<_> = quit_lines
            .iter()
            .filter(|line| line.level == Level::DEBUG && line.message == "revision changed")
            .collect();
        assert_eq!(
            quit_rev_changes.len(),
            1,
            "expected one DEBUG `revision changed` line during quit: {quit_lines:#?}"
        );
        let line = quit_rev_changes[0];
        let chain = group_chain(trace, line);
        assert!(
            chain.iter().any(|group| group.name == "app-quit"),
            "`revision changed` during quit must be inside `app-quit`: line={line:#?}, chain={chain:#?}"
        );
        assert_eq!(
            field_on_line_or_enclosing(trace, line, "window").as_deref(),
            Some(first_id_str.as_str()),
            "`revision changed` must record the changed window: line={line:#?}, chain={chain:#?}"
        );
        assert_eq!(
            line.fields.get("extension").map(String::as_str),
            Some("alpha"),
            "`revision changed` must record the extension: {line:#?}"
        );
        let round: usize = line
            .fields
            .get("round")
            .unwrap_or_else(|| panic!("`revision changed` must record `round`: {line:#?}"))
            .parse()
            .unwrap_or_else(|err| panic!("`round` must be an integer ({err}): {line:#?}"));
        assert!(round >= 1, "`round` must be >= 1: {line:#?}");

        // 2. Single-window close: revision changes during its own prompt.
        let third = open_window(cx);
        let third_id = window_id(third);
        let third_id_str = third_id.as_u64().to_string();
        revisions.borrow_mut().insert(third_id, 300);

        let before_close = trace.lines().len();
        request_close(third, cx);
        assert!(cx.has_pending_prompt());
        revisions.borrow_mut().insert(third_id, 301);
        cx.simulate_prompt_answer(PRIVATE_DISCARD);
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer(PRIVATE_DISCARD);
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());

        let close_lines = &trace.lines()[before_close..];
        let close_rev_changes: Vec<_> = close_lines
            .iter()
            .filter(|line| line.level == Level::DEBUG && line.message == "revision changed")
            .collect();
        assert_eq!(
            close_rev_changes.len(),
            1,
            "expected one DEBUG `revision changed` line during single-window close: {close_lines:#?}"
        );
        let close_line = close_rev_changes[0];
        let close_chain = group_chain(trace, close_line);
        assert!(
            close_chain
                .iter()
                .any(|group| group.name == "window-close-request"),
            "`revision changed` during close must be inside `window-close-request`: {close_chain:#?}"
        );
        assert_eq!(
            field_on_line_or_enclosing(trace, close_line, "window").as_deref(),
            Some(third_id_str.as_str()),
            "`revision changed` must record the window: line={close_line:#?}, chain={close_chain:#?}"
        );
        assert_eq!(
            close_line.fields.get("extension").map(String::as_str),
            Some("alpha"),
            "`revision changed` must record the extension: {close_line:#?}"
        );
        let close_round: usize = close_line
            .fields
            .get("round")
            .unwrap_or_else(|| panic!("`revision changed` must record `round`: {close_line:#?}"))
            .parse()
            .unwrap_or_else(|err| panic!("`round` must be an integer ({err}): {close_line:#?}"));
        assert!(close_round >= 1, "`round` must be >= 1: {close_line:#?}");

        // 3. No revision meaning or private prompt text ever reaches logs or trace.
        let captured = format!(
            "{:?} {:?} {:?}",
            trace.groups(),
            trace.lines(),
            trace.records()
        );
        for private in [
            PRIVATE_MEANING,
            PRIVATE_DETAIL,
            PRIVATE_KEEP,
            PRIVATE_DISCARD,
        ] {
            assert!(
                !captured.contains(private),
                "private prompt/revision text leaked into logs: {private}: {captured}"
            );
        }
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn round_limit_logs_info_windows_keep_changing_and_increasing_rounds(cx: &mut TestAppContext) {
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
        let calls = Rc::new(Cell::new(0usize));

        let rev_reader = revisions.clone();
        let rev_in_guard = revisions.clone();
        let calls_in_guard = calls.clone();
        cx.update(move |cx| {
            let ext = Extension::new(cx, "alpha").unwrap();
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
                        return CloseDecision::Wait(cx.spawn(async move |_| {
                            if count <= CAP {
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

        let quits: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "app-quit")
            .collect();
        assert_eq!(quits.len(), 1);
        let quit_lines = trace.lines_in(&quits[0]);
        assert!(
            quit_lines
                .iter()
                .any(|line| line.level == Level::INFO && line.message == "windows keep changing"),
            "round limit must log INFO `windows keep changing` in `app-quit`: {quit_lines:#?}"
        );
        assert!(
            quit_lines
                .iter()
                .any(|line| line.level == Level::INFO && line.message == "cancelled"),
            "round limit must cancel `app-quit`: {quit_lines:#?}"
        );
        assert!(
            !quit_lines
                .iter()
                .any(|line| line.level == Level::DEBUG && line.message == "quitting"),
            "round limit must not quit: {quit_lines:#?}"
        );

        let rounds: Vec<usize> = trace
            .lines()
            .into_iter()
            .filter(|line| line.level == Level::DEBUG && line.message == "revision changed")
            .map(|line| {
                assert_eq!(
                    line.fields.get("extension").map(String::as_str),
                    Some("alpha")
                );
                assert!(field_on_line_or_enclosing(trace, &line, "window").is_some());
                line.fields
                    .get("round")
                    .unwrap_or_else(|| panic!("missing `round` on {line:#?}"))
                    .parse::<usize>()
                    .unwrap_or_else(|err| panic!("invalid `round` ({err}) on {line:#?}"))
            })
            .collect();
        assert!(
            rounds.len() >= 2,
            "expected multiple `revision changed` debug lines before round limit: {rounds:?}"
        );
        assert!(
            rounds.windows(2).all(|pair| pair[0] <= pair[1]),
            "rounds must be non-decreasing: {rounds:?}"
        );
        assert!(
            rounds.first().unwrap() < rounds.last().unwrap(),
            "round numbers must advance across rounds: {rounds:?}"
        );
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn register_with_revision_logs_debug_and_duplicate_logs_error(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);

        let ext = cx.update(|cx| {
            let ext = Extension::new(cx, "alpha").unwrap();
            ext.on_close_request_with_revision(cx, |_, _| 0, |_, _, _| CloseDecision::Allow);
            ext
        });
        let register_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| {
                group.name == "close-guard-register"
                    && group.fields.get("extension").map(String::as_str) == Some("alpha")
            })
            .collect();
        assert_eq!(register_groups.len(), 1, "{register_groups:#?}");
        assert!(
            trace
                .lines_in(&register_groups[0])
                .iter()
                .any(|line| line.level == Level::DEBUG && line.message == "registered"),
            "expected DEBUG `registered`: {:#?}",
            trace.lines_in(&register_groups[0])
        );
        trace.assert_no_errors();

        // Duplicate registration emits one diagnostic ERROR.
        cx.update(|cx| {
            let ext = ext.clone();
            ext.on_close_request_with_revision(cx, |_, _| 1, |_, _, _| CloseDecision::Cancel);
        });
        let errors: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.level == log::Level::Error)
            .collect();
        assert_eq!(errors.len(), 1, "{errors:#?}");
    });
}
