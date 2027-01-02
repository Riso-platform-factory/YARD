//! Desktop system readings and UI-thread event delivery.

mod backend;
mod keep_awake;
mod native;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
#[path = "system_events/parsers.rs"]
pub mod system_events_parsers;
#[cfg(not(any(test, feature = "test-support")))]
#[path = "system_events/parsers.rs"]
pub(crate) mod system_events_parsers;

use futures::{StreamExt as _, channel::mpsc};
use gpui::{App, FutureExt as _, Global, Subscription, Task};
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};
use tracing::Span;

use crate::Extension;
#[cfg(any(test, feature = "test-support"))]
pub use backend::NativeDetails;
pub use backend::SystemEventsBackend;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use keep_awake::{FakeKeepAwakeAssertion, FakeKeepAwakeMode, PendingKeepAwake};
pub use keep_awake::{KeepAwake, KeepAwakeError, KeepAwakeRequest};
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use native::scripted::{MacPathFactory, ScriptedDriver, ScriptedField, WindowsPowerInputs};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SystemReading<T> {
    #[default]
    Pending,
    Available(T),
    Unavailable,
}

impl<T> From<Option<T>> for SystemReading<T> {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Unavailable, Self::Available)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PowerSource {
    External,
    Battery,
    Ups,
    BatteryOrUps,
    NotOnBattery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NetworkStatus {
    Online,
    Limited,
    Offline,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct DisplayChangeFlags {
    pub bounds: bool,
    pub refresh_rate: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SystemState {
    pub power_source: SystemReading<PowerSource>,
    pub power_saver: SystemReading<bool>,
    pub network: SystemReading<NetworkStatus>,
    pub sleep_events: SystemReading<()>,
    pub display_events: SystemReading<()>,
}

impl SystemState {
    fn has_initial_readings(self) -> bool {
        self.power_source != SystemReading::Pending
            && self.power_saver != SystemReading::Pending
            && self.network != SystemReading::Pending
            && self.sleep_events != SystemReading::Pending
            && self.display_events != SystemReading::Pending
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemEvent {
    WillSleep,
    DidWake,
    DisplayAdded,
    DisplayRemoved,
    DisplayChanged(DisplayChangeFlags),
    PowerSourceChanged(SystemReading<PowerSource>),
    PowerSaverChanged(SystemReading<bool>),
    NetworkChanged(SystemReading<NetworkStatus>),
    SleepEventsChanged(SystemReading<()>),
    DisplayEventsChanged(SystemReading<()>),
}

impl SystemEvent {
    fn kind(self) -> &'static str {
        match self {
            Self::WillSleep => "will-sleep",
            Self::DidWake => "did-wake",
            Self::DisplayAdded => "display-added",
            Self::DisplayRemoved => "display-removed",
            Self::DisplayChanged(_) => "display-changed",
            Self::PowerSourceChanged(_) => "power-source",
            Self::PowerSaverChanged(_) => "power-saver",
            Self::NetworkChanged(_) => "network",
            Self::SleepEventsChanged(_) => "sleep-events",
            Self::DisplayEventsChanged(_) => "display-events",
        }
    }

    fn log(self) {
        match self {
            Self::PowerSourceChanged(value) => tracing::debug!(?value, "reading changed"),
            Self::PowerSaverChanged(value) => tracing::debug!(?value, "reading changed"),
            Self::NetworkChanged(value) => tracing::debug!(?value, "reading changed"),
            Self::SleepEventsChanged(value) | Self::DisplayEventsChanged(value) => {
                tracing::debug!(?value, "reading changed");
            }
            Self::DisplayChanged(flags) => {
                tracing::debug!(bounds = flags.bounds, refresh_rate = flags.refresh_rate);
            }
            _ => tracing::debug!("event received"),
        }
    }
}

#[derive(Default)]
struct Readings {
    power_source: Option<SystemReading<PowerSource>>,
    power_saver: Option<SystemReading<bool>>,
    network: Option<SystemReading<NetworkStatus>>,
    sleep_events: Option<SystemReading<()>>,
    display_events: Option<SystemReading<()>>,
}

impl From<SystemState> for Readings {
    fn from(state: SystemState) -> Self {
        Self {
            power_source: Some(state.power_source),
            power_saver: Some(state.power_saver),
            network: Some(state.network),
            sleep_events: Some(state.sleep_events),
            display_events: Some(state.display_events),
        }
    }
}

impl Readings {
    fn first(&self, state: SystemState) -> Self {
        macro_rules! first {
            ($field:ident) => {
                self.$field.filter(|value| {
                    state.$field == SystemReading::Pending && *value != SystemReading::Pending
                })
            };
        }
        Self {
            power_source: first!(power_source),
            power_saver: first!(power_saver),
            network: first!(network),
            sleep_events: first!(sleep_events),
            display_events: first!(display_events),
        }
    }

    fn push(&mut self, event: SystemEvent) -> bool {
        match event {
            SystemEvent::PowerSourceChanged(value) => self.power_source = Some(value),
            SystemEvent::PowerSaverChanged(value) => self.power_saver = Some(value),
            SystemEvent::NetworkChanged(value) => self.network = Some(value),
            SystemEvent::SleepEventsChanged(value) => self.sleep_events = Some(value),
            SystemEvent::DisplayEventsChanged(value) => self.display_events = Some(value),
            _ => return false,
        }
        true
    }

    fn apply(self, service: &Service) -> [Option<SystemEvent>; 5] {
        let mut state = service.state.get();
        let changed = [
            apply(
                &mut state.power_source,
                self.power_source,
                SystemEvent::PowerSourceChanged,
            ),
            apply(
                &mut state.power_saver,
                self.power_saver,
                SystemEvent::PowerSaverChanged,
            ),
            apply(
                &mut state.network,
                self.network,
                SystemEvent::NetworkChanged,
            ),
            apply(
                &mut state.sleep_events,
                self.sleep_events,
                SystemEvent::SleepEventsChanged,
            ),
            apply(
                &mut state.display_events,
                self.display_events,
                SystemEvent::DisplayEventsChanged,
            ),
        ];
        service.state.set(state);
        changed
    }
}

fn apply<T: Copy + Eq>(
    current: &mut SystemReading<T>,
    reading: Option<SystemReading<T>>,
    event: impl FnOnce(SystemReading<T>) -> SystemEvent,
) -> Option<SystemEvent> {
    let reading = reading.filter(|reading| reading != current)?;
    *current = reading;
    let change = event(reading);
    if reading == SystemReading::Unavailable {
        log::warn!("system events: {} unavailable", change.kind());
    }
    Some(change)
}

fn log_initial_readings(readings: &Readings) {
    macro_rules! field {
        ($field:ident) => {
            if let Some(value) = readings.$field {
                tracing::debug!(field = stringify!($field), ?value, "read system field");
            }
        };
    }
    field!(power_source);
    field!(power_saver);
    field!(network);
    field!(sleep_events);
    field!(display_events);
}

enum Signal {
    Event(SystemEvent),
    Readings(Readings),
    #[cfg(target_os = "linux")]
    SleepSourceChanged,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Status {
    #[default]
    New,
    Running,
    Stopped,
}

type Sender = mpsc::UnboundedSender<Signal>;
type Handler = Rc<RefCell<dyn FnMut(SystemEvent, &mut App)>>;

#[derive(Default)]
struct Service {
    state: Cell<SystemState>,
    asleep: Cell<Option<bool>>,
    handlers: RefCell<BTreeMap<u64, Handler>>,
    next_handler: Cell<u64>,
    status: Cell<Status>,
    backend: OnceCell<SystemEventsBackend>,
    keep_awake: keep_awake::Requests,
    receiver: RefCell<Option<Task<()>>>,
    native: RefCell<Option<native::Registration>>,
    start: RefCell<Option<Span>>,
}

#[derive(Default)]
struct Installed(Rc<Service>);
impl Global for Installed {}

impl Service {
    fn publish(&self, event: SystemEvent, cx: &mut App) {
        if self.status.get() != Status::Running {
            return;
        }
        let _group = tracing::info_span!("system-event", kind = event.kind()).entered();
        event.log();
        let ids: Vec<_> = self.handlers.borrow().keys().copied().collect();
        for id in ids {
            let handler = self.handlers.borrow().get(&id).cloned();
            if let Some(handler) = handler
                && let Ok(mut handler) = handler.try_borrow_mut()
                && self.status.get() == Status::Running
            {
                handler(event, cx);
            }
        }
    }

    fn readings(&self, readings: Readings, cx: &mut App) {
        for event in readings.apply(self).into_iter().flatten() {
            self.publish(event, cx);
        }
    }

    fn commit(&self, readings: Readings, cx: &mut App) {
        if let Some(group) = self.start.borrow().as_ref() {
            let _entered = group.enter();
            log_initial_readings(&readings.first(self.state.get()));
        }
        self.readings(readings, cx);
        if self.state.get().has_initial_readings() {
            self.start.borrow_mut().take();
        }
    }

    fn event(&self, event: SystemEvent, _backend: &SystemEventsBackend, cx: &mut App) {
        if self.status.get() != Status::Running {
            return;
        }
        match event {
            SystemEvent::WillSleep if self.asleep.replace(Some(true)) == Some(true) => return,
            SystemEvent::DidWake if self.asleep.replace(Some(false)) == Some(false) => return,
            SystemEvent::DisplayChanged(flags) if flags == DisplayChangeFlags::default() => return,
            _ => {}
        }
        self.publish(event, cx);
        if event == SystemEvent::DidWake && self.status.get() == Status::Running {
            #[cfg(any(test, feature = "test-support"))]
            if let Some(readings) = _backend.read_memory() {
                self.commit(readings.into(), cx);
                return;
            }
            if let Some(native) = self.native.borrow().as_ref() {
                native.refresh(cx);
            }
        }
    }

    fn receive(
        &self,
        signals: impl IntoIterator<Item = Signal>,
        backend: &SystemEventsBackend,
        cx: &mut App,
    ) {
        let mut pending = Readings::default();
        for signal in signals {
            if self.status.get() != Status::Running {
                return;
            }
            match signal {
                Signal::Event(event) if pending.push(event) => {
                    if event == SystemEvent::SleepEventsChanged(SystemReading::Unavailable) {
                        self.asleep.set(None);
                    }
                }
                Signal::Event(event) => {
                    self.commit(std::mem::take(&mut pending), cx);
                    self.event(event, backend, cx);
                }
                Signal::Readings(readings) => {
                    if readings.sleep_events == Some(SystemReading::Unavailable) {
                        self.asleep.set(None);
                    }
                    pending.merge(readings);
                }
                #[cfg(target_os = "linux")]
                Signal::SleepSourceChanged => {
                    self.commit(std::mem::take(&mut pending), cx);
                    self.asleep.set(None);
                }
            }
        }
        self.commit(pending, cx);
    }
}

impl Readings {
    fn merge(&mut self, newer: Self) {
        self.power_source = newer.power_source.or(self.power_source);
        self.power_saver = newer.power_saver.or(self.power_saver);
        self.network = newer.network.or(self.network);
        self.sleep_events = newer.sleep_events.or(self.sleep_events);
        self.display_events = newer.display_events.or(self.display_events);
    }
}

/// Installs a backend once per application, before the extensions are initialized.
pub fn set_system_events_backend(cx: &mut App, backend: SystemEventsBackend) {
    #[cfg(any(test, feature = "test-support"))]
    if backend.test_only() && !cx.is_test() {
        return;
    }
    let service = cx.default_global::<Installed>().0.clone();
    if service.status.get() != Status::New {
        return;
    }
    service.status.set(Status::Running);
    service.backend.get_or_init(|| backend.clone());

    let start = tracing::info_span!("system-events-start", backend = backend.name());
    let (sender, mut receiver) = mpsc::unbounded();
    {
        let _entered = start.enter();
        #[cfg(any(test, feature = "test-support"))]
        if let Some(state) = backend.attach_memory(sender.clone()) {
            let readings = Readings::from(state);
            log_initial_readings(&readings.first(SystemState::default()));
            readings.apply(&service);
        } else {
            let native = native::Registration::start(cx, &service, &backend, sender);
            *service.native.borrow_mut() = Some(native);
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            let native = native::Registration::start(cx, &service, &backend, sender);
            *service.native.borrow_mut() = Some(native);
        }
    }
    if !service.state.get().has_initial_readings() {
        *service.start.borrow_mut() = Some(start);
    }

    let weak = Rc::downgrade(&service);
    let task = cx.spawn(async move |cx| {
        while let Some(first) = receiver.next().await {
            let mut batch = vec![first];
            while let Ok(next) = receiver.try_recv() {
                batch.push(next);
            }
            let Some(service) = weak.upgrade() else { break };
            cx.update(|cx| service.receive(batch, &backend, cx));
        }
    });
    *service.receiver.borrow_mut() = Some(task);
    cx.on_app_quit(|cx| {
        let native = cx.try_global::<Installed>().and_then(|installed| {
            let service = &installed.0;
            service.status.set(Status::Stopped);
            service.keep_awake.release_all();
            let native = service.native.borrow_mut().take();
            service.receiver.borrow_mut().take();
            service.start.borrow_mut().take();
            let handlers = std::mem::take(&mut *service.handlers.borrow_mut());
            drop(handlers);
            native
        });
        let limit = gpui::SHUTDOWN_TIMEOUT.saturating_sub(std::time::Duration::from_millis(25));
        let completed = native
            .and_then(native::Registration::stop)
            .map(|c| c.with_timeout(limit, cx.background_executor()));
        async move {
            if let Some(completed) = completed
                && completed.await.is_err()
            {
                log::warn!("system events: native cleanup timed out");
            }
        }
    })
    .detach();
}

impl Extension {
    /// The current readings. Each field can become available independently.
    pub fn system_state(&self, cx: &App) -> SystemState {
        cx.try_global::<Installed>()
            .map_or_else(SystemState::default, |installed| installed.0.state.get())
    }

    /// Observes events on the UI thread. Keep sleep handlers short.
    pub fn observe_system_events(
        &self,
        cx: &mut App,
        handler: impl FnMut(SystemEvent, &mut App) + 'static,
    ) -> Subscription {
        let service = &cx.default_global::<Installed>().0;
        let id = service.next_handler.get();
        service.next_handler.set(id + 1);
        service
            .handlers
            .borrow_mut()
            .insert(id, Rc::new(RefCell::new(handler)));
        let weak = Rc::downgrade(service);
        Subscription::new(move || {
            if let Some(service) = weak.upgrade() {
                let handler = service.handlers.borrow_mut().remove(&id);
                drop(handler);
            }
        })
    }
}
