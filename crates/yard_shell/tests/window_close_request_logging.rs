#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::TestAppContext;
use std::collections::BTreeMap;
use yard_log_capture::TraceGroup;

yard_log_capture::install_before_main!();

fn group_label(group: &TraceGroup) -> String {
    trace_text::group_label(group, trace_text::GroupFormat::LEVEL_NAME)
}

// The window's close button on Windows, or the system, asks GPUI whether the
// window may close. The shell answers no and removes the window itself, as
// Zed does, so that GPUI destroys the platform window only once it is gone.
#[gpui::test]
fn close_requests_remove_the_window_once_in_their_groups(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    let id = gpui::AnyWindowHandle::from(window).window_id().as_u64();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);

    // Two requests before the first is handled, as two native close
    // messages give: the first removes the window, the second finds it gone.
    let (closed_by_the_platform, groups, lines) = yard_log_capture::capture_trace(|trace| {
        let first = visual.simulate_close();
        let second = visual.simulate_close();
        visual.run_until_parked();
        let groups = trace.groups();
        let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|g| (g.id, g)).collect();
        let lines: Vec<String> = trace
            .lines()
            .into_iter()
            .map(|line| {
                let group = line
                    .group
                    .and_then(|gid| by_id.get(&gid))
                    .map(|g| group_label(g))
                    .unwrap_or_else(|| "none".to_string());
                let mut out = format!("{group}: {}", line.level);
                if !line.message.is_empty() {
                    out.push_str(&format!(" message={}", line.message));
                }
                for (k, v) in &line.fields {
                    out.push_str(&format!(" {k}={v}"));
                }
                out
            })
            .collect();
        let spans: Vec<String> = groups.iter().map(group_label).collect();
        ((first, second), spans, lines)
    });

    assert_eq!(
        closed_by_the_platform,
        (false, false),
        "the platform must not close the window itself"
    );
    assert!(
        cx.update(|cx| cx.windows().is_empty()),
        "the shell removed the window"
    );
    let group = format!("INFO window-close-request window={id}");
    let request = lines
        .iter()
        .position(|line| line == &format!("{group}: DEBUG message=close requested"));
    let removal = lines
        .iter()
        .position(|line| line == &format!("{group}: DEBUG message=removing the window"));
    assert!(
        matches!((request, removal), (Some(request), Some(removal)) if request < removal),
        "{lines:?}"
    );
    let count = |message: &str| {
        lines
            .iter()
            .filter(|line| *line == &format!("{group}: DEBUG message={message}"))
            .count()
    };
    assert_eq!(count("close requested"), 2, "{lines:?}");
    assert_eq!(count("removing the window"), 1, "{lines:?}");
    assert_eq!(count("already closed"), 1, "{lines:?}");
    let closed = lines
        .iter()
        .position(|line| line == &format!("{group}: DEBUG message=already closed"));
    assert!(
        matches!((removal, closed), (Some(removal), Some(closed)) if removal < closed),
        "{lines:?}"
    );
    assert!(
        groups
            .iter()
            .any(|span| span.starts_with("INFO window-close ")),
        "the window's release runs after: {groups:?}"
    );
    assert!(
        lines.iter().all(|line| !line.contains(": ERROR")),
        "{lines:?}"
    );
}
