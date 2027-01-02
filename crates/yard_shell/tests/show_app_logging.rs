//! Lifecycle trace and diagnostic log tests for showing the application.

use gpui::{AnyWindowHandle, TestAppContext, VisualTestContext, WindowOptions};
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine};
use yard_shell as shell;

yard_log_capture::install_before_main!();

#[derive(Default)]
struct StepCursor {
    groups: usize,
    lines: usize,
    records: usize,
}

impl StepCursor {
    fn take(&mut self, trace: &Trace) -> (Vec<TraceGroup>, Vec<TraceLine>, Vec<DiagnosticRecord>) {
        let all_groups = trace.groups();
        let all_lines = trace.lines();
        let all_records = trace.records();
        let spans = all_groups[self.groups..]
            .iter()
            .filter(|span| span.target.starts_with("yard_shell") && span.name == "app-show")
            .cloned()
            .collect();
        let events = all_lines[self.lines..]
            .iter()
            .filter(|event| event.target.starts_with("yard_shell"))
            .cloned()
            .collect();
        let diagnostics = all_records[self.records..]
            .iter()
            .filter(|record| record.target.starts_with("yard_shell"))
            .cloned()
            .collect();
        self.groups = all_groups.len();
        self.lines = all_lines.len();
        self.records = all_records.len();
        (spans, events, diagnostics)
    }
}

fn open_shell_window(cx: &mut TestAppContext) -> gpui::WindowHandle<shell::Shell> {
    let window = {
        let open = cx.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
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
    cx.simulate_window_resize(window.into(), gpui::size(gpui::px(640.), gpui::px(480.)));
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
}

fn assert_app_show_target(
    spans: &[TraceGroup],
    events: &[TraceLine],
    diagnostics: &[DiagnosticRecord],
    expected_target: &str,
) {
    assert_eq!(
        spans.len(),
        1,
        "expected exactly one `app-show` group for target={expected_target:?}, got {spans:#?}"
    );
    let span = &spans[0];
    assert_eq!(
        span.level,
        tracing::Level::INFO,
        "`app-show` must be an info_span: {span:#?}"
    );
    let in_span: Vec<_> = events
        .iter()
        .filter(|event| event.group == Some(span.id))
        .collect();
    let has_target = span.fields.get("target").map(String::as_str) == Some(expected_target)
        || in_span.iter().any(|event| {
            event.level == tracing::Level::DEBUG
                && event.fields.get("target").map(String::as_str) == Some(expected_target)
        });
    assert!(
        has_target,
        "expected target={expected_target:?} on `app-show` span or debug event inside it; span={span:#?}, events={in_span:#?}"
    );
    let bad_events: Vec<_> = events
        .iter()
        .filter(|event| matches!(event.level, tracing::Level::WARN | tracing::Level::ERROR))
        .collect();
    assert!(
        bad_events.is_empty(),
        "expected no WARN or ERROR tracing events for target={expected_target:?}, got {bad_events:#?}"
    );
    assert!(
        diagnostics.is_empty(),
        "expected no diagnostic WARN or ERROR records for target={expected_target:?}, got {diagnostics:#?}"
    );
}

#[gpui::test]
fn show_app_logs_group_and_target_for_all_four_cases(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut cursor = StepCursor::default();
        cx.update(yard_ui::init);
        cx.update(shell::init);
        cx.update(|cx| {
            shell::set_reopen_handler(cx, |cx| {
                let task = cx.open_window(WindowOptions::default(), shell::new_shell);
                cx.spawn(async move |_| {
                    task.await.unwrap();
                })
                .detach();
            });
        });

        // 1. No window open -> target="reopened".
        assert!(cx.update(|cx| cx.windows().is_empty()));
        let _ = cursor.take(trace);
        cx.update(|cx| cx.dispatch_action(&shell::ShowApp));
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| cx.windows().len()), 1);
        let (spans, events, diagnostics) = cursor.take(trace);
        assert_app_show_target(&spans, &events, &diagnostics, "reopened");

        // 2. Open windows never activated -> target="first window".
        let first = cx.update(|cx| cx.windows()[0]);
        let second: AnyWindowHandle = open_shell_window(cx).into();
        assert_eq!(cx.update(|cx| cx.active_window()), None);
        let _ = cursor.take(trace);
        cx.update(|cx| cx.dispatch_action(&shell::ShowApp));
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| cx.active_window()), Some(first));
        let (spans, events, diagnostics) = cursor.take(trace);
        assert_app_show_target(&spans, &events, &diagnostics, "first window");

        // 3. Active window -> target="window".
        second
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| cx.active_window()), Some(second));
        let _ = cursor.take(trace);
        cx.update(|cx| cx.dispatch_action(&shell::ShowApp));
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| cx.active_window()), Some(second));
        let (spans, events, diagnostics) = cursor.take(trace);
        assert_app_show_target(&spans, &events, &diagnostics, "window");

        // 4. No active window, one previously active -> target="last active window".
        let mut visual = VisualTestContext::from_window(second, cx);
        visual.deactivate_window();
        drop(visual);
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| cx.active_window()), None);
        let _ = cursor.take(trace);
        cx.update(|cx| cx.dispatch_action(&shell::ShowApp));
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| cx.active_window()), Some(second));
        let (spans, events, diagnostics) = cursor.take(trace);
        assert_app_show_target(&spans, &events, &diagnostics, "last active window");
    });
}
