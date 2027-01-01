use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, PromptLevel, TestAppContext, VisualTestContext, WindowHandle, WindowOptions,
    px, size,
};
use std::{cell::RefCell, collections::BTreeMap, fmt::Write as _, rc::Rc};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell::{
    CloseDecision, CloseOutcome, Extension, Prompt, Quit, Shell, bind_default_keys, handle_quit,
    new_shell,
};

yard_log_capture::install_before_main!();

fn errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_shell") && record.level == log::Level::Error
        })
        .map(|record| record.message)
        .collect()
}

fn format_group(group: &TraceGroup) -> String {
    let mut text = group.name.clone();
    for (key, value) in &group.fields {
        write!(text, " {key}={}", value.trim_matches('"')).unwrap();
    }
    text
}

fn group_labels(groups: &[TraceGroup]) -> BTreeMap<u64, String> {
    groups
        .iter()
        .map(|group| (group.id, format_group(group)))
        .collect()
}

fn ancestor_stack(groups_by_id: &BTreeMap<u64, &TraceGroup>, id: u64) -> Vec<String> {
    let mut stack = Vec::new();
    let mut current = Some(id);
    while let Some(cur) = current {
        let Some(group) = groups_by_id.get(&cur) else {
            break;
        };
        stack.push(format_group(group));
        current = group.parent;
    }
    stack.reverse();
    stack
}

#[derive(Clone, Debug)]
struct RecordedEvent {
    stack: Vec<String>,
    level: tracing::Level,
    fields: String,
}

impl RecordedEvent {
    fn group(&self) -> &str {
        self.stack.last().map(String::as_str).unwrap_or("none")
    }
}

struct Marks {
    groups: usize,
    lines: usize,
    records: usize,
}

impl Marks {
    fn now(trace: &Trace) -> Self {
        Self {
            groups: trace.groups().len(),
            lines: trace.lines().len(),
            records: trace.records().len(),
        }
    }
}

fn events_since(trace: &Trace, marks: &Marks) -> Vec<RecordedEvent> {
    let all_groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = all_groups.iter().map(|g| (g.id, g)).collect();
    let mut merged: Vec<(u64, RecordedEvent)> = Vec::new();
    for line in &trace.lines()[marks.lines..] {
        if !line.target.starts_with("yard_shell") {
            continue;
        }
        let mut fields = String::new();
        if !line.message.is_empty() {
            write!(fields, " message={}", line.message).unwrap();
        }
        for (key, value) in &line.fields {
            write!(fields, " {key}={}", value.trim_matches('"')).unwrap();
        }
        let stack = line
            .group
            .map(|id| ancestor_stack(&by_id, id))
            .unwrap_or_default();
        merged.push((
            line.order,
            RecordedEvent {
                stack,
                level: line.level,
                fields,
            },
        ));
    }
    for record in &trace.records()[marks.records..] {
        if !record.target.starts_with("yard_shell") {
            continue;
        }
        let level = match record.level {
            log::Level::Error => tracing::Level::ERROR,
            log::Level::Warn => tracing::Level::WARN,
            log::Level::Info => tracing::Level::INFO,
            log::Level::Debug => tracing::Level::DEBUG,
            log::Level::Trace => tracing::Level::TRACE,
        };
        let stack = record
            .group
            .map(|id| ancestor_stack(&by_id, id))
            .unwrap_or_default();
        merged.push((
            record.order,
            RecordedEvent {
                stack,
                level,
                fields: format!(" message={}", record.message),
            },
        ));
    }
    merged.sort_by_key(|(order, _)| *order);
    merged.into_iter().map(|(_, event)| event).collect()
}

fn stacks_since(trace: &Trace, marks: &Marks) -> Vec<Vec<String>> {
    let all_groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = all_groups.iter().map(|g| (g.id, g)).collect();
    let _ = group_labels(&all_groups);
    all_groups[marks.groups..]
        .iter()
        .filter(|group| group.target.starts_with("yard_shell"))
        .map(|group| {
            assert!(group.entered, "expected group to be entered: {group:#?}");
            ancestor_stack(&by_id, group.id)
        })
        .collect()
}

fn open_window(app: &mut TestAppContext) -> WindowHandle<Shell> {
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
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    window
}

fn activate(window: WindowHandle<Shell>, app: &mut TestAppContext) {
    window
        .update(app, |_, window, _| window.activate_window())
        .unwrap();
    app.run_until_parked();
}

fn request_close(window: WindowHandle<Shell>, app: &TestAppContext) {
    let mut visual = VisualTestContext::from_window(window.into(), app);
    assert!(!visual.simulate_close());
    visual.run_until_parked();
}

fn dispatch_quit(app: &TestAppContext) {
    app.update(|cx| cx.dispatch_action(&Quit));
    app.run_until_parked();
}

fn is_close_request_span(label: &str, window_id: u64, intent_substring: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    label.starts_with("window-close-request")
        && label.contains(&format!("window={window_id}"))
        && lower.contains("intent=")
        && lower.contains(intent_substring)
}

fn is_edited_span(label: &str, window_id: u64, extension: &str, edited: bool) -> bool {
    label.starts_with("window-edited")
        && label.contains(&format!("window={window_id}"))
        && label.contains(&format!("extension={extension}"))
        && label.contains(&format!("edited={edited}"))
}

#[derive(Clone, Copy)]
enum BetaMode {
    Cancel,
    PromptThenWait,
    PromptSecondCancelFirst,
    Allow,
}

// Verifies every logging group, field, and level in
// `docs/src/development/close-guard.md`.
#[gpui::test]
fn close_guard_logging_covers_the_contract_rows(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            handle_quit(cx);
        });

        let (alpha, beta) = app.update(|cx| {
            (
                Extension::new(cx, "alpha").unwrap(),
                Extension::new(cx, "beta").unwrap(),
            )
        });

        // 1. `close-guard-register{extension}`: `DEBUG` registered; `ERROR`
        // for a second guard of the same extension.
        let marks = Marks::now(trace);
        let alpha_reg = alpha.clone();
        app.update(move |cx| {
            alpha_reg.on_close_request(cx, |_, _, _| CloseDecision::Allow);
        });
        let stacks = stacks_since(trace, &marks);
        let events = events_since(trace, &marks);
        assert!(
            stacks.iter().any(|stack| {
                stack.last().is_some_and(|span| {
                    span.starts_with("close-guard-register") && span.contains("extension=alpha")
                })
            }),
            "missing `close-guard-register{{extension=alpha}}`: {stacks:#?}"
        );
        assert!(
            events.iter().any(|event| {
                event.group().starts_with("close-guard-register")
                    && event.group().contains("extension=alpha")
                    && event.level == tracing::Level::DEBUG
                    && event.fields.contains("registered")
            }),
            "missing `DEBUG registered` in `close-guard-register`: {events:#?}"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));

        // Second guard for `alpha` logs exactly one `ERROR` inside `close-guard-register`.
        let marks = Marks::now(trace);
        let alpha_dup = alpha.clone();
        app.update(move |cx| {
            alpha_dup.on_close_request(cx, |_, _, _| CloseDecision::Cancel);
        });
        let events = events_since(trace, &marks);
        assert_eq!(errors(trace).len(), 1, "{:?}", errors(trace));
        let duplicate_errors: Vec<_> = events
            .iter()
            .filter(|event| event.level == tracing::Level::ERROR)
            .collect();
        assert_eq!(
            duplicate_errors.len(),
            1,
            "second guard registration must emit exactly one `ERROR` in the trace: {events:#?}"
        );
        assert!(
            duplicate_errors[0]
                .group()
                .starts_with("close-guard-register")
                && duplicate_errors[0].group().contains("extension=alpha"),
            "duplicate-guard `ERROR` must be inside `close-guard-register{{extension=alpha}}`: {events:#?}"
        );

        let first = open_window(&mut app);
        let second = open_window(&mut app);
        let first_id = AnyWindowHandle::from(first).window_id().as_u64();
        let second_id = AnyWindowHandle::from(second).window_id().as_u64();
        let first_handle = AnyWindowHandle::from(first);
        let second_handle = AnyWindowHandle::from(second);

        // Register `beta`'s guard (behaviour switched by `mode`).
        let mode = Rc::new(RefCell::new(BetaMode::Cancel));
        let wait_tx: Rc<RefCell<Option<oneshot::Sender<bool>>>> = Rc::new(RefCell::new(None));
        let mode_in_guard = mode.clone();
        let wait_in_guard = wait_tx.clone();
        let beta_reg = beta.clone();
        app.update(move |cx| {
            beta_reg.on_close_request(cx, move |_, window, _| match *mode_in_guard.borrow() {
                BetaMode::Cancel => CloseDecision::Cancel,
                BetaMode::PromptThenWait => {
                    let wait = wait_in_guard.clone();
                    CloseDecision::prompt(
                        Prompt::new(PromptLevel::Warning, "Save changes?", &["Save", "Cancel"]),
                        move |answer, _, cx| match answer {
                            Some(0) => {
                                let (tx, rx) = oneshot::channel::<bool>();
                                *wait.borrow_mut() = Some(tx);
                                CloseOutcome::Wait(
                                    cx.spawn(async move |_| rx.await.unwrap_or(false)),
                                )
                            }
                            _ => CloseOutcome::Cancel,
                        },
                    )
                }
                BetaMode::PromptSecondCancelFirst => {
                    if window.window_handle() == second_handle {
                        CloseDecision::prompt(
                            Prompt::new(PromptLevel::Warning, "Quit?", &["Allow", "Cancel"]),
                            |answer, _, _| match answer {
                                Some(0) => CloseOutcome::Allow,
                                _ => CloseOutcome::Cancel,
                            },
                        )
                    } else if window.window_handle() == first_handle {
                        CloseDecision::Cancel
                    } else {
                        CloseDecision::Allow
                    }
                }
                BetaMode::Allow => CloseDecision::Allow,
            });
        });
        assert_eq!(errors(trace).len(), 1, "{:?}", errors(trace));

        // 2. `window-edited{window, extension, edited}`: `DEBUG` when the
        // window's combined state changes, `TRACE` otherwise.
        let set_edited = move |ext: &Extension, edited: bool, app: &mut TestAppContext| {
            let ext = ext.clone();
            AnyWindowHandle::from(first)
                .update(app, move |_, window, cx| {
                    ext.set_window_edited(window, edited, cx);
                })
                .unwrap();
        };

        // Combined state changes: false -> true (`DEBUG`).
        let marks = Marks::now(trace);
        set_edited(&alpha, true, &mut app);
        let events = events_since(trace, &marks);
        assert!(
            events.iter().any(move |event| {
                is_edited_span(event.group(), first_id, "alpha", true)
                    && event.level == tracing::Level::DEBUG
            }),
            "expected `DEBUG` in `window-edited` when combined state changes to true: {events:#?}"
        );

        // Combined state unchanged: true -> true (`TRACE`, no `DEBUG`).
        let marks = Marks::now(trace);
        set_edited(&beta, true, &mut app);
        let events = events_since(trace, &marks);
        assert!(
            events.iter().any(move |event| {
                is_edited_span(event.group(), first_id, "beta", true)
                    && event.level == tracing::Level::TRACE
            }),
            "expected `TRACE` in `window-edited` when combined state stays true: {events:#?}"
        );
        assert!(
            !events.iter().any(move |event| {
                is_edited_span(event.group(), first_id, "beta", true)
                    && event.level == tracing::Level::DEBUG
            }),
            "unchanged combined state must not log `DEBUG`: {events:#?}"
        );

        // Combined state unchanged: true -> true when alpha clears (`TRACE`, no `DEBUG`).
        let marks = Marks::now(trace);
        set_edited(&alpha, false, &mut app);
        let events = events_since(trace, &marks);
        assert!(
            events.iter().any(move |event| {
                is_edited_span(event.group(), first_id, "alpha", false)
                    && event.level == tracing::Level::TRACE
            }),
            "expected `TRACE` in `window-edited` when alpha clears while beta keeps edited: {events:#?}"
        );
        assert!(
            !events.iter().any(move |event| {
                is_edited_span(event.group(), first_id, "alpha", false)
                    && event.level == tracing::Level::DEBUG
            }),
            "unchanged combined state must not log `DEBUG`: {events:#?}"
        );

        // Combined state changes: true -> false when beta clears (`DEBUG`).
        let marks = Marks::now(trace);
        set_edited(&beta, false, &mut app);
        let events = events_since(trace, &marks);
        assert!(
            events.iter().any(move |event| {
                is_edited_span(event.group(), first_id, "beta", false)
                    && event.level == tracing::Level::DEBUG
            }),
            "expected `DEBUG` in `window-edited` when combined state changes to false: {events:#?}"
        );

        // 3a. `window-close-request{window, intent}` with `DEBUG` per guard
        // (`allowed`, `cancelled`) and `INFO` `cancelled` naming the extension.
        *mode.borrow_mut() = BetaMode::Cancel;
        let marks = Marks::now(trace);
        request_close(first, &app);
        let stacks = stacks_since(trace, &marks);
        let events = events_since(trace, &marks);
        assert!(
            stacks.iter().any(move |stack| stack
                .last()
                .is_some_and(move |span| is_close_request_span(span, first_id, "close"))),
            "missing `window-close-request{{window={first_id}, intent=...}}`: {stacks:#?}"
        );
        assert!(
            events.iter().any(move |event| {
                is_close_request_span(event.group(), first_id, "close")
                    && event.level == tracing::Level::DEBUG
                    && event.fields.contains("allowed")
            }),
            "missing `DEBUG allowed` in `window-close-request`: {events:#?}"
        );
        assert!(
            events.iter().any(move |event| {
                is_close_request_span(event.group(), first_id, "close")
                    && event.level == tracing::Level::DEBUG
                    && event.fields.contains("cancelled")
            }),
            "missing `DEBUG cancelled` in `window-close-request`: {events:#?}"
        );
        assert!(
            events.iter().any(move |event| {
                is_close_request_span(event.group(), first_id, "close")
                    && event.level == tracing::Level::INFO
                    && event.fields.contains("cancelled")
                    && event.fields.contains("beta")
            }),
            "missing `INFO cancelled` naming `beta` in `window-close-request`: {events:#?}"
        );

        // 3b. `DEBUG prompted`, `INFO already in progress`, and `DEBUG waiting`.
        *mode.borrow_mut() = BetaMode::PromptThenWait;
        let marks = Marks::now(trace);
        request_close(first, &app);
        assert!(app.has_pending_prompt());
        let events = events_since(trace, &marks);
        assert!(
            events.iter().any(move |event| {
                is_close_request_span(event.group(), first_id, "close")
                    && event.level == tracing::Level::DEBUG
                    && event.fields.contains("prompted")
            }),
            "missing `DEBUG prompted` in `window-close-request`: {events:#?}"
        );

        let repeat_marks = Marks::now(trace);
        request_close(first, &app);
        let repeat_events = events_since(trace, &repeat_marks);
        assert!(
            repeat_events.iter().any(move |event| {
                is_close_request_span(event.group(), first_id, "close")
                    && event.level == tracing::Level::INFO
                    && event.fields.contains("already in progress")
            }),
            "missing `INFO already in progress` for repeated window close: {repeat_events:#?}"
        );

        let quit_during_close_marks = Marks::now(trace);
        dispatch_quit(&app);
        let quit_during_close_events = events_since(trace, &quit_during_close_marks);
        assert!(
            quit_during_close_events.iter().any(|event| {
                event.group().starts_with("app-quit")
                    && event.level == tracing::Level::INFO
                    && event.fields.contains("a close is in progress")
            }),
            "missing `INFO a close is in progress` for Quit during close: {quit_during_close_events:#?}"
        );

        let wait_marks = Marks::now(trace);
        app.simulate_prompt_answer("Save");
        app.run_until_parked();
        let wait_events = events_since(trace, &wait_marks);
        assert!(
            wait_events.iter().any(move |event| {
                is_close_request_span(event.group(), first_id, "close")
                    && event.level == tracing::Level::DEBUG
                    && event.fields.contains("waiting")
            }),
            "missing `DEBUG waiting` in `window-close-request`: {wait_events:#?}"
        );
        // Resolve the wait as `false` so `first` stays open for the quit checks.
        wait_tx.borrow_mut().take().unwrap().send(false).unwrap();
        app.run_until_parked();
        assert_eq!(app.read(|cx| cx.windows().len()), 2);

        // 4a. `app-quit` surrounds the guard pass over both windows with
        // `windows=2`, logs `INFO already in progress` for a repeated quit,
        // and ends `cancelled` when a window cancels.
        activate(second, &mut app);
        *mode.borrow_mut() = BetaMode::PromptSecondCancelFirst;
        let marks = Marks::now(trace);
        dispatch_quit(&app);
        assert!(app.has_pending_prompt());

        let repeat_quit_marks = Marks::now(trace);
        dispatch_quit(&app);
        let repeat_quit_events = events_since(trace, &repeat_quit_marks);
        assert!(
            repeat_quit_events.iter().any(|event| {
                event.group().starts_with("app-quit")
                    && event.level == tracing::Level::INFO
                    && event.fields.contains("already in progress")
            }),
            "missing `INFO already in progress` for repeated Quit: {repeat_quit_events:#?}"
        );

        app.simulate_prompt_answer("Allow");
        app.run_until_parked();
        let stacks = stacks_since(trace, &marks);
        let events = events_since(trace, &marks);

        let has_windows_two = stacks.iter().any(|stack| {
            stack
                .iter()
                .any(|span| span.starts_with("app-quit") && span.contains("windows=2"))
        }) || events.iter().any(|event| {
            event.group().starts_with("app-quit") && event.fields.contains("windows=2")
        });
        assert!(
            has_windows_two,
            "`app-quit` must record `windows=2`: spans={stacks:#?}, events={events:#?}"
        );

        for window_id in [second_id, first_id] {
            assert!(
                stacks.iter().any(move |stack| {
                    stack.iter().any(|span| span.starts_with("app-quit"))
                        && stack
                            .last()
                            .is_some_and(move |span| is_close_request_span(span, window_id, "quit"))
                }),
                "`app-quit` must surround `window-close-request{{window={window_id}, intent=quit}}`: {stacks:#?}"
            );
        }
        assert!(
            events.iter().any(|event| {
                event.group().starts_with("app-quit")
                    && matches!(event.level, tracing::Level::INFO | tracing::Level::DEBUG)
                    && event.fields.contains("cancelled")
            }),
            "cancelled `app-quit` must log `cancelled`: {events:#?}"
        );
        assert!(
            !events.iter().any(|event| {
                event.group().starts_with("app-quit") && event.fields.contains("quitting")
            }),
            "cancelled `app-quit` must not log `quitting`: {events:#?}"
        );

        // 4b. `app-quit` ends `quitting` when every window allows.
        *mode.borrow_mut() = BetaMode::Allow;
        let marks = Marks::now(trace);
        dispatch_quit(&app);
        let stacks = stacks_since(trace, &marks);
        let events = events_since(trace, &marks);
        let has_windows_two = stacks.iter().any(|stack| {
            stack
                .iter()
                .any(|span| span.starts_with("app-quit") && span.contains("windows=2"))
        }) || events.iter().any(|event| {
            event.group().starts_with("app-quit") && event.fields.contains("windows=2")
        });
        assert!(
            has_windows_two,
            "`app-quit` must record `windows=2`: spans={stacks:#?}, events={events:#?}"
        );
        assert!(
            events.iter().any(|event| {
                event.group().starts_with("app-quit")
                    && matches!(event.level, tracing::Level::INFO | tracing::Level::DEBUG)
                    && event.fields.contains("quitting")
            }),
            "allowed `app-quit` must log `quitting`: {events:#?}"
        );
        assert!(
            !events.iter().any(|event| {
                event.group().starts_with("app-quit") && event.fields.contains("cancelled")
            }),
            "allowed `app-quit` must not log `cancelled`: {events:#?}"
        );

        // Only the intentional duplicate-registration error occurred.
        assert_eq!(errors(trace).len(), 1, "{:?}", errors(trace));
    });
}
