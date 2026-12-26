//! Handle, lifetime, fake-clock, window-race, stale-request, and shutdown tests
//! for `yard_shell/dock_taskbar` (#72 part B: attention) through the recording
//! memory backend (`DockTaskbarBackend::memory`) and the real `Extension` handle
//! (`request_dock_attention`, `cancel_dock_attention`).
//!
//! Assumed public/test seams added to `yard_shell` for part B (keeping them small):
//! - `Extension::request_dock_attention(&self, window: &Window, cx: &mut App) -> Task<DockAttentionResult>`
//! - `Extension::cancel_dock_attention(&self, request: DockAttentionRequest, cx: &mut App) -> Task<DockTaskbarResult>`
//! - `DockAttentionRequest`: opaque token (`Clone`, `PartialEq`, `Eq`, redacted `Debug`)
//! - `DockAttentionResult::{Requested(DockAttentionRequest), AlreadyActive, AlreadyOwned, Unavailable(DockTaskbarUnavailable), Failed(DockTaskbarFailure)}`
//! - `DockTaskbarFailure::Attention`
//! - `DOCK_ATTENTION_TIMEOUT: Duration` (bounded time limit after which an attention request automatically ends)
//! - `DockTaskbarOp::{RequestAttention, CancelAttention}`
//! - Memory-backend helpers on `DockTaskbarBackend`:
//!   - `attention_active(&self) -> bool`
//!   - `set_attention_app_wide(&self, app_wide: bool)`
//!   - `fail_next_attention(&self, result: DockTaskbarResult)`
//!   - `fail_next_attention_cancel(&self, result: DockTaskbarResult)`
//!   - `set_attention_unavailable(&self, reason: Option<DockTaskbarUnavailable>)`

use futures::FutureExt as _;
use gpui::{
    AnyWindowHandle, AppContext as _, Context, IntoElement, Render, TestAppContext,
    VisualTestContext, Window, WindowHandle, WindowOptions, div, px, size,
};
use std::{cell::Cell, fs, rc::Rc, time::Duration};
use tempfile::TempDir;
use yard_paths::Paths;
use yard_shell::{
    self as shell, CloseDecision, DOCK_ATTENTION_TIMEOUT, DockAttentionRequest,
    DockAttentionResult, DockTaskbarBackend, DockTaskbarFailure, DockTaskbarOp, DockTaskbarResult,
    DockTaskbarUnavailable, Extension, Quit, Shell, TaskbarProgress, bind_default_keys,
    handle_quit, new_shell, track_session,
};

fn resolve<F: Future + Unpin>(task: F, cx: &mut TestAppContext) -> F::Output {
    cx.run_until_parked();
    task.now_or_never()
        .expect("dock-attention task should resolve once parked")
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

fn is_window_active(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> bool {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, _| window.is_window_active())
        .unwrap()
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

#[gpui::test]
fn request_on_inactive_window_asks_once_and_never_raises_or_focuses(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (backend, mail) = setup_memory(cx, "mail");
    let window = open_shell_window(cx);

    // Activate then deactivate to establish an unambiguous backgrounded window.
    activate_window(window, cx);
    assert!(is_window_active(window, cx));
    deactivate_window(window, cx);
    assert!(!is_window_active(window, cx));
    assert!(cx.update(|cx| cx.active_window().is_none()));

    // Observe activation events on the Shell entity to prove no activation route fires.
    let activations = Rc::new(Cell::new(0usize));
    let activations_in_observer = activations.clone();
    let _sub = window
        .update(cx, |_, window, cx| {
            cx.observe_window_activation(window, move |_, window, _| {
                if window.is_window_active() {
                    activations_in_observer.set(activations_in_observer.get() + 1);
                }
            })
        })
        .unwrap();

    assert!(
        !backend.attention_active(),
        "fresh backend must start with no active attention"
    );

    let req = expect_requested(resolve(request_attention(&mail, window, cx), cx));

    assert!(backend.attention_active());
    assert_eq!(
        backend.operations(),
        vec![DockTaskbarOp::RequestAttention],
        "request_dock_attention must ask once, gently"
    );
    assert_eq!(
        activations.get(),
        0,
        "request_dock_attention must never activate or raise the window"
    );
    assert!(
        !is_window_active(window, cx),
        "window must remain inactive after requesting attention"
    );
    assert!(
        cx.update(|cx| cx.active_window().is_none()),
        "no window may gain focus from request_dock_attention"
    );

    // Explicit cancel ends attention and still never activates the window.
    assert_eq!(
        resolve(cx.update(|cx| mail.cancel_dock_attention(req, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert!(!backend.attention_active());
    assert_eq!(
        backend.operations(),
        vec![
            DockTaskbarOp::RequestAttention,
            DockTaskbarOp::CancelAttention,
        ]
    );
    assert_eq!(activations.get(), 0);
    assert!(!is_window_active(window, cx));
}

#[gpui::test]
fn request_on_active_window_returns_already_active_without_touching_backend(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let (backend, mail) = setup_memory(cx, "mail");
    let window = open_shell_window(cx);
    activate_window(window, cx);
    assert!(is_window_active(window, cx));

    let res = resolve(request_attention(&mail, window, cx), cx);
    assert_eq!(
        res,
        DockAttentionResult::AlreadyActive,
        "requesting attention for an active window must return AlreadyActive"
    );
    assert!(!backend.attention_active());
    assert!(
        backend.operations().is_empty(),
        "AlreadyActive must not issue any backend operation"
    );
}

#[gpui::test]
fn explicit_cancel_and_ownership_protection(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (backend, mail) = setup_memory(cx, "mail");
    let chat = cx.update(|cx| Extension::new(cx, "chat").unwrap());
    let window = open_shell_window(cx);
    deactivate_window(window, cx);

    let req = expect_requested(resolve(request_attention(&mail, window, cx), cx));
    assert!(backend.attention_active());
    backend.clear_operations();

    // Another extension cannot replace or cancel the active attention request.
    assert_eq!(
        resolve(request_attention(&chat, window, cx), cx),
        DockAttentionResult::AlreadyActive,
        "another extension must not replace an active attention request"
    );
    assert_eq!(
        resolve(
            cx.update(|cx| chat.cancel_dock_attention(req.clone(), cx)),
            cx,
        ),
        DockTaskbarResult::AlreadyOwned,
        "another extension must not cancel another extension's active request"
    );
    assert!(backend.attention_active());
    assert!(
        backend.operations().is_empty(),
        "AlreadyOwned refusals must not call the backend"
    );

    // Owner cancels cleanly.
    assert_eq!(
        resolve(
            cx.update(|cx| mail.cancel_dock_attention(req.clone(), cx)),
            cx,
        ),
        DockTaskbarResult::Submitted
    );
    assert!(!backend.attention_active());
    assert_eq!(backend.operations(), vec![DockTaskbarOp::CancelAttention]);

    // Cancelling the same request a second time is a no-op (no duplicate backend cancel).
    backend.clear_operations();
    assert_eq!(
        resolve(cx.update(|cx| mail.cancel_dock_attention(req, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert!(
        backend.operations().is_empty(),
        "cancelling an already-ended request must not hit the backend again"
    );

    // Once released, another extension can now request attention.
    let chat_req = expect_requested(resolve(request_attention(&chat, window, cx), cx));
    assert!(backend.attention_active());
    assert_eq!(
        resolve(cx.update(|cx| chat.cancel_dock_attention(chat_req, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert!(!backend.attention_active());
}

#[gpui::test]
fn activating_window_ends_attention_request(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (backend, mail) = setup_memory(cx, "mail");
    let window = open_shell_window(cx);
    deactivate_window(window, cx);

    let req = expect_requested(resolve(request_attention(&mail, window, cx), cx));
    assert!(backend.attention_active());
    backend.clear_operations();

    // Returning to the window ends the attention request automatically.
    activate_window(window, cx);
    assert!(is_window_active(window, cx));
    assert!(
        !backend.attention_active(),
        "activating the requesting window must end attention"
    );
    assert_eq!(
        backend.operations(),
        vec![DockTaskbarOp::CancelAttention],
        "activating the window must cancel attention on the backend"
    );

    // Explicit cancel with the old token after activation is a stale no-op.
    backend.clear_operations();
    assert_eq!(
        resolve(cx.update(|cx| mail.cancel_dock_attention(req, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert!(backend.operations().is_empty());
}

#[gpui::test]
fn closing_window_ends_attention_request_even_when_last_window(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (backend, mail) = setup_memory(cx, "mail");
    let window = open_shell_window(cx);
    deactivate_window(window, cx);

    let req = expect_requested(resolve(request_attention(&mail, window, cx), cx));
    assert!(backend.attention_active());
    backend.clear_operations();

    // Close the only window (leaving zero windows open, without quitting the app).
    close_window(window, cx);
    assert!(cx.windows().is_empty());
    assert!(
        !backend.attention_active(),
        "closing the requesting window must cancel attention"
    );
    assert!(
        !backend.connection_closed(),
        "closing the last window without quitting must not close the backend connection"
    );
    assert_eq!(backend.operations(), vec![DockTaskbarOp::CancelAttention]);

    // Cancelling the stale request with zero windows open must be safe and hit no backend op.
    backend.clear_operations();
    assert_eq!(
        resolve(cx.update(|cx| mail.cancel_dock_attention(req, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert!(backend.operations().is_empty());
}

#[gpui::test]
fn time_limit_ends_attention_on_fake_clock(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    assert!(
        DOCK_ATTENTION_TIMEOUT > Duration::ZERO
            && DOCK_ATTENTION_TIMEOUT <= Duration::from_secs(120),
        "attention timeout must be positive and bounded: {DOCK_ATTENTION_TIMEOUT:?}"
    );

    let (backend, mail) = setup_memory(cx, "mail");
    let window = open_shell_window(cx);
    deactivate_window(window, cx);

    let req = expect_requested(resolve(request_attention(&mail, window, cx), cx));
    assert!(backend.attention_active());
    backend.clear_operations();

    // Before the time limit elapses, attention stays active.
    let before_limit = DOCK_ATTENTION_TIMEOUT.saturating_sub(Duration::from_millis(50));
    cx.executor().advance_clock(before_limit);
    cx.run_until_parked();
    assert!(
        backend.attention_active(),
        "attention must remain active before DOCK_ATTENTION_TIMEOUT elapses"
    );
    assert!(backend.operations().is_empty());

    // Passing the time limit automatically ends the attention request.
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    assert!(
        !backend.attention_active(),
        "attention must automatically end after DOCK_ATTENTION_TIMEOUT"
    );
    assert_eq!(backend.operations(), vec![DockTaskbarOp::CancelAttention]);

    // Cancelling the expired request is a stale no-op.
    backend.clear_operations();
    assert_eq!(
        resolve(cx.update(|cx| mail.cancel_dock_attention(req, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert!(backend.operations().is_empty());
}

#[gpui::test]
fn stale_request_and_stale_timer_never_clear_a_newer_request(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (backend, mail) = setup_memory(cx, "mail");
    let chat = cx.update(|cx| Extension::new(cx, "chat").unwrap());
    let window = open_shell_window(cx);
    deactivate_window(window, cx);

    // 1. Stale token after explicit cancel (same extension) + stale timer check.
    let req1 = expect_requested(resolve(request_attention(&mail, window, cx), cx));
    let half_timeout = DOCK_ATTENTION_TIMEOUT / 2;
    cx.executor().advance_clock(half_timeout);
    cx.run_until_parked();

    assert_eq!(
        resolve(
            cx.update(|cx| mail.cancel_dock_attention(req1.clone(), cx)),
            cx,
        ),
        DockTaskbarResult::Submitted
    );
    assert!(!backend.attention_active());

    let req2 = expect_requested(resolve(request_attention(&mail, window, cx), cx));
    assert_ne!(
        req1, req2,
        "a new attention request must carry a distinct generation/token"
    );
    assert!(backend.attention_active());
    backend.clear_operations();

    // Cancelling stale req1 must NOT clear req2.
    assert_eq!(
        resolve(cx.update(|cx| mail.cancel_dock_attention(req1, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert!(
        backend.attention_active(),
        "cancelling a stale request must never clear a newer one"
    );
    assert!(backend.operations().is_empty());

    // Advancing past req1's original timeout (still before req2's timeout) must NOT clear req2.
    cx.executor()
        .advance_clock(half_timeout + Duration::from_millis(50));
    cx.run_until_parked();
    assert!(
        backend.attention_active(),
        "a stale timeout timer from an earlier request must never clear a newer request"
    );
    assert!(backend.operations().is_empty());

    // 2. Stale token after window activation across different extensions.
    activate_window(window, cx);
    assert!(!backend.attention_active());
    deactivate_window(window, cx);

    let req3 = expect_requested(resolve(request_attention(&chat, window, cx), cx));
    assert!(backend.attention_active());
    backend.clear_operations();

    // Mail's stale req2 must NOT clear chat's live req3.
    let _ = resolve(cx.update(|cx| mail.cancel_dock_attention(req2, cx)), cx);
    assert!(
        backend.attention_active(),
        "stale request from a previous owner must never clear a newer owner's request"
    );
    assert!(backend.operations().is_empty());

    // 3. Stale token after timeout.
    cx.executor()
        .advance_clock(DOCK_ATTENTION_TIMEOUT + Duration::from_millis(50));
    cx.run_until_parked();
    assert!(!backend.attention_active());

    let req4 = expect_requested(resolve(request_attention(&mail, window, cx), cx));
    assert!(backend.attention_active());
    backend.clear_operations();

    let _ = resolve(cx.update(|cx| chat.cancel_dock_attention(req3, cx)), cx);
    assert!(
        backend.attention_active(),
        "stale expired request must never clear a newer request"
    );
    assert!(backend.operations().is_empty());

    // Finally cancel req4 cleanly.
    assert_eq!(
        resolve(cx.update(|cx| mail.cancel_dock_attention(req4, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert!(!backend.attention_active());
}

#[gpui::test]
fn several_windows_and_none_lifetime_behavior(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (backend, mail) = setup_memory(cx, "mail");

    // Zero windows open: backend starts clean.
    assert!(cx.windows().is_empty());
    assert!(!backend.attention_active());

    // Open two windows: activate W1 so W1 is active and W2 is inactive.
    let w1 = open_shell_window(cx);
    let w2 = open_shell_window(cx);
    activate_window(w1, cx);
    assert!(is_window_active(w1, cx));
    assert!(!is_window_active(w2, cx));

    // Requesting attention on active W1 returns AlreadyActive.
    assert_eq!(
        resolve(request_attention(&mail, w1, cx), cx),
        DockAttentionResult::AlreadyActive
    );

    // Requesting attention on inactive W2 succeeds and does NOT steal focus from W1.
    let req_w2 = expect_requested(resolve(request_attention(&mail, w2, cx), cx));
    assert!(backend.attention_active());
    assert!(
        is_window_active(w1, cx),
        "requesting attention on inactive W2 must keep W1 active"
    );
    assert!(
        !is_window_active(w2, cx),
        "requesting attention on inactive W2 must never activate W2"
    );

    // Closing the unrelated window W1 must leave W2's attention request active.
    backend.clear_operations();
    close_window(w1, cx);
    assert_eq!(cx.windows().len(), 1);
    assert!(
        backend.attention_active(),
        "closing a different window must not cancel W2's attention request"
    );
    assert!(backend.operations().is_empty());

    // Opening a new W3 and then closing W2 cancels W2's attention while W3 stays open.
    let w3 = open_shell_window(cx);
    deactivate_window(w3, cx);
    close_window(w2, cx);
    assert!(
        !backend.attention_active(),
        "closing W2 must cancel W2's attention request"
    );
    assert_eq!(backend.operations(), vec![DockTaskbarOp::CancelAttention]);

    // A new request on inactive W3 succeeds, and stale req_w2 cannot clear it.
    let req_w3 = expect_requested(resolve(request_attention(&mail, w3, cx), cx));
    assert!(backend.attention_active());
    backend.clear_operations();

    assert_eq!(
        resolve(cx.update(|cx| mail.cancel_dock_attention(req_w2, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert!(
        backend.attention_active(),
        "stale request from closed W2 must never clear W3's request"
    );
    assert!(backend.operations().is_empty());

    // Activating W3 ends W3's attention; closing W3 leaves zero windows cleanly.
    activate_window(w3, cx);
    assert!(!backend.attention_active());
    close_window(w3, cx);
    assert!(cx.windows().is_empty());
    assert_eq!(
        resolve(cx.update(|cx| mail.cancel_dock_attention(req_w3, cx)), cx),
        DockTaskbarResult::Submitted
    );

    // Quit with zero windows is clean.
    cx.quit();
    cx.run_until_parked();
    assert!(!backend.attention_active());
    assert!(backend.connection_closed());
}

#[gpui::test]
fn close_racing_a_delayed_request_never_leaves_attention_active(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (backend, mail) = setup_memory(cx, "mail");
    let window = open_shell_window(cx);
    deactivate_window(window, cx);

    backend.set_delay(Duration::from_millis(50));
    let pending = request_attention(&mail, window, cx);
    cx.run_until_parked();
    assert!(
        !pending.is_ready(),
        "delayed attention request should wait on the fake clock"
    );

    // Close the window while the request is still in flight.
    close_window(window, cx);
    assert!(cx.windows().is_empty());

    // Let the delayed backend operation finish.
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();

    let result = pending
        .now_or_never()
        .expect("racing request must resolve after clock advances");
    assert_eq!(
        result,
        DockAttentionResult::Unavailable(DockTaskbarUnavailable::NoSurface),
        "a window closing while a delayed request is in flight must resolve to Unavailable(NoSurface)"
    );
    assert!(
        !backend.attention_active(),
        "close racing a delayed request must never leave attention stuck active on the backend"
    );

    // A later request on a new window must still work cleanly (ownership not wedged).
    backend.set_delay(Duration::ZERO);
    let next_window = open_shell_window(cx);
    deactivate_window(next_window, cx);
    let req = expect_requested(resolve(request_attention(&mail, next_window, cx), cx));
    assert!(backend.attention_active());
    assert_eq!(
        resolve(cx.update(|cx| mail.cancel_dock_attention(req, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert!(!backend.attention_active());
}

#[gpui::test]
fn activation_racing_a_delayed_request_never_leaves_attention_active(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (backend, mail) = setup_memory(cx, "mail");
    let window = open_shell_window(cx);
    deactivate_window(window, cx);

    backend.set_delay(Duration::from_millis(50));
    let pending = request_attention(&mail, window, cx);
    cx.run_until_parked();
    assert!(!pending.is_ready());

    // User focuses the window while the delayed request is still in flight.
    activate_window(window, cx);
    assert!(is_window_active(window, cx));

    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();

    let result = pending
        .now_or_never()
        .expect("activation-raced request must resolve");
    assert_eq!(
        result,
        DockAttentionResult::AlreadyActive,
        "a window activating while a delayed request is in flight must resolve to AlreadyActive"
    );
    assert!(
        !backend.attention_active(),
        "activation racing a delayed request must never leave attention active"
    );
}

#[gpui::test]
fn quit_clears_attention_before_closing_connection_and_refuses_later_calls(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let (backend, mail) = setup_memory(cx, "mail");
    let window = open_shell_window(cx);
    deactivate_window(window, cx);

    let req = expect_requested(resolve(request_attention(&mail, window, cx), cx));
    assert!(backend.attention_active());
    backend.clear_operations();

    cx.quit();
    cx.run_until_parked();

    assert!(
        !backend.attention_active(),
        "quit must clear active attention"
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
        "quit must clear attention before closing the connection: {ops:?}"
    );

    // Every attention request or cancel after quit started is refused with ShuttingDown.
    backend.clear_operations();
    let late_window = open_shell_window(cx);
    assert_eq!(
        resolve(request_attention(&mail, late_window, cx), cx),
        DockAttentionResult::Unavailable(DockTaskbarUnavailable::ShuttingDown)
    );
    assert_eq!(
        resolve(cx.update(|cx| mail.cancel_dock_attention(req, cx)), cx),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::ShuttingDown)
    );
    assert!(
        backend.operations().is_empty(),
        "attention operations after quit started must never reach the backend"
    );
}

#[gpui::test]
fn quit_racing_a_delayed_request_clears_and_refuses(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (backend, mail) = setup_memory(cx, "mail");
    let window = open_shell_window(cx);
    deactivate_window(window, cx);

    backend.set_delay(Duration::from_millis(50));
    let pending = request_attention(&mail, window, cx);
    cx.run_until_parked();
    assert!(!pending.is_ready());

    cx.quit();
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();

    assert_eq!(
        pending.now_or_never(),
        Some(DockAttentionResult::Unavailable(
            DockTaskbarUnavailable::ShuttingDown
        ))
    );
    assert!(!backend.attention_active());
    assert!(backend.connection_closed());
}

#[gpui::test]
fn cancelled_quit_preserves_attention_until_quit_commits(cx: &mut TestAppContext) {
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
    deactivate_window(window, cx);

    let _req = expect_requested(resolve(request_attention(&mail, window, cx), cx));
    assert!(backend.attention_active());

    // First quit attempt is cancelled by the close guard: attention stays active.
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(Quit), cx)
        })
        .unwrap();
    cx.run_until_parked();

    assert!(!backend.connection_closed());
    assert!(
        backend.attention_active(),
        "a cancelled quit must not clear active attention"
    );

    // Second quit attempt commits and clears attention.
    allow_quit.set(true);
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(Quit), cx)
        })
        .unwrap();
    cx.quit();
    cx.run_until_parked();

    assert!(!backend.attention_active());
    assert!(backend.connection_closed());
}

#[gpui::test]
fn missing_backend_failures_and_unavailability_keep_state_clean(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let mail = cx.update(|cx| Extension::new(cx, "mail").unwrap());
    let window = open_shell_window(cx);
    deactivate_window(window, cx);

    // 1. No backend installed -> Unavailable(NoBackend).
    assert_eq!(
        resolve(request_attention(&mail, window, cx), cx),
        DockAttentionResult::Unavailable(DockTaskbarUnavailable::NoBackend)
    );

    // Install memory backend and verify failure/unavailable paths leave ownership unheld.
    let backend = DockTaskbarBackend::memory();
    let chat = cx.update(|cx| {
        shell::set_dock_taskbar_backend(cx, backend.clone());
        Extension::new(cx, "chat").unwrap()
    });

    backend.fail_next_attention(DockTaskbarResult::Failed(DockTaskbarFailure::Attention));
    assert_eq!(
        resolve(request_attention(&mail, window, cx), cx),
        DockAttentionResult::Failed(DockTaskbarFailure::Attention)
    );
    assert!(!backend.attention_active());

    backend.set_attention_unavailable(Some(DockTaskbarUnavailable::NoLauncher));
    assert_eq!(
        resolve(request_attention(&mail, window, cx), cx),
        DockAttentionResult::Unavailable(DockTaskbarUnavailable::NoLauncher)
    );
    assert!(!backend.attention_active());
    backend.set_attention_unavailable(None);

    // Because mail's requests did not succeed, chat can claim attention.
    let req = expect_requested(resolve(request_attention(&chat, window, cx), cx));
    assert!(backend.attention_active());

    // A failed cancel keeps ownership and active state so a retry can still cancel it.
    backend.fail_next_attention_cancel(DockTaskbarResult::Failed(DockTaskbarFailure::Attention));
    assert_eq!(
        resolve(
            cx.update(|cx| chat.cancel_dock_attention(req.clone(), cx)),
            cx,
        ),
        DockTaskbarResult::Failed(DockTaskbarFailure::Attention)
    );
    assert!(backend.attention_active());

    // Retry succeeds.
    assert_eq!(
        resolve(cx.update(|cx| chat.cancel_dock_attention(req, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert!(!backend.attention_active());
}

#[gpui::test]
fn attention_is_independent_of_badge_and_progress_and_writes_nothing_to_disk(
    cx: &mut TestAppContext,
) {
    let dir = TempDir::new().expect("create temp home");
    let paths = Paths::under(dir.path());
    fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
    let initial_settings = "{\n  \"theme\": \"default\"\n}\n";
    fs::write(paths.settings_file(), initial_settings).unwrap();

    let backend = DockTaskbarBackend::memory();
    let (mail, exporter, chat) = cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, paths.settings_file());
        yard_ui::init(cx);
        shell::set_dock_taskbar_backend(cx, backend.clone());
        track_session(cx, paths.session_file());
        (
            Extension::new(cx, "mail").unwrap(),
            Extension::new(cx, "exporter").unwrap(),
            Extension::new(cx, "chat").unwrap(),
        )
    });

    let window = open_shell_window(cx);
    deactivate_window(window, cx);

    // Mail owns badge, exporter owns progress, chat independently requests attention.
    assert_eq!(
        resolve(cx.update(|cx| mail.set_dock_badge(12, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        resolve(
            cx.update(|cx| exporter.set_taskbar_progress(TaskbarProgress::Normal(55), cx)),
            cx,
        ),
        DockTaskbarResult::Submitted
    );
    let req = expect_requested(resolve(request_attention(&chat, window, cx), cx));
    assert_eq!(backend.badge(), 12);
    assert_eq!(backend.progress(), TaskbarProgress::Normal(55));
    assert!(backend.attention_active());

    // Cancelling attention leaves badge and progress untouched.
    assert_eq!(
        resolve(cx.update(|cx| chat.cancel_dock_attention(req, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert!(!backend.attention_active());
    assert_eq!(backend.badge(), 12);
    assert_eq!(backend.progress(), TaskbarProgress::Normal(55));

    // Request attention again and let any session debounce run; nothing is persisted.
    let _req2 = expect_requested(resolve(request_attention(&chat, window, cx), cx));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();

    assert_eq!(
        fs::read_to_string(paths.settings_file()).unwrap(),
        initial_settings,
        "dock attention must never write anything to settings"
    );
    if paths.session_file().exists() {
        let session_text = fs::read_to_string(paths.session_file()).unwrap();
        for forbidden in ["attention", "urgent", "flash", "bounce", "dock"] {
            assert!(
                !session_text.to_ascii_lowercase().contains(forbidden),
                "session file must not persist attention field {forbidden:?}: {session_text}"
            );
        }
    }

    cx.quit();
    cx.run_until_parked();
    assert!(!backend.attention_active());
    assert_eq!(backend.badge(), 0);
    assert_eq!(backend.progress(), TaskbarProgress::None);

    // Fresh backend begins completely clear.
    let fresh = DockTaskbarBackend::memory();
    assert!(!fresh.attention_active());
}

struct UtilityWindowRoot;

impl Render for UtilityWindowRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn open_shell_window_with_focus(cx: &mut TestAppContext, focus: bool) -> WindowHandle<Shell> {
    let options = WindowOptions {
        focus,
        ..WindowOptions::default()
    };
    let window = {
        let __yard_open = cx.update(|cx| cx.open_window(options, new_shell));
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

fn open_utility_window(cx: &mut TestAppContext, focus: bool) -> WindowHandle<UtilityWindowRoot> {
    let options = WindowOptions {
        focus,
        ..WindowOptions::default()
    };
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(options, |_, cx| cx.new(|_| UtilityWindowRoot)));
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
    cx.simulate_window_resize(window.into(), size(px(320.), px(240.)));
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
}

fn activate_any_window(window: AnyWindowHandle, cx: &mut TestAppContext) {
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
}

fn deactivate_any_window(window: AnyWindowHandle, cx: &mut TestAppContext) {
    VisualTestContext::from_window(window, cx).deactivate_window();
    cx.run_until_parked();
}

fn is_any_window_active(window: AnyWindowHandle, cx: &mut TestAppContext) -> bool {
    window
        .update(cx, |_, window, _| window.is_window_active())
        .unwrap()
}

#[gpui::test]
fn transient_cancel_failures_keep_obligation_until_success_and_check_generation(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let (backend, mail) = setup_memory(cx, "mail");
    backend.set_attention_app_wide(true);
    let window = open_shell_window(cx);
    deactivate_window(window, cx);

    let req1 = expect_requested(resolve(request_attention(&mail, window, cx), cx));
    assert!(backend.attention_active());
    backend.clear_operations();

    // First cancel triggered by activation fails transiently: obligation must be kept and retried.
    backend.fail_next_attention_cancel(DockTaskbarResult::Failed(DockTaskbarFailure::Connection));
    activate_window(window, cx);
    assert!(
        backend.attention_active(),
        "failed cancel must retain attention cleanup obligation"
    );
    assert_eq!(backend.operations(), vec![DockTaskbarOp::CancelAttention]);

    // Fail the first automatic retry as well so we prove repeated retention across transient errors.
    backend.fail_next_attention_cancel(DockTaskbarResult::Failed(DockTaskbarFailure::Connection));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert!(
        backend.attention_active(),
        "second transient cancel failure must still retain the cleanup obligation"
    );
    assert_eq!(
        backend.operations(),
        vec![
            DockTaskbarOp::CancelAttention,
            DockTaskbarOp::CancelAttention,
        ]
    );

    // Next automatic retry succeeds once the backend recovers.
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert!(
        !backend.attention_active(),
        "retained cleanup obligation must clear attention as soon as retry succeeds"
    );
    assert_eq!(
        backend.operations(),
        vec![
            DockTaskbarOp::CancelAttention,
            DockTaskbarOp::CancelAttention,
            DockTaskbarOp::CancelAttention,
        ]
    );

    // A new generation started afterwards must never be cleared by a stale cancel for req1.
    deactivate_window(window, cx);
    let req2 = expect_requested(resolve(request_attention(&mail, window, cx), cx));
    assert_ne!(req1, req2);
    assert!(backend.attention_active());
    backend.clear_operations();

    assert_eq!(
        resolve(cx.update(|cx| mail.cancel_dock_attention(req1, cx)), cx),
        DockTaskbarResult::Submitted
    );
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(
        backend.attention_active(),
        "generation-checked cancel from an earlier request must never clear a newer request"
    );
    assert!(backend.operations().is_empty());

    assert_eq!(
        resolve(cx.update(|cx| mail.cancel_dock_attention(req2, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert!(!backend.attention_active());
}

#[gpui::test]
fn activation_during_blocked_badge_and_queued_progress_ends_at_once_ahead_of_unstarted_writes(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let (backend, mail) = setup_memory(cx, "mail");
    let window = open_shell_window(cx);
    deactivate_window(window, cx);

    let req = expect_requested(resolve(request_attention(&mail, window, cx), cx));
    assert!(backend.attention_active());
    backend.clear_operations();

    // Block a badge write on the fake clock and queue progress writes behind it.
    let write_delay = DOCK_ATTENTION_TIMEOUT + Duration::from_secs(15);
    backend.set_delay(write_delay);
    let badge = cx.update(|cx| mail.set_dock_badge(5, cx));
    cx.run_until_parked();
    assert!(
        !badge.is_ready(),
        "badge write must stay blocked on the fake clock"
    );

    let p1 = cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Normal(25), cx));
    let p2 = cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Normal(75), cx));
    cx.run_until_parked();
    assert!(!p1.is_ready() && !p2.is_ready());

    // Activating the window ends attention at once, without waiting for the blocked badge or queued progress.
    activate_window(window, cx);
    assert!(
        !backend.attention_active(),
        "activation must end attention immediately even while a badge write is blocked"
    );
    assert!(
        !badge.is_ready() && !p1.is_ready() && !p2.is_ready(),
        "ending attention must not short-circuit pending badge/progress writes"
    );
    assert_eq!(
        backend.operations(),
        vec![DockTaskbarOp::CancelAttention],
        "the clear must run ahead of writes that have not started"
    );

    // Let the blocked badge and queued progress writes complete.
    for _ in 0..3 {
        cx.executor()
            .advance_clock(write_delay + Duration::from_millis(50));
        cx.run_until_parked();
    }
    assert_eq!(badge.now_or_never(), Some(DockTaskbarResult::Submitted));
    assert_eq!(p1.now_or_never(), Some(DockTaskbarResult::Submitted));
    assert_eq!(p2.now_or_never(), Some(DockTaskbarResult::Submitted));
    assert!(!backend.attention_active());

    let ops = backend.operations();
    let cancel_pos = ops
        .iter()
        .position(|op| *op == DockTaskbarOp::CancelAttention)
        .expect("expected CancelAttention op");
    let p1_pos = ops
        .iter()
        .position(|op| *op == DockTaskbarOp::SetProgress(TaskbarProgress::Normal(25)))
        .expect("expected first SetProgress op");
    let p2_pos = ops
        .iter()
        .position(|op| *op == DockTaskbarOp::SetProgress(TaskbarProgress::Normal(75)))
        .expect("expected second SetProgress op");
    assert!(
        cancel_pos < p1_pos && p1_pos < p2_pos,
        "CancelAttention must precede queued progress writes that had not started: {ops:?}"
    );
    assert_eq!(
        ops.iter()
            .filter(|op| **op == DockTaskbarOp::CancelAttention)
            .count(),
        1,
        "ending attention must not issue duplicate cancels: {ops:?}"
    );

    // Explicit cancel with the stale token after activation is a no-op.
    backend.clear_operations();
    assert_eq!(
        resolve(cx.update(|cx| mail.cancel_dock_attention(req, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert!(backend.operations().is_empty());
}

#[gpui::test]
fn time_limit_during_blocked_badge_and_queued_progress_ends_at_once_ahead_of_unstarted_writes(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let (backend, mail) = setup_memory(cx, "mail");
    let window = open_shell_window(cx);
    deactivate_window(window, cx);

    let req = expect_requested(resolve(request_attention(&mail, window, cx), cx));
    assert!(backend.attention_active());
    backend.clear_operations();

    // A 30-second blocked badge write (longer than DOCK_ATTENTION_TIMEOUT) with queued progress writes.
    let write_delay = DOCK_ATTENTION_TIMEOUT + Duration::from_secs(15);
    backend.set_delay(write_delay);
    let badge = cx.update(|cx| mail.set_dock_badge(5, cx));
    cx.run_until_parked();
    let p1 = cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Normal(25), cx));
    let p2 = cx.update(|cx| mail.set_taskbar_progress(TaskbarProgress::Normal(75), cx));
    cx.run_until_parked();

    // Just before DOCK_ATTENTION_TIMEOUT, attention is still active and writes are still pending.
    let before_limit = DOCK_ATTENTION_TIMEOUT.saturating_sub(Duration::from_millis(50));
    cx.executor().advance_clock(before_limit);
    cx.run_until_parked();
    assert!(backend.attention_active());
    assert!(!badge.is_ready() && !p1.is_ready() && !p2.is_ready());
    assert!(backend.operations().is_empty());

    // Passing DOCK_ATTENTION_TIMEOUT ends the request at once, well before the 30s badge delay finishes.
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    assert!(
        !backend.attention_active(),
        "time limit must end attention at once even while a badge write is blocked past the deadline"
    );
    assert!(!badge.is_ready() && !p1.is_ready() && !p2.is_ready());
    assert_eq!(
        backend.operations(),
        vec![DockTaskbarOp::CancelAttention],
        "time-limit clear must go ahead of queued writes that have not started"
    );

    // Drain the remaining badge delay and queued progress writes.
    for _ in 0..3 {
        cx.executor()
            .advance_clock(write_delay + Duration::from_millis(50));
        cx.run_until_parked();
    }
    assert_eq!(badge.now_or_never(), Some(DockTaskbarResult::Submitted));
    assert_eq!(p1.now_or_never(), Some(DockTaskbarResult::Submitted));
    assert_eq!(p2.now_or_never(), Some(DockTaskbarResult::Submitted));
    assert!(!backend.attention_active());

    let ops = backend.operations();
    let cancel_pos = ops
        .iter()
        .position(|op| *op == DockTaskbarOp::CancelAttention)
        .expect("expected CancelAttention op");
    let p1_pos = ops
        .iter()
        .position(|op| *op == DockTaskbarOp::SetProgress(TaskbarProgress::Normal(25)))
        .expect("expected first SetProgress op");
    let p2_pos = ops
        .iter()
        .position(|op| *op == DockTaskbarOp::SetProgress(TaskbarProgress::Normal(75)))
        .expect("expected second SetProgress op");
    assert!(
        cancel_pos < p1_pos && p1_pos < p2_pos,
        "CancelAttention must run ahead of queued progress writes: {ops:?}"
    );

    backend.clear_operations();
    assert_eq!(
        resolve(cx.update(|cx| mail.cancel_dock_attention(req, cx)), cx),
        DockTaskbarResult::Submitted
    );
    assert!(backend.operations().is_empty());
}

#[gpui::test]
fn application_wide_attention_ends_when_any_window_activates_including_later_shell_and_other_root(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let (backend, mail) = setup_memory(cx, "mail");
    backend.set_attention_app_wide(true);

    // 1. Two existing Shell windows: activating the other window ends app-wide attention.
    let w1 = open_shell_window(cx);
    let w2 = open_shell_window(cx);
    deactivate_window(w1, cx);
    deactivate_window(w2, cx);

    let _req1 = expect_requested(resolve(request_attention(&mail, w1, cx), cx));
    assert!(backend.attention_active());
    backend.clear_operations();

    activate_window(w2, cx);
    assert!(
        !backend.attention_active(),
        "activating another existing window must end application-wide attention"
    );
    assert_eq!(backend.operations(), vec![DockTaskbarOp::CancelAttention]);

    // 2. A second Shell window opened AFTER the request: activating it ends app-wide attention.
    deactivate_window(w2, cx);
    let _req2 = expect_requested(resolve(request_attention(&mail, w1, cx), cx));
    assert!(backend.attention_active());
    backend.clear_operations();

    let w3 = open_shell_window_with_focus(cx, false);
    deactivate_window(w3, cx);
    assert!(
        backend.attention_active(),
        "opening an inactive Shell window must not end attention before activation"
    );

    activate_window(w3, cx);
    assert!(
        !backend.attention_active(),
        "activating a Shell window opened after the request must end application-wide attention"
    );
    assert_eq!(backend.operations(), vec![DockTaskbarOp::CancelAttention]);

    // 3. A window with a DIFFERENT GPUI root opened AFTER the request: activating it ends app-wide attention.
    deactivate_window(w3, cx);
    let _req3 = expect_requested(resolve(request_attention(&mail, w1, cx), cx));
    assert!(backend.attention_active());
    backend.clear_operations();

    let util = open_utility_window(cx, false);
    deactivate_any_window(util.into(), cx);
    assert!(!is_any_window_active(util.into(), cx));
    cx.executor().advance_clock(Duration::from_millis(20));
    cx.run_until_parked();
    assert!(
        backend.attention_active(),
        "an inactive utility window with a different GPUI root must not end attention"
    );

    activate_any_window(util.into(), cx);
    assert!(is_any_window_active(util.into(), cx));
    assert!(
        !backend.attention_active(),
        "activating a later window with a different GPUI root must end application-wide attention"
    );
    assert_eq!(backend.operations(), vec![DockTaskbarOp::CancelAttention]);

    // 4. A window with a DIFFERENT GPUI root opened and immediately activated after the request.
    deactivate_any_window(util.into(), cx);
    let _req4 = expect_requested(resolve(request_attention(&mail, w1, cx), cx));
    assert!(backend.attention_active());
    backend.clear_operations();

    let util_immediate = open_utility_window(cx, true);
    activate_any_window(util_immediate.into(), cx);
    // Allow one frame tick (far below DOCK_ATTENTION_TIMEOUT) for untyped GPUI root discovery.
    cx.executor().advance_clock(Duration::from_millis(20));
    cx.run_until_parked();
    assert!(
        !backend.attention_active(),
        "immediately activating a newly opened non-Shell GPUI root must end application-wide attention"
    );
    assert_eq!(backend.operations(), vec![DockTaskbarOp::CancelAttention]);

    // 5. While the different-root window is active, requesting app-wide attention on inactive w1 is AlreadyActive.
    assert!(is_any_window_active(util_immediate.into(), cx));
    assert!(!is_window_active(w1, cx));
    backend.clear_operations();
    assert_eq!(
        resolve(request_attention(&mail, w1, cx), cx),
        DockAttentionResult::AlreadyActive,
        "application-wide request while any app window is active must return AlreadyActive"
    );
    assert!(backend.operations().is_empty());
}

#[gpui::test]
fn window_scoped_attention_ignores_other_windows_including_later_shell_and_other_root(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let (backend, mail) = setup_memory(cx, "mail");
    backend.set_attention_app_wide(false);

    let w1 = open_shell_window(cx);
    let w2 = open_shell_window(cx);
    deactivate_window(w1, cx);
    deactivate_window(w2, cx);

    let _req = expect_requested(resolve(request_attention(&mail, w1, cx), cx));
    assert!(backend.attention_active());
    backend.clear_operations();

    // 1. Activating an existing sibling Shell window must NOT end window-scoped attention on w1.
    activate_window(w2, cx);
    assert!(is_window_active(w2, cx));
    assert!(!is_window_active(w1, cx));
    assert!(
        backend.attention_active(),
        "activating a different existing window must not end window-scoped attention"
    );
    assert!(backend.operations().is_empty());

    // 2. Opening and activating a new Shell window after the request must NOT end w1's attention.
    let w3 = open_shell_window_with_focus(cx, true);
    activate_window(w3, cx);
    assert!(is_window_active(w3, cx));
    assert!(
        backend.attention_active(),
        "activating a later Shell window must not end window-scoped attention on w1"
    );
    assert!(backend.operations().is_empty());

    // 3. Opening and activating a window with a different GPUI root must NOT end w1's attention.
    let util = open_utility_window(cx, true);
    activate_any_window(util.into(), cx);
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    assert!(is_any_window_active(util.into(), cx));
    assert!(
        backend.attention_active(),
        "activating a later window with a different GPUI root must not end window-scoped attention"
    );
    assert!(backend.operations().is_empty());

    // 4. Activating the target window w1 itself ends window-scoped attention.
    activate_window(w1, cx);
    assert!(is_window_active(w1, cx));
    assert!(
        !backend.attention_active(),
        "activating the requested window itself must end window-scoped attention"
    );
    assert_eq!(backend.operations(), vec![DockTaskbarOp::CancelAttention]);
}
