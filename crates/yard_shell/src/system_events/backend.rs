use super::keep_awake::{Completion, Failure, FakeKeepAwake};
use super::*;
use futures::FutureExt as _;
use gpui::SharedString;
use std::sync::{Arc, Mutex};
use tracing::Instrument as _;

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
    Memory(Arc<Mutex<Memory>>),
    Scripted(ScriptedDriver),
    #[cfg(target_os = "linux")]
    LinuxBus(String),
}

#[derive(Default)]
struct Memory {
    state: SystemState,
    reads: usize,
    senders: Vec<Sender>,
    _native_details: NativeDetails,
    keep_awake: FakeKeepAwake,
}

impl SystemEventsBackend {
    pub fn system() -> Self {
        Self(Backend::System)
    }

    pub fn memory() -> Self {
        Self(Backend::Memory(Arc::default()))
    }

    #[doc(hidden)]
    pub fn scripted_for_tests(driver: ScriptedDriver) -> Self {
        Self(Backend::Scripted(driver))
    }

    pub(super) fn test_only(&self) -> bool {
        match self.0 {
            Backend::Scripted(_) => true,
            #[cfg(target_os = "linux")]
            Backend::LinuxBus(_) => true,
            _ => false,
        }
    }

    pub(super) fn scripted_driver(&self) -> Option<ScriptedDriver> {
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

    #[cfg(target_os = "linux")]
    #[doc(hidden)]
    pub fn linux_bus_for_tests(address: &str) -> Self {
        Self(Backend::LinuxBus(address.to_owned()))
    }

    #[cfg(target_os = "linux")]
    pub(super) fn linux_address(&self) -> Option<&str> {
        match &self.0 {
            Backend::LinuxBus(address) => Some(address),
            _ => None,
        }
    }

    pub(super) fn name(&self) -> &'static str {
        match self.0 {
            Backend::Memory(_) => "memory",
            Backend::System => "system",
            Backend::Scripted(_) => "scripted",
            #[cfg(target_os = "linux")]
            Backend::LinuxBus(_) => "linux-bus",
        }
    }

    fn with_memory<T>(&self, f: impl FnOnce(&mut Memory) -> T) -> Option<T> {
        match &self.0 {
            Backend::Memory(memory) => Some(f(&mut memory.lock().unwrap())),
            _ => None,
        }
    }

    pub(super) fn keep_awake_fake(&self) -> Option<FakeKeepAwake> {
        self.with_memory(|memory| memory.keep_awake.clone())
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
            Backend::Memory(_) if cx.is_test() => {
                if let Some(memory) = self.keep_awake_fake() {
                    memory.request(reason, completion);
                }
            }
            _ => completion.finish(Err(Failure::Unavailable)),
        }
    }

    pub(super) fn attach_memory(&self, sender: Sender) -> Option<SystemState> {
        self.with_memory(|memory| {
            memory.senders.retain(|sender| !sender.is_closed());
            memory.senders.push(sender);
            memory.reads += 1;
            memory.state
        })
    }

    pub(super) fn read_memory(&self) -> Option<SystemState> {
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
