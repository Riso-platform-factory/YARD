//! Lifecycle trace and diagnostic log tests for `yard_shell/dock_taskbar` (#72 part A).
//!
//! Alone in this binary: uses `yard_test::capture_logs_on_all_threads` so no
//! other test can race on tracing's callsite interest cache or the process-wide
//! diagnostic logger. Designed to pass reliably across 20 consecutive runs.
//!
//! Assumed seams in addition to `dock_taskbar.rs` / `dock_taskbar_adapters.rs`:
//! - `DockTaskbarNativeDetails { window_handle, desktop_path, native_error, dbus_payload }`
//!   with redacted `Debug`, installed on a memory backend via
//!   `DockTaskbarBackend::set_native_details(DockTaskbarNativeDetails)`.
//! - Lifecycle groups & fields from `docs/src/development/dock-taskbar.md`:
//!   - `dock-badge-set{extension, backend, clear}` -> ends with `DEBUG` carrying `result`
//!   - `taskbar-progress-set{extension, backend, mode}` -> ends with `DEBUG` carrying `result`
//!   - `dock-taskbar-clear{backend, reason}` -> ends with `DEBUG` carrying `result`
//! - Expected refusals: `INFO` line with a fixed `reason` field (no `WARN`/`ERROR`).
//! - Recovered failures: one diagnostic `log::warn!` per `DockTaskbarFailure` kind
//!   while still appearing in the lifecycle trace every time; zero `ERROR` lines.
//! - macOS Dock animation redraw ticks never log above `TRACE`.

#[path = "support/all_threads_lock.rs"]
mod all_threads_lock;

use futures::FutureExt as _;
use gpui::TestAppContext;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, VecDeque},
    fmt::Write as _,
    time::Duration,
};
use tracing::Level;
use yard_shell::{
    self as shell, DockTaskbarBackend, DockTaskbarFailure, DockTaskbarNativeDetails, DockTaskbarOp,
    DockTaskbarResult, DockTaskbarUnavailable, Extension, TaskbarProgress,
    dock_taskbar_adapters::{
        linux::build_launcher_entry_message,
        macos::{MacDockAdapter, MacDockTileApi},
        windows::{
            OverlayBitmap, WinHwnd, WinIconHandle, WinTaskbarAdapter, WinTaskbarApi,
            WinTaskbarProgressState, rasterize_overlay_badge,
        },
    },
};
use yard_test::{Trace, TraceGroup, capture_logs, capture_logs_on_all_threads};

yard_test::install_before_main!();

const CANARY_BADGE_COUNT: u32 = 42_719;
const CANARY_BADGE_COUNT_STR: &str = "42719";
const CANARY_BADGE_FAIL_COUNT: u32 = 88_317;
const CANARY_BADGE_FAIL_COUNT_STR: &str = "88317";
const CANARY_PERCENT_VALID: u8 = 73;
const CANARY_PERCENT_VALID_STR: &str = "73";
const CANARY_PERCENT_INVALID: u8 = 147;
const CANARY_PERCENT_INVALID_STR: &str = "147";
const CANARY_WINDOW_HANDLE: &str = "HWND(0xDEAD_BEEF_7331)";
const CANARY_DESKTOP_PATH: &str = "/Users/canary/Applications/SecretMail.app/secret.desktop";
const CANARY_NATIVE_ERROR: &str = "HRESULT(0x80070005): CANARY_NATIVE_ERR_8f2a";
const CANARY_DBUS_PAYLOAD: &str =
    "application://canary.secret.desktop {count: 42719, progress: 0.73}";

const ALL_CANARIES: [&str; 8] = [
    CANARY_BADGE_COUNT_STR,
    CANARY_BADGE_FAIL_COUNT_STR,
    CANARY_PERCENT_VALID_STR,
    CANARY_PERCENT_INVALID_STR,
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
        .expect("dock-taskbar task should resolve once parked")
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
fn badge_progress_and_clear_groups_carry_contract_fields_and_debug_results(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let backend = DockTaskbarBackend::memory();
        let mail = cx.update(|cx| {
            shell::set_dock_taskbar_backend(cx, backend.clone());
            Extension::new(cx, "mail").unwrap()
        });

        capture_logs_on_all_threads(|trace| {
            assert_eq!(
                resolve(cx.update(|cx| mail.set_dock_badge(5, cx)), cx),
                DockTaskbarResult::Submitted
            );
            assert_eq!(
                resolve(cx.update(|cx| mail.set_dock_badge(0, cx)), cx),
                DockTaskbarResult::Submitted
            );

            let progress_modes = [
                (TaskbarProgress::Indeterminate, "indeterminate"),
                (TaskbarProgress::Normal(40), "normal"),
                (TaskbarProgress::Error(40), "error"),
                (TaskbarProgress::Paused(40), "paused"),
                (TaskbarProgress::None, "none"),
            ];
            for (progress, _) in progress_modes {
                assert_eq!(
                    resolve(cx.update(|cx| mail.set_taskbar_progress(progress, cx)), cx),
                    DockTaskbarResult::Submitted
                );
            }

            // Leave active state so quit exercises dock-taskbar-clear{backend, reason = "quit"}.
            assert_eq!(
                resolve(cx.update(|cx| mail.set_dock_badge(2, cx)), cx),
                DockTaskbarResult::Submitted
            );
            assert_eq!(
                resolve(
                    cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Normal(10), cx)),
                    cx,
                ),
                DockTaskbarResult::Submitted
            );
            cx.quit();
            cx.run_until_parked();

            let badge_groups = groups_named(trace, "dock-badge-set");
            assert_eq!(badge_groups.len(), 3, "expected 3 dock-badge-set groups");
            for (idx, expected_clear) in [(0, "false"), (1, "true"), (2, "false")] {
                let group = &badge_groups[idx];
                assert_eq!(group.level, Level::INFO);
                assert_eq!(
                    group.fields.get("extension").map(String::as_str),
                    Some("mail")
                );
                assert_eq!(
                    group.fields.get("backend").map(String::as_str),
                    Some("memory")
                );
                assert_eq!(
                    group.fields.get("clear").map(String::as_str),
                    Some(expected_clear)
                );
                assert_eq!(
                    group.fields.len(),
                    3,
                    "dock-badge-set must carry only extension, backend, clear: {group:#?}"
                );
                assert_terminal_debug_result(trace, group, "submitted");
            }

            let progress_groups = groups_named(trace, "taskbar-progress-set");
            assert_eq!(progress_groups.len(), 6);
            for (idx, (_, expected_mode)) in progress_modes.iter().enumerate() {
                let group = &progress_groups[idx];
                assert_eq!(group.level, Level::INFO);
                assert_eq!(
                    group.fields.get("extension").map(String::as_str),
                    Some("mail")
                );
                assert_eq!(
                    group.fields.get("backend").map(String::as_str),
                    Some("memory")
                );
                assert_eq!(
                    group.fields.get("mode").map(String::as_str),
                    Some(*expected_mode)
                );
                assert_eq!(
                    group.fields.len(),
                    3,
                    "taskbar-progress-set must carry only extension, backend, mode: {group:#?}"
                );
                assert_terminal_debug_result(trace, group, "submitted");
            }

            let clear_groups = groups_named(trace, "dock-taskbar-clear");
            assert_eq!(
                clear_groups.len(),
                1,
                "quit must emit one dock-taskbar-clear group: {clear_groups:#?}"
            );
            let clear = &clear_groups[0];
            assert_eq!(clear.level, Level::INFO);
            assert_eq!(
                clear.fields.get("backend").map(String::as_str),
                Some("memory")
            );
            assert_eq!(clear.fields.get("reason").map(String::as_str), Some("quit"));
            assert_eq!(
                clear.fields.len(),
                2,
                "dock-taskbar-clear must carry only backend and reason: {clear:#?}"
            );
            assert_terminal_debug_result(trace, clear, "cleared");

            assert!(diagnostic_warns(trace).is_empty());
            trace.assert_no_errors();
        });
    });
}

#[gpui::test]
fn expected_refusals_log_info_with_fixed_reason_and_no_warns(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let backend = DockTaskbarBackend::memory();
        let (mail, chat) = cx.update(|cx| {
            shell::set_dock_taskbar_backend(cx, backend.clone());
            (
                Extension::new(cx, "mail").unwrap(),
                Extension::new(cx, "chat").unwrap(),
            )
        });

        assert_eq!(
            resolve(cx.update(|cx| mail.set_dock_badge(1, cx)), cx),
            DockTaskbarResult::Submitted
        );

        capture_logs_on_all_threads(|trace| {
            // 1. AlreadyOwned refusal.
            assert_eq!(
                resolve(cx.update(|cx| chat.set_dock_badge(2, cx)), cx),
                DockTaskbarResult::AlreadyOwned
            );

            // 2. InvalidProgress refusal.
            assert_eq!(
                resolve(
                    cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Normal(105), cx)),
                    cx,
                ),
                DockTaskbarResult::InvalidProgress
            );

            // 3. Unavailable refusals with fixed reasons.
            backend.fail_next_badge(DockTaskbarResult::Unavailable(
                DockTaskbarUnavailable::NoLauncher,
            ));
            assert_eq!(
                resolve(cx.update(|cx| mail.set_dock_badge(3, cx)), cx),
                DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoLauncher)
            );

            backend.fail_next_progress(DockTaskbarResult::Unavailable(
                DockTaskbarUnavailable::UnsupportedMode,
            ));
            assert_eq!(
                resolve(
                    cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Paused(20), cx)),
                    cx,
                ),
                DockTaskbarResult::Unavailable(DockTaskbarUnavailable::UnsupportedMode)
            );

            // 4. Write after quit -> ShuttingDown refusal.
            cx.quit();
            cx.run_until_parked();
            assert_eq!(
                resolve(cx.update(|cx| mail.set_dock_badge(4, cx)), cx),
                DockTaskbarResult::Unavailable(DockTaskbarUnavailable::ShuttingDown)
            );

            let badge_groups = groups_named(trace, "dock-badge-set");
            assert_eq!(badge_groups.len(), 3);

            let expected_badge_refusals = [
                (0, "already-owned", "already-owned"),
                (1, "no-launcher", "unavailable"),
                (2, "shutting-down", "unavailable"),
            ];
            for (idx, expected_reason, expected_result) in expected_badge_refusals {
                let group = &badge_groups[idx];
                let lines = trace.lines_in(group);
                assert!(
                    lines.iter().any(|line| {
                        line.level == Level::INFO
                            && line.fields.get("reason").map(String::as_str)
                                == Some(expected_reason)
                    }),
                    "refusal must log an INFO line with fixed reason={expected_reason:?}: {lines:#?}"
                );
                assert_terminal_debug_result(trace, group, expected_result);
            }

            let progress_groups = groups_named(trace, "taskbar-progress-set");
            assert_eq!(progress_groups.len(), 2);

            let expected_progress_refusals = [
                (0, "invalid-progress", "invalid-progress"),
                (1, "unsupported-mode", "unavailable"),
            ];
            for (idx, expected_reason, expected_result) in expected_progress_refusals {
                let group = &progress_groups[idx];
                let lines = trace.lines_in(group);
                assert!(
                    lines.iter().any(|line| {
                        line.level == Level::INFO
                            && line.fields.get("reason").map(String::as_str)
                                == Some(expected_reason)
                    }),
                    "progress refusal must log INFO with fixed reason={expected_reason:?}: {lines:#?}"
                );
                assert_terminal_debug_result(trace, group, expected_result);
            }

            assert!(
                diagnostic_warns(trace).is_empty(),
                "expected refusals must emit zero diagnostic WARNs: {:#?}",
                diagnostic_warns(trace)
            );
            trace.assert_no_errors();
        });
    });
}

#[gpui::test]
fn recovered_failures_emit_one_diagnostic_warn_per_kind_while_tracing_each(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let backend = DockTaskbarBackend::memory();
        let mail = cx.update(|cx| {
            shell::set_dock_taskbar_backend(cx, backend.clone());
            Extension::new(cx, "mail").unwrap()
        });

        capture_logs_on_all_threads(|trace| {
            // Two consecutive badge failures -> 1 diagnostic WARN, 2 traced failures.
            for _ in 0..2 {
                backend.fail_next_badge(DockTaskbarResult::Failed(DockTaskbarFailure::Badge));
                assert_eq!(
                    resolve(cx.update(|cx| mail.set_dock_badge(6, cx)), cx),
                    DockTaskbarResult::Failed(DockTaskbarFailure::Badge)
                );
            }
            assert_eq!(
                diagnostic_warns(trace).len(),
                1,
                "repeated failures of the same kind must emit only one diagnostic WARN: {:#?}",
                diagnostic_warns(trace)
            );

            // Two consecutive progress failures -> adds a 2nd diagnostic WARN for the new kind.
            for _ in 0..2 {
                backend.fail_next_progress(DockTaskbarResult::Failed(DockTaskbarFailure::Progress));
                assert_eq!(
                    resolve(
                        cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Normal(50), cx)),
                        cx,
                    ),
                    DockTaskbarResult::Failed(DockTaskbarFailure::Progress)
                );
            }
            assert_eq!(
                diagnostic_warns(trace).len(),
                2,
                "a distinct failure kind must emit its own single diagnostic WARN: {:#?}",
                diagnostic_warns(trace)
            );

            // Every individual failure still appears in the lifecycle trace with result="failed".
            for group in groups_named(trace, "dock-badge-set") {
                let lines = trace.lines_in(&group);
                assert!(
                    lines.iter().any(|line| line.level == Level::WARN),
                    "each badge failure must still log at WARN in the lifecycle trace: {lines:#?}"
                );
                assert_terminal_debug_result(trace, &group, "failed");
            }
            for group in groups_named(trace, "taskbar-progress-set") {
                let lines = trace.lines_in(&group);
                assert!(
                    lines.iter().any(|line| line.level == Level::WARN),
                    "each progress failure must still log at WARN in the lifecycle trace: {lines:#?}"
                );
                assert_terminal_debug_result(trace, &group, "failed");
            }

            // Recovered failures never log ERROR.
            trace.assert_no_errors();
        });
    });
}

#[gpui::test]
fn planted_counts_percentages_handles_paths_native_errors_and_dbus_payloads_never_leak(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let backend = DockTaskbarBackend::memory();
        backend.set_native_details(planted_details());
        let mail = cx.update(|cx| {
            shell::set_dock_taskbar_backend(cx, backend.clone());
            Extension::new(cx, "mail").unwrap()
        });

        capture_logs_on_all_threads(|trace| {
            let r1 = resolve(
                cx.update(|cx| mail.set_dock_badge(CANARY_BADGE_COUNT, cx)),
                cx,
            );
            assert_eq!(r1, DockTaskbarResult::Submitted);

            let r2 = resolve(
                cx.update(|cx| {
                    mail.set_taskbar_progress(TaskbarProgress::Normal(CANARY_PERCENT_VALID), cx)
                }),
                cx,
            );
            assert_eq!(r2, DockTaskbarResult::Submitted);

            // Invalid percentage carrying planted value must not leak it.
            let r3 = resolve(
                cx.update(|cx| {
                    mail.set_taskbar_progress(TaskbarProgress::Error(CANARY_PERCENT_INVALID), cx)
                }),
                cx,
            );
            assert_eq!(r3, DockTaskbarResult::InvalidProgress);

            // Failure with planted count and planted native error must not leak either.
            backend.fail_next_badge(DockTaskbarResult::Failed(DockTaskbarFailure::Badge));
            let r4 = resolve(
                cx.update(|cx| mail.set_dock_badge(CANARY_BADGE_FAIL_COUNT, cx)),
                cx,
            );
            assert_eq!(r4, DockTaskbarResult::Failed(DockTaskbarFailure::Badge));

            cx.quit();
            cx.run_until_parked();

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
            let _ = write!(dump, "{backend:?} {r1:?} {r2:?} {r3:?} {r4:?}");
            for secret in ALL_CANARIES {
                assert!(
                    !dump.contains(secret),
                    "planted sensitive value {secret:?} leaked into logs or Debug output:\n{dump}"
                );
            }
            trace.assert_no_errors();
        });
    });
}

struct SilentMacTile;

impl MacDockTileApi for SilentMacTile {
    fn has_dock_tile(&self) -> bool {
        true
    }

    fn set_badge_label(&mut self, _: Option<&str>) -> Result<(), DockTaskbarFailure> {
        Ok(())
    }

    fn install_progress_view(&mut self) -> Result<(), DockTaskbarFailure> {
        Ok(())
    }

    fn restore_default_view(&mut self) -> Result<(), DockTaskbarFailure> {
        Ok(())
    }

    fn draw_progress(
        &mut self,
        _: TaskbarProgress,
        _: f32,
        _: bool,
    ) -> Result<(), DockTaskbarFailure> {
        Ok(())
    }
}

#[test]
fn macos_dock_redraw_never_logs_above_trace() {
    let _lock = all_threads_lock::lock_binary();
    let mut adapter = MacDockAdapter::new(SilentMacTile);
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Indeterminate, false),
        DockTaskbarResult::Submitted
    );

    capture_logs(|trace| {
        for _ in 0..20 {
            assert!(adapter.tick_animation(Duration::from_millis(50), false));
        }

        let above_trace: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.level < Level::TRACE)
            .collect();
        assert!(
            above_trace.is_empty(),
            "Dock redraw animation must never log above TRACE: {above_trace:#?}"
        );
        assert!(
            trace.records().is_empty(),
            "Dock redraw animation must emit no diagnostic logs: {:#?}",
            trace.records()
        );
    });
}

#[gpui::test]
fn debug_formatting_of_public_and_adapter_types_hides_counts_percentages_uris_and_labels(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let canary_id = "org.secret.canary.desktop";
        let canary_uri = "application://org.secret.canary.desktop.desktop";

        let memory_backend = DockTaskbarBackend::memory();
        memory_backend.set_native_details(planted_details());
        let system_backend = DockTaskbarBackend::system(canary_id);

        let mail = cx.update(|cx| {
            shell::set_dock_taskbar_backend(cx, memory_backend.clone());
            Extension::new(cx, "mail").unwrap()
        });
        assert_eq!(
            resolve(
                cx.update(|cx| mail.set_dock_badge(CANARY_BADGE_COUNT, cx)),
                cx
            ),
            DockTaskbarResult::Submitted
        );
        assert_eq!(
            resolve(
                cx.update(|cx| {
                    mail.set_taskbar_progress(TaskbarProgress::Normal(CANARY_PERCENT_VALID), cx)
                }),
                cx,
            ),
            DockTaskbarResult::Submitted
        );
        assert_eq!(
            resolve(
                cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Error(89), cx)),
                cx,
            ),
            DockTaskbarResult::Submitted
        );
        assert_eq!(
            resolve(
                cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Paused(41), cx)),
                cx,
            ),
            DockTaskbarResult::Submitted
        );
        cx.quit();
        cx.run_until_parked();

        let recorded_ops = memory_backend.operations();
        assert!(
            recorded_ops.contains(&DockTaskbarOp::SetBadge(CANARY_BADGE_COUNT))
                && recorded_ops.contains(&DockTaskbarOp::SetProgress(TaskbarProgress::Normal(
                    CANARY_PERCENT_VALID
                )))
                && recorded_ops.contains(&DockTaskbarOp::ClearAll)
                && recorded_ops.contains(&DockTaskbarOp::CloseConnection),
            "memory backend must record real operations before Debug redaction check"
        );

        let launcher_msg = build_launcher_entry_message(
            canary_id,
            CANARY_BADGE_COUNT,
            TaskbarProgress::Normal(CANARY_PERCENT_VALID),
        )
        .expect("build real LauncherEntry message");
        assert_eq!(launcher_msg.app_uri, canary_uri);
        let dbus_fields = launcher_msg.properties.to_dbus_fields();

        let overlay_exact = rasterize_overlay_badge(u32::from(CANARY_PERCENT_VALID), 96, false)
            .expect("overlay 73");
        assert_eq!(overlay_exact.label, "73");
        let overlay_capped = rasterize_overlay_badge(120, 96, false).expect("overlay 99+");
        assert_eq!(overlay_capped.label, "99+");

        let details = planted_details();
        let progresses = [
            TaskbarProgress::None,
            TaskbarProgress::Indeterminate,
            TaskbarProgress::Normal(CANARY_PERCENT_VALID),
            TaskbarProgress::Error(89),
            TaskbarProgress::Paused(41),
        ];
        let results = [
            DockTaskbarResult::Submitted,
            DockTaskbarResult::AlreadyOwned,
            DockTaskbarResult::InvalidProgress,
            DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoBackend),
            DockTaskbarResult::Unavailable(DockTaskbarUnavailable::ShuttingDown),
            DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface),
            DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoLauncher),
            DockTaskbarResult::Unavailable(DockTaskbarUnavailable::MissingDesktopFile),
            DockTaskbarResult::Unavailable(DockTaskbarUnavailable::UnsupportedMode),
            DockTaskbarResult::Failed(DockTaskbarFailure::Badge),
            DockTaskbarResult::Failed(DockTaskbarFailure::Progress),
            DockTaskbarResult::Failed(DockTaskbarFailure::Connection),
            DockTaskbarResult::Failed(DockTaskbarFailure::Clear),
        ];
        let win_states = [
            WinTaskbarProgressState::NoProgress,
            WinTaskbarProgressState::Indeterminate,
            WinTaskbarProgressState::Normal,
            WinTaskbarProgressState::Error,
            WinTaskbarProgressState::Paused,
        ];

        let mut rendered = Vec::new();
        rendered.push(format!("{memory_backend:?} {memory_backend:#?}"));
        rendered.push(format!("{system_backend:?} {system_backend:#?}"));
        rendered.push(format!("{details:?} {details:#?}"));
        for op in &recorded_ops {
            rendered.push(format!("{op:?} {op:#?}"));
        }
        for progress in progresses {
            rendered.push(format!("{progress:?} {progress:#?}"));
        }
        for result in results {
            rendered.push(format!("{result:?} {result:#?}"));
        }
        rendered.push(format!("{launcher_msg:?} {launcher_msg:#?}"));
        rendered.push(format!(
            "{:?} {:#?}",
            launcher_msg.properties, launcher_msg.properties
        ));
        for (_, value) in &dbus_fields {
            rendered.push(format!("{value:?} {value:#?}"));
        }
        rendered.push(format!("{overlay_exact:?} {overlay_exact:#?}"));
        rendered.push(format!("{overlay_capped:?} {overlay_capped:#?}"));
        for state in win_states {
            rendered.push(format!("{state:?} {state:#?}"));
        }

        let combined = rendered.join("\n");
        let forbidden = [
            CANARY_BADGE_COUNT_STR,
            CANARY_PERCENT_VALID_STR,
            "0.73",
            "89",
            "41",
            "99+",
            "application://",
            "org.secret.canary",
            "255",
            CANARY_WINDOW_HANDLE,
            CANARY_DESKTOP_PATH,
            CANARY_NATIVE_ERROR,
            CANARY_DBUS_PAYLOAD,
        ];
        for secret in forbidden {
            assert!(
                !combined.contains(secret),
                "Debug formatting leaked {secret:?}:\n{combined}"
            );
        }
    });
}

#[derive(Default)]
struct RollbackWinTaskbar {
    alive: BTreeSet<WinHwnd>,
    next_icon: WinIconHandle,
    progress_state: BTreeMap<WinHwnd, WinTaskbarProgressState>,
    fail_state_queue: VecDeque<DockTaskbarFailure>,
    repair_failures: RefCell<Vec<DockTaskbarFailure>>,
}

impl WinTaskbarApi for RollbackWinTaskbar {
    fn set_progress_state(
        &mut self,
        hwnd: WinHwnd,
        state: WinTaskbarProgressState,
    ) -> Result<(), DockTaskbarFailure> {
        if let Some(err) = self.fail_state_queue.pop_front() {
            return Err(err);
        }
        self.progress_state.insert(hwnd, state);
        Ok(())
    }

    fn set_progress_value(
        &mut self,
        hwnd: WinHwnd,
        _: u64,
        _: u64,
    ) -> Result<(), DockTaskbarFailure> {
        if matches!(
            self.progress_state.get(&hwnd),
            None | Some(
                WinTaskbarProgressState::NoProgress | WinTaskbarProgressState::Indeterminate
            )
        ) {
            self.progress_state
                .insert(hwnd, WinTaskbarProgressState::Normal);
        }
        Ok(())
    }

    fn create_overlay_icon(
        &mut self,
        _: &OverlayBitmap,
    ) -> Result<WinIconHandle, DockTaskbarFailure> {
        self.next_icon += 1;
        Ok(self.next_icon)
    }

    fn set_overlay_icon(
        &mut self,
        _: WinHwnd,
        _: Option<WinIconHandle>,
        _: &str,
    ) -> Result<(), DockTaskbarFailure> {
        Ok(())
    }

    fn destroy_icon(&mut self, _: WinIconHandle) {}

    fn is_window_alive(&self, hwnd: WinHwnd) -> bool {
        self.alive.contains(&hwnd)
    }

    fn repair_failed(&self, failure: DockTaskbarFailure) {
        self.repair_failures.borrow_mut().push(failure);
    }
}

#[test]
fn windows_failed_progress_rollback_logs_one_diagnostic_warn_and_repairs() {
    let _lock = all_threads_lock::lock_binary();
    let hwnd: WinHwnd = 0x7701;
    let mut api = RollbackWinTaskbar::default();
    api.alive.insert(hwnd);
    let mut adapter = WinTaskbarAdapter::new(api);
    adapter.register_window(hwnd, 96, false);
    adapter.on_taskbar_button_created(hwnd);
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Indeterminate),
        DockTaskbarResult::Submitted
    );

    capture_logs(|trace| {
        // Trigger a failed second-call + failed-rollback sequence, then a failed repair attempt,
        // and finally let the next usable moment succeed. The diagnostic log must emit one WARN
        // (deduplicated per kind), zero ERRORs, and leak no percentage.
        adapter
            .api_mut()
            .fail_state_queue
            .push_back(DockTaskbarFailure::Progress);
        adapter
            .api_mut()
            .fail_state_queue
            .push_back(DockTaskbarFailure::Progress);
        assert_eq!(
            adapter.set_progress(TaskbarProgress::Error(CANARY_PERCENT_VALID)),
            DockTaskbarResult::Failed(DockTaskbarFailure::Progress)
        );
        // A second attempt while COM is still failing fails during pending repair.
        adapter
            .api_mut()
            .fail_state_queue
            .push_back(DockTaskbarFailure::Progress);
        assert_eq!(
            adapter.set_progress(TaskbarProgress::Error(CANARY_PERCENT_VALID)),
            DockTaskbarResult::Failed(DockTaskbarFailure::Progress)
        );

        // Next usable moment (COM healthy again) repairs the drifted button back to Indeterminate.
        assert_eq!(adapter.set_badge(5), DockTaskbarResult::Submitted);
        assert_eq!(
            adapter.api().progress_state.get(&hwnd),
            Some(&WinTaskbarProgressState::Indeterminate)
        );

        let warns = diagnostic_warns(trace);
        assert_eq!(
            warns.len(),
            1,
            "failed progress rollback must emit one diagnostic WARN per kind: {warns:#?}"
        );
        for warn in &warns {
            assert!(
                !warn.contains(CANARY_PERCENT_VALID_STR),
                "rollback WARN must not leak percentage: {warn:?}"
            );
        }
        trace.assert_no_errors();
    });
}

#[test]
fn logger_is_installed_before_main_and_routes_to_capture() {
    let _lock = all_threads_lock::lock_binary();
    assert!(
        yard_test::logs::installed_before_main(),
        "yard_test logger must be installed before main"
    );
    capture_logs(|trace| {
        log::warn!(target: "yard_shell::guard", "installed before main");
        assert!(
            trace.records().iter().any(|record| {
                record.level == log::Level::Warn
                    && record.target == "yard_shell::guard"
                    && record.message == "installed before main"
            }),
            "log::logger() must route to yard_test capture: {:?}",
            trace.records()
        );
    });
}
