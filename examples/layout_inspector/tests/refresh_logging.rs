mod support;
use gpui::{AppContext as _, TestAppContext};
use std::fmt::Write;
use yard_log_capture::{Trace, TraceLine};

yard_log_capture::install_before_main!();

fn line_fields(line: &TraceLine) -> String {
    let mut out = String::new();
    if !line.message.is_empty() {
        write!(out, " message={}", line.message).unwrap();
    }
    for (k, v) in &line.fields {
        write!(out, " {k}={v}").unwrap();
    }
    out
}

fn refreshes(trace: &Trace) -> Vec<String> {
    trace
        .groups()
        .into_iter()
        .filter(|g| g.name == "inspector-refresh")
        .map(|g| {
            let mut out = String::new();
            for (k, v) in &g.fields {
                write!(out, " {k}={v}").unwrap();
            }
            out
        })
        .collect()
}

fn inspected_count(trace: &Trace) -> usize {
    trace
        .lines()
        .into_iter()
        .filter(|line| {
            line.target.starts_with("yard_shell") && line_fields(line).contains("layout inspected")
        })
        .count()
}

fn disabled_labels_count(trace: &Trace) -> usize {
    trace
        .lines()
        .into_iter()
        .filter(|line| {
            let text = line_fields(line);
            line.target.starts_with("yard_ui")
                && text.contains("rendering label")
                && text.contains("color=Disabled")
        })
        .count()
}

fn observer_lines(trace: &Trace) -> Vec<String> {
    trace
        .lines()
        .into_iter()
        .map(|line| line_fields(&line))
        .filter(|text| text.contains("layout observers"))
        .collect()
}

fn no_window_count(trace: &Trace) -> usize {
    trace
        .lines()
        .into_iter()
        .filter(|line| {
            line.target.starts_with("yard_shell")
                && line.level == tracing::Level::INFO
                && line_fields(line) == " message=no window"
        })
        .count()
}

#[gpui::test]
fn refresh_is_one_group_per_change_and_draws_do_not_inspect(cx: &mut TestAppContext) {
    if !support::child("refresh_is_one_group_per_change_and_draws_do_not_inspect") {
        return;
    }
    yard_log_capture::capture_trace(|trace| {
        let (host, window) = support::setup(cx);
        let calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let counter = calls.clone();
        let _sentinel = window
            .update(cx, |_, window, cx| {
                yard_shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
            })
            .unwrap();
        let before = refreshes(trace).len();
        window
            .update(cx, |_, window, cx| host.set_hidden(window, cx, "a", true))
            .unwrap();
        assert_eq!(&refreshes(trace)[before..], [" nodes=5"]);
        let inspected = inspected_count(trace);
        let disabled_before = disabled_labels_count(trace);
        support::draw(window, cx);
        assert_eq!(
            disabled_labels_count(trace) - disabled_before,
            3,
            "all three hidden-row labels use the kit's disabled color"
        );
        window.update(cx, |_, window, _| window.refresh()).unwrap();
        support::draw(window, cx);
        assert_eq!(
            inspected_count(trace),
            inspected,
            "the panel reads its snapshot on a frame"
        );
        assert_eq!(refreshes(trace).len(), before + 1);
        window
            .update(cx, |_, window, cx| host.remove(window, cx, "b"))
            .unwrap();
        assert_eq!(&refreshes(trace)[before..], [" nodes=5", " nodes=4"]);
        assert_eq!(
            observer_lines(trace).last().unwrap(),
            " message=layout observers count=2"
        );
        window
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        assert!(window.update(cx, |_, _, _| ()).is_err());
        let plain = {
            let task =
                cx.update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(|_| gpui::Empty)));
            let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let out = slot.clone();
            cx.update(|cx| {
                cx.spawn(async move |_| {
                    *out.borrow_mut() = Some(task.await);
                })
                .detach();
            });
            cx.run_until_parked();
            slot.borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        let refreshes_before = refreshes(trace).len();
        let before_calls = calls.get();
        let observers_before = observer_lines(trace);
        let no_window = no_window_count(trace);
        plain
            .update(cx, |_, window, cx| host.set_hidden(window, cx, "a", false))
            .unwrap();
        assert_eq!(calls.get(), before_calls);
        assert_eq!(observer_lines(trace), observers_before);
        assert_eq!(no_window_count(trace), no_window + 1);
        assert_eq!(
            refreshes(trace).len(),
            refreshes_before,
            "a closed window leaves no inspector panel listening"
        );
    });
}
