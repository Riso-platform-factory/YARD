use super::{
    GlobalShortcutChord, GlobalShortcutError, GlobalShortcutUnavailable,
    logging::{Cause, Diagnostics},
    system::{System, SystemConfig},
};
use futures::channel::{mpsc, oneshot};
#[cfg(any(test, feature = "test-support"))]
use std::sync::Weak;
use std::{
    fmt, mem,
    sync::{Arc, Mutex, PoisonError},
};
use tracing::{Dispatch, Span, dispatcher};

#[cfg(any(test, feature = "test-support"))]
mod memory;
#[cfg(any(test, feature = "test-support"))]
pub use memory::{
    GlobalShortcutNativeDetails, GlobalShortcutNativeEvent, GlobalShortcutOp,
    PendingGlobalShortcutUnregister,
};

pub(super) type NativeResult = Result<(), GlobalShortcutError>;

pub(super) const MAX_NATIVE_ID: u64 = 0xbfff;

#[derive(Clone)]
pub struct GlobalShortcutBackend(Implementation);

#[derive(Clone)]
enum Implementation {
    #[cfg(any(test, feature = "test-support"))]
    Memory(Arc<Mutex<memory::Memory>>),
    System(SystemConfig),
}

pub(super) struct ConnectedBackend {
    pub(super) handle: GlobalShortcutBackend,
    system: Option<System>,
}

impl fmt::Debug for GlobalShortcutBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("GlobalShortcutBackend")
            .field(&self.code())
            .finish()
    }
}

impl GlobalShortcutBackend {
    #[cfg(all(target_os = "linux", any(test, feature = "test-support")))]
    #[doc(hidden)]
    pub fn portal_for_tests(address: &str, deadline: std::time::Duration) -> Self {
        Self(Implementation::System(SystemConfig::Portal {
            address: Some(address.into()),
            app_id: None,
            deadline,
        }))
    }

    /// Selects the system backend with the host identity used for portal permissions.
    pub fn system_for_product(_product: yard_product::Product) -> Self {
        let config = SystemConfig::new();
        #[cfg(target_os = "linux")]
        let config = match config {
            SystemConfig::Portal {
                address, deadline, ..
            } => SystemConfig::Portal {
                address,
                deadline,
                app_id: Some(_product.identifier.to_owned()),
            },
            other => other,
        };
        Self(Implementation::System(config))
    }

    pub fn system() -> Self {
        Self(Implementation::System(SystemConfig::new()))
    }

    #[cfg(all(target_os = "linux", any(test, feature = "test-support")))]
    #[doc(hidden)]
    pub fn x11_for_tests(display: &str) -> Self {
        Self(Implementation::System(SystemConfig::X11 {
            display: display.into(),
            stats: Some(Arc::default()),
        }))
    }

    #[cfg(all(target_os = "linux", any(test, feature = "test-support")))]
    fn x11_stats(&self) -> &super::system::X11Stats {
        let Implementation::System(SystemConfig::X11 {
            stats: Some(stats), ..
        }) = &self.0
        else {
            panic!("the X11 worker fixture requires a test backend");
        };
        stats
    }

    #[cfg(all(target_os = "linux", any(test, feature = "test-support")))]
    #[doc(hidden)]
    pub fn x11_worker_running(&self) -> bool {
        self.x11_stats()
            .running
            .load(std::sync::atomic::Ordering::Acquire)
    }

    #[cfg(all(target_os = "linux", any(test, feature = "test-support")))]
    #[doc(hidden)]
    pub fn x11_worker_wakeups(&self) -> u64 {
        self.x11_stats()
            .wakeups
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    #[cfg(all(target_os = "linux", any(test, feature = "test-support")))]
    #[doc(hidden)]
    pub fn x11_next_native_id(&self) -> u64 {
        self.x11_stats()
            .next_id
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(super) fn code(&self) -> &'static str {
        match &self.0 {
            #[cfg(any(test, feature = "test-support"))]
            Implementation::Memory(_) => "memory",
            Implementation::System(system) => system.code(),
        }
    }

    pub(super) fn connect(
        self,
        cx: &gpui::App,
    ) -> Result<(ConnectedBackend, mpsc::UnboundedReceiver<u64>), GlobalShortcutError> {
        let (events, receiver) = mpsc::unbounded();
        let system = match &self.0 {
            #[cfg(any(test, feature = "test-support"))]
            Implementation::Memory(memory) => {
                memory.lock().unwrap().connect(events)?;
                None
            }
            Implementation::System(config) => Some(System::new(config, events, cx)),
        };
        Ok((
            ConnectedBackend {
                handle: self,
                system,
            },
            receiver,
        ))
    }
}

impl ConnectedBackend {
    pub(super) fn code(&self) -> &'static str {
        self.handle.code()
    }

    pub(super) fn register(
        &self,
        chord: GlobalShortcutChord,
        extension: &str,
        shortcut_id: &str,
        description: String,
        span: &Span,
        diagnostics: Arc<Diagnostics>,
    ) -> Result<(Arc<NativeRegistration>, oneshot::Receiver<NativeResult>), GlobalShortcutError>
    {
        if let Some(system) = &self.system {
            let (native, pending, receiver) = NativeRegistration::start(
                system.next_id()?,
                chord,
                extension,
                span,
                diagnostics,
                #[cfg(any(test, feature = "test-support"))]
                None,
            );
            *native.portal_metadata.lock().unwrap() =
                Some((format!("{extension}.{shortcut_id}"), description));
            system.register(pending);
            return Ok((native, receiver));
        }
        #[cfg(any(test, feature = "test-support"))]
        {
            self.register_memory(chord, extension, span, diagnostics)
        }
        #[cfg(not(any(test, feature = "test-support")))]
        unreachable!("the system connection owns its adapter");
    }

    pub(super) fn validate(&self, chord: &GlobalShortcutChord) -> NativeResult {
        #[cfg(any(test, feature = "test-support"))]
        if self.validate_memory(chord)? {
            return Ok(());
        }
        self.system
            .as_ref()
            .map_or(Ok(()), |system| system.validate(chord))
    }

    pub(super) fn unavailable(&self) -> Option<GlobalShortcutError> {
        self.system.as_ref().and_then(System::unavailable)
    }

    pub(super) fn release(
        &self,
        registration: &Arc<NativeRegistration>,
        cause: Cause,
    ) -> Option<oneshot::Receiver<NativeResult>> {
        if let Some(system) = &self.system {
            return registration.retire(cause).then(|| {
                system.release(
                    registration.clone(),
                    registration.release_info.for_current_dispatch(),
                    cause,
                )
            });
        }
        #[cfg(any(test, feature = "test-support"))]
        {
            self.release_memory(registration, cause)
        }
        #[cfg(not(any(test, feature = "test-support")))]
        unreachable!("the system connection owns its adapter");
    }

    pub(super) fn stop(&self, cause: Cause) -> Option<super::system::Shutdown> {
        if let Some(system) = &self.system {
            return system.stop(cause);
        }
        #[cfg(any(test, feature = "test-support"))]
        self.stop_memory(cause);
        None
    }
}

#[derive(Clone)]
pub(super) struct ReleaseInfo {
    extension: String,
    diagnostics: Arc<Diagnostics>,
    dispatch: Dispatch,
}

impl ReleaseInfo {
    fn for_current_dispatch(&self) -> Self {
        Self {
            dispatch: dispatcher::get_default(Clone::clone),
            ..self.clone()
        }
    }

    pub(super) fn in_scope<T>(&self, work: impl FnOnce() -> T) -> T {
        dispatcher::with_default(&self.dispatch, work)
    }

    #[cfg(target_os = "linux")]
    pub(super) async fn release_async(
        &self,
        backend: &'static str,
        cause: Cause,
        work: impl std::future::Future<Output = NativeResult>,
    ) -> NativeResult {
        use tracing::{Instrument as _, instrument::WithSubscriber as _};
        let span = self.in_scope(|| cause.span(&self.extension, backend));
        async {
            let result = work.await;
            if result.is_err() {
                self.diagnostics.unregister_failed();
            }
            tracing::debug!(
                result = if result.is_ok() {
                    "unregistered"
                } else {
                    "failed"
                },
                "global shortcut release finished"
            );
            result
        }
        .instrument(span)
        .with_subscriber(self.dispatch.clone())
        .await
    }

    pub(super) fn release_with(
        &self,
        backend: &'static str,
        cause: Cause,
        retry_on_failure: bool,
        mut unregister: impl FnMut() -> NativeResult,
    ) -> (NativeResult, bool) {
        let _group = cause.span(&self.extension, backend).entered();
        let result = unregister();
        let mut retry = false;
        if result.is_err() {
            self.diagnostics.unregister_failed();
        }
        // The backend can retry even if quit has already stopped the UI task.
        // Keep the original failure for close() and the operation's terminal log.
        if result.is_err() && retry_on_failure {
            if unregister().is_err() {
                self.diagnostics.unregister_failed();
                retry = true;
            } else {
                tracing::debug!("global shortcut released on retry");
            }
        }
        let status = if result.is_ok() {
            "unregistered"
        } else {
            "failed"
        };
        tracing::debug!(result = status, "global shortcut release finished");
        (result, retry)
    }
}

pub(super) struct NativeRegistration {
    pub(super) id: u64,
    pub(super) chord: GlobalShortcutChord,
    #[cfg(any(test, feature = "test-support"))]
    memory: Option<Weak<Mutex<memory::Memory>>>,
    pub(super) release_info: ReleaseInfo,
    phase: Mutex<Phase>,
    pub(super) assigned_trigger: Mutex<Option<gpui::SharedString>>,
    pub(super) portal_metadata: Mutex<Option<(String, String)>>,
}

enum Phase {
    Pending {
        sender: oneshot::Sender<NativeResult>,
        span: Span,
    },
    Granted,
    Finished,
    // A native reply can still arrive after the UI has removed the request.
    Retired(Cause),
    RetiredGrant,
}

impl NativeRegistration {
    fn start(
        id: u64,
        chord: GlobalShortcutChord,
        extension: &str,
        span: &Span,
        diagnostics: Arc<Diagnostics>,
        #[cfg(any(test, feature = "test-support"))] memory: Option<Weak<Mutex<memory::Memory>>>,
    ) -> (
        Arc<Self>,
        PendingGlobalShortcutRegister,
        oneshot::Receiver<NativeResult>,
    ) {
        let (sender, receiver) = oneshot::channel();
        let registration = Arc::new(Self {
            id,
            chord,
            #[cfg(any(test, feature = "test-support"))]
            memory,
            assigned_trigger: Mutex::default(),
            portal_metadata: Mutex::default(),
            release_info: ReleaseInfo {
                extension: extension.to_owned(),
                diagnostics,
                dispatch: dispatcher::get_default(Clone::clone),
            },
            phase: Mutex::new(Phase::Pending {
                sender,
                span: span.clone(),
            }),
        });
        (
            registration.clone(),
            PendingGlobalShortcutRegister(Some(registration), span.clone()),
            receiver,
        )
    }

    pub(super) fn holds_slot(&self) -> bool {
        matches!(
            *self.phase.lock().unwrap_or_else(PoisonError::into_inner),
            Phase::Pending { .. } | Phase::Granted
        )
    }

    pub(super) fn retire(&self, cause: Cause) -> bool {
        let mut phase = self.phase.lock().unwrap_or_else(PoisonError::into_inner);
        match mem::replace(&mut *phase, Phase::Finished) {
            Phase::Pending { sender, span } => {
                *phase = Phase::Retired(cause);
                let error =
                    GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::ShuttingDown);
                span.in_scope(|| match cause {
                    Cause::Quit => self.release_info.diagnostics.registered(Err(error)),
                    _ => tracing::debug!(
                        result = "cancelled",
                        "global shortcut registration cancelled"
                    ),
                });
                // Fails only when the caller stopped waiting.
                sender.send(Err(error)).ok();
                true
            }
            Phase::Granted => {
                *phase = Phase::RetiredGrant;
                true
            }
            previous @ (Phase::Finished | Phase::Retired(_) | Phase::RetiredGrant) => {
                *phase = previous;
                false
            }
        }
    }

    pub(super) fn take_retired_grant(&self) -> bool {
        let mut phase = self.phase.lock().unwrap_or_else(PoisonError::into_inner);
        if matches!(*phase, Phase::RetiredGrant) {
            *phase = Phase::Finished;
            return true;
        }
        false
    }

    fn complete(&self, result: NativeResult) {
        #[cfg(any(test, feature = "test-support"))]
        let memory = match &self.memory {
            Some(memory) => {
                let Some(memory) = memory.upgrade() else {
                    return;
                };
                Some(memory)
            }
            None => None,
        };
        let mut phase = self.phase.lock().unwrap_or_else(PoisonError::into_inner);
        match mem::replace(&mut *phase, Phase::Finished) {
            Phase::Pending { sender, span } => {
                let result = span.in_scope(|| {
                    #[cfg(any(test, feature = "test-support"))]
                    let result = match &memory {
                        Some(memory) => {
                            let mut memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
                            result.and_then(|()| memory.grant(self.id, &self.chord))
                        }
                        None => result,
                    };
                    self.release_info.diagnostics.registered(result);
                    result
                });
                if result.is_ok() {
                    *phase = Phase::Granted;
                }
                // Fails only when the caller stopped waiting.
                sender.send(result).ok();
            }
            Phase::Retired(_cause) => {
                // No fresh registration can observe this transient grant.
                #[cfg(any(test, feature = "test-support"))]
                if let Some(memory) = memory {
                    let mut memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
                    if result
                        .and_then(|()| memory.grant(self.id, &self.chord))
                        .is_ok()
                    {
                        // release_with already logged any failure.
                        self.release_info.release(&mut memory, self.id, _cause).ok();
                        if memory.stopped {
                            memory.drain_releases(_cause);
                        }
                    }
                } else if result.is_ok() {
                    // Its already-queued retirement will release the grant in FIFO order.
                    *phase = Phase::RetiredGrant;
                }
                #[cfg(not(any(test, feature = "test-support")))]
                if result.is_ok() {
                    // Its already-queued retirement will release the grant in FIFO order.
                    *phase = Phase::RetiredGrant;
                }
            }
            Phase::Finished | Phase::Granted | Phase::RetiredGrant => {
                unreachable!("native registration completed twice");
            }
        }
    }
}

#[doc(hidden)]
pub struct PendingGlobalShortcutRegister(Option<Arc<NativeRegistration>>, Span);

impl PendingGlobalShortcutRegister {
    #[cfg(target_os = "linux")]
    pub(super) fn native(&self) -> Arc<NativeRegistration> {
        self.0.as_ref().unwrap().clone()
    }

    pub(super) fn id(&self) -> u64 {
        self.0.as_ref().unwrap().id
    }

    pub(super) fn in_scope<T>(&self, work: impl FnOnce() -> T) -> T {
        self.0
            .as_ref()
            .unwrap()
            .release_info
            .in_scope(|| self.1.in_scope(work))
    }

    pub(super) fn finish(mut self, result: NativeResult) {
        let registration = self.0.take().unwrap();
        registration
            .release_info
            .in_scope(|| registration.complete(result));
    }

    pub fn chord(&self) -> &GlobalShortcutChord {
        &self.0.as_ref().unwrap().chord
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn confirm(mut self) -> u64 {
        let registration = self.0.take().unwrap();
        registration.complete(Ok(()));
        registration.id
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn conflict(mut self) {
        self.0
            .take()
            .unwrap()
            .complete(Err(GlobalShortcutError::Conflict));
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn fail(mut self) {
        self.0
            .take()
            .unwrap()
            .complete(Err(GlobalShortcutError::Failed));
    }
}

impl Drop for PendingGlobalShortcutRegister {
    fn drop(&mut self) {
        if let Some(registration) = self.0.take() {
            registration.complete(Err(GlobalShortcutError::Failed));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    fn poison<T>(mutex: &Mutex<T>) {
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                let _guard = mutex.lock().unwrap();
                panic!("poison cleanup state");
            }))
            .is_err()
        );
        assert!(mutex.is_poisoned());
    }

    #[test]
    fn retirement_recovers_poisoned_phase() {
        let (native, pending, _) = NativeRegistration::start(
            0,
            "ctrl-a".parse().unwrap(),
            "test",
            &Span::none(),
            Arc::default(),
            None,
        );
        pending.confirm();
        poison(&native.phase);
        assert!(native.holds_slot());
        assert!(native.retire(Cause::Quit));
        assert!(!native.holds_slot());
        assert!(native.take_retired_grant());
        assert!(!native.take_retired_grant());
    }

    #[test]
    fn pending_registration_drop_recovers_poisoned_locks_during_unwind() {
        let memory = Arc::new(Mutex::new(memory::Memory::default()));
        let (native, pending, _) = NativeRegistration::start(
            0,
            "ctrl-a".parse().unwrap(),
            "test",
            &Span::none(),
            Arc::default(),
            Some(Arc::downgrade(&memory)),
        );
        poison(&native.phase);
        poison(&memory);
        assert!(
            catch_unwind(AssertUnwindSafe(move || {
                let _pending = pending;
                panic!("unwind through pending registration");
            }))
            .is_err()
        );
        assert!(!native.holds_slot());
    }
}
