//! Lifecycle and diagnostic logging tests for `window-options` (#68), part D (always on top).
//!
//! Assumed `yard_shell` seams and trace contract:
//! - `yard_shell::ToggleAlwaysOnTop`, `AlwaysOnTopState`, `AlwaysOnTopResult`,
//!   `AlwaysOnTopBackend`, `set_always_on_top_backend`, and `Extension::set_always_on_top`;
//! - `window-always-on-top{window, on}` (`INFO`) opened on every always-on-top request (both via
//!   `Extension::set_always_on_top` and `yard::ToggleAlwaysOnTop`) and ending with a `DEBUG` line
//!   carrying `result` (`"on"`, `"off"`, `"unavailable"`, or `"failed"`);
//! - `on`, `off`, `unavailable`, and `failed` emit no `ERROR` in lifecycle trace or diagnostic log;
//! - `keys-bind` binds no default key to `"yard::ToggleAlwaysOnTop"`;
//! - no application or extension window title appears in any lifecycle or diagnostic log line.

use gpui::{AnyWindowHandle, App, TestAppContext, Window, WindowId, WindowOptions};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use yard_shell::{
    AlwaysOnTopBackend, AlwaysOnTopResult, AlwaysOnTopState, Extension, ToggleAlwaysOnTop,
    bind_default_keys, new_shell, set_always_on_top_backend, set_window_title,
};
use yard_test::capture_logs_on_all_threads;

yard_test::install_before_main!();

#[derive(Default)]
struct FakeNativeState {
    unavailable: bool,
    ignore_next_request: bool,
    topmost: BTreeMap<WindowId, bool>,
}

#[derive(Clone, Default)]
struct FakeAlwaysOnTopBackend {
    inner: Rc<RefCell<FakeNativeState>>,
}

impl FakeAlwaysOnTopBackend {
    fn new() -> Self {
        Self::default()
    }

    fn set_unavailable(&self, unavailable: bool) {
        self.inner.borrow_mut().unavailable = unavailable;
    }

    fn ignore_next_request(&self) {
        self.inner.borrow_mut().ignore_next_request = true;
    }
}

impl AlwaysOnTopBackend for FakeAlwaysOnTopBackend {
    fn state(&self, window: &Window, _: &App) -> AlwaysOnTopState {
        let id = window.window_handle().window_id();
        let inner = self.inner.borrow();
        if inner.unavailable {
            return AlwaysOnTopState::Unavailable;
        }
        if inner.topmost.get(&id).copied().unwrap_or(false) {
            AlwaysOnTopState::On
        } else {
            AlwaysOnTopState::Off
        }
    }

    fn set(&self, window: &mut Window, on: bool, _: &mut App) -> AlwaysOnTopResult {
        let id = window.window_handle().window_id();
        let mut inner = self.inner.borrow_mut();
        if inner.unavailable {
            return AlwaysOnTopResult::Unavailable;
        }
        if !std::mem::take(&mut inner.ignore_next_request) {
            inner.topmost.insert(id, on);
        }
        if inner.topmost.get(&id).copied().unwrap_or(false) {
            AlwaysOnTopResult::On
        } else {
            AlwaysOnTopResult::Off
        }
    }
}

fn assert_always_on_top_group(
    trace: &yard_test::Trace,
    group: &yard_test::TraceGroup,
    expected_window: &str,
    expected_on: &str,
    expected_result: &str,
) {
    assert_eq!(group.name, "window-always-on-top");
    assert_eq!(group.level, tracing::Level::INFO);
    assert_eq!(
        group.fields.get("window").map(String::as_str),
        Some(expected_window),
        "unexpected `window` field on {group:#?}"
    );
    assert_eq!(
        group.fields.get("on").map(String::as_str),
        Some(expected_on),
        "unexpected `on` field on {group:#?}"
    );
    assert!(
        !group.fields.contains_key("title"),
        "`window-always-on-top` must never carry a `title` field: {group:#?}"
    );

    let group_lines = trace.lines_in(group);
    let last = group_lines
        .last()
        .unwrap_or_else(|| panic!("`window-always-on-top` group {group:#?} logged no events"));
    assert_eq!(
        last.level,
        tracing::Level::DEBUG,
        "`window-always-on-top` must end with a DEBUG line: {group_lines:#?}"
    );
    assert_eq!(
        last.fields
            .get("result")
            .map(|value| value.trim_matches('"')),
        Some(expected_result),
        "unexpected `result` on final DEBUG line of {group:#?}: {last:#?}"
    );
}

#[gpui::test(iterations = 20)]
fn always_on_top_requests_log_lifecycle_results_without_any_window_title(cx: &mut TestAppContext) {
    const APP_TITLE: &str = "/private/yard/app-topmost-Q7L4";
    const OWN_TITLE: &str = "/private/yard/own-topmost-W3X8";
    const PEER_TITLE: &str = "/private/yard/peer-topmost-K5R2";

    let backend = FakeAlwaysOnTopBackend::new();
    let mut app = cx.new_app();

    capture_logs_on_all_threads(|trace| {
        let extension = app.update(|cx| {
            let _init = tracing::info_span!("app-init").entered();
            yard_ui::init(cx);
            yard_shell::init(cx);
            bind_default_keys(cx);
            set_always_on_top_backend(cx, Box::new(backend.clone()));
            set_window_title(cx, APP_TITLE);
            Extension::new(cx, "always-on-top-log-probe").unwrap()
        });

        let (first_slot, second_slot) = app.update(|cx| {
            let first_task = cx.open_window(WindowOptions::default(), new_shell);
            let second_task = cx.open_window(WindowOptions::default(), new_shell);
            let first_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let second_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let (f, s) = (first_slot.clone(), second_slot.clone());
            cx.spawn(async move |_| {
                *f.borrow_mut() = Some(first_task.await);
                *s.borrow_mut() = Some(second_task.await);
            })
            .detach();
            (first_slot, second_slot)
        });
        app.run_until_parked();
        let first = first_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap();
        let second = second_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap();
        let first_handle = AnyWindowHandle::from(first);
        let second_handle = AnyWindowHandle::from(second);
        let first_id = first_handle.window_id().as_u64().to_string();

        first_handle
            .update(&mut app, |_, window, cx| {
                extension.set_window_title(window, OWN_TITLE, cx);
                window.activate_window();
            })
            .unwrap();
        second_handle
            .update(&mut app, |_, window, cx| {
                extension.set_window_title(window, PEER_TITLE, cx);
            })
            .unwrap();
        app.run_until_parked();

        // 1. Extension handle: on -> off.
        first_handle
            .update(&mut app, |_, window, cx| {
                assert_eq!(
                    extension.set_always_on_top(window, true, cx),
                    AlwaysOnTopResult::On
                );
                assert_eq!(
                    extension.set_always_on_top(window, false, cx),
                    AlwaysOnTopResult::Off
                );
            })
            .unwrap();
        app.run_until_parked();

        // 2. Action dispatch: toggle on -> toggle off.
        first_handle
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(ToggleAlwaysOnTop), cx);
            })
            .unwrap();
        app.run_until_parked();
        first_handle
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(ToggleAlwaysOnTop), cx);
            })
            .unwrap();
        app.run_until_parked();

        // 3. Unavailable (as on Wayland): both handle and action end with result = "unavailable"
        //    and emit no ERROR.
        backend.set_unavailable(true);
        first_handle
            .update(&mut app, |_, window, cx| {
                assert_eq!(
                    extension.set_always_on_top(window, true, cx),
                    AlwaysOnTopResult::Unavailable
                );
                window.dispatch_action(Box::new(ToggleAlwaysOnTop), cx);
            })
            .unwrap();
        app.run_until_parked();

        // 4. An unchanged read-back after either request ends with result = "failed".
        backend.set_unavailable(false);
        backend.ignore_next_request();
        first_handle
            .update(&mut app, |_, window, cx| {
                assert_eq!(
                    extension.set_always_on_top(window, true, cx),
                    AlwaysOnTopResult::Failed
                );
                assert_eq!(
                    extension.set_always_on_top(window, true, cx),
                    AlwaysOnTopResult::On
                );
            })
            .unwrap();
        backend.ignore_next_request();
        first_handle
            .update(&mut app, |_, window, cx| {
                assert_eq!(
                    extension.set_always_on_top(window, false, cx),
                    AlwaysOnTopResult::Failed
                );
            })
            .unwrap();
        app.run_until_parked();

        trace.assert_no_errors();

        // `keys-bind` must never bind a default key to `yard::ToggleAlwaysOnTop`.
        let keys_group = trace
            .group("keys-bind")
            .expect("bind_default_keys opened `keys-bind`");
        let key_lines = trace.lines_in(&keys_group);
        assert!(
            !key_lines.iter().any(|line| {
                line.fields.get("action").map(String::as_str) == Some("yard::ToggleAlwaysOnTop")
            }),
            "`keys-bind` must not bind any default key to `yard::ToggleAlwaysOnTop`: {key_lines:#?}"
        );

        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "window-always-on-top")
            .collect();
        let expected = [
            ("true", "on"),
            ("false", "off"),
            ("true", "on"),
            ("false", "off"),
            ("true", "unavailable"),
            ("true", "unavailable"),
            ("true", "failed"),
            ("true", "on"),
            ("false", "failed"),
        ];
        assert_eq!(
            groups.len(),
            expected.len(),
            "expected {} `window-always-on-top` groups, got {groups:#?}",
            expected.len()
        );
        for (group, (expected_on, expected_result)) in groups.iter().zip(expected) {
            assert_always_on_top_group(trace, group, &first_id, expected_on, expected_result);
            if expected_result == "failed" {
                assert!(
                    trace
                        .lines_in(group)
                        .iter()
                        .any(|line| line.level == tracing::Level::WARN),
                    "failed request must warn in the lifecycle trace: {group:#?}"
                );
            }
        }

        assert_eq!(
            trace
                .records()
                .iter()
                .filter(|record| {
                    record.level == log::Level::Warn
                        && record.message.contains("Always-on-top request failed")
                })
                .count(),
            2,
            "each failed request must warn in the diagnostic log"
        );

        let lifecycle = format!("{:?}\n{:?}", trace.groups(), trace.lines());
        let diagnostics = format!("{:?}", trace.records());
        for secret in [APP_TITLE, OWN_TITLE, PEER_TITLE] {
            assert!(
                !lifecycle.contains(secret),
                "lifecycle trace leaked window title {secret:?}"
            );
            assert!(
                !diagnostics.contains(secret),
                "diagnostic log leaked window title {secret:?}"
            );
        }
    });
}
