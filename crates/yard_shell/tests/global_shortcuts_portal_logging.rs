#![cfg(target_os = "linux")]
//! Alone in this binary: observes the UI and portal worker with one subscriber.
mod global_shortcuts_portal_support;
use global_shortcuts_portal_support::*;
use gpui::TestAppContext;
use std::{cell::Cell, rc::Rc, time::Duration};
use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
};
use yard_shell::GlobalShortcutError;

#[derive(Debug)]
struct Row {
    name: String,
    level: Level,
    fields: BTreeMap<String, String>,
}
#[derive(Default)]
struct WorkerGate {
    state: Mutex<(bool, bool)>, // armed, paused
    wake: Condvar,
}
impl WorkerGate {
    fn arm(self: &Arc<Self>) -> ReleaseGate {
        *self.state.lock().unwrap() = (true, false);
        ReleaseGate(self.clone())
    }
    fn pause(&self) {
        let mut state = self.state.lock().unwrap();
        if !state.0 {
            return;
        }
        state.1 = true;
        self.wake.notify_all();
        while state.0 {
            let (next, timeout) = self
                .wake
                .wait_timeout(state, Duration::from_secs(10))
                .unwrap();
            state = next;
            assert!(!timeout.timed_out(), "test did not release portal worker");
        }
    }
    fn release(&self) {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .0 = false;
        self.wake.notify_all();
    }
    fn wait_until_paused(&self) {
        let mut state = self.state.lock().unwrap();
        while !state.1 {
            let (next, timeout) = self
                .wake
                .wait_timeout(state, Duration::from_secs(10))
                .unwrap();
            state = next;
            assert!(!timeout.timed_out(), "portal worker did not enter cleanup");
        }
    }
}
struct ReleaseGate(Arc<WorkerGate>);
impl Drop for ReleaseGate {
    fn drop(&mut self) {
        self.0.release();
    }
}
type SpanNames = Arc<Mutex<HashMap<u64, String>>>;
#[derive(Clone, Default)]
struct Capture {
    rows: Arc<Mutex<Vec<Row>>>,
    warnings: Arc<Mutex<Vec<String>>>,
    gate: Arc<WorkerGate>,
    cleanup_gate: Arc<WorkerGate>,
    spans: SpanNames,
}
#[derive(Default)]
struct Fields(BTreeMap<String, String>);
impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }
}
impl Subscriber for Capture {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_shell")
    }
    fn new_span(&self, attrs: &Attributes<'_>) -> Id {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        self.rows.lock().unwrap().push(Row {
            name: attrs.metadata().name().into(),
            level: *attrs.metadata().level(),
            fields: fields.0,
        });
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.spans
            .lock()
            .unwrap()
            .insert(id, attrs.metadata().name().into());
        Id::from_u64(id)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let registered = fields.0.get("result").map(String::as_str) == Some("registered");
        self.rows.lock().unwrap().push(Row {
            name: "event".into(),
            level: *event.metadata().level(),
            fields: fields.0,
        });
        if registered {
            self.gate.pause();
        }
    }
    fn enter(&self, id: &Id) {
        self.scope(id, "enter");
    }
    fn exit(&self, id: &Id) {
        self.scope(id, "exit");
    }
}
impl Capture {
    fn scope(&self, id: &Id, action: &str) {
        if self
            .spans
            .lock()
            .unwrap()
            .get(&id.into_u64())
            .map(String::as_str)
            == Some("global-shortcut-unregister")
        {
            self.rows.lock().unwrap().push(Row {
                name: format!("unregister-{action}"),
                level: Level::TRACE,
                fields: BTreeMap::new(),
            });
            if action == "enter" {
                self.cleanup_gate.pause();
            }
        }
    }
}
impl log::Log for Capture {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_shell")
    }
    fn log(&self, record: &log::Record<'_>) {
        if log::Log::enabled(self, record.metadata()) && record.level() <= log::Level::Warn {
            self.warnings
                .lock()
                .unwrap()
                .push(record.args().to_string());
        }
    }
    fn flush(&self) {}
}

#[gpui::test]
async fn portal_failure_and_revocation_are_logged_without_private_values(cx: &mut TestAppContext) {
    let Some(bus) = PrivateBus::start(cx) else {
        return;
    };
    let capture = Capture::default();
    tracing::subscriber::set_global_default(capture.clone()).unwrap();
    log::set_logger(Box::leak(Box::new(capture.clone()))).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    let fake = Fake::new(&bus, 1, false).await;
    let ext = install(cx, &bus);
    let req = request(cx, &ext, "secret-id-canary");
    let bind = fake.bind(cx, 0).await;
    fake.bound(&bind, 2).await;
    assert_eq!(settle(cx, req).unwrap_err(), GlobalShortcutError::Failed);
    drain(cx);
    assert_eq!(capture.warnings.lock().unwrap().len(), 1);
    assert_eq!(
        capture
            .rows
            .lock()
            .unwrap()
            .iter()
            .filter(|row| row.name == "event" && row.level == Level::WARN)
            .count(),
        1
    );
    let req = request(cx, &ext, "revoked-id-canary");
    let revoked = fake.bind(cx, 1).await;
    fake.bound(&revoked, 0).await;
    let registration = settle(cx, req).unwrap();
    fake.revoke(&revoked).await;
    wait(cx, || {
        capture.rows.lock().unwrap().iter().any(|row| {
            row.name == "global-shortcut-unregister"
                && row.fields.get("cause").map(String::as_str) == Some("revoked")
        })
    });
    assert_eq!(registration.close().await, Ok(()));
    {
        let rows = capture.rows.lock().unwrap();
        assert!(
            rows.iter()
                .any(|row| row.name == "global-shortcut-register")
        );
        for row in rows
            .iter()
            .filter(|row| row.name.starts_with("global-shortcut-"))
        {
            assert_eq!(
                row.fields.get("backend").map(String::as_str),
                Some("portal")
            );
        }
        let private = [
            "secret-id-canary",
            "revoked-id-canary",
            "CTRL+ALT+SHIFT+F9",
            "ctrl-alt-shift-f9",
            ASSIGNED,
            "/org/freedesktop/portal/desktop",
            "private shortcut description",
        ];
        let rendered = format!("{rows:?}\n{:?}", capture.warnings.lock().unwrap());
        for secret in private {
            assert!(!rendered.contains(secret), "log leaked {secret}");
        }
        for row in rows.iter() {
            assert!(row.fields.keys().all(|key| {
                !["id", "trigger", "session", "request", "path"].contains(&key.as_str())
            }));
            assert_ne!(row.level, Level::ERROR);
        }
        assert_eq!(capture.warnings.lock().unwrap().len(), 1);
    }

    // Install the callback before queuing activations. A second registration
    // parks the shared portal worker at its registration-complete trace point.
    // No timing sleeps between signals or UI pumping during the burst.
    for (signals, expected) in [
        (["Activated", "Deactivated", "Activated"], 2),
        (["Activated", "Activated", "Deactivated"], 1),
    ] {
        // Repetition exposes randomized selection across separate streams.
        for _ in 0..32 {
            let presses = Rc::new(Cell::new(0));
            let target = presses.clone();
            let req = cx.update(|cx| {
                ext.register_global_shortcut(cx, "burst", "ctrl-alt-shift-f9", move |_| {
                    target.set(target.get() + 1)
                })
            });
            let index = fake.state.lock().unwrap().binds.len();
            let bind = fake.bind(cx, index).await;
            fake.bound(&bind, 0).await;
            let registration = settle(cx, req).unwrap();
            let gate_req = cx.update(|cx| {
                ext.register_global_shortcut(cx, "burst-gate", "ctrl-alt-shift-f10", |_| {})
            });
            // Release before gate_req drops on failure: the worker holds its phase lock.
            let release = capture.gate.arm();
            let index = fake.state.lock().unwrap().binds.len();
            let gate_bind = fake.bind(cx, index).await;
            fake.bound(&gate_bind, 0).await;
            wait(cx, || capture.gate.state.lock().unwrap().1);
            fake.burst(&bind, &signals, "notes.burst").await;
            drop(release);
            let gate_registration = settle(cx, gate_req).unwrap();
            // The fake's emission fence does not wait for UI callback delivery.
            wait(cx, || presses.get() >= expected);
            drain(cx);
            assert_eq!(presses.get(), expected, "queued burst {signals:?}");
            assert_eq!(gate_registration.close().await, Ok(()));
            assert_eq!(registration.close().await, Ok(()));
        }
    }

    // Closed without a consent Response must log revocation and settle.
    let index = fake.state.lock().unwrap().binds.len();
    let req = request(cx, &ext, "pending-revoked-canary");
    let bind = fake.bind(cx, index).await;
    capture.rows.lock().unwrap().clear();
    fake.revoke(&bind).await;
    assert_eq!(
        settle(cx, req).unwrap_err(),
        GlobalShortcutError::Unavailable(yard_shell::GlobalShortcutUnavailable::Declined)
    );
    wait(cx, || {
        capture.rows.lock().unwrap().iter().any(|row| {
            row.name == "global-shortcut-unregister"
                && row.fields.get("cause").map(String::as_str) == Some("revoked")
        })
    });

    // Both failures share the installed service's Diagnostics: lifecycle
    // WARNs repeat, but the diagnostic WARN is emitted only once. Keep that
    // warning across iterations; clearing the capture does not reset Diagnostics.
    capture.warnings.lock().unwrap().clear();
    for mode in [CloseMode::Error, CloseMode::Hang] {
        let index = fake.state.lock().unwrap().binds.len();
        let req = request(cx, &ext, "close-failure-canary");
        let bind = fake.bind(cx, index).await;
        fake.bound(&bind, 0).await;
        let registration = settle(cx, req).unwrap();
        capture.rows.lock().unwrap().clear();
        let rows = capture.rows.clone();
        {
            let mut state = fake.state.lock().unwrap();
            state.session_close = mode;
            state.on_session_close = Some(Arc::new(move || {
                rows.lock().unwrap().push(Row {
                    name: "native-session-close".into(),
                    level: Level::DEBUG,
                    fields: BTreeMap::new(),
                });
            }));
        }
        // release_async logs and exits its span before the worker sends the
        // close reply, so awaiting close is the logging fence for both modes.
        assert_eq!(registration.close().await, Err(GlobalShortcutError::Failed));
        assert_eq!(
            *capture.warnings.lock().unwrap(),
            vec!["global shortcut native unregister failed"],
            "both close failures must share one diagnostic WARN"
        );
        {
            let rows = capture.rows.lock().unwrap();
            let group = rows
                .iter()
                .position(|row| {
                    row.name == "global-shortcut-unregister"
                        && row.fields.get("cause").map(String::as_str) == Some("close")
                })
                .unwrap();
            let native = rows
                .iter()
                .position(|row| row.name == "native-session-close")
                .unwrap();
            let finish = rows
                .iter()
                .rposition(|row| row.fields.get("result").map(String::as_str) == Some("failed"))
                .unwrap();
            let entered = rows
                .iter()
                .position(|row| row.name == "unregister-enter")
                .unwrap();
            let exited = rows
                .iter()
                .rposition(|row| row.name == "unregister-exit")
                .unwrap();
            assert!(
                group < entered && entered < native && native < finish && finish < exited,
                "unregister group must surround native Close: {rows:?}"
            );
            let warnings: Vec<_> = rows.iter().filter(|row| row.level == Level::WARN).collect();
            assert_eq!(
                warnings.len(),
                1,
                "each close failure must emit a lifecycle WARN"
            );
            assert!(
                warnings
                    .iter()
                    .all(|row| row.fields.get("message").map(String::as_str)
                        == Some("global shortcut native operation failed"))
            );
            let rendered = format!("{rows:?} {:?}", capture.warnings.lock().unwrap());
            for private in [
                "native-close-secret-canary",
                "close-failure-canary",
                "/org/freedesktop/portal/",
            ] {
                assert!(
                    !rendered.contains(private),
                    "close failure log leaked {private}"
                );
            }
        }
        fake.state.lock().unwrap().session_close = CloseMode::Ok;
        fake.state.lock().unwrap().on_session_close = None;
        // A genuine later portal revocation remains idempotent Ok, even after
        // an earlier explicit close has failed on this backend.
        let index = fake.state.lock().unwrap().binds.len();
        let req = request(cx, &ext, "after-failed-close");
        let bind = fake.bind(cx, index).await;
        fake.bound(&bind, 0).await;
        let registration = settle(cx, req).unwrap();
        fake.revoke(&bind).await;
        drain(cx);
        assert_eq!(registration.close().await, Ok(()));
    }

    // Pending consent uses a different cleanup branch from active close.
    // A completed Request may already be gone; that is not a release failure.
    for cause in ["drop", "quit"] {
        for mode in [CloseMode::Ok, CloseMode::Error, CloseMode::Hang] {
            let mut app = cx.new_app();
            let bus = PrivateBus::start(&mut app).unwrap();
            let fake = Fake::new(&bus, 1, false).await;
            let ext = install(&mut app, &bus);
            let req = request(&mut app, &ext, "pending-cleanup-secret-canary");
            let bind = fake.bind(&mut app, 0).await;
            let create = fake.state.lock().unwrap().creates[0].clone();
            fake.remove_request(&create).await;
            capture.rows.lock().unwrap().clear();
            capture.warnings.lock().unwrap().clear();
            let rows = capture.rows.clone();
            {
                let mut state = fake.state.lock().unwrap();
                state.session_close = mode;
                state.on_session_close = Some(Arc::new(move || {
                    rows.lock().unwrap().push(Row {
                        name: "native-session-close".into(),
                        level: Level::DEBUG,
                        fields: BTreeMap::new(),
                    });
                }));
            }
            if cause == "quit" {
                app.quit();
            }
            drop(req);
            let result = if matches!(mode, CloseMode::Ok) {
                "unregistered"
            } else {
                "failed"
            };
            wait(&mut app, || {
                capture.rows.lock().unwrap().iter().any(|row| {
                    row.fields.get("message").map(String::as_str)
                        == Some("global shortcut release finished")
                        && row.fields.get("result").map(String::as_str) == Some(result)
                })
            });
            drain(&mut app);
            let rows = capture.rows.lock().unwrap();
            let group = rows
                .iter()
                .position(|row| {
                    row.name == "global-shortcut-unregister"
                        && row.fields.get("cause").map(String::as_str) == Some(cause)
                        && row.fields.get("backend").map(String::as_str) == Some("portal")
                })
                .unwrap();
            let entered = rows
                .iter()
                .position(|row| row.name == "unregister-enter")
                .unwrap();
            let native = rows
                .iter()
                .position(|row| row.name == "native-session-close")
                .unwrap();
            let finish = rows
                .iter()
                .position(|row| {
                    row.fields.get("message").map(String::as_str)
                        == Some("global shortcut release finished")
                        && row.fields.get("result").map(String::as_str) == Some(result)
                })
                .unwrap();
            let exited = rows
                .iter()
                .rposition(|row| row.name == "unregister-exit")
                .unwrap();
            assert!(
                group < entered && entered < native && native < finish && finish < exited,
                "{cause} cleanup group must surround native Close: {rows:?}"
            );
            let warnings = capture.warnings.lock().unwrap();
            let trace_warnings: Vec<_> =
                rows.iter().filter(|row| row.level == Level::WARN).collect();
            if matches!(mode, CloseMode::Ok) {
                assert!(
                    warnings.is_empty(),
                    "absent request caused WARN: {warnings:?}"
                );
                assert!(
                    trace_warnings.is_empty(),
                    "absent request caused WARN: {rows:?}"
                );
            } else {
                assert_eq!(*warnings, vec!["global shortcut native unregister failed"]);
                assert_eq!(trace_warnings.len(), 1, "{rows:?}");
                assert_eq!(
                    trace_warnings[0].fields.get("message").map(String::as_str),
                    Some("global shortcut native operation failed")
                );
                assert_eq!(
                    trace_warnings[0]
                        .fields
                        .get("operation")
                        .map(String::as_str),
                    Some("unregister")
                );
            }
            let rendered = format!("{rows:?} {warnings:?}");
            for private in [
                "pending-cleanup-secret-canary",
                "native-close-secret-canary",
                "/org/freedesktop/portal/",
                create.request.as_str(),
                bind.request.as_str(),
                bind.session.as_str(),
            ] {
                assert!(
                    !rendered.contains(private),
                    "{cause} cleanup log leaked {private}"
                );
            }
            assert!(rows.iter().all(|row| row.level != Level::ERROR));
        }
    }

    // Cancellation wins before Session.Closed is observed. Remove the actual
    // Session interface while cleanup is paused, so Close must see UnknownObject.
    for cause in ["drop", "quit"] {
        let mut app = cx.new_app();
        let bus = PrivateBus::start(&mut app).unwrap();
        let fake = Arc::new(Fake::new(&bus, 1, false).await);
        let ext = install(&mut app, &bus);
        let req = request(&mut app, &ext, "absent-session-secret-canary");
        let bind = fake.bind(&mut app, 0).await;
        assert!(
            fake.state
                .lock()
                .unwrap()
                .open_sessions
                .contains(bind.session.as_str())
        );
        // BindShortcuts has started after successful CreateSession, but no
        // consent Response or Closed signal has been sent.
        capture.rows.lock().unwrap().clear();
        capture.warnings.lock().unwrap().clear();
        let _release = capture.cleanup_gate.arm();
        let gate = capture.cleanup_gate.clone();
        let remote = fake.clone();
        // GPUI quit waits synchronously for its observers. Remove the session
        // on another thread so it can race cleanup during that wait as well.
        let session = bind.clone();
        let removal = std::thread::spawn(move || {
            let _release = ReleaseGate(gate.clone());
            gate.wait_until_paused();
            futures::executor::block_on(async {
                remote.remove_session(&session).await;
                let close = remote
                    .conn
                    .call_method(
                        Some(SERVICE),
                        session.session.as_str(),
                        Some("org.freedesktop.portal.Session"),
                        "Close",
                        &(),
                    )
                    .await;
                assert!(
                    matches!(close, Err(zbus::Error::MethodError(ref name, _, _))
                        if name.as_str() == "org.freedesktop.DBus.Error.UnknownObject"),
                    "removed Session.Close must return UnknownObject: {close:?}"
                );
            });
        });
        if cause == "quit" {
            app.quit();
        }
        drop(req);
        wait(&mut app, || {
            capture.rows.lock().unwrap().iter().any(|row| {
                row.fields.get("message").map(String::as_str)
                    == Some("global shortcut release finished")
            })
        });
        removal.join().unwrap();
        drain(&mut app);
        let rows = capture.rows.lock().unwrap();
        let group = rows
            .iter()
            .position(|row| {
                row.name == "global-shortcut-unregister"
                    && row.fields.get("cause").map(String::as_str) == Some(cause)
                    && row.fields.get("backend").map(String::as_str) == Some("portal")
            })
            .unwrap();
        let entered = rows
            .iter()
            .position(|row| row.name == "unregister-enter")
            .unwrap();
        let finish = rows
            .iter()
            .position(|row| {
                row.fields.get("message").map(String::as_str)
                    == Some("global shortcut release finished")
            })
            .unwrap();
        let exited = rows
            .iter()
            .rposition(|row| row.name == "unregister-exit")
            .unwrap();
        assert!(
            group < entered && entered < finish && finish < exited,
            "{rows:?}"
        );
        let warnings = capture.warnings.lock().unwrap();
        assert!(
            warnings.is_empty(),
            "{cause}: absent session caused WARN: {warnings:?}"
        );
        assert!(
            rows.iter()
                .all(|row| row.level != Level::WARN && row.level != Level::ERROR),
            "{cause}: {rows:?}"
        );
        assert_eq!(
            rows[finish].fields.get("result").map(String::as_str),
            Some("unregistered")
        );
        assert!(
            !fake
                .state
                .lock()
                .unwrap()
                .closed_sessions
                .contains(&bind.session.to_string())
        );
        let rendered = format!("{rows:?} {warnings:?}");
        for private in [
            "absent-session-secret-canary",
            "/org/freedesktop/portal/",
            bind.session.as_str(),
        ] {
            assert!(
                !rendered.contains(private),
                "{cause} cleanup log leaked {private}"
            );
        }
    }
}
