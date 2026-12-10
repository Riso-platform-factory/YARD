use super::{
    GlobalShortcutChord, GlobalShortcutError, GlobalShortcutUnavailable,
    logging::{Cause, Diagnostics},
};
use futures::channel::{mpsc, oneshot};
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    fmt, mem,
    sync::{Arc, Mutex, Weak},
};
use tracing::Span;

type NativeResult = Result<(), GlobalShortcutError>;

#[derive(Clone)]
pub struct GlobalShortcutBackend(Option<Arc<Mutex<Memory>>>);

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
    reserved: HashSet<GlobalShortcutChord>,
    operations: Vec<GlobalShortcutOp>,
    unavailable: Option<GlobalShortcutUnavailable>,
    manual_register: bool,
    fail_register: bool,
    fail_unregister: bool,
    events: Option<mpsc::UnboundedSender<u64>>,
    _native_details: Option<GlobalShortcutNativeDetails>,
}

impl GlobalShortcutBackend {
    pub fn system() -> Self {
        // TODO(global-shortcuts): connect the native adapters in part B.
        Self(None)
    }

    #[doc(hidden)]
    pub fn memory() -> Self {
        Self(Some(Arc::default()))
    }

    pub(super) fn code(&self) -> &'static str {
        if self.0.is_some() { "memory" } else { "system" }
    }

    pub(super) fn connect(
        &self,
    ) -> Result<Option<mpsc::UnboundedReceiver<u64>>, GlobalShortcutError> {
        let Some(memory) = &self.0 else {
            return Ok(None);
        };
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
        let (events, receiver) = mpsc::unbounded();
        memory.events = Some(events);
        Ok(Some(receiver))
    }

    pub(super) fn register(
        &self,
        chord: GlobalShortcutChord,
        extension: &str,
        span: &Span,
        diagnostics: Arc<Diagnostics>,
    ) -> Result<(Arc<NativeRegistration>, oneshot::Receiver<NativeResult>), GlobalShortcutError>
    {
        const MAX_NATIVE_ID: u64 = 0xbfff;

        let memory = self.0.as_ref().ok_or(GlobalShortcutError::Unavailable(
            GlobalShortcutUnavailable::NoService,
        ))?;
        let mut state = memory.lock().unwrap();
        let native_id = state.next_id;
        if native_id > MAX_NATIVE_ID {
            return Err(GlobalShortcutError::Failed);
        }
        // Retired IDs are never reused, so stale native messages cannot hit a later binding.
        state.next_id += 1;
        let (sender, receiver) = oneshot::channel();
        let registration = Arc::new(NativeRegistration {
            id: native_id,
            chord,
            memory: Arc::downgrade(memory),
            release_info: ReleaseInfo {
                extension: extension.to_owned(),
                diagnostics,
            },
            phase: Mutex::new(Phase::Pending {
                sender,
                span: span.clone(),
            }),
        });
        let pending = PendingGlobalShortcutRegister(Some(registration.clone()));
        if state.manual_register {
            state.pending.push_back(pending);
        } else {
            drop(state);
            pending.confirm();
        }
        Ok((registration, receiver))
    }

    pub(super) fn retry_failed_releases(&self, cause: Cause) {
        if let Some(memory) = &self.0 {
            let mut memory = memory.lock().unwrap();
            let failed = mem::take(&mut memory.failed_releases);
            for (id, info) in failed {
                let _ = info.release(&mut memory, id, cause);
            }
        }
    }

    fn fixture(&self) -> std::sync::MutexGuard<'_, Memory> {
        self.0
            .as_ref()
            .expect("global shortcut fixture needs a memory backend")
            .lock()
            .unwrap()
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
        self.fixture().fail_unregister = true;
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

    fn unregister(&mut self, native_id: u64) -> NativeResult {
        let chord = self.active[&native_id].clone();
        self.operations
            .push(GlobalShortcutOp::Unregister { native_id, chord });
        if mem::take(&mut self.fail_unregister) {
            return Err(GlobalShortcutError::Failed);
        }
        self.active.remove(&native_id);
        Ok(())
    }
}

#[derive(Clone)]
struct ReleaseInfo {
    extension: String,
    diagnostics: Arc<Diagnostics>,
}

impl ReleaseInfo {
    fn release(&self, memory: &mut Memory, native_id: u64, cause: Cause) -> NativeResult {
        let _group = cause.span(&self.extension, "memory").entered();
        let result = memory.unregister(native_id);
        if result.is_err() {
            self.diagnostics.unregister_failed();
            // The backend can retry even if quit has already stopped the UI task.
            // Keep the original failure for close() and the operation's terminal log.
            if memory.unregister(native_id).is_err() {
                self.diagnostics.unregister_failed();
                memory.failed_releases.insert(native_id, self.clone());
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
        result
    }
}

pub(super) struct NativeRegistration {
    pub(super) id: u64,
    pub(super) chord: GlobalShortcutChord,
    memory: Weak<Mutex<Memory>>,
    release_info: ReleaseInfo,
    phase: Mutex<Phase>,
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
}

impl NativeRegistration {
    pub(super) fn holds_slot(&self) -> bool {
        matches!(
            *self.phase.lock().unwrap(),
            Phase::Pending { .. } | Phase::Granted
        )
    }

    pub(super) fn release(&self, cause: Cause) -> NativeResult {
        let mut phase = self.phase.lock().unwrap();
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
                Ok(())
            }
            Phase::Granted => match self.memory.upgrade() {
                Some(memory) => {
                    self.release_info
                        .release(&mut memory.lock().unwrap(), self.id, cause)
                }
                None => Ok(()),
            },
            Phase::Finished | Phase::Retired(_) => Ok(()),
        }
    }

    fn complete(&self, result: NativeResult) {
        let Some(memory) = self.memory.upgrade() else {
            return;
        };
        let mut phase = self.phase.lock().unwrap();
        let grant = |memory: &mut Memory| result.and_then(|()| memory.grant(self.id, &self.chord));
        match mem::replace(&mut *phase, Phase::Finished) {
            Phase::Pending { sender, span } => {
                let result = span.in_scope(|| {
                    let result = grant(&mut memory.lock().unwrap());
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
                let mut memory = memory.lock().unwrap();
                if grant(&mut memory).is_ok() {
                    let _ = self.release_info.release(&mut memory, self.id, cause);
                }
            }
            Phase::Finished | Phase::Granted => unreachable!("native registration completed twice"),
        }
    }
}

#[doc(hidden)]
pub struct PendingGlobalShortcutRegister(Option<Arc<NativeRegistration>>);

impl PendingGlobalShortcutRegister {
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
