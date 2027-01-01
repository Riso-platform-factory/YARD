//! A new window that cannot be opened does not end the application:
//! it logs one `ERROR` and shows an error toast in the active window;
//! only the first window of a start panics.

#[allow(dead_code)]
#[path = "support/window_sizes.rs"]
mod support;

use gpui::{AnyWindowHandle, TestAppContext};
use support::{Fixture, application};
use yard_log_capture::Trace;
use yard_shell::{LastWindowPolicy, NewWindow};

yard_log_capture::install_before_main!();

// One `ERROR` that says a window could not be opened, with no system error
// text, size, or path.
fn assert_one_open_error(trace: &Trace) {
    let errors: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|r| r.target.starts_with("yard") && r.level == log::Level::Error)
        .map(|r| r.message)
        .collect();
    assert_eq!(errors.len(), 1, "expected exactly one ERROR: {errors:?}");
    let error = &errors[0];
    assert!(error.contains("window"), "{error}");
    assert!(!error.contains("platform refused"), "{error}");
    assert!(
        !error
            .chars()
            .any(|character| character.is_ascii_digit() || matches!(character, '/' | '\\')),
        "the ERROR holds a size or a path: {error}"
    );
}

fn has_toast(window: AnyWindowHandle, cx: &mut TestAppContext) -> bool {
    window
        .update(cx, |_, window, cx| yard_shell::has_toast(window, cx))
        .unwrap()
}

fn waiting_toasts(window: AnyWindowHandle, cx: &mut TestAppContext) -> usize {
    window
        .update(cx, |_, window, cx| {
            yard_shell::toast_waiting_count(window, cx)
        })
        .unwrap()
}

fn new_window_from(window: AnyWindowHandle, cx: &mut TestAppContext) {
    window
        .update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(NewWindow), cx);
        })
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn a_refused_new_window_logs_one_error_and_toasts_in_the_active_window(root: &mut TestAppContext) {
    let fixture = Fixture::new();
    let mut cx = root.new_app();
    let app = application();
    cx.update(|cx| {
        fixture.init(cx, app);
        yard_app::open_initial_windows(cx, app, &fixture.paths);
    });
    cx.run_until_parked();
    let first = cx.windows()[0];
    new_window_from(first, &mut cx);
    let second = *cx
        .windows()
        .iter()
        .find(|window| **window != first)
        .expect("a second window opened");
    assert_eq!(
        cx.update(|cx| cx.active_window()),
        Some(second),
        "the newest window is the active one"
    );

    yard_log_capture::capture_logs(|trace| {
        cx.update(yard_app::refuse_window_creation);
        new_window_from(second, &mut cx);

        assert_eq!(cx.windows().len(), 2, "no window opened and none closed");
        assert_one_open_error(trace);
        assert!(
            has_toast(second, &mut cx),
            "the active window shows a toast"
        );
        assert_eq!(waiting_toasts(second, &mut cx), 0, "one toast");
        assert!(!has_toast(first, &mut cx), "only the active window toasts");
        second
            .update(&mut cx, |_, window, _| window.refresh())
            .unwrap();
        cx.run_until_parked();

        // The application keeps running: the next request opens a window.
        new_window_from(second, &mut cx);
        assert_eq!(cx.windows().len(), 3);

        let shown: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "toast-show")
            .map(|group| group.fields.get("kind").cloned())
            .collect();
        assert_eq!(
            shown,
            [Some("error".to_owned())],
            "one error toast is shown"
        );
    });
}

#[gpui::test]
fn a_new_window_refused_with_no_window_open_logs_and_does_not_panic(root: &mut TestAppContext) {
    let fixture = Fixture::new();
    let cx = root.new_app();
    let app = application();
    cx.update(|cx| {
        fixture.init(cx, app);
        yard_app::refuse_window_creation(cx);
    });
    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| cx.dispatch_action(&NewWindow));
        cx.run_until_parked();

        assert!(cx.windows().is_empty());
        assert_one_open_error(trace);
    });
}

#[gpui::test]
fn a_reopen_refused_with_no_kept_window_logs_and_does_not_panic(root: &mut TestAppContext) {
    let fixture = Fixture::new();
    let cx = root.new_app();
    let app = application();
    cx.update(|cx| {
        fixture.init(cx, app);
        assert!(yard_shell::kept_session_window(cx).is_none());
        yard_app::refuse_window_creation(cx);
    });
    yard_log_capture::capture_logs(|trace| {
        cx.update(yard_shell::reopen);
        cx.run_until_parked();

        assert!(cx.windows().is_empty());
        assert_one_open_error(trace);
    });
}

// The reopen of the kept window tries its saved place, then the default place,
// then a fresh window; all three are refused.
#[gpui::test]
fn a_reopen_of_the_kept_window_refused_every_time_logs_and_does_not_panic(
    root: &mut TestAppContext,
) {
    let fixture = Fixture::new();
    let mut cx = root.new_app();
    let app = application();
    cx.update(|cx| {
        fixture.init(cx, app);
        yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive);
        yard_app::open_initial_windows(cx, app, &fixture.paths);
    });
    cx.run_until_parked();
    let window = cx.windows()[0];
    window
        .update(&mut cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(cx.windows().is_empty());
    assert!(cx.update(|cx| yard_shell::kept_session_window(cx).is_some()));

    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            yard_app::refuse_window_creations(cx, 3);
            yard_shell::reopen(cx);
        });
        cx.run_until_parked();

        assert!(cx.windows().is_empty());
        assert_one_open_error(trace);
    });

    // The kept window is not lost: the next reopen opens a window.
    cx.update(yard_shell::reopen);
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
}

// Guard: with no window of the start, the platform cannot open any window.
#[gpui::test]
#[should_panic(expected = "window opens")]
fn the_first_window_of_a_start_still_panics(root: &mut TestAppContext) {
    let fixture = Fixture::new();
    let cx = root.new_app();
    let app = application();
    cx.update(|cx| {
        fixture.init(cx, app);
        yard_app::refuse_window_creation(cx);
        yard_app::open_initial_windows(cx, app, &fixture.paths);
    });
    cx.run_until_parked();
}
