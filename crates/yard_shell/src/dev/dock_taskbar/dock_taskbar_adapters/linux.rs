use super::super::{
    DockTaskbarFailure, DockTaskbarResult, DockTaskbarUnavailable, TaskbarProgress,
};
use DockTaskbarResult::{InvalidProgress, Submitted, Unavailable};
use DockTaskbarUnavailable::{MissingDesktopFile, NoLauncher, ShuttingDown, UnsupportedMode};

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

pub(in crate::dev::dock_taskbar) fn desktop_entry_filename(desktop_id: &str) -> String {
    format!("{desktop_id}.desktop")
}

pub trait LinuxLauncherBus {
    fn has_launcher_owner(&self) -> bool;
    fn desktop_file_installed(&self, desktop_id: &str) -> bool;
    fn emit_update(&mut self, message: &LauncherEntryMessage) -> Result<(), DockTaskbarFailure>;
    fn close(&mut self);
}

#[derive(Clone, Copy, Default)]
pub(in crate::dev::dock_taskbar) struct LauncherState {
    pub count: u32,
    pub progress: TaskbarProgress,
}

impl LauncherState {
    pub fn is_clear(self) -> bool {
        self.count == 0 && self.progress == TaskbarProgress::None
    }

    pub fn message(self, desktop_id: &str) -> Result<LauncherEntryMessage, DockTaskbarUnavailable> {
        build_launcher_entry_message(desktop_id, self.count, self.progress)
    }
}

pub struct LinuxDockAdapter<B> {
    desktop_id: String,
    bus: B,
    state: LauncherState,
    closed: bool,
}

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

/// The transport boundary used by the native backend and its asynchronous tests.
#[doc(hidden)]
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
    fn close(&mut self) -> impl Future<Output = Result<(), DockTaskbarFailure>>;
}

#[doc(hidden)]
pub struct AsyncLinuxDockAdapter<B> {
    stopping: std::cell::Cell<bool>,
    state: futures::lock::Mutex<AsyncState<B>>,
}

struct AsyncState<B> {
    desktop_id: String,
    bus: B,
    last: LauncherState,
    owner: Option<String>,
    may_need_clear: bool,
}

use DockTaskbarFailure::{Clear, Connection};
use DockTaskbarResult::Failed;

impl<B: LinuxLauncherTransport> AsyncLinuxDockAdapter<B> {
    pub fn new(desktop_id: impl Into<String>, bus: B) -> Self {
        Self {
            stopping: std::cell::Cell::new(false),
            state: futures::lock::Mutex::new(AsyncState {
                desktop_id: desktop_id.into(),
                bus,
                last: LauncherState::default(),
                owner: None,
                may_need_clear: false,
            }),
        }
    }

    pub fn start_quit(&self) {
        self.stopping.set(true);
    }

    pub async fn set_badge(&self, count: u32) -> DockTaskbarResult {
        self.write(super::super::Write::Badge(count)).await
    }

    pub async fn set_progress(&self, progress: TaskbarProgress) -> DockTaskbarResult {
        self.write(super::super::Write::Progress(progress)).await
    }

    pub(in crate::dev::dock_taskbar) async fn write(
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
        state.submit(&self.stopping, next, failure, false).await
    }

    pub async fn on_launcher_owner_changed(&self) -> DockTaskbarResult {
        if self.stopping.get() {
            return Unavailable(ShuttingDown);
        }
        let mut state = self.state.lock().await;
        if self.stopping.get() {
            return Unavailable(ShuttingDown);
        }
        if state.last.is_clear() {
            return Submitted;
        }
        let last = state.last;
        state.submit(&self.stopping, last, Connection, true).await
    }

    #[doc(hidden)]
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
        Submitted
    }

    pub async fn quit_clear_and_close(&self) -> DockTaskbarResult {
        self.start_quit();
        let mut state = self.state.lock().await;
        let result = if state.may_need_clear {
            state.clear().await
        } else {
            Submitted
        };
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
        stopping: &std::cell::Cell<bool>,
        next: LauncherState,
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
        if !self.bus.desktop_file_installed(&self.desktop_id) {
            return Unavailable(MissingDesktopFile);
        }
        let mut owner = match self.owner().await {
            Ok(owner) => owner,
            Err(result) => {
                if result == Unavailable(NoLauncher) {
                    self.owner = None;
                }
                return result;
            }
        };
        if replay && self.owner.as_ref() == Some(&owner) {
            return Submitted;
        }

        loop {
            if stopping.get() {
                return Unavailable(ShuttingDown);
            }
            // Even a failed or superseded submission may have reached the launcher.
            self.may_need_clear = true;
            let sent = self.bus.emit_update(&owner, &message).await;
            // The owner query is ordered after the signal on the same bus
            // connection. The reply confirms broker processing and lets us
            // retry a write whose recipient changed during submission.
            match self.owner().await {
                Ok(current) if current != owner => owner = current,
                Ok(_) if sent.is_ok() => {
                    self.last = next;
                    self.owner = Some(owner);
                    self.may_need_clear = !next.is_clear();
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

    async fn clear(&mut self) -> DockTaskbarResult {
        let message = LauncherState::default()
            .message(&self.desktop_id)
            .expect("clear is supported");
        match self.owner().await {
            Ok(owner) => match self.bus.emit_update(&owner, &message).await {
                Ok(()) => Submitted,
                Err(_) => Failed(Clear),
            },
            Err(result) => result,
        }
    }
}
