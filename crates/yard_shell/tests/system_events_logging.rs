//! Lifecycle trace and diagnostic log tests for `yard_shell/system_events` (#71 part A).
//!
//! Alone in this binary: uses `yard_test::capture_logs_on_all_threads` so no
//! other test can race on tracing's callsite interest cache or the process-wide
//! diagnostic logger. Designed to pass reliably across 20 consecutive runs.

#[path = "support/all_threads_lock.rs"]
mod all_threads_lock;

use gpui::TestAppContext;
use std::{cell::RefCell, rc::Rc, time::Duration};
use tracing::Level;
use yard_shell::{
    self as shell, DisplayChangeFlags, Extension, MacPathFactory, NativeDetails, NetworkStatus,
    PowerSource, ScriptedDriver, SystemEvent, SystemEventsBackend, SystemReading, SystemState,
    system_events_parsers::{
        parse_macos_power_source, parse_power_profile_saver, parse_windows_power_saver_payload,
        parse_windows_power_source_payload,
    },
};
use yard_test::{Trace, TraceGroup, capture_logs_on_all_threads};

yard_test::install_before_main!();

const CANARY_DISPLAY_NAME: &str = "Studio Display CANARY_DISP_4a1f";
const CANARY_DISPLAY_SERIAL: &str = "SN-CANARY-9928-7731";
const CANARY_DISPLAY_UUID: &str = "550e8400-e29b-41d4-a716-446655449999";
const CANARY_NETWORK_NAME: &str = "CorpWiFi-CANARY-SSID-8b2e";
const CANARY_IP_ADDRESS: &str = "192.0.2.231";
const CANARY_INTERFACE: &str = "en0-canary-iface";
const CANARY_MACHINE_ID: &str = "machine-id-canary-deadbeef";
const CANARY_NATIVE_ERROR: &str = "IOReturn(0xe00002bc): CANARY_NATIVE_ERR_7c3d";

const ALL_CANARIES: [&str; 8] = [
    CANARY_DISPLAY_NAME,
    CANARY_DISPLAY_SERIAL,
    CANARY_DISPLAY_UUID,
    CANARY_NETWORK_NAME,
    CANARY_IP_ADDRESS,
    CANARY_INTERFACE,
    CANARY_MACHINE_ID,
    CANARY_NATIVE_ERROR,
];

fn planted_details() -> NativeDetails {
    NativeDetails {
        display_name: Some(CANARY_DISPLAY_NAME.to_owned()),
        display_serial: Some(CANARY_DISPLAY_SERIAL.to_owned()),
        display_uuid: Some(CANARY_DISPLAY_UUID.to_owned()),
        network_name: Some(CANARY_NETWORK_NAME.to_owned()),
        address: Some(CANARY_IP_ADDRESS.to_owned()),
        interface: Some(CANARY_INTERFACE.to_owned()),
        machine_id: Some(CANARY_MACHINE_ID.to_owned()),
        native_error: Some(CANARY_NATIVE_ERROR.to_owned()),
    }
}

fn full_available_state() -> SystemState {
    SystemState {
        power_source: SystemReading::Available(PowerSource::External),
        power_saver: SystemReading::Available(false),
        network: SystemReading::Available(NetworkStatus::Online),
        sleep_events: SystemReading::Available(()),
        display_events: SystemReading::Available(()),
    }
}

fn system_event_groups(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "system-event")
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

fn assert_no_canaries(trace: &Trace, extra_formatted: &str) {
    let dump = format!(
        "{:?} {:?} {:?} {extra_formatted}",
        trace.groups(),
        trace.lines(),
        trace.records(),
    );
    for secret in ALL_CANARIES {
        assert!(
            !dump.contains(secret),
            "planted native detail {secret:?} leaked into logs or Debug output:\n{dump}"
        );
    }
}

#[gpui::test]
fn start_group_reads_each_field_with_no_warns_when_available(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let backend = SystemEventsBackend::memory().with_initial_state(full_available_state());
        backend.set_native_details(planted_details());

        capture_logs_on_all_threads(|trace| {
            let ext = cx.update(|cx| {
                shell::set_system_events_backend(cx, backend.clone());
                Extension::new(cx, "sync").unwrap()
            });
            cx.run_until_parked();

            let starts: Vec<_> = trace
                .groups()
                .into_iter()
                .filter(|group| group.name == "system-events-start")
                .collect();
            assert_eq!(
                starts.len(),
                1,
                "expected exactly one system-events-start group: {starts:#?}"
            );
            let start = &starts[0];
            assert_eq!(start.level, Level::INFO);
            assert_eq!(
                start.fields.get("backend").map(String::as_str),
                Some("memory"),
                "system-events-start must carry backend=\"memory\": {start:#?}"
            );

            let start_lines = trace.lines_in(start);
            assert!(
                start_lines.iter().any(|line| line.level == Level::DEBUG),
                "system-events-start must log DEBUG lines reading each field: {start_lines:#?}"
            );
            for field_hint in [
                "power_source",
                "power_saver",
                "network",
                "sleep_events",
                "display_events",
            ] {
                let kebab = field_hint.replace('_', "-");
                let mentioned = start_lines.iter().any(|line| {
                    line.level == Level::DEBUG
                        && (line.message.contains(field_hint)
                            || line.message.contains(&kebab)
                            || line.fields.contains_key(field_hint)
                            || line.fields.values().any(|v| v == field_hint || v == &kebab))
                });
                assert!(
                    mentioned,
                    "system-events-start must log reading {field_hint} at DEBUG: {start_lines:#?}"
                );
            }

            assert!(
                diagnostic_warns(trace).is_empty(),
                "all-available startup must emit no diagnostic WARN: {:#?}",
                trace.records()
            );
            trace.assert_no_errors();

            let state = cx.read(|cx| ext.system_state(cx));
            assert_no_canaries(trace, &format!("{state:?}"));
        });
    });
}

#[gpui::test]
fn unavailable_field_emits_one_diagnostic_warn_per_episode_not_per_reading(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let initial = SystemState {
            network: SystemReading::Unavailable,
            ..full_available_state()
        };
        let backend = SystemEventsBackend::memory().with_initial_state(initial);
        backend.set_native_details(planted_details());

        // Episode 1: network is Unavailable at startup -> 1 diagnostic WARN.
        capture_logs_on_all_threads(|trace| {
            cx.update(|cx| {
                shell::set_system_events_backend(cx, backend.clone());
            });
            cx.run_until_parked();

            let warns = diagnostic_warns(trace);
            assert_eq!(
                warns.len(),
                1,
                "one unavailable field at startup must emit exactly one diagnostic WARN: {warns:#?}"
            );
            trace.assert_no_errors();
            assert_no_canaries(trace, "");
        });

        // Repeat Unavailable readings and a DidWake re-read during the same episode -> 0 new WARNs.
        capture_logs_on_all_threads(|trace| {
            backend.emit_network(SystemReading::Unavailable);
            cx.run_until_parked();
            backend.emit_network(SystemReading::Unavailable);
            cx.run_until_parked();
            backend.set_staged_state(initial);
            backend.emit_did_wake();
            cx.run_until_parked();

            let warns = diagnostic_warns(trace);
            assert!(
                warns.is_empty(),
                "repeated Unavailable readings in the same episode must emit no extra diagnostic WARN: {warns:#?}"
            );
            trace.assert_no_errors();
            assert_no_canaries(trace, "");
        });

        // Recovery to Available emits 0 WARNs.
        capture_logs_on_all_threads(|trace| {
            backend.emit_network(SystemReading::Available(NetworkStatus::Online));
            cx.run_until_parked();

            assert!(
                diagnostic_warns(trace).is_empty(),
                "recovery must emit no diagnostic WARN: {:#?}",
                trace.records()
            );
            trace.assert_no_errors();
            assert_no_canaries(trace, "");
        });

        // Episode 2: losing network again emits 1 new diagnostic WARN; repeats emit 0 more.
        capture_logs_on_all_threads(|trace| {
            backend.emit_network(SystemReading::Unavailable);
            cx.run_until_parked();
            backend.emit_network(SystemReading::Unavailable);
            cx.run_until_parked();

            let warns = diagnostic_warns(trace);
            assert_eq!(
                warns.len(),
                1,
                "a second unavailable episode after recovery must emit one diagnostic WARN: {warns:#?}"
            );
            trace.assert_no_errors();
            assert_no_canaries(trace, "");
        });

        // Independent episodes on two other fields emit 1 diagnostic WARN each (2 total).
        capture_logs_on_all_threads(|trace| {
            backend.emit_power_source(SystemReading::Unavailable);
            cx.run_until_parked();
            backend.emit_power_source(SystemReading::Unavailable);
            cx.run_until_parked();
            backend.emit_power_saver(SystemReading::Unavailable);
            cx.run_until_parked();
            backend.emit_power_saver(SystemReading::Unavailable);
            cx.run_until_parked();

            let warns = diagnostic_warns(trace);
            assert_eq!(
                warns.len(),
                2,
                "two newly unavailable fields must emit one diagnostic WARN each: {warns:#?}"
            );
            trace.assert_no_errors();
            assert_no_canaries(trace, "");
        });
    });
}

#[gpui::test]
fn system_event_group_emits_only_on_real_changes_with_fixed_values_and_no_canaries(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let backend = SystemEventsBackend::memory().with_initial_state(full_available_state());
        backend.set_native_details(planted_details());

        let ext = cx.update(|cx| {
            shell::set_system_events_backend(cx, backend.clone());
            Extension::new(cx, "sync").unwrap()
        });
        let received: Rc<RefCell<Vec<SystemEvent>>> = Rc::new(RefCell::new(Vec::new()));
        let _sub = cx.update(|cx| {
            let received = received.clone();
            ext.observe_system_events(cx, move |event, _| {
                received.borrow_mut().push(event);
            })
        });

        // Duplicates and spurious signals must open ZERO system-event groups.
        capture_logs_on_all_threads(|trace| {
            backend.emit_power_source(SystemReading::Available(PowerSource::External));
            backend.emit_power_saver(SystemReading::Available(false));
            backend.emit_network(SystemReading::Available(NetworkStatus::Online));
            backend.emit_sleep_events(SystemReading::Available(()));
            backend.emit_display_events(SystemReading::Available(()));
            backend.emit_display_changed(DisplayChangeFlags {
                bounds: false,
                refresh_rate: false,
            });
            cx.run_until_parked();

            let groups = system_event_groups(trace);
            assert!(
                groups.is_empty(),
                "duplicates and spurious signals must not open system-event groups: {groups:#?}"
            );
            trace.assert_no_errors();
            assert_no_canaries(trace, "");
        });

        // Real changes open one INFO system-event{kind} group each with fixed values.
        capture_logs_on_all_threads(|trace| {
            backend.emit_power_source(SystemReading::Available(PowerSource::Battery));
            cx.run_until_parked();
            backend.emit_power_saver(SystemReading::Available(true));
            cx.run_until_parked();
            backend.emit_network(SystemReading::Available(NetworkStatus::Offline));
            cx.run_until_parked();
            backend.emit_sleep_events(SystemReading::Unavailable);
            cx.run_until_parked();
            backend.emit_display_events(SystemReading::Unavailable);
            cx.run_until_parked();
            backend.emit_will_sleep();
            cx.run_until_parked();
            backend.emit_did_wake();
            cx.run_until_parked();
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
            backend.emit_display_removed();
            cx.run_until_parked();

            let groups = system_event_groups(trace);
            assert!(
                groups.iter().all(|group| group.level == Level::INFO),
                "every system-event group must be INFO: {groups:#?}"
            );

            let kinds: Vec<Option<&str>> = groups
                .iter()
                .map(|group| group.fields.get("kind").map(String::as_str))
                .collect();
            for expected_kind in [
                "power-source",
                "power-saver",
                "network",
                "sleep-events",
                "display-events",
                "will-sleep",
                "did-wake",
                "display-added",
                "display-changed",
                "display-removed",
            ] {
                assert!(
                    kinds.contains(&Some(expected_kind)),
                    "expected system-event group with kind={expected_kind:?}, got {groups:#?}"
                );
            }

            // DisplayChanged groups must carry fixed bounds/refresh_rate flags.
            let display_changes: Vec<&TraceGroup> = groups
                .iter()
                .filter(|group| {
                    group.fields.get("kind").map(String::as_str) == Some("display-changed")
                })
                .collect();
            assert_eq!(
                display_changes.len(),
                2,
                "expected two display-changed groups: {display_changes:#?}"
            );
            for change in display_changes {
                let lines = trace.lines_in(change);
                let has_flags = change.fields.contains_key("bounds")
                    || change.fields.contains_key("refresh_rate")
                    || lines.iter().any(|line| {
                        line.fields.contains_key("bounds")
                            || line.fields.contains_key("refresh_rate")
                    });
                assert!(
                    has_flags,
                    "display-changed group must record fixed bounds/refresh_rate flags: {change:#?}, lines={lines:#?}"
                );
            }

            trace.assert_no_errors();
            let formatted = format!(
                "{:?} {:?}",
                cx.read(|cx| ext.system_state(cx)),
                received.borrow()
            );
            assert_no_canaries(trace, &formatted);
        });
    });
}

#[gpui::test]
fn debug_formatting_of_all_public_types_and_normalization_boundary_redact_canaries(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let details = planted_details();
        let backend = SystemEventsBackend::memory().with_initial_state(full_available_state());
        backend.set_native_details(details.clone());
        let system_backend = SystemEventsBackend::system();

        // Format every public type in yard_shell's system_events API, including NativeDetails
        // and SystemEventsBackend carrying planted canary strings.
        let all_power_sources = [
            PowerSource::External,
            PowerSource::Battery,
            PowerSource::Ups,
            PowerSource::BatteryOrUps,
            PowerSource::NotOnBattery,
        ];
        let all_network_statuses = [
            NetworkStatus::Online,
            NetworkStatus::Limited,
            NetworkStatus::Offline,
        ];
        let all_events = [
            SystemEvent::WillSleep,
            SystemEvent::DidWake,
            SystemEvent::DisplayAdded,
            SystemEvent::DisplayRemoved,
            SystemEvent::DisplayChanged(DisplayChangeFlags {
                bounds: true,
                refresh_rate: true,
            }),
            SystemEvent::PowerSourceChanged(SystemReading::Pending),
            SystemEvent::PowerSourceChanged(SystemReading::Available(PowerSource::Battery)),
            SystemEvent::PowerSourceChanged(SystemReading::Unavailable),
            SystemEvent::PowerSaverChanged(SystemReading::Pending),
            SystemEvent::PowerSaverChanged(SystemReading::Available(true)),
            SystemEvent::PowerSaverChanged(SystemReading::Unavailable),
            SystemEvent::NetworkChanged(SystemReading::Pending),
            SystemEvent::NetworkChanged(SystemReading::Available(NetworkStatus::Limited)),
            SystemEvent::NetworkChanged(SystemReading::Unavailable),
            SystemEvent::SleepEventsChanged(SystemReading::Available(())),
            SystemEvent::DisplayEventsChanged(SystemReading::Unavailable),
        ];

        let mut debug_dumps = vec![
            format!("{details:?}"),
            format!("{backend:?}"),
            format!("{system_backend:?}"),
            format!("{:?}", SystemState::default()),
            format!("{:?}", full_available_state()),
            format!("{all_power_sources:?}"),
            format!("{all_network_statuses:?}"),
            format!("{:?}", DisplayChangeFlags::default()),
            format!("{all_events:?}"),
        ];
        for secret in ALL_CANARIES {
            for dump in &debug_dumps {
                assert!(
                    !dump.contains(secret),
                    "planted native string {secret:?} leaked into Debug output:\n{dump}"
                );
            }
        }

        // Feed every canary through the real normalization boundary (parsers -> SystemReading
        // -> service events & logs) and verify nothing leaks into trace groups, trace lines,
        // diagnostic warnings, or formatted state/events.
        capture_logs_on_all_threads(|trace| {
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

            for secret in ALL_CANARIES {
                let mac_power: SystemReading<PowerSource> = parse_macos_power_source(secret).into();
                assert_eq!(mac_power, SystemReading::Unavailable);
                backend.emit_power_source(mac_power);

                let linux_saver: SystemReading<bool> = parse_power_profile_saver(secret).into();
                assert_eq!(linux_saver, SystemReading::Unavailable);
                backend.emit_power_saver(linux_saver);

                let win_power: SystemReading<PowerSource> =
                    parse_windows_power_source_payload(secret.as_bytes()).into();
                assert_eq!(win_power, SystemReading::Unavailable);
                backend.emit_power_source(win_power);

                let win_saver: SystemReading<bool> =
                    parse_windows_power_saver_payload(secret.as_bytes()).into();
                assert_eq!(win_saver, SystemReading::Unavailable);
                backend.emit_power_saver(win_saver);

                cx.run_until_parked();

                // Recover briefly so subsequent canary episodes also exercise transition logging.
                backend.emit_power_source(SystemReading::Available(PowerSource::External));
                backend.emit_power_saver(SystemReading::Available(false));
                cx.run_until_parked();
            }

            let state = cx.read(|cx| ext.system_state(cx));
            debug_dumps.push(format!("{state:?}"));
            debug_dumps.push(format!("{:?}", received.borrow()));
            debug_dumps.push(format!("{backend:?}"));

            trace.assert_no_errors();
            assert_no_canaries(trace, &debug_dumps.join("\n"));
        });
    });
}

#[gpui::test]
fn wake_before_first_network_reading_completes_startup_group(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let initial = SystemState {
            power_source: SystemReading::Available(PowerSource::External),
            power_saver: SystemReading::Available(false),
            network: SystemReading::Pending,
            sleep_events: SystemReading::Available(()),
            display_events: SystemReading::Available(()),
        };
        let backend = SystemEventsBackend::memory().with_initial_state(initial);

        capture_logs_on_all_threads(|trace| {
            let ext = cx.update(|cx| {
                shell::set_system_events_backend(cx, backend.clone());
                Extension::new(cx, "sync").unwrap()
            });
            cx.run_until_parked();

            // A wake arrives before the first network reading completes (for example,
            // macOS replacing nw_path_monitor before its first callback).
            backend.emit_did_wake();
            cx.run_until_parked();
            assert_eq!(
                cx.read(|cx| ext.system_state(cx)).network,
                SystemReading::Pending,
                "network must remain Pending until the replacement produces its first reading"
            );

            // The replacement's first reading settles network and must complete system-events-start.
            backend.emit_network(SystemReading::Available(NetworkStatus::Online));
            cx.run_until_parked();
            assert_eq!(
                cx.read(|cx| ext.system_state(cx)).network,
                SystemReading::Available(NetworkStatus::Online)
            );

            // A subsequent network update after startup completed must not log into system-events-start.
            backend.emit_network(SystemReading::Available(NetworkStatus::Offline));
            cx.run_until_parked();

            let starts: Vec<_> = trace
                .groups()
                .into_iter()
                .filter(|group| group.name == "system-events-start")
                .collect();
            assert_eq!(
                starts.len(),
                1,
                "expected one system-events-start group: {starts:#?}"
            );
            let start_lines = trace.lines_in(&starts[0]);
            let network_lines: Vec<_> = start_lines
                .iter()
                .filter(|line| {
                    line.level == Level::DEBUG
                        && line.fields.get("field").map(String::as_str) == Some("network")
                })
                .collect();
            assert_eq!(
                network_lines.len(),
                1,
                "system-events-start must record the first settled network reading once: {start_lines:#?}"
            );
            let value = network_lines[0]
                .fields
                .get("value")
                .map(String::as_str)
                .unwrap_or_default();
            assert!(
                value.contains("Online") && !value.contains("Pending"),
                "replacement's first network reading (Available(Online)) must complete system-events-start, got: {:?}",
                network_lines[0]
            );
            trace.assert_no_errors();
        });
    });
}

#[gpui::test]
fn macos_path_monitor_replaced_by_wake_before_first_callback_completes_startup_group(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let factory = MacPathFactory::default();
        let driver = ScriptedDriver::default().with_macos_path_factory(factory.clone());
        driver.set_readings(full_available_state());
        let backend = SystemEventsBackend::scripted_for_tests(driver);

        capture_logs_on_all_threads(|trace| {
            let ext = cx.update(|cx| {
                shell::set_system_events_backend(cx, backend.clone());
                Extension::new(cx, "sync").unwrap()
            });
            cx.run_until_parked();

            assert_eq!(factory.attempts(), 1);
            assert_eq!(factory.started(), 1);
            assert_eq!(factory.canceled(), 0);
            assert_eq!(
                cx.read(|cx| ext.system_state(cx)).network,
                SystemReading::Pending,
                "network must remain Pending until the first path monitor callback arrives"
            );

            // Wake arrives before monitor 1 emits its first callback: monitor 1 is canceled
            // and replaced by monitor 2.
            cx.executor().advance_clock(Duration::from_secs(2));
            cx.update(|cx| backend.simulate_gpui_wake_for_tests(cx));
            cx.run_until_parked();
            assert_eq!(factory.attempts(), 2);
            assert_eq!(factory.started(), 2);
            assert_eq!(
                factory.canceled(),
                1,
                "wake before first callback must cancel the initial path monitor"
            );
            assert_eq!(
                cx.read(|cx| ext.system_state(cx)).network,
                SystemReading::Pending
            );

            // A stale callback from the canceled initial monitor must be ignored.
            factory.emit(1, Some(NetworkStatus::Offline));
            cx.run_until_parked();
            assert_eq!(
                cx.read(|cx| ext.system_state(cx)).network,
                SystemReading::Pending,
                "stale callback from a canceled monitor must not settle network"
            );

            // The replacement monitor's first callback settles network and completes system-events-start.
            factory.emit(2, Some(NetworkStatus::Online));
            cx.run_until_parked();
            assert_eq!(
                cx.read(|cx| ext.system_state(cx)).network,
                SystemReading::Available(NetworkStatus::Online)
            );

            // Advancing past the original 5-second startup deadline must not expire monitor 2.
            cx.executor().advance_clock(Duration::from_secs(5));
            cx.run_until_parked();
            assert_eq!(
                factory.canceled(),
                1,
                "replacement monitor must remain active past the original startup deadline"
            );
            assert_eq!(
                cx.read(|cx| ext.system_state(cx)).network,
                SystemReading::Available(NetworkStatus::Online)
            );

            // A subsequent reading on monitor 2 updates state without logging into system-events-start.
            factory.emit(2, Some(NetworkStatus::Offline));
            cx.run_until_parked();
            assert_eq!(
                cx.read(|cx| ext.system_state(cx)).network,
                SystemReading::Available(NetworkStatus::Offline)
            );

            let starts: Vec<_> = trace
                .groups()
                .into_iter()
                .filter(|group| group.name == "system-events-start")
                .collect();
            assert_eq!(
                starts.len(),
                1,
                "expected one system-events-start group: {starts:#?}"
            );
            assert_eq!(starts[0].level, Level::INFO);
            assert_eq!(
                starts[0].fields.get("backend").map(String::as_str),
                Some("scripted")
            );

            let start_lines = trace.lines_in(&starts[0]);
            for field_name in [
                "power_source",
                "power_saver",
                "network",
                "sleep_events",
                "display_events",
            ] {
                let matching: Vec<_> = start_lines
                    .iter()
                    .filter(|line| {
                        line.level == Level::DEBUG
                            && line.fields.get("field").map(String::as_str) == Some(field_name)
                    })
                    .collect();
                assert_eq!(
                    matching.len(),
                    1,
                    "system-events-start must record initial reading for {field_name} once: {start_lines:#?}"
                );
                if field_name == "network" {
                    let value = matching[0]
                        .fields
                        .get("value")
                        .map(String::as_str)
                        .unwrap_or_default();
                    assert!(
                        value.contains("Online")
                            && !value.contains("Pending")
                            && !value.contains("Offline"),
                        "replacement monitor's first reading (Available(Online)) must complete system-events-start, got: {:?}",
                        matching[0]
                    );
                }
            }

            let network_warns: Vec<_> = diagnostic_warns(trace)
                .into_iter()
                .filter(|msg| msg.contains("network"))
                .collect();
            assert!(
                network_warns.is_empty(),
                "wake replacement before deadline must not emit a network unavailable WARN: {network_warns:#?}"
            );
            trace.assert_no_errors();
        });
    });
}

#[cfg(target_os = "linux")]
#[gpui::test]
async fn linux_logind_delivery_is_traced_and_dbus_canaries_are_redacted(cx: &mut TestAppContext) {
    use futures::FutureExt as _;
    use std::{
        collections::HashMap,
        io::{self, BufRead as _, BufReader},
        panic::{AssertUnwindSafe, resume_unwind},
        process::{Command, Stdio},
        time::{Duration, Instant},
    };

    type WaitCondition = Box<dyn FnMut(&mut TestAppContext) -> bool>;

    const LOGIN1_SERVICE: &str = "org.freedesktop.login1";
    const LOGIN1_PATH: &str = "/org/freedesktop/login1";
    const PROFILES_SERVICE: &str = "org.freedesktop.UPower.PowerProfiles";
    const PROFILES_PATH: &str = "/org/freedesktop/UPower/PowerProfiles";

    struct CanaryProfiles;

    #[zbus::interface(name = "org.freedesktop.UPower.PowerProfiles")]
    impl CanaryProfiles {
        #[zbus(property)]
        fn active_profile(&self) -> String {
            CANARY_NETWORK_NAME.to_owned()
        }
    }

    struct MockLogin1;

    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl MockLogin1 {}

    struct ChildGuard(std::process::Child);

    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let _lock = all_threads_lock::lock_binary();
    let result = AssertUnwindSafe(async {
        let dir = tempfile::tempdir().expect("create tempdir for private D-Bus socket");
        let socket = dir.path().join("bus");
        let bind_address = format!("unix:path={}", socket.display());
        let require_dbus = std::env::var("YARD_REQUIRE_DBUS").as_deref() == Ok("1");
        let mut child = ChildGuard(
            match Command::new("dbus-daemon")
                .args([
                    "--session",
                    "--nofork",
                    "--print-address=1",
                    &format!("--address={bind_address}"),
                ])
                .env_remove("DBUS_SESSION_BUS_ADDRESS")
                .env_remove("DBUS_SYSTEM_BUS_ADDRESS")
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(child) => child,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    if require_dbus {
                        panic!("YARD_REQUIRE_DBUS=1 is set, but dbus-daemon was not found");
                    }
                    return;
                }
                Err(error) => panic!("failed to start private dbus-daemon: {error}"),
            },
        );

        let stdout = child.0.stdout.take().expect("dbus-daemon stdout");
        let mut address = String::new();
        BufReader::new(stdout)
            .read_line(&mut address)
            .expect("read dbus-daemon address");
        let address = address.trim().to_owned();

        cx.executor().allow_parking();

        let server = zbus::connection::Builder::address(address.as_str())
            .unwrap()
            .serve_at(LOGIN1_PATH, MockLogin1)
            .unwrap()
            .serve_at(PROFILES_PATH, CanaryProfiles)
            .unwrap()
            .build()
            .await
            .unwrap();
        server.request_name(LOGIN1_SERVICE).await.unwrap();
        server.request_name(PROFILES_SERVICE).await.unwrap();

        let backend = SystemEventsBackend::linux_bus_for_tests(&address);
        let debug_backend = format!("{backend:?}");

        capture_logs_on_all_threads(|trace| {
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

            let wait = |cx: &mut TestAppContext, mut check: WaitCondition| {
                let deadline = Instant::now() + Duration::from_secs(10);
                while Instant::now() < deadline {
                    cx.run_until_parked();
                    if check(cx) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                cx.run_until_parked();
                assert!(check(cx), "timed out waiting for Linux D-Bus log test");
            };

            let ext_ready = ext.clone();
            wait(
                cx,
                Box::new(move |cx| {
                    let state = cx.read(|cx| ext_ready.system_state(cx));
                    state.sleep_events == SystemReading::Available(())
                        && state.power_saver == SystemReading::Unavailable
                }),
            );

            // Emit canary-bearing PropertiesChanged and logind PrepareForSleep signals.
            let server_ref = server.clone();
            cx.executor()
                .spawn(async move {
                    let _ = server_ref
                        .emit_signal(
                            None::<&str>,
                            PROFILES_PATH,
                            "org.freedesktop.DBus.Properties",
                            "PropertiesChanged",
                            &(
                                PROFILES_SERVICE,
                                HashMap::from([
                                    (
                                        "ActiveProfile",
                                        zbus::zvariant::Value::from(CANARY_NATIVE_ERROR),
                                    ),
                                    ("MachineId", zbus::zvariant::Value::from(CANARY_MACHINE_ID)),
                                ]),
                                Vec::<&str>::new(),
                            ),
                        )
                        .await;
                    let _ = server_ref
                        .emit_signal(
                            None::<&str>,
                            LOGIN1_PATH,
                            "org.freedesktop.login1.Manager",
                            "PrepareForSleep",
                            &(true,),
                        )
                        .await;
                    let _ = server_ref
                        .emit_signal(
                            None::<&str>,
                            LOGIN1_PATH,
                            "org.freedesktop.login1.Manager",
                            "PrepareForSleep",
                            &(false,),
                        )
                        .await;
                })
                .detach();

            let received_check = received.clone();
            wait(
                cx,
                Box::new(move |_| {
                    let events = received_check.borrow();
                    events.contains(&SystemEvent::WillSleep)
                        && events.contains(&SystemEvent::DidWake)
                }),
            );

            let groups = system_event_groups(trace);
            let kinds: Vec<Option<&str>> = groups
                .iter()
                .map(|group| group.fields.get("kind").map(String::as_str))
                .collect();
            assert!(
                kinds.contains(&Some("will-sleep")),
                "Linux logind PrepareForSleep(true) must trace system-event{{kind=\"will-sleep\"}}: {groups:#?}"
            );
            assert!(
                kinds.contains(&Some("did-wake")),
                "Linux logind PrepareForSleep(false) must trace system-event{{kind=\"did-wake\"}}: {groups:#?}"
            );

            let formatted = format!(
                "{debug_backend} {:?} {:?}",
                cx.read(|cx| ext.system_state(cx)),
                received.borrow()
            );
            trace.assert_no_errors();
            assert_no_canaries(trace, &formatted);
        });

        cx.quit();
        cx.run_until_parked();
    })
    .catch_unwind()
    .await;
    if let Err(payload) = result {
        cx.quit();
        cx.run_until_parked();
        resume_unwind(payload);
    }
}
