//! Handle, slot-ownership, fake-clock, window-lifetime, and shutdown tests for
//! `yard_shell/dock_taskbar` (#72 part A) through the recording memory backend
//! (`DockTaskbarBackend::memory`) and the real `Extension` handle
//! (`set_dock_badge`, `set_taskbar_progress`).
//!
//! Assumed public/test seams in `yard_shell`:
//! - `Extension::set_dock_badge(&self, count: u32, cx: &mut App) -> Task<DockTaskbarResult>`
//! - `Extension::set_taskbar_progress(&self, progress: TaskbarProgress, cx: &mut App) -> Task<DockTaskbarResult>`
//! - `TaskbarProgress::{None, Indeterminate, Normal(u8), Error(u8), Paused(u8)}`
//! - `DockTaskbarResult::{Submitted, AlreadyOwned, InvalidProgress, Unavailable(DockTaskbarUnavailable), Failed(DockTaskbarFailure)}`
//! - `DockTaskbarUnavailable::{NoBackend, ShuttingDown, NoSurface, NoLauncher, MissingDesktopFile, UnsupportedMode}`
//! - `DockTaskbarFailure::{Badge, Progress, Connection, Clear}`
//! - `DockTaskbarBackend::{system(&str), memory()}` + `set_dock_taskbar_backend(&mut App, DockTaskbarBackend)`
//! - `DockTaskbarOp::{SetBadge(u32), SetProgress(TaskbarProgress), ClearAll, CloseConnection}`
//! - Recording/injection methods on `DockTaskbarBackend` (memory mode):
//!   `badge() -> u32`, `progress() -> TaskbarProgress`, `operations() -> Vec<DockTaskbarOp>`,
//!   `clear_operations()`, `connection_closed() -> bool`, `set_delay(Duration)`,
//!   `fail_next_badge(DockTaskbarResult)`, `fail_next_progress(DockTaskbarResult)`,
//!   `set_badge_unavailable(Option<DockTaskbarUnavailable>)`,
//!   `set_progress_unavailable(Option<DockTaskbarUnavailable>)`.

use futures::FutureExt as _;
use gpui::{AnyWindowHandle, TestAppContext, WindowHandle, WindowOptions, px, size};
use std::{cell::Cell, fs, rc::Rc, time::Duration};
use tempfile::TempDir;
use yard_paths::Paths;
use yard_shell::{
    self as shell, CloseDecision, DockTaskbarBackend, DockTaskbarFailure, DockTaskbarOp,
    DockTaskbarResult, DockTaskbarUnavailable, Extension, Quit, Shell, TaskbarProgress,
    bind_default_keys, handle_quit, new_shell, track_session,
};

fn resolve<F: Future + Unpin>(task: F, cx: &mut TestAppContext) -> F::Output {
    cx.run_until_parked();
    task.now_or_never()
        .expect("dock-taskbar task should resolve once parked")
}

fn setup_memory(cx: &mut TestAppContext, ext_name: &str) -> (DockTaskbarBackend, Extension) {
    let backend = DockTaskbarBackend::memory();
    let ext = cx.update(|cx| {
        shell::set_dock_taskbar_backend(cx, backend.clone());
        Extension::new(cx, ext_name).unwrap()
    });
    (backend, ext)
}

fn open_shell_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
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
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
}

#[gpui::test]
fn badge_clear_and_counts_from_zero_to_max(cx: &mut TestAppContext) {
    let (backend, mail) = setup_memory(cx, "mail");

    assert_eq!(backend.badge(), 0, "fresh backend must begin clear");
    assert_eq!(
        backend.progress(),
        TaskbarProgress::None,
        "fresh backend must begin with no progress"
    );

    // Clearing when already clear succeeds and leaves the badge at 0.
    let res = resolve(cx.update(|cx| mail.set_dock_badge(0, cx)), cx);
    assert_eq!(res, DockTaskbarResult::Submitted);
    assert_eq!(backend.badge(), 0);

    for count in [1u32, 99, 100, 120, u32::MAX] {
        let res = resolve(cx.update(|cx| mail.set_dock_badge(count, cx)), cx);
        assert_eq!(
            res,
            DockTaskbarResult::Submitted,
            "setting badge count {count} must succeed"
        );
        assert_eq!(
            backend.badge(),
            count,
            "recording backend must receive the exact count {count}"
        );
    }

    // Setting 0 clears the badge back to 0.
    let res = resolve(cx.update(|cx| mail.set_dock_badge(0, cx)), cx);
    assert_eq!(res, DockTaskbarResult::Submitted);
    assert_eq!(backend.badge(), 0);
}

#[gpui::test]
fn progress_modes_and_boundary_percentages(cx: &mut TestAppContext) {
    let (backend, exporter) = setup_memory(cx, "exporter");

    let cases = [
        TaskbarProgress::None,
        TaskbarProgress::Indeterminate,
        TaskbarProgress::Normal(0),
        TaskbarProgress::Normal(40),
        TaskbarProgress::Normal(100),
        TaskbarProgress::Error(0),
        TaskbarProgress::Error(40),
        TaskbarProgress::Error(100),
        TaskbarProgress::Paused(0),
        TaskbarProgress::Paused(40),
        TaskbarProgress::Paused(100),
        TaskbarProgress::None,
    ];

    for progress in cases {
        let res = resolve(
            cx.update(|cx| exporter.set_taskbar_progress(progress, cx)),
            cx,
        );
        assert_eq!(
            res,
            DockTaskbarResult::Submitted,
            "setting progress {progress:?} must succeed"
        );
        assert_eq!(
            backend.progress(),
            progress,
            "recording backend must hold {progress:?}"
        );
    }
}

#[gpui::test]
fn invalid_progress_percentages_over_100_are_refused_and_keep_last_state(cx: &mut TestAppContext) {
    let (backend, exporter) = setup_memory(cx, "exporter");
    let other = cx.update(|cx| Extension::new(cx, "backup").unwrap());

    let invalid_cases = [
        TaskbarProgress::Normal(101),
        TaskbarProgress::Error(101),
        TaskbarProgress::Paused(101),
        TaskbarProgress::Normal(150),
        TaskbarProgress::Error(200),
        TaskbarProgress::Paused(u8::MAX),
    ];

    // Before any valid write, invalid percentages are refused without hitting the backend
    // and without claiming ownership of the progress slot.
    for invalid in invalid_cases {
        let res = resolve(
            cx.update(|cx| exporter.set_taskbar_progress(invalid, cx)),
            cx,
        );
        assert_eq!(
            res,
            DockTaskbarResult::InvalidProgress,
            "{invalid:?} must be refused with InvalidProgress"
        );
    }
    assert!(
        backend.operations().is_empty(),
        "invalid progress percentages must be refused before reaching the backend"
    );
    assert_eq!(backend.progress(), TaskbarProgress::None);

    // Because exporter never succeeded, another extension can still claim the slot.
    assert_eq!(
        resolve(
            cx.update(|cx| other.set_taskbar_progress(TaskbarProgress::Normal(35), cx)),
            cx,
        ),
        DockTaskbarResult::Submitted
    );
    assert_eq!(backend.progress(), TaskbarProgress::Normal(35));

    // When the owner sends an invalid percentage, it is refused and keeps the last working state.
    backend.clear_operations();
    for invalid in invalid_cases {
        let res = resolve(cx.update(|cx| other.set_taskbar_progress(invalid, cx)), cx);
        assert_eq!(
            res,
            DockTaskbarResult::InvalidProgress,
            "owner sending {invalid:?} must be refused with InvalidProgress"
        );
    }
    assert!(
        backend.operations().is_empty(),
        "invalid percentages from owner must never reach the backend"
    );
    assert_eq!(
        backend.progress(),
        TaskbarProgress::Normal(35),
        "refused invalid percentages must keep the last working progress"
    );
}

#[gpui::test]
fn badge_and_progress_have_independent_single_owner_slots(cx: &mut TestAppContext) {
    let (backend, mail) = setup_memory(cx, "mail");
    let exporter = cx.update(|cx| Extension::new(cx, "exporter").unwrap());

    // Mail claims the badge slot; exporter independently claims the progress slot.
    assert_eq!(
        resolve(cx.update(|cx| mail.set_dock_badge(5, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        resolve(
            cx.update(|cx| exporter.set_taskbar_progress(TaskbarProgress::Normal(0), cx)),
            cx,
        ),
        DockTaskbarResult::Submitted,
        "Normal(0) is a valid determinate progress write, not a clear, so exporter owns the slot"
    );
    assert_eq!(backend.badge(), 5);
    assert_eq!(backend.progress(), TaskbarProgress::Normal(0));

    // Exporter cannot overwrite or clear mail's badge.
    backend.clear_operations();
    assert_eq!(
        resolve(cx.update(|cx| exporter.set_dock_badge(12, cx)), cx),
        DockTaskbarResult::AlreadyOwned
    );
    assert_eq!(
        resolve(cx.update(|cx| exporter.set_dock_badge(0, cx)), cx),
        DockTaskbarResult::AlreadyOwned,
        "non-owner must not clear another extension's badge"
    );
    assert_eq!(backend.badge(), 5);

    // Mail cannot overwrite or clear exporter's progress (even when progress is Normal(0)).
    assert_eq!(
        resolve(
            cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Indeterminate, cx)),
            cx,
        ),
        DockTaskbarResult::AlreadyOwned
    );
    assert_eq!(
        resolve(
            cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::None, cx)),
            cx,
        ),
        DockTaskbarResult::AlreadyOwned,
        "non-owner must not clear another extension's progress"
    );
    assert_eq!(backend.progress(), TaskbarProgress::Normal(0));
    assert!(
        backend.operations().is_empty(),
        "AlreadyOwned refusals must not call the backend"
    );

    // Owners can keep updating their own slots.
    assert_eq!(
        resolve(cx.update(|cx| mail.set_dock_badge(99, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        resolve(
            cx.update(|cx| exporter.set_taskbar_progress(TaskbarProgress::Paused(60), cx)),
            cx,
        ),
        DockTaskbarResult::Submitted
    );
    assert_eq!(backend.badge(), 99);
    assert_eq!(backend.progress(), TaskbarProgress::Paused(60));

    // Once mail clears its badge with 0, exporter can claim the badge slot.
    assert_eq!(
        resolve(cx.update(|cx| mail.set_dock_badge(0, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert_eq!(backend.badge(), 0);
    assert_eq!(
        resolve(cx.update(|cx| exporter.set_dock_badge(7, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert_eq!(backend.badge(), 7);
    assert_eq!(
        resolve(cx.update(|cx| mail.set_dock_badge(1, cx)), cx),
        DockTaskbarResult::AlreadyOwned
    );

    // Once exporter clears its progress with None, mail can claim the progress slot.
    assert_eq!(
        resolve(
            cx.update(|cx| exporter.set_taskbar_progress(TaskbarProgress::None, cx)),
            cx,
        ),
        DockTaskbarResult::Submitted
    );
    assert_eq!(backend.progress(), TaskbarProgress::None);
    assert_eq!(
        resolve(
            cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Error(80), cx)),
            cx,
        ),
        DockTaskbarResult::Submitted
    );
    assert_eq!(backend.progress(), TaskbarProgress::Error(80));
}

#[gpui::test]
fn refusals_and_failures_preserve_last_working_state_and_ownership(cx: &mut TestAppContext) {
    let (backend, mail) = setup_memory(cx, "mail");
    let chat = cx.update(|cx| Extension::new(cx, "chat").unwrap());

    // First write fails or is unavailable -> slot stays unowned.
    backend.fail_next_badge(DockTaskbarResult::Failed(DockTaskbarFailure::Badge));
    assert_eq!(
        resolve(cx.update(|cx| mail.set_dock_badge(3, cx)), cx),
        DockTaskbarResult::Failed(DockTaskbarFailure::Badge)
    );
    assert_eq!(backend.badge(), 0);

    backend.fail_next_progress(DockTaskbarResult::Unavailable(
        DockTaskbarUnavailable::UnsupportedMode,
    ));
    assert_eq!(
        resolve(
            cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Indeterminate, cx)),
            cx,
        ),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::UnsupportedMode)
    );
    assert_eq!(backend.progress(), TaskbarProgress::None);

    // Because mail never succeeded, chat can claim both slots.
    assert_eq!(
        resolve(cx.update(|cx| chat.set_dock_badge(14, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        resolve(
            cx.update(|cx| chat.set_taskbar_progress(TaskbarProgress::Normal(45), cx)),
            cx,
        ),
        DockTaskbarResult::Submitted
    );
    assert_eq!(backend.badge(), 14);
    assert_eq!(backend.progress(), TaskbarProgress::Normal(45));

    // Owner's update fails or is unavailable -> last working state AND ownership stay intact.
    backend.fail_next_badge(DockTaskbarResult::Failed(DockTaskbarFailure::Badge));
    assert_eq!(
        resolve(cx.update(|cx| chat.set_dock_badge(28, cx)), cx),
        DockTaskbarResult::Failed(DockTaskbarFailure::Badge)
    );
    assert_eq!(backend.badge(), 14);

    backend.fail_next_badge(DockTaskbarResult::Unavailable(
        DockTaskbarUnavailable::NoSurface,
    ));
    assert_eq!(
        resolve(cx.update(|cx| chat.set_dock_badge(0, cx)), cx),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface)
    );
    assert_eq!(
        backend.badge(),
        14,
        "failed or unavailable clear must preserve last working state and ownership"
    );
    assert_eq!(
        resolve(cx.update(|cx| mail.set_dock_badge(1, cx)), cx),
        DockTaskbarResult::AlreadyOwned
    );

    backend.fail_next_progress(DockTaskbarResult::Unavailable(
        DockTaskbarUnavailable::UnsupportedMode,
    ));
    assert_eq!(
        resolve(
            cx.update(|cx| chat.set_taskbar_progress(TaskbarProgress::Paused(45), cx)),
            cx,
        ),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::UnsupportedMode)
    );
    assert_eq!(backend.progress(), TaskbarProgress::Normal(45));

    backend.fail_next_progress(DockTaskbarResult::Failed(DockTaskbarFailure::Progress));
    assert_eq!(
        resolve(
            cx.update(|cx| chat.set_taskbar_progress(TaskbarProgress::Normal(90), cx)),
            cx,
        ),
        DockTaskbarResult::Failed(DockTaskbarFailure::Progress)
    );
    assert_eq!(backend.progress(), TaskbarProgress::Normal(45));

    // Subsequent retry from owner succeeds.
    assert_eq!(
        resolve(
            cx.update(|cx| chat.set_taskbar_progress(TaskbarProgress::Normal(90), cx)),
            cx,
        ),
        DockTaskbarResult::Submitted
    );
    assert_eq!(backend.progress(), TaskbarProgress::Normal(90));
}

#[gpui::test]
fn missing_backend_returns_unavailable_no_backend(cx: &mut TestAppContext) {
    let ext = cx.update(|cx| Extension::new(cx, "mail").unwrap());

    assert_eq!(
        resolve(cx.update(|cx| ext.set_dock_badge(4, cx)), cx),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoBackend)
    );
    assert_eq!(
        resolve(
            cx.update(|cx| ext.set_taskbar_progress(TaskbarProgress::Normal(50), cx)),
            cx,
        ),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoBackend)
    );
}

#[gpui::test]
fn delayed_writes_execute_in_order_on_fake_clock_and_clear_wins(cx: &mut TestAppContext) {
    let (backend, mail) = setup_memory(cx, "mail");
    backend.set_delay(Duration::from_millis(25));

    let t1 = cx.update(|cx| mail.set_dock_badge(1, cx));
    let t2 = cx.update(|cx| mail.set_dock_badge(2, cx));
    let t3 = cx.update(|cx| mail.set_dock_badge(0, cx));

    cx.run_until_parked();
    assert!(
        !t1.is_ready(),
        "first delayed write waits on the fake clock"
    );

    // Drop the middle caller handle to verify submitted work is app-owned and does not wedge.
    drop(t2);

    cx.executor().advance_clock(Duration::from_millis(25));
    cx.run_until_parked();
    assert_eq!(
        t1.now_or_never(),
        Some(DockTaskbarResult::Submitted),
        "first write completes after one delay step"
    );

    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(
        t3.now_or_never(),
        Some(DockTaskbarResult::Submitted),
        "final clear completes in order"
    );
    assert_eq!(
        backend.badge(),
        0,
        "a clear queued after earlier writes must leave the badge clear"
    );
    assert_eq!(
        backend.operations(),
        vec![
            DockTaskbarOp::SetBadge(1),
            DockTaskbarOp::SetBadge(2),
            DockTaskbarOp::SetBadge(0),
        ],
        "delayed writes must execute in strict submission order"
    );
}

#[gpui::test]
fn works_with_zero_one_and_several_windows(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (backend, mail) = setup_memory(cx, "mail");

    // Zero windows open.
    assert!(cx.windows().is_empty());
    assert_eq!(
        resolve(cx.update(|cx| mail.set_dock_badge(2, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        resolve(
            cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Normal(20), cx)),
            cx,
        ),
        DockTaskbarResult::Submitted
    );
    assert_eq!(backend.badge(), 2);
    assert_eq!(backend.progress(), TaskbarProgress::Normal(20));

    // Open two shell windows; updates continue to target the single app-wide slots.
    let first = open_shell_window(cx);
    let second = open_shell_window(cx);
    assert_eq!(cx.windows().len(), 2);

    assert_eq!(
        resolve(cx.update(|cx| mail.set_dock_badge(100, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        resolve(
            cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Paused(65), cx)),
            cx,
        ),
        DockTaskbarResult::Submitted
    );
    assert_eq!(backend.badge(), 100);
    assert_eq!(backend.progress(), TaskbarProgress::Paused(65));

    // Closing one window leaves the other open and preserves badge and progress.
    AnyWindowHandle::from(first)
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
    assert_eq!(backend.badge(), 100);
    assert_eq!(backend.progress(), TaskbarProgress::Paused(65));

    // Closing the last window while the app stays alive leaves the service healthy (no quit yet).
    AnyWindowHandle::from(second)
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(cx.windows().is_empty());
    assert!(!backend.connection_closed());
    assert_eq!(
        resolve(cx.update(|cx| mail.set_dock_badge(3, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert_eq!(backend.badge(), 3);
}

#[gpui::test]
fn quit_clears_badge_and_progress_before_closing_connection_and_refuses_later_writes(
    cx: &mut TestAppContext,
) {
    let (backend, mail) = setup_memory(cx, "mail");
    let chat = cx.update(|cx| Extension::new(cx, "chat").unwrap());

    assert_eq!(
        resolve(cx.update(|cx| mail.set_dock_badge(42, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        resolve(
            cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Normal(75), cx)),
            cx,
        ),
        DockTaskbarResult::Submitted
    );
    backend.clear_operations();

    cx.quit();
    cx.run_until_parked();

    assert_eq!(backend.badge(), 0, "quit must clear the badge");
    assert_eq!(
        backend.progress(),
        TaskbarProgress::None,
        "quit must clear the progress"
    );
    assert!(
        backend.connection_closed(),
        "quit must close the backend connection after clearing"
    );

    let ops = backend.operations();
    let clear_pos = ops
        .iter()
        .position(|op| matches!(op, DockTaskbarOp::ClearAll))
        .unwrap_or_else(|| panic!("expected ClearAll op on quit: {ops:?}"));
    let close_pos = ops
        .iter()
        .position(|op| matches!(op, DockTaskbarOp::CloseConnection))
        .unwrap_or_else(|| panic!("expected CloseConnection op on quit: {ops:?}"));
    assert!(
        clear_pos < close_pos,
        "quit must clear badge and progress before closing the connection: {ops:?}"
    );

    // Every write after quit has started is refused with Unavailable(ShuttingDown)
    // and never reaches the backend (taking precedence over ownership and validation).
    backend.clear_operations();
    assert_eq!(
        resolve(cx.update(|cx| mail.set_dock_badge(1, cx)), cx),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::ShuttingDown)
    );
    assert_eq!(
        resolve(cx.update(|cx| mail.set_dock_badge(0, cx)), cx),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::ShuttingDown)
    );
    assert_eq!(
        resolve(cx.update(|cx| chat.set_dock_badge(9, cx)), cx),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::ShuttingDown)
    );
    assert_eq!(
        resolve(
            cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Normal(10), cx)),
            cx,
        ),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::ShuttingDown)
    );
    assert_eq!(
        resolve(
            cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Normal(150), cx)),
            cx,
        ),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::ShuttingDown)
    );
    assert!(
        backend.operations().is_empty(),
        "writes after quit started must never reach the backend"
    );
}

#[gpui::test]
fn cancelled_quit_keeps_state_until_quit_commits(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let allow_quit = Rc::new(Cell::new(false));
    let allow_in_guard = allow_quit.clone();
    let (backend, mail) = setup_memory(cx, "mail");

    cx.update(|cx| {
        bind_default_keys(cx);
        handle_quit(cx);
        mail.on_close_request(cx, move |_, _, _| {
            if allow_in_guard.get() {
                CloseDecision::Allow
            } else {
                CloseDecision::Cancel
            }
        });
    });

    let window = open_shell_window(cx);
    assert_eq!(
        resolve(cx.update(|cx| mail.set_dock_badge(8, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        resolve(
            cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Error(50), cx)),
            cx,
        ),
        DockTaskbarResult::Submitted
    );

    // First quit attempt is cancelled by the close guard: badge & progress remain intact.
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(Quit), cx)
        })
        .unwrap();
    cx.run_until_parked();

    assert!(!backend.connection_closed());
    assert_eq!(backend.badge(), 8);
    assert_eq!(backend.progress(), TaskbarProgress::Error(50));
    assert_eq!(
        resolve(cx.update(|cx| mail.set_dock_badge(9, cx)), cx),
        DockTaskbarResult::Submitted,
        "writes must still work after a cancelled quit"
    );

    // Second quit attempt commits.
    allow_quit.set(true);
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(Quit), cx)
        })
        .unwrap();
    cx.quit();
    cx.run_until_parked();

    assert_eq!(backend.badge(), 0);
    assert_eq!(backend.progress(), TaskbarProgress::None);
    assert!(backend.connection_closed());
}

#[gpui::test]
fn writes_nothing_to_settings_or_session_and_fresh_start_begins_clear(cx: &mut TestAppContext) {
    let dir = TempDir::new().expect("create temp home");
    let paths = Paths::under(dir.path());
    fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
    let initial_settings = "{\n  \"theme\": \"default\"\n}\n";
    fs::write(paths.settings_file(), initial_settings).unwrap();

    let backend = DockTaskbarBackend::memory();
    let mail = cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, paths.settings_file());
        yard_ui::init(cx);
        shell::set_dock_taskbar_backend(cx, backend.clone());
        track_session(cx, paths.session_file());
        Extension::new(cx, "mail").unwrap()
    });

    let _window = open_shell_window(cx);

    assert_eq!(
        resolve(cx.update(|cx| mail.set_dock_badge(120, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        resolve(
            cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Normal(85), cx)),
            cx,
        ),
        DockTaskbarResult::Submitted
    );

    // Advance past the session debounce window (100 ms) so any session save runs.
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();

    assert_eq!(
        fs::read_to_string(paths.settings_file()).unwrap(),
        initial_settings,
        "dock-taskbar must never write anything to settings"
    );

    if paths.session_file().exists() {
        use serde_json::Value;

        fn assert_no_dock_taskbar_state(value: &Value) {
            match value {
                Value::Object(fields) => {
                    for (key, value) in fields {
                        let lowercase_key = key.to_ascii_lowercase();
                        assert!(
                            !["badge", "progress", "dock", "taskbar"]
                                .iter()
                                .any(|&forbidden| lowercase_key.contains(forbidden)),
                            "session file must not persist dock-taskbar field {key:?}"
                        );
                        assert_no_dock_taskbar_state(value);
                    }
                }
                Value::Array(values) => values.iter().for_each(assert_no_dock_taskbar_state),
                Value::Number(number) => assert!(
                    !number
                        .as_f64()
                        .is_some_and(|value| value == 120. || value == 85.),
                    "session file must not persist dock-taskbar value {number}"
                ),
                Value::String(text) => assert!(
                    !matches!(text.as_str(), "120" | "85" | "99+"),
                    "session file must not persist dock-taskbar value {text:?}"
                ),
                Value::Bool(_) | Value::Null => {}
            }
        }

        let session = serde_json::from_slice(&fs::read(paths.session_file()).unwrap())
            .expect("session file must contain valid JSON");
        assert_no_dock_taskbar_state(&session);
    }

    cx.quit();
    cx.run_until_parked();

    // A fresh backend begins completely clear (nothing restored from disk).
    let fresh = DockTaskbarBackend::memory();
    assert_eq!(fresh.badge(), 0);
    assert_eq!(fresh.progress(), TaskbarProgress::None);
}
