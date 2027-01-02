//! A real private bus; no environment mutation or in-memory shortcut backend.
//! Required hidden seam: GlobalShortcutBackend::portal_for_tests(address: &str,
//! deadline: Duration) -> Self. Uses the production portal worker with this bus
//! and capability/CreateSession deadline; consent has no deadline.
#![allow(dead_code)]

use futures::{FutureExt as _, StreamExt as _};
use gpui::TestAppContext;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    io::{BufRead as _, BufReader},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};
use yard_shell::{
    Extension, GlobalShortcutBackend, GlobalShortcutRegistration, GlobalShortcutRequest,
    set_global_shortcuts_backend,
};
use zbus::{
    Connection,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

pub const DESKTOP: &str = "/org/freedesktop/portal/desktop";
pub const SERVICE: &str = "org.freedesktop.portal.Desktop";
pub const ASSIGNED: &str = "Assigned private trigger";
pub type Options = HashMap<String, OwnedValue>;
pub type Shortcuts = Vec<(String, Options)>;

pub struct PrivateBus {
    child: Child,
    pub address: String,
    _dir: tempfile::TempDir,
}

impl PrivateBus {
    pub fn start(cx: &mut TestAppContext) -> Option<Self> {
        // zbus wakes from real worker threads, outside the deterministic scheduler.
        // Allow parking before bus setup or any awaited fake/DBus operation.
        cx.executor().allow_parking();
        let dir = tempfile::tempdir().unwrap();
        let mut child = match Command::new("dbus-daemon")
            .args([
                "--session",
                "--nofork",
                "--print-address=1",
                &format!("--address=unix:path={}", dir.path().join("bus").display()),
            ])
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("DBUS_SYSTEM_BUS_ADDRESS")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                assert_ne!(
                    std::env::var("YARD_REQUIRE_DBUS").ok().as_deref(),
                    Some("1"),
                    "YARD_REQUIRE_DBUS=1: dbus-daemon is required"
                );
                eprintln!("not run: no dbus-daemon (set YARD_REQUIRE_DBUS=1 on the runner)");
                return None;
            }
            Err(error) => panic!("private dbus-daemon: {error}"),
        };
        let mut address = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        assert!(!address.trim().is_empty());
        Some(Self {
            child,
            address: address.trim().into(),
            _dir: dir,
        })
    }
}
impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Clone, Debug)]
pub struct Call {
    pub request: OwnedObjectPath,
    pub session: OwnedObjectPath,
    pub shortcuts: Shortcuts,
}
#[derive(Clone, Copy, Default)]
pub enum CloseMode {
    #[default]
    Ok,
    Error,
    Hang,
}
pub type CloseObserver = Arc<dyn Fn() + Send + Sync>;
#[derive(Default)]
pub struct Seen {
    pub calls: Vec<(String, String)>,
    pub pending_requests: HashSet<String>,
    pub creates: Vec<Call>,
    pub binds: Vec<Call>,
    pub closed_requests: Vec<String>,
    pub closed_sessions: Vec<String>,
    pub session_close_times: Vec<(String, Instant)>,
    pub probes: usize,
    pub late_create: bool,
    pub bind_gate: Option<futures::channel::oneshot::Receiver<()>>,
    pub hang_probe: bool,
    pub hang_requests: bool,
    pub session_close: CloseMode,
    pub open_sessions: HashSet<String>,
    pub clients: Vec<String>,
    pub on_session_close: Option<CloseObserver>,
}
pub type State = Arc<Mutex<Seen>>;
thread_local! {
    static DIAGNOSTICS: RefCell<Vec<Weak<Mutex<Seen>>>> = const { RefCell::new(Vec::new()) };
}

fn dump_diagnostics() {
    DIAGNOSTICS.with(|states| {
        for state in states.borrow().iter().filter_map(Weak::upgrade) {
            let state = state.lock().unwrap();
            eprintln!("portal calls (received order):");
            for (method, path) in &state.calls {
                eprintln!("{method} {path}");
            }
            eprintln!("portal pending request paths:");
            let mut paths: Vec<_> = state.pending_requests.iter().collect();
            paths.sort();
            for path in paths {
                eprintln!("{path}");
            }
        }
    });
}
struct Request(State, String);
#[zbus::interface(name = "org.freedesktop.portal.Request")]
impl Request {
    async fn close(&self) {
        let hang = {
            let mut state = self.0.lock().unwrap();
            state.closed_requests.push(self.1.clone());
            if !state.hang_requests {
                state.pending_requests.remove(&self.1);
            }
            state.hang_requests
        };
        if hang {
            futures::future::pending::<()>().await;
        }
    }
}
struct Session(State, String);
#[zbus::interface(name = "org.freedesktop.portal.Session")]
impl Session {
    async fn close(&self) -> zbus::fdo::Result<()> {
        let (mode, observer) = {
            let mut state = self.0.lock().unwrap();
            state.closed_sessions.push(self.1.clone());
            state
                .session_close_times
                .push((self.1.clone(), Instant::now()));
            (state.session_close, state.on_session_close.clone())
        };
        if let Some(observer) = observer {
            observer();
        }
        match mode {
            CloseMode::Ok => {
                self.0.lock().unwrap().open_sessions.remove(&self.1);
                Ok(())
            }
            CloseMode::Error => Err(zbus::fdo::Error::Failed(
                "native-close-secret-canary".into(),
            )),
            CloseMode::Hang => futures::future::pending().await,
        }
    }
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}
struct Portal {
    state: State,
    version: u32,
    silent_create: bool,
}

fn string(options: &Options, name: &str) -> String {
    <&str>::try_from(options.get(name).unwrap()).unwrap().into()
}
fn path(kind: &str, sender: &str, token: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(format!(
        "/org/freedesktop/portal/desktop/{kind}/{}/{token}",
        sender.trim_start_matches(':').replace('.', "_")
    ))
    .unwrap()
}

#[zbus::interface(name = "org.freedesktop.portal.GlobalShortcuts")]
impl Portal {
    #[zbus(property, name = "version")]
    async fn version(&self) -> u32 {
        let hang = {
            let mut state = self.state.lock().unwrap();
            state.probes += 1;
            state.hang_probe
        };
        if hang {
            futures::future::pending::<()>().await;
        }
        self.version
    }
    async fn create_session(
        &self,
        options: Options,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        let sender = header.sender().unwrap().as_str();
        let request = path("request", sender, &string(&options, "handle_token"));
        let session = path("session", sender, &string(&options, "session_handle_token"));
        self.state
            .lock()
            .unwrap()
            .pending_requests
            .insert(request.to_string());
        if self.silent_create {
            return futures::future::pending().await;
        }
        conn.object_server()
            .at(
                request.clone(),
                Request(self.state.clone(), request.to_string()),
            )
            .await?;
        self.state.lock().unwrap().clients.push(sender.to_owned());
        let late_create = self.state.lock().unwrap().late_create;
        if !late_create {
            conn.object_server()
                .at(
                    session.clone(),
                    Session(self.state.clone(), session.to_string()),
                )
                .await?;
        }
        self.state.lock().unwrap().creates.push(Call {
            request: request.clone(),
            session,
            shortcuts: vec![],
        });
        Ok(request)
    }
    async fn bind_shortcuts(
        &self,
        session_handle: OwnedObjectPath,
        shortcuts: Shortcuts,
        _parent_window: String,
        options: Options,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        let request = path(
            "request",
            header.sender().unwrap().as_str(),
            &string(&options, "handle_token"),
        );
        self.state
            .lock()
            .unwrap()
            .pending_requests
            .insert(request.to_string());
        conn.object_server()
            .at(
                request.clone(),
                Request(self.state.clone(), request.to_string()),
            )
            .await?;
        self.state.lock().unwrap().binds.push(Call {
            request: request.clone(),
            session: session_handle,
            shortcuts,
        });
        let gate = self.state.lock().unwrap().bind_gate.take();
        if let Some(gate) = gate {
            let _ = gate.await;
        }
        Ok(request)
    }
}

pub struct Fake {
    pub conn: Connection,
    pub state: State,
    monitor: futures::future::AbortHandle,
}
impl Drop for Fake {
    fn drop(&mut self) {
        self.monitor.abort();
    }
}
impl Fake {
    pub async fn new(bus: &PrivateBus, version: u32, silent_create: bool) -> Self {
        let state = State::default();
        let conn = zbus::connection::Builder::address(bus.address.as_str())
            .unwrap()
            .serve_at(
                DESKTOP,
                Portal {
                    state: state.clone(),
                    version,
                    silent_create,
                },
            )
            .unwrap()
            .build()
            .await
            .unwrap();
        let mut messages = zbus::MessageStream::from(&conn);
        let observed = state.clone();
        let (monitor, registration) = futures::future::AbortHandle::new_pair();
        conn.executor()
            .spawn(
                async move {
                    let _ = futures::future::Abortable::new(
                        async move {
                            while let Some(Ok(message)) = messages.next().await {
                                let header = message.header();
                                if header.message_type() != zbus::message::Type::MethodCall {
                                    continue;
                                }
                                if let (Some(method), Some(path)) = (header.member(), header.path())
                                {
                                    let mut state = observed.lock().unwrap();
                                    state.calls.push((method.to_string(), path.to_string()));
                                }
                            }
                        },
                        registration,
                    )
                    .await;
                },
                "fake portal calls",
            )
            .detach();
        DIAGNOSTICS.with(|states| {
            let mut states = states.borrow_mut();
            states.retain(|state| state.strong_count() > 0);
            states.push(Arc::downgrade(&state));
        });
        conn.request_name(SERVICE).await.unwrap();
        Self {
            conn,
            state,
            monitor,
        }
    }
    pub async fn created(&self, call: &Call) {
        // Creation can happen after a timed-out client's speculative Close.
        self.conn
            .object_server()
            .at(
                call.session.clone(),
                Session(self.state.clone(), call.session.to_string()),
            )
            .await
            .unwrap();
        self.state
            .lock()
            .unwrap()
            .open_sessions
            .insert(call.session.to_string());
        self.response(
            call,
            0,
            HashMap::from([(
                "session_handle".into(),
                Value::from(call.session.clone()).try_into().unwrap(),
            )]),
        )
        .await;
    }
    pub async fn bound(&self, call: &Call, code: u32) {
        let shortcuts: Shortcuts = call
            .shortcuts
            .iter()
            .map(|(id, _)| {
                (
                    id.clone(),
                    HashMap::from([
                        (
                            "trigger_description".into(),
                            Value::from(ASSIGNED).try_into().unwrap(),
                        ),
                        (
                            "description".into(),
                            Value::from("private shortcut description")
                                .try_into()
                                .unwrap(),
                        ),
                    ]),
                )
            })
            .collect();
        self.response(
            call,
            code,
            HashMap::from([(
                "shortcuts".into(),
                Value::new(shortcuts).try_into().unwrap(),
            )]),
        )
        .await;
    }
    async fn response(&self, call: &Call, code: u32, results: Options) {
        self.state
            .lock()
            .unwrap()
            .pending_requests
            .remove(call.request.as_str());
        self.conn
            .emit_signal(
                None::<&str>,
                call.request.as_str(),
                "org.freedesktop.portal.Request",
                "Response",
                &(code, results),
            )
            .await
            .unwrap();
    }
    pub async fn signal(&self, call: &Call, name: &str, id: &str) {
        self.conn
            .emit_signal(
                None::<&str>,
                DESKTOP,
                "org.freedesktop.portal.GlobalShortcuts",
                name,
                &(call.session.clone(), id, 1_u64, Options::new()),
            )
            .await
            .unwrap();
    }
    pub async fn revoke(&self, call: &Call) {
        self.state
            .lock()
            .unwrap()
            .open_sessions
            .remove(call.session.as_str());
        self.conn
            .emit_signal(
                None::<&str>,
                call.session.as_str(),
                "org.freedesktop.portal.Session",
                "Closed",
                &(Options::new(),),
            )
            .await
            .unwrap();
    }
    /// No sleeps or UI/worker pumping between signals. The caller pauses the
    /// worker before this burst so every message is ready when it resumes.
    pub async fn burst(&self, call: &Call, names: &[&str], id: &str) {
        for name in names {
            self.signal(call, name, id).await;
        }
        self.fence().await;
    }
    pub async fn fence(&self) {
        // Fence emission through the fake, which survives client teardown.
        self.conn
            .call_method(
                Some(self.conn.unique_name().unwrap().as_str()),
                "/",
                Some("org.freedesktop.DBus.Peer"),
                "Ping",
                &(),
            )
            .await
            .unwrap();
    }
    pub async fn bind(&self, cx: &mut TestAppContext, index: usize) -> Call {
        wait(cx, || self.state.lock().unwrap().creates.len() > index);
        let call = self.state.lock().unwrap().creates[index].clone();
        self.created(&call).await;
        wait(cx, || {
            self.state
                .lock()
                .unwrap()
                .binds
                .iter()
                .any(|bind| bind.session == call.session)
        });
        self.state
            .lock()
            .unwrap()
            .binds
            .iter()
            .find(|bind| bind.session == call.session)
            .unwrap()
            .clone()
    }
    pub async fn remove_request(&self, call: &Call) {
        assert!(
            self.conn
                .object_server()
                .remove::<Request, _>(call.request.clone())
                .await
                .unwrap()
        );
    }
    /// Remove the remote session before the client observes Session.Closed.
    pub async fn remove_session(&self, call: &Call) {
        assert!(
            self.conn
                .object_server()
                .remove::<Session, _>(call.session.clone())
                .await
                .unwrap()
        );
        self.state
            .lock()
            .unwrap()
            .open_sessions
            .remove(call.session.as_str());
    }
}

pub fn install(cx: &mut TestAppContext, bus: &PrivateBus) -> Extension {
    cx.update(|cx| {
        set_global_shortcuts_backend(
            cx,
            GlobalShortcutBackend::portal_for_tests(&bus.address, Duration::from_millis(250)),
        );
        Extension::new(cx, "notes").unwrap()
    })
}
pub fn request(cx: &mut TestAppContext, ext: &Extension, id: &str) -> GlobalShortcutRequest {
    cx.update(|cx| ext.register_global_shortcut(cx, id, "ctrl-alt-shift-f9", |_| {}))
}
pub fn sleep_and_advance(cx: &TestAppContext, duration: Duration) {
    let slept = Instant::now();
    std::thread::sleep(duration);
    cx.executor().advance_clock(slept.elapsed());
}
pub fn wait(cx: &mut TestAppContext, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        if ready() {
            return;
        }
        if Instant::now() >= deadline {
            dump_diagnostics();
            panic!("portal test timed out");
        }
        sleep_and_advance(cx, Duration::from_millis(5));
    }
}
pub fn settle(
    cx: &mut TestAppContext,
    mut req: GlobalShortcutRequest,
) -> Result<GlobalShortcutRegistration, yard_shell::GlobalShortcutError> {
    let mut result = None;
    wait(cx, || {
        result = (&mut req).now_or_never();
        result.is_some()
    });
    result.unwrap()
}
pub fn drain(cx: &mut TestAppContext) {
    let end = Instant::now() + Duration::from_millis(150);
    wait(cx, || Instant::now() >= end);
}
