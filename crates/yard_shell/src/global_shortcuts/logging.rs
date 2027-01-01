use super::GlobalShortcutError;
use std::sync::atomic::{AtomicBool, Ordering};
use tracing::Span;

#[derive(Default)]
pub(super) struct Diagnostics {
    register_warned: AtomicBool,
    unregister_warned: AtomicBool,
}

impl Diagnostics {
    pub(super) fn registered(&self, result: Result<(), GlobalShortcutError>) {
        let result = match result {
            Ok(()) => "registered",
            Err(GlobalShortcutError::Failed) => {
                warn(&self.register_warned, "register");
                "failed"
            }
            Err(error) => {
                tracing::info!(
                    reason = error.reason(),
                    "global shortcut registration refused"
                );
                match error {
                    GlobalShortcutError::Unavailable(_) => "unavailable",
                    _ => error.reason(),
                }
            }
        };
        tracing::debug!(result, "global shortcut registration finished");
    }

    pub(super) fn unregister_failed(&self) {
        warn(&self.unregister_warned, "unregister");
    }
}

fn warn(warned: &AtomicBool, operation: &'static str) {
    tracing::warn!(operation, "global shortcut native operation failed");
    if !warned.swap(true, Ordering::Relaxed) {
        log::warn!("global shortcut native {operation} failed");
    }
}

pub(super) fn register_span(extension: &str, backend: &'static str) -> Span {
    tracing::info_span!("global-shortcut-register", extension, backend)
}

#[derive(Clone, Copy)]
pub(super) enum Cause {
    #[cfg(target_os = "linux")]
    Revoked,
    #[cfg(target_os = "linux")]
    Setup,
    Drop,
    Close,
    Quit,
}

impl Cause {
    pub(super) fn span(self, extension: &str, backend: &'static str) -> Span {
        let cause = match self {
            #[cfg(target_os = "linux")]
            Self::Revoked => "revoked",
            #[cfg(target_os = "linux")]
            Self::Setup => "setup",
            Self::Drop => "drop",
            Self::Close => "close",
            Self::Quit => "quit",
        };
        tracing::info_span!("global-shortcut-unregister", extension, backend, cause)
    }
}

#[cfg(any(windows, test, feature = "test-support"))]
pub(super) fn owner_teardown_failed() {
    tracing::warn!("global shortcut owner window could not be destroyed");
    log::warn!("global shortcut owner window could not be destroyed");
}
