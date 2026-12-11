//! Fake portal transport and fake parent exporter for the Linux print tests
//! (#79 part C, review regressions).
//!
//! # Seams assumed by these tests (they do not exist yet; named here)
//!
//! Re-exported from `yard_shell` (`#[doc(hidden)]`, dev only), platform independent:
//! the portal flow runs over them on any system, so no real bus is needed.
//!
//! - `trait PortalTransport: Send + Sync + 'static`, the typed D-Bus boundary:
//!   - `fn has_print_service(&self) -> BoxFuture<'static, Result<bool, PortalError>>`:
//!     the typed capability probe. `Ok(false)` is a bus without the Print service.
//!   - `fn prepare_print(&self, parent: Option<String>)
//!     -> BoxFuture<'static, Result<PortalResponse<u32>, PortalError>>`: the token.
//!   - `fn print(&self, parent: Option<String>, token: u32, pdf: std::fs::File)
//!     -> BoxFuture<'static, Result<PortalResponse<()>, PortalError>>`: the PDF
//!     descriptor (rewound, readable), owned by the request future.
//! - `enum PortalResponse<T> { Success(T), Cancelled, Other }`: the portal's
//!   response codes 0, 1, and 2 (`Other` is the unspecified end, as when the dialog is
//!   closed from the window manager). `struct PortalError(pub String)`: a transport
//!   error, whose text is the system's and must never be logged.
//! - `trait ParentExporter: Send + Sync + 'static`:
//!   `fn export(&self, window: AnyWindowHandle) -> BoxFuture<'static, Option<ExportedParent>>`,
//!   asynchronous so the UI thread is never blocked, bounded by a deadline.
//!   `struct ExportedParent { pub identifier: String, pub keep_alive: Box<dyn Any + Send> }`:
//!   dropping `keep_alive` releases the exported handle (and what it borrows, as the
//!   Wayland display).
//! - `set_portal_transport(cx, Arc<dyn PortalTransport>)` and
//!   `set_parent_exporter(cx, Arc<dyn ParentExporter>)`. With
//!   `PrintSystem::Linux { portal: true }` and a transport installed, the portal
//!   backend runs its real flow (probe, export, `PreparePrint`, `Print`, deadlines,
//!   response mapping, descriptor lifetime) over the transport; no `PrintSeam` is set.
//! - Deadlines run on GPUI's executor clock, so `executor().advance_clock` expires
//!   them in tests.
#![allow(dead_code)]

use futures::{FutureExt as _, future::BoxFuture};
use gpui::{AnyWindowHandle, TestAppContext};
use std::{
    fs::File,
    io::Read as _,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use yard_shell::{
    ExportedParent, ParentExporter, PortalError, PortalResponse, PortalTransport, PrintSystem,
    set_parent_exporter, set_portal_transport, set_print_system,
};

pub use yard_shell::PrintResult;

pub type Events = Arc<Mutex<Vec<&'static str>>>;

pub fn events_of(events: &Events) -> Vec<&'static str> {
    events.lock().unwrap().clone()
}

pub fn count(events: &Events, name: &str) -> usize {
    events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| **e == name)
        .count()
}

/// What the fake does at one step.
#[derive(Clone)]
pub enum Step<T: Clone> {
    /// The portal answers with this response.
    Reply(PortalResponse<T>),
    /// The transport fails.
    Fail(String),
    /// The request is accepted and its connection stays alive, but no `Response`
    /// ever comes.
    Silent,
}

#[derive(Clone)]
pub enum Probe {
    Present,
    /// The bus answers but has no Print service.
    Absent,
    /// The bus never answers.
    Silent,
}

#[derive(Clone)]
pub struct Script {
    pub probe: Probe,
    pub prepare: Step<u32>,
    pub print: Step<()>,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            probe: Probe::Present,
            prepare: Step::Reply(PortalResponse::Success(7)),
            print: Step::Reply(PortalResponse::Success(())),
        }
    }
}

/// Pushes `name` when dropped: the end of a request future, answered or abandoned.
struct OnDrop(Events, &'static str);

impl Drop for OnDrop {
    fn drop(&mut self) {
        self.0.lock().unwrap().push(self.1);
    }
}

/// The PDF descriptor, closed when this drops.
struct TrackedFile {
    _file: File,
    closed: Arc<AtomicBool>,
}

impl Drop for TrackedFile {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

#[derive(Default)]
pub struct Seen {
    pub parents: Mutex<Vec<Option<String>>>,
    pub tokens: Mutex<Vec<u32>>,
    pub pdfs: Mutex<Vec<Vec<u8>>>,
    /// One flag per `Print` call: its descriptor was closed.
    pub descriptors: Mutex<Vec<Arc<AtomicBool>>>,
    pub prepare_calls: AtomicUsize,
    pub print_calls: AtomicUsize,
}

pub struct FakePortal {
    script: Mutex<Script>,
    pub events: Events,
    pub seen: Seen,
}

impl FakePortal {
    pub fn set(&self, script: Script) {
        *self.script.lock().unwrap() = script;
    }

    pub fn descriptor_closed(&self, index: usize) -> bool {
        self.seen.descriptors.lock().unwrap()[index].load(Ordering::SeqCst)
    }
}

async fn step<T: Clone>(step: Step<T>) -> Result<PortalResponse<T>, PortalError> {
    match step {
        Step::Reply(response) => Ok(response),
        Step::Fail(text) => Err(PortalError(text)),
        Step::Silent => futures::future::pending().await,
    }
}

impl PortalTransport for FakePortal {
    fn has_print_service(&self) -> BoxFuture<'static, Result<bool, PortalError>> {
        let probe = self.script.lock().unwrap().probe.clone();
        self.events.lock().unwrap().push("probe");
        async move {
            match probe {
                Probe::Present => Ok(true),
                Probe::Absent => Ok(false),
                Probe::Silent => futures::future::pending().await,
            }
        }
        .boxed()
    }

    fn prepare_print(
        &self,
        parent: Option<String>,
    ) -> BoxFuture<'static, Result<PortalResponse<u32>, PortalError>> {
        let script = self.script.lock().unwrap().prepare.clone();
        self.seen.prepare_calls.fetch_add(1, Ordering::SeqCst);
        self.seen.parents.lock().unwrap().push(parent);
        self.events.lock().unwrap().push("prepare");
        let done = OnDrop(self.events.clone(), "portal-done");
        async move {
            let _done = done;
            step(script).await
        }
        .boxed()
    }

    fn print(
        &self,
        parent: Option<String>,
        token: u32,
        mut pdf: File,
    ) -> BoxFuture<'static, Result<PortalResponse<()>, PortalError>> {
        let script = self.script.lock().unwrap().print.clone();
        self.seen.print_calls.fetch_add(1, Ordering::SeqCst);
        self.seen.parents.lock().unwrap().push(parent);
        self.seen.tokens.lock().unwrap().push(token);
        let mut bytes = Vec::new();
        pdf.read_to_end(&mut bytes).unwrap();
        self.seen.pdfs.lock().unwrap().push(bytes);
        let closed = Arc::new(AtomicBool::new(false));
        self.seen.descriptors.lock().unwrap().push(closed.clone());
        self.events.lock().unwrap().push("print");
        let done = OnDrop(self.events.clone(), "portal-done");
        let tracked = TrackedFile { _file: pdf, closed };
        async move {
            let _done = done;
            let _tracked = tracked;
            step(script).await
        }
        .boxed()
    }
}

pub enum Export {
    Immediate,
    /// The compositor never answers.
    Stalled,
    /// The window has no exportable handle.
    NoParent,
}

pub struct FakeExporter {
    mode: Mutex<Export>,
    events: Events,
}

impl FakeExporter {
    pub fn set(&self, mode: Export) {
        *self.mode.lock().unwrap() = mode;
    }
}

impl ParentExporter for FakeExporter {
    fn export(&self, _window: AnyWindowHandle) -> BoxFuture<'static, Option<ExportedParent>> {
        self.events.lock().unwrap().push("export");
        let events = self.events.clone();
        let mode = match *self.mode.lock().unwrap() {
            Export::Immediate => 0,
            Export::Stalled => 1,
            Export::NoParent => 2,
        };
        async move {
            match mode {
                0 => Some(ExportedParent {
                    identifier: "fake-parent".to_string(),
                    keep_alive: Box::new(OnDrop(events, "parent-dropped")),
                }),
                1 => futures::future::pending().await,
                _ => None,
            }
        }
        .boxed()
    }
}

pub struct Fakes {
    pub portal: Arc<FakePortal>,
    pub exporter: Arc<FakeExporter>,
    pub events: Events,
}

/// Linux with a fake portal and exporter installed; nothing native can run.
pub fn install_portal(cx: &mut TestAppContext, script: Script) -> Fakes {
    let events: Events = Arc::default();
    let portal = Arc::new(FakePortal {
        script: Mutex::new(script),
        events: events.clone(),
        seen: Seen::default(),
    });
    let exporter = Arc::new(FakeExporter {
        mode: Mutex::new(Export::Immediate),
        events: events.clone(),
    });
    let transport = portal.clone();
    let parents = exporter.clone();
    cx.update(|cx| {
        set_print_system(cx, PrintSystem::Linux { portal: true });
        set_portal_transport(cx, transport);
        set_parent_exporter(cx, parents);
    });
    Fakes {
        portal,
        exporter,
        events,
    }
}

/// Lets every deadline run out. More than one round: a later request opens a
/// deadline of its own only after the earlier one has ended.
pub fn expire_deadlines(cx: &mut TestAppContext) {
    for _ in 0..4 {
        cx.executor().advance_clock(Duration::from_secs(600));
        cx.run_until_parked();
    }
}
