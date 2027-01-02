#![cfg(target_os = "linux")]

mod global_shortcuts_portal_support;
#[path = "support/retry_time.rs"]
mod retry_time;
use futures::{FutureExt as _, StreamExt as _};
use global_shortcuts_portal_support::*;
use gpui::{OperatingSystem, TestAppContext};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};
use yard_shell::{
    GlobalShortcutError as Error, GlobalShortcutUnavailable as Unavailable,
    global_shortcuts_adapters::{SelectedBackend, SessionDescription, select_platform_with_portal},
};

// Pure selection takes a capability result, never reads or changes process env.
#[test]
fn wayland_and_mixed_sessions_select_only_a_capable_portal() {
    for (session_type, display) in [
        ("wayland", None),
        ("wayland", Some(":0")),
        ("x11", Some(":0")),
    ] {
        let session = SessionDescription {
            os: OperatingSystem::Linux,
            xdg_session_type: Some(session_type),
            wayland_display: Some("wayland-0"),
            display,
            x11_reachable: true,
        };
        for version in [None, Some(0)] {
            assert_eq!(
                select_platform_with_portal(&session, version),
                Err(Unavailable::Wayland)
            );
        }
        for version in [1, 2] {
            assert_eq!(
                select_platform_with_portal(&session, Some(version)),
                Ok(SelectedBackend::Portal)
            );
        }
    }
}

#[gpui::test]
async fn missing_portal_is_unavailable(cx: &mut TestAppContext) {
    let Some(bus) = PrivateBus::start(cx) else {
        return;
    };
    let ext = install(cx, &bus);
    let req = request(cx, &ext, "missing");
    assert_eq!(
        settle(cx, req).unwrap_err(),
        Error::Unavailable(Unavailable::Wayland)
    );
    // Each registration probes the portal through its own connection.
}

#[gpui::test]
async fn version_zero_is_unavailable(cx: &mut TestAppContext) {
    let Some(bus) = PrivateBus::start(cx) else {
        return;
    };
    let fake = Fake::new(&bus, 0, false).await;
    let ext = install(cx, &bus);
    let req = request(cx, &ext, "old");
    assert_eq!(
        settle(cx, req).unwrap_err(),
        Error::Unavailable(Unavailable::Wayland)
    );
    assert!(fake.state.lock().unwrap().creates.is_empty());
}

#[gpui::test]
async fn grant_sends_stable_id_xdg_trigger_and_reports_assigned_trigger(cx: &mut TestAppContext) {
    let Some(bus) = PrivateBus::start(cx) else {
        return;
    };
    let fake = Fake::new(&bus, 1, false).await;
    let ext = install(cx, &bus);
    let req = request(cx, &ext, "private-id");
    let bind = fake.bind(cx, 0).await;
    assert_eq!(bind.shortcuts.len(), 1);
    assert_eq!(bind.shortcuts[0].0, "notes.private-id");
    assert_eq!(
        <&str>::try_from(&bind.shortcuts[0].1["preferred_trigger"]).unwrap(),
        "CTRL+ALT+SHIFT+F9"
    );
    assert_eq!(
        <&str>::try_from(&bind.shortcuts[0].1["description"]).unwrap(),
        "private-id"
    );
    fake.bound(&bind, 0).await;
    let registration = settle(cx, req).unwrap();
    assert_eq!(registration.assigned_trigger().as_deref(), Some(ASSIGNED));
    assert_eq!(registration.close().await, Ok(()));
    wait(cx, || {
        fake.state
            .lock()
            .unwrap()
            .closed_sessions
            .contains(&bind.session.to_string())
    });
}

#[gpui::test]
async fn decline_maps_to_declined(cx: &mut TestAppContext) {
    let Some(bus) = PrivateBus::start(cx) else {
        return;
    };
    let fake = Fake::new(&bus, 1, false).await;
    let ext = install(cx, &bus);
    let req = request(cx, &ext, "decline");
    let bind = fake.bind(cx, 0).await;
    fake.bound(&bind, 1).await;
    assert_eq!(
        settle(cx, req).unwrap_err(),
        Error::Unavailable(Unavailable::Declined)
    );
}

#[gpui::test]
async fn create_session_has_a_deadline(cx: &mut TestAppContext) {
    let Some(bus) = PrivateBus::start(cx) else {
        return;
    };
    let _fake = Fake::new(&bus, 1, true).await;
    let ext = install(cx, &bus);
    let start = Instant::now();
    let req = request(cx, &ext, "silent");
    assert!(settle(cx, req).is_err());
    assert!(start.elapsed() < Duration::from_secs(30));
}

#[gpui::test]
async fn create_session_limit_follows_the_test_clock(cx: &mut TestAppContext) {
    let Some(bus) = PrivateBus::start(cx) else {
        return;
    };
    let fake = Fake::new(&bus, 1, true).await;
    let ext = cx.update(|cx| {
        yard_shell::set_global_shortcuts_backend(
            cx,
            yard_shell::GlobalShortcutBackend::portal_for_tests(
                &bus.address,
                Duration::from_secs(60),
            ),
        );
        yard_shell::Extension::new(cx, "notes").unwrap()
    });
    let mut req = request(cx, &ext, "clock-silent");
    wait(cx, || {
        !fake.state.lock().unwrap().pending_requests.is_empty()
    });
    cx.run_until_parked();
    assert!(
        (&mut req).now_or_never().is_none(),
        "request must stay open before the test clock reaches the limit"
    );
    let start = Instant::now();
    cx.executor().advance_clock(Duration::from_secs(60));
    assert_eq!(settle(cx, req).unwrap_err(), Error::Failed);
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "advancing the test clock must end the 60s limit promptly (took {:?})",
        start.elapsed()
    );
}

#[gpui::test]
async fn open_consent_accepts_a_grant_after_ten_minutes(cx: &mut TestAppContext) {
    let Some(bus) = PrivateBus::start(cx) else {
        return;
    };
    let fake = Fake::new(&bus, 1, false).await;
    let ext = install(cx, &bus);
    let mut req = request(cx, &ext, "long-consent");
    let bind = fake.bind(cx, 0).await;
    cx.executor().advance_clock(Duration::from_secs(10 * 60));
    cx.run_until_parked();
    assert!(
        (&mut req).now_or_never().is_none(),
        "consent must stay open after ten minutes on the test clock"
    );
    assert!(fake.state.lock().unwrap().closed_requests.is_empty());
    fake.bound(&bind, 0).await;
    let registration = settle(cx, req).unwrap();
    assert_eq!(registration.assigned_trigger().as_deref(), Some(ASSIGNED));
    assert_eq!(registration.close().await, Ok(()));
    wait(cx, || {
        fake.state
            .lock()
            .unwrap()
            .closed_sessions
            .contains(&bind.session.to_string())
    });
}

#[gpui::test]
async fn dropping_open_consent_closes_request_session_and_late_grant(cx: &mut TestAppContext) {
    let Some(bus) = PrivateBus::start(cx) else {
        return;
    };
    let fake = Fake::new(&bus, 1, false).await;
    let ext = install(cx, &bus);
    let presses = Rc::new(Cell::new(0));
    let target = presses.clone();
    let mut req = cx.update(|cx| {
        ext.register_global_shortcut(cx, "late", "ctrl-alt-shift-f9", move |_| {
            target.set(target.get() + 1)
        })
    });
    let bind = fake.bind(cx, 0).await;
    // Consent intentionally outlives the setup deadline.
    sleep_and_advance(cx, Duration::from_millis(300));
    cx.run_until_parked();
    assert!(
        (&mut req).now_or_never().is_none(),
        "consent has no setup deadline"
    );
    assert!(fake.state.lock().unwrap().closed_requests.is_empty());
    drop(req);
    wait(cx, || {
        let state = fake.state.lock().unwrap();
        state.closed_requests.contains(&bind.request.to_string())
            && state.closed_sessions.contains(&bind.session.to_string())
    });
    fake.bound(&bind, 0).await;
    fake.signal(&bind, "Activated", "notes.late").await;
    drain(cx);
    assert_eq!(presses.get(), 0);
    // The late grant must not resurrect ownership or delivery.
    let next = request(cx, &ext, "late");
    let next_bind = fake.bind(cx, 1).await;
    assert_ne!(next_bind.session, bind.session);
    fake.bound(&next_bind, 0).await;
    drop(settle(cx, next).unwrap());
    wait(cx, || {
        fake.state
            .lock()
            .unwrap()
            .closed_sessions
            .contains(&next_bind.session.to_string())
    });
}

#[gpui::test]
async fn presses_filter_repeat_session_id_and_revoked_delivery(cx: &mut TestAppContext) {
    let Some(bus) = PrivateBus::start(cx) else {
        return;
    };
    let fake = Fake::new(&bus, 1, false).await;
    let ext = install(cx, &bus);
    let presses = Rc::new(Cell::new(0));
    let target = presses.clone();
    let ui_thread = std::thread::current().id();
    let req = cx.update(|cx| {
        ext.register_global_shortcut(cx, "press", "ctrl-alt-shift-f9", move |_| {
            assert_eq!(std::thread::current().id(), ui_thread);
            target.set(target.get() + 1);
        })
    });
    let bind = fake.bind(cx, 0).await;
    fake.bound(&bind, 0).await;
    let registration = settle(cx, req).unwrap();
    fake.signal(&bind, "Activated", "notes.press").await;
    wait(cx, || presses.get() == 1);
    fake.signal(&bind, "Activated", "notes.press").await;
    fake.signal(&bind, "Activated", "notes.other").await;
    let mut other = bind.clone();
    other.session = "/org/freedesktop/portal/desktop/session/other/secret"
        .try_into()
        .unwrap();
    fake.signal(&other, "Activated", "notes.press").await;
    drain(cx);
    assert_eq!(presses.get(), 1);
    fake.signal(&bind, "Deactivated", "notes.press").await;
    fake.signal(&bind, "Activated", "notes.press").await;
    wait(cx, || presses.get() == 2);
    fake.revoke(&bind).await;
    drain(cx);
    fake.signal(&bind, "Deactivated", "notes.press").await;
    fake.signal(&bind, "Activated", "notes.press").await;
    drain(cx);
    assert_eq!(presses.get(), 2);
    assert_eq!(registration.close().await, Ok(()));
}

#[gpui::test]
async fn independent_sessions_close_on_drop_close_and_quit(cx: &mut TestAppContext) {
    let Some(bus) = PrivateBus::start(cx) else {
        return;
    };
    let fake = Fake::new(&bus, 1, false).await;
    let ext = install(cx, &bus);
    let first = request(cx, &ext, "first");
    let first_bind = fake.bind(cx, 0).await;
    fake.bound(&first_bind, 0).await;
    let first = settle(cx, first).unwrap();
    let second =
        cx.update(|cx| ext.register_global_shortcut(cx, "second", "ctrl-alt-shift-f10", |_| {}));
    let second_bind = fake.bind(cx, 1).await;
    fake.bound(&second_bind, 0).await;
    let second = settle(cx, second).unwrap();
    assert_ne!(first_bind.session, second_bind.session);
    {
        let state = fake.state.lock().unwrap();
        assert_ne!(state.clients[0], state.clients[1]);
        assert!(state.open_sessions.contains(first_bind.session.as_str()));
        assert!(state.open_sessions.contains(second_bind.session.as_str()));
    }
    drop(first);
    wait(cx, || {
        fake.state
            .lock()
            .unwrap()
            .closed_sessions
            .contains(&first_bind.session.to_string())
    });
    assert!(
        !fake
            .state
            .lock()
            .unwrap()
            .closed_sessions
            .contains(&second_bind.session.to_string())
    );
    assert_eq!(second.close().await, Ok(()));
    assert!(
        fake.state
            .lock()
            .unwrap()
            .closed_sessions
            .contains(&second_bind.session.to_string())
    );
    let third = request(cx, &ext, "third");
    let third_bind = fake.bind(cx, 2).await;
    fake.bound(&third_bind, 0).await;
    let _third = settle(cx, third).unwrap();
    cx.quit();
    wait(cx, || {
        fake.state
            .lock()
            .unwrap()
            .closed_sessions
            .contains(&third_bind.session.to_string())
    });
}

#[gpui::test]
async fn unanswered_create_disconnects_after_failure_without_affecting_keeper(
    cx: &mut TestAppContext,
) {
    let Some(bus) = PrivateBus::start(cx) else {
        return;
    };
    let fake = Fake::new(&bus, 1, false).await;
    let dbus = zbus::fdo::DBusProxy::new(&fake.conn).await.unwrap();
    // Subscribe before either registration can leave, including during setup.
    let mut owners = dbus.receive_name_owner_changed().await.unwrap();
    let ext = install(cx, &bus);
    let failed = request(cx, &ext, "unanswered-create");
    wait(cx, || fake.state.lock().unwrap().creates.len() == 1);
    let (create, failed_client) = {
        let state = fake.state.lock().unwrap();
        (state.creates[0].clone(), state.clients[0].clone())
    };
    let presses = Rc::new(Cell::new(0));
    let target = presses.clone();
    let keeper = cx.update(|cx| {
        ext.register_global_shortcut(cx, "keeper", "ctrl-alt-shift-f10", move |_| {
            target.set(target.get() + 1)
        })
    });
    let keeper_bind = fake.bind(cx, 1).await;
    fake.bound(&keeper_bind, 0).await;
    let keeper = settle(cx, keeper).unwrap();
    let keeper_client = fake.state.lock().unwrap().clients[1].clone();
    assert_ne!(failed_client, keeper_client);
    // settle consumes and drops the failed request; no CreateSession Response
    // is ever sent, including after the successful Request.Close.
    assert_eq!(settle(cx, failed).unwrap_err(), Error::Failed);
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut departed = false;
    while Instant::now() < deadline && !departed {
        cx.run_until_parked();
        while let Some(Some(change)) = owners.next().now_or_never() {
            let args = change.args().unwrap();
            if args.name().as_str() == failed_client && args.new_owner().is_none() {
                assert_eq!(args.old_owner().as_ref().unwrap().as_str(), failed_client);
                departed = true;
            }
        }
        if !departed {
            sleep_and_advance(cx, Duration::from_millis(5));
        }
    }
    assert!(
        departed,
        "failed CreateSession retained its private connection"
    );
    {
        let state = fake.state.lock().unwrap();
        assert!(state.closed_requests.contains(&create.request.to_string()));
        assert!(
            !state
                .closed_requests
                .contains(&keeper_bind.request.to_string())
        );
        assert!(state.open_sessions.contains(keeper_bind.session.as_str()));
        assert!(
            !state
                .closed_sessions
                .contains(&keeper_bind.session.to_string())
        );
    }
    assert!(
        dbus.name_has_owner(keeper_client.as_str().try_into().unwrap())
            .await
            .unwrap()
    );
    fake.signal(&keeper_bind, "Activated", "notes.keeper").await;
    wait(cx, || presses.get() == 1);
    assert_eq!(keeper.close().await, Ok(()));
}

#[gpui::test]
async fn late_create_closes_request_and_eventual_session_with_backend_still_alive(
    cx: &mut TestAppContext,
) {
    let Some(bus) = PrivateBus::start(cx) else {
        return;
    };
    let fake = Fake::new(&bus, 1, false).await;
    fake.state.lock().unwrap().late_create = true;
    let ext = install(cx, &bus);
    let first = request(cx, &ext, "late-create");
    wait(cx, || fake.state.lock().unwrap().creates.len() == 1);
    let create = fake.state.lock().unwrap().creates[0].clone();
    fake.state.lock().unwrap().late_create = false;
    let keeper =
        cx.update(|cx| ext.register_global_shortcut(cx, "keeper", "ctrl-alt-shift-f10", |_| {}));
    let keeper_bind = fake.bind(cx, 1).await;
    fake.bound(&keeper_bind, 0).await;
    let keeper = settle(cx, keeper).unwrap();
    assert_eq!(settle(cx, first).unwrap_err(), Error::Failed);
    drain(cx);
    // Record both assertions before checking them, so the late session is
    // actually created even on the implementation that misses Request.Close.
    let request_closed = fake
        .state
        .lock()
        .unwrap()
        .closed_requests
        .contains(&create.request.to_string());
    fake.created(&create).await;
    drain(cx);
    {
        let state = fake.state.lock().unwrap();
        assert!(
            request_closed,
            "timed-out CreateSession Request was not closed"
        );
        assert!(
            !state.open_sessions.contains(create.session.as_str()),
            "late session leaked"
        );
        assert!(state.open_sessions.contains(keeper_bind.session.as_str()));
    }
    assert_eq!(keeper.close().await, Ok(()));
}

#[gpui::test]
async fn closed_during_consent_settles_declined_and_frees_id_and_chord(cx: &mut TestAppContext) {
    let Some(bus) = PrivateBus::start(cx) else {
        return;
    };
    let fake = Fake::new(&bus, 1, false).await;
    let ext = install(cx, &bus);
    let req = request(cx, &ext, "consent-revoked");
    let bind = fake.bind(cx, 0).await;
    fake.revoke(&bind).await; // Deliberately never send a BindShortcuts Response.
    // Desktop revocation is loss of user consent, not a transport failure.
    assert_eq!(
        settle(cx, req).unwrap_err(),
        Error::Unavailable(Unavailable::Declined)
    );
    wait(cx, || {
        fake.state
            .lock()
            .unwrap()
            .closed_requests
            .contains(&bind.request.to_string())
    });
    let again = request(cx, &ext, "consent-revoked");
    let bind = fake.bind(cx, 1).await;
    fake.bound(&bind, 0).await;
    assert_eq!(settle(cx, again).unwrap().close().await, Ok(()));
}

#[gpui::test]
async fn grant_and_closed_queued_during_bind_never_grant_registration(cx: &mut TestAppContext) {
    let Some(bus) = PrivateBus::start(cx) else {
        return;
    };
    let fake = Fake::new(&bus, 1, false).await;
    let (release, gate) = futures::channel::oneshot::channel();
    fake.state.lock().unwrap().bind_gate = Some(gate);
    let ext = install(cx, &bus);
    let presses = Rc::new(Cell::new(0));
    let target = presses.clone();
    let req = cx.update(|cx| {
        ext.register_global_shortcut(cx, "queued-revoked", "ctrl-alt-shift-f9", move |_| {
            target.set(target.get() + 1);
        })
    });
    let bind = fake.bind(cx, 0).await;
    // BindShortcuts cannot consume Response until its method returns, but
    // Closed is polled independently and may already tear down the client.
    fake.bound(&bind, 0).await;
    fake.signal(&bind, "Activated", "notes.queued-revoked")
        .await;
    fake.revoke(&bind).await;
    // Fence emission on the fake's connection, which survives revocation.
    // The bus forwards these signals before the eventual BindShortcuts reply.
    fake.fence().await;
    release.send(()).unwrap();
    assert_eq!(
        settle(cx, req).unwrap_err(),
        Error::Unavailable(Unavailable::Declined)
    );
    fake.signal(&bind, "Activated", "notes.queued-revoked")
        .await;
    drain(cx);
    assert_eq!(presses.get(), 0);
}

#[gpui::test]
async fn quit_reaches_session_close_while_request_closes_hang(cx: &mut TestAppContext) {
    let mut retries = retry_time::RetryBudget::standard();
    loop {
        let mut app = cx.new_app();
        let Some(bus) = PrivateBus::start(&mut app) else {
            return;
        };
        let fake = Fake::new(&bus, 1, false).await;
        fake.state.lock().unwrap().hang_requests = true;
        let ext = install(&mut app, &bus);
        let _req = request(&mut app, &ext, "quit-consent");
        let bind = fake.bind(&mut app, 0).await;
        let start = Instant::now();
        app.quit();
        // Wait past the budget before checking so scheduling lag between the
        // fake recording the call and this task waking cannot hide a timely close.
        let poll_until = start + Duration::from_millis(250);
        while Instant::now() < poll_until {
            app.run_until_parked();
            if fake
                .state
                .lock()
                .unwrap()
                .session_close_times
                .iter()
                .any(|(path, _)| path == bind.session.as_str())
            {
                break;
            }
            sleep_and_advance(&app, Duration::from_millis(1));
        }
        let closed_in_time =
            fake.state
                .lock()
                .unwrap()
                .session_close_times
                .iter()
                .any(|(path, at)| {
                    path == bind.session.as_str()
                        && at.duration_since(start) <= Duration::from_millis(125)
                });
        if closed_in_time {
            return;
        }
        retries.fail_or_retry("Session.Close missed 125ms quit budget");
    }
}

#[gpui::test]
async fn quit_disconnects_worker_during_hung_capability_probe(cx: &mut TestAppContext) {
    let mut retries = retry_time::RetryBudget::standard();
    loop {
        let mut app = cx.new_app();
        let Some(bus) = PrivateBus::start(&mut app) else {
            return;
        };
        let fake = Fake::new(&bus, 1, false).await;
        fake.state.lock().unwrap().hang_probe = true;
        let dbus = zbus::fdo::DBusProxy::new(&fake.conn).await.unwrap();
        let before = dbus.list_names().await.unwrap();
        let ext = app.update(|cx| {
            yard_shell::set_global_shortcuts_backend(
                cx,
                yard_shell::GlobalShortcutBackend::portal_for_tests(
                    &bus.address,
                    Duration::from_secs(5),
                ),
            );
            yard_shell::Extension::new(cx, "notes").unwrap()
        });
        let _req = request(&mut app, &ext, "hung-probe");
        wait(&mut app, || fake.state.lock().unwrap().probes > 0);
        let during = dbus.list_names().await.unwrap();
        let worker_names: Vec<_> = during
            .iter()
            .filter(|name| !before.contains(name))
            .cloned()
            .collect();
        assert!(!worker_names.is_empty(), "probe owns a private connection");
        let start = Instant::now();
        app.quit();
        let mut disconnected_in_time = false;
        while start.elapsed() < Duration::from_millis(200) {
            app.run_until_parked();
            let names = dbus.list_names().await.unwrap();
            if worker_names.iter().all(|name| !names.contains(name)) {
                disconnected_in_time = start.elapsed() < Duration::from_millis(200);
                break;
            }
            sleep_and_advance(&app, Duration::from_millis(1));
        }
        if disconnected_in_time {
            return;
        }
        retries.fail_or_retry(format_args!(
            "hung probe kept its worker connection alive beyond 200ms quit budget (elapsed {:?})",
            start.elapsed()
        ));
    }
}
