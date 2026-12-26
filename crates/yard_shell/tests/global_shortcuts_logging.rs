//! Lifecycle trace and diagnostic log tests for `yard_shell/global_shortcuts`
//! (#77 part A).
//!
//! Alone in this binary: uses `yard_test::capture_logs_on_all_threads` so no
//! other test can race on tracing's callsite interest cache or the process-wide
//! diagnostic logger. Designed to pass reliably across 20 consecutive runs.
//!
//! Assumed logging seams in addition to `global_shortcuts.rs`:
//! - `GlobalShortcutNativeDetails { label: Option<String>, native_error: Option<String>, window_title: Option<String>, focused_app: Option<String> }`
//!   with redacted `Debug`, installed on a memory backend via
//!   `GlobalShortcutBackend::set_native_details(GlobalShortcutNativeDetails)`.
//! - Lifecycle groups & fields from `docs/src/development/global-shortcuts.md`:
//!   - `global-shortcut-register{extension, backend}` (`INFO` span, 2 fields)
//!     -> ends with a `DEBUG` line carrying `result` (`"registered"`,
//!     `"invalid-chord"`, `"duplicate-id"`, `"already-registered"`, `"conflict"`,
//!     `"unavailable"`, `"failed"`, or `"cancelled"`).
//!   - Expected refusals emit an `INFO` line inside `global-shortcut-register`
//!     carrying a fixed `reason` (`"invalid-chord"`, `"duplicate-id"`,
//!     `"already-registered"`, `"conflict"`, `"no-backend"`, `"shutting-down"`,
//!     `"wayland"`, `"unknown-session"`, `"no-service"`, `"unsupported-platform"`).
//!   - `global-shortcut-unregister{extension, backend, cause}` (`INFO` span,
//!     3 fields, `cause` in `"drop"`, `"close"`, `"quit"`) -> ends with a `DEBUG`
//!     line carrying `result` (`"unregistered"` or `"failed"`).
//!   - Press delivery logs at `TRACE` with fixed fields (`extension`, `backend`)
//!     and never logs above `TRACE`.
//!   - Handled native failures (`fail_next_register`, `fail_next_unregister`)
//!     emit `WARN` in the lifecycle trace every time and one diagnostic
//!     `log::warn!` per failure kind, with zero `ERROR` lines.
//!   - Privacy: no chord, key, extension-chosen shortcut id, label, native error
//!     text, window title/handle, or other application name appears in any line.

#[path = "support/all_threads_lock.rs"]
mod all_threads_lock;

use futures::FutureExt as _;
use gpui::{AnyWindowHandle, TestAppContext, WindowOptions, px, size};
use std::{cell::Cell, fmt::Write as _, rc::Rc};
use tracing::Level;
use yard_shell::{
    Extension, GlobalShortcutBackend, GlobalShortcutError, GlobalShortcutNativeDetails,
    GlobalShortcutUnavailable, new_shell, set_global_shortcuts_backend, set_window_title,
};
use yard_test::{Trace, TraceGroup, capture_logs_on_all_threads};

yard_test::install_before_main!();

const CANARY_CHORD_PRIMARY: &str = "ctrl-alt-shift-f9";
const CANARY_KEY_PRIMARY: &str = "f9";
const CANARY_CHORD_SECONDARY: &str = "ctrl-alt-shift-f8";
const CANARY_KEY_SECONDARY: &str = "f8";
const CANARY_CHORD_INVALID: &str = "ctrl-canary_bad_key_77a1";
const CANARY_INVALID_TOKEN: &str = "canary_bad_key_77a1";
const CANARY_ID_PRIMARY: &str = "canary-shortcut-id-alpha-91b2";
const CANARY_ID_SECONDARY: &str = "canary-shortcut-id-beta-44c8";
const CANARY_LABEL: &str = "CANARY_LABEL_QuickCapture_Secret_38d4";
const CANARY_NATIVE_ERROR: &str = "OSStatus(-9878): CANARY_CARBON_ERR_55e9";
const CANARY_WINDOW_TITLE: &str = "CANARY_WINDOW_PrivateVault_66f0";
const CANARY_WINDOW_ID_PREFIX: &str = "WindowId";
const CANARY_FOCUSED_APP: &str = "CANARY_OTHER_APP_1Password_22a7";

const ALL_CANARIES: [&str; 12] = [
    CANARY_CHORD_PRIMARY,
    CANARY_KEY_PRIMARY,
    CANARY_CHORD_SECONDARY,
    CANARY_KEY_SECONDARY,
    CANARY_INVALID_TOKEN,
    CANARY_ID_PRIMARY,
    CANARY_ID_SECONDARY,
    CANARY_LABEL,
    CANARY_NATIVE_ERROR,
    CANARY_WINDOW_TITLE,
    CANARY_WINDOW_ID_PREFIX,
    CANARY_FOCUSED_APP,
];

fn planted_details() -> GlobalShortcutNativeDetails {
    GlobalShortcutNativeDetails {
        label: Some(CANARY_LABEL.to_owned()),
        native_error: Some(CANARY_NATIVE_ERROR.to_owned()),
        window_title: Some(CANARY_WINDOW_TITLE.to_owned()),
        focused_app: Some(CANARY_FOCUSED_APP.to_owned()),
    }
}

fn resolve<F: Future>(future: F, cx: &mut TestAppContext) -> F::Output {
    let mut future = std::pin::pin!(future);
    cx.run_until_parked();
    future
        .as_mut()
        .now_or_never()
        .expect("global-shortcut future should resolve once parked")
}

fn groups_named(trace: &Trace, name: &str) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == name)
        .collect()
}

fn diagnostic_warns(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.level == log::Level::Warn && record.target.starts_with("yard_shell")
        })
        .map(|record| record.message)
        .collect()
}

fn assert_register_group(
    trace: &Trace,
    group: &TraceGroup,
    expected_extension: &str,
    expected_backend: &str,
    expected_result: &str,
) {
    assert_eq!(group.name, "global-shortcut-register");
    assert_eq!(group.level, Level::INFO);
    assert_eq!(
        group.fields.get("extension").map(String::as_str),
        Some(expected_extension),
        "global-shortcut-register must carry extension={expected_extension:?}: {group:#?}"
    );
    assert_eq!(
        group.fields.get("backend").map(String::as_str),
        Some(expected_backend),
        "global-shortcut-register must carry backend={expected_backend:?}: {group:#?}"
    );
    assert_eq!(
        group.fields.len(),
        2,
        "global-shortcut-register must carry only extension and backend: {group:#?}"
    );
    assert_terminal_debug_result(trace, group, expected_result);
}

fn assert_unregister_group(
    trace: &Trace,
    group: &TraceGroup,
    expected_extension: &str,
    expected_backend: &str,
    expected_cause: &str,
    expected_result: &str,
) {
    assert_eq!(group.name, "global-shortcut-unregister");
    assert_eq!(group.level, Level::INFO);
    assert_eq!(
        group.fields.get("extension").map(String::as_str),
        Some(expected_extension),
        "global-shortcut-unregister must carry extension={expected_extension:?}: {group:#?}"
    );
    assert_eq!(
        group.fields.get("backend").map(String::as_str),
        Some(expected_backend),
        "global-shortcut-unregister must carry backend={expected_backend:?}: {group:#?}"
    );
    assert_eq!(
        group.fields.get("cause").map(String::as_str),
        Some(expected_cause),
        "global-shortcut-unregister must carry cause={expected_cause:?}: {group:#?}"
    );
    assert_eq!(
        group.fields.len(),
        3,
        "global-shortcut-unregister must carry only extension, backend, cause: {group:#?}"
    );
    assert_terminal_debug_result(trace, group, expected_result);
}

fn assert_terminal_debug_result(trace: &Trace, group: &TraceGroup, expected_result: &str) {
    let lines = trace.lines_in(group);
    let last = lines
        .last()
        .unwrap_or_else(|| panic!("group {} must end with a DEBUG result line", group.name));
    assert_eq!(
        last.level,
        Level::DEBUG,
        "terminal line of {} must be DEBUG: {lines:#?}",
        group.name
    );
    assert_eq!(
        last.fields.get("result").map(String::as_str),
        Some(expected_result),
        "terminal line of {} must carry result={expected_result:?}: {lines:#?}",
        group.name
    );
    let result_count = lines
        .iter()
        .filter(|line| line.fields.contains_key("result"))
        .count();
    assert_eq!(
        result_count, 1,
        "group {} must emit exactly one result line: {lines:#?}",
        group.name
    );
}

#[gpui::test]
fn register_unregister_and_press_emit_contract_groups_fields_debug_results_and_trace_activations(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let backend = GlobalShortcutBackend::memory();
        let (capture, clipboard) = cx.update(|cx| {
            set_global_shortcuts_backend(cx, backend.clone());
            (
                Extension::new(cx, "quick_capture").unwrap(),
                Extension::new(cx, "clipboard").unwrap(),
            )
        });

        // 1. Register two shortcuts, deliver a press (with a repeat and release), drop one, close one,
        //    register a third, and commit quit.
        let presses = Rc::new(Cell::new(0usize));
        capture_logs_on_all_threads(|trace| {
            let presses_cb = presses.clone();
            let reg_drop = resolve(
                cx.update(|cx| {
                    capture.register_global_shortcut(cx, "slot-a", "ctrl-alt-f8", move |_| {
                        presses_cb.set(presses_cb.get() + 1);
                    })
                }),
                cx,
            )
            .unwrap();

            let reg_close = resolve(
                cx.update(|cx| {
                    clipboard.register_global_shortcut(cx, "slot-b", "ctrl-alt-f9", |_| {})
                }),
                cx,
            )
            .unwrap();

            let reg_groups = groups_named(trace, "global-shortcut-register");
            assert_eq!(reg_groups.len(), 2, "{reg_groups:#?}");
            assert_register_group(
                trace,
                &reg_groups[0],
                "quick_capture",
                "memory",
                "registered",
            );
            assert_register_group(trace, &reg_groups[1], "clipboard", "memory", "registered");
            assert!(groups_named(trace, "global-shortcut-unregister").is_empty());

            let lines_before_press = trace.lines().len();
            backend.press_chord("ctrl-alt-f8");
            backend.repeat_chord("ctrl-alt-f8");
            backend.release_chord("ctrl-alt-f8");
            cx.run_until_parked();
            assert_eq!(presses.get(), 1);

            let press_lines = &trace.lines()[lines_before_press..];
            let above_trace: Vec<_> = press_lines
                .iter()
                .filter(|line| line.level < Level::TRACE && line.target.starts_with("yard_shell"))
                .collect();
            assert!(
                above_trace.is_empty(),
                "press delivery, repeat, and release must never log above TRACE: {above_trace:#?}"
            );
            let trace_activations: Vec<_> = press_lines
                .iter()
                .filter(|line| {
                    line.level == Level::TRACE
                        && line.fields.get("extension").map(String::as_str) == Some("quick_capture")
                        && line.fields.get("backend").map(String::as_str) == Some("memory")
                })
                .collect();
            assert_eq!(
                trace_activations.len(),
                1,
                "one delivered press must emit one TRACE activation line with fixed extension & backend fields: {press_lines:#?}"
            );

            // Release first registration by dropping it -> cause = "drop".
            drop(reg_drop);
            cx.run_until_parked();
            let unreg_after_drop = groups_named(trace, "global-shortcut-unregister");
            assert_eq!(unreg_after_drop.len(), 1, "{unreg_after_drop:#?}");
            assert_unregister_group(
                trace,
                &unreg_after_drop[0],
                "quick_capture",
                "memory",
                "drop",
                "unregistered",
            );

            // Release second registration via close() -> cause = "close".
            assert_eq!(resolve(reg_close.close(), cx), Ok(()));
            let unreg_after_close = groups_named(trace, "global-shortcut-unregister");
            assert_eq!(unreg_after_close.len(), 2, "{unreg_after_close:#?}");
            assert_unregister_group(
                trace,
                &unreg_after_close[1],
                "clipboard",
                "memory",
                "close",
                "unregistered",
            );

            // Hold a third registration across committed quit -> cause = "quit".
            let _reg_quit = resolve(
                cx.update(|cx| {
                    capture.register_global_shortcut(cx, "slot-c", "ctrl-alt-f10", |_| {})
                }),
                cx,
            )
            .unwrap();
            cx.quit();
            cx.run_until_parked();

            let unreg_after_quit = groups_named(trace, "global-shortcut-unregister");
            assert_eq!(unreg_after_quit.len(), 3, "{unreg_after_quit:#?}");
            assert_unregister_group(
                trace,
                &unreg_after_quit[2],
                "quick_capture",
                "memory",
                "quit",
                "unregistered",
            );

            assert!(diagnostic_warns(trace).is_empty());
            trace.assert_no_errors();
        });
    });
}

#[gpui::test]
fn refusals_log_info_with_fixed_reasons_and_debug_results_without_warns_or_errors(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let backend = GlobalShortcutBackend::memory();
        let (capture, clipboard) = cx.update(|cx| {
            set_global_shortcuts_backend(cx, backend.clone());
            (
                Extension::new(cx, "quick_capture").unwrap(),
                Extension::new(cx, "clipboard").unwrap(),
            )
        });

        // Establish one active registration before capturing so we can trigger DuplicateId and AlreadyRegistered.
        let _held = resolve(
            cx.update(|cx| {
                capture.register_global_shortcut(cx, "active-id", "ctrl-alt-f8", |_| {})
            }),
            cx,
        )
        .unwrap();
        backend.reserve_system_chord("ctrl-alt-f10");

        let unconfigured = cx.new_app();
        let bare = unconfigured.update(|cx| Extension::new(cx, "bare").unwrap());

        capture_logs_on_all_threads(|trace| {
            // 0. InvalidChord
            assert_eq!(
                resolve(
                    cx.update(|cx| capture.register_global_shortcut(cx, "bad", "shift-f9", |_| {})),
                    cx,
                )
                .unwrap_err(),
                GlobalShortcutError::InvalidChord
            );

            // 1. DuplicateId
            assert_eq!(
                resolve(
                    cx.update(|cx| {
                        capture.register_global_shortcut(cx, "active-id", "ctrl-alt-f11", |_| {})
                    }),
                    cx,
                )
                .unwrap_err(),
                GlobalShortcutError::DuplicateId
            );

            // 2. AlreadyRegistered
            assert_eq!(
                resolve(
                    cx.update(|cx| {
                        clipboard.register_global_shortcut(cx, "other-id", "alt-ctrl-f8", |_| {})
                    }),
                    cx,
                )
                .unwrap_err(),
                GlobalShortcutError::AlreadyRegistered
            );

            // 3. Conflict (system owns chord)
            assert_eq!(
                resolve(
                    cx.update(|cx| {
                        clipboard.register_global_shortcut(cx, "sys-id", "ctrl-alt-f10", |_| {})
                    }),
                    cx,
                )
                .unwrap_err(),
                GlobalShortcutError::Conflict
            );

            // 4..=7. Unavailable session/platform reasons
            for reason in [
                GlobalShortcutUnavailable::Wayland,
                GlobalShortcutUnavailable::UnknownSession,
                GlobalShortcutUnavailable::NoService,
                GlobalShortcutUnavailable::UnsupportedPlatform,
            ] {
                backend.set_unavailable(Some(reason));
                assert_eq!(
                    resolve(
                        cx.update(|cx| {
                            clipboard.register_global_shortcut(
                                cx,
                                "unavail",
                                "ctrl-alt-f11",
                                |_| {},
                            )
                        }),
                        cx,
                    )
                    .unwrap_err(),
                    GlobalShortcutError::Unavailable(reason)
                );
            }
            backend.set_unavailable(None);

            // 8. Missing backend -> backend="none", reason="no-backend", result="unavailable"
            let bare_task = unconfigured
                .update(|cx| bare.register_global_shortcut(cx, "bare-id", "ctrl-alt-f1", |_| {}));
            unconfigured.run_until_parked();
            assert_eq!(
                bare_task.now_or_never().unwrap().unwrap_err(),
                GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::NoBackend)
            );

            // 9. ShuttingDown after quit
            cx.quit();
            cx.run_until_parked();
            assert_eq!(
                resolve(
                    cx.update(|cx| {
                        capture.register_global_shortcut(cx, "post-quit", "ctrl-alt-f11", |_| {})
                    }),
                    cx,
                )
                .unwrap_err(),
                GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::ShuttingDown)
            );

            let groups = groups_named(trace, "global-shortcut-register");
            let expected = [
                ("quick_capture", "memory", "invalid-chord", "invalid-chord"),
                ("quick_capture", "memory", "duplicate-id", "duplicate-id"),
                (
                    "clipboard",
                    "memory",
                    "already-registered",
                    "already-registered",
                ),
                ("clipboard", "memory", "conflict", "conflict"),
                ("clipboard", "memory", "wayland", "unavailable"),
                ("clipboard", "memory", "unknown-session", "unavailable"),
                ("clipboard", "memory", "no-service", "unavailable"),
                ("clipboard", "memory", "unsupported-platform", "unavailable"),
                ("bare", "none", "no-backend", "unavailable"),
                ("quick_capture", "memory", "shutting-down", "unavailable"),
            ];
            assert_eq!(groups.len(), expected.len(), "{groups:#?}");

            for (idx, (ext_name, backend_code, expected_reason, expected_result)) in
                expected.into_iter().enumerate()
            {
                let group = &groups[idx];
                assert_register_group(trace, group, ext_name, backend_code, expected_result);
                let lines = trace.lines_in(group);
                assert!(
                    lines.iter().any(|line| {
                        line.level == Level::INFO
                            && line.fields.get("reason").map(String::as_str)
                                == Some(expected_reason)
                    }),
                    "refusal #{idx} must log an INFO line with fixed reason={expected_reason:?}: {lines:#?}"
                );
            }

            assert!(
                diagnostic_warns(trace).is_empty(),
                "expected refusals must emit zero diagnostic WARNs: {:#?}",
                diagnostic_warns(trace)
            );
            trace.assert_no_errors();
        });
        unconfigured.quit();
        unconfigured.run_until_parked();
    });
}

#[gpui::test]
fn cancelled_pending_register_and_native_failures_log_expected_results_and_deduplicated_warns(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let backend = GlobalShortcutBackend::memory();
        let capture = cx.update(|cx| {
            set_global_shortcuts_backend(cx, backend.clone());
            Extension::new(cx, "quick_capture").unwrap()
        });

        // 1. Cancelled pending request logs result="cancelled", and late grant logs one drop release.
        backend.set_manual_register(true);
        capture_logs_on_all_threads(|trace| {
            let pending_task = cx.update(|cx| {
                capture.register_global_shortcut(cx, "cancel-me", "ctrl-alt-f1", |_| {})
            });
            cx.run_until_parked();
            let pending = backend
                .take_pending_register()
                .expect("pending manual registration");

            drop(pending_task);
            cx.run_until_parked();

            let reg_groups = groups_named(trace, "global-shortcut-register");
            assert_eq!(reg_groups.len(), 1, "{reg_groups:#?}");
            assert_register_group(
                trace,
                &reg_groups[0],
                "quick_capture",
                "memory",
                "cancelled",
            );
            assert!(groups_named(trace, "global-shortcut-unregister").is_empty());

            let _late_id = pending.confirm();
            cx.run_until_parked();

            let unreg_groups = groups_named(trace, "global-shortcut-unregister");
            assert_eq!(
                unreg_groups.len(),
                1,
                "cleaning up a late native grant must log one global-shortcut-unregister group: {unreg_groups:#?}"
            );
            assert_unregister_group(
                trace,
                &unreg_groups[0],
                "quick_capture",
                "memory",
                "drop",
                "unregistered",
            );
            assert!(diagnostic_warns(trace).is_empty());
            trace.assert_no_errors();
        });

        // 2. Native register and unregister failures log WARN in trace every time, one diagnostic
        //    log::warn! per failure kind, and zero ERROR lines.
        backend.set_manual_register(false);
        capture_logs_on_all_threads(|trace| {
            for _ in 0..2 {
                backend.fail_next_register();
                assert_eq!(
                    resolve(
                        cx.update(|cx| {
                            capture.register_global_shortcut(cx, "fail-reg", "ctrl-alt-f2", |_| {})
                        }),
                        cx,
                    )
                    .unwrap_err(),
                    GlobalShortcutError::Failed
                );
            }
            assert_eq!(
                diagnostic_warns(trace).len(),
                1,
                "repeated native register failures must emit one diagnostic WARN: {:#?}",
                diagnostic_warns(trace)
            );

            for (idx, chord) in ["ctrl-alt-f3", "ctrl-alt-f4"].into_iter().enumerate() {
                let id = format!("fail-unreg-{idx}");
                let reg = resolve(
                    cx.update(|cx| capture.register_global_shortcut(cx, &id, chord, |_| {})),
                    cx,
                )
                .unwrap();
                backend.fail_next_unregister();
                assert_eq!(resolve(reg.close(), cx), Err(GlobalShortcutError::Failed));
            }
            assert_eq!(
                diagnostic_warns(trace).len(),
                2,
                "unregister failures must add one diagnostic WARN of their own kind: {:#?}",
                diagnostic_warns(trace)
            );

            let reg_groups = groups_named(trace, "global-shortcut-register");
            assert_eq!(reg_groups.len(), 4);
            for failed_reg in &reg_groups[..2] {
                let lines = trace.lines_in(failed_reg);
                assert!(
                    lines.iter().any(|line| line.level == Level::WARN),
                    "each failed register must still emit WARN in lifecycle trace: {lines:#?}"
                );
                assert_register_group(trace, failed_reg, "quick_capture", "memory", "failed");
            }

            let unreg_groups = groups_named(trace, "global-shortcut-unregister");
            assert_eq!(unreg_groups.len(), 2);
            for failed_unreg in &unreg_groups {
                let lines = trace.lines_in(failed_unreg);
                assert!(
                    lines.iter().any(|line| line.level == Level::WARN),
                    "each failed unregister must still emit WARN in lifecycle trace: {lines:#?}"
                );
                assert_unregister_group(
                    trace,
                    failed_unreg,
                    "quick_capture",
                    "memory",
                    "close",
                    "failed",
                );
            }

            trace.assert_no_errors();
        });
    });
}

#[gpui::test]
fn planted_chords_keys_extension_ids_labels_native_errors_windows_and_other_apps_never_appear(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let backend = GlobalShortcutBackend::memory();
        backend.set_native_details(planted_details());
        let (capture, clipboard) = cx.update(|cx| {
            yard_ui::init(cx);
            set_window_title(cx, CANARY_WINDOW_TITLE);
            set_global_shortcuts_backend(cx, backend.clone());
            (
                Extension::new(cx, "quick_capture").unwrap(),
                Extension::new(cx, "clipboard").unwrap(),
            )
        });

        // Open a real Shell window carrying CANARY_WINDOW_TITLE before starting capture so window
        // boot logs do not pollute the global-shortcuts capture while the window remains active.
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
        cx.simulate_window_resize(window.into(), size(px(640.), px(480.)));
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| {
                window.activate_window();
                window.refresh();
                let _ = window.draw(cx);
            })
            .unwrap();
        cx.run_until_parked();

        capture_logs_on_all_threads(|trace| {
            // 1. Successful registrations with planted IDs and chords.
            let reg_primary = resolve(
                cx.update(|cx| {
                    capture.register_global_shortcut(
                        cx,
                        CANARY_ID_PRIMARY,
                        CANARY_CHORD_PRIMARY,
                        |_| {},
                    )
                }),
                cx,
            )
            .unwrap();

            // 2. Press, repeat, and release on planted chord.
            backend.press_chord(CANARY_CHORD_PRIMARY);
            backend.repeat_chord(CANARY_CHORD_PRIMARY);
            backend.release_chord(CANARY_CHORD_PRIMARY);
            cx.run_until_parked();

            // 3. Invalid chord, DuplicateId, AlreadyRegistered, and system Conflict with planted values.
            let err_invalid = resolve(
                cx.update(|cx| {
                    capture.register_global_shortcut(
                        cx,
                        CANARY_ID_SECONDARY,
                        CANARY_CHORD_INVALID,
                        |_| {},
                    )
                }),
                cx,
            )
            .unwrap_err();
            assert_eq!(err_invalid, GlobalShortcutError::InvalidChord);

            let err_dup = resolve(
                cx.update(|cx| {
                    capture.register_global_shortcut(
                        cx,
                        CANARY_ID_PRIMARY,
                        CANARY_CHORD_SECONDARY,
                        |_| {},
                    )
                }),
                cx,
            )
            .unwrap_err();
            assert_eq!(err_dup, GlobalShortcutError::DuplicateId);

            let err_already = resolve(
                cx.update(|cx| {
                    clipboard.register_global_shortcut(
                        cx,
                        CANARY_ID_SECONDARY,
                        CANARY_CHORD_PRIMARY,
                        |_| {},
                    )
                }),
                cx,
            )
            .unwrap_err();
            assert_eq!(err_already, GlobalShortcutError::AlreadyRegistered);

            backend.reserve_system_chord(CANARY_CHORD_SECONDARY);
            let err_conflict = resolve(
                cx.update(|cx| {
                    clipboard.register_global_shortcut(
                        cx,
                        CANARY_ID_SECONDARY,
                        CANARY_CHORD_SECONDARY,
                        |_| {},
                    )
                }),
                cx,
            )
            .unwrap_err();
            assert_eq!(err_conflict, GlobalShortcutError::Conflict);
            backend.release_system_chord(CANARY_CHORD_SECONDARY);

            // 4. Native register failure, close unregister failure, and quit cleanup with planted details.
            backend.fail_next_register();
            let err_reg_fail = resolve(
                cx.update(|cx| {
                    clipboard.register_global_shortcut(
                        cx,
                        CANARY_ID_SECONDARY,
                        CANARY_CHORD_SECONDARY,
                        |_| {},
                    )
                }),
                cx,
            )
            .unwrap_err();
            assert_eq!(err_reg_fail, GlobalShortcutError::Failed);

            let reg_secondary = resolve(
                cx.update(|cx| {
                    clipboard.register_global_shortcut(
                        cx,
                        CANARY_ID_SECONDARY,
                        CANARY_CHORD_SECONDARY,
                        |_| {},
                    )
                }),
                cx,
            )
            .unwrap();

            let formatted_registrations = format!("{reg_primary:?} {reg_secondary:?}");
            backend.fail_next_unregister();
            let err_close_fail = resolve(reg_secondary.close(), cx).unwrap_err();
            assert_eq!(err_close_fail, GlobalShortcutError::Failed);

            cx.quit();
            cx.run_until_parked();
            drop(reg_primary);

            let details = planted_details();
            let ops = backend.operations();
            let mut dump = String::new();
            for group in trace.groups() {
                let _ = write!(dump, "group({} {:?}) ", group.name, group.fields);
            }
            for line in trace.lines() {
                let _ = write!(dump, "line({:?} {:?}) ", line.message, line.fields);
            }
            for record in trace.records() {
                let _ = write!(dump, "record({:?}) ", record.message);
            }
            let _ = write!(
                dump,
                "{formatted_registrations} {backend:?} {details:?} {ops:?} \
             {err_invalid:?} {err_invalid} {err_dup:?} {err_dup} \
             {err_already:?} {err_already} {err_conflict:?} {err_conflict} \
             {err_reg_fail:?} {err_reg_fail} {err_close_fail:?} {err_close_fail}"
            );

            for canary in ALL_CANARIES {
                assert!(
                    !dump.contains(canary),
                    "planted sensitive value {canary:?} leaked into trace, diagnostic log, or Debug/Display:\n{dump}"
                );
            }
            trace.assert_no_errors();
        });
    });
}

#[gpui::test]
fn dropped_pending_request_without_grant_opens_no_unregister_group_while_late_grant_opens_one(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let backend = GlobalShortcutBackend::memory();
        backend.set_manual_register(true);
        let capture = cx.update(|cx| {
            set_global_shortcuts_backend(cx, backend.clone());
            Extension::new(cx, "quick_capture").unwrap()
        });

        // 1. Dropping a pending request before any grant opens no global-shortcut-unregister group;
        //    a late native Conflict or Failed reply must STILL open no global-shortcut-unregister group.
        capture_logs_on_all_threads(|trace| {
            let req_conflict = cx.update(|cx| {
                capture.register_global_shortcut(cx, "drop-conflict", "ctrl-alt-f1", |_| {})
            });
            let req_fail = cx.update(|cx| {
                capture.register_global_shortcut(cx, "drop-fail", "ctrl-alt-f2", |_| {})
            });
            cx.run_until_parked();

            let pending_conflict = backend
                .take_pending_register()
                .expect("pending conflict registration");
            let pending_fail = backend
                .take_pending_register()
                .expect("pending fail registration");

            drop(req_conflict);
            drop(req_fail);
            cx.run_until_parked();

            assert!(
                groups_named(trace, "global-shortcut-unregister").is_empty(),
                "dropping pending requests before grant must open no global-shortcut-unregister group"
            );

            pending_conflict.conflict();
            pending_fail.fail();
            cx.run_until_parked();

            assert!(
                groups_named(trace, "global-shortcut-unregister").is_empty(),
                "late refusal/failure on dropped pending requests must open no global-shortcut-unregister group"
            );

            let reg_groups = groups_named(trace, "global-shortcut-register");
            assert_eq!(reg_groups.len(), 2, "{reg_groups:#?}");
            assert_register_group(
                trace,
                &reg_groups[0],
                "quick_capture",
                "memory",
                "cancelled",
            );
            assert_register_group(
                trace,
                &reg_groups[1],
                "quick_capture",
                "memory",
                "cancelled",
            );
            assert!(diagnostic_warns(trace).is_empty());
            trace.assert_no_errors();
        });

        // 2. Same rule across quit: pending requests retired at quit open no unregister group on quit
        //    or on late refusal, while a late grant after quit is released inside one unregister group
        //    with cause="quit".
        capture_logs_on_all_threads(|trace| {
            let req_quit_refused = cx.update(|cx| {
                capture.register_global_shortcut(cx, "quit-refused", "ctrl-alt-f3", |_| {})
            });
            let req_quit_granted = cx.update(|cx| {
                capture.register_global_shortcut(cx, "quit-granted", "ctrl-alt-f4", |_| {})
            });
            cx.run_until_parked();

            let pending_refused = backend
                .take_pending_register()
                .expect("pending quit-refused registration");
            let pending_granted = backend
                .take_pending_register()
                .expect("pending quit-granted registration");

            cx.quit();
            cx.run_until_parked();

            assert!(
                groups_named(trace, "global-shortcut-unregister").is_empty(),
                "retiring ungranted pending requests at quit must open no global-shortcut-unregister group"
            );

            pending_refused.conflict();
            cx.run_until_parked();
            assert!(
                groups_named(trace, "global-shortcut-unregister").is_empty(),
                "late conflict after quit must open no global-shortcut-unregister group"
            );

            let _late_id = pending_granted.confirm();
            cx.run_until_parked();
            let unreg_groups = groups_named(trace, "global-shortcut-unregister");
            assert_eq!(
                unreg_groups.len(),
                1,
                "late grant after quit must be released inside one global-shortcut-unregister group: {unreg_groups:#?}"
            );
            assert_unregister_group(
                trace,
                &unreg_groups[0],
                "quick_capture",
                "memory",
                "quit",
                "unregistered",
            );

            assert_eq!(
                resolve(req_quit_refused, cx).unwrap_err(),
                GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::ShuttingDown)
            );
            assert_eq!(
                resolve(req_quit_granted, cx).unwrap_err(),
                GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::ShuttingDown)
            );
            assert!(diagnostic_warns(trace).is_empty());
            trace.assert_no_errors();
        });
    });
}
