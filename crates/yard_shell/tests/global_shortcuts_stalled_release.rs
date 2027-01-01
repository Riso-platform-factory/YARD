//! Regression tests for non-blocking stalled native releases and Windows-key refusal
//! ordering (#77 part B).
//!
//! Assumed hidden seams on `yard_shell::GlobalShortcutBackend` (mirroring the existing
//! `set_manual_register` / `take_pending_register` / `PendingGlobalShortcutRegister` seam):
//! - `#[doc(hidden)] pub fn set_manual_unregister(&self, manual: bool)`
//! - `#[doc(hidden)] pub fn take_pending_unregister(&self) -> Option<PendingGlobalShortcutUnregister>`
//! - `#[doc(hidden)] pub struct PendingGlobalShortcutUnregister` (re-exported from `yard_shell`):
//!   - `pub fn chord(&self) -> &GlobalShortcutChord`
//!   - `pub fn confirm(self)` (answers `Ok(())`)
//!   - `pub fn fail(self)` (answers `Err(GlobalShortcutError::Failed)`)
//! - `#[doc(hidden)] pub fn set_refuse_platform_modifier(&self, refuse: bool)`
//!   Makes the memory backend refuse chords containing the platform modifier (`win`/`cmd`/`super`)
//!   like the Windows system backend, while default `GlobalShortcutBackend::memory()` keeps
//!   accepting them as Part A does.

#[path = "support/retry_time.rs"]
mod retry_time;

use futures::FutureExt as _;
use gpui::TestAppContext;
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};
use yard_shell::{
    Extension, GlobalShortcutBackend, GlobalShortcutChord, GlobalShortcutError,
    PendingGlobalShortcutUnregister, set_global_shortcuts_backend,
};

fn chord(raw: &str) -> GlobalShortcutChord {
    GlobalShortcutChord::parse(raw).expect("valid test chord")
}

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

#[gpui::test]
fn stalled_native_release_on_drop_does_not_block_ui_and_retires_callback(cx: &mut TestAppContext) {
    let mut retries = retry_time::RetryBudget::standard();
    loop {
        let mut app = cx.new_app();
        let (backend, ext) = setup_memory(&mut app, "quick_capture");

        let dropped_hits = Rc::new(Cell::new(0usize));
        let dropped_hits_cb = dropped_hits.clone();
        let reg_a = resolve(
            app.update(|cx| {
                ext.register_global_shortcut(cx, "slot-a", "ctrl-alt-f8", move |_| {
                    dropped_hits_cb.set(dropped_hits_cb.get() + 1);
                })
            }),
            &mut app,
        )
        .unwrap();

        backend.set_manual_unregister(true);

        // Dropping with a stalled native release must return immediately without blocking the UI thread.
        let started = Instant::now();
        drop(reg_a);
        let drop_elapsed = started.elapsed();
        app.run_until_parked();

        let pending: PendingGlobalShortcutUnregister = backend
            .take_pending_unregister()
            .expect("stalled native unregister must be queued");
        assert_eq!(pending.chord(), &chord("ctrl-alt-f8"));

        // While the native release is still stalled, the callback is already retired AND the UI
        // thread keeps running normally for other shortcuts.
        backend.press_chord("ctrl-alt-f8");
        app.run_until_parked();
        assert_eq!(
            dropped_hits.get(),
            0,
            "dropped shortcut callback must be retired immediately even while native release is stalled"
        );

        let other_hits = Rc::new(Cell::new(0usize));
        let other_hits_cb = other_hits.clone();
        let reg_b = resolve(
            app.update(|cx| {
                ext.register_global_shortcut(cx, "slot-b", "ctrl-alt-f9", move |_| {
                    other_hits_cb.set(other_hits_cb.get() + 1);
                })
            }),
            &mut app,
        )
        .expect("UI thread must remain responsive while another shortcut's release is stalled");

        backend.press_chord("ctrl-alt-f9");
        app.run_until_parked();
        assert_eq!(other_hits.get(), 1);

        // Once the native side answers, the first chord is released.
        pending.confirm();
        app.run_until_parked();
        assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-f9")]);

        backend.set_manual_unregister(false);
        drop(reg_b);
        app.run_until_parked();
        assert!(backend.active_chords().is_empty());

        if drop_elapsed < Duration::from_millis(200) {
            return;
        }
        retries.fail_or_retry(format_args!(
            "drop() must not block the UI thread waiting for a stalled native release (took {drop_elapsed:?})"
        ));
    }
}

#[gpui::test]
fn stalled_native_release_on_close_does_not_block_ui_and_resolves_when_native_answers(
    cx: &mut TestAppContext,
) {
    let mut retries = retry_time::RetryBudget::standard();
    loop {
        let mut app = cx.new_app();
        let (backend, ext) = setup_memory(&mut app, "quick_capture");

        let hits_a = Rc::new(Cell::new(0usize));
        let hits_a_cb = hits_a.clone();
        let reg_a = resolve(
            app.update(|cx| {
                ext.register_global_shortcut(cx, "slot-a", "ctrl-alt-f8", move |_| {
                    hits_a_cb.set(hits_a_cb.get() + 1);
                })
            }),
            &mut app,
        )
        .unwrap();

        let hits_b = Rc::new(Cell::new(0usize));
        let hits_b_cb = hits_b.clone();
        let reg_b = resolve(
            app.update(|cx| {
                ext.register_global_shortcut(cx, "slot-b", "ctrl-alt-f9", move |_| {
                    hits_b_cb.set(hits_b_cb.get() + 1);
                })
            }),
            &mut app,
        )
        .unwrap();

        backend.set_manual_unregister(true);

        // 1. close() returns a pending Task without blocking the UI thread and resolves with Ok(())
        //    only when the native side answers.
        let started = Instant::now();
        let mut close_a = std::pin::pin!(reg_a.close());
        let close_elapsed = started.elapsed();
        app.run_until_parked();
        assert!(
            close_a.as_mut().now_or_never().is_none(),
            "close() must stay pending while the native release has not answered"
        );

        let pending_a = backend
            .take_pending_unregister()
            .expect("pending unregister for close_a");
        assert_eq!(pending_a.chord(), &chord("ctrl-alt-f8"));

        // Callback for A is already retired; B keeps working on the UI thread while A is stalled.
        backend.press_chord("ctrl-alt-f8");
        backend.press_chord("ctrl-alt-f9");
        app.run_until_parked();
        assert_eq!(
            hits_a.get(),
            0,
            "closed shortcut callback must retire at once"
        );
        assert_eq!(
            hits_b.get(),
            1,
            "other shortcuts must keep running on the UI thread while close() is pending"
        );

        pending_a.confirm();
        app.run_until_parked();
        assert_eq!(
            close_a.as_mut().now_or_never(),
            Some(Ok(())),
            "close() must resolve to Ok(()) once the native side confirms release"
        );
        assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-f9")]);

        // 2. When the native side answers with failure, close() resolves to Err(Failed) while
        //    still keeping the UI thread responsive and finishing retry release.
        let mut close_b = std::pin::pin!(reg_b.close());
        app.run_until_parked();
        assert!(
            close_b.as_mut().now_or_never().is_none(),
            "close() must stay pending until native release fails or succeeds"
        );

        let pending_b = backend
            .take_pending_unregister()
            .expect("pending unregister for close_b");
        assert_eq!(pending_b.chord(), &chord("ctrl-alt-f9"));

        pending_b.fail();
        app.run_until_parked();
        assert_eq!(
            close_b.as_mut().now_or_never(),
            Some(Err(GlobalShortcutError::Failed)),
            "close() must report the first native release failure when the native side answers"
        );

        // If the backend queued a retry unregister, let it succeed so cleanup finishes cleanly.
        while let Some(retry) = backend.take_pending_unregister() {
            retry.confirm();
            app.run_until_parked();
        }
        assert!(backend.active_chords().is_empty());

        if close_elapsed < Duration::from_millis(200) {
            return;
        }
        retries.fail_or_retry(format_args!(
            "close() must return its Task immediately without blocking the UI thread (took {close_elapsed:?})"
        ));
    }
}

#[gpui::test]
fn stalled_native_release_on_quit_completes_within_bounded_time(cx: &mut TestAppContext) {
    let mut retries = retry_time::RetryBudget::standard();
    loop {
        let mut app = cx.new_app();
        let (backend, ext) = setup_memory(&mut app, "quick_capture");

        let hits = Rc::new(Cell::new(0usize));
        let hits_cb = hits.clone();
        let _reg = resolve(
            app.update(|cx| {
                ext.register_global_shortcut(cx, "stalled-quit", "ctrl-alt-f8", move |_| {
                    hits_cb.set(hits_cb.get() + 1);
                })
            }),
            &mut app,
        )
        .unwrap();

        // Stall native unregister indefinitely (never answer the pending release).
        backend.set_manual_unregister(true);

        let started = Instant::now();
        app.quit();
        app.run_until_parked();
        let elapsed = started.elapsed();

        // Hold the unanswered pending release (if queued) until after the assertion, and verify
        // the callback is retired even though the native side never answered.
        let _unanswered = backend.take_pending_unregister();
        backend.press_chord("ctrl-alt-f8");
        app.run_until_parked();
        assert_eq!(
            hits.get(),
            0,
            "callback must stay retired after bounded quit"
        );

        if elapsed < Duration::from_secs(2) {
            return;
        }
        retries.fail_or_retry(format_args!(
            "quit must remain bounded and never hang on a stalled native release (took {elapsed:?})"
        ));
    }
}

#[gpui::test]
fn windows_key_refused_before_duplicate_id_and_without_consuming_native_id(
    cx: &mut TestAppContext,
) {
    // 1. Default memory backend keeps accepting Windows/platform modifier chords as Part A does.
    let mut part_a_cx = cx.new_app();
    let (default_backend, default_ext) = setup_memory(&mut part_a_cx, "quick_capture");
    let part_a_reg = resolve(
        part_a_cx.update(|cx| default_ext.register_global_shortcut(cx, "win", "win-f9", |_| {})),
        &mut part_a_cx,
    )
    .expect("default memory backend must keep accepting platform-modifier chords as Part A does");
    assert_eq!(default_backend.active_chords(), vec![chord("win-f9")]);
    drop(part_a_reg);
    part_a_cx.run_until_parked();

    // 2. Backend refusing platform modifiers (Windows behavior): refuses win/cmd/super BEFORE
    //    DuplicateId and WITHOUT consuming a native id.
    let (backend, ext) = setup_memory(cx, "quick_capture");
    backend.set_refuse_platform_modifier(true);

    let _held = resolve(
        cx.update(|cx| ext.register_global_shortcut(cx, "capture", "ctrl-alt-f8", |_| {})),
        cx,
    )
    .expect("valid non-Windows-key chord must succeed");
    let first_id = backend
        .native_id_for(&chord("ctrl-alt-f8"))
        .expect("native id for first chord");
    backend.clear_operations();

    // Reuse the ALREADY-HELD id "capture" with every Windows-key spelling:
    // InvalidChord MUST win over DuplicateId, and ZERO native ids may be consumed.
    for raw in ["win-f9", "cmd-f9", "super-f9", "ctrl-win-f9"] {
        let err = resolve(
            cx.update(|cx| ext.register_global_shortcut(cx, "capture", raw, |_| {})),
            cx,
        )
        .expect_err("Windows-key chord must be refused");
        assert_eq!(
            err,
            GlobalShortcutError::InvalidChord,
            "{raw:?} with duplicate id must return InvalidChord before DuplicateId"
        );
    }

    // Also refuse with a distinct id.
    assert_eq!(
        resolve(
            cx.update(|cx| ext.register_global_shortcut(cx, "other-id", "win-f10", |_| {})),
            cx,
        )
        .unwrap_err(),
        GlobalShortcutError::InvalidChord
    );
    assert!(
        backend.operations().is_empty(),
        "refused Windows-key chords must not issue native register operations"
    );

    // The very next valid registration must receive first_id + 1, proving zero native ids were burned.
    let _next = resolve(
        cx.update(|cx| ext.register_global_shortcut(cx, "next-id", "ctrl-alt-f9", |_| {})),
        cx,
    )
    .expect("valid chord after refused Windows-key chords must succeed");
    let second_id = backend
        .native_id_for(&chord("ctrl-alt-f9"))
        .expect("native id for second chord");
    assert_eq!(
        second_id,
        first_id + 1,
        "refused Windows-key chords must not consume native ids (expected {}, got {})",
        first_id + 1,
        second_id
    );
}
