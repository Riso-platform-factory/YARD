//! Regression tests for Windows release-queue drain and teardown fallback (#77 part B).
//!
//! Alone in its own integration test binary because it uses `capture_logs_on_all_threads`
//! to verify diagnostic `WARN` counts and zero `ERROR`s across consecutive release failures
//! and teardown.
//!
//! Assumed hidden seams on `yard_shell::GlobalShortcutBackend`:
//! - `#[doc(hidden)] pub fn fail_next_unregisters(&self, count: usize)`
//!   Causes the next `count` native unregister attempts on the memory backend to fail
//!   (generalizing the existing one-shot `fail_next_unregister(&self)`).
//! - `#[doc(hidden)] pub fn fail_teardown(&self, fail: bool)`
//!   Controls whether the memory backend's quit-time teardown fallback (modeling Win32
//!   `DestroyWindow` when releases remain refused after the drain loop) succeeds (clearing
//!   all remaining active chords) or fails (emitting one `WARN`).

#[path = "support/all_threads_lock.rs"]
mod all_threads_lock;

use futures::FutureExt as _;
use gpui::TestAppContext;
use std::{cell::Cell, rc::Rc};
use tracing::Level;
use yard_shell::{
    Extension, GlobalShortcutBackend, GlobalShortcutError, set_global_shortcuts_backend,
};
use yard_test::{Trace, capture_logs_on_all_threads};

yard_test::install_before_main!();

fn resolve<F: Future>(future: F, cx: &mut TestAppContext) -> F::Output {
    let mut future = std::pin::pin!(future);
    cx.run_until_parked();
    future
        .as_mut()
        .now_or_never()
        .expect("global-shortcut future should resolve once parked")
}

fn setup_memory(cx: &mut TestAppContext, ext_name: &str) -> (GlobalShortcutBackend, Extension) {
    let backend = GlobalShortcutBackend::memory();
    let ext = cx.update(|cx| {
        set_global_shortcuts_backend(cx, backend.clone());
        Extension::new(cx, ext_name).unwrap()
    });
    (backend, ext)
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

#[gpui::test]
fn consecutive_release_failures_on_close_drain_to_release_on_quit(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let (backend, ext) = setup_memory(cx, "quick_capture");

        let hits = Rc::new(Cell::new(0usize));
        let hits_cb = hits.clone();
        let reg = resolve(
            cx.update(|cx| {
                ext.register_global_shortcut(cx, "drain-ok", "ctrl-alt-f8", move |_| {
                    hits_cb.set(hits_cb.get() + 1);
                })
            }),
            cx,
        )
        .unwrap();

        capture_logs_on_all_threads(|trace| {
            // Fail both the initial unregister attempt and the immediate retry on close(),
            // so the entry remains queued for the quit drain where the 3rd attempt succeeds.
            backend.fail_next_unregisters(2);
            assert_eq!(
                resolve(reg.close(), cx),
                Err(GlobalShortcutError::Failed),
                "close() must still report the first native release failure"
            );

            // Callback must be retired immediately even while the release is queued for drain.
            backend.press_chord("ctrl-alt-f8");
            cx.run_until_parked();
            assert_eq!(
                hits.get(),
                0,
                "callback must be retired immediately on close()"
            );

            cx.quit();
            cx.run_until_parked();
            assert!(
                backend.active_chords().is_empty(),
                "quit drain must release shortcuts that survived two consecutive close() failures"
            );
            assert_eq!(
                diagnostic_warns(trace).len(),
                1,
                "consecutive unregister failures that drain cleanly on quit must emit only the one unregister WARN: {:#?}",
                diagnostic_warns(trace)
            );
            trace.assert_no_errors();
        });
    });
}

#[gpui::test]
fn persistent_release_failures_and_failures_first_met_at_quit_release_via_teardown(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let (backend, ext) = setup_memory(cx, "quick_capture");

        let hits_closed = Rc::new(Cell::new(0usize));
        let hits_closed_cb = hits_closed.clone();
        let reg_closed = resolve(
            cx.update(|cx| {
                ext.register_global_shortcut(cx, "closed-before-quit", "ctrl-alt-f8", move |_| {
                    hits_closed_cb.set(hits_closed_cb.get() + 1);
                })
            }),
            cx,
        )
        .unwrap();

        let hits_quit = Rc::new(Cell::new(0usize));
        let hits_quit_cb = hits_quit.clone();
        let _reg_at_quit = resolve(
            cx.update(|cx| {
                ext.register_global_shortcut(cx, "first-met-at-quit", "ctrl-alt-f9", move |_| {
                    hits_quit_cb.set(hits_quit_cb.get() + 1);
                })
            }),
            cx,
        )
        .unwrap();

        capture_logs_on_all_threads(|trace| {
            // Every unregister attempt fails indefinitely — both for reg_closed (before quit)
            // and for _reg_at_quit (failures first met at quit).
            backend.fail_next_unregisters(usize::MAX);
            backend.fail_teardown(false);

            assert_eq!(
                resolve(reg_closed.close(), cx),
                Err(GlobalShortcutError::Failed)
            );

            cx.quit();
            cx.run_until_parked();

            // Successful teardown (destroying the owning hidden window) must release every
            // shortcut whose unregister remained refused after the drain loop.
            assert!(
                backend.active_chords().is_empty(),
                "teardown after consecutive release failures (including failures first met at quit) must leave no active chords"
            );

            backend.press_chord("ctrl-alt-f8");
            backend.press_chord("ctrl-alt-f9");
            cx.run_until_parked();
            assert_eq!(hits_closed.get(), 0);
            assert_eq!(hits_quit.get(), 0);

            assert_eq!(
                diagnostic_warns(trace).len(),
                1,
                "successful teardown must not add a teardown-failure WARN beyond the unregister WARN: {:#?}",
                diagnostic_warns(trace)
            );
            trace.assert_no_errors();
        });
    });
}

#[gpui::test]
fn persistent_release_failures_first_met_at_quit_with_failed_teardown_emit_one_warn(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        // 1. Two active shortcuts whose consecutive release failures are first met at quit,
        //    and whose final teardown also fails -> exactly ONE teardown WARN (plus the one
        //    deduplicated unregister WARN = 2 diagnostic WARNs total) and zero ERRORs.
        let (backend, ext) = setup_memory(cx, "quick_capture");

        let hits_a = Rc::new(Cell::new(0usize));
        let hits_a_cb = hits_a.clone();
        let _reg_a = resolve(
            cx.update(|cx| {
                ext.register_global_shortcut(cx, "quit-fail-a", "ctrl-alt-f8", move |_| {
                    hits_a_cb.set(hits_a_cb.get() + 1);
                })
            }),
            cx,
        )
        .unwrap();

        let hits_b = Rc::new(Cell::new(0usize));
        let hits_b_cb = hits_b.clone();
        let _reg_b = resolve(
            cx.update(|cx| {
                ext.register_global_shortcut(cx, "quit-fail-b", "ctrl-alt-f9", move |_| {
                    hits_b_cb.set(hits_b_cb.get() + 1);
                })
            }),
            cx,
        )
        .unwrap();

        capture_logs_on_all_threads(|trace| {
            backend.fail_next_unregisters(usize::MAX);
            backend.fail_teardown(true);

            cx.quit();
            cx.run_until_parked();

            backend.press_chord("ctrl-alt-f8");
            backend.press_chord("ctrl-alt-f9");
            cx.run_until_parked();
            assert_eq!(
                hits_a.get(),
                0,
                "callback A must stay retired after failed teardown"
            );
            assert_eq!(
                hits_b.get(),
                0,
                "callback B must stay retired after failed teardown"
            );

            let warns = diagnostic_warns(trace);
            assert_eq!(
                warns.len(),
                2,
                "consecutive failures first met at quit followed by failed teardown must emit one unregister WARN and one teardown WARN: {warns:#?}"
            );
            let trace_warns = trace
                .lines()
                .into_iter()
                .filter(|line| line.level == Level::WARN)
                .count();
            assert!(
                trace_warns >= 2,
                "lifecycle trace must record WARN lines for both unregister failures and teardown failure"
            );
            trace.assert_no_errors();
        });

        // 2. A shortcut already queued from consecutive close() failures whose quit drain and
        //    teardown also fail -> also ends with one teardown WARN (2 diagnostic WARNs total)
        //    and zero ERRORs.
        let mut second_cx = cx.new_app();
        let (second_backend, second_ext) = setup_memory(&mut second_cx, "quick_capture");
        let reg = resolve(
            second_cx.update(|cx| {
                second_ext.register_global_shortcut(
                    cx,
                    "close-then-quit-fail",
                    "ctrl-alt-f10",
                    |_| {},
                )
            }),
            &mut second_cx,
        )
        .unwrap();

        capture_logs_on_all_threads(|trace| {
            second_backend.fail_next_unregisters(usize::MAX);
            second_backend.fail_teardown(true);

            assert_eq!(
                resolve(reg.close(), &mut second_cx),
                Err(GlobalShortcutError::Failed)
            );
            second_cx.quit();
            second_cx.run_until_parked();

            let warns = diagnostic_warns(trace);
            assert_eq!(
                warns.len(),
                2,
                "consecutive close() failures followed by failed quit drain + teardown must emit one unregister WARN and one teardown WARN: {warns:#?}"
            );
            trace.assert_no_errors();
        });
    });
}
