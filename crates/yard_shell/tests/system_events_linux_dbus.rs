#![cfg(target_os = "linux")]

//! Linux private D-Bus daemon tests for `yard_shell/system_events` (#71 part A).
//!
//! Spawns an isolated `dbus-daemon --session --nofork --address=unix:path=...`
//! inside a temporary directory and never connects to the host's session or
//! system bus. If `dbus-daemon` is not installed on the test machine, each test
//! skips cleanly and reports why.

#[path = "support/retry_time.rs"]
mod retry_time;

use futures::channel::oneshot;
use gpui::TestAppContext;
use std::{
    cell::RefCell,
    collections::HashMap,
    io::{self, BufRead as _, BufReader},
    process::{Child, Command, Stdio},
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tempfile::TempDir;
use yard_shell::{
    self as shell, Extension, NetworkStatus, PowerSource, SystemEvent, SystemEventsBackend,
    SystemReading, SystemState,
};
use zbus::fdo::RequestNameFlags;

const UPOWER_SERVICE: &str = "org.freedesktop.UPower";
const UPOWER_PATH: &str = "/org/freedesktop/UPower";
const MODERN_PROFILES_SERVICE: &str = "org.freedesktop.UPower.PowerProfiles";
const MODERN_PROFILES_PATH: &str = "/org/freedesktop/UPower/PowerProfiles";
const LEGACY_PROFILES_SERVICE: &str = "net.hadess.PowerProfiles";
const LEGACY_PROFILES_PATH: &str = "/net/hadess/PowerProfiles";
const NM_SERVICE: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const LOGIN1_SERVICE: &str = "org.freedesktop.login1";
const LOGIN1_PATH: &str = "/org/freedesktop/login1";

fn require_dbus_value(value: Option<&str>) -> bool {
    value == Some("1")
}

fn require_dbus() -> bool {
    require_dbus_value(std::env::var("YARD_REQUIRE_DBUS").ok().as_deref())
}

struct PrivateBus {
    child: Child,
    address: String,
    _dir: TempDir,
}

impl PrivateBus {
    /// Starts an isolated D-Bus session daemon bound to a socket in a temp dir.
    /// Returns `None` when `dbus-daemon` is not installed unless `YARD_REQUIRE_DBUS=1`
    /// is set, in which case it panics and fails the test.
    fn start() -> Option<Self> {
        Self::start_program("dbus-daemon", require_dbus())
            .unwrap_or_else(|message| panic!("{message}"))
    }

    fn start_program(program: &str, required: bool) -> Result<Option<Self>, String> {
        let dir = tempfile::tempdir().expect("create temporary directory for private D-Bus socket");
        let socket = dir.path().join("bus");
        let bind_address = format!("unix:path={}", socket.display());
        let mut child = match Command::new(program)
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
                if required {
                    return Err(format!(
                        "YARD_REQUIRE_DBUS=1 is set, but private D-Bus daemon {program:?} was not found"
                    ));
                }
                eprintln!("skipping Linux private D-Bus test: {program} is not installed");
                return Ok(None);
            }
            Err(error) => return Err(format!("failed to start private {program}: {error}")),
        };

        let stdout = child
            .stdout
            .take()
            .expect("private dbus-daemon stdout pipe");
        let mut address = String::new();
        BufReader::new(stdout)
            .read_line(&mut address)
            .expect("read private dbus-daemon address");
        let address = address.trim().to_owned();
        if address.is_empty() {
            return Err(format!(
                "private {program} exited without printing a bus address"
            ));
        }
        Ok(Some(Self {
            child,
            address,
            _dir: dir,
        }))
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct MockUPower(Arc<Mutex<bool>>);

#[zbus::interface(name = "org.freedesktop.UPower")]
impl MockUPower {
    #[zbus(property)]
    fn on_battery(&self) -> bool {
        *self.0.lock().unwrap()
    }
}

struct MockModernProfiles(Arc<Mutex<String>>);

#[zbus::interface(name = "org.freedesktop.UPower.PowerProfiles")]
impl MockModernProfiles {
    #[zbus(property)]
    fn active_profile(&self) -> String {
        self.0.lock().unwrap().clone()
    }
}

struct MockLegacyProfiles(Arc<Mutex<String>>);

#[zbus::interface(name = "net.hadess.PowerProfiles")]
impl MockLegacyProfiles {
    #[zbus(property)]
    fn active_profile(&self) -> String {
        self.0.lock().unwrap().clone()
    }
}

struct MockNetworkManager(Arc<Mutex<(u32, u32)>>);

#[zbus::interface(name = "org.freedesktop.NetworkManager")]
impl MockNetworkManager {
    #[zbus(property)]
    fn state(&self) -> u32 {
        self.0.lock().unwrap().0
    }

    #[zbus(property)]
    fn connectivity(&self) -> u32 {
        self.0.lock().unwrap().1
    }
}

struct MockLogin1;

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl MockLogin1 {}

type Gate = Arc<Mutex<Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>>>;

struct GatedUPower {
    on_battery: Arc<Mutex<bool>>,
    first_gate: Gate,
}

#[zbus::interface(name = "org.freedesktop.UPower")]
impl GatedUPower {
    #[zbus(property)]
    async fn on_battery(&self) -> bool {
        let gate = self.first_gate.lock().unwrap().take();
        if let Some((entered, release)) = gate {
            // Capture the pre-signal snapshot before suspending so releasing after
            // PropertiesChanged simulates a stale first getter completing late.
            let stale = *self.on_battery.lock().unwrap();
            let _ = entered.send(());
            let _ = release.await;
            return stale;
        }
        *self.on_battery.lock().unwrap()
    }
}

struct GatedNetworkManager {
    state: Arc<Mutex<(u32, u32)>>,
    first_gate: Gate,
}

#[zbus::interface(name = "org.freedesktop.NetworkManager")]
impl GatedNetworkManager {
    #[zbus(property)]
    async fn state(&self) -> u32 {
        let gate = self.first_gate.lock().unwrap().take();
        if let Some((entered, release)) = gate {
            let _ = entered.send(());
            let _ = release.await;
        }
        self.state.lock().unwrap().0
    }

    #[zbus(property)]
    fn connectivity(&self) -> u32 {
        self.state.lock().unwrap().1
    }
}

fn wait_until(
    cx: &mut TestAppContext,
    timeout: Duration,
    mut condition: impl FnMut(&mut TestAppContext) -> bool,
) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        cx.run_until_parked();
        if condition(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    cx.run_until_parked();
    assert!(
        condition(cx),
        "timed out after {timeout:?} waiting for Linux D-Bus condition"
    );
}

#[gpui::test]
fn empty_private_bus_reports_dbus_fields_unavailable(cx: &mut TestAppContext) {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    cx.executor().allow_parking();

    let ext = cx.update(|cx| {
        shell::set_system_events_backend(
            cx,
            SystemEventsBackend::linux_bus_for_tests(&bus.address),
        );
        Extension::new(cx, "sync").unwrap()
    });

    wait_until(cx, Duration::from_secs(10), |cx| {
        let state = cx.read(|cx| ext.system_state(cx));
        state.power_source == SystemReading::Unavailable
            && state.power_saver == SystemReading::Unavailable
            && state.network == SystemReading::Unavailable
            && state.sleep_events == SystemReading::Unavailable
    });
}

#[gpui::test]
async fn private_bus_reads_signals_handles_wake_reread_and_service_restart(
    cx: &mut TestAppContext,
) {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    cx.executor().allow_parking();

    let on_battery = Arc::new(Mutex::new(false));
    let modern_profile = Arc::new(Mutex::new("balanced".to_owned()));
    let legacy_profile = Arc::new(Mutex::new("power-saver".to_owned()));
    let nm_state = Arc::new(Mutex::new((70u32, 4u32)));

    let server = zbus::connection::Builder::address(bus.address.as_str())
        .unwrap()
        .serve_at(UPOWER_PATH, MockUPower(on_battery.clone()))
        .unwrap()
        .serve_at(
            MODERN_PROFILES_PATH,
            MockModernProfiles(modern_profile.clone()),
        )
        .unwrap()
        .serve_at(
            LEGACY_PROFILES_PATH,
            MockLegacyProfiles(legacy_profile.clone()),
        )
        .unwrap()
        .serve_at(NM_PATH, MockNetworkManager(nm_state.clone()))
        .unwrap()
        .serve_at(LOGIN1_PATH, MockLogin1)
        .unwrap()
        .build()
        .await
        .unwrap();

    server.request_name(UPOWER_SERVICE).await.unwrap();
    server.request_name(MODERN_PROFILES_SERVICE).await.unwrap();
    server.request_name(NM_SERVICE).await.unwrap();
    server.request_name(LOGIN1_SERVICE).await.unwrap();

    let ext = cx.update(|cx| {
        shell::set_system_events_backend(
            cx,
            SystemEventsBackend::linux_bus_for_tests(&bus.address),
        );
        Extension::new(cx, "sync").unwrap()
    });

    let events = Rc::new(RefCell::new(Vec::new()));
    let _sub = cx.update(|cx| {
        let events = events.clone();
        ext.observe_system_events(cx, move |event, _| {
            events.borrow_mut().push(event);
        })
    });

    // Initial readings settle from the private bus.
    wait_until(cx, Duration::from_secs(10), |cx| {
        let state = cx.read(|cx| ext.system_state(cx));
        state.power_source == SystemReading::Available(PowerSource::NotOnBattery)
            && state.power_saver == SystemReading::Available(false)
            && state.network == SystemReading::Available(NetworkStatus::Online)
            && state.sleep_events == SystemReading::Available(())
    });

    // PropertiesChanged updates power source, saver, and network.
    *on_battery.lock().unwrap() = true;
    server
        .emit_signal(
            None::<&str>,
            UPOWER_PATH,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(
                UPOWER_SERVICE,
                HashMap::from([("OnBattery", zbus::zvariant::Value::from(true))]),
                Vec::<&str>::new(),
            ),
        )
        .await
        .unwrap();

    wait_until(cx, Duration::from_secs(10), |cx| {
        cx.read(|cx| ext.system_state(cx)).power_source
            == SystemReading::Available(PowerSource::Battery)
    });

    // Releasing the modern PowerProfiles name drops power_saver to Unavailable (no stale value),
    // then acquiring legacy net.hadess.PowerProfiles recovers it.
    server.release_name(MODERN_PROFILES_SERVICE).await.unwrap();
    wait_until(cx, Duration::from_secs(10), |cx| {
        cx.read(|cx| ext.system_state(cx)).power_saver == SystemReading::Unavailable
    });

    server.request_name(LEGACY_PROFILES_SERVICE).await.unwrap();
    wait_until(cx, Duration::from_secs(10), |cx| {
        cx.read(|cx| ext.system_state(cx)).power_saver == SystemReading::Available(true)
    });

    // Restarting UPower drops power_source to Unavailable, then recovers with new property value.
    server.release_name(UPOWER_SERVICE).await.unwrap();
    wait_until(cx, Duration::from_secs(10), |cx| {
        cx.read(|cx| ext.system_state(cx)).power_source == SystemReading::Unavailable
    });

    *on_battery.lock().unwrap() = false;
    server.request_name(UPOWER_SERVICE).await.unwrap();
    wait_until(cx, Duration::from_secs(10), |cx| {
        cx.read(|cx| ext.system_state(cx)).power_source
            == SystemReading::Available(PowerSource::NotOnBattery)
    });

    // PrepareForSleep(true) -> WillSleep, then silent property change + PrepareForSleep(false)
    // -> DidWake and post-wake re-read picks up the changed NetworkManager state.
    events.borrow_mut().clear();
    server
        .emit_signal(
            None::<&str>,
            LOGIN1_PATH,
            "org.freedesktop.login1.Manager",
            "PrepareForSleep",
            &(true,),
        )
        .await
        .unwrap();
    wait_until(cx, Duration::from_secs(10), |_| {
        events.borrow().contains(&SystemEvent::WillSleep)
    });

    *nm_state.lock().unwrap() = (20u32, 1u32);
    server
        .emit_signal(
            None::<&str>,
            LOGIN1_PATH,
            "org.freedesktop.login1.Manager",
            "PrepareForSleep",
            &(false,),
        )
        .await
        .unwrap();
    wait_until(cx, Duration::from_secs(10), |cx| {
        events.borrow().contains(&SystemEvent::DidWake)
            && cx.read(|cx| ext.system_state(cx)).network
                == SystemReading::Available(NetworkStatus::Offline)
    });

    let final_state: SystemState = cx.read(|cx| ext.system_state(cx));
    assert_eq!(
        final_state.network,
        SystemReading::Available(NetworkStatus::Offline)
    );
}

#[test]
fn missing_dbus_daemon_fails_when_yard_require_dbus_is_set() {
    assert!(require_dbus_value(Some("1")));
    assert!(!require_dbus_value(Some("0")));
    assert!(!require_dbus_value(Some("")));
    assert!(!require_dbus_value(None));

    let skipped = PrivateBus::start_program("yard-nonexistent-dbus-daemon-for-test", false)
        .expect("missing daemon should skip cleanly when YARD_REQUIRE_DBUS is unset");
    assert!(skipped.is_none());

    let Err(error) = PrivateBus::start_program("yard-nonexistent-dbus-daemon-for-test", true)
    else {
        panic!("missing daemon must fail when YARD_REQUIRE_DBUS=1");
    };
    assert!(
        error.contains("YARD_REQUIRE_DBUS=1"),
        "error message should mention YARD_REQUIRE_DBUS=1, got: {error}"
    );
}

#[gpui::test]
async fn signal_emitted_before_first_getter_completes_is_observed(cx: &mut TestAppContext) {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    cx.executor().allow_parking();

    let on_battery = Arc::new(Mutex::new(false));
    let (entered_tx, mut entered_rx) = oneshot::channel();
    let (release_tx, release_rx) = oneshot::channel();
    let gate = Arc::new(Mutex::new(Some((entered_tx, release_rx))));

    let server = zbus::connection::Builder::address(bus.address.as_str())
        .unwrap()
        .serve_at(
            UPOWER_PATH,
            GatedUPower {
                on_battery: on_battery.clone(),
                first_gate: gate,
            },
        )
        .unwrap()
        .build()
        .await
        .unwrap();
    server.request_name(UPOWER_SERVICE).await.unwrap();

    let ext = cx.update(|cx| {
        shell::set_system_events_backend(
            cx,
            SystemEventsBackend::linux_bus_for_tests(&bus.address),
        );
        Extension::new(cx, "sync").unwrap()
    });

    // Wait until the initial OnBattery getter is blocked in flight.
    wait_until(cx, Duration::from_secs(10), |_| {
        matches!(entered_rx.try_recv(), Ok(Some(())))
    });

    // Mutate state and emit PropertiesChanged BEFORE the initial getter completes.
    *on_battery.lock().unwrap() = true;
    server
        .emit_signal(
            None::<&str>,
            UPOWER_PATH,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(
                UPOWER_SERVICE,
                HashMap::from([("OnBattery", zbus::zvariant::Value::from(true))]),
                Vec::<&str>::new(),
            ),
        )
        .await
        .unwrap();
    std::thread::sleep(Duration::from_millis(50));

    // Now release the blocked initial getter so it returns the stale `false`.
    let _ = release_tx.send(());

    // Subscribing before reading and tracking dirty signals must settle on Battery.
    wait_until(cx, Duration::from_secs(10), |cx| {
        cx.read(|cx| ext.system_state(cx)).power_source
            == SystemReading::Available(PowerSource::Battery)
    });
}

#[gpui::test]
async fn provider_replaced_by_separate_connection_delivers_property_signals(
    cx: &mut TestAppContext,
) {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    cx.executor().allow_parking();

    let on_battery_first = Arc::new(Mutex::new(false));
    let conn_first = zbus::connection::Builder::address(bus.address.as_str())
        .unwrap()
        .serve_at(UPOWER_PATH, MockUPower(on_battery_first))
        .unwrap()
        .build()
        .await
        .unwrap();
    let owner_first = conn_first
        .unique_name()
        .expect("first provider connection must have a unique name")
        .as_str()
        .to_owned();
    conn_first.request_name(UPOWER_SERVICE).await.unwrap();

    let ext = cx.update(|cx| {
        shell::set_system_events_backend(
            cx,
            SystemEventsBackend::linux_bus_for_tests(&bus.address),
        );
        Extension::new(cx, "sync").unwrap()
    });

    wait_until(cx, Duration::from_secs(10), |cx| {
        cx.read(|cx| ext.system_state(cx)).power_source
            == SystemReading::Available(PowerSource::NotOnBattery)
    });

    // Drop the first connection completely so the bus loses its owner.
    conn_first.release_name(UPOWER_SERVICE).await.unwrap();
    drop(conn_first);
    wait_until(cx, Duration::from_secs(10), |cx| {
        cx.read(|cx| ext.system_state(cx)).power_source == SystemReading::Unavailable
    });

    // Replace UPower with a brand new D-Bus connection and assert a distinct unique name.
    let on_battery_second = Arc::new(Mutex::new(false));
    let conn_second = zbus::connection::Builder::address(bus.address.as_str())
        .unwrap()
        .serve_at(UPOWER_PATH, MockUPower(on_battery_second.clone()))
        .unwrap()
        .build()
        .await
        .unwrap();
    let owner_second = conn_second
        .unique_name()
        .expect("replacement provider connection must have a unique name")
        .as_str()
        .to_owned();
    assert_ne!(
        owner_first, owner_second,
        "replacement provider must run on a separate connection with a new unique name"
    );
    conn_second.request_name(UPOWER_SERVICE).await.unwrap();

    wait_until(cx, Duration::from_secs(10), |cx| {
        cx.read(|cx| ext.system_state(cx)).power_source
            == SystemReading::Available(PowerSource::NotOnBattery)
    });

    // A PropertiesChanged signal emitted by the new connection must update power_source.
    *on_battery_second.lock().unwrap() = true;
    conn_second
        .emit_signal(
            None::<&str>,
            UPOWER_PATH,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(
                UPOWER_SERVICE,
                HashMap::from([("OnBattery", zbus::zvariant::Value::from(true))]),
                Vec::<&str>::new(),
            ),
        )
        .await
        .unwrap();

    wait_until(cx, Duration::from_secs(10), |cx| {
        cx.read(|cx| ext.system_state(cx)).power_source
            == SystemReading::Available(PowerSource::Battery)
    });
}

#[gpui::test]
async fn delayed_provider_and_signal_burst_do_not_stall_other_providers_or_logind(
    cx: &mut TestAppContext,
) {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    cx.executor().allow_parking();

    let nm_state = Arc::new(Mutex::new((70u32, 4u32)));
    let (nm_entered_tx, mut nm_entered_rx) = oneshot::channel();
    let (nm_release_tx, nm_release_rx) = oneshot::channel();
    let nm_gate = Arc::new(Mutex::new(Some((nm_entered_tx, nm_release_rx))));

    let nm_conn = zbus::connection::Builder::address(bus.address.as_str())
        .unwrap()
        .serve_at(
            NM_PATH,
            GatedNetworkManager {
                state: nm_state,
                first_gate: nm_gate,
            },
        )
        .unwrap()
        .build()
        .await
        .unwrap();
    nm_conn.request_name(NM_SERVICE).await.unwrap();

    let on_battery = Arc::new(Mutex::new(false));
    let other_conn = zbus::connection::Builder::address(bus.address.as_str())
        .unwrap()
        .serve_at(UPOWER_PATH, MockUPower(on_battery.clone()))
        .unwrap()
        .serve_at(LOGIN1_PATH, MockLogin1)
        .unwrap()
        .build()
        .await
        .unwrap();
    other_conn.request_name(UPOWER_SERVICE).await.unwrap();
    other_conn.request_name(LOGIN1_SERVICE).await.unwrap();

    let ext = cx.update(|cx| {
        shell::set_system_events_backend(
            cx,
            SystemEventsBackend::linux_bus_for_tests(&bus.address),
        );
        Extension::new(cx, "sync").unwrap()
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    let _sub = cx.update(|cx| {
        let events = events.clone();
        ext.observe_system_events(cx, move |event, _| {
            events.borrow_mut().push(event);
        })
    });

    // Wait until NetworkManager's GetAll is blocked in flight.
    wait_until(cx, Duration::from_secs(10), |_| {
        matches!(nm_entered_rx.try_recv(), Ok(Some(())))
    });

    // Flood the bus with >128 PropertiesChanged signals while NM is stuck, then
    // change UPower and emit a logind PrepareForSleep(true) signal.
    for index in 0..160u32 {
        other_conn
            .emit_signal(
                None::<&str>,
                "/org/example/Noise",
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
                &(
                    "org.example.Noise",
                    HashMap::from([("Tick", zbus::zvariant::Value::from(index))]),
                    Vec::<&str>::new(),
                ),
            )
            .await
            .unwrap();
    }

    *on_battery.lock().unwrap() = true;
    other_conn
        .emit_signal(
            None::<&str>,
            UPOWER_PATH,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(
                UPOWER_SERVICE,
                HashMap::from([("OnBattery", zbus::zvariant::Value::from(true))]),
                Vec::<&str>::new(),
            ),
        )
        .await
        .unwrap();
    other_conn
        .emit_signal(
            None::<&str>,
            LOGIN1_PATH,
            "org.freedesktop.login1.Manager",
            "PrepareForSleep",
            &(true,),
        )
        .await
        .unwrap();

    // UPower and logind must arrive promptly even though NM is still held past its deadline.
    wait_until(cx, Duration::from_secs(3), |cx| {
        cx.read(|cx| ext.system_state(cx)).power_source
            == SystemReading::Available(PowerSource::Battery)
            && events.borrow().contains(&SystemEvent::WillSleep)
    });

    // Holding NM past the 5-second method deadline must resolve network to Unavailable.
    wait_until(cx, Duration::from_secs(8), |cx| {
        cx.read(|cx| ext.system_state(cx)).network == SystemReading::Unavailable
    });

    let _ = nm_release_tx.send(());
}

#[gpui::test]
async fn restarted_logind_delivers_standalone_wake_and_rereads_fields(cx: &mut TestAppContext) {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    cx.executor().allow_parking();

    let on_battery = Arc::new(Mutex::new(false));
    let upower_conn = zbus::connection::Builder::address(bus.address.as_str())
        .unwrap()
        .serve_at(UPOWER_PATH, MockUPower(on_battery.clone()))
        .unwrap()
        .build()
        .await
        .unwrap();
    upower_conn.request_name(UPOWER_SERVICE).await.unwrap();

    let login_first = zbus::connection::Builder::address(bus.address.as_str())
        .unwrap()
        .serve_at(LOGIN1_PATH, MockLogin1)
        .unwrap()
        .build()
        .await
        .unwrap();
    let owner_first = login_first
        .unique_name()
        .expect("first login1 unique name")
        .as_str()
        .to_owned();
    login_first
        .request_name_with_flags(LOGIN1_SERVICE, RequestNameFlags::AllowReplacement.into())
        .await
        .unwrap();

    let ext = cx.update(|cx| {
        shell::set_system_events_backend(
            cx,
            SystemEventsBackend::linux_bus_for_tests(&bus.address),
        );
        Extension::new(cx, "sync").unwrap()
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    let _sub = cx.update(|cx| {
        let events = events.clone();
        ext.observe_system_events(cx, move |event, _| {
            events.borrow_mut().push(event);
        })
    });

    wait_until(cx, Duration::from_secs(10), |cx| {
        let state = cx.read(|cx| ext.system_state(cx));
        state.sleep_events == SystemReading::Available(())
            && state.power_source == SystemReading::Available(PowerSource::NotOnBattery)
    });

    // Establish an earlier delivered wake on the first logind connection.
    login_first
        .emit_signal(
            None::<&str>,
            LOGIN1_PATH,
            "org.freedesktop.login1.Manager",
            "PrepareForSleep",
            &(true,),
        )
        .await
        .unwrap();
    login_first
        .emit_signal(
            None::<&str>,
            LOGIN1_PATH,
            "org.freedesktop.login1.Manager",
            "PrepareForSleep",
            &(false,),
        )
        .await
        .unwrap();
    wait_until(cx, Duration::from_secs(10), |_| {
        events.borrow().contains(&SystemEvent::DidWake)
    });
    events.borrow_mut().clear();

    // Restart logind via outage + replacement connection with a new unique name.
    login_first.release_name(LOGIN1_SERVICE).await.unwrap();
    drop(login_first);
    wait_until(cx, Duration::from_secs(10), |cx| {
        cx.read(|cx| ext.system_state(cx)).sleep_events == SystemReading::Unavailable
    });

    let login_second = zbus::connection::Builder::address(bus.address.as_str())
        .unwrap()
        .serve_at(LOGIN1_PATH, MockLogin1)
        .unwrap()
        .build()
        .await
        .unwrap();
    let owner_second = login_second
        .unique_name()
        .expect("second login1 unique name")
        .as_str()
        .to_owned();
    assert_ne!(owner_first, owner_second);
    login_second
        .request_name_with_flags(LOGIN1_SERVICE, RequestNameFlags::AllowReplacement.into())
        .await
        .unwrap();
    wait_until(cx, Duration::from_secs(10), |cx| {
        cx.read(|cx| ext.system_state(cx)).sleep_events == SystemReading::Available(())
    });

    // Emit a standalone wake (missed PrepareForSleep(true)) after silent state change.
    *on_battery.lock().unwrap() = true;
    login_second
        .emit_signal(
            None::<&str>,
            LOGIN1_PATH,
            "org.freedesktop.login1.Manager",
            "PrepareForSleep",
            &(false,),
        )
        .await
        .unwrap();
    wait_until(cx, Duration::from_secs(10), |cx| {
        events.borrow().contains(&SystemEvent::DidWake)
            && cx.read(|cx| ext.system_state(cx)).power_source
                == SystemReading::Available(PowerSource::Battery)
    });

    // Fast owner replacement with no empty-owner outage must also deliver a standalone wake.
    events.borrow_mut().clear();
    let login_third = zbus::connection::Builder::address(bus.address.as_str())
        .unwrap()
        .serve_at(LOGIN1_PATH, MockLogin1)
        .unwrap()
        .build()
        .await
        .unwrap();
    let owner_third = login_third
        .unique_name()
        .expect("third login1 unique name")
        .as_str()
        .to_owned();
    assert_ne!(owner_second, owner_third);
    login_third
        .request_name_with_flags(
            LOGIN1_SERVICE,
            RequestNameFlags::ReplaceExisting | RequestNameFlags::AllowReplacement,
        )
        .await
        .unwrap();
    std::thread::sleep(Duration::from_millis(50));

    *on_battery.lock().unwrap() = false;
    login_third
        .emit_signal(
            None::<&str>,
            LOGIN1_PATH,
            "org.freedesktop.login1.Manager",
            "PrepareForSleep",
            &(false,),
        )
        .await
        .unwrap();
    wait_until(cx, Duration::from_secs(10), |cx| {
        events.borrow().contains(&SystemEvent::DidWake)
            && cx.read(|cx| ext.system_state(cx)).power_source
                == SystemReading::Available(PowerSource::NotOnBattery)
    });
}

#[gpui::test]
async fn quit_during_pending_dbus_read_completes_within_shutdown_timeout(cx: &mut TestAppContext) {
    let mut retries = retry_time::RetryBudget::standard();
    loop {
        let Some(bus) = PrivateBus::start() else {
            return;
        };
        let mut app = cx.new_app();
        app.executor().allow_parking();

        let nm_state = Arc::new(Mutex::new((70u32, 4u32)));
        let (nm_entered_tx, mut nm_entered_rx) = oneshot::channel();
        let (nm_release_tx, nm_release_rx) = oneshot::channel();
        let nm_gate = Arc::new(Mutex::new(Some((nm_entered_tx, nm_release_rx))));

        let nm_conn = zbus::connection::Builder::address(bus.address.as_str())
            .unwrap()
            .serve_at(
                NM_PATH,
                GatedNetworkManager {
                    state: nm_state,
                    first_gate: nm_gate,
                },
            )
            .unwrap()
            .build()
            .await
            .unwrap();
        nm_conn.request_name(NM_SERVICE).await.unwrap();

        let ext = app.update(|cx| {
            shell::set_system_events_backend(
                cx,
                SystemEventsBackend::linux_bus_for_tests(&bus.address),
            );
            Extension::new(cx, "sync").unwrap()
        });
        let received = Rc::new(RefCell::new(Vec::new()));
        let _sub = app.update(|cx| {
            let received = received.clone();
            ext.observe_system_events(cx, move |event, _| {
                received.borrow_mut().push(event);
            })
        });

        wait_until(&mut app, Duration::from_secs(10), |_| {
            matches!(nm_entered_rx.try_recv(), Ok(Some(())))
        });
        received.borrow_mut().clear();

        let started = Instant::now();
        app.quit();
        let elapsed = started.elapsed();

        let _ = nm_release_tx.send(());
        let _ = nm_conn
            .emit_signal(
                None::<&str>,
                NM_PATH,
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
                &(
                    NM_SERVICE,
                    HashMap::from([("State", zbus::zvariant::Value::from(20u32))]),
                    Vec::<&str>::new(),
                ),
            )
            .await;
        app.run_until_parked();

        assert!(
            received.borrow().is_empty(),
            "no handler may run after quit: {:?}",
            received.borrow()
        );

        if elapsed <= gpui::SHUTDOWN_TIMEOUT + Duration::from_millis(50) {
            return;
        }
        retries.fail_or_retry(format_args!(
            "quit during pending D-Bus read took {elapsed:?}, exceeding GPUI SHUTDOWN_TIMEOUT {:?}",
            gpui::SHUTDOWN_TIMEOUT
        ));
    }
}
