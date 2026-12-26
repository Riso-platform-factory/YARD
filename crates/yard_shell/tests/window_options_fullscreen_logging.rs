//! Lifecycle and diagnostic logging tests for `window-options` (#68), part C (full screen).
//!
//! Assumed `yard_shell` seams and trace contract:
//! - `yard_shell::ToggleFullScreen`, `defer_fullscreen_transitions`,
//!   `complete_fullscreen_transition`, and `simulate_x11_fullscreen_bounds`;
//! - `window-fullscreen{window, entering}` (`INFO`) opened on every full-screen request and
//!   ending with a `DEBUG` line carrying `result` (`"entered"`, `"exited"`, `"ignored"`,
//!   `"unconfirmed"` after 2 seconds without confirmation, or `"closed"` before `window-close`
//!   finishes when the window closes mid-transition);
//! - `keys-bind` logging `"bound"` for `ctrl-cmd-f` (macOS) / `f11` (Windows and Linux) ->
//!   `"yard::ToggleFullScreen"`;
//! - no application or extension window title in any lifecycle or diagnostic log line.

#[path = "support/all_threads_lock.rs"]
mod all_threads_lock;

use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, IntoElement, Render, TestAppContext,
    VisualTestContext, Window, WindowBounds, WindowOptions, div, point, px, size,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_shell::{
    Extension, ToggleFullScreen, bind_default_keys, complete_fullscreen_transition,
    defer_fullscreen_transitions, new_shell, set_window_title, simulate_x11_fullscreen_bounds,
    track_session, track_window_bounds,
};
use yard_test::capture_logs_on_all_threads;

yard_test::install_before_main!();

#[cfg(target_os = "macos")]
const FULLSCREEN_KEY: &str = "ctrl-cmd-f";
#[cfg(not(target_os = "macos"))]
const FULLSCREEN_KEY: &str = "f11";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-fullscreen-logging-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[gpui::test(iterations = 20)]
fn fullscreen_transitions_and_saves_log_lifecycle_results_without_any_window_title(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        const APP_TITLE: &str = "/private/yard/app-fullscreen-H8N3";
        const OWN_TITLE: &str = "/private/yard/own-fullscreen-R4T9";
        const PEER_TITLE: &str = "/private/yard/peer-fullscreen-V2M7";

        let temp = TempDir::new();
        let window_file = temp.path().join("window.json");
        let session_file = temp.path().join("session.json");
        let mut app = cx.new_app();

        capture_logs_on_all_threads(|trace| {
            let extension = app.update(|cx| {
                let _init = tracing::info_span!("app-init").entered();
                yard_ui::init(cx);
                yard_shell::init(cx);
                bind_default_keys(cx);
                set_window_title(cx, APP_TITLE);
                track_session(cx, session_file.clone());
                Extension::new(cx, "fullscreen-log-probe").unwrap()
            });

            let normal_bounds = Bounds::new(point(px(100.), px(60.)), size(px(840.), px(620.)));
            let (first_slot, second_slot) = app.update(|cx| {
                let first_task = cx.open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(normal_bounds)),
                        ..WindowOptions::default()
                    },
                    new_shell,
                );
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

            let first_extension = extension.clone();
            let tracked_window_file = window_file.clone();
            first_handle
                .update(&mut app, move |_, window, cx| {
                    first_extension.set_window_title(window, OWN_TITLE, cx);
                    track_window_bounds(window, cx, tracked_window_file);
                    window.activate_window();
                })
                .unwrap();
            second_handle
                .update(&mut app, |_, window, cx| {
                    extension.set_window_title(window, PEER_TITLE, cx);
                })
                .unwrap();
            app.run_until_parked();
            app.executor().advance_clock(Duration::from_millis(150));
            app.run_until_parked();

            // 1. Default shortcut enters full screen: `window-fullscreen{window, entering=true}`
            //    ends with a DEBUG result `"entered"`.
            let mut visual = VisualTestContext::from_window(first_handle, &app);
            visual.update(|window, _| window.activate_window());
            visual.run_until_parked();
            visual.simulate_keystrokes(FULLSCREEN_KEY);
            visual.run_until_parked();

            // 2. X11 ordinary bounds while full screen still save as `state = "fullscreen"`.
            visual.update(|window, cx| {
                simulate_x11_fullscreen_bounds(
                    window,
                    Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.))),
                    cx,
                );
            });
            app.run_until_parked();
            app.executor().advance_clock(Duration::from_millis(200));
            app.run_until_parked();

            // 3. Deferred exit transition: stays open without its final result until settled,
            //    while a duplicate request in the meantime logs `result = "ignored"`.
            app.update(|cx| defer_fullscreen_transitions(cx, true));
            visual.update(|window, cx| window.dispatch_action(Box::new(ToggleFullScreen), cx));
            visual.run_until_parked();

            let groups_while_pending: Vec<_> = trace
                .groups()
                .into_iter()
                .filter(|group| group.name == "window-fullscreen")
                .collect();
            assert_eq!(
                groups_while_pending.len(),
                2,
                "expected enter + pending exit `window-fullscreen` groups, got {groups_while_pending:#?}"
            );
            let pending_exit = &groups_while_pending[1];
            assert_eq!(pending_exit.fields.get("window"), Some(&first_id));
            assert_eq!(
                pending_exit.fields.get("entering").map(String::as_str),
                Some("false")
            );
            assert!(
                !trace.lines_in(pending_exit).iter().any(|line| {
                    line.level == tracing::Level::DEBUG
                        && line
                            .fields
                            .get("result")
                            .is_some_and(|value| value.trim_matches('"') == "exited")
                }),
                "pending exit group must not log its completion result before settling"
            );

            visual.update(|window, cx| window.dispatch_action(Box::new(ToggleFullScreen), cx));
            visual.run_until_parked();

            visual.update(complete_fullscreen_transition);
            visual.run_until_parked();

            let keys_group = trace
                .group("keys-bind")
                .expect("bind_default_keys opened `keys-bind`");
            let key_lines = trace.lines_in(&keys_group);
            assert_eq!(
                key_lines
                    .iter()
                    .filter(|line| {
                        line.level == tracing::Level::DEBUG
                            && line.message == "bound"
                            && line.fields.get("keys").map(String::as_str) == Some(FULLSCREEN_KEY)
                            && line.fields.get("action").map(String::as_str)
                                == Some("yard::ToggleFullScreen")
                    })
                    .count(),
                1,
                "`keys-bind` must log `bound` once for `{FULLSCREEN_KEY}` -> `yard::ToggleFullScreen`: {key_lines:#?}"
            );

            let fullscreen_groups: Vec<_> = trace
                .groups()
                .into_iter()
                .filter(|group| group.name == "window-fullscreen")
                .collect();
            assert_eq!(
                fullscreen_groups.len(),
                3,
                "expected enter, exit, and ignored `window-fullscreen` groups: {fullscreen_groups:#?}"
            );
            for (group, (expected_entering, expected_result)) in fullscreen_groups.iter().zip([
                (Some("true"), "entered"),
                (Some("false"), "exited"),
                (None, "ignored"),
            ]) {
                assert_eq!(group.level, tracing::Level::INFO);
                assert_eq!(group.fields.get("window"), Some(&first_id));
                assert!(
                    group.fields.contains_key("entering"),
                    "`window-fullscreen` must record `entering`: {group:#?}"
                );
                if let Some(entering) = expected_entering {
                    assert_eq!(
                        group.fields.get("entering").map(String::as_str),
                        Some(entering)
                    );
                }
                assert!(!group.fields.contains_key("title"), "{group:#?}");

                let group_lines = trace.lines_in(group);
                let last = group_lines.last().unwrap_or_else(|| {
                    panic!("`window-fullscreen` group {group:#?} logged no events")
                });
                assert_eq!(
                    last.level,
                    tracing::Level::DEBUG,
                    "`window-fullscreen` must end with a DEBUG line: {group_lines:#?}"
                );
                assert_eq!(
                    last.fields
                        .get("result")
                        .map(|value| value.trim_matches('"')),
                    Some(expected_result),
                    "unexpected `result` on final DEBUG line of {group:#?}: {last:#?}"
                );
            }

            assert!(
                trace.groups().iter().any(|group| {
                    group.name == "window-bounds-save"
                        && group
                            .fields
                            .get("state")
                            .is_some_and(|state| state.trim_matches('"') == "fullscreen")
                }),
                "`window-bounds-save` must record `state = fullscreen` under simulated X11 bounds: {:#?}",
                trace.groups()
            );

            trace.assert_no_errors();

            let lifecycle = format!("{:?}\n{:?}", trace.groups(), trace.lines());
            let diagnostics = format!("{:?}", trace.records());
            let saved_window = fs::read_to_string(&window_file).unwrap_or_default();
            let saved_session = fs::read_to_string(&session_file).unwrap_or_default();
            for secret in [APP_TITLE, OWN_TITLE, PEER_TITLE] {
                for (name, text) in [
                    ("lifecycle trace", &lifecycle),
                    ("diagnostic log", &diagnostics),
                    ("window.json", &saved_window),
                    ("session.json", &saved_session),
                ] {
                    assert!(!text.contains(secret), "{name} leaked {secret:?}");
                }
            }
        });
        app.quit();
        app.run_until_parked();
    });
}

struct ProbeLeaf;

impl Render for ProbeLeaf {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn draw(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..2 {
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    }
}

fn assert_fullscreen_group_result(
    trace: &yard_test::Trace,
    group: &yard_test::TraceGroup,
    expected_window_id: &str,
    expected_entering: &str,
    expected_result: &str,
) {
    assert_eq!(group.level, tracing::Level::INFO);
    assert_eq!(
        group.fields.get("window").map(String::as_str),
        Some(expected_window_id)
    );
    assert_eq!(
        group.fields.get("entering").map(String::as_str),
        Some(expected_entering)
    );
    assert!(!group.fields.contains_key("title"), "{group:#?}");

    let lines = trace.lines_in(group);
    let last = lines
        .last()
        .unwrap_or_else(|| panic!("`window-fullscreen` group {group:#?} logged no events"));
    assert_eq!(
        last.level,
        tracing::Level::DEBUG,
        "`window-fullscreen` must end with a DEBUG line: {lines:#?}"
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
fn unconfirmed_deferred_fullscreen_transition_logs_unconfirmed_and_allows_a_following_request(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let mut app = cx.new_app();
        capture_logs_on_all_threads(|trace| {
            app.update(|cx| {
                yard_ui::init(cx);
                yard_shell::init(cx);
                bind_default_keys(cx);
                defer_fullscreen_transitions(cx, true);
            });

            let window = {
                let __yard_open = app.update(|cx| {
                    cx.open_window(
                        WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                                point(px(90.), px(70.)),
                                size(px(840.), px(620.)),
                            ))),
                            ..WindowOptions::default()
                        },
                        new_shell,
                    )
                });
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
            let handle = AnyWindowHandle::from(window);
            let window_id = handle.window_id().as_u64().to_string();
            let mut visual = VisualTestContext::from_window(handle, &app);
            visual.update(|window, _| window.activate_window());
            draw(&mut visual);

            // Start a deferred fullscreen transition and do not confirm it.
            visual.update(|window, cx| window.dispatch_action(Box::new(ToggleFullScreen), cx));
            visual.run_until_parked();

            // Before 2 seconds, the group is still open with no final result line.
            app.executor().advance_clock(Duration::from_millis(1900));
            app.run_until_parked();
            let pending_groups: Vec<_> = trace
                .groups()
                .into_iter()
                .filter(|group| group.name == "window-fullscreen")
                .collect();
            assert_eq!(pending_groups.len(), 1, "{pending_groups:#?}");
            assert!(
                !trace
                    .lines_in(&pending_groups[0])
                    .iter()
                    .any(|line| line.level == tracing::Level::DEBUG
                        && line.fields.contains_key("result")),
                "group must not finish before the 2s timeout: {:#?}",
                trace.lines_in(&pending_groups[0])
            );

            // Advancing past 2 seconds ends the group with `result = "unconfirmed"`.
            app.executor().advance_clock(Duration::from_millis(200));
            app.run_until_parked();
            assert!(
                !handle
                    .update(&mut app, |_, window, _| window.is_fullscreen())
                    .unwrap()
            );
            assert_fullscreen_group_result(
                trace,
                &pending_groups[0],
                &window_id,
                "true",
                "unconfirmed",
            );

            // A following request starts a new group and completes cleanly.
            visual.update(|window, cx| window.dispatch_action(Box::new(ToggleFullScreen), cx));
            visual.run_until_parked();
            visual.update(complete_fullscreen_transition);
            visual.run_until_parked();
            assert!(
                handle
                    .update(&mut app, |_, window, _| window.is_fullscreen())
                    .unwrap()
            );

            let all_groups: Vec<_> = trace
                .groups()
                .into_iter()
                .filter(|group| group.name == "window-fullscreen")
                .collect();
            assert_eq!(all_groups.len(), 2, "{all_groups:#?}");
            assert_fullscreen_group_result(
                trace,
                &all_groups[0],
                &window_id,
                "true",
                "unconfirmed",
            );
            assert_fullscreen_group_result(trace, &all_groups[1], &window_id, "true", "entered");
            trace.assert_no_errors();
        });
        app.quit();
        app.run_until_parked();
    });
}

#[gpui::test(iterations = 20)]
fn closing_window_during_fullscreen_change_logs_closed_before_close_finishes_and_stops_work(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        for entering in [true, false] {
            let mut app = cx.new_app();
            capture_logs_on_all_threads(|trace| {
                app.update(|cx| {
                    yard_ui::init(cx);
                    yard_shell::init(cx);
                    bind_default_keys(cx);
                    let ext = Extension::new(cx, "fullscreen-close-probe").unwrap();
                    ext.register(cx, "fullscreen-close-probe.leaf", &[], |_, _, _, cx| {
                        cx.new(|_| ProbeLeaf).into()
                    });
                    ext.place_root(cx, "leaf", "fullscreen-close-probe.leaf");
                });

                let window = {
                    let __yard_open =
                        app.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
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
                let handle = AnyWindowHandle::from(window);
                let window_id = handle.window_id().as_u64().to_string();
                let mut visual = VisualTestContext::from_window(handle, &app);
                visual.update(|window, _| window.activate_window());
                draw(&mut visual);

                if !entering {
                    visual.update(|window, cx| {
                        window.dispatch_action(Box::new(ToggleFullScreen), cx)
                    });
                    visual.run_until_parked();
                    assert!(
                        handle
                            .update(&mut app, |_, window, _| window.is_fullscreen())
                            .unwrap()
                    );
                }

                app.update(|cx| defer_fullscreen_transitions(cx, true));
                visual.update(|window, cx| window.dispatch_action(Box::new(ToggleFullScreen), cx));
                visual.run_until_parked();

                handle
                    .update(&mut app, |_, window, _| window.remove_window())
                    .unwrap();
                app.run_until_parked();

                let expected_entering = if entering { "true" } else { "false" };
                let pending_group = trace
                    .groups()
                    .into_iter()
                    .rfind(|group| {
                        group.name == "window-fullscreen"
                            && group.fields.get("window").map(String::as_str)
                                == Some(window_id.as_str())
                            && group.fields.get("entering").map(String::as_str)
                                == Some(expected_entering)
                    })
                    .expect("missing pending `window-fullscreen` group");
                assert_fullscreen_group_result(
                    trace,
                    &pending_group,
                    &window_id,
                    expected_entering,
                    "closed",
                );

                let close_group = trace
                    .groups()
                    .into_iter()
                    .find(|group| {
                        group.name == "window-close"
                            && group.fields.get("window").map(String::as_str)
                                == Some(window_id.as_str())
                    })
                    .expect("closing the window must open `window-close`");

                let lines = trace.lines();
                let closed_idx = lines
                    .iter()
                    .position(|line| {
                        line.group == Some(pending_group.id)
                            && line.level == tracing::Level::DEBUG
                            && line
                                .fields
                                .get("result")
                                .is_some_and(|value| value.trim_matches('"') == "closed")
                    })
                    .expect("missing `result = closed` line in `window-fullscreen`");
                let view_dropped_idx = lines
                    .iter()
                    .position(|line| {
                        line.group == Some(close_group.id)
                            && line.level == tracing::Level::DEBUG
                            && line.message == "view dropped"
                    })
                    .expect("missing `view dropped` line in `window-close`");
                assert!(
                    closed_idx < view_dropped_idx,
                    "`window-fullscreen` must end with `result = closed` before `window-close` finishes \
                 (entering={entering}, closed_idx={closed_idx}, view_dropped_idx={view_dropped_idx}): \
                 {lines:#?}"
                );

                let lines_after_close = trace.lines().len();
                let groups_after_close = trace.groups().len();
                for _ in 0..10 {
                    app.executor().advance_clock(Duration::from_millis(300));
                    app.run_until_parked();
                }
                assert_eq!(
                    trace.lines().len(),
                    lines_after_close,
                    "no fullscreen poll or trace lines may run after window close (entering={entering}): {:#?}",
                    &trace.lines()[lines_after_close..]
                );
                assert_eq!(
                    trace.groups().len(),
                    groups_after_close,
                    "no new groups may open after window close (entering={entering}): {:#?}",
                    &trace.groups()[groups_after_close..]
                );
                trace.assert_no_errors();
            });
            app.quit();
            app.run_until_parked();
        }
    });
}

#[gpui::test(iterations = 20)]
fn uninstalled_simulation_seams_emit_no_fullscreen_trace_and_run_direct_transitions(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let app = cx.new_app();
        capture_logs_on_all_threads(|trace| {
            app.update(|cx| {
                yard_ui::init(cx);
                yard_shell::init(cx);
                bind_default_keys(cx);
            });

            let window = {
                let __yard_open =
                    app.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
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
            let handle = AnyWindowHandle::from(window);
            let window_id = handle.window_id().as_u64().to_string();
            let mut visual = VisualTestContext::from_window(handle, &app);
            visual.update(|window, _| window.activate_window());
            draw(&mut visual);

            // Calling `complete_fullscreen_transition` without installing simulation seams is a no-op
            // and opens no `window-fullscreen` group.
            visual.update(complete_fullscreen_transition);
            visual.run_until_parked();
            assert!(
                trace
                    .groups()
                    .iter()
                    .all(|group| group.name != "window-fullscreen"),
                "uninstalled simulation seam must not open `window-fullscreen`"
            );

            // `ToggleFullScreen` runs directly and completes synchronously.
            visual.update(|window, cx| window.dispatch_action(Box::new(ToggleFullScreen), cx));
            visual.run_until_parked();
            visual.update(complete_fullscreen_transition);
            visual.run_until_parked();
            visual.update(|window, cx| window.dispatch_action(Box::new(ToggleFullScreen), cx));
            visual.run_until_parked();

            let groups: Vec<_> = trace
                .groups()
                .into_iter()
                .filter(|group| group.name == "window-fullscreen")
                .collect();
            assert_eq!(groups.len(), 2, "{groups:#?}");
            assert_fullscreen_group_result(trace, &groups[0], &window_id, "true", "entered");
            assert_fullscreen_group_result(trace, &groups[1], &window_id, "false", "exited");
            trace.assert_no_errors();
        });
        app.quit();
        app.run_until_parked();
    });
}
