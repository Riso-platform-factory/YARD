//! Lifetime integration tests for `websocket` (#69) part D through `yard_shell`:
//! - Window-owned and application-owned WebSocket and SSE streams through `ext.http_client(cx)`
//!   and `ext.http_client_for_window(window, cx)`:
//!   - closing window A ends only A's connections (`result = cancelled`); window B's and the
//!     application's live on;
//!   - opening on a closed window's handle fails immediately with `Cancelled`;
//!   - committed quit ends every active connection and every SSE stream waiting to reconnect
//!     within GPUI's shutdown budget (`gpui::SHUTDOWN_TIMEOUT`);
//!   - standing connections do not hold quit and are not background jobs;
//!   - a finite background job using WebSocket / SSE ends them when cancelled (both active and
//!     while waiting to reconnect);
//!   - a `network.proxy` settings change applies to the next open and not to open connections.
//!
//! Assumed owner API seam (deliberately minimal):
//! - Explicit installation: `yard_shell::install_http_streams(cx)` (installed by application startup
//!   and test setup after `yard_shell::set_http_client`; without it `http_client_for_window`
//!   installs nothing and returns an unavailable client whose opens fail with `Unavailable`).
//! - Application-owned streams: `ext.http_client(cx)` (existing production method; `install_http_streams`
//!   wires `cx.on_app_quit` to cancel all live streams and await teardown within
//!   `gpui::SHUTDOWN_TIMEOUT`).
//! - Window-owned streams: `ext.http_client_for_window(window: &Window, cx: &mut App) -> HttpClient`
//!   (method on `Extension` in `yard_shell`, returning an `HttpClient` sharing the app's
//!   transport and `caller`, scoped to `window`'s lifetime so `cx.on_window_closed` cancels its
//!   streams with `result = cancelled` and `cx.on_app_quit` cancels them on committed quit).

#[path = "support/retry_time.rs"]
mod retry_time;
#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;

use futures::{
    FutureExt as _,
    channel::oneshot,
    future::{Either, select},
};
use gpui::{AnyWindowHandle, TestAppContext, WindowHandle};
use std::{
    cell::Cell,
    fs,
    future::Future,
    path::Path,
    rc::Rc,
    sync::Arc,
    task::{Context, Waker},
    time::{Duration, Instant},
};
use support::{
    CountingRefusingProxy, RecordingClock, SilentAcceptServer, SsePushServer,
    SseReconnectWaitServer, WAIT, WsEchoServer, with_timeout,
};
use yard_shell::{
    CloseDecision, CloseIntent, Extension, JobResult, JobSpec, JobState, Quit, Shell,
    background_jobs_snapshot, install_background_jobs_status,
    yard_http::{
        EventStreamError, EventStreamOptions, HttpClient, NetworkSettings, WebSocketError,
        WebSocketMessage, WebSocketOptions,
    },
};

fn setup_shell_with_install(cx: &TestAppContext, name: &str, install_streams: bool) -> Extension {
    cx.update(|app| {
        yard_settings::init(app);
        yard_i18n::init(app);
        yard_i18n::set_system_locale_for_tests(app, Some("en"));
        yard_ui::init(app);
        yard_shell::bind_default_keys(app);
        yard_shell::handle_quit(app);
        install_background_jobs_status(app);
        let shared = HttpClient::new("WsLifetimeTest/1.0", &NetworkSettings::default()).unwrap();
        yard_shell::set_http_client(app, shared);
        if install_streams {
            yard_shell::install_http_streams(app);
        }
        Extension::new(app, name).unwrap()
    })
}

fn setup_shell(cx: &TestAppContext, name: &str) -> Extension {
    setup_shell_with_install(cx, name, true)
}

fn open_window(cx: &TestAppContext) -> WindowHandle<Shell> {
    let window = {
        let __yard_open =
            cx.update(|app| app.open_window(Default::default(), yard_shell::new_shell));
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
    cx.run_until_parked();
    window
}

fn close_window(cx: &mut TestAppContext, window: WindowHandle<Shell>) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
}

fn write_proxy_settings(path: &Path, proxy_json: &str) {
    fs::write(path, format!(r#"{{"network": {{"proxy": {proxy_json}}}}}"#)).unwrap();
}

#[gpui::test]
async fn window_close_ends_only_that_windows_connections_while_peer_window_and_app_live_on(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();

    let ws_server = WsEchoServer::start();
    let sse_server = SsePushServer::start();

    let mut app = cx.new_app();
    let ext = setup_shell(&app, "ws-owner");
    let win_a = open_window(&app);
    let win_b = open_window(&app);

    let http_a = win_a
        .update(&mut app, |_, window, cx| {
            ext.http_client_for_window(window, cx)
        })
        .unwrap();
    let http_b = win_b
        .update(&mut app, |_, window, cx| {
            ext.http_client_for_window(window, cx)
        })
        .unwrap();
    let http_app = app.read(|cx| ext.http_client(cx));

    // Open a WebSocket and an SSE stream for window A, window B, and the application.
    // All six handles stay in scope (never dropped by the caller) across window closure.
    let mut ws_a = with_timeout(
        http_a.connect_websocket(
            WebSocketOptions::new(ws_server.ws_url("/win-a")).loopback(ws_server.cap()),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .expect("window A WebSocket opens");
    let mut rx_a = ws_a.take_receiver().unwrap();

    let mut ws_b = with_timeout(
        http_b.connect_websocket(
            WebSocketOptions::new(ws_server.ws_url("/win-b")).loopback(ws_server.cap()),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .expect("window B WebSocket opens");
    let mut rx_b = ws_b.take_receiver().unwrap();

    let mut ws_app = with_timeout(
        http_app.connect_websocket(
            WebSocketOptions::new(ws_server.ws_url("/app")).loopback(ws_server.cap()),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .expect("app WebSocket opens");
    let mut rx_app = ws_app.take_receiver().unwrap();

    let mut sse_a = with_timeout(
        http_a.open_event_stream(
            EventStreamOptions::new(sse_server.http_url("/win-a")).loopback(sse_server.cap()),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .expect("window A SSE opens");

    let mut sse_b = with_timeout(
        http_b.open_event_stream(
            EventStreamOptions::new(sse_server.http_url("/win-b")).loopback(sse_server.cap()),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .expect("window B SSE opens");

    let mut sse_app = with_timeout(
        http_app.open_event_stream(
            EventStreamOptions::new(sse_server.http_url("/app")).loopback(sse_server.cap()),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .expect("app SSE opens");

    // Verify all 6 connections exchange real data before closing window A.
    for (ws, rx, label) in [
        (&ws_a, &mut rx_a, "ping-a"),
        (&ws_b, &mut rx_b, "ping-b"),
        (&ws_app, &mut rx_app, "ping-app"),
    ] {
        with_timeout(ws.send_text(label), WAIT)
            .await
            .unwrap()
            .unwrap();
        let reply = with_timeout(rx.recv(), WAIT)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(reply, WebSocketMessage::Text(label.to_owned()));
    }

    assert!(
        sse_server.wait_active(3, WAIT),
        "expected 3 active SSE connections before broadcast, got {}",
        sse_server.active()
    );
    sse_server.broadcast(b"data: round-1\n\n");
    for sse in [&mut sse_a, &mut sse_b, &mut sse_app] {
        let ev = with_timeout(sse.next(), WAIT)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(ev.data, "round-1");
    }
    assert_eq!(ws_server.active(), 3);
    assert_eq!(sse_server.active(), 3);

    // Close window A while keeping `ws_a` and `sse_a` alive in local variables.
    close_window(&mut app, win_a);

    assert!(
        ws_server.wait_closed(1, WAIT),
        "closing window A must close its WebSocket on the wire"
    );
    assert!(
        sse_server.wait_closed(1, WAIT),
        "closing window A must close its SSE stream on the wire"
    );
    assert_eq!(
        with_timeout(rx_a.recv(), WAIT).await.unwrap(),
        None,
        "window A WebSocket receiver must end cleanly when window A closes"
    );
    assert!(
        matches!(
            with_timeout(ws_a.send_text("after-close"), WAIT)
                .await
                .unwrap(),
            Err(WebSocketError::Closed | WebSocketError::Cancelled)
        ),
        "sending on window A's WebSocket after window A closes must fail"
    );
    assert_eq!(
        with_timeout(sse_a.next(), WAIT).await.unwrap(),
        None,
        "window A SSE stream must end cleanly when window A closes"
    );

    // Subsequent opens on window A's closed-window client must fail immediately without dialing.
    let ws_accepted_before = ws_server.accepted();
    let sse_accepted_before = sse_server.accepted();
    let reopened_ws = with_timeout(
        http_a.connect_websocket(
            WebSocketOptions::new(ws_server.ws_url("/win-a-late")).loopback(ws_server.cap()),
        ),
        WAIT,
    )
    .await
    .unwrap();
    assert_eq!(reopened_ws.err(), Some(WebSocketError::Cancelled));
    let reopened_sse = with_timeout(
        http_a.open_event_stream(
            EventStreamOptions::new(sse_server.http_url("/win-a-late")).loopback(sse_server.cap()),
        ),
        WAIT,
    )
    .await
    .unwrap();
    assert_eq!(reopened_sse.err(), Some(EventStreamError::Cancelled));
    assert_eq!(ws_server.accepted(), ws_accepted_before);
    assert_eq!(sse_server.accepted(), sse_accepted_before);

    // Window B's and the application's connections must still be alive and working.
    assert_eq!(ws_server.active(), 2);
    assert_eq!(sse_server.active(), 2);
    for (ws, rx, label) in [
        (&ws_b, &mut rx_b, "after-a-b"),
        (&ws_app, &mut rx_app, "after-a-app"),
    ] {
        with_timeout(ws.send_text(label), WAIT)
            .await
            .unwrap()
            .unwrap();
        let reply = with_timeout(rx.recv(), WAIT)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(reply, WebSocketMessage::Text(label.to_owned()));
    }
    sse_server.broadcast(b"data: round-2\n\n");
    for sse in [&mut sse_b, &mut sse_app] {
        let ev = with_timeout(sse.next(), WAIT)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(ev.data, "round-2");
    }

    // Closing window B ends B's connections while the application's live on.
    close_window(&mut app, win_b);
    assert!(ws_server.wait_closed(2, WAIT));
    assert!(sse_server.wait_closed(2, WAIT));
    assert_eq!(with_timeout(rx_b.recv(), WAIT).await.unwrap(), None);
    assert_eq!(with_timeout(sse_b.next(), WAIT).await.unwrap(), None);
    assert_eq!(ws_server.active(), 1);
    assert_eq!(sse_server.active(), 1);

    with_timeout(ws_app.send_text("app-still-alive"), WAIT)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        with_timeout(rx_app.recv(), WAIT)
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        WebSocketMessage::Text("app-still-alive".to_owned())
    );
    sse_server.broadcast(b"data: round-3\n\n");
    assert_eq!(
        with_timeout(sse_app.next(), WAIT)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .data,
        "round-3"
    );

    app.quit();
    app.run_until_parked();
    assert!(ws_server.wait_closed(3, WAIT));
    assert!(sse_server.wait_closed(3, WAIT));
}

#[gpui::test]
async fn committed_quit_ends_active_connections_and_waiting_sse_within_shutdown_time(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let mut retries = retry_time::RetryBudget::standard();
    loop {
        let ws_server = WsEchoServer::start();
        let sse_server = SsePushServer::start();
        let reconnect_server = SseReconnectWaitServer::start("wait-1", "before-quit");

        let mut app = cx.new_app();
        let ext = setup_shell(&app, "ws-quit");
        let win_a = open_window(&app);
        let win_b = open_window(&app);

        let http_a = win_a
            .update(&mut app, |_, window, cx| {
                ext.http_client_for_window(window, cx)
            })
            .unwrap();
        let http_b = win_b
            .update(&mut app, |_, window, cx| {
                ext.http_client_for_window(window, cx)
            })
            .unwrap();
        let http_app = app.read(|cx| ext.http_client(cx));

        // Active connections on window A and the application.
        let mut ws_a = with_timeout(
            http_a.connect_websocket(
                WebSocketOptions::new(ws_server.ws_url("/active-a")).loopback(ws_server.cap()),
            ),
            WAIT,
        )
        .await
        .unwrap()
        .unwrap();
        let mut rx_a = ws_a.take_receiver().unwrap();

        let mut ws_app = with_timeout(
            http_app.connect_websocket(
                WebSocketOptions::new(ws_server.ws_url("/active-app")).loopback(ws_server.cap()),
            ),
            WAIT,
        )
        .await
        .unwrap()
        .unwrap();
        let mut rx_app = ws_app.take_receiver().unwrap();

        let mut sse_a = with_timeout(
            http_a.open_event_stream(
                EventStreamOptions::new(sse_server.http_url("/active-a"))
                    .loopback(sse_server.cap()),
            ),
            WAIT,
        )
        .await
        .unwrap()
        .unwrap();

        let mut sse_app = with_timeout(
            http_app.open_event_stream(
                EventStreamOptions::new(sse_server.http_url("/active-app"))
                    .loopback(sse_server.cap()),
            ),
            WAIT,
        )
        .await
        .unwrap()
        .unwrap();

        // Two SSE streams parked in a 60 s reconnect wait (one window-owned, one app-owned),
        // each gated on its clock proving the 60 s reconnect timer is actually armed before quit.
        let clock_b = RecordingClock::tracking_at_least(Duration::from_secs(30));
        let clock_app = RecordingClock::tracking_at_least(Duration::from_secs(30));

        let mut sse_waiting_b = with_timeout(
            http_b.open_event_stream(
                EventStreamOptions::new(reconnect_server.http_url("/wait-b"))
                    .loopback(reconnect_server.cap())
                    .reconnect(true)
                    .idle_timeout(None)
                    .with_open_timeout_for_test(Duration::from_secs(5))
                    .with_clock_for_test(Arc::new(clock_b.clone())),
            ),
            WAIT,
        )
        .await
        .unwrap()
        .unwrap();

        let mut sse_waiting_app = with_timeout(
            http_app.open_event_stream(
                EventStreamOptions::new(reconnect_server.http_url("/wait-app"))
                    .loopback(reconnect_server.cap())
                    .reconnect(true)
                    .idle_timeout(None)
                    .with_open_timeout_for_test(Duration::from_secs(5))
                    .with_clock_for_test(Arc::new(clock_app.clone())),
            ),
            WAIT,
        )
        .await
        .unwrap()
        .unwrap();

        assert_eq!(
            with_timeout(sse_waiting_b.next(), WAIT)
                .await
                .unwrap()
                .unwrap()
                .unwrap()
                .data,
            "before-quit"
        );
        assert_eq!(
            with_timeout(sse_waiting_app.next(), WAIT)
                .await
                .unwrap()
                .unwrap()
                .unwrap()
                .data,
            "before-quit"
        );
        assert!(
            clock_b.wait_armed(1, WAIT),
            "window-owned SSE must arm its 60 s reconnect timer before quit"
        );
        assert!(
            clock_app.wait_armed(1, WAIT),
            "app-owned SSE must arm its 60 s reconnect timer before quit"
        );
        assert_eq!(reconnect_server.hits(), 2);
        assert!(
            ws_server.wait_active(2, WAIT),
            "expected 2 active WebSocket connections before quit, got {}",
            ws_server.active()
        );
        assert!(
            sse_server.wait_active(2, WAIT),
            "expected 2 active SSE connections before quit, got {}",
            sse_server.active()
        );

        // Commit quit while all 6 handles are still held in local variables.
        let started = Instant::now();
        app.quit();
        let quit_finished = Instant::now();
        let elapsed = quit_finished.duration_since(started);

        // Every driver must have already finished by the time `app.quit()` returned (no post-quit wait):
        // all 6 stream receivers must be immediately ready with `None`, and both reconnect timer
        // futures must already have been dropped before the shutdown deadline.
        assert_eq!(
            rx_a.recv().now_or_never(),
            Some(None),
            "window A WebSocket driver must finish before app.quit() returns"
        );
        assert_eq!(
            rx_app.recv().now_or_never(),
            Some(None),
            "app WebSocket driver must finish before app.quit() returns"
        );
        assert_eq!(
            sse_a.next().now_or_never(),
            Some(None),
            "window A SSE driver must finish before app.quit() returns"
        );
        assert_eq!(
            sse_app.next().now_or_never(),
            Some(None),
            "app SSE driver must finish before app.quit() returns"
        );
        assert_eq!(
            sse_waiting_b.next().now_or_never(),
            Some(None),
            "window-owned waiting SSE driver must finish before app.quit() returns"
        );
        assert_eq!(
            sse_waiting_app.next().now_or_never(),
            Some(None),
            "app-owned waiting SSE driver must finish before app.quit() returns"
        );
        assert_eq!(
            clock_b.dropped_count(),
            1,
            "window-owned SSE reconnect timer must be dropped during quit"
        );
        assert_eq!(
            clock_app.dropped_count(),
            1,
            "app-owned SSE reconnect timer must be dropped during quit"
        );
        let mut timer_over_budget = None;
        for (label, dropped_at) in [
            ("window-owned", clock_b.last_dropped_at()),
            ("app-owned", clock_app.last_dropped_at()),
        ] {
            let dropped_at = dropped_at.expect("reconnect timer drop timestamp");
            assert!(
                dropped_at <= quit_finished,
                "{label} SSE reconnect timer must drop before app.quit() returns"
            );
            let drop_elapsed = dropped_at.saturating_duration_since(started);
            if drop_elapsed > gpui::SHUTDOWN_TIMEOUT {
                timer_over_budget = Some((label, drop_elapsed));
            }
        }
        assert!(
            ws_server.wait_closed(2, Duration::from_millis(100)),
            "committed quit must close all active WebSockets on the wire"
        );
        assert!(
            sse_server.wait_closed(2, Duration::from_millis(100)),
            "committed quit must close all active SSE streams on the wire"
        );
        assert_eq!(
            reconnect_server.hits(),
            2,
            "cancelled waiting SSE streams must not attempt another reconnect"
        );

        // Keep handles alive until after assertions so cancellation is proved to come from quit, not Drop.
        drop((ws_a, ws_app, sse_a, sse_app, sse_waiting_b, sse_waiting_app));

        if elapsed <= gpui::SHUTDOWN_TIMEOUT && timer_over_budget.is_none() {
            return;
        }
        if let Some((label, drop_elapsed)) = timer_over_budget {
            retries.fail_or_retry(format_args!(
                "{label} SSE reconnect timer dropped after {drop_elapsed:?}, exceeding {:?} (quit took {elapsed:?})",
                gpui::SHUTDOWN_TIMEOUT
            ));
        } else {
            retries.fail_or_retry(format_args!(
                "committed quit must finish every driver within GPUI's shutdown deadline ({:?}), took {elapsed:?}",
                gpui::SHUTDOWN_TIMEOUT
            ));
        }
    }
}

#[gpui::test]
async fn standing_connections_do_not_hold_quit_and_are_not_background_jobs(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();

    let ws_server = WsEchoServer::start();
    let sse_server = SsePushServer::start();

    let mut app = cx.new_app();
    let ext = setup_shell(&app, "ws-standing");
    let window = open_window(&app);

    let http_win = window
        .update(&mut app, |_, window, cx| {
            ext.http_client_for_window(window, cx)
        })
        .unwrap();
    let http_app = app.read(|cx| ext.http_client(cx));

    let mut ws_win = with_timeout(
        http_win.connect_websocket(
            WebSocketOptions::new(ws_server.ws_url("/standing-win")).loopback(ws_server.cap()),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .unwrap();
    let mut rx_win = ws_win.take_receiver().unwrap();

    let mut ws_app = with_timeout(
        http_app.connect_websocket(
            WebSocketOptions::new(ws_server.ws_url("/standing-app")).loopback(ws_server.cap()),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .unwrap();
    let mut rx_app = ws_app.take_receiver().unwrap();

    let mut sse_win = with_timeout(
        http_win.open_event_stream(
            EventStreamOptions::new(sse_server.http_url("/standing-win"))
                .loopback(sse_server.cap()),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .unwrap();

    let mut sse_app = with_timeout(
        http_app.open_event_stream(
            EventStreamOptions::new(sse_server.http_url("/standing-app"))
                .loopback(sse_server.cap()),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .unwrap();

    // Standing connections are not background jobs.
    assert!(
        app.read(background_jobs_snapshot).is_empty(),
        "standing WebSocket/SSE connections must not register as background jobs"
    );

    // An uncommitted (cancelled) quit must leave all standing connections alive.
    let allow_quit = Rc::new(Cell::new(false));
    {
        let allow_quit = allow_quit.clone();
        app.update(|cx| {
            ext.on_close_request(cx, move |intent, _, _| {
                if intent == CloseIntent::Quit && !allow_quit.get() {
                    CloseDecision::Cancel
                } else {
                    CloseDecision::Allow
                }
            });
        });
    }
    app.update(|cx| yard_shell::dispatch_action(cx, &Quit));
    app.run_until_parked();
    assert!(!app.has_pending_prompt());
    assert!(
        ws_server.wait_active(2, WAIT),
        "expected 2 active WebSocket connections after cancelled quit, got {}",
        ws_server.active()
    );
    assert!(
        sse_server.wait_active(2, WAIT),
        "expected 2 active SSE connections after cancelled quit, got {}",
        sse_server.active()
    );
    with_timeout(ws_app.send_text("still-here"), WAIT)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        with_timeout(rx_app.recv(), WAIT)
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        WebSocketMessage::Text("still-here".to_owned())
    );

    // Allowing the close guard lets quit proceed immediately without any background-job prompt.
    allow_quit.set(true);
    app.update(|cx| yard_shell::dispatch_action(cx, &Quit));
    app.run_until_parked();
    assert!(
        !app.has_pending_prompt(),
        "standing connections must not trigger a quit prompt"
    );
    assert!(app.read(background_jobs_snapshot).is_empty());

    // Now commit shutdown and verify teardown.
    app.quit();
    assert!(ws_server.wait_closed(2, WAIT));
    assert!(sse_server.wait_closed(2, WAIT));
    assert_eq!(with_timeout(rx_win.recv(), WAIT).await.unwrap(), None);
    assert_eq!(with_timeout(sse_win.next(), WAIT).await.unwrap(), None);
    assert_eq!(with_timeout(sse_app.next(), WAIT).await.unwrap(), None);
    drop((ws_win, ws_app));
}

#[gpui::test]
async fn background_job_using_streams_ends_them_when_cancelled(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    let ws_server = WsEchoServer::start();
    let sse_server = SsePushServer::start();
    let reconnect_server = SseReconnectWaitServer::start("job-wait-1", "job-before-wait");

    let app = cx.new_app();
    let ext = setup_shell(&app, "ws-job");
    let http = app.read(|cx| ext.http_client(cx));

    // 1. Finite background job holding an active WebSocket and an active SSE stream.
    let (ready_tx, ready_rx) = oneshot::channel();
    let ws_url = ws_server.ws_url("/job-active");
    let ws_cap = ws_server.cap();
    let sse_url = sse_server.http_url("/job-active");
    let sse_cap = sse_server.cap();
    let http_for_job = http.clone();
    let job = app.update(|cx| {
        ext.start_job(
            cx,
            JobSpec::new("ws-sync", "Sync over streams"),
            move |job| async move {
                let mut ws = http_for_job
                    .connect_websocket(WebSocketOptions::new(ws_url).loopback(ws_cap))
                    .await
                    .expect("job WS opens");
                let mut rx = ws.take_receiver().unwrap();
                let mut sse = http_for_job
                    .open_event_stream(EventStreamOptions::new(sse_url).loopback(sse_cap))
                    .await
                    .expect("job SSE opens");
                ws.send_text("job-hello").await.expect("job send");
                assert_eq!(
                    rx.recv().await.unwrap().unwrap(),
                    WebSocketMessage::Text("job-hello".to_owned())
                );
                let _ = ready_tx.send(());
                let token = job.cancellation_token();
                let was_cancelled = matches!(
                    select(
                        std::pin::pin!(token.cancelled()),
                        std::pin::pin!(sse.next())
                    )
                    .await,
                    Either::Left(_)
                );
                if was_cancelled {
                    // Dropping `ws` and `sse` ends both connections immediately.
                    drop((ws, rx, sse));
                    JobResult::Cancelled
                } else {
                    JobResult::Ok(())
                }
            },
        )
        .unwrap()
    });

    with_timeout(ready_rx, WAIT).await.unwrap().unwrap();
    assert!(
        ws_server.wait_active(1, WAIT),
        "expected 1 active WebSocket connection before cancel, got {}",
        ws_server.active()
    );
    assert!(
        sse_server.wait_active(1, WAIT),
        "expected 1 active SSE connection before cancel, got {}",
        sse_server.active()
    );
    assert!(
        app.read(background_jobs_snapshot)
            .iter()
            .any(|row| row.id == job.id() && row.state == JobState::Running)
    );

    job.cancel();
    let outcome = with_timeout(job.result(), WAIT).await.unwrap();
    assert!(matches!(outcome, JobResult::Cancelled));
    assert!(
        ws_server.wait_closed(1, WAIT),
        "cancelling the background job must close its WebSocket"
    );
    assert!(
        sse_server.wait_closed(1, WAIT),
        "cancelling the background job must close its SSE stream"
    );

    // 2. Finite background job holding an SSE stream parked in a 60 s reconnect wait.
    let (wait_ready_tx, wait_ready_rx) = oneshot::channel();
    let wait_url = reconnect_server.http_url("/job-wait");
    let wait_cap = reconnect_server.cap();
    let wait_job = app.update(|cx| {
        ext.start_job(
            cx,
            JobSpec::new("sse-wait-sync", "Reconnect sync"),
            move |job| async move {
                let mut sse = http
                    .open_event_stream(
                        EventStreamOptions::new(wait_url)
                            .loopback(wait_cap)
                            .reconnect(true),
                    )
                    .await
                    .expect("job reconnecting SSE opens");
                let first = sse.next().await.unwrap().unwrap();
                assert_eq!(first.data, "job-before-wait");
                let _ = wait_ready_tx.send(());
                let token = job.cancellation_token();
                let was_cancelled = matches!(
                    select(
                        std::pin::pin!(token.cancelled()),
                        std::pin::pin!(sse.next())
                    )
                    .await,
                    Either::Left(_)
                );
                if was_cancelled {
                    drop(sse);
                    JobResult::Cancelled
                } else {
                    JobResult::Ok(())
                }
            },
        )
        .unwrap()
    });

    with_timeout(wait_ready_rx, WAIT).await.unwrap().unwrap();
    assert_eq!(reconnect_server.hits(), 1);

    let cancel_started = Instant::now();
    wait_job.cancel();
    let wait_outcome = with_timeout(wait_job.result(), Duration::from_secs(30))
        .await
        .unwrap();
    assert!(matches!(wait_outcome, JobResult::Cancelled));
    assert!(
        cancel_started.elapsed() < Duration::from_secs(30),
        "cancelling a job with a waiting SSE must not wait for the 60 s retry timer"
    );
    assert_eq!(reconnect_server.hits(), 1);

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn proxy_settings_change_applies_to_next_open_and_not_to_open_connections(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();

    let ws_server = WsEchoServer::start();
    let sse_server = SsePushServer::start();
    let proxy_a = CountingRefusingProxy::start();
    let proxy_b = CountingRefusingProxy::start();

    let dir = tempfile::tempdir().unwrap();
    let settings_path = dir.path().join("settings.json");
    write_proxy_settings(&settings_path, &format!(r#""{}""#, proxy_a.url()));

    let mut app = cx.new_app();
    let settings_for_load = settings_path.clone();
    let (ext, _sub) = app.update(move |cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_for_load);
        yard_settings::register::<NetworkSettings>(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        let shared = HttpClient::new(
            "WsProxySettingsTest/1.0",
            yard_settings::get::<NetworkSettings>(cx),
        )
        .unwrap();
        yard_shell::set_http_client(cx, shared.clone());
        yard_shell::install_http_streams(cx);
        let sub = yard_settings::observe::<NetworkSettings>(cx, move |cx| {
            shared.reconfigure(yard_settings::get::<NetworkSettings>(cx));
        });
        yard_settings::watch(cx);
        (Extension::new(cx, "ws-proxy").unwrap(), sub)
    });
    let window = open_window(&app);

    let http_app = app.read(|cx| ext.http_client(cx));
    let http_win = window
        .update(&mut app, |_, window, cx| {
            ext.http_client_for_window(window, cx)
        })
        .unwrap();

    // Open a standing WebSocket and SSE stream before changing proxy settings.
    let mut ws_open = with_timeout(
        http_app.connect_websocket(
            WebSocketOptions::new(ws_server.ws_url("/keep-open")).loopback(ws_server.cap()),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .unwrap();
    let mut rx_open = ws_open.take_receiver().unwrap();
    let mut sse_open = with_timeout(
        http_win.open_event_stream(
            EventStreamOptions::new(sse_server.http_url("/keep-open")).loopback(sse_server.cap()),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .unwrap();

    with_timeout(ws_open.send_text("before-reload"), WAIT)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        with_timeout(rx_open.recv(), WAIT)
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        WebSocketMessage::Text("before-reload".to_owned())
    );
    assert!(
        sse_server.wait_active(1, WAIT),
        "expected 1 active SSE connection before broadcast, got {}",
        sse_server.active()
    );
    sse_server.broadcast(b"data: before-reload\n\n");
    assert_eq!(
        with_timeout(sse_open.next(), WAIT)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .data,
        "before-reload"
    );

    // Before reload: non-loopback opens route through proxy A.
    let ws_err_a = with_timeout(
        http_app.connect_websocket(WebSocketOptions::new(ws_server.wss_url("/via-proxy-a"))),
        WAIT,
    )
    .await
    .unwrap()
    .err()
    .expect("refusing proxy A must fail WebSocket open");
    assert_eq!(ws_err_a, WebSocketError::Proxy);

    let sse_err_a = with_timeout(
        http_win.open_event_stream(EventStreamOptions::new(
            sse_server.https_url("/via-proxy-a"),
        )),
        WAIT,
    )
    .await
    .unwrap()
    .expect_err("refusing proxy A must fail SSE open");
    assert_eq!(sse_err_a, EventStreamError::Proxy);
    assert_eq!(proxy_a.hits(), 2);
    assert_eq!(proxy_b.hits(), 0);

    // Reload settings to point `network.proxy` at proxy B.
    write_proxy_settings(&settings_path, &format!(r#""{}""#, proxy_b.url()));
    app.executor().advance_clock(Duration::from_secs(1));
    app.run_until_parked();

    // Open connections must stay open and unaffected by the proxy change.
    with_timeout(ws_open.send_text("after-reload-b"), WAIT)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        with_timeout(rx_open.recv(), WAIT)
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        WebSocketMessage::Text("after-reload-b".to_owned())
    );
    sse_server.broadcast(b"data: after-reload-b\n\n");
    assert_eq!(
        with_timeout(sse_open.next(), WAIT)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .data,
        "after-reload-b"
    );

    // Next opens (both app-owned and window-owned) must route through proxy B, never proxy A.
    let ws_err_b = with_timeout(
        http_app.connect_websocket(WebSocketOptions::new(ws_server.wss_url("/via-proxy-b"))),
        WAIT,
    )
    .await
    .unwrap()
    .err()
    .expect("refusing proxy B must fail WebSocket open");
    assert_eq!(ws_err_b, WebSocketError::Proxy);

    let sse_err_b = with_timeout(
        http_win.open_event_stream(EventStreamOptions::new(
            sse_server.https_url("/via-proxy-b"),
        )),
        WAIT,
    )
    .await
    .unwrap()
    .expect_err("refusing proxy B must fail SSE open");
    assert_eq!(sse_err_b, EventStreamError::Proxy);
    assert_eq!(proxy_a.hits(), 2, "proxy A must not be used after reload");
    assert_eq!(
        proxy_b.hits(),
        2,
        "proxy B must be used for new opens after reload"
    );

    // Reload settings to an invalid proxy value (fails closed for new opens, leaves open ones alone).
    write_proxy_settings(&settings_path, "8080");
    app.executor().advance_clock(Duration::from_secs(1));
    app.run_until_parked();

    with_timeout(ws_open.send_text("after-invalid-proxy"), WAIT)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        with_timeout(rx_open.recv(), WAIT)
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        WebSocketMessage::Text("after-invalid-proxy".to_owned())
    );
    sse_server.broadcast(b"data: after-invalid-proxy\n\n");
    assert_eq!(
        with_timeout(sse_open.next(), WAIT)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .data,
        "after-invalid-proxy"
    );

    assert_eq!(
        with_timeout(
            http_app.connect_websocket(WebSocketOptions::new(ws_server.wss_url("/invalid-proxy"))),
            WAIT,
        )
        .await
        .unwrap()
        .err(),
        Some(WebSocketError::Proxy)
    );
    assert_eq!(
        with_timeout(
            http_win.open_event_stream(EventStreamOptions::new(
                sse_server.https_url("/invalid-proxy")
            )),
            WAIT,
        )
        .await
        .unwrap()
        .err(),
        Some(EventStreamError::Proxy)
    );
    assert_eq!(proxy_a.hits(), 2);
    assert_eq!(proxy_b.hits(), 2);

    drop(_sub);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn without_install_http_client_for_window_refuses_as_unavailable_and_installs_nothing(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();

    let ws_server = WsEchoServer::start();
    let sse_server = SsePushServer::start();

    let mut app = cx.new_app();
    let ext = setup_shell_with_install(&app, "ws-uninstalled", false);
    let window = open_window(&app);

    // Open an app-owned WebSocket and SSE stream before calling `http_client_for_window`.
    let http_app = app.read(|cx| ext.http_client(cx));
    let mut ws_before = with_timeout(
        http_app.connect_websocket(
            WebSocketOptions::new(ws_server.ws_url("/before")).loopback(ws_server.cap()),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .expect("app WS before window getter opens");
    let mut rx_before = ws_before.take_receiver().unwrap();
    let mut sse_before = with_timeout(
        http_app.open_event_stream(
            EventStreamOptions::new(sse_server.http_url("/before")).loopback(sse_server.cap()),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .expect("app SSE before window getter opens");

    // Calling `http_client_for_window` without `install_http_streams` must install nothing
    // and return an unavailable client whose opens fail without dialing.
    assert_eq!(app.read(yard_shell::window_stream_scope_count_for_test), 0);
    let http_win = window
        .update(&mut app, |_, window, cx| {
            ext.http_client_for_window(window, cx)
        })
        .unwrap();
    assert_eq!(
        app.read(yard_shell::window_stream_scope_count_for_test),
        0,
        "http_client_for_window must not create a window scope entry when uninstalled"
    );

    assert!(
        ws_server.wait_active(1, WAIT),
        "expected 1 active WebSocket connection before unavailable window open, got {}",
        ws_server.active()
    );
    assert!(
        sse_server.wait_active(1, WAIT),
        "expected 1 active SSE connection before unavailable window open, got {}",
        sse_server.active()
    );
    let ws_accepted_before = ws_server.accepted();
    let sse_accepted_before = sse_server.accepted();
    assert_eq!(ws_accepted_before, 1);
    assert_eq!(sse_accepted_before, 1);
    assert_eq!(
        with_timeout(
            http_win.connect_websocket(
                WebSocketOptions::new(ws_server.ws_url("/win")).loopback(ws_server.cap()),
            ),
            WAIT,
        )
        .await
        .unwrap()
        .err(),
        Some(WebSocketError::Unavailable),
        "window WS open without install_http_streams must refuse as Unavailable"
    );
    assert_eq!(
        with_timeout(
            http_win.open_event_stream(
                EventStreamOptions::new(sse_server.http_url("/win")).loopback(sse_server.cap()),
            ),
            WAIT,
        )
        .await
        .unwrap()
        .err(),
        Some(EventStreamError::Unavailable),
        "window SSE open without install_http_streams must refuse as Unavailable"
    );
    assert_eq!(ws_server.accepted(), ws_accepted_before);
    assert_eq!(sse_server.accepted(), sse_accepted_before);
    app.run_until_parked();
    assert!(
        !ws_server.wait_active(ws_accepted_before + 1, Duration::from_millis(50)),
        "refused window WS open must not connect to the server"
    );
    assert!(
        !sse_server.wait_active(sse_accepted_before + 1, Duration::from_millis(50)),
        "refused window SSE open must not connect to the server"
    );
    assert_eq!(ws_server.accepted(), ws_accepted_before);
    assert_eq!(sse_server.accepted(), sse_accepted_before);

    // Open a second app-owned WebSocket AFTER calling `http_client_for_window`.
    // If `http_client_for_window` had secretly installed an app scope and quit observer,
    // `app.quit()` below would cancel `ws_after`.
    let mut ws_after = with_timeout(
        http_app.connect_websocket(
            WebSocketOptions::new(ws_server.ws_url("/after")).loopback(ws_server.cap()),
        ),
        WAIT,
    )
    .await
    .unwrap()
    .expect("app WS after window getter opens");
    let mut rx_after = ws_after.take_receiver().unwrap();

    close_window(&mut app, window);
    app.quit();
    app.run_until_parked();

    // Both app streams (before and after `http_client_for_window`) must still be alive and
    // exchanging data because no scope or quit observer was silently installed.
    for (ws, rx, label) in [
        (&ws_before, &mut rx_before, "still-alive-before"),
        (&ws_after, &mut rx_after, "still-alive-after"),
    ] {
        with_timeout(ws.send_text(label), WAIT)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            with_timeout(rx.recv(), WAIT)
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            WebSocketMessage::Text(label.to_owned())
        );
    }
    sse_server.broadcast(b"data: still-alive-sse\n\n");
    assert_eq!(
        with_timeout(sse_before.next(), WAIT)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .data,
        "still-alive-sse"
    );

    drop((ws_before, rx_before, ws_after, rx_after, sse_before));
    assert!(ws_server.wait_closed(2, WAIT));
    assert!(sse_server.wait_closed(1, WAIT));
}

#[gpui::test]
async fn pending_opens_cancel_when_caller_executor_stops_polling(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut retries = retry_time::RetryBudget::standard();
    loop {
        let silent = SilentAcceptServer::start();
        let mut app = cx.new_app();
        let ext = setup_shell(&app, "ws-stopped-exec");
        let window = open_window(&app);

        let http_win = window
            .update(&mut app, |_, window, cx| {
                ext.http_client_for_window(window, cx)
            })
            .unwrap();
        let http_app = app.read(|cx| ext.http_client(cx));

        // Create four pending opens (window WS+SSE, app WS+SSE) and poll each ONLY once to start
        // it on YARD's HTTP runtime, then stop polling completely (simulating a stopped caller executor).
        let mut ws_win_open = std::pin::pin!(http_win.connect_websocket(
            WebSocketOptions::new(silent.ws_url("/win-ws")).loopback(silent.cap()),
        ));
        let mut sse_win_open = std::pin::pin!(http_win.open_event_stream(
            EventStreamOptions::new(silent.http_url("/win-sse")).loopback(silent.cap()),
        ));
        let mut ws_app_open = std::pin::pin!(http_app.connect_websocket(
            WebSocketOptions::new(silent.ws_url("/app-ws")).loopback(silent.cap()),
        ));
        let mut sse_app_open = std::pin::pin!(http_app.open_event_stream(
            EventStreamOptions::new(silent.http_url("/app-sse")).loopback(silent.cap()),
        ));

        let mut poll_cx = Context::from_waker(Waker::noop());
        assert!(ws_win_open.as_mut().poll(&mut poll_cx).is_pending());
        assert!(sse_win_open.as_mut().poll(&mut poll_cx).is_pending());
        assert!(ws_app_open.as_mut().poll(&mut poll_cx).is_pending());
        assert!(sse_app_open.as_mut().poll(&mut poll_cx).is_pending());

        assert!(
            silent.wait_accepted(4, WAIT),
            "all 4 pending opens must reach the server without further caller polling"
        );

        // Without polling or dropping the futures, closing the window must cancel the window's 2 opens.
        close_window(&mut app, window);
        assert!(
            silent.wait_closed(2, WAIT),
            "closing window must cancel window pending opens even on a stopped caller executor"
        );

        // Without polling or dropping the futures, committed quit must cancel the app's 2 opens
        // within GPUI's shutdown deadline.
        let started = Instant::now();
        app.quit();
        let elapsed = started.elapsed();
        assert!(
            silent.wait_closed(4, Duration::from_millis(100)),
            "committed quit must close all remaining pending opens even on a stopped caller executor"
        );

        // Polling each held future once now observes immediate `Cancelled`.
        assert_eq!(
            with_timeout(ws_win_open, Duration::from_millis(200))
                .await
                .unwrap()
                .err(),
            Some(WebSocketError::Cancelled)
        );
        assert_eq!(
            with_timeout(sse_win_open, Duration::from_millis(200))
                .await
                .unwrap()
                .err(),
            Some(EventStreamError::Cancelled)
        );
        assert_eq!(
            with_timeout(ws_app_open, Duration::from_millis(200))
                .await
                .unwrap()
                .err(),
            Some(WebSocketError::Cancelled)
        );
        assert_eq!(
            with_timeout(sse_app_open, Duration::from_millis(200))
                .await
                .unwrap()
                .err(),
            Some(EventStreamError::Cancelled)
        );

        if elapsed <= gpui::SHUTDOWN_TIMEOUT {
            return;
        }
        retries.fail_or_retry(format_args!(
            "committed quit must finish pending opens within {:?}, took {elapsed:?}",
            gpui::SHUTDOWN_TIMEOUT
        ));
    }
}

#[gpui::test]
async fn repeated_window_churn_cancels_all_scopes_and_leaves_no_leftovers(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut retries = retry_time::RetryBudget::standard();
    loop {
        let ws_server = WsEchoServer::start();
        let sse_server = SsePushServer::start();

        let mut app = cx.new_app();
        let ext = setup_shell(&app, "ws-churn");

        let mut closed_clients = Vec::new();
        let mut expected_closed_ws = 0usize;
        let mut expected_closed_sse = 0usize;

        assert_eq!(app.read(yard_shell::window_stream_scope_count_for_test), 0);

        for round in 0..12usize {
            let window = open_window(&app);
            let http_win = window
                .update(&mut app, |_, window, cx| {
                    // Requesting the window client twice for the same window reuses one scope.
                    let first = ext.http_client_for_window(window, cx);
                    let _second = ext.http_client_for_window(window, cx);
                    first
                })
                .unwrap();
            assert_eq!(
                app.read(yard_shell::window_stream_scope_count_for_test),
                1,
                "round {round}: exactly one scope entry should exist for the open window"
            );

            let mut held_ws = None;
            let mut held_sse = None;
            if round % 2 == 0 {
                let mut ws = with_timeout(
                    http_win.connect_websocket(
                        WebSocketOptions::new(ws_server.ws_url(&format!("/churn-{round}")))
                            .loopback(ws_server.cap()),
                    ),
                    WAIT,
                )
                .await
                .unwrap()
                .unwrap();
                let rx = ws.take_receiver().unwrap();
                let sse = with_timeout(
                    http_win.open_event_stream(
                        EventStreamOptions::new(sse_server.http_url(&format!("/churn-{round}")))
                            .loopback(sse_server.cap()),
                    ),
                    WAIT,
                )
                .await
                .unwrap()
                .unwrap();
                held_ws = Some((ws, rx));
                held_sse = Some(sse);
                expected_closed_ws += 1;
                expected_closed_sse += 1;
            }

            close_window(&mut app, window);
            assert_eq!(
                app.read(yard_shell::window_stream_scope_count_for_test),
                0,
                "round {round}: closing window must remove its scope from the map"
            );
            assert!(ws_server.wait_closed(expected_closed_ws, WAIT));
            assert!(sse_server.wait_closed(expected_closed_sse, WAIT));
            if let Some((_ws, mut rx)) = held_ws {
                assert_eq!(with_timeout(rx.recv(), WAIT).await.unwrap(), None);
            }
            if let Some(mut sse) = held_sse {
                assert_eq!(with_timeout(sse.next(), WAIT).await.unwrap(), None);
            }
            closed_clients.push(http_win);
        }

        assert_eq!(ws_server.active(), 0);
        assert_eq!(sse_server.active(), 0);
        assert_eq!(
            app.read(yard_shell::window_stream_scope_count_for_test),
            0,
            "scope map must be empty after repeated window churn"
        );
        let ws_accepted = ws_server.accepted();
        let sse_accepted = sse_server.accepted();
        for http_closed in &closed_clients {
            assert_eq!(
                with_timeout(
                    http_closed.connect_websocket(
                        WebSocketOptions::new(ws_server.ws_url("/stale")).loopback(ws_server.cap()),
                    ),
                    WAIT,
                )
                .await
                .unwrap()
                .err(),
                Some(WebSocketError::Cancelled),
                "every churned window scope must be removed and cancelled on close"
            );
            assert_eq!(
                with_timeout(
                    http_closed.open_event_stream(
                        EventStreamOptions::new(sse_server.http_url("/stale"))
                            .loopback(sse_server.cap()),
                    ),
                    WAIT,
                )
                .await
                .unwrap()
                .err(),
                Some(EventStreamError::Cancelled)
            );
        }
        assert_eq!(ws_server.accepted(), ws_accepted);
        assert_eq!(sse_server.accepted(), sse_accepted);

        let started = Instant::now();
        app.quit();
        let elapsed = started.elapsed();
        if elapsed <= gpui::SHUTDOWN_TIMEOUT {
            return;
        }
        retries.fail_or_retry(format_args!(
            "quit after repeated window churn took {elapsed:?}, exceeding {:?}",
            gpui::SHUTDOWN_TIMEOUT
        ));
    }
}

#[gpui::test]
async fn response_event_stream_ends_with_window_while_app_stream_lives_on(cx: &mut TestAppContext) {
    use yard_shell::yard_http::http_client::{AsyncBody, HttpClient as _, Request};

    cx.executor().allow_parking();

    let sse_server = SsePushServer::start();
    let mut app = cx.new_app();
    let ext = setup_shell(&app, "sse-resp-owner");
    let window = open_window(&app);

    let http_win = window
        .update(&mut app, |_, window, cx| {
            ext.http_client_for_window(window, cx)
        })
        .unwrap();
    let http_app = app.read(|cx| ext.http_client(cx));

    let win_req = Request::builder()
        .method("POST")
        .uri(sse_server.http_url("/resp-win"))
        .body(AsyncBody::empty())
        .unwrap();
    let win_resp = with_timeout(http_win.send(win_req), WAIT)
        .await
        .unwrap()
        .expect("window POST response");
    let mut sse_win = http_win
        .read_event_stream(win_resp, 256 * 1024)
        .expect("window read_event_stream opens");

    let app_req = Request::builder()
        .method("POST")
        .uri(sse_server.http_url("/resp-app"))
        .body(AsyncBody::empty())
        .unwrap();
    let app_resp = with_timeout(http_app.send(app_req), WAIT)
        .await
        .unwrap()
        .expect("app POST response");
    let mut sse_app = http_app
        .read_event_stream(app_resp, 256 * 1024)
        .expect("app read_event_stream opens");

    assert!(
        sse_server.wait_active(2, WAIT),
        "expected 2 active SSE connections before broadcast, got {}",
        sse_server.active()
    );
    sse_server.broadcast(b"data: before-close\n\n");
    for sse in [&mut sse_win, &mut sse_app] {
        let ev = with_timeout(sse.next(), WAIT)
            .await
            .unwrap()
            .expect("expected event")
            .unwrap();
        assert_eq!(ev.data, "before-close");
    }
    assert_eq!(sse_server.active(), 2);

    // Closing the window ends only the window's response stream.
    close_window(&mut app, window);
    assert!(
        sse_server.wait_closed(1, WAIT),
        "closing window must close its response SSE stream on the wire"
    );
    assert_eq!(
        with_timeout(sse_win.next(), WAIT).await.unwrap(),
        None,
        "window response SSE stream must end when its window closes"
    );
    assert_eq!(sse_server.active(), 1);

    // The application's response stream continues receiving events.
    sse_server.broadcast(b"data: after-close\n\n");
    let ev = with_timeout(sse_app.next(), WAIT)
        .await
        .unwrap()
        .expect("app response SSE stream must stay alive after window close")
        .unwrap();
    assert_eq!(ev.data, "after-close");

    app.quit();
    app.run_until_parked();
    assert!(sse_server.wait_closed(2, WAIT));
    assert_eq!(with_timeout(sse_app.next(), WAIT).await.unwrap(), None);
}
