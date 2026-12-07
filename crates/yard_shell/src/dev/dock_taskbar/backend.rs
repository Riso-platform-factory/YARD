use super::{Diagnostics, DockTaskbarResult, DockTaskbarUnavailable, TaskbarProgress, Write};
use DockTaskbarResult::{Submitted, Unavailable};
use gpui::{App, AsyncApp};
use std::{cell::RefCell, fmt, rc::Rc, time::Duration};

#[cfg(target_os = "linux")]
#[path = "native/linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "native/macos.rs"]
mod platform;
#[cfg(windows)]
use super::dock_taskbar_adapters::windows::native as platform;

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod platform {
    use super::{
        App, AsyncApp, Diagnostics, DockTaskbarResult, DockTaskbarUnavailable, Rc, Submitted,
        Unavailable, Write,
    };

    #[derive(Clone)]
    pub(super) struct System;

    impl System {
        pub(super) const NAME: &str = "unsupported";

        pub(super) fn new(_: &str, _: &mut App, _: std::sync::Arc<Diagnostics>) -> Self {
            Self
        }

        pub(super) async fn write(&self, _: Write, _: &mut AsyncApp) -> DockTaskbarResult {
            Unavailable(DockTaskbarUnavailable::NoSurface)
        }

        pub(super) async fn quit(&self) -> DockTaskbarResult {
            Submitted
        }
    }
}

#[derive(Clone)]
pub struct DockTaskbarBackend(Backend);

#[derive(Clone)]
enum Backend {
    System(String),
    Memory(Rc<RefCell<Memory>>),
}

impl fmt::Debug for DockTaskbarBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("DockTaskbarBackend")
            .field(&self.code())
            .finish()
    }
}

/// Private native details used to exercise the memory backend's log redaction.
#[doc(hidden)]
pub struct DockTaskbarNativeDetails {
    pub window_handle: Option<String>,
    pub desktop_path: Option<String>,
    pub native_error: Option<String>,
    pub dbus_payload: Option<String>,
}

impl fmt::Debug for DockTaskbarNativeDetails {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DockTaskbarNativeDetails { .. }")
    }
}

#[doc(hidden)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DockTaskbarOp {
    SetBadge(u32),
    SetProgress(TaskbarProgress),
    ClearAll,
    CloseConnection,
}

impl fmt::Debug for DockTaskbarOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SetBadge(_) => "SetBadge(..)",
            Self::SetProgress(_) => "SetProgress(..)",
            Self::ClearAll => "ClearAll",
            Self::CloseConnection => "CloseConnection",
        })
    }
}

#[derive(Default)]
pub(super) struct Memory {
    badge: u32,
    progress: TaskbarProgress,
    operations: Vec<DockTaskbarOp>,
    closed: bool,
    delay: Duration,
    next_badge: Option<DockTaskbarResult>,
    next_progress: Option<DockTaskbarResult>,
    badge_unavailable: Option<DockTaskbarUnavailable>,
    progress_unavailable: Option<DockTaskbarUnavailable>,
    _native_details: Option<DockTaskbarNativeDetails>,
}

impl DockTaskbarBackend {
    pub fn system(identifier: &str) -> Self {
        Self(Backend::System(identifier.to_owned()))
    }

    #[doc(hidden)]
    pub fn memory() -> Self {
        Self(Backend::Memory(Rc::default()))
    }

    pub(super) fn code(&self) -> &'static str {
        match self.0 {
            Backend::System(_) => platform::System::NAME,
            Backend::Memory(_) => "memory",
        }
    }

    pub(super) fn connect(&self, cx: &mut App, diagnostics: std::sync::Arc<Diagnostics>) -> Native {
        match &self.0 {
            Backend::System(identifier) => {
                Native::System(platform::System::new(identifier, cx, diagnostics))
            }
            Backend::Memory(state) => Native::Memory(state.clone()),
        }
    }

    fn fixture(&self) -> &RefCell<Memory> {
        match &self.0 {
            Backend::Memory(state) => state,
            Backend::System(_) => panic!("dock taskbar fixture requires a memory backend"),
        }
    }

    #[doc(hidden)]
    pub fn badge(&self) -> u32 {
        self.fixture().borrow().badge
    }

    #[doc(hidden)]
    pub fn progress(&self) -> TaskbarProgress {
        self.fixture().borrow().progress
    }

    #[doc(hidden)]
    pub fn operations(&self) -> Vec<DockTaskbarOp> {
        self.fixture().borrow().operations.clone()
    }

    #[doc(hidden)]
    pub fn clear_operations(&self) {
        self.fixture().borrow_mut().operations.clear();
    }

    #[doc(hidden)]
    pub fn connection_closed(&self) -> bool {
        self.fixture().borrow().closed
    }

    #[doc(hidden)]
    pub fn set_delay(&self, delay: Duration) {
        self.fixture().borrow_mut().delay = delay;
    }

    #[doc(hidden)]
    pub fn fail_next_badge(&self, result: DockTaskbarResult) {
        self.fixture().borrow_mut().next_badge = Some(result);
    }

    #[doc(hidden)]
    pub fn fail_next_progress(&self, result: DockTaskbarResult) {
        self.fixture().borrow_mut().next_progress = Some(result);
    }

    #[doc(hidden)]
    pub fn set_badge_unavailable(&self, reason: Option<DockTaskbarUnavailable>) {
        self.fixture().borrow_mut().badge_unavailable = reason;
    }

    #[doc(hidden)]
    pub fn set_progress_unavailable(&self, reason: Option<DockTaskbarUnavailable>) {
        self.fixture().borrow_mut().progress_unavailable = reason;
    }

    #[doc(hidden)]
    pub fn set_native_details(&self, details: DockTaskbarNativeDetails) {
        self.fixture().borrow_mut()._native_details = Some(details);
    }
}

#[derive(Clone)]
pub(super) enum Native {
    Memory(Rc<RefCell<Memory>>),
    System(platform::System),
}

impl Native {
    pub(super) fn drains_writes_on_quit(&self) -> bool {
        cfg!(target_os = "linux") && matches!(self, Self::System(_))
    }

    pub(super) fn start_quit(&self, _span: &tracing::Span) {
        #[cfg(target_os = "linux")]
        if let Self::System(system) = self {
            system.start_quit();
        }
        #[cfg(target_os = "macos")]
        if let Self::System(system) = self {
            system.stop_animation();
        }
        #[cfg(windows)]
        if let Self::System(system) = self {
            system.start_quit(_span.clone());
        }
    }

    pub(super) async fn write(&self, write: Write, cx: &mut AsyncApp) -> DockTaskbarResult {
        match self {
            Self::System(system) => system.write(write, cx).await,
            Self::Memory(state) => {
                let delay = state.borrow().delay;
                if !delay.is_zero() {
                    cx.background_executor().timer(delay).await;
                }
                state.borrow_mut().write(write)
            }
        }
    }

    pub(super) async fn quit(&self) -> DockTaskbarResult {
        match self {
            Self::System(system) => system.quit().await,
            Self::Memory(state) => {
                let mut state = state.borrow_mut();
                state.operations.push(DockTaskbarOp::ClearAll);
                state.badge = 0;
                state.progress = TaskbarProgress::None;
                state.operations.push(DockTaskbarOp::CloseConnection);
                state.closed = true;
                Submitted
            }
        }
    }
}

impl Memory {
    fn write(&mut self, write: Write) -> DockTaskbarResult {
        if self.closed {
            return Unavailable(DockTaskbarUnavailable::ShuttingDown);
        }
        match write {
            Write::Badge(count) => {
                self.operations.push(DockTaskbarOp::SetBadge(count));
                let result = self
                    .next_badge
                    .take()
                    .or(self.badge_unavailable.map(Unavailable))
                    .unwrap_or(Submitted);
                if result == Submitted {
                    self.badge = count;
                }
                result
            }
            Write::Progress(progress) => {
                self.operations.push(DockTaskbarOp::SetProgress(progress));
                let result = self
                    .next_progress
                    .take()
                    .or(self.progress_unavailable.map(Unavailable))
                    .unwrap_or(Submitted);
                if result == Submitted {
                    self.progress = progress;
                }
                result
            }
        }
    }
}
