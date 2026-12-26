//! Lifecycle trace and diagnostic log tests for `yard_shell/dock_taskbar`
//! (#72 part B: attention).
//!
//! Alone in this binary: uses `yard_test::capture_logs_on_all_threads` so no
//! other test can race on tracing's callsite interest cache or the process-wide
//! diagnostic logger. Designed to pass reliably across 20 consecutive runs.
//!
//! Assumed logging contract from `docs/src/development/dock-taskbar.md`:
//! - `dock-attention{extension, backend, operation}` at `INFO` with exact 3 fields:
//!   - `extension`: extension namespace (e.g. `"mail"`, `"chat"`)
//!   - `backend`: backend code (`"memory"`, `"none"`, `"macos"`, `"windows"`, `"linux"`)
//!   - `operation`: fixed value (`"request"` or `"cancel"`)
//!   - ends with a `DEBUG` line carrying `result`:
//!     - `"submitted"` (request succeeded)
//!     - `"cleared"` (cancel / automatic end succeeded)
//!     - `"already-active"` (window already active)
//!     - `"already-owned"` (another extension owns attention)
//!     - `"unavailable"` (backend unavailable or shutting down)
//!     - `"failed"` (backend failure)
//! - `dock-taskbar-clear{backend, reason = "quit"}` clears attention on quit
//!   and ends with `DEBUG` `result = "cleared"`.
//! - Expected refusals emit an `INFO` line with a fixed `reason` field and zero
//!   diagnostic `WARN`s or `ERROR`s.
//! - Recovered failures emit one diagnostic `log::warn!` per `DockTaskbarFailure`
//!   kind while still logging `WARN` in the lifecycle trace every time; zero `ERROR`s.
//! - No window title, window handle, path, native error text, or D-Bus payload
//!   appears in any log line, span field, diagnostic record, or `Debug` output.

#[path = "support/all_threads_lock.rs"]
mod all_threads_lock;

use futures::FutureExt as _;
use gpui::{
    AnyWindowHandle, TestAppContext, VisualTestContext, WindowHandle, WindowOptions, px, size,
};
use std::{fmt::Write as _, time::Duration};
use tracing::Level;
use yard_shell::{
    self as shell, DOCK_ATTENTION_TIMEOUT, DockAttentionRequest, DockAttentionResult,
    DockTaskbarBackend, DockTaskbarFailure, DockTaskbarNativeDetails, DockTaskbarOp,
    DockTaskbarResult, DockTaskbarUnavailable, Extension, Shell,
    dock_taskbar_adapters::{
        linux::{
            X11_NET_WM_STATE_ADD, X11_SOURCE_APPLICATION, X11ClientMessage,
            build_launcher_urgent_message,
        },
        windows::{WIN_FLASHW_TRAY, WinFlashInfo},
    },
    new_shell,
};
use yard_test::{Trace, TraceGroup, capture_logs_on_all_threads};

yard_test::install_before_main!();

const CANARY_WINDOW_TITLE: &str = "Secret Inbox - Q4 Board Memo 9f3c";
const CANARY_WINDOW_HANDLE: &str = "HWND(0xDEAD_BEEF_7331)";
const CANARY_DESKTOP_PATH: &str = "/Users/canary/Applications/SecretMail.app/secret.desktop";
const CANARY_NATIVE_ERROR: &str = "HRESULT(0x80070005): CANARY_NATIVE_ERR_8f2a";
const CANARY_DBUS_PAYLOAD: &str = "application://canary.secret.desktop {urgent: true}";

const ALL_CANARIES: [&str; 5] = [
    CANARY_WINDOW_TITLE,
    CANARY_WINDOW_HANDLE,
    CANARY_DESKTOP_PATH,
    CANARY_NATIVE_ERROR,
    CANARY_DBUS_PAYLOAD,
];

fn planted_details() -> DockTaskbarNativeDetails {
    DockTaskbarNativeDetails {
        window_handle: Some(CANARY_WINDOW_HANDLE.to_owned()),
        desktop_path: Some(CANARY_DESKTOP_PATH.to_owned()),
        native_error: Some(CANARY_NATIVE_ERROR.to_owned()),
        dbus_payload: Some(CANARY_DBUS_PAYLOAD.to_owned()),
    }
}

fn resolve<F: Future + Unpin>(task: F, cx: &mut TestAppContext) -> F::Output {
    cx.run_until_parked();
    task.now_or_never()
        .expect("dock-attention task should resolve once parked")
}

fn open_titled_window(cx: &mut TestAppContext, title: &str) -> WindowHandle<Shell> {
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
            window.set_window_title(title);
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
}

fn activate_window(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
}

fn deactivate_window(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    VisualTestContext::from_window(window.into(), cx).deactivate_window();
    cx.run_until_parked();
}

fn close_window(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
}

fn request_attention(
    ext: &Extension,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
) -> gpui::Task<DockAttentionResult> {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.request_dock_attention(window, cx))
        .unwrap()
}

fn expect_requested(result: DockAttentionResult) -> DockAttentionRequest {
    match result {
        DockAttentionResult::Requested(req) => req,
        other => panic!("expected DockAttentionResult::Requested, got {other:?}"),
    }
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

fn assert_attention_group(
    trace: &Trace,
    group: &TraceGroup,
    expected_ext: &str,
    expected_backend: &str,
    expected_op: &str,
    expected_result: &str,
) {
    assert_eq!(group.level, Level::INFO);
    assert_eq!(
        group.fields.get("extension").map(String::as_str),
        Some(expected_ext)
    );
    assert_eq!(
        group.fields.get("backend").map(String::as_str),
        Some(expected_backend)
    );
    assert_eq!(
        group.fields.get("operation").map(String::as_str),
        Some(expected_op)
    );
    assert_eq!(
        group.fields.len(),
        3,
        "dock-attention must carry only extension, backend, operation: {group:#?}"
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
}

#[gpui::test]
fn attention_groups_carry_contract_fields_and_debug_results(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        cx.update(yard_ui::init);
        let backend = DockTaskbarBackend::memory();
        let mail = cx.update(|cx| {
            shell::set_dock_taskbar_backend(cx, backend.clone());
            Extension::new(cx, "mail").unwrap()
        });
        let w1 = open_titled_window(cx, "Inbox");
        let w2 = open_titled_window(cx, "Compose");
        deactivate_window(w1, cx);
        deactivate_window(w2, cx);

        capture_logs_on_all_threads(|trace| {
            // 1. Explicit request + explicit cancel.
            let req1 = expect_requested(resolve(request_attention(&mail, w1, cx), cx));
            assert_eq!(
                resolve(cx.update(|cx| mail.cancel_dock_attention(req1, cx)), cx),
                DockTaskbarResult::Submitted
            );

            // 2. Request + automatic cancel on activation.
            let _req2 = expect_requested(resolve(request_attention(&mail, w1, cx), cx));
            activate_window(w1, cx);
            deactivate_window(w1, cx);

            // 3. Request + automatic cancel on time limit.
            let _req3 = expect_requested(resolve(request_attention(&mail, w1, cx), cx));
            cx.executor()
                .advance_clock(DOCK_ATTENTION_TIMEOUT + Duration::from_millis(50));
            cx.run_until_parked();

            // 4. Request + automatic cancel on window close.
            let _req4 = expect_requested(resolve(request_attention(&mail, w1, cx), cx));
            close_window(w1, cx);

            // 5. Request + clear on quit.
            let _req5 = expect_requested(resolve(request_attention(&mail, w2, cx), cx));
            cx.quit();
            cx.run_until_parked();

            let groups = groups_named(trace, "dock-attention");
            let expected = [
                ("request", "submitted"),
                ("cancel", "cleared"),
                ("request", "submitted"),
                ("cancel", "cleared"),
                ("request", "submitted"),
                ("cancel", "cleared"),
                ("request", "submitted"),
                ("cancel", "cleared"),
                ("request", "submitted"),
            ];
            assert_eq!(
                groups.len(),
                expected.len(),
                "expected {} dock-attention groups, got {}: {groups:#?}",
                expected.len(),
                groups.len()
            );
            for (group, (op, result)) in groups.iter().zip(expected) {
                assert_attention_group(trace, group, "mail", "memory", op, result);
            }

            let clear_groups = groups_named(trace, "dock-taskbar-clear");
            assert_eq!(clear_groups.len(), 1);
            let clear = &clear_groups[0];
            assert_eq!(clear.level, Level::INFO);
            assert_eq!(
                clear.fields.get("backend").map(String::as_str),
                Some("memory")
            );
            assert_eq!(clear.fields.get("reason").map(String::as_str), Some("quit"));
            assert_eq!(clear.fields.len(), 2);
            assert_terminal_debug_result(trace, clear, "cleared");

            assert!(diagnostic_warns(trace).is_empty());
            trace.assert_no_errors();
        });
    });
}

#[gpui::test]
fn expected_attention_refusals_log_info_with_fixed_reason_and_no_warns(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        cx.update(yard_ui::init);
        let backend = DockTaskbarBackend::memory();
        let (mail, chat) = cx.update(|cx| {
            shell::set_dock_taskbar_backend(cx, backend.clone());
            (
                Extension::new(cx, "mail").unwrap(),
                Extension::new(cx, "chat").unwrap(),
            )
        });
        let window = open_titled_window(cx, "Inbox");
        activate_window(window, cx);

        capture_logs_on_all_threads(|trace| {
            // 1. AlreadyActive refusal.
            assert_eq!(
                resolve(request_attention(&mail, window, cx), cx),
                DockAttentionResult::AlreadyActive
            );

            // Background the window and start a live request owned by mail.
            deactivate_window(window, cx);
            let req = expect_requested(resolve(request_attention(&mail, window, cx), cx));

            // 2. AlreadyActive refusal on request by another extension.
            assert_eq!(
                resolve(request_attention(&chat, window, cx), cx),
                DockAttentionResult::AlreadyActive
            );

            // 3. AlreadyOwned refusal on cancel by another extension.
            assert_eq!(
                resolve(
                    cx.update(|cx| chat.cancel_dock_attention(req.clone(), cx)),
                    cx,
                ),
                DockTaskbarResult::AlreadyOwned
            );

            // Cleanly cancel mail's request so we can test Unavailable(NoLauncher).
            assert_eq!(
                resolve(
                    cx.update(|cx| mail.cancel_dock_attention(req.clone(), cx)),
                    cx,
                ),
                DockTaskbarResult::Submitted
            );

            // 4. Unavailable(NoLauncher) refusal.
            backend.set_attention_unavailable(Some(DockTaskbarUnavailable::NoLauncher));
            assert_eq!(
                resolve(request_attention(&mail, window, cx), cx),
                DockAttentionResult::Unavailable(DockTaskbarUnavailable::NoLauncher)
            );
            backend.set_attention_unavailable(None);

            // 5. ShuttingDown refusal after quit (both request and cancel).
            cx.quit();
            cx.run_until_parked();
            let late_window = open_titled_window(cx, "Late request");
            assert_eq!(
                resolve(request_attention(&mail, late_window, cx), cx),
                DockAttentionResult::Unavailable(DockTaskbarUnavailable::ShuttingDown)
            );
            assert_eq!(
                resolve(cx.update(|cx| mail.cancel_dock_attention(req, cx)), cx),
                DockTaskbarResult::Unavailable(DockTaskbarUnavailable::ShuttingDown)
            );

            let groups = groups_named(trace, "dock-attention");
            let expected_refusals = [
                (0, "mail", "request", "already-active", "already-active"),
                (2, "chat", "request", "already-active", "already-active"),
                (3, "chat", "cancel", "already-owned", "already-owned"),
                (5, "mail", "request", "no-launcher", "unavailable"),
                (6, "mail", "request", "shutting-down", "unavailable"),
                (7, "mail", "cancel", "shutting-down", "unavailable"),
            ];
            assert_eq!(
                groups.len(),
                8,
                "unexpected dock-attention groups: {groups:#?}"
            );

            for (idx, ext, op, expected_reason, expected_result) in expected_refusals {
                let group = &groups[idx];
                assert_attention_group(trace, group, ext, "memory", op, expected_result);
                let lines = trace.lines_in(group);
                assert!(
                    lines.iter().any(|line| {
                        line.level == Level::INFO
                            && line.fields.get("reason").map(String::as_str)
                                == Some(expected_reason)
                    }),
                    "attention refusal must log INFO with fixed reason={expected_reason:?}: {lines:#?}"
                );
            }

            assert!(
                diagnostic_warns(trace).is_empty(),
                "expected attention refusals must emit zero diagnostic WARNs: {:#?}",
                diagnostic_warns(trace)
            );
            trace.assert_no_errors();
        });
    });
}

#[gpui::test]
fn missing_backend_logs_no_backend_refusal_at_info(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        cx.update(yard_ui::init);
        let mail = cx.update(|cx| Extension::new(cx, "mail").unwrap());
        let window = open_titled_window(cx, "Inbox");
        deactivate_window(window, cx);

        capture_logs_on_all_threads(|trace| {
            assert_eq!(
                resolve(request_attention(&mail, window, cx), cx),
                DockAttentionResult::Unavailable(DockTaskbarUnavailable::NoBackend)
            );

            let groups = groups_named(trace, "dock-attention");
            assert_eq!(groups.len(), 1);
            let group = &groups[0];
            assert_attention_group(trace, group, "mail", "none", "request", "unavailable");
            let lines = trace.lines_in(group);
            assert!(
                lines.iter().any(|line| {
                    line.level == Level::INFO
                        && line.fields.get("reason").map(String::as_str) == Some("no-backend")
                }),
                "missing backend must log INFO reason=no-backend: {lines:#?}"
            );
            assert!(diagnostic_warns(trace).is_empty());
            trace.assert_no_errors();
        });
    });
}

#[gpui::test]
fn recovered_attention_failures_emit_one_diagnostic_warn_per_kind_while_tracing_each(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        cx.update(yard_ui::init);
        let backend = DockTaskbarBackend::memory();
        let mail = cx.update(|cx| {
            shell::set_dock_taskbar_backend(cx, backend.clone());
            Extension::new(cx, "mail").unwrap()
        });
        let window = open_titled_window(cx, "Inbox");
        deactivate_window(window, cx);

        capture_logs_on_all_threads(|trace| {
            // Two consecutive Attention failures -> 1 diagnostic WARN, 2 traced WARN groups.
            for _ in 0..2 {
                backend
                    .fail_next_attention(DockTaskbarResult::Failed(DockTaskbarFailure::Attention));
                assert_eq!(
                    resolve(request_attention(&mail, window, cx), cx),
                    DockAttentionResult::Failed(DockTaskbarFailure::Attention)
                );
            }
            assert_eq!(
                diagnostic_warns(trace).len(),
                1,
                "repeated Attention failures must emit only one diagnostic WARN: {:#?}",
                diagnostic_warns(trace)
            );

            let groups = groups_named(trace, "dock-attention");
            assert_eq!(groups.len(), 2);
            for group in &groups {
                assert_attention_group(trace, group, "mail", "memory", "request", "failed");
                let lines = trace.lines_in(group);
                assert!(
                    lines.iter().any(|line| line.level == Level::WARN),
                    "each recovered failure must still appear at WARN in the lifecycle trace: {lines:#?}"
                );
            }

            // Recovered failures never log ERROR.
            trace.assert_no_errors();
        });
    });
}

#[gpui::test]
fn window_title_window_handle_and_native_details_never_leak_into_logs_or_debug(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        cx.update(yard_ui::init);
        let backend = DockTaskbarBackend::memory();
        backend.set_native_details(planted_details());
        let (mail, chat) = cx.update(|cx| {
            shell::set_dock_taskbar_backend(cx, backend.clone());
            (
                Extension::new(cx, "mail").unwrap(),
                Extension::new(cx, "chat").unwrap(),
            )
        });
        let window = open_titled_window(cx, CANARY_WINDOW_TITLE);
        activate_window(window, cx);

        capture_logs_on_all_threads(|trace| {
            // Active refusal.
            let r_active = resolve(request_attention(&mail, window, cx), cx);
            assert_eq!(r_active, DockAttentionResult::AlreadyActive);

            // Background request + ownership refusal + explicit cancel.
            deactivate_window(window, cx);
            let r_req = resolve(request_attention(&mail, window, cx), cx);
            let req = expect_requested(r_req.clone());
            let r_owned = resolve(request_attention(&chat, window, cx), cx);
            assert_eq!(r_owned, DockAttentionResult::AlreadyActive);
            let r_cancel = resolve(
                cx.update(|cx| mail.cancel_dock_attention(req.clone(), cx)),
                cx,
            );
            assert_eq!(r_cancel, DockTaskbarResult::Submitted);

            // Failure with planted native details.
            backend.fail_next_attention(DockTaskbarResult::Failed(DockTaskbarFailure::Attention));
            let r_fail = resolve(request_attention(&mail, window, cx), cx);
            assert_eq!(
                r_fail,
                DockAttentionResult::Failed(DockTaskbarFailure::Attention)
            );

            // Request + close + quit.
            let _req2 = expect_requested(resolve(request_attention(&mail, window, cx), cx));
            close_window(window, cx);
            cx.quit();
            cx.run_until_parked();

            // Check every log line, span field, diagnostic record, and Debug representation.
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

            let win_flash = WinFlashInfo {
                hwnd: 0xDEAD_BEEF_1337,
                flags: WIN_FLASHW_TRAY,
                count: 3,
                timeout_ms: 0,
            };
            let x11_msg = X11ClientMessage {
                window: 0x00C0_FFEE,
                message_type: 11,
                data: [X11_NET_WM_STATE_ADD, 12, 0, X11_SOURCE_APPLICATION, 0],
            };
            let wayland_msg = build_launcher_urgent_message("org.secret.canary.desktop", true);
            let ops = [
                DockTaskbarOp::RequestAttention,
                DockTaskbarOp::CancelAttention,
            ];

            let _ = write!(
                dump,
                "{req:?} {req:#?} {r_req:?} {r_active:?} {r_owned:?} {r_fail:?} {r_cancel:?} \
             {ops:?} {win_flash:?} {win_flash:#?} {x11_msg:?} {x11_msg:#?} \
             {wayland_msg:?} {wayland_msg:#?}"
            );

            for secret in ALL_CANARIES.into_iter().chain([
                "DEADBEEF",
                "deadbeef",
                "244837814047543",
                "C0FFEE",
                "c0ffee",
                "12648430",
                "application://",
                "org.secret.canary",
            ]) {
                assert!(
                    !dump.contains(secret),
                    "sensitive value {secret:?} leaked into logs or Debug output:\n{dump}"
                );
            }
            trace.assert_no_errors();
        });
    });
}
