//! Startup tests for `system_events` (#71 part A) through `TestApp`.

use gpui::{App, Global, Subscription, TestAppContext};
use yard_shell::{Extension, NetworkStatus, PowerSource, SystemEvent, SystemReading, SystemState};
use yard_test::{TestApp, capture_logs_on_all_threads};

yard_test::install_before_main!();

#[derive(Default)]
struct Probe {
    state_at_init: Option<SystemState>,
    events: Vec<SystemEvent>,
    _subscription: Option<Subscription>,
}

impl Global for Probe {}

fn probe_extension(cx: &mut App, extension: &Extension) {
    let state = extension.system_state(cx);
    let sub = extension.observe_system_events(cx, |event, cx| {
        cx.default_global::<Probe>().events.push(event);
    });
    let probe = cx.default_global::<Probe>();
    probe.state_at_init = Some(state);
    probe._subscription = Some(sub);
}

#[gpui::test]
fn test_app_installs_fake_before_extensions_and_never_touches_host(cx: &mut TestAppContext) {
    let app = capture_logs_on_all_threads(|trace| {
        let app = TestApp::builder()
            .extension("probe", probe_extension)
            .boot(cx);

        let groups = trace.groups();
        let start_pos = groups
            .iter()
            .position(|group| group.name == "system-events-start")
            .unwrap_or_else(|| {
                panic!("TestApp::boot must start system-events service: {groups:#?}")
            });
        let ext_pos = groups
            .iter()
            .position(|group| group.name == "extension-init")
            .unwrap_or_else(|| panic!("expected extension-init group: {groups:#?}"));

        assert!(
            start_pos < ext_pos,
            "system-events-start must run before extension-init: {groups:#?}"
        );
        assert_eq!(
            groups[start_pos].fields.get("backend").map(String::as_str),
            Some("memory"),
            "TestApp must install the memory fake backend so no test touches the host: {:#?}",
            groups[start_pos]
        );
        trace.assert_no_errors();
        app
    });

    assert!(
        cx.read(|cx| cx.global::<Probe>().state_at_init.is_some()),
        "extension must be able to read system_state during init"
    );

    // Driving TestApp's default fake updates state and reaches observers registered during init.
    app.system_events_backend()
        .emit_power_source(SystemReading::Available(PowerSource::Battery));
    app.system_events_backend()
        .emit_network(SystemReading::Available(NetworkStatus::Offline));
    app.system_events_backend().emit_will_sleep();
    app.system_events_backend().emit_did_wake();
    app.system_events_backend().emit_display_added();
    cx.run_until_parked();

    assert_eq!(
        cx.read(|cx| cx.global::<Probe>().events.clone()),
        vec![
            SystemEvent::PowerSourceChanged(SystemReading::Available(PowerSource::Battery)),
            SystemEvent::NetworkChanged(SystemReading::Available(NetworkStatus::Offline)),
            SystemEvent::WillSleep,
            SystemEvent::DidWake,
            SystemEvent::DisplayAdded,
        ]
    );
}
