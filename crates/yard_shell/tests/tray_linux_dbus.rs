#![cfg(target_os = "linux")]

//! Linux private D-Bus daemon tests for `yard_shell/tray`.
//!
//! `ksni` reads `DBUS_SESSION_BUS_ADDRESS` directly from the process environment,
//! so a single isolated `dbus-daemon` is started before `main` and bound to that
//! variable before any thread exists. Each test acquires `BUS_LOCK` and runs its
//! own `org.kde.StatusNotifierWatcher` so cases never collide on the bus.

use futures::{channel::oneshot, executor::block_on};
use gpui::{Menu, MenuItem, TestAppContext};
use image::{ImageFormat, Rgba, RgbaImage};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io::{self, BufRead as _, BufReader, Cursor},
    process::{Child, Command, Stdio},
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tempfile::TempDir;
use yard_shell::{self as shell, Extension, Tray, TrayBackend, TrayIcon, TrayStatus};
use zbus::{
    Connection,
    fdo::DBusProxy,
    zvariant::{OwnedValue, Structure, Value},
};

gpui::actions!(
    tray_linux_test,
    [Open, Inner, First, Newest, AfterRestart, Ping]
);

const WATCHER_SERVICE: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const SNI_PATH: &str = "/StatusNotifierItem";
const SNI_INTERFACE: &str = "org.kde.StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const MENU_INTERFACE: &str = "com.canonical.dbusmenu";
const PROPERTIES_INTERFACE: &str = "org.freedesktop.DBus.Properties";
const WAIT_TIMEOUT: Duration = Duration::from_secs(10);
const UI_BUDGET: Duration = Duration::from_millis(500);
const DROP_BUDGET: Duration = Duration::from_secs(2);

struct PrivateBus {
    child: Child,
    address: String,
    _dir: TempDir,
}

impl PrivateBus {
    fn start() -> Result<Option<Self>, String> {
        let required = std::env::var("YARD_REQUIRE_DBUS").ok().as_deref() == Some("1");
        let dir = tempfile::tempdir().expect("create temporary directory for private D-Bus socket");
        let socket = dir.path().join("bus");
        let bind_address = format!("unix:path={}", socket.display());
        let mut child = match Command::new("dbus-daemon")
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
                    return Err(
                        "YARD_REQUIRE_DBUS=1 is set, but private D-Bus daemon \"dbus-daemon\" was not found"
                            .to_owned(),
                    );
                }
                eprintln!("skipping Linux private D-Bus test: dbus-daemon is not installed");
                return Ok(None);
            }
            Err(error) => return Err(format!("failed to start private dbus-daemon: {error}")),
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
            return Err("private dbus-daemon exited without printing a bus address".to_owned());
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

static BUS: Mutex<Option<Result<Option<PrivateBus>, String>>> = Mutex::new(None);
static BUS_LOCK: Mutex<()> = Mutex::new(());

extern "C" fn stop_bus() {
    if let Ok(mut slot) = BUS.lock()
        && let Some(Ok(Some(bus))) = slot.take()
    {
        drop(bus);
    }
}

#[ctor::ctor(unsafe)]
fn start_private_bus_before_main() {
    let started = PrivateBus::start();
    if let Ok(Some(bus)) = &started {
        // SAFETY: runs before `main` and before libtest spawns any thread.
        unsafe { std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &bus.address) };
    }
    *BUS.lock().unwrap_or_else(|e| e.into_inner()) = Some(started);
    // SAFETY: `stop_bus` is a valid `extern "C"` function taking no arguments.
    unsafe { libc::atexit(stop_bus) };
}

fn bus_address() -> Option<String> {
    let guard = BUS.lock().unwrap_or_else(|e| e.into_inner());
    match guard.as_ref().expect("private bus initialized before main") {
        Ok(Some(bus)) => Some(bus.address.clone()),
        Ok(None) => None,
        Err(message) => panic!("{message}"),
    }
}

#[derive(Default)]
struct WatcherState {
    registered: Vec<String>,
    hang: bool,
    hang_entered: Option<oneshot::Sender<()>>,
}

struct MockWatcher {
    state: Arc<Mutex<WatcherState>>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl MockWatcher {
    async fn register_status_notifier_item(&self, service: String) -> zbus::fdo::Result<()> {
        let hang = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.registered.push(service);
            if let Some(entered) = state.hang_entered.take() {
                let _ = entered.send(());
            }
            state.hang
        };
        if hang {
            futures::future::pending::<()>().await;
        }
        Ok(())
    }

    fn register_status_notifier_host(&self, _service: String) {}

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .registered
            .clone()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }
}

struct RunningWatcher {
    conn: Connection,
    state: Arc<Mutex<WatcherState>>,
}

impl RunningWatcher {
    fn start(address: &str, state: Arc<Mutex<WatcherState>>) -> Self {
        let conn = block_on(async {
            let conn = zbus::connection::Builder::address(address)
                .unwrap()
                .serve_at(
                    WATCHER_PATH,
                    MockWatcher {
                        state: state.clone(),
                    },
                )
                .unwrap()
                .build()
                .await
                .unwrap();
            conn.request_name(WATCHER_SERVICE).await.unwrap();
            conn
        });
        Self { conn, state }
    }

    fn registered(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .registered
            .clone()
    }

    fn stop(self) {
        block_on(async move {
            self.conn
                .release_name(WATCHER_SERVICE)
                .await
                .expect("release watcher name");
            self.conn.close().await.expect("close watcher connection");
        });
    }
}

fn connect_client(address: &str) -> Connection {
    block_on(async {
        zbus::connection::Builder::address(address)
            .unwrap()
            .build()
            .await
            .unwrap()
    })
}

fn name_has_owner(client: &Connection, name: &str) -> bool {
    block_on(async {
        let dbus = DBusProxy::new(client).await.unwrap();
        dbus.name_has_owner(name.try_into().unwrap()).await.unwrap()
    })
}

fn item_bus_names(client: &Connection) -> Vec<String> {
    let prefix = format!("org.kde.StatusNotifierItem-{}-", std::process::id());
    block_on(async {
        let dbus = DBusProxy::new(client).await.unwrap();
        dbus.list_names()
            .await
            .unwrap()
            .into_iter()
            .map(|name| name.as_str().to_owned())
            .filter(|name| name.starts_with(&prefix))
            .collect()
    })
}

fn read_item_title(client: &Connection, service: &str) -> zbus::Result<String> {
    block_on(async {
        let reply = client
            .call_method(
                Some(service),
                SNI_PATH,
                Some(PROPERTIES_INTERFACE),
                "Get",
                &(SNI_INTERFACE, "Title"),
            )
            .await?;
        let value: OwnedValue = reply.body().deserialize()?;
        Ok(Value::from(value).downcast()?)
    })
}

fn read_item_tooltip_title(client: &Connection, service: &str) -> zbus::Result<String> {
    block_on(async {
        let reply = client
            .call_method(
                Some(service),
                SNI_PATH,
                Some(PROPERTIES_INTERFACE),
                "Get",
                &(SNI_INTERFACE, "ToolTip"),
            )
            .await?;
        let value: OwnedValue = reply.body().deserialize()?;
        let mut fields = Structure::try_from(Value::from(value))?
            .into_fields()
            .into_iter();
        let _icon_name = fields.next();
        let _icon_pixmap = fields.next();
        let title: String = fields.next().ok_or(zbus::Error::InvalidReply)?.downcast()?;
        Ok(title)
    })
}

fn peel_value_ref<'a, 'b>(mut value: &'a Value<'b>) -> &'a Value<'b> {
    while let Value::Value(inner) = value {
        value = inner.as_ref();
    }
    value
}

fn collect_child_labels(
    children: Vec<Value<'static>>,
    labels: &mut Vec<String>,
) -> zbus::Result<()> {
    for child in children {
        let mut value = child;
        while let Value::Value(inner) = value {
            value = *inner;
        }
        let mut fields = Structure::try_from(value)?.into_fields();
        if fields.len() < 3 {
            return Err(zbus::Error::InvalidReply);
        }
        let nested_value = fields.remove(2);
        let props_value = fields.remove(1);
        let mut visible = true;
        let mut label = None;
        if let Value::Dict(dict) = props_value {
            for (key, val) in dict.iter() {
                let Ok(key_str) = <&str>::try_from(peel_value_ref(key)) else {
                    continue;
                };
                let val_ref = peel_value_ref(val);
                match key_str {
                    "visible" => {
                        if let Ok(flag) = bool::try_from(val_ref) {
                            visible = flag;
                        }
                    }
                    "label" => {
                        if let Ok(text) = <&str>::try_from(val_ref) {
                            label = Some(text.to_owned());
                        }
                    }
                    _ => {}
                }
            }
        }
        if !visible {
            continue;
        }
        if let Some(label) = label {
            labels.push(label);
        }
        if let Ok(nested) = nested_value.downcast::<Vec<Value<'static>>>() {
            collect_child_labels(nested, labels)?;
        }
    }
    Ok(())
}

type LayoutNode = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

fn read_item_menu_labels(client: &Connection, service: &str) -> zbus::Result<Vec<String>> {
    block_on(async {
        let reply = client
            .call_method(
                Some(service),
                MENU_PATH,
                Some(MENU_INTERFACE),
                "GetLayout",
                &(0i32, -1i32, Vec::<&str>::new()),
            )
            .await?;
        let (_revision, (_id, _props, children)): (u32, LayoutNode) = reply.body().deserialize()?;
        let mut labels = Vec::new();
        collect_child_labels(children.into_iter().map(Value::from).collect(), &mut labels)?;
        Ok(labels)
    })
}

fn png_bytes(width: u32, height: u32) -> Vec<u8> {
    let image = RgbaImage::from_pixel(width, height, Rgba([0, 0, 0, 255]));
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .expect("encoding test PNG must succeed");
    bytes
}

fn wait_until(
    cx: &mut TestAppContext,
    timeout: Duration,
    description: &str,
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
        "timed out after {timeout:?} waiting for {description}"
    );
}

fn wait_for_names_gone(cx: &mut TestAppContext, client: &Connection, names: &[String]) {
    wait_until(cx, WAIT_TIMEOUT, "tray bus names to disappear", |_| {
        names.iter().all(|name| !name_has_owner(client, name))
    });
}

#[gpui::test]
fn with_watcher_registers_once_shows_and_serves_properties_and_menu(cx: &mut TestAppContext) {
    let Some(address) = bus_address() else {
        return;
    };
    let _bus_guard = BUS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();

    let client = connect_client(&address);
    let watcher = RunningWatcher::start(&address, Arc::default());
    let statuses: Rc<RefCell<Vec<TrayStatus>>> = Rc::new(RefCell::new(Vec::new()));

    let ext = cx.update(|cx| {
        shell::set_tray_backend(cx, TrayBackend::system("Tray Test"));
        let ext = Extension::new(cx, "notes").unwrap();
        let statuses = statuses.clone();
        ext.on_tray_status(cx, move |status, _| {
            statuses.borrow_mut().push(status);
        });
        ext
    });

    let icon = png_bytes(16, 16);
    cx.update(|cx| {
        ext.set_tray(
            Tray::new(TrayIcon::png(&icon))
                .tooltip("Notes tooltip")
                .menu(vec![
                    MenuItem::action("Open", Open),
                    MenuItem::separator(),
                    MenuItem::submenu(
                        Menu::new("More").items(vec![MenuItem::action("Inner", Inner)]),
                    ),
                ]),
            cx,
        )
    })
    .unwrap();
    assert_eq!(cx.read(|cx| ext.tray_status(cx)), Some(TrayStatus::Waiting));

    wait_until(
        cx,
        WAIT_TIMEOUT,
        "tray registration and Shown status",
        |cx| {
            watcher.registered().len() == 1
                && cx.read(|cx| ext.tray_status(cx)) == Some(TrayStatus::Shown)
                && *statuses.borrow() == vec![TrayStatus::Shown]
        },
    );

    let service = watcher.registered()[0].clone();
    assert_eq!(read_item_title(&client, &service).unwrap(), "Tray Test");
    assert_eq!(
        read_item_tooltip_title(&client, &service).unwrap(),
        "Notes tooltip"
    );
    let labels = read_item_menu_labels(&client, &service).unwrap();
    assert_eq!(labels, vec!["Open", "More", "Inner"]);

    cx.update(|cx| ext.remove_tray(cx));
    wait_for_names_gone(cx, &client, &[service]);
    watcher.stop();
    block_on(client.close()).unwrap();
}

#[gpui::test]
fn no_watcher_waits_and_serves_latest_menu_when_watcher_starts(cx: &mut TestAppContext) {
    let Some(address) = bus_address() else {
        return;
    };
    let _bus_guard = BUS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();

    let client = connect_client(&address);
    assert!(!name_has_owner(&client, WATCHER_SERVICE));
    let statuses: Rc<RefCell<Vec<TrayStatus>>> = Rc::new(RefCell::new(Vec::new()));

    let ext = cx.update(|cx| {
        shell::set_tray_backend(cx, TrayBackend::system("Tray Test"));
        let ext = Extension::new(cx, "notes").unwrap();
        let statuses = statuses.clone();
        ext.on_tray_status(cx, move |status, _| {
            statuses.borrow_mut().push(status);
        });
        ext
    });

    let icon = png_bytes(16, 16);
    let started = Instant::now();
    cx.update(|cx| {
        ext.set_tray(
            Tray::new(TrayIcon::png(&icon))
                .tooltip("Initial")
                .menu(vec![MenuItem::action("First", First)]),
            cx,
        )
    })
    .unwrap();
    assert!(
        started.elapsed() < UI_BUDGET,
        "set_tray with no watcher took {:?}",
        started.elapsed()
    );
    assert_eq!(cx.read(|cx| ext.tray_status(cx)), Some(TrayStatus::Waiting));

    // Wait until the item has claimed its bus name on the daemon with no watcher present.
    wait_until(cx, WAIT_TIMEOUT, "item bus name while waiting", |_| {
        !item_bus_names(&client).is_empty()
    });
    assert_eq!(cx.read(|cx| ext.tray_status(cx)), Some(TrayStatus::Waiting));
    assert!(statuses.borrow().is_empty());

    // Update tooltip and menu while still waiting for a watcher.
    cx.update(|cx| {
        ext.set_tray(
            Tray::new(TrayIcon::png(&icon))
                .tooltip("Updated")
                .menu(vec![MenuItem::action("Newest", Newest)]),
            cx,
        )
    })
    .unwrap();
    assert_eq!(cx.read(|cx| ext.tray_status(cx)), Some(TrayStatus::Waiting));

    let watcher = RunningWatcher::start(&address, Arc::default());
    wait_until(
        cx,
        WAIT_TIMEOUT,
        "late watcher registration and Shown",
        |cx| {
            !watcher.registered().is_empty()
                && cx.read(|cx| ext.tray_status(cx)) == Some(TrayStatus::Shown)
                && *statuses.borrow() == vec![TrayStatus::Shown]
        },
    );

    let service = watcher.registered().last().unwrap().clone();
    wait_until(
        cx,
        WAIT_TIMEOUT,
        "updated menu served to late watcher",
        |_| {
            read_item_tooltip_title(&client, &service).ok().as_deref() == Some("Updated")
                && read_item_menu_labels(&client, &service).ok().as_deref()
                    == Some(&["Newest".to_owned()][..])
        },
    );

    cx.update(|cx| ext.remove_tray(cx));
    wait_for_names_gone(cx, &client, &[service]);
    watcher.stop();
    block_on(client.close()).unwrap();
}

#[gpui::test]
fn watcher_stop_and_restart_transitions_waiting_then_shown_with_newest_menu(
    cx: &mut TestAppContext,
) {
    let Some(address) = bus_address() else {
        return;
    };
    let _bus_guard = BUS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();

    let client = connect_client(&address);
    let first_watcher = RunningWatcher::start(&address, Arc::default());
    let statuses: Rc<RefCell<Vec<TrayStatus>>> = Rc::new(RefCell::new(Vec::new()));

    let ext = cx.update(|cx| {
        shell::set_tray_backend(cx, TrayBackend::system("Tray Test"));
        let ext = Extension::new(cx, "notes").unwrap();
        let statuses = statuses.clone();
        ext.on_tray_status(cx, move |status, _| {
            statuses.borrow_mut().push(status);
        });
        ext
    });

    let icon = png_bytes(16, 16);
    cx.update(|cx| {
        ext.set_tray(
            Tray::new(TrayIcon::png(&icon))
                .tooltip("First")
                .menu(vec![MenuItem::action("First", First)]),
            cx,
        )
    })
    .unwrap();
    wait_until(cx, WAIT_TIMEOUT, "initial Shown status", |cx| {
        !first_watcher.registered().is_empty()
            && cx.read(|cx| ext.tray_status(cx)) == Some(TrayStatus::Shown)
            && *statuses.borrow() == vec![TrayStatus::Shown]
    });

    first_watcher.stop();
    wait_until(cx, WAIT_TIMEOUT, "Waiting after watcher stops", |cx| {
        cx.read(|cx| ext.tray_status(cx)) == Some(TrayStatus::Waiting)
            && *statuses.borrow() == vec![TrayStatus::Shown, TrayStatus::Waiting]
    });

    cx.update(|cx| {
        ext.set_tray(
            Tray::new(TrayIcon::png(&icon))
                .tooltip("After Restart")
                .menu(vec![MenuItem::action("After Restart", AfterRestart)]),
            cx,
        )
    })
    .unwrap();
    assert_eq!(cx.read(|cx| ext.tray_status(cx)), Some(TrayStatus::Waiting));

    let second_watcher = RunningWatcher::start(&address, Arc::default());
    wait_until(cx, WAIT_TIMEOUT, "Shown after watcher restarts", |cx| {
        !second_watcher.registered().is_empty()
            && cx.read(|cx| ext.tray_status(cx)) == Some(TrayStatus::Shown)
            && *statuses.borrow() == vec![TrayStatus::Shown, TrayStatus::Waiting, TrayStatus::Shown]
    });

    let service = second_watcher.registered().last().unwrap().clone();
    wait_until(cx, WAIT_TIMEOUT, "newest menu served after restart", |_| {
        read_item_tooltip_title(&client, &service).ok().as_deref() == Some("After Restart")
            && read_item_menu_labels(&client, &service).ok().as_deref()
                == Some(&["After Restart".to_owned()][..])
    });

    cx.update(|cx| ext.remove_tray(cx));
    wait_for_names_gone(cx, &client, &[service]);
    second_watcher.stop();
    block_on(client.close()).unwrap();
}

#[gpui::test]
fn hanging_watcher_never_blocks_tray_calls_events_or_app_drop(cx: &mut TestAppContext) {
    let Some(address) = bus_address() else {
        return;
    };
    let _bus_guard = BUS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();

    let client = connect_client(&address);
    let (entered_tx, mut entered_rx) = oneshot::channel();
    let watcher_state = Arc::new(Mutex::new(WatcherState {
        registered: Vec::new(),
        hang: true,
        hang_entered: Some(entered_tx),
    }));
    let watcher = RunningWatcher::start(&address, watcher_state);

    let app = cx.new_app();
    let pinged = Rc::new(Cell::new(0usize));
    let (alpha, beta) = app.update(|cx| {
        shell::set_tray_backend(cx, TrayBackend::system("Tray Test"));
        let pinged = pinged.clone();
        cx.on_action(move |_: &Ping, _| {
            pinged.set(pinged.get() + 1);
        });
        (
            Extension::new(cx, "alpha").unwrap(),
            Extension::new(cx, "beta").unwrap(),
        )
    });

    let icon = png_bytes(16, 16);

    let started = Instant::now();
    app.update(|cx| {
        alpha.set_tray(
            Tray::new(TrayIcon::png(&icon)).menu(vec![MenuItem::action("First", First)]),
            cx,
        )
    })
    .unwrap();
    assert!(
        started.elapsed() < UI_BUDGET,
        "first set_tray blocked for {:?}",
        started.elapsed()
    );
    assert_eq!(
        app.read(|cx| alpha.tray_status(cx)),
        Some(TrayStatus::Waiting)
    );

    // Confirm the watcher actually received the registration call and is hung inside it.
    wait_until(
        cx,
        WAIT_TIMEOUT,
        "hanging watcher to receive registration",
        |_| matches!(entered_rx.try_recv(), Ok(Some(()))),
    );

    let started = Instant::now();
    app.update(|cx| {
        alpha.set_tray(
            Tray::new(TrayIcon::png(&icon)).menu(vec![MenuItem::action("Newest", Newest)]),
            cx,
        )
    })
    .unwrap();
    assert!(
        started.elapsed() < UI_BUDGET,
        "second set_tray blocked for {:?}",
        started.elapsed()
    );

    let started = Instant::now();
    app.update(|cx| cx.dispatch_action(&Ping));
    app.run_until_parked();
    assert!(
        started.elapsed() < UI_BUDGET,
        "event handling blocked for {:?}",
        started.elapsed()
    );
    assert_eq!(pinged.get(), 1);
    assert_eq!(
        app.read(|cx| alpha.tray_status(cx)),
        Some(TrayStatus::Waiting)
    );

    let started = Instant::now();
    app.update(|cx| alpha.remove_tray(cx));
    assert!(
        started.elapsed() < UI_BUDGET,
        "remove_tray blocked for {:?}",
        started.elapsed()
    );
    assert_eq!(app.read(|cx| alpha.tray_status(cx)), None);

    let started = Instant::now();
    app.update(|cx| {
        beta.set_tray(
            Tray::new(TrayIcon::png(&icon)).menu(vec![MenuItem::action("Open", Open)]),
            cx,
        )
    })
    .unwrap();
    assert!(
        started.elapsed() < UI_BUDGET,
        "new owner set_tray blocked for {:?}",
        started.elapsed()
    );
    assert_eq!(
        app.read(|cx| beta.tray_status(cx)),
        Some(TrayStatus::Waiting)
    );

    let registered = watcher.registered();
    let started = Instant::now();
    drop(app);
    assert!(
        started.elapsed() < DROP_BUDGET,
        "dropping app during hanging registration blocked for {:?}",
        started.elapsed()
    );

    watcher.stop();
    wait_for_names_gone(cx, &client, &registered);
    block_on(client.close()).unwrap();
}

#[gpui::test]
fn remove_tray_releases_bus_name_and_emits_no_more_statuses(cx: &mut TestAppContext) {
    let Some(address) = bus_address() else {
        return;
    };
    let _bus_guard = BUS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();

    let client = connect_client(&address);
    let watcher = RunningWatcher::start(&address, Arc::default());
    let statuses: Rc<RefCell<Vec<TrayStatus>>> = Rc::new(RefCell::new(Vec::new()));

    let ext = cx.update(|cx| {
        shell::set_tray_backend(cx, TrayBackend::system("Tray Test"));
        let ext = Extension::new(cx, "notes").unwrap();
        let statuses = statuses.clone();
        ext.on_tray_status(cx, move |status, _| {
            statuses.borrow_mut().push(status);
        });
        ext
    });

    let icon = png_bytes(16, 16);
    cx.update(|cx| ext.set_tray(Tray::new(TrayIcon::png(&icon)), cx))
        .unwrap();
    wait_until(cx, WAIT_TIMEOUT, "Shown before remove_tray", |cx| {
        !watcher.registered().is_empty()
            && cx.read(|cx| ext.tray_status(cx)) == Some(TrayStatus::Shown)
            && *statuses.borrow() == vec![TrayStatus::Shown]
    });

    let service = watcher.registered()[0].clone();
    assert!(name_has_owner(&client, &service));

    cx.update(|cx| ext.remove_tray(cx));
    assert_eq!(cx.read(|cx| ext.tray_status(cx)), None);
    wait_for_names_gone(cx, &client, &[service]);

    // Stopping the watcher after removal must not emit Waiting.
    watcher.stop();
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| ext.tray_status(cx)), None);
    assert_eq!(*statuses.borrow(), vec![TrayStatus::Shown]);

    block_on(client.close()).unwrap();
}
