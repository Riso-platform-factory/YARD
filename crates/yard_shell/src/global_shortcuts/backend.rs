use super::{
    GlobalShortcutChord, GlobalShortcutError, GlobalShortcutUnavailable,
    logging::{Cause, Diagnostics},
    system::{System, SystemConfig},
};
use futures::channel::{mpsc, oneshot};
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    fmt, mem,
    sync::{Arc, Mutex, PoisonError, Weak},
};
use tracing::{Dispatch, Span, dispatcher};

pub(super) type NativeResult = Result<(), GlobalShortcutError>;

pub(super) const MAX_NATIVE_ID: u64 = 0xbfff;

#[derive(Clone)]
pub struct GlobalShortcutBackend(Implementation);

#[derive(Clone)]
enum Implementation {
    Memory(Arc<Mutex<Memory>>),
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

#[doc(hidden)]
#[derive(Clone, PartialEq, Eq)]
pub enum GlobalShortcutOp {
    Register {
        native_id: u64,
        chord: GlobalShortcutChord,
    },
    Unregister {
        native_id: u64,
        chord: GlobalShortcutChord,
    },
}

impl fmt::Debug for GlobalShortcutOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Register { .. } => "Register { .. }",
            Self::Unregister { .. } => "Unregister { .. }",
        })
    }
}

#[doc(hidden)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GlobalShortcutNativeEvent {
    Press,
    Repeat,
    Release,
}

#[doc(hidden)]
pub struct GlobalShortcutNativeDetails {
    pub label: Option<String>,
    pub native_error: Option<String>,
    pub window_title: Option<String>,
    pub focused_app: Option<String>,
}

impl fmt::Debug for GlobalShortcutNativeDetails {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GlobalShortcutNativeDetails { .. }")
    }
}

#[derive(Default)]
struct Memory {
    next_id: u64,
    active: BTreeMap<u64, GlobalShortcutChord>,
    failed_releases: BTreeMap<u64, ReleaseInfo>,
    pending: VecDeque<PendingGlobalShortcutRegister>,
    pending_unregister: VecDeque<PendingGlobalShortcutUnregister>,
    reserved: HashSet<GlobalShortcutChord>,
    operations: Vec<GlobalShortcutOp>,
    unavailable: Option<GlobalShortcutUnavailable>,
    manual_register: bool,
    manual_unregister: bool,
    refuse_platform_modifier: bool,
    fail_teardown: bool,
    teardown_warned: bool,
    stopped: bool,
    fail_register: bool,
    fail_unregister: usize,
    events: Option<mpsc::UnboundedSender<u64>>,
    _native_details: Option<GlobalShortcutNativeDetails>,
}

impl GlobalShortcutBackend {
    #[cfg(target_os = "linux")]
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

    #[cfg(target_os = "linux")]
    #[doc(hidden)]
    pub fn x11_for_tests(display: &str) -> Self {
        Self(Implementation::System(SystemConfig::X11 {
            display: display.into(),
            stats: Some(Arc::default()),
        }))
    }

    #[cfg(target_os = "linux")]
    fn x11_stats(&self) -> &super::system::X11Stats {
        let Implementation::System(SystemConfig::X11 {
            stats: Some(stats), ..
        }) = &self.0
        else {
            panic!("the X11 worker fixture requires a test backend");
        };
        stats
    }

    #[cfg(target_os = "linux")]
    #[doc(hidden)]
    pub fn x11_worker_running(&self) -> bool {
        self.x11_stats()
            .running
            .load(std::sync::atomic::Ordering::Acquire)
    }

    #[cfg(target_os = "linux")]
    #[doc(hidden)]
    pub fn x11_worker_wakeups(&self) -> u64 {
        self.x11_stats()
            .wakeups
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    #[cfg(target_os = "linux")]
    #[doc(hidden)]
    pub fn x11_next_native_id(&self) -> u64 {
        self.x11_stats()
            .next_id
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    #[doc(hidden)]
    pub fn memory() -> Self {
        Self(Implementation::Memory(Arc::default()))
    }

    pub(super) fn code(&self) -> &'static str {
        match &self.0 {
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
            Implementation::Memory(memory) => {
                let mut memory = memory.lock().unwrap();
                if memory
                    .events
                    .as_ref()
                    .is_some_and(|events| !events.is_closed())
                {
                    return Err(GlobalShortcutError::Unavailable(
                        GlobalShortcutUnavailable::NoService,
                    ));
                }
                memory.stopped = false;
                memory.teardown_warned = false;
                memory.events = Some(events);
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
                None,
            );
            *native.portal_metadata.lock().unwrap() =
                Some((format!("{extension}.{shortcut_id}"), description));
            system.register(pending);
            return Ok((native, receiver));
        }
        let Implementation::Memory(memory) = &self.handle.0 else {
            unreachable!("the system connection owns its adapter");
        };
        let mut state = memory.lock().unwrap();
        let native_id = state.next_id;
        if native_id > MAX_NATIVE_ID {
            return Err(GlobalShortcutError::Failed);
        }
        // Retired IDs are never reused, so stale native messages cannot hit a later binding.
        state.next_id += 1;
        let (registration, pending, receiver) = NativeRegistration::start(
            native_id,
            chord,
            extension,
            span,
            diagnostics,
            Some(Arc::downgrade(memory)),
        );
        if state.manual_register {
            state.pending.push_back(pending);
        } else {
            drop(state);
            pending.confirm();
        }
        Ok((registration, receiver))
    }

    pub(super) fn validate(&self, chord: &GlobalShortcutChord) -> NativeResult {
        match &self.handle.0 {
            Implementation::Memory(memory) if memory.lock().unwrap().refuse_platform_modifier => {
                super::global_shortcuts_adapters::map_global_hotkey_chord(
                    chord,
                    gpui::OperatingSystem::Windows,
                )?;
                Ok(())
            }
            _ => self
                .system
                .as_ref()
                .map_or(Ok(()), |system| system.validate(chord)),
        }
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
        if !registration.retire(cause) || !registration.take_retired_grant() {
            return None;
        }
        let (reply, response) = oneshot::channel();
        let Implementation::Memory(memory) = &self.handle.0 else {
            unreachable!("the system connection owns its adapter");
        };
        let mut state = memory.lock().unwrap_or_else(PoisonError::into_inner);
        if state.manual_unregister {
            state
                .pending_unregister
                .push_back(PendingGlobalShortcutUnregister(Some(ManualRelease {
                    memory: Arc::downgrade(memory),
                    id: registration.id,
                    chord: registration.chord.clone(),
                    info: registration.release_info.clone(),
                    cause,
                    reply,
                })));
        } else {
            let result = registration
                .release_info
                .release(&mut state, registration.id, cause);
            let _ = reply.send(result);
        }
        Some(response)
    }

    pub(super) fn stop(&self, cause: Cause) -> Option<super::system::Shutdown> {
        if let Some(system) = &self.system {
            return system.stop(cause);
        }
        let Implementation::Memory(memory) = &self.handle.0 else {
            unreachable!("the system connection owns its adapter");
        };
        let mut memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
        memory.stopped = true;
        memory.drain_releases(cause);
        if let Some(events) = &memory.events {
            events.close_channel();
        }
        None
    }
}

impl GlobalShortcutBackend {
    fn fixture(&self) -> std::sync::MutexGuard<'_, Memory> {
        let Implementation::Memory(memory) = &self.0 else {
            panic!("global shortcut fixture needs a memory backend")
        };
        memory.lock().unwrap()
    }

    #[doc(hidden)]
    pub fn active_chords(&self) -> Vec<GlobalShortcutChord> {
        self.fixture().active.values().cloned().collect()
    }

    #[doc(hidden)]
    pub fn native_id_for(&self, chord: &GlobalShortcutChord) -> Option<u64> {
        self.fixture().id_for(chord)
    }

    #[doc(hidden)]
    pub fn operations(&self) -> Vec<GlobalShortcutOp> {
        self.fixture().operations.clone()
    }

    #[doc(hidden)]
    pub fn clear_operations(&self) {
        self.fixture().operations.clear();
    }

    #[doc(hidden)]
    pub fn reserve_system_chord(&self, chord: &str) {
        self.fixture()
            .reserved
            .insert(chord.parse().expect("valid fixture chord"));
    }

    #[doc(hidden)]
    pub fn release_system_chord(&self, chord: &str) {
        self.fixture()
            .reserved
            .remove(&chord.parse().expect("valid fixture chord"));
    }

    #[doc(hidden)]
    pub fn set_unavailable(&self, reason: Option<GlobalShortcutUnavailable>) {
        self.fixture().unavailable = reason;
    }

    #[doc(hidden)]
    pub fn fail_next_register(&self) {
        self.fixture().fail_register = true;
    }

    #[doc(hidden)]
    pub fn fail_next_unregister(&self) {
        self.fail_next_unregisters(1);
    }

    #[doc(hidden)]
    pub fn fail_next_unregisters(&self, count: usize) {
        self.fixture().fail_unregister = count;
    }

    #[doc(hidden)]
    pub fn set_manual_unregister(&self, manual: bool) {
        self.fixture().manual_unregister = manual;
    }

    #[doc(hidden)]
    pub fn take_pending_unregister(&self) -> Option<PendingGlobalShortcutUnregister> {
        self.fixture().pending_unregister.pop_front()
    }

    #[doc(hidden)]
    pub fn set_refuse_platform_modifier(&self, refuse: bool) {
        self.fixture().refuse_platform_modifier = refuse;
    }

    #[doc(hidden)]
    pub fn fail_teardown(&self, fail: bool) {
        self.fixture().fail_teardown = fail;
    }

    #[doc(hidden)]
    pub fn set_manual_register(&self, manual: bool) {
        self.fixture().manual_register = manual;
    }

    #[doc(hidden)]
    pub fn take_pending_register(&self) -> Option<PendingGlobalShortcutRegister> {
        self.fixture().pending.pop_front()
    }

    #[doc(hidden)]
    pub fn press_chord(&self, chord: &str) {
        self.emit_chord_event(chord, GlobalShortcutNativeEvent::Press);
    }

    #[doc(hidden)]
    pub fn repeat_chord(&self, chord: &str) {
        self.emit_chord_event(chord, GlobalShortcutNativeEvent::Repeat);
    }

    #[doc(hidden)]
    pub fn release_chord(&self, chord: &str) {
        self.emit_chord_event(chord, GlobalShortcutNativeEvent::Release);
    }

    fn emit_chord_event(&self, chord: &str, event: GlobalShortcutNativeEvent) {
        if let Ok(chord) = chord.parse() {
            let memory = self.fixture();
            if let Some(id) = memory.id_for(&chord) {
                memory.emit(id, event);
            }
        }
    }

    #[doc(hidden)]
    pub fn emit_native_event(&self, native_id: u64, event: GlobalShortcutNativeEvent) {
        self.fixture().emit(native_id, event);
    }

    #[doc(hidden)]
    pub fn set_native_details(&self, details: GlobalShortcutNativeDetails) {
        self.fixture()._native_details = Some(details);
    }
}

impl Memory {
    fn drain_releases(&mut self, cause: Cause) {
        for (id, info) in mem::take(&mut self.failed_releases) {
            let _ = info.release(self, id, cause);
        }
        if self.failed_releases.is_empty() {
            return;
        }
        if self.fail_teardown {
            if !self.teardown_warned {
                super::logging::owner_teardown_failed();
                self.teardown_warned = true;
            }
        } else {
            for (id, _) in mem::take(&mut self.failed_releases) {
                self.active.remove(&id);
            }
        }
    }

    fn id_for(&self, chord: &GlobalShortcutChord) -> Option<u64> {
        self.active
            .iter()
            .find_map(|(id, active)| (active == chord).then_some(*id))
    }

    fn emit(&self, id: u64, event: GlobalShortcutNativeEvent) {
        if event == GlobalShortcutNativeEvent::Press
            && let Some(events) = &self.events
        {
            let _ = events.unbounded_send(id);
        }
    }

    fn grant(&mut self, native_id: u64, chord: &GlobalShortcutChord) -> NativeResult {
        if let Some(reason) = self.unavailable {
            return Err(GlobalShortcutError::Unavailable(reason));
        }
        if mem::take(&mut self.fail_register) {
            return Err(GlobalShortcutError::Failed);
        }
        if self.reserved.contains(chord) {
            return Err(GlobalShortcutError::Conflict);
        }
        if self.id_for(chord).is_some() {
            return Err(GlobalShortcutError::AlreadyRegistered);
        }
        self.active.insert(native_id, chord.clone());
        self.operations.push(GlobalShortcutOp::Register {
            native_id,
            chord: chord.clone(),
        });
        Ok(())
    }

    fn unregister(&mut self, native_id: u64, reply: Option<NativeResult>) -> NativeResult {
        let chord = self.active[&native_id].clone();
        self.operations
            .push(GlobalShortcutOp::Unregister { native_id, chord });
        if let Some(reply) = reply {
            reply?;
        } else if self.fail_unregister != 0 {
            self.fail_unregister -= 1;
            return Err(GlobalShortcutError::Failed);
        }
        self.active.remove(&native_id);
        Ok(())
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

    fn release(&self, memory: &mut Memory, native_id: u64, cause: Cause) -> NativeResult {
        self.release_memory_with_reply(memory, native_id, cause, None)
    }

    fn release_memory_with_reply(
        &self,
        memory: &mut Memory,
        native_id: u64,
        cause: Cause,
        mut reply: Option<NativeResult>,
    ) -> NativeResult {
        let (result, retry) = self.release_with("memory", cause, true, || {
            memory.unregister(native_id, reply.take())
        });
        if retry {
            memory.failed_releases.insert(native_id, self.clone());
        }
        result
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
    memory: Option<Weak<Mutex<Memory>>>,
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
        memory: Option<Weak<Mutex<Memory>>>,
    ) -> (
        Arc<Self>,
        PendingGlobalShortcutRegister,
        oneshot::Receiver<NativeResult>,
    ) {
        let (sender, receiver) = oneshot::channel();
        let registration = Arc::new(Self {
            id,
            chord,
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
                let _ = sender.send(Err(error));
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
        let grant = |memory: &mut Memory| result.and_then(|()| memory.grant(self.id, &self.chord));
        match mem::replace(&mut *phase, Phase::Finished) {
            Phase::Pending { sender, span } => {
                let result = span.in_scope(|| {
                    let result = match &memory {
                        Some(memory) => {
                            grant(&mut memory.lock().unwrap_or_else(PoisonError::into_inner))
                        }
                        None => result,
                    };
                    self.release_info.diagnostics.registered(result);
                    result
                });
                if result.is_ok() {
                    *phase = Phase::Granted;
                }
                let _ = sender.send(result);
            }
            Phase::Retired(cause) => {
                // No fresh registration can observe this transient grant.
                if let Some(memory) = memory {
                    let mut memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
                    if grant(&mut memory).is_ok() {
                        let _ = self.release_info.release(&mut memory, self.id, cause);
                        if memory.stopped {
                            memory.drain_releases(cause);
                        }
                    }
                } else if result.is_ok() {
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

    pub fn confirm(mut self) -> u64 {
        let registration = self.0.take().unwrap();
        registration.complete(Ok(()));
        registration.id
    }

    pub fn conflict(mut self) {
        self.0
            .take()
            .unwrap()
            .complete(Err(GlobalShortcutError::Conflict));
    }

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

/// Controls the result of a stalled native release in the memory backend.
#[doc(hidden)]
pub struct PendingGlobalShortcutUnregister(Option<ManualRelease>);

struct ManualRelease {
    memory: Weak<Mutex<Memory>>,
    id: u64,
    chord: GlobalShortcutChord,
    info: ReleaseInfo,
    cause: Cause,
    reply: oneshot::Sender<NativeResult>,
}

impl PendingGlobalShortcutUnregister {
    pub fn chord(&self) -> &GlobalShortcutChord {
        &self.0.as_ref().unwrap().chord
    }

    pub fn confirm(mut self) {
        self.finish(Ok(()));
    }

    pub fn fail(mut self) {
        self.finish(Err(GlobalShortcutError::Failed));
    }

    fn finish(&mut self, reply: NativeResult) {
        let Some(pending) = self.0.take() else {
            return;
        };
        let Some(memory) = pending.memory.upgrade() else {
            return;
        };
        let mut memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
        let result = pending.info.release_memory_with_reply(
            &mut memory,
            pending.id,
            pending.cause,
            Some(reply),
        );
        if memory.stopped {
            memory.drain_releases(pending.cause);
        }
        let _ = pending.reply.send(result);
    }
}

impl Drop for PendingGlobalShortcutUnregister {
    fn drop(&mut self) {
        self.finish(Err(GlobalShortcutError::Failed));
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
        let memory = Arc::new(Mutex::new(Memory::default()));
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
