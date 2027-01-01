use super::super::keep_awake::FakeKeepAwake;
use super::super::*;
use super::{Backend, SystemEventsBackend};
use std::sync::Arc;

/// Private native metadata for exercising the fake backend's logging boundary.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct NativeDetails {
    pub display_name: Option<String>,
    pub display_serial: Option<String>,
    pub display_uuid: Option<String>,
    pub network_name: Option<String>,
    pub address: Option<String>,
    pub interface: Option<String>,
    pub machine_id: Option<String>,
    pub native_error: Option<String>,
}

impl std::fmt::Debug for NativeDetails {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeDetails").finish_non_exhaustive()
    }
}

#[derive(Default)]
pub(super) struct Memory {
    state: SystemState,
    reads: usize,
    senders: Vec<Sender>,
    _native_details: NativeDetails,
    pub(super) keep_awake: FakeKeepAwake,
}

impl SystemEventsBackend {
    pub fn memory() -> Self {
        Self(Backend::Memory(Arc::default()))
    }

    #[doc(hidden)]
    pub fn scripted_for_tests(driver: ScriptedDriver) -> Self {
        Self(Backend::Scripted(driver))
    }

    pub(in super::super) fn test_only(&self) -> bool {
        match self.0 {
            Backend::Scripted(_) => true,
            #[cfg(target_os = "linux")]
            Backend::LinuxBus(_) => true,
            _ => false,
        }
    }

    pub(in super::super) fn scripted_driver(&self) -> Option<ScriptedDriver> {
        if let Backend::Scripted(driver) = &self.0 {
            Some(driver.clone())
        } else {
            None
        }
    }

    #[doc(hidden)]
    pub fn simulate_gpui_sleep_for_tests(&self, cx: &mut App) {
        self.simulate_gpui_event_for_tests(SystemEvent::WillSleep, cx);
    }

    #[doc(hidden)]
    pub fn simulate_gpui_wake_for_tests(&self, cx: &mut App) {
        self.simulate_gpui_event_for_tests(SystemEvent::DidWake, cx);
    }

    fn simulate_gpui_event_for_tests(&self, event: SystemEvent, cx: &mut App) {
        if cx.is_test()
            && let Some(installed) = cx.try_global::<Installed>()
        {
            native::gpui_callback(&installed.0, self, event)(cx);
        }
    }

    fn with_memory<T>(&self, f: impl FnOnce(&mut Memory) -> T) -> Option<T> {
        match &self.0 {
            Backend::Memory(memory) => Some(f(&mut memory.lock().unwrap())),
            _ => None,
        }
    }

    pub(in super::super) fn keep_awake_fake(&self) -> Option<FakeKeepAwake> {
        self.with_memory(|memory| memory.keep_awake.clone())
    }

    pub(in super::super) fn attach_memory(&self, sender: Sender) -> Option<SystemState> {
        self.with_memory(|memory| {
            memory.senders.retain(|sender| !sender.is_closed());
            memory.senders.push(sender);
            memory.reads += 1;
            memory.state
        })
    }

    pub(in super::super) fn read_memory(&self) -> Option<SystemState> {
        self.with_memory(|memory| {
            memory.reads += 1;
            memory.state
        })
    }

    pub fn with_initial_state(self, state: SystemState) -> Self {
        self.set_staged_state(state);
        self
    }

    pub fn set_staged_state(&self, state: SystemState) {
        self.with_memory(|memory| memory.state = state);
    }

    pub fn read_count(&self) -> usize {
        self.with_memory(|memory| memory.reads).unwrap_or_default()
    }

    #[doc(hidden)]
    pub fn set_native_details(&self, details: NativeDetails) {
        self.with_memory(|memory| memory._native_details = details);
    }

    fn emit(&self, event: SystemEvent) {
        self.with_memory(|memory| {
            match event {
                SystemEvent::PowerSourceChanged(reading) => memory.state.power_source = reading,
                SystemEvent::PowerSaverChanged(reading) => memory.state.power_saver = reading,
                SystemEvent::NetworkChanged(reading) => memory.state.network = reading,
                SystemEvent::SleepEventsChanged(reading) => memory.state.sleep_events = reading,
                SystemEvent::DisplayEventsChanged(reading) => memory.state.display_events = reading,
                _ => {}
            }
            memory
                .senders
                .retain(|sender| sender.unbounded_send(Signal::Event(event)).is_ok());
        });
    }

    pub fn emit_power_source(&self, reading: SystemReading<PowerSource>) {
        self.emit(SystemEvent::PowerSourceChanged(reading));
    }

    pub fn emit_power_saver(&self, reading: SystemReading<bool>) {
        self.emit(SystemEvent::PowerSaverChanged(reading));
    }

    pub fn emit_network(&self, reading: SystemReading<NetworkStatus>) {
        self.emit(SystemEvent::NetworkChanged(reading));
    }

    pub fn emit_sleep_events(&self, reading: SystemReading<()>) {
        self.emit(SystemEvent::SleepEventsChanged(reading));
    }

    pub fn emit_display_events(&self, reading: SystemReading<()>) {
        self.emit(SystemEvent::DisplayEventsChanged(reading));
    }

    pub fn emit_will_sleep(&self) {
        self.emit(SystemEvent::WillSleep);
    }

    pub fn emit_did_wake(&self) {
        self.emit(SystemEvent::DidWake);
    }

    pub fn emit_display_added(&self) {
        self.emit(SystemEvent::DisplayAdded);
    }

    pub fn emit_display_removed(&self) {
        self.emit(SystemEvent::DisplayRemoved);
    }

    pub fn emit_display_changed(&self, flags: DisplayChangeFlags) {
        self.emit(SystemEvent::DisplayChanged(flags));
    }
}
