//! Logging acceptance tests for view-scoped close guards, isolated in their own binary.

use gpui::{
    AnyWindowHandle, AppContext as _, Entity, TestAppContext, VisualTestContext, WindowHandle,
    WindowOptions, px, size,
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use tracing::Level;
use yard_shell::{CloseDecision, Extension, Shell, bind_default_keys, handle_quit, new_shell};
use yard_test::{Trace, TraceGroup, capture_logs};

yard_test::install_before_main!();

struct GuardView;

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

fn request_close(window: WindowHandle<Shell>, cx: &TestAppContext) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert!(!visual.simulate_close());
    visual.run_until_parked();
}

fn register_view_guard(
    ext: &Extension,
    window: WindowHandle<Shell>,
    allow: bool,
    cx: &mut TestAppContext,
) -> Entity<GuardView> {
    let ext = ext.clone();
    window
        .update(cx, |_, window, cx| {
            let view = cx.new(|_| GuardView);
            ext.on_view_close_request(
                &view,
                window,
                cx,
                |_, _| 0,
                move |_, _, _, _| {
                    if allow {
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

fn assert_no_warn_or_error(trace: &Trace) {
    let line_issues: Vec<_> = trace
        .lines()
        .into_iter()
        .filter(|line| matches!(line.level, Level::WARN | Level::ERROR))
        .collect();
    assert!(
        line_issues.is_empty(),
        "unexpected WARN/ERROR trace lines: {line_issues:#?}"
    );
    let record_issues: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|record| matches!(record.level, log::Level::Warn | log::Level::Error))
        .collect();
    assert!(
        record_issues.is_empty(),
        "unexpected WARN/ERROR diagnostic records: {record_issues:#?}"
    );
}

fn is_view_register_group(group: &TraceGroup, extension: &str) -> bool {
    group.name == "close-guard-register"
        && group.fields.get("extension").map(String::as_str) == Some(extension)
        && group.fields.get("view").map(String::as_str) == Some("true")
}

fn is_close_request_group(group: &TraceGroup, window_id: &str) -> bool {
    group.name == "window-close-request"
        && group.fields.get("window").map(String::as_str) == Some(window_id)
        && group
            .fields
            .get("intent")
            .is_some_and(|intent| intent.to_ascii_lowercase().contains("close"))
}

#[gpui::test]
fn view_guard_register_logs_debug_with_view_true_and_duplicate_logs_error(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let ext = cx.update(|cx| Extension::new(cx, "alpha").unwrap());
        let window = open_window(cx);

        let view = register_view_guard(&ext, window, true, cx);
        let register_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| is_view_register_group(group, "alpha"))
            .collect();
        assert_eq!(
            register_groups.len(),
            1,
            "expected close-guard-register{{extension=alpha, view=true}}: {:#?}",
            trace.groups()
        );
        assert!(
            trace
                .lines_in(&register_groups[0])
                .iter()
                .any(|line| line.level == Level::DEBUG && line.message == "registered"),
            "expected DEBUG `registered`: {:#?}",
            trace.lines_in(&register_groups[0])
        );
        assert_no_warn_or_error(trace);

        let record_mark = trace.records().len();
        window
            .update(cx, |_, window, cx| {
                ext.on_view_close_request(
                    &view,
                    window,
                    cx,
                    |_, _| 1,
                    |_, _, _, _| CloseDecision::Cancel,
                );
            })
            .unwrap();
        let groups_by_id: BTreeMap<u64, TraceGroup> = trace
            .groups()
            .into_iter()
            .map(|group| (group.id, group))
            .collect();
        let dup_errors: Vec<_> = trace.records()[record_mark..]
            .iter()
            .filter(|record| record.level == log::Level::Error)
            .cloned()
            .collect();
        assert_eq!(dup_errors.len(), 1, "{dup_errors:#?}");
        let error_group = dup_errors[0]
            .group
            .and_then(|id| groups_by_id.get(&id))
            .expect("duplicate ERROR must be logged inside a group");
        assert!(
            is_view_register_group(error_group, "alpha"),
            "duplicate ERROR must be inside close-guard-register{{extension=alpha, view=true}}: {error_group:#?}"
        );
    });
}

#[gpui::test]
fn view_guard_allow_and_cancel_log_per_guard_lines_without_warn_or_error(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        setup_shell(cx);
        let ext = cx.update(|cx| Extension::new(cx, "alpha").unwrap());

        let first = open_window(cx);
        let first_id = AnyWindowHandle::from(first)
            .window_id()
            .as_u64()
            .to_string();
        let _allow_view = register_view_guard(&ext, first, true, cx);
        let gmark = trace.groups().len();
        request_close(first, cx);
        assert!(cx.read(|cx| cx.windows().is_empty()));

        let allow_group = trace.groups()[gmark..]
            .iter()
            .find(|group| is_close_request_group(group, &first_id))
            .cloned()
            .unwrap_or_else(|| {
                panic!(
                    "missing window-close-request for {first_id}: {:#?}",
                    &trace.groups()[gmark..]
                )
            });
        let allow_lines = trace.lines_in(&allow_group);
        assert!(
            allow_lines.iter().any(|line| {
                line.level == Level::DEBUG
                    && line.message == "allowed"
                    && line.fields.get("extension").map(String::as_str) == Some("alpha")
            }),
            "expected DEBUG `allowed` with extension=alpha: {allow_lines:#?}"
        );
        assert_no_warn_or_error(trace);

        let second = open_window(cx);
        let second_id = AnyWindowHandle::from(second)
            .window_id()
            .as_u64()
            .to_string();
        let _cancel_view = register_view_guard(&ext, second, false, cx);
        let gmark = trace.groups().len();
        request_close(second, cx);
        assert_eq!(cx.read(|cx| cx.windows().len()), 1);

        let cancel_group = trace.groups()[gmark..]
            .iter()
            .find(|group| is_close_request_group(group, &second_id))
            .cloned()
            .unwrap_or_else(|| {
                panic!(
                    "missing window-close-request for {second_id}: {:#?}",
                    &trace.groups()[gmark..]
                )
            });
        let cancel_lines = trace.lines_in(&cancel_group);
        assert!(
            cancel_lines.iter().any(|line| {
                line.level == Level::DEBUG
                    && line.message == "cancelled"
                    && line.fields.get("extension").map(String::as_str) == Some("alpha")
            }),
            "expected DEBUG `cancelled` with extension=alpha: {cancel_lines:#?}"
        );
        assert!(
            cancel_lines.iter().any(|line| {
                line.level == Level::INFO
                    && line.message == "cancelled"
                    && line.fields.get("extension").map(String::as_str) == Some("alpha")
            }),
            "expected INFO `cancelled` with extension=alpha: {cancel_lines:#?}"
        );
        assert_no_warn_or_error(trace);
    });
}
