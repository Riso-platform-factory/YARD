use super::keep_awake::{Completion, Failure};
use super::*;
use futures::FutureExt as _;
use gpui::SharedString;
use tracing::Instrument as _;

#[cfg(any(test, feature = "test-support"))]
mod memory;
#[cfg(any(test, feature = "test-support"))]
pub use memory::NativeDetails;

#[derive(Clone)]
pub struct SystemEventsBackend(Backend);

impl std::fmt::Debug for SystemEventsBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SystemEventsBackend")
            .field("backend", &self.name())
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
enum Backend {
    System,
    #[cfg(any(test, feature = "test-support"))]
    Memory(std::sync::Arc<std::sync::Mutex<memory::Memory>>),
    #[cfg(any(test, feature = "test-support"))]
    Scripted(ScriptedDriver),
    #[cfg(all(target_os = "linux", any(test, feature = "test-support")))]
    LinuxBus(String),
}

impl SystemEventsBackend {
    pub fn system() -> Self {
        Self(Backend::System)
    }

    #[cfg(all(target_os = "linux", any(test, feature = "test-support")))]
    #[doc(hidden)]
    pub fn linux_bus_for_tests(address: &str) -> Self {
        Self(Backend::LinuxBus(address.to_owned()))
    }

    #[cfg(all(target_os = "linux", any(test, feature = "test-support")))]
    pub(super) fn linux_address(&self) -> Option<&str> {
        match &self.0 {
            Backend::LinuxBus(address) => Some(address),
            _ => None,
        }
    }

    pub(super) fn name(&self) -> &'static str {
        match self.0 {
            Backend::System => "system",
            #[cfg(any(test, feature = "test-support"))]
            Backend::Memory(_) => "memory",
            #[cfg(any(test, feature = "test-support"))]
            Backend::Scripted(_) => "scripted",
            #[cfg(all(target_os = "linux", any(test, feature = "test-support")))]
            Backend::LinuxBus(_) => "linux-bus",
        }
    }

    pub(super) fn request_keep_awake(
        &self,
        reason: SharedString,
        completion: Completion,
        span: &Span,
        cx: &App,
    ) {
        match self.0 {
            Backend::System if !cx.is_test() => {
                // GPUI requires the app thread to start the request and runs the Linux portal
                // acquisition on its background executor. Keep awaiting it after cancellation
                // so a late guard goes through the same release path.
                let mut task = cx.prevent_idle_sleep(&reason);
                if let Some(result) = (&mut task).now_or_never() {
                    completion.finish(result.map_err(|_| Failure::Unavailable));
                    return;
                }
                cx.background_executor()
                    .spawn(
                        async move {
                            completion.finish(task.await.map_err(|_| Failure::Unavailable));
                        }
                        .instrument(span.clone()),
                    )
                    .detach();
            }
            #[cfg(any(test, feature = "test-support"))]
            Backend::Memory(_) if cx.is_test() => {
                if let Some(memory) = self.keep_awake_fake() {
                    memory.request(reason, completion);
                }
            }
            _ => completion.finish(Err(Failure::Unavailable)),
        }
    }
}
