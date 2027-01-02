use super::super::{
    DockTaskbarFailure, DockTaskbarResult, DockTaskbarUnavailable, TaskbarProgress,
};
use DockTaskbarResult::{InvalidProgress, Submitted, Unavailable};
use DockTaskbarUnavailable::{MissingDesktopFile, NoLauncher, ShuttingDown, UnsupportedMode};
use std::{cell::Cell, collections::BTreeSet, rc::Rc};

pub const LAUNCHER_ENTRY_BUS_NAME: &str = "com.canonical.Unity";
pub const LAUNCHER_ENTRY_INTERFACE: &str = "com.canonical.Unity.LauncherEntry";
pub const LAUNCHER_ENTRY_SIGNAL: &str = "Update";

#[derive(Clone, PartialEq)]
pub enum LauncherEntryValue {
    Int64(i64),
    Bool(bool),
    Float64(f64),
}

#[derive(Clone, PartialEq)]
pub struct LauncherEntryProperties {
    pub count: i64,
    pub count_visible: bool,
    pub progress: f64,
    pub progress_visible: bool,
}

impl LauncherEntryProperties {
    pub fn to_dbus_fields(&self) -> [(&'static str, LauncherEntryValue); 4] {
        use LauncherEntryValue::{Bool, Float64, Int64};
        [
            ("count", Int64(self.count)),
            ("count-visible", Bool(self.count_visible)),
            ("progress", Float64(self.progress)),
            ("progress-visible", Bool(self.progress_visible)),
        ]
    }
}

#[derive(Clone, PartialEq)]
pub struct LauncherEntryMessage {
    pub app_uri: String,
    pub properties: LauncherEntryProperties,
}

impl std::fmt::Debug for LauncherEntryValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Int64(_) => "Int64(..)",
            Self::Bool(_) => "Bool(..)",
            Self::Float64(_) => "Float64(..)",
        })
    }
}

impl std::fmt::Debug for LauncherEntryProperties {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LauncherEntryProperties { .. }")
    }
}

impl std::fmt::Debug for LauncherEntryMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LauncherEntryMessage { .. }")
    }
}

pub fn build_launcher_entry_message(
    desktop_id: &str,
    count: u32,
    progress: TaskbarProgress,
) -> Result<LauncherEntryMessage, DockTaskbarUnavailable> {
    let (progress, progress_visible) = match progress {
        TaskbarProgress::None => (0.0, false),
        TaskbarProgress::Normal(percent @ 0..=100) => (f64::from(percent) / 100.0, true),
        _ => return Err(UnsupportedMode),
    };
    Ok(LauncherEntryMessage {
        app_uri: format!("application://{}", desktop_entry_filename(desktop_id)),
        properties: LauncherEntryProperties {
            count: i64::from(count.min(i32::MAX as u32 - 1)),
            count_visible: count != 0,
            progress,
            progress_visible,
        },
    })
}

pub(in crate::dock_taskbar) fn desktop_entry_filename(desktop_id: &str) -> String {
    format!("{desktop_id}.desktop")
}

#[cfg(any(test, feature = "test-support"))]
pub trait LinuxLauncherBus {
    fn has_launcher_owner(&self) -> bool;
    fn desktop_file_installed(&self, desktop_id: &str) -> bool;
    fn emit_update(&mut self, message: &LauncherEntryMessage) -> Result<(), DockTaskbarFailure>;
    fn close(&mut self);
}

#[derive(Clone, Copy, Default)]
pub(in crate::dock_taskbar) struct LauncherState {
    pub count: u32,
    pub progress: TaskbarProgress,
    pub urgent: bool,
}

impl LauncherState {
    pub fn is_clear(self) -> bool {
        self.count == 0 && self.progress == TaskbarProgress::None && !self.urgent
    }

    pub fn message(self, desktop_id: &str) -> Result<LauncherEntryMessage, DockTaskbarUnavailable> {
        build_launcher_entry_message(desktop_id, self.count, self.progress)
    }
}

#[cfg(any(test, feature = "test-support"))]
pub struct LinuxDockAdapter<B> {
    desktop_id: String,
    bus: B,
    state: LauncherState,
    closed: bool,
}

#[cfg(any(test, feature = "test-support"))]
impl<B: LinuxLauncherBus> LinuxDockAdapter<B> {
    pub fn new(desktop_id: impl Into<String>, bus: B) -> Self {
        Self {
            desktop_id: desktop_id.into(),
            bus,
            state: LauncherState::default(),
            closed: false,
        }
    }

    pub fn bus(&self) -> &B {
        &self.bus
    }

    pub fn bus_mut(&mut self) -> &mut B {
        &mut self.bus
    }

    pub fn set_badge(&mut self, count: u32) -> DockTaskbarResult {
        self.submit(LauncherState {
            count,
            ..self.state
        })
    }

    pub fn set_progress(&mut self, progress: TaskbarProgress) -> DockTaskbarResult {
        self.submit(LauncherState {
            progress,
            ..self.state
        })
    }

    pub fn on_launcher_owner_changed(&mut self, has_owner: bool) {
        if has_owner && !self.state.is_clear() {
            self.submit(self.state);
        }
    }

    pub fn quit_clear_and_close(&mut self) -> DockTaskbarResult {
        if self.closed {
            return Unavailable(ShuttingDown);
        }
        let result = self.submit(LauncherState::default());
        self.closed = true;
        self.bus.close();
        result
    }

    fn submit(&mut self, next: LauncherState) -> DockTaskbarResult {
        if self.closed {
            return Unavailable(ShuttingDown);
        }
        if !next.progress.is_valid() {
            return InvalidProgress;
        }
        let message = match next.message(&self.desktop_id) {
            Ok(message) => message,
            Err(reason) => return Unavailable(reason),
        };
        if !self.bus.has_launcher_owner() {
            return Unavailable(NoLauncher);
        }
        if !self.bus.desktop_file_installed(&self.desktop_id) {
            return Unavailable(MissingDesktopFile);
        }
        let result = self.bus.emit_update(&message).into();
        if result == Submitted {
            self.state = next;
        }
        result
    }
}

/// The transport boundary used by the native backend.
pub trait LinuxLauncherTransport {
    fn desktop_file_installed(&self, desktop_id: &str) -> bool;
    fn launcher_owner(
        &mut self,
    ) -> impl Future<Output = Result<Option<String>, DockTaskbarFailure>>;
    fn emit_update(
        &mut self,
        owner: &str,
        message: &LauncherEntryMessage,
    ) -> impl Future<Output = Result<(), DockTaskbarFailure>>;
    fn emit_update_with_urgent(
        &mut self,
        owner: &str,
        message: &LauncherEntryMessage,
        _urgent: bool,
    ) -> impl Future<Output = Result<(), DockTaskbarFailure>> {
        self.emit_update(owner, message)
    }
    fn recipient_alive(
        &mut self,
        _recipient: &str,
    ) -> impl Future<Output = Result<bool, DockTaskbarFailure>> {
        std::future::ready(Ok(true))
    }

    fn close(&mut self) -> impl Future<Output = Result<(), DockTaskbarFailure>>;
}

pub struct AsyncLinuxDockAdapter<B> {
    stopping: Cell<bool>,
    urgent_allowed: Rc<Cell<bool>>,
    state: futures::lock::Mutex<AsyncState<B>>,
}

struct AsyncState<B> {
    desktop_id: String,
    bus: B,
    last: LauncherState,
    owner: Option<String>,
    may_need_clear: bool,
    urgent_recipients: BTreeSet<String>,
}

use DockTaskbarFailure::{Attention, Clear, Connection};
use DockTaskbarResult::Failed;

impl<B: LinuxLauncherTransport> AsyncLinuxDockAdapter<B> {
    #[cfg(any(test, feature = "test-support"))]
    pub fn new(desktop_id: impl Into<String>, bus: B) -> Self {
        Self::with_urgency(desktop_id, bus, Rc::default())
    }

    pub(in crate::dock_taskbar) fn with_urgency(
        desktop_id: impl Into<String>,
        bus: B,
        urgent_allowed: Rc<Cell<bool>>,
    ) -> Self {
        Self {
            stopping: Cell::new(false),
            urgent_allowed,
            state: futures::lock::Mutex::new(AsyncState {
                desktop_id: desktop_id.into(),
                bus,
                last: LauncherState::default(),
                owner: None,
                may_need_clear: false,
                urgent_recipients: BTreeSet::new(),
            }),
        }
    }

    pub fn start_quit(&self) {
        self.stopping.set(true);
        self.end_urgency();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn set_badge(&self, count: u32) -> DockTaskbarResult {
        self.write(super::super::Write::Badge(count)).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn set_progress(&self, progress: TaskbarProgress) -> DockTaskbarResult {
        self.write(super::super::Write::Progress(progress)).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn set_urgent(&self, urgent: bool) -> DockTaskbarResult {
        if !urgent {
            return self.clear_urgency().await;
        }
        self.urgent_allowed.set(true);
        let result = self.request_urgency().await;
        if result != Submitted && !self.stopping.get() {
            self.clear_urgency().await;
        }
        result
    }

    pub fn end_urgency(&self) {
        self.urgent_allowed.set(false);
    }

    pub(in crate::dock_taskbar) async fn request_urgency(&self) -> DockTaskbarResult {
        let mut state = self.state.lock().await;
        let next = LauncherState {
            urgent: true,
            ..state.last
        };
        state
            .submit(&self.stopping, &self.urgent_allowed, next, Attention, false)
            .await
    }

    pub(in crate::dock_taskbar) async fn clear_urgency(&self) -> DockTaskbarResult {
        self.end_urgency();
        let mut state = self.state.lock().await;
        if self.stopping.get() {
            return Unavailable(ShuttingDown);
        }
        state.last.urgent = false;
        let last = state.last;
        state.clear_recipients(None, last).await
    }

    pub async fn retry_urgency_cleanup(&self) -> DockTaskbarResult {
        let mut state = self.state.lock().await;
        if self.stopping.get() {
            return Unavailable(ShuttingDown);
        }
        let owner = self
            .urgent_allowed
            .get()
            .then(|| state.owner.clone())
            .flatten();
        let last = state.last;
        state.clear_recipients(owner.as_deref(), last).await
    }

    pub(in crate::dock_taskbar) async fn write(
        &self,
        write: super::super::Write,
    ) -> DockTaskbarResult {
        if self.stopping.get() {
            return Unavailable(ShuttingDown);
        }
        let mut state = self.state.lock().await;
        let (next, failure) = match write {
            super::super::Write::Badge(count) => (
                LauncherState {
                    count,
                    ..state.last
                },
                DockTaskbarFailure::Badge,
            ),
            super::super::Write::Progress(progress) => (
                LauncherState {
                    progress,
                    ..state.last
                },
                DockTaskbarFailure::Progress,
            ),
        };
        state
            .submit(&self.stopping, &self.urgent_allowed, next, failure, false)
            .await
    }

    pub async fn on_launcher_owner_changed(&self) -> DockTaskbarResult {
        if self.stopping.get() {
            return Unavailable(ShuttingDown);
        }
        let mut state = self.state.lock().await;
        if self.stopping.get() {
            return Unavailable(ShuttingDown);
        }
        if state.last.is_clear() && !state.may_need_clear && state.urgent_recipients.is_empty() {
            return Submitted;
        }
        let last = state.last;
        state
            .submit(&self.stopping, &self.urgent_allowed, last, Connection, true)
            .await
    }

    pub async fn on_launcher_owner_lost(&self, previous_owner: &str) -> DockTaskbarResult {
        if self.stopping.get() {
            return Unavailable(ShuttingDown);
        }
        let mut state = self.state.lock().await;
        if self.stopping.get() {
            return Unavailable(ShuttingDown);
        }
        if state.owner.as_deref() == Some(previous_owner) {
            state.owner = None;
        }
        let keep = self
            .urgent_allowed
            .get()
            .then(|| state.owner.clone())
            .flatten();
        let last = state.last;
        state.clear_recipients(keep.as_deref(), last).await
    }

    pub async fn quit_clear_and_close(&self) -> DockTaskbarResult {
        self.start_quit();
        let mut state = self.state.lock().await;
        let mut result = state.clear().await;
        if matches!(result, Failed(_)) && !state.urgent_recipients.is_empty() {
            result = state.clear().await;
        }
        state.may_need_clear = false;
        state.last = LauncherState::default();
        state.owner = None;
        let close = state.bus.close().await;
        if result == Submitted {
            close.into()
        } else {
            result
        }
    }
}

impl<B: LinuxLauncherTransport> AsyncState<B> {
    async fn owner(&mut self) -> Result<String, DockTaskbarResult> {
        self.bus
            .launcher_owner()
            .await
            .map_err(Failed)?
            .ok_or(Unavailable(NoLauncher))
    }

    async fn submit(
        &mut self,
        stopping: &Cell<bool>,
        urgent_allowed: &Cell<bool>,
        mut next: LauncherState,
        failure: DockTaskbarFailure,
        replay: bool,
    ) -> DockTaskbarResult {
        if stopping.get() {
            return Unavailable(ShuttingDown);
        }
        if !next.progress.is_valid() {
            return InvalidProgress;
        }
        let message = match next.message(&self.desktop_id) {
            Ok(message) => message,
            Err(reason) => return Unavailable(reason),
        };
        if !(failure == Attention && !next.urgent)
            && !self.bus.desktop_file_installed(&self.desktop_id)
        {
            return Unavailable(MissingDesktopFile);
        }
        let mut owner = match self.owner().await {
            Ok(owner) => owner,
            Err(result) => {
                if result == Unavailable(NoLauncher) {
                    self.owner = None;
                    let last = self.last;
                    self.clear_recipients(None, last).await;
                }
                return result;
            }
        };

        loop {
            if stopping.get() {
                return Unavailable(ShuttingDown);
            }
            let last = self.last;
            let keep = urgent_allowed.get().then_some(owner.as_str());
            self.clear_recipients(keep, last).await;
            if stopping.get() {
                return Unavailable(ShuttingDown);
            }
            next.urgent &= urgent_allowed.get();
            if failure == Attention && !next.urgent || replay && self.owner.as_ref() == Some(&owner)
            {
                return Submitted;
            }
            self.may_need_clear |= failure != Attention;
            if next.urgent {
                // Register before polling the send: a frame can arrive even if
                // the following confirmation fails or ownership changes.
                self.urgent_recipients.insert(owner.clone());
            }
            let sent = self
                .bus
                .emit_update_with_urgent(&owner, &message, next.urgent)
                .await;
            match self.owner().await {
                Ok(current) if current != owner => owner = current,
                Ok(_) if sent.is_ok() => {
                    if !next.urgent {
                        self.urgent_recipients.remove(&owner);
                    }
                    next.urgent &= urgent_allowed.get();
                    self.last = next;
                    self.owner = Some(owner);
                    self.may_need_clear = next.count != 0 || next.progress != TaskbarProgress::None;
                    return Submitted;
                }
                Ok(_) => return Failed(failure),
                Err(result) => {
                    if result == Unavailable(NoLauncher) {
                        self.owner = None;
                    }
                    return result;
                }
            }
        }
    }

    async fn clear_recipients(
        &mut self,
        keep: Option<&str>,
        snapshot: LauncherState,
    ) -> DockTaskbarResult {
        let message = snapshot
            .message(&self.desktop_id)
            .expect("confirmed snapshot is supported");
        let mut result = Submitted;
        for recipient in self.urgent_recipients.clone() {
            if keep == Some(recipient.as_str()) {
                continue;
            }
            let cleared = match self.bus.recipient_alive(&recipient).await {
                Ok(false) => {
                    if self.owner.as_ref() == Some(&recipient) {
                        self.owner = None;
                    }
                    true
                }
                Ok(true) => {
                    self.bus
                        .emit_update_with_urgent(&recipient, &message, false)
                        .await
                        .is_ok()
                        && self.bus.recipient_alive(&recipient).await.is_ok()
                }
                Err(_) => false,
            };
            if cleared {
                self.urgent_recipients.remove(&recipient);
            } else {
                result = Failed(Attention);
            }
        }
        result
    }

    async fn clear(&mut self) -> DockTaskbarResult {
        if !self.may_need_clear && self.urgent_recipients.is_empty() {
            return Submitted;
        }
        let snapshot = LauncherState::default();
        let owner = if self.may_need_clear {
            self.owner().await.map(Some)
        } else {
            Ok(None)
        };
        let tracked = owner
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .is_some_and(|owner| self.urgent_recipients.contains(owner));
        let result = self.clear_recipients(None, snapshot).await;
        if tracked {
            self.may_need_clear = owner
                .as_ref()
                .ok()
                .and_then(Option::as_ref)
                .is_some_and(|owner| self.urgent_recipients.contains(owner));
            return result;
        }
        match owner {
            Ok(Some(owner)) => {
                let message = snapshot
                    .message(&self.desktop_id)
                    .expect("clear is supported");
                if self
                    .bus
                    .emit_update_with_urgent(&owner, &message, false)
                    .await
                    .is_err()
                {
                    return Failed(Clear);
                }
                self.may_need_clear = false;
                result
            }
            Ok(None) => result,
            Err(error) if result == Submitted => error,
            Err(_) => result,
        }
    }
}

pub const X11_ATOM_NET_SUPPORTED: &str = "_NET_SUPPORTED";
pub const X11_ATOM_NET_WM_STATE: &str = "_NET_WM_STATE";
pub const X11_ATOM_NET_WM_STATE_DEMANDS_ATTENTION: &str = "_NET_WM_STATE_DEMANDS_ATTENTION";
pub const X11_NET_WM_STATE_REMOVE: u32 = 0;
pub const X11_NET_WM_STATE_ADD: u32 = 1;
pub const X11_SOURCE_APPLICATION: u32 = 1;

pub type X11Window = u32;
pub type X11Atom = u32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct X11ClientMessage {
    pub window: X11Window,
    pub message_type: X11Atom,
    pub data: [u32; 5],
}

impl std::fmt::Debug for X11ClientMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("X11ClientMessage { .. }")
    }
}

pub trait X11AttentionApi {
    fn intern_atom(&mut self, name: &str) -> Result<X11Atom, DockTaskbarFailure>;
    fn net_supported(&self) -> Result<Vec<X11Atom>, DockTaskbarFailure>;
    fn is_window_alive(&self, window: X11Window) -> bool;
    fn send_root_client_message(
        &mut self,
        message: X11ClientMessage,
    ) -> Result<(), DockTaskbarFailure>;
}

#[cfg(any(test, feature = "test-support"))]
pub struct X11AttentionAdapter<T> {
    api: T,
    active: Option<X11Window>,
}

#[cfg(any(test, feature = "test-support"))]
impl<T: X11AttentionApi> X11AttentionAdapter<T> {
    pub fn new(api: T) -> Self {
        Self { api, active: None }
    }

    pub fn api(&self) -> &T {
        &self.api
    }

    pub fn api_mut(&mut self) -> &mut T {
        &mut self.api
    }

    pub fn active_window(&self) -> Option<X11Window> {
        self.active
    }

    pub fn request(&mut self, window: X11Window) -> DockTaskbarResult {
        if !self.api.is_window_alive(window) {
            return Unavailable(DockTaskbarUnavailable::NoSurface);
        }
        if self.active.is_some() {
            return Submitted;
        }
        let result = x11_attention(&mut self.api, window, true);
        if result == Submitted {
            self.active = Some(window);
        }
        result
    }

    pub fn cancel(&mut self, window: X11Window) -> DockTaskbarResult {
        if self.active != Some(window) {
            return Submitted;
        }
        let result = if self.api.is_window_alive(window) {
            x11_attention(&mut self.api, window, false)
        } else {
            Submitted
        };
        if result == Submitted {
            self.active = None;
        }
        result
    }

    pub fn on_window_closed(&mut self, window: X11Window) {
        if self.active == Some(window) {
            self.active = None;
        }
    }

    pub fn clear(&mut self) -> DockTaskbarResult {
        self.active.map_or(Submitted, |window| self.cancel(window))
    }
}

pub(in crate::dock_taskbar) fn x11_attention(
    api: &mut impl X11AttentionApi,
    window: X11Window,
    on: bool,
) -> DockTaskbarResult {
    let atoms = (|| {
        Ok((
            api.intern_atom(X11_ATOM_NET_WM_STATE)?,
            api.intern_atom(X11_ATOM_NET_WM_STATE_DEMANDS_ATTENTION)?,
        ))
    })();
    let (state, attention) = match atoms {
        Ok(atoms) => atoms,
        Err(failure) => return Failed(failure),
    };
    if on {
        match api.net_supported() {
            Ok(atoms) if atoms.contains(&state) && atoms.contains(&attention) => {}
            Ok(_) => return Unavailable(UnsupportedMode),
            Err(failure) => return Failed(failure),
        }
    }
    api.send_root_client_message(X11ClientMessage {
        window,
        message_type: state,
        data: [
            if on {
                X11_NET_WM_STATE_ADD
            } else {
                X11_NET_WM_STATE_REMOVE
            },
            attention,
            0,
            X11_SOURCE_APPLICATION,
            0,
        ],
    })
    .into()
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, PartialEq, Eq)]
pub struct LauncherUrgentMessage {
    pub app_uri: String,
    pub urgent: bool,
}

#[cfg(any(test, feature = "test-support"))]
impl std::fmt::Debug for LauncherUrgentMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LauncherUrgentMessage { .. }")
    }
}

#[cfg(any(test, feature = "test-support"))]
impl LauncherUrgentMessage {
    pub fn to_dbus_field(&self) -> (&'static str, LauncherEntryValue) {
        launcher_urgent_field(self.urgent)
    }
}

pub(in crate::dock_taskbar) fn launcher_urgent_field(
    urgent: bool,
) -> (&'static str, LauncherEntryValue) {
    ("urgent", LauncherEntryValue::Bool(urgent))
}

#[cfg(any(test, feature = "test-support"))]
pub fn build_launcher_urgent_message(desktop_id: &str, urgent: bool) -> LauncherUrgentMessage {
    LauncherUrgentMessage {
        app_uri: format!("application://{}", desktop_entry_filename(desktop_id)),
        urgent,
    }
}

#[cfg(any(test, feature = "test-support"))]
pub trait WaylandLauncherBus {
    fn has_launcher_owner(&self) -> bool;
    fn desktop_file_installed(&self, desktop_id: &str) -> bool;
    fn emit_urgent(&mut self, message: &LauncherUrgentMessage) -> Result<(), DockTaskbarFailure>;
}

#[cfg(any(test, feature = "test-support"))]
pub struct WaylandAttentionAdapter<B> {
    desktop_id: String,
    bus: B,
    urgent: bool,
}

#[cfg(any(test, feature = "test-support"))]
impl<B: WaylandLauncherBus> WaylandAttentionAdapter<B> {
    pub fn new(desktop_id: impl Into<String>, bus: B) -> Self {
        Self {
            desktop_id: desktop_id.into(),
            bus,
            urgent: false,
        }
    }

    pub fn bus(&self) -> &B {
        &self.bus
    }

    pub fn bus_mut(&mut self) -> &mut B {
        &mut self.bus
    }

    pub fn is_urgent(&self) -> bool {
        self.urgent
    }

    pub fn request(&mut self) -> DockTaskbarResult {
        if self.urgent {
            Submitted
        } else {
            self.submit(true)
        }
    }

    pub fn cancel(&mut self) -> DockTaskbarResult {
        if self.urgent {
            self.submit(false)
        } else {
            Submitted
        }
    }

    pub fn on_launcher_owner_changed(&mut self, has_owner: bool) {
        if has_owner && self.urgent {
            self.submit(true);
        }
    }

    pub fn clear(&mut self) -> DockTaskbarResult {
        self.cancel()
    }

    fn submit(&mut self, urgent: bool) -> DockTaskbarResult {
        if !self.bus.has_launcher_owner() {
            return Unavailable(NoLauncher);
        }
        if !self.bus.desktop_file_installed(&self.desktop_id) {
            return Unavailable(MissingDesktopFile);
        }
        let result = self
            .bus
            .emit_urgent(&build_launcher_urgent_message(&self.desktop_id, urgent))
            .into();
        if result == Submitted {
            self.urgent = urgent;
        }
        result
    }
}

#[cfg(test)]
mod attention_tests {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    #[derive(Default)]
    struct Launcher {
        online: Cell<bool>,
        updates: RefCell<Vec<(i64, f64, bool)>>,
    }

    impl LinuxLauncherTransport for Rc<Launcher> {
        fn desktop_file_installed(&self, _: &str) -> bool {
            true
        }

        async fn launcher_owner(&mut self) -> Result<Option<String>, DockTaskbarFailure> {
            Ok(self.online.get().then(|| ":1.1".into()))
        }

        async fn emit_update(
            &mut self,
            _: &str,
            _: &LauncherEntryMessage,
        ) -> Result<(), DockTaskbarFailure> {
            panic!("the shared publisher must send the complete snapshot");
        }

        async fn emit_update_with_urgent(
            &mut self,
            _: &str,
            message: &LauncherEntryMessage,
            urgent: bool,
        ) -> Result<(), DockTaskbarFailure> {
            self.updates.borrow_mut().push((
                message.properties.count,
                message.properties.progress,
                urgent,
            ));
            Ok(())
        }

        async fn recipient_alive(&mut self, _: &str) -> Result<bool, DockTaskbarFailure> {
            Ok(self.online.get())
        }

        async fn close(&mut self) -> Result<(), DockTaskbarFailure> {
            Ok(())
        }
    }

    #[test]
    fn urgency_is_published_with_badge_and_progress_and_cleared_before_replay() {
        futures::executor::block_on(async {
            let launcher = Rc::new(Launcher::default());
            launcher.online.set(true);
            let adapter = AsyncLinuxDockAdapter::new("org.riso.test", launcher.clone());
            assert_eq!(adapter.set_badge(7).await, Submitted);
            assert_eq!(adapter.set_urgent(true).await, Submitted);
            assert_eq!(
                adapter.set_progress(TaskbarProgress::Normal(50)).await,
                Submitted
            );
            launcher.online.set(false);
            assert_eq!(adapter.set_urgent(false).await, Submitted);
            launcher.online.set(true);
            assert_eq!(adapter.on_launcher_owner_changed().await, Submitted);
            assert_eq!(adapter.quit_clear_and_close().await, Submitted);
            assert_eq!(
                *launcher.updates.borrow(),
                [
                    (7, 0.0, false),
                    (7, 0.0, true),
                    (7, 0.5, true),
                    (7, 0.5, false),
                    (0, 0.0, false)
                ]
            );
        });
    }
}
