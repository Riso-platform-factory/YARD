use super::super::TaskbarProgress;
use super::{Backend, DockTaskbarBackend, DockTaskbarResult, DockTaskbarUnavailable, Scope, Write};
use DockTaskbarResult::{Submitted, Unavailable};
use gpui::BackgroundExecutor;
use std::{cell::RefCell, fmt, rc::Rc, time::Duration};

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
    RequestAttention,
    CancelAttention,
    ClearAll,
    CloseConnection,
}

impl fmt::Debug for DockTaskbarOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SetBadge(_) => "SetBadge(..)",
            Self::SetProgress(_) => "SetProgress(..)",
            Self::RequestAttention => "RequestAttention",
            Self::CancelAttention => "CancelAttention",
            Self::ClearAll => "ClearAll",
            Self::CloseConnection => "CloseConnection",
        })
    }
}

#[derive(Default)]
pub(in super::super) struct Memory {
    badge: u32,
    progress: TaskbarProgress,
    operations: Vec<DockTaskbarOp>,
    closed: bool,
    delay: Duration,
    next_badge: Option<DockTaskbarResult>,
    next_progress: Option<DockTaskbarResult>,
    attention: bool,
    application_attention: bool,
    next_attention: Option<DockTaskbarResult>,
    next_attention_cancel: Option<DockTaskbarResult>,
    attention_unavailable: Option<DockTaskbarUnavailable>,
    badge_unavailable: Option<DockTaskbarUnavailable>,
    progress_unavailable: Option<DockTaskbarUnavailable>,
    _native_details: Option<DockTaskbarNativeDetails>,
}

impl DockTaskbarBackend {
    #[doc(hidden)]
    pub fn memory() -> Self {
        Self(Backend::Memory(Rc::default()))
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
    pub fn set_attention_app_wide(&self, app_wide: bool) {
        self.fixture().borrow_mut().application_attention = app_wide;
    }

    #[doc(hidden)]
    pub fn attention_active(&self) -> bool {
        self.fixture().borrow().attention
    }

    #[doc(hidden)]
    pub fn fail_next_attention(&self, result: DockTaskbarResult) {
        self.fixture().borrow_mut().next_attention = Some(result);
    }

    #[doc(hidden)]
    pub fn fail_next_attention_cancel(&self, result: DockTaskbarResult) {
        self.fixture().borrow_mut().next_attention_cancel = Some(result);
    }

    #[doc(hidden)]
    pub fn set_attention_unavailable(&self, reason: Option<DockTaskbarUnavailable>) {
        self.fixture().borrow_mut().attention_unavailable = reason;
    }

    #[doc(hidden)]
    pub fn set_native_details(&self, details: DockTaskbarNativeDetails) {
        self.fixture().borrow_mut()._native_details = Some(details);
    }
}

impl Memory {
    pub(super) async fn wait_for_delay(state: &RefCell<Self>, executor: BackgroundExecutor) {
        let delay = state.borrow().delay;
        if !delay.is_zero() {
            executor.timer(delay).await;
        }
    }

    pub(super) fn attention_scope(&self) -> Scope {
        if self.application_attention {
            Scope::Application
        } else {
            Scope::Window
        }
    }

    pub(super) fn attention(&mut self, on: bool) -> DockTaskbarResult {
        if self.closed {
            return Unavailable(DockTaskbarUnavailable::ShuttingDown);
        }
        let result = if on {
            self.operations.push(DockTaskbarOp::RequestAttention);
            self.next_attention
                .take()
                .or(self.attention_unavailable.map(Unavailable))
        } else {
            self.operations.push(DockTaskbarOp::CancelAttention);
            self.next_attention_cancel.take()
        }
        .unwrap_or(Submitted);
        if result == Submitted {
            self.attention = on;
        }
        result
    }

    pub(super) fn write(&mut self, write: Write) -> DockTaskbarResult {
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

    pub(super) fn quit(&mut self) -> DockTaskbarResult {
        self.operations.push(DockTaskbarOp::ClearAll);
        self.badge = 0;
        self.progress = TaskbarProgress::None;
        self.attention = false;
        self.operations.push(DockTaskbarOp::CloseConnection);
        self.closed = true;
        Submitted
    }
}
