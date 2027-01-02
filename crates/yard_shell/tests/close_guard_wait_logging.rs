use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, Modifiers, TestAppContext, VisualTestContext, WindowHandle, WindowOptions,
    point, px, size,
};
use std::{cell::RefCell, collections::BTreeMap, fmt::Write as _, rc::Rc, time::Duration};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell::{
    CloseDecision, Extension, Quit, Shell, bind_default_keys, handle_quit, has_toast, new_shell,
};

yard_log_capture::install_before_main!();

const WAIT_NOTICE_DELAY: Duration = Duration::from_secs(5);

struct RecordedEvent {
    group: String,
    level: tracing::Level,
    message: String,
    fields: BTreeMap<String, String>,
}

fn format_group(group: &TraceGroup) -> String {
    let mut text = group.name.clone();
    for (key, value) in &group.fields {
        write!(text, " {key}={}", value.trim_matches('"')).unwrap();
    }
    text
}

struct Marks {
    lines: usize,
    records: usize,
}

impl Marks {
    fn now(trace: &Trace) -> Self {
        Self {
            lines: trace.lines().len(),
            records: trace.records().len(),
        }
    }
}

fn events_since(trace: &Trace, marks: &Marks) -> Vec<RecordedEvent> {
    let groups: BTreeMap<u64, String> = trace
        .groups()
        .into_iter()
        .map(|g| (g.id, format_group(&g)))
        .collect();
    let mut events = Vec::new();
    for line in &trace.lines()[marks.lines..] {
        if !line.target.starts_with("yard_shell") {
            continue;
        }
        let group = line
            .group
            .and_then(|id| groups.get(&id))
            .cloned()
            .unwrap_or_default();
        events.push(RecordedEvent {
            group,
            level: line.level,
            message: line.message.clone(),
            fields: line
                .fields
                .iter()
                .map(|(k, v)| (k.clone(), v.trim_matches('"').to_owned()))
                .collect(),
        });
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
        let group = record
            .group
            .and_then(|id| groups.get(&id))
            .cloned()
            .unwrap_or_default();
        events.push(RecordedEvent {
            group,
            level,
            message: record.message.clone(),
            fields: BTreeMap::new(),
        });
    }
    events
}

fn is_close_request_group(group: &str, window_id: u64, intent: &str) -> bool {
    let lower = group.to_ascii_lowercase();
    group.starts_with("window-close-request")
        && group.contains(&format!("window={window_id}"))
        && lower.contains("intent=")
        && lower.contains(intent)
}

fn assert_no_warn_or_error(events: &[RecordedEvent]) {
    let bad: Vec<_> = events
        .iter()
        .filter(|event| matches!(event.level, tracing::Level::WARN | tracing::Level::ERROR))
        .map(|event| format!("{} {:?} {}", event.group, event.level, event.message))
        .collect();
    assert!(bad.is_empty(), "unexpected WARN/ERROR events: {bad:#?}");
}

fn open_window(app: &mut TestAppContext) -> WindowHandle<Shell> {
    let open = app.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    app.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    app.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    app.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    let mut visual = VisualTestContext::from_window(window.into(), app);
    visual.update(|window, _| window.activate_window());
    visual.simulate_mouse_move(point(px(10.), px(10.)), None, Modifiers::default());
    draw(window, app);
    window
}

fn draw(window: WindowHandle<Shell>, app: &mut TestAppContext) {
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    app.run_until_parked();
}

fn click_action(window: WindowHandle<Shell>, app: &mut TestAppContext) {
    draw(window, app);
    let mut visual = VisualTestContext::from_window(window.into(), app);
    let bounds = visual
        .debug_bounds("TOAST-ACTION")
        .expect("TOAST-ACTION bounds");
    visual.simulate_click(bounds.center(), Modifiers::default());
    app.run_until_parked();
}

fn verify_wait_logging(
    app: &mut TestAppContext,
    trace: &Trace,
    intent: &str,
    trigger: impl FnOnce(WindowHandle<Shell>, &mut TestAppContext),
    senders: &Rc<RefCell<Vec<oneshot::Sender<bool>>>>,
) {
    let window = open_window(app);
    let window_id = AnyWindowHandle::from(window).window_id().as_u64();
    let marks = Marks::now(trace);

    trigger(window, app);
    app.executor().advance_clock(WAIT_NOTICE_DELAY);
    app.run_until_parked();
    assert!(
        AnyWindowHandle::from(window)
            .update(app, |_, window, cx| has_toast(window, cx))
            .unwrap(),
        "expected close-wait toast for {intent}"
    );

    let shown_events = events_since(trace, &marks);
    assert_no_warn_or_error(&shown_events);
    assert!(
        shown_events.iter().any(|event| {
            is_close_request_group(&event.group, window_id, intent)
                && event.level == tracing::Level::DEBUG
                && event.message.contains("still waiting")
                && event.fields.get("extension").map(String::as_str) == Some("notes")
        }),
        "missing DEBUG 'still waiting' with extension=notes inside window-close-request ({intent})"
    );

    let action_marks = Marks::now(trace);
    click_action(window, app);
    let action_events = events_since(trace, &action_marks);
    assert_no_warn_or_error(&action_events);
    assert!(
        action_events.iter().any(|event| {
            is_close_request_group(&event.group, window_id, intent)
                && event.level == tracing::Level::INFO
                && event.message.contains("not waited for")
                && event.fields.get("extension").map(String::as_str) == Some("notes")
        }),
        "missing INFO 'not waited for' with extension=notes inside window-close-request ({intent})"
    );

    senders.borrow_mut().remove(0).send(false).unwrap();
    app.run_until_parked();
}

#[gpui::test]
fn close_guard_wait_logs_still_waiting_and_not_waited_for(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut close_app = cx.new_app();
        let senders: Rc<RefCell<Vec<oneshot::Sender<bool>>>> = Rc::new(RefCell::new(Vec::new()));
        let in_guard = senders.clone();
        close_app.update(move |cx| {
            yard_settings::init(cx);
            yard_i18n::init(cx);
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));
            yard_ui::init(cx);
            cx.set_reduce_motion(true);
            bind_default_keys(cx);
            handle_quit(cx);
            let ext = Extension::new(cx, "notes").unwrap();
            ext.on_close_request(cx, move |_, _, cx| {
                let (tx, rx) = oneshot::channel::<bool>();
                in_guard.borrow_mut().push(tx);
                CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
            });
        });

        verify_wait_logging(
            &mut close_app,
            trace,
            "close",
            |window, app| {
                let mut visual = VisualTestContext::from_window(window.into(), app);
                assert!(!visual.simulate_close());
                visual.run_until_parked();
            },
            &senders,
        );

        let mut quit_app = cx.new_app();
        let senders: Rc<RefCell<Vec<oneshot::Sender<bool>>>> = Rc::new(RefCell::new(Vec::new()));
        let in_guard = senders.clone();
        quit_app.update(move |cx| {
            yard_settings::init(cx);
            yard_i18n::init(cx);
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));
            yard_ui::init(cx);
            cx.set_reduce_motion(true);
            bind_default_keys(cx);
            handle_quit(cx);
            let ext = Extension::new(cx, "notes").unwrap();
            ext.on_close_request(cx, move |_, _, cx| {
                let (tx, rx) = oneshot::channel::<bool>();
                in_guard.borrow_mut().push(tx);
                CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
            });
        });

        verify_wait_logging(
            &mut quit_app,
            trace,
            "quit",
            |_, app| {
                app.update(|cx| cx.dispatch_action(&Quit));
                app.run_until_parked();
            },
            &senders,
        );
    });
}
