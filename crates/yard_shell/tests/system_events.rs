//! State and event tests for `yard_shell/system_events` (#71 part A)
//! through the fake native seam (`SystemEventsBackend::memory`) and the real
//! `Extension` handle (`system_state`, `observe_system_events`).

#[path = "support/retry_time.rs"]
mod retry_time;

use gpui::{Subscription, TestAppContext};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    thread,
    time::{Duration, Instant},
};
use yard_shell::{
    self as shell, DisplayChangeFlags, Extension, NetworkStatus, PowerSource, ScriptedDriver,
    ScriptedField, SystemEvent, SystemEventsBackend, SystemReading, SystemState,
    WindowsPowerInputs,
};

fn full_available_state() -> SystemState {
    SystemState {
        power_source: SystemReading::Available(PowerSource::External),
        power_saver: SystemReading::Available(false),
        network: SystemReading::Available(NetworkStatus::Online),
        sleep_events: SystemReading::Available(()),
        display_events: SystemReading::Available(()),
    }
}

#[gpui::test]
fn initial_pending_and_async_first_readings_update_state_and_notify(cx: &mut TestAppContext) {
    let backend = SystemEventsBackend::memory();
    let ext = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        Extension::new(cx, "sync").unwrap()
    });

    assert_eq!(
        cx.read(|cx| ext.system_state(cx)),
        SystemState {
            power_source: SystemReading::Pending,
            power_saver: SystemReading::Pending,
            network: SystemReading::Pending,
            sleep_events: SystemReading::Pending,
            display_events: SystemReading::Pending,
        },
        "default memory backend must start with every field Pending"
    );

    let received = Rc::new(RefCell::new(Vec::new()));
    let _sub = cx.update(|cx| {
        let received = received.clone();
        ext.observe_system_events(cx, move |event, _| {
            received.borrow_mut().push(event);
        })
    });

    backend.emit_power_source(SystemReading::Available(PowerSource::Battery));
    backend.emit_power_saver(SystemReading::Available(true));
    backend.emit_network(SystemReading::Available(NetworkStatus::Limited));
    backend.emit_sleep_events(SystemReading::Available(()));
    backend.emit_display_events(SystemReading::Unavailable);
    cx.run_until_parked();

    assert_eq!(
        cx.read(|cx| ext.system_state(cx)),
        SystemState {
            power_source: SystemReading::Available(PowerSource::Battery),
            power_saver: SystemReading::Available(true),
            network: SystemReading::Available(NetworkStatus::Limited),
            sleep_events: SystemReading::Available(()),
            display_events: SystemReading::Unavailable,
        }
    );
    assert_eq!(
        *received.borrow(),
        vec![
            SystemEvent::PowerSourceChanged(SystemReading::Available(PowerSource::Battery)),
            SystemEvent::PowerSaverChanged(SystemReading::Available(true)),
            SystemEvent::NetworkChanged(SystemReading::Available(NetworkStatus::Limited)),
            SystemEvent::SleepEventsChanged(SystemReading::Available(())),
            SystemEvent::DisplayEventsChanged(SystemReading::Unavailable),
        ]
    );
}

#[gpui::test]
fn synchronous_initial_readings_and_all_power_and_network_variants(cx: &mut TestAppContext) {
    let initial = SystemState {
        power_source: SystemReading::Available(PowerSource::NotOnBattery),
        power_saver: SystemReading::Available(false),
        network: SystemReading::Available(NetworkStatus::Online),
        sleep_events: SystemReading::Available(()),
        display_events: SystemReading::Available(()),
    };
    let backend = SystemEventsBackend::memory().with_initial_state(initial);
    let ext = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        Extension::new(cx, "sync").unwrap()
    });

    assert_eq!(
        cx.read(|cx| ext.system_state(cx)),
        initial,
        "synchronous initial readings must be visible right after backend installation"
    );

    let received = Rc::new(RefCell::new(Vec::new()));
    let _sub = cx.update(|cx| {
        let received = received.clone();
        ext.observe_system_events(cx, move |event, _| {
            received.borrow_mut().push(event);
        })
    });

    for source in [
        PowerSource::External,
        PowerSource::Battery,
        PowerSource::Ups,
        PowerSource::BatteryOrUps,
        PowerSource::NotOnBattery,
    ] {
        backend.emit_power_source(SystemReading::Available(source));
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| ext.system_state(cx)).power_source,
            SystemReading::Available(source)
        );
    }

    for status in [
        NetworkStatus::Limited,
        NetworkStatus::Offline,
        NetworkStatus::Online,
    ] {
        backend.emit_network(SystemReading::Available(status));
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| ext.system_state(cx)).network,
            SystemReading::Available(status)
        );
    }

    assert_eq!(
        *received.borrow(),
        vec![
            SystemEvent::PowerSourceChanged(SystemReading::Available(PowerSource::External)),
            SystemEvent::PowerSourceChanged(SystemReading::Available(PowerSource::Battery)),
            SystemEvent::PowerSourceChanged(SystemReading::Available(PowerSource::Ups)),
            SystemEvent::PowerSourceChanged(SystemReading::Available(PowerSource::BatteryOrUps)),
            SystemEvent::PowerSourceChanged(SystemReading::Available(PowerSource::NotOnBattery)),
            SystemEvent::NetworkChanged(SystemReading::Available(NetworkStatus::Limited)),
            SystemEvent::NetworkChanged(SystemReading::Available(NetworkStatus::Offline)),
            SystemEvent::NetworkChanged(SystemReading::Available(NetworkStatus::Online)),
        ]
    );
}

#[gpui::test]
fn each_field_can_be_unavailable_independently(cx: &mut TestAppContext) {
    let cases = [
        (
            "power_source",
            SystemState {
                power_source: SystemReading::Unavailable,
                ..full_available_state()
            },
        ),
        (
            "power_saver",
            SystemState {
                power_saver: SystemReading::Unavailable,
                ..full_available_state()
            },
        ),
        (
            "network",
            SystemState {
                network: SystemReading::Unavailable,
                ..full_available_state()
            },
        ),
        (
            "sleep_events",
            SystemState {
                sleep_events: SystemReading::Unavailable,
                ..full_available_state()
            },
        ),
        (
            "display_events",
            SystemState {
                display_events: SystemReading::Unavailable,
                ..full_available_state()
            },
        ),
    ];

    for (label, expected) in cases {
        let app = cx.new_app();
        let backend = SystemEventsBackend::memory().with_initial_state(expected);
        let ext = app.update(|cx| {
            shell::set_system_events_backend(cx, backend.clone());
            Extension::new(cx, "probe").unwrap()
        });

        assert_eq!(
            app.read(|cx| ext.system_state(cx)),
            expected,
            "{label} unavailable must leave the other fields Available"
        );

        // An independent available field still updates normally.
        if label != "network" {
            backend.emit_network(SystemReading::Available(NetworkStatus::Offline));
            app.run_until_parked();
            assert_eq!(
                app.read(|cx| ext.system_state(cx)).network,
                SystemReading::Available(NetworkStatus::Offline),
                "network must still update when {label} is Unavailable"
            );
        } else {
            backend.emit_power_saver(SystemReading::Available(true));
            app.run_until_parked();
            assert_eq!(
                app.read(|cx| ext.system_state(cx)).power_saver,
                SystemReading::Available(true),
                "power_saver must still update when network is Unavailable"
            );
        }

        app.quit();
        app.run_until_parked();
    }
}

#[gpui::test]
fn service_loss_clears_stale_values_and_recovers_on_return(cx: &mut TestAppContext) {
    let backend = SystemEventsBackend::memory().with_initial_state(full_available_state());
    let ext = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        Extension::new(cx, "sync").unwrap()
    });

    let received = Rc::new(RefCell::new(Vec::new()));
    let _sub = cx.update(|cx| {
        let received = received.clone();
        ext.observe_system_events(cx, move |event, _| {
            received.borrow_mut().push(event);
        })
    });

    // Lose every service; no field may keep its previous Available value.
    backend.emit_power_source(SystemReading::Unavailable);
    backend.emit_power_saver(SystemReading::Unavailable);
    backend.emit_network(SystemReading::Unavailable);
    backend.emit_sleep_events(SystemReading::Unavailable);
    backend.emit_display_events(SystemReading::Unavailable);
    cx.run_until_parked();

    assert_eq!(
        cx.read(|cx| ext.system_state(cx)),
        SystemState {
            power_source: SystemReading::Unavailable,
            power_saver: SystemReading::Unavailable,
            network: SystemReading::Unavailable,
            sleep_events: SystemReading::Unavailable,
            display_events: SystemReading::Unavailable,
        },
        "losing services must replace Available readings with Unavailable (no stale values)"
    );

    // Repeating Unavailable while down emits nothing.
    received.borrow_mut().clear();
    backend.emit_power_source(SystemReading::Unavailable);
    backend.emit_network(SystemReading::Unavailable);
    cx.run_until_parked();
    assert!(
        received.borrow().is_empty(),
        "repeated Unavailable signals during one outage must not emit duplicate events"
    );

    // Recovering with both changed values and the prior value (External) emits recovery events.
    backend.emit_power_source(SystemReading::Available(PowerSource::External));
    backend.emit_power_saver(SystemReading::Available(true));
    backend.emit_network(SystemReading::Available(NetworkStatus::Offline));
    backend.emit_sleep_events(SystemReading::Available(()));
    backend.emit_display_events(SystemReading::Available(()));
    cx.run_until_parked();

    assert_eq!(
        cx.read(|cx| ext.system_state(cx)),
        SystemState {
            power_source: SystemReading::Available(PowerSource::External),
            power_saver: SystemReading::Available(true),
            network: SystemReading::Available(NetworkStatus::Offline),
            sleep_events: SystemReading::Available(()),
            display_events: SystemReading::Available(()),
        }
    );
    assert_eq!(
        *received.borrow(),
        vec![
            SystemEvent::PowerSourceChanged(SystemReading::Available(PowerSource::External)),
            SystemEvent::PowerSaverChanged(SystemReading::Available(true)),
            SystemEvent::NetworkChanged(SystemReading::Available(NetworkStatus::Offline)),
            SystemEvent::SleepEventsChanged(SystemReading::Available(())),
            SystemEvent::DisplayEventsChanged(SystemReading::Available(())),
        ]
    );
}

#[gpui::test]
fn did_wake_rereads_every_field_and_emits_only_actual_deltas(cx: &mut TestAppContext) {
    let backend = SystemEventsBackend::memory().with_initial_state(full_available_state());
    let ext = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        Extension::new(cx, "sync").unwrap()
    });
    assert_eq!(
        backend.read_count(),
        1,
        "startup must perform the initial read once"
    );

    let received = Rc::new(RefCell::new(Vec::new()));
    let _sub = cx.update(|cx| {
        let received = received.clone();
        ext.observe_system_events(cx, move |event, _| {
            received.borrow_mut().push(event);
        })
    });

    backend.emit_will_sleep();
    cx.run_until_parked();
    assert_eq!(*received.borrow(), vec![SystemEvent::WillSleep]);
    assert_eq!(backend.read_count(), 1);
    received.borrow_mut().clear();

    // Stage changes that happened while the computer was asleep without pushing signals:
    // power_source changed to Battery, power_saver stayed false, network became Unavailable,
    // sleep_events stayed Available, display_events became Unavailable.
    let post_wake = SystemState {
        power_source: SystemReading::Available(PowerSource::Battery),
        power_saver: SystemReading::Available(false),
        network: SystemReading::Unavailable,
        sleep_events: SystemReading::Available(()),
        display_events: SystemReading::Unavailable,
    };
    backend.set_staged_state(post_wake);
    backend.emit_did_wake();
    cx.run_until_parked();

    assert_eq!(
        backend.read_count(),
        2,
        "DidWake must trigger a fresh read of every field from the backend"
    );
    assert_eq!(cx.read(|cx| ext.system_state(cx)), post_wake);

    let events = received.borrow();
    assert_eq!(
        events.first(),
        Some(&SystemEvent::DidWake),
        "DidWake must be delivered: {events:#?}"
    );
    assert!(
        events.contains(&SystemEvent::PowerSourceChanged(SystemReading::Available(
            PowerSource::Battery
        ))),
        "post-wake power_source change must be emitted: {events:#?}"
    );
    assert!(
        events.contains(&SystemEvent::NetworkChanged(SystemReading::Unavailable)),
        "post-wake network unavailability must be emitted: {events:#?}"
    );
    assert!(
        events.contains(&SystemEvent::DisplayEventsChanged(
            SystemReading::Unavailable
        )),
        "post-wake display_events unavailability must be emitted: {events:#?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, SystemEvent::PowerSaverChanged(_))),
        "unchanged power_saver must not emit a spurious change after wake: {events:#?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, SystemEvent::SleepEventsChanged(_))),
        "unchanged sleep_events must not emit a spurious change after wake: {events:#?}"
    );
}

#[gpui::test]
fn duplicate_and_spurious_signals_are_merged_without_making_up_sleep_wake_pairs(
    cx: &mut TestAppContext,
) {
    let backend = SystemEventsBackend::memory().with_initial_state(full_available_state());
    let ext = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        Extension::new(cx, "sync").unwrap()
    });

    let received = Rc::new(RefCell::new(Vec::new()));
    let _sub = cx.update(|cx| {
        let received = received.clone();
        ext.observe_system_events(cx, move |event, _| {
            received.borrow_mut().push(event);
        })
    });

    // Repeated identical readings produce nothing.
    backend.emit_power_source(SystemReading::Available(PowerSource::External));
    backend.emit_power_saver(SystemReading::Available(false));
    backend.emit_network(SystemReading::Available(NetworkStatus::Online));
    backend.emit_display_changed(DisplayChangeFlags {
        bounds: false,
        refresh_rate: false,
    });
    cx.run_until_parked();
    assert!(
        received.borrow().is_empty(),
        "identical readings and empty display flags must emit nothing: {:?}",
        received.borrow()
    );

    // Same-tick burst collapsing repeated and intermediate values into one net delta.
    backend.emit_power_source(SystemReading::Available(PowerSource::Battery));
    backend.emit_power_source(SystemReading::Available(PowerSource::Battery));
    backend.emit_power_source(SystemReading::Available(PowerSource::Ups));
    cx.run_until_parked();
    assert_eq!(
        *received.borrow(),
        vec![SystemEvent::PowerSourceChanged(SystemReading::Available(
            PowerSource::Ups
        ))],
        "burst of power source changes must merge into a single net delta"
    );
    received.borrow_mut().clear();

    // Same-tick bounce back to current state emits nothing.
    backend.emit_network(SystemReading::Available(NetworkStatus::Offline));
    backend.emit_network(SystemReading::Available(NetworkStatus::Online));
    cx.run_until_parked();
    assert!(
        received.borrow().is_empty(),
        "burst returning to the already-published state must emit nothing: {:?}",
        received.borrow()
    );

    // A wake without a prior sleep is handled cleanly and never fabricates WillSleep.
    let reads_before = backend.read_count();
    backend.emit_did_wake();
    cx.run_until_parked();
    assert_eq!(
        *received.borrow(),
        vec![SystemEvent::DidWake],
        "DidWake without a prior WillSleep must emit only DidWake"
    );
    assert_eq!(
        backend.read_count(),
        reads_before + 1,
        "standalone DidWake must still re-read every field"
    );
    received.borrow_mut().clear();

    // Duplicate WillSleep signals merge and never fabricate a DidWake between them.
    backend.emit_will_sleep();
    backend.emit_will_sleep();
    cx.run_until_parked();
    assert_eq!(
        *received.borrow(),
        vec![SystemEvent::WillSleep],
        "duplicate WillSleep signals must merge without fabricating DidWake"
    );
    received.borrow_mut().clear();

    // A second WillSleep arriving later while still asleep does not fabricate DidWake either.
    backend.emit_will_sleep();
    cx.run_until_parked();
    assert!(
        received.borrow().is_empty(),
        "duplicate WillSleep while already asleep must be suppressed without fabricating DidWake: {:?}",
        received.borrow()
    );

    // Real wake then a second wake without another sleep must never fabricate WillSleep.
    backend.emit_did_wake();
    cx.run_until_parked();
    backend.emit_did_wake();
    cx.run_until_parked();
    assert!(
        !received.borrow().contains(&SystemEvent::WillSleep),
        "consecutive DidWake signals must never fabricate WillSleep: {:?}",
        received.borrow()
    );
}

#[gpui::test]
fn display_added_removed_and_changed_carry_fixed_flags(cx: &mut TestAppContext) {
    let backend = SystemEventsBackend::memory().with_initial_state(full_available_state());
    let ext = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        Extension::new(cx, "layout").unwrap()
    });

    let received = Rc::new(RefCell::new(Vec::new()));
    let _sub = cx.update(|cx| {
        let received = received.clone();
        ext.observe_system_events(cx, move |event, _| {
            received.borrow_mut().push(event);
        })
    });

    backend.emit_display_added();
    cx.run_until_parked();
    backend.emit_display_changed(DisplayChangeFlags {
        bounds: true,
        refresh_rate: false,
    });
    cx.run_until_parked();
    backend.emit_display_changed(DisplayChangeFlags {
        bounds: false,
        refresh_rate: true,
    });
    cx.run_until_parked();
    backend.emit_display_changed(DisplayChangeFlags {
        bounds: true,
        refresh_rate: true,
    });
    cx.run_until_parked();
    backend.emit_display_removed();
    cx.run_until_parked();

    assert_eq!(
        *received.borrow(),
        vec![
            SystemEvent::DisplayAdded,
            SystemEvent::DisplayChanged(DisplayChangeFlags {
                bounds: true,
                refresh_rate: false,
            }),
            SystemEvent::DisplayChanged(DisplayChangeFlags {
                bounds: false,
                refresh_rate: true,
            }),
            SystemEvent::DisplayChanged(DisplayChangeFlags {
                bounds: true,
                refresh_rate: true,
            }),
            SystemEvent::DisplayRemoved,
        ]
    );
}

#[gpui::test]
fn state_updates_before_handlers_run_and_handlers_run_on_ui_thread(cx: &mut TestAppContext) {
    let ui_thread = cx.read(|_| thread::current().id());
    let backend = SystemEventsBackend::memory().with_initial_state(full_available_state());
    let (alpha, beta) = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        (
            Extension::new(cx, "alpha").unwrap(),
            Extension::new(cx, "beta").unwrap(),
        )
    });

    let observed_by_alpha = Rc::new(RefCell::new(Vec::new()));
    let observed_by_beta = Rc::new(RefCell::new(Vec::new()));
    let handler_threads = Rc::new(RefCell::new(Vec::new()));

    let (_sub_a, _sub_b) = cx.update(|cx| {
        let alpha_ext = alpha.clone();
        let observed_by_alpha = observed_by_alpha.clone();
        let handler_threads = handler_threads.clone();
        let sub_a = alpha.observe_system_events(cx, move |event, cx| {
            handler_threads.borrow_mut().push(thread::current().id());
            observed_by_alpha
                .borrow_mut()
                .push((event, alpha_ext.system_state(cx)));
        });

        let beta_ext = beta.clone();
        let observed_by_beta = observed_by_beta.clone();
        let sub_b = beta.observe_system_events(cx, move |event, cx| {
            observed_by_beta
                .borrow_mut()
                .push((event, beta_ext.system_state(cx)));
        });
        (sub_a, sub_b)
    });

    // Push signals from a background OS thread to verify UI-thread marshalling.
    let worker_backend = backend.clone();
    thread::spawn(move || {
        worker_backend.emit_power_source(SystemReading::Available(PowerSource::Battery));
        worker_backend.emit_power_saver(SystemReading::Available(true));
        worker_backend.emit_network(SystemReading::Available(NetworkStatus::Offline));
    })
    .join()
    .unwrap();
    cx.run_until_parked();

    let alpha_log = observed_by_alpha.borrow();
    assert_eq!(alpha_log.len(), 3);
    for (event, snapshot) in alpha_log.iter() {
        match *event {
            SystemEvent::PowerSourceChanged(reading) => {
                assert_eq!(
                    snapshot.power_source, reading,
                    "state must already hold new power_source before handler runs"
                );
            }
            SystemEvent::PowerSaverChanged(reading) => {
                assert_eq!(
                    snapshot.power_saver, reading,
                    "state must already hold new power_saver before handler runs"
                );
            }
            SystemEvent::NetworkChanged(reading) => {
                assert_eq!(
                    snapshot.network, reading,
                    "state must already hold new network before handler runs"
                );
            }
            other => panic!("unexpected event {other:?}"),
        }
    }
    assert_eq!(
        *observed_by_beta.borrow(),
        *alpha_log,
        "a second extension must observe the same events and committed state"
    );
    assert!(
        !handler_threads.borrow().is_empty()
            && handler_threads.borrow().iter().all(|&id| id == ui_thread),
        "all handlers must run on the UI thread ({ui_thread:?}), got {:?}",
        handler_threads.borrow()
    );
}

#[gpui::test]
fn handler_can_subscribe_and_drop_subscriptions_reentrantly_inside_callback(
    cx: &mut TestAppContext,
) {
    let backend = SystemEventsBackend::memory().with_initial_state(full_available_state());
    let ext = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        Extension::new(cx, "sync").unwrap()
    });

    let self_calls = Rc::new(Cell::new(0usize));
    let added_calls = Rc::new(RefCell::new(Vec::new()));
    let sibling_calls = Rc::new(Cell::new(0usize));

    let self_sub: Rc<RefCell<Option<Subscription>>> = Rc::new(RefCell::new(None));
    let added_sub: Rc<RefCell<Option<Subscription>>> = Rc::new(RefCell::new(None));
    let sibling_sub: Rc<RefCell<Option<Subscription>>> = Rc::new(RefCell::new(None));

    cx.update(|cx| {
        let ext_for_cb = ext.clone();
        let self_calls_cb = self_calls.clone();
        let self_sub_cb = self_sub.clone();
        let added_calls_cb = added_calls.clone();
        let added_sub_cb = added_sub.clone();
        let sibling_sub_cb = sibling_sub.clone();

        let sub = ext.observe_system_events(cx, move |_event, cx| {
            let n = self_calls_cb.get() + 1;
            self_calls_cb.set(n);
            if n == 1 {
                // Subscribe a new handler AND drop sibling's subscription inside this callback.
                let added_calls = added_calls_cb.clone();
                let new_sub = ext_for_cb.observe_system_events(cx, move |event, _| {
                    added_calls.borrow_mut().push(event);
                });
                *added_sub_cb.borrow_mut() = Some(new_sub);
                drop(sibling_sub_cb.borrow_mut().take());
                // Also drop our own subscription inside the callback.
                drop(self_sub_cb.borrow_mut().take());
            }
        });
        *self_sub.borrow_mut() = Some(sub);

        let sibling_calls_cb = sibling_calls.clone();
        let sib = ext.observe_system_events(cx, move |_event, _| {
            sibling_calls_cb.set(sibling_calls_cb.get() + 1);
        });
        *sibling_sub.borrow_mut() = Some(sib);
    });

    // First event triggers self-drop, sibling-drop, and subscribing `added`.
    backend.emit_power_source(SystemReading::Available(PowerSource::Battery));
    cx.run_until_parked();
    assert_eq!(self_calls.get(), 1);
    assert_eq!(
        sibling_calls.get(),
        0,
        "a sibling dropped before its turn must not run for the current event"
    );
    assert!(
        added_calls.borrow().is_empty(),
        "a handler subscribed during delivery must not receive the already-in-progress event"
    );

    // Second event must reach only the newly subscribed handler.
    backend.emit_network(SystemReading::Available(NetworkStatus::Offline));
    cx.run_until_parked();
    assert_eq!(
        self_calls.get(),
        1,
        "a handler that dropped its own subscription must never run again"
    );
    assert_eq!(sibling_calls.get(), 0);
    assert_eq!(
        *added_calls.borrow(),
        vec![SystemEvent::NetworkChanged(SystemReading::Available(
            NetworkStatus::Offline
        ))],
        "a handler subscribed inside a callback must receive subsequent events"
    );
}

#[gpui::test]
fn dropped_subscription_receives_nothing_while_other_observers_stay_active(
    cx: &mut TestAppContext,
) {
    let backend = SystemEventsBackend::memory().with_initial_state(full_available_state());
    let (alpha, beta) = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        (
            Extension::new(cx, "alpha").unwrap(),
            Extension::new(cx, "beta").unwrap(),
        )
    });

    let alpha_events = Rc::new(RefCell::new(Vec::new()));
    let beta_events = Rc::new(RefCell::new(Vec::new()));

    let (alpha_sub, _beta_sub) = cx.update(|cx| {
        let alpha_events = alpha_events.clone();
        let alpha_sub = alpha.observe_system_events(cx, move |event, _| {
            alpha_events.borrow_mut().push(event);
        });
        let beta_events = beta_events.clone();
        let beta_sub = beta.observe_system_events(cx, move |event, _| {
            beta_events.borrow_mut().push(event);
        });
        (alpha_sub, beta_sub)
    });

    backend.emit_power_saver(SystemReading::Available(true));
    cx.run_until_parked();
    assert_eq!(alpha_events.borrow().len(), 1);
    assert_eq!(beta_events.borrow().len(), 1);

    drop(alpha_sub);

    backend.emit_power_source(SystemReading::Available(PowerSource::Battery));
    backend.emit_network(SystemReading::Available(NetworkStatus::Offline));
    backend.emit_will_sleep();
    backend.emit_did_wake();
    backend.emit_display_added();
    backend.emit_display_removed();
    backend.emit_display_changed(DisplayChangeFlags {
        bounds: true,
        refresh_rate: false,
    });
    cx.run_until_parked();

    assert_eq!(
        alpha_events.borrow().len(),
        1,
        "dropped subscription must receive no further events"
    );
    assert!(
        beta_events.borrow().len() > 1,
        "remaining active subscription must continue receiving events"
    );
}

#[gpui::test]
fn restarted_sleep_source_delivers_standalone_wake_and_rereads_fields(cx: &mut TestAppContext) {
    let backend = SystemEventsBackend::memory().with_initial_state(full_available_state());
    let ext = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        Extension::new(cx, "sync").unwrap()
    });
    assert_eq!(backend.read_count(), 1);

    let received = Rc::new(RefCell::new(Vec::new()));
    let _sub = cx.update(|cx| {
        let received = received.clone();
        ext.observe_system_events(cx, move |event, _| {
            received.borrow_mut().push(event);
        })
    });

    // Establish an earlier wake so deduplication remembers the awake phase.
    backend.emit_will_sleep();
    cx.run_until_parked();
    backend.emit_did_wake();
    cx.run_until_parked();
    assert_eq!(backend.read_count(), 2);
    received.borrow_mut().clear();

    // Sleep source goes away (missing a subsequent WillSleep) and returns.
    backend.emit_sleep_events(SystemReading::Unavailable);
    cx.run_until_parked();
    backend.emit_sleep_events(SystemReading::Available(()));
    cx.run_until_parked();
    received.borrow_mut().clear();

    let post_restart = SystemState {
        power_source: SystemReading::Available(PowerSource::Battery),
        power_saver: SystemReading::Available(true),
        network: SystemReading::Available(NetworkStatus::Offline),
        sleep_events: SystemReading::Available(()),
        display_events: SystemReading::Available(()),
    };
    backend.set_staged_state(post_restart);
    backend.emit_did_wake();
    cx.run_until_parked();

    assert!(
        received.borrow().contains(&SystemEvent::DidWake),
        "standalone DidWake from a restarted sleep source must be delivered: {:?}",
        received.borrow()
    );
    assert_eq!(
        backend.read_count(),
        3,
        "standalone DidWake after sleep source restart must re-read every field"
    );
    assert_eq!(cx.read(|cx| ext.system_state(cx)), post_restart);

    // Same-tick loss and return (fast restart) before another standalone DidWake must also
    // reset deduplication and re-read every field.
    received.borrow_mut().clear();
    let post_fast_restart = full_available_state();
    backend.emit_sleep_events(SystemReading::Unavailable);
    backend.emit_sleep_events(SystemReading::Available(()));
    backend.set_staged_state(post_fast_restart);
    backend.emit_did_wake();
    cx.run_until_parked();

    assert!(
        received.borrow().contains(&SystemEvent::DidWake),
        "standalone DidWake after a same-batch sleep source restart must be delivered: {:?}",
        received.borrow()
    );
    assert_eq!(
        backend.read_count(),
        4,
        "standalone DidWake after a same-batch sleep source restart must re-read every field"
    );
    assert_eq!(cx.read(|cx| ext.system_state(cx)), post_fast_restart);
}

#[gpui::test]
fn quit_during_pending_read_completes_within_shutdown_timeout_and_stops_handlers(
    cx: &mut TestAppContext,
) {
    let mut retries = retry_time::RetryBudget::standard();
    loop {
        let app = cx.new_app();
        let backend = SystemEventsBackend::memory();
        let ext = app.update(|cx| {
            shell::set_system_events_backend(cx, backend.clone());
            Extension::new(cx, "sync").unwrap()
        });
        assert_eq!(
            app.read(|cx| ext.system_state(cx)),
            SystemState::default(),
            "every field must still be Pending when quit begins"
        );

        let received = Rc::new(RefCell::new(Vec::new()));
        let _sub = app.update(|cx| {
            let received = received.clone();
            ext.observe_system_events(cx, move |event, _| {
                received.borrow_mut().push(event);
            })
        });

        let started = Instant::now();
        app.quit();
        let elapsed = started.elapsed();

        // Late readings and events arriving after quit must never invoke any handler.
        backend.emit_power_source(SystemReading::Available(PowerSource::Battery));
        backend.emit_power_saver(SystemReading::Available(true));
        backend.emit_network(SystemReading::Available(NetworkStatus::Online));
        backend.emit_will_sleep();
        backend.emit_did_wake();
        backend.emit_display_added();
        app.run_until_parked();

        assert!(
            received.borrow().is_empty(),
            "no handler may run during or after quit: {:?}",
            received.borrow()
        );

        if elapsed <= gpui::SHUTDOWN_TIMEOUT {
            return;
        }
        retries.fail_or_retry(format_args!(
            "quit during pending read took {elapsed:?}, exceeding GPUI SHUTDOWN_TIMEOUT {:?}",
            gpui::SHUTDOWN_TIMEOUT
        ));
    }
}

#[gpui::test]
fn gpui_sleep_callback_runs_will_sleep_handler_before_returning(cx: &mut TestAppContext) {
    let ui_thread = cx.read(|_| thread::current().id());
    let driver = ScriptedDriver::default();
    driver.set_readings(full_available_state());
    // Hold a native read indefinitely to prove synchronous GPUI sleep delivery is never blocked.
    driver.set_read_delay(ScriptedField::Network, None);
    let backend = SystemEventsBackend::scripted_for_tests(driver.clone());

    let ext = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        Extension::new(cx, "sync").unwrap()
    });
    cx.run_until_parked();

    let received = Rc::new(RefCell::new(Vec::new()));
    let handler_threads = Rc::new(RefCell::new(Vec::new()));
    let _sub = cx.update(|cx| {
        let received = received.clone();
        let handler_threads = handler_threads.clone();
        ext.observe_system_events(cx, move |event, _| {
            handler_threads.borrow_mut().push(thread::current().id());
            received.borrow_mut().push(event);
        })
    });

    // Without pumping the executor, WillSleep must have run by the time
    // simulate_gpui_sleep_for_tests returns.
    cx.update(|cx| {
        assert!(received.borrow().is_empty());
        backend.simulate_gpui_sleep_for_tests(cx);
        assert_eq!(
            *received.borrow(),
            vec![SystemEvent::WillSleep],
            "WillSleep handler must have run before simulate_gpui_sleep_for_tests returned"
        );
        assert_eq!(
            *handler_threads.borrow(),
            vec![ui_thread],
            "WillSleep handler must run on the UI thread inside the GPUI callback"
        );

        // A duplicate sleep while already asleep must be suppressed synchronously too.
        backend.simulate_gpui_sleep_for_tests(cx);
        assert_eq!(
            received.borrow().len(),
            1,
            "duplicate WillSleep while asleep must not re-invoke the handler"
        );
    });

    // Wake also runs synchronously before returning and schedules a refresh of scripted fields.
    received.borrow_mut().clear();
    let reads_before = driver.read_attempts(ScriptedField::PowerSource);
    driver.set_readings(SystemState {
        power_source: SystemReading::Available(PowerSource::Battery),
        ..full_available_state()
    });
    cx.update(|cx| {
        backend.simulate_gpui_wake_for_tests(cx);
        assert_eq!(
            *received.borrow(),
            vec![SystemEvent::DidWake],
            "DidWake handler must have run before simulate_gpui_wake_for_tests returned"
        );
    });
    cx.run_until_parked();
    assert!(
        driver.read_attempts(ScriptedField::PowerSource) > reads_before,
        "DidWake via GPUI callback must trigger a fresh read of scripted fields"
    );
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_source,
        SystemReading::Available(PowerSource::Battery)
    );
}

#[gpui::test]
fn partial_registration_failure_stays_unavailable_and_recovers_on_60s_retry_without_wake(
    cx: &mut TestAppContext,
) {
    let driver = ScriptedDriver::default();
    driver.set_readings(full_available_state());
    driver.set_registration_success(ScriptedField::Network, false);
    let backend = SystemEventsBackend::scripted_for_tests(driver.clone());

    let ext = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        Extension::new(cx, "sync").unwrap()
    });
    let received = Rc::new(RefCell::new(Vec::new()));
    let _sub = cx.update(|cx| {
        let received = received.clone();
        ext.observe_system_events(cx, move |event, _| {
            received.borrow_mut().push(event);
        })
    });
    cx.run_until_parked();

    let state = cx.read(|cx| ext.system_state(cx));
    assert_eq!(
        state.power_source,
        SystemReading::Available(PowerSource::External)
    );
    assert_eq!(state.power_saver, SystemReading::Available(false));
    assert_eq!(state.sleep_events, SystemReading::Available(()));
    assert_eq!(
        state.network,
        SystemReading::Unavailable,
        "a field whose native registration failed must be Unavailable, never a frozen snapshot"
    );
    assert_eq!(driver.registration_attempts(ScriptedField::Network), 1);
    assert_eq!(driver.read_attempts(ScriptedField::Network), 0);

    // Other fields keep updating normally while network is waiting for retry.
    received.borrow_mut().clear();
    driver.set_readings(SystemState {
        power_source: SystemReading::Available(PowerSource::Battery),
        network: SystemReading::Available(NetworkStatus::Limited),
        ..full_available_state()
    });
    driver.refresh_field(ScriptedField::PowerSource);
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_source,
        SystemReading::Available(PowerSource::Battery)
    );
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).network,
        SystemReading::Unavailable
    );

    // Allow the next registration to succeed, and verify retry waits the full 60s with no wake.
    received.borrow_mut().clear();
    driver.set_registration_success(ScriptedField::Network, true);
    cx.executor().advance_clock(Duration::from_secs(59));
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).network,
        SystemReading::Unavailable,
        "network must remain Unavailable before the 60-second retry elapses"
    );
    assert_eq!(driver.registration_attempts(ScriptedField::Network), 1);
    assert_eq!(driver.read_attempts(ScriptedField::Network), 0);

    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(
        driver.registration_attempts(ScriptedField::Network),
        2,
        "network must retry registration at 60 seconds without a wake"
    );
    assert_eq!(driver.read_attempts(ScriptedField::Network), 1);
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).network,
        SystemReading::Available(NetworkStatus::Limited)
    );
    assert_eq!(
        *received.borrow(),
        vec![SystemEvent::NetworkChanged(SystemReading::Available(
            NetworkStatus::Limited
        ))]
    );
}

#[gpui::test]
fn registration_failure_after_prior_success_clears_stale_value_and_recovers_on_60s_retry(
    cx: &mut TestAppContext,
) {
    let driver = ScriptedDriver::default();
    driver.set_readings(full_available_state());
    let backend = SystemEventsBackend::scripted_for_tests(driver.clone());

    let ext = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        Extension::new(cx, "sync").unwrap()
    });
    let received = Rc::new(RefCell::new(Vec::new()));
    let _sub = cx.update(|cx| {
        let received = received.clone();
        ext.observe_system_events(cx, move |event, _| {
            received.borrow_mut().push(event);
        })
    });
    cx.run_until_parked();

    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_source,
        SystemReading::Available(PowerSource::External)
    );
    assert_eq!(driver.registration_attempts(ScriptedField::PowerSource), 1);
    assert_eq!(driver.read_attempts(ScriptedField::PowerSource), 1);
    received.borrow_mut().clear();

    // Lose the active registration and have the first 60s retry fail as well.
    driver.set_registration_success(ScriptedField::PowerSource, false);
    driver.lose_registration(ScriptedField::PowerSource);
    cx.run_until_parked();

    let state = cx.read(|cx| ext.system_state(cx));
    assert_eq!(
        state.power_source,
        SystemReading::Unavailable,
        "losing an active registration must clear the prior Available reading immediately"
    );
    assert_eq!(
        state.network,
        SystemReading::Available(NetworkStatus::Online),
        "other fields must remain Available when power_source loses its registration"
    );
    assert_eq!(
        *received.borrow(),
        vec![SystemEvent::PowerSourceChanged(SystemReading::Unavailable)]
    );
    received.borrow_mut().clear();

    // At 59s: still Unavailable, no retry yet.
    cx.executor().advance_clock(Duration::from_secs(59));
    cx.run_until_parked();
    assert_eq!(driver.registration_attempts(ScriptedField::PowerSource), 1);
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_source,
        SystemReading::Unavailable
    );

    // At 60s: retry runs and fails, staying Unavailable with no duplicate event.
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(driver.registration_attempts(ScriptedField::PowerSource), 2);
    assert_eq!(driver.read_attempts(ScriptedField::PowerSource), 1);
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_source,
        SystemReading::Unavailable
    );
    assert!(received.borrow().is_empty());

    // Now allow the next 60s retry to succeed with a new value, with no wake.
    driver.set_registration_success(ScriptedField::PowerSource, true);
    driver.set_readings(SystemState {
        power_source: SystemReading::Available(PowerSource::Battery),
        ..full_available_state()
    });
    cx.executor().advance_clock(Duration::from_secs(59));
    cx.run_until_parked();
    assert_eq!(driver.registration_attempts(ScriptedField::PowerSource), 2);
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_source,
        SystemReading::Unavailable
    );

    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(driver.registration_attempts(ScriptedField::PowerSource), 3);
    assert_eq!(driver.read_attempts(ScriptedField::PowerSource), 2);
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_source,
        SystemReading::Available(PowerSource::Battery)
    );
    assert_eq!(
        *received.borrow(),
        vec![SystemEvent::PowerSourceChanged(SystemReading::Available(
            PowerSource::Battery
        ))]
    );
}

#[gpui::test]
fn native_call_held_past_5s_does_not_block_other_fields_or_sleep_signals(cx: &mut TestAppContext) {
    let driver = ScriptedDriver::default();
    driver.set_readings(full_available_state());
    driver.set_read_delay(ScriptedField::Network, None);
    let backend = SystemEventsBackend::scripted_for_tests(driver.clone());

    let ext = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        Extension::new(cx, "sync").unwrap()
    });
    let received = Rc::new(RefCell::new(Vec::new()));
    let _sub = cx.update(|cx| {
        let received = received.clone();
        ext.observe_system_events(cx, move |event, _| {
            received.borrow_mut().push(event);
        })
    });
    cx.run_until_parked();

    // Other fields settle immediately even though network's native read is held.
    let state = cx.read(|cx| ext.system_state(cx));
    assert_eq!(
        state.power_source,
        SystemReading::Available(PowerSource::External)
    );
    assert_eq!(state.power_saver, SystemReading::Available(false));
    assert_eq!(state.sleep_events, SystemReading::Available(()));
    assert_eq!(state.network, SystemReading::Pending);
    received.borrow_mut().clear();

    // While network is held before the 5s limit, another field and sleep signals still flow.
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    driver.set_readings(SystemState {
        power_source: SystemReading::Available(PowerSource::Battery),
        ..full_available_state()
    });
    driver.refresh_field(ScriptedField::PowerSource);
    driver.emit_sleep(true);
    cx.run_until_parked();

    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_source,
        SystemReading::Available(PowerSource::Battery)
    );
    assert!(
        received.borrow().contains(&SystemEvent::WillSleep),
        "held native read must not delay WillSleep delivery: {:?}",
        received.borrow()
    );
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).network,
        SystemReading::Pending
    );

    // Still Pending at 4s, then Unavailable at 5s.
    received.borrow_mut().clear();
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).network,
        SystemReading::Pending
    );

    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).network,
        SystemReading::Unavailable,
        "a native call held past 5s must time out to Unavailable"
    );
    assert_eq!(
        *received.borrow(),
        vec![SystemEvent::NetworkChanged(SystemReading::Unavailable)]
    );

    // Recover network, then hold a subsequent call past 5s (10s delay):
    // other fields and sleep/wake signals still proceed, and network clears its stale value at 5s.
    driver.set_read_delay(ScriptedField::Network, Some(Duration::ZERO));
    driver.refresh_field(ScriptedField::Network);
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).network,
        SystemReading::Available(NetworkStatus::Online)
    );

    received.borrow_mut().clear();
    driver.set_read_delay(ScriptedField::Network, Some(Duration::from_secs(10)));
    driver.refresh_field(ScriptedField::Network);
    cx.run_until_parked();

    cx.executor().advance_clock(Duration::from_secs(2));
    driver.set_readings(SystemState {
        power_source: SystemReading::Available(PowerSource::Battery),
        power_saver: SystemReading::Available(true),
        ..full_available_state()
    });
    driver.refresh_field(ScriptedField::PowerSaver);
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_saver,
        SystemReading::Available(true),
        "another field must still update while network is held past 5s"
    );

    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).network,
        SystemReading::Unavailable,
        "a subsequent native call held past 5s must time out to Unavailable without keeping a stale value"
    );

    // DidWake also arrives immediately while another native call is held indefinitely.
    received.borrow_mut().clear();
    driver.set_read_delay(ScriptedField::PowerSource, None);
    driver.refresh_field(ScriptedField::PowerSource);
    cx.run_until_parked();
    driver.emit_sleep(false);
    cx.run_until_parked();
    assert!(
        received.borrow().contains(&SystemEvent::DidWake),
        "held native read must not delay DidWake delivery: {:?}",
        received.borrow()
    );
}

#[gpui::test]
fn quit_during_pending_native_read_acknowledges_teardown_within_shutdown_timeout_and_stops_handlers(
    cx: &mut TestAppContext,
) {
    let mut retries = retry_time::RetryBudget::standard();
    loop {
        let app = cx.new_app();
        let driver = ScriptedDriver::default();
        driver.set_readings(full_available_state());
        driver.set_read_delay(ScriptedField::PowerSource, None);
        driver.set_read_delay(ScriptedField::Network, None);
        let backend = SystemEventsBackend::scripted_for_tests(driver.clone());

        let ext = app.update(|cx| {
            shell::set_system_events_backend(cx, backend.clone());
            Extension::new(cx, "sync").unwrap()
        });
        app.run_until_parked();

        let state = app.read(|cx| ext.system_state(cx));
        assert_eq!(state.power_source, SystemReading::Pending);
        assert_eq!(state.network, SystemReading::Pending);
        assert!(driver.read_attempts(ScriptedField::PowerSource) >= 1);
        assert!(driver.read_attempts(ScriptedField::Network) >= 1);
        assert!(!driver.stopped());

        let received = Rc::new(RefCell::new(Vec::new()));
        let _sub = app.update(|cx| {
            let received = received.clone();
            ext.observe_system_events(cx, move |event, _| {
                received.borrow_mut().push(event);
            })
        });

        let started = Instant::now();
        app.quit();
        let elapsed = started.elapsed();
        assert!(
            driver.stopped(),
            "native worker must acknowledge teardown during quit while reads are pending"
        );
        assert!(
            received.borrow().is_empty(),
            "no handler may run during quit: {:?}",
            received.borrow()
        );

        // Late readings and sleep/wake signals after quit must never invoke any handler.
        driver.set_read_delay(ScriptedField::PowerSource, Some(Duration::ZERO));
        driver.set_read_delay(ScriptedField::Network, Some(Duration::ZERO));
        driver.refresh_field(ScriptedField::PowerSource);
        driver.refresh_field(ScriptedField::Network);
        driver.emit_sleep(true);
        driver.emit_sleep(false);
        app.update(|cx| {
            backend.simulate_gpui_sleep_for_tests(cx);
            backend.simulate_gpui_wake_for_tests(cx);
        });
        app.run_until_parked();

        assert!(
            received.borrow().is_empty(),
            "no handler may run after quit: {:?}",
            received.borrow()
        );

        if elapsed <= gpui::SHUTDOWN_TIMEOUT {
            return;
        }
        retries.fail_or_retry(format_args!(
            "quit during pending native read took {elapsed:?}, exceeding GPUI SHUTDOWN_TIMEOUT {:?}",
            gpui::SHUTDOWN_TIMEOUT
        ));
    }
}

#[gpui::test]
fn windows_power_reconciliation_keeps_fresh_subtype_refreshes_on_wake_and_uses_coarse_without_subtype(
    cx: &mut TestAppContext,
) {
    // 1. Subtype kept over coarse status while fresh, and refreshed on wake.
    let inputs = WindowsPowerInputs::default();
    inputs.set_snapshot(Some((0, 1, 0))); // AC offline, battery present, saver off
    inputs.set_source_registration(true, Some(Some(PowerSource::Ups)));
    inputs.set_saver_registration(true, Some(Some(false)));
    let driver = ScriptedDriver::default().with_windows_power_inputs(inputs.clone());
    driver.set_readings(full_available_state());
    let backend = SystemEventsBackend::scripted_for_tests(driver);

    let ext = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        Extension::new(cx, "power").unwrap()
    });
    cx.run_until_parked();

    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_source,
        SystemReading::Available(PowerSource::Ups),
        "detailed UPS subtype must win over coarse AC-offline status"
    );
    assert_eq!(inputs.registration_attempts(), (1, 1));

    // A live subtype callback updates the reading while still overriding coarse status.
    inputs.emit_source(Some(PowerSource::Battery));
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_source,
        SystemReading::Available(PowerSource::Battery)
    );

    // Wake re-registers to refresh the subtype; while the replacement callback is pending
    // (within the 5s freshness window), the prior subtype is kept over coarse status.
    inputs.set_source_registration(true, None);
    cx.update(|cx| backend.simulate_gpui_wake_for_tests(cx));
    cx.run_until_parked();
    assert_eq!(
        inputs.registration_attempts(),
        (2, 2),
        "wake must refresh Windows power registrations"
    );
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_source,
        SystemReading::Available(PowerSource::Battery),
        "prior subtype must be kept over coarse status immediately after wake while fresh"
    );

    cx.executor().advance_clock(Duration::from_secs(4));
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_source,
        SystemReading::Available(PowerSource::Battery),
        "prior subtype must remain fresh until the 5-second deadline"
    );

    // Fresh callback arrives before 5s and replaces the prior subtype permanently.
    inputs.emit_source(Some(PowerSource::Ups));
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_source,
        SystemReading::Available(PowerSource::Ups)
    );
    cx.executor().advance_clock(Duration::from_secs(10));
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_source,
        SystemReading::Available(PowerSource::Ups),
        "a fresh callback after wake must not expire"
    );

    // A subsequent wake where no new subtype callback arrives expires the prior subtype
    // after 5s and falls back to coarse BatteryOrUps.
    inputs.set_source_registration(true, None);
    cx.update(|cx| {
        backend.simulate_gpui_sleep_for_tests(cx);
        backend.simulate_gpui_wake_for_tests(cx);
    });
    cx.run_until_parked();
    assert_eq!(inputs.registration_attempts(), (3, 3));
    cx.executor().advance_clock(Duration::from_secs(4));
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_source,
        SystemReading::Available(PowerSource::Ups)
    );
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_source,
        SystemReading::Available(PowerSource::BatteryOrUps),
        "without a fresh subtype callback after wake, power_source must fall back to coarse BatteryOrUps"
    );

    // A wake whose re-registration immediately delivers a subtype refreshes it at once.
    inputs.set_source_registration(true, Some(Some(PowerSource::Battery)));
    cx.update(|cx| {
        backend.simulate_gpui_sleep_for_tests(cx);
        backend.simulate_gpui_wake_for_tests(cx);
    });
    cx.run_until_parked();
    assert_eq!(inputs.registration_attempts(), (4, 4));
    assert_eq!(
        cx.read(|cx| ext.system_state(cx)).power_source,
        SystemReading::Available(PowerSource::Battery)
    );

    // 2. Coarse only without a subtype: missing battery alone is not proof of a UPS.
    let coarse_app = cx.new_app();
    let coarse_inputs = WindowsPowerInputs::default();
    coarse_inputs.set_snapshot(Some((0, 128, 0))); // AC offline, no system battery, saver off
    coarse_inputs.set_source_registration(true, None);
    coarse_inputs.set_saver_registration(true, None);
    let coarse_driver = ScriptedDriver::default().with_windows_power_inputs(coarse_inputs.clone());
    coarse_driver.set_readings(full_available_state());
    let coarse_backend = SystemEventsBackend::scripted_for_tests(coarse_driver);

    let coarse_ext = coarse_app.update(|cx| {
        shell::set_system_events_backend(cx, coarse_backend);
        Extension::new(cx, "power").unwrap()
    });
    coarse_app.run_until_parked();
    assert_eq!(
        coarse_app
            .read(|cx| coarse_ext.system_state(cx))
            .power_source,
        SystemReading::Available(PowerSource::BatteryOrUps),
        "coarse AC-offline without a subtype must report BatteryOrUps even when battery flag is 128"
    );
    assert_eq!(
        coarse_app
            .read(|cx| coarse_ext.system_state(cx))
            .power_saver,
        SystemReading::Available(false)
    );

    // An invalid subtype payload still falls back to coarse BatteryOrUps.
    coarse_inputs.set_snapshot(Some((0, 1, 0)));
    coarse_inputs.emit_source(None);
    coarse_app.run_until_parked();
    assert_eq!(
        coarse_app
            .read(|cx| coarse_ext.system_state(cx))
            .power_source,
        SystemReading::Available(PowerSource::BatteryOrUps)
    );

    // Once a valid subtype arrives, it supersedes coarse BatteryOrUps.
    coarse_inputs.set_snapshot(Some((0, 128, 0)));
    coarse_inputs.emit_source(Some(PowerSource::Ups));
    coarse_app.run_until_parked();
    assert_eq!(
        coarse_app
            .read(|cx| coarse_ext.system_state(cx))
            .power_source,
        SystemReading::Available(PowerSource::Ups)
    );
    coarse_app.quit();
    coarse_app.run_until_parked();

    // 3. Registration failure for source reports Unavailable (never a frozen coarse snapshot)
    // and recovers on the 60s retry without a wake.
    let fail_app = cx.new_app();
    let fail_inputs = WindowsPowerInputs::default();
    fail_inputs.set_snapshot(Some((0, 1, 0)));
    fail_inputs.set_source_registration(false, None);
    fail_inputs.set_saver_registration(true, Some(Some(true)));
    let fail_driver = ScriptedDriver::default().with_windows_power_inputs(fail_inputs.clone());
    fail_driver.set_readings(full_available_state());
    let fail_backend = SystemEventsBackend::scripted_for_tests(fail_driver);

    let fail_ext = fail_app.update(|cx| {
        shell::set_system_events_backend(cx, fail_backend);
        Extension::new(cx, "power").unwrap()
    });
    fail_app.run_until_parked();
    assert_eq!(
        fail_app.read(|cx| fail_ext.system_state(cx)).power_source,
        SystemReading::Unavailable,
        "failed Windows source registration must be Unavailable, never coarse snapshot frozen"
    );
    assert_eq!(
        fail_app.read(|cx| fail_ext.system_state(cx)).power_saver,
        SystemReading::Available(true)
    );

    fail_inputs.set_source_registration(true, Some(Some(PowerSource::Battery)));
    fail_app.executor().advance_clock(Duration::from_secs(59));
    fail_app.run_until_parked();
    assert_eq!(
        fail_app.read(|cx| fail_ext.system_state(cx)).power_source,
        SystemReading::Unavailable
    );
    fail_app.executor().advance_clock(Duration::from_secs(1));
    fail_app.run_until_parked();
    assert_eq!(
        fail_app.read(|cx| fail_ext.system_state(cx)).power_source,
        SystemReading::Available(PowerSource::Battery)
    );
    fail_app.quit();
    fail_app.run_until_parked();
}
