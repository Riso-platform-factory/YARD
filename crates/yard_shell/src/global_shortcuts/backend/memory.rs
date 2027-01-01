use super::{
    ConnectedBackend, GlobalShortcutBackend, GlobalShortcutChord, GlobalShortcutError,
    GlobalShortcutUnavailable, Implementation, MAX_NATIVE_ID, NativeRegistration, NativeResult,
    PendingGlobalShortcutRegister, ReleaseInfo,
};
use crate::global_shortcuts::logging::Cause;
use futures::channel::{mpsc, oneshot};
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    fmt, mem,
    sync::{Arc, Mutex, PoisonError, Weak},
};
use tracing::Span;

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
pub(super) struct Memory {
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
    pub(super) stopped: bool,
    fail_register: bool,
    fail_unregister: usize,
    events: Option<mpsc::UnboundedSender<u64>>,
    _native_details: Option<GlobalShortcutNativeDetails>,
}

impl GlobalShortcutBackend {
    #[doc(hidden)]
    pub fn memory() -> Self {
        Self(Implementation::Memory(Arc::default()))
    }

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

impl ConnectedBackend {
    pub(super) fn register_memory(
        &self,
        chord: GlobalShortcutChord,
        extension: &str,
        span: &Span,
        diagnostics: Arc<super::Diagnostics>,
    ) -> Result<(Arc<NativeRegistration>, oneshot::Receiver<NativeResult>), GlobalShortcutError>
    {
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

    pub(super) fn validate_memory(
        &self,
        chord: &GlobalShortcutChord,
    ) -> Result<bool, GlobalShortcutError> {
        if let Implementation::Memory(memory) = &self.handle.0
            && memory.lock().unwrap().refuse_platform_modifier
        {
            super::super::global_shortcuts_adapters::map_global_hotkey_chord(
                chord,
                gpui::OperatingSystem::Windows,
            )?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn release_memory(
        &self,
        registration: &Arc<NativeRegistration>,
        cause: Cause,
    ) -> Option<oneshot::Receiver<NativeResult>> {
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
            // Fails only when the caller stopped waiting.
            reply.send(result).ok();
        }
        Some(response)
    }

    pub(super) fn stop_memory(&self, cause: Cause) {
        let Implementation::Memory(memory) = &self.handle.0 else {
            unreachable!("the system connection owns its adapter");
        };
        let mut memory = memory.lock().unwrap_or_else(PoisonError::into_inner);
        memory.stopped = true;
        memory.drain_releases(cause);
        if let Some(events) = &memory.events {
            events.close_channel();
        }
    }
}

impl Memory {
    pub(super) fn connect(
        &mut self,
        events: mpsc::UnboundedSender<u64>,
    ) -> Result<(), GlobalShortcutError> {
        if self
            .events
            .as_ref()
            .is_some_and(|events| !events.is_closed())
        {
            return Err(GlobalShortcutError::Unavailable(
                GlobalShortcutUnavailable::NoService,
            ));
        }
        self.stopped = false;
        self.teardown_warned = false;
        self.events = Some(events);
        Ok(())
    }

    pub(super) fn drain_releases(&mut self, cause: Cause) {
        for (id, info) in mem::take(&mut self.failed_releases) {
            // release_with already logged any failure.
            info.release(self, id, cause).ok();
        }
        if self.failed_releases.is_empty() {
            return;
        }
        if self.fail_teardown {
            if !self.teardown_warned {
                crate::global_shortcuts::logging::owner_teardown_failed();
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
            // Fails only when the event receiver has gone.
            events.unbounded_send(id).ok();
        }
    }

    pub(super) fn grant(&mut self, native_id: u64, chord: &GlobalShortcutChord) -> NativeResult {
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

impl ReleaseInfo {
    pub(super) fn release(
        &self,
        memory: &mut Memory,
        native_id: u64,
        cause: Cause,
    ) -> NativeResult {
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
        // Fails only when the caller stopped waiting.
        pending.reply.send(result).ok();
    }
}

impl Drop for PendingGlobalShortcutUnregister {
    fn drop(&mut self) {
        self.finish(Err(GlobalShortcutError::Failed));
    }
}
