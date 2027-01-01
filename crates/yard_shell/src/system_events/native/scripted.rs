//! Native-observer fixtures driven by the GPUI test executor.

use super::{
    path_monitor::{PathDelivery, PathObservation},
    windows_power::{self, PowerObservation, PowerValues, Setting},
    *,
};
use futures::{
    FutureExt as _,
    future::{self, BoxFuture},
    select,
};
use gpui::BackgroundExecutor;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub enum ScriptedField {
    PowerSource,
    PowerSaver,
    Network,
    Sleep,
}

impl ScriptedField {
    const ALL: [Self; 4] = [
        Self::PowerSource,
        Self::PowerSaver,
        Self::Network,
        Self::Sleep,
    ];

    fn readings(self, state: SystemState, available: bool) -> Readings {
        let mut result = Readings::default();
        match self {
            Self::PowerSource => {
                result.power_source = Some(if available {
                    state.power_source
                } else {
                    SystemReading::Unavailable
                })
            }
            Self::PowerSaver => {
                result.power_saver = Some(if available {
                    state.power_saver
                } else {
                    SystemReading::Unavailable
                })
            }
            Self::Network => {
                result.network = Some(if available {
                    state.network
                } else {
                    SystemReading::Unavailable
                })
            }
            Self::Sleep => {
                result.sleep_events = Some(if available {
                    state.sleep_events
                } else {
                    SystemReading::Unavailable
                })
            }
        }
        result
    }
}

#[derive(Clone, Copy)]
struct Field {
    registers: bool,
    delay: Option<Duration>,
    registrations: usize,
    reads: usize,
}

impl Default for Field {
    fn default() -> Self {
        Self {
            registers: true,
            delay: Some(Duration::ZERO),
            registrations: 0,
            reads: 0,
        }
    }
}

#[derive(Clone, Copy)]
enum Command {
    Wake,
    Read,
    Lost,
}

type Requests = mpsc::UnboundedSender<Command>;

#[derive(Default)]
struct Script {
    fields: [Field; 4],
    readings: SystemState,
    path: Option<MacPathFactory>,
    power: Option<WindowsPowerInputs>,
    requests: [Option<Requests>; 4],
    sender: Option<Sender>,
    stopped: bool,
}

/// Inputs and counters for a scripted system-events backend.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct ScriptedDriver(Arc<Mutex<Script>>);

impl std::fmt::Debug for ScriptedDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptedDriver").finish_non_exhaustive()
    }
}

impl ScriptedDriver {
    pub fn set_readings(&self, readings: SystemState) {
        self.0.lock().unwrap().readings = readings;
    }

    /// Tells the next registration attempt whether to succeed.
    pub fn set_registration_success(&self, field: ScriptedField, succeeds: bool) {
        self.0.lock().unwrap().fields[field as usize].registers = succeeds;
    }

    /// A delay of `None` holds the native call until it is canceled or times out.
    pub fn set_read_delay(&self, field: ScriptedField, delay: Option<Duration>) {
        self.0.lock().unwrap().fields[field as usize].delay = delay;
    }

    pub fn registration_attempts(&self, field: ScriptedField) -> usize {
        self.0.lock().unwrap().fields[field as usize].registrations
    }

    pub fn read_attempts(&self, field: ScriptedField) -> usize {
        self.0.lock().unwrap().fields[field as usize].reads
    }

    /// Reports an active registration lost and begins the retry interval.
    pub fn lose_registration(&self, field: ScriptedField) {
        self.send(field, Command::Lost);
    }

    pub fn refresh_field(&self, field: ScriptedField) {
        self.send(field, Command::Read);
    }

    fn send(&self, field: ScriptedField, command: Command) {
        if let Some(requests) = &self.0.lock().unwrap().requests[field as usize] {
            // Fails only when the worker receiver has gone.
            requests.unbounded_send(command).ok();
        }
    }

    /// Delivers a logind-style event while a native call can still be pending.
    pub fn emit_sleep(&self, asleep: bool) {
        if let Some(sender) = &self.0.lock().unwrap().sender {
            let event = if asleep {
                SystemEvent::WillSleep
            } else {
                SystemEvent::DidWake
            };
            // Fails only when the event receiver has gone.
            sender.unbounded_send(Signal::Event(event)).ok();
        }
    }

    pub fn stopped(&self) -> bool {
        self.0.lock().unwrap().stopped
    }

    pub fn with_macos_path_factory(self, factory: MacPathFactory) -> Self {
        self.0.lock().unwrap().path = Some(factory);
        self
    }

    pub fn with_windows_power_inputs(self, inputs: WindowsPowerInputs) -> Self {
        self.0.lock().unwrap().power = Some(inputs);
        self
    }
}

pub(super) struct Worker {
    driver: ScriptedDriver,
    shutdown: oneshot::Sender<()>,
    completed: oneshot::Receiver<()>,
}

impl Worker {
    pub(super) fn start(cx: &App, driver: ScriptedDriver, sender: Sender) -> Self {
        let clock = cx.background_executor().clone();
        let (shutdown, stop) = oneshot::channel();
        let (done, completed) = oneshot::channel();
        let mut script = driver.0.lock().unwrap();
        script.sender = Some(sender.clone());
        script.stopped = false;
        let mut tasks: Vec<BoxFuture<'static, ()>> = Vec::new();
        for field in ScriptedField::ALL {
            let (commands, requests) = mpsc::unbounded();
            script.requests[field as usize] = Some(commands.clone());
            if let Some(factory) = script.path.clone()
                && matches!(field, ScriptedField::Network)
            {
                tasks.push(
                    run_path(factory, clock.clone(), sender.clone(), commands, requests).boxed(),
                );
            } else if let Some(inputs) = script.power.clone()
                && matches!(
                    field,
                    ScriptedField::PowerSource | ScriptedField::PowerSaver
                )
            {
                if matches!(field, ScriptedField::PowerSource) {
                    tasks.push(
                        run_power(inputs, clock.clone(), sender.clone(), commands, requests)
                            .boxed(),
                    );
                } else {
                    script.requests[field as usize] = None;
                }
            } else {
                tasks.push(
                    run_field(
                        driver.clone(),
                        field,
                        clock.clone(),
                        sender.clone(),
                        requests,
                    )
                    .boxed(),
                );
            }
        }
        drop(script);
        let finished = driver.clone();
        clock
            .spawn(async move {
                let _outcome = future::select(stop, future::join_all(tasks)).await;
                let mut state = finished.0.lock().unwrap();
                state.sender.take();
                state.requests = Default::default();
                state.stopped = true;
                // Fails only when the caller stopped waiting.
                done.send(()).ok();
            })
            .detach();
        Self {
            driver,
            shutdown,
            completed,
        }
    }

    pub(super) fn refresh(&self) {
        for field in ScriptedField::ALL {
            self.driver.send(field, Command::Wake);
        }
    }

    pub(super) fn stop(self) -> oneshot::Receiver<()> {
        // Fails only when the worker already exited.
        self.shutdown.send(()).ok();
        self.completed
    }
}

async fn run_field(
    driver: ScriptedDriver,
    field: ScriptedField,
    clock: BackgroundExecutor,
    sender: Sender,
    mut requests: mpsc::UnboundedReceiver<Command>,
) {
    loop {
        let registered = {
            let mut script = driver.0.lock().unwrap();
            let field = &mut script.fields[field as usize];
            field.registrations += 1;
            field.registers
        };
        if registered {
            loop {
                let (snapshot, delay) = {
                    let mut script = driver.0.lock().unwrap();
                    let f = &mut script.fields[field as usize];
                    f.reads += 1;
                    let delay = f.delay;
                    (script.readings, delay)
                };
                let read = async {
                    match delay {
                        Some(delay) if delay.is_zero() => {}
                        Some(delay) => clock.timer(delay).await,
                        None => future::pending::<()>().await,
                    }
                }
                .fuse();
                let deadline = clock.timer(DEADLINE).fuse();
                futures::pin_mut!(read, deadline);
                let available = select! {
                    _ = read => true,
                    _ = deadline => false,
                    command = requests.next().fuse() => match command {
                        Some(Command::Lost) => break,
                        Some(_) => continue,
                        None => return,
                    },
                };
                // Fails only when the receiver has gone.
                sender
                    .unbounded_send(Signal::Readings(field.readings(snapshot, available)))
                    .ok();
                match requests.next().await {
                    Some(Command::Lost) => break,
                    Some(_) => {}
                    None => return,
                }
            }
        }
        // Fails only when the receiver has gone.
        sender
            .unbounded_send(Signal::Readings(
                field.readings(SystemState::default(), false),
            ))
            .ok();
        // Wake and changes cannot bypass the registration delay.
        clock.timer(RETRY).await;
        while requests.try_recv().is_ok() {}
    }
}

#[derive(Default)]
struct Paths {
    fail_creation: bool,
    attempts: usize,
    monitors: Vec<Arc<PathDelivery>>,
    canceled: usize,
    requests: Option<Requests>,
}

/// Factory for the real macOS path-monitor replacement and delivery gate.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct MacPathFactory(Arc<Mutex<Paths>>);

impl std::fmt::Debug for MacPathFactory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MacPathFactory").finish_non_exhaustive()
    }
}

impl MacPathFactory {
    pub fn set_creation_success(&self, succeeds: bool) {
        self.0.lock().unwrap().fail_creation = !succeeds;
    }

    pub fn attempts(&self) -> usize {
        self.0.lock().unwrap().attempts
    }

    pub fn started(&self) -> usize {
        self.0.lock().unwrap().monitors.len()
    }

    pub fn canceled(&self) -> usize {
        self.0.lock().unwrap().canceled
    }

    /// Emits a callback for the given one-based monitor number.
    pub fn emit(&self, monitor: usize, status: Option<NetworkStatus>) {
        let Some(index) = monitor.checked_sub(1) else {
            return;
        };
        let (delivery, requests) = {
            let paths = self.0.lock().unwrap();
            (paths.monitors.get(index).cloned(), paths.requests.clone())
        };
        if delivery.is_some_and(|delivery| delivery.publish(status))
            && let Some(requests) = requests
        {
            // Fails only when the worker receiver has gone.
            requests.unbounded_send(Command::Read).ok();
        }
    }
}

struct Path(MacPathFactory);
impl Drop for Path {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().canceled += 1;
    }
}

async fn run_path(
    factory: MacPathFactory,
    clock: BackgroundExecutor,
    sender: Sender,
    commands: Requests,
    mut requests: mpsc::UnboundedReceiver<Command>,
) {
    factory.0.lock().unwrap().requests = Some(commands);
    let mut observation = PathObservation::new(clock.now());
    let mut wake = false;
    loop {
        if let Some(network) = observation.update(clock.now(), wake, &sender, |delivery| {
            let mut paths = factory.0.lock().unwrap();
            paths.attempts += 1;
            if paths.fail_creation {
                return None;
            }
            paths.monitors.push(delivery);
            Some(Path(factory.clone()))
        }) {
            // Fails only when the receiver has gone.
            sender
                .unbounded_send(Signal::Readings(Readings {
                    network: Some(network),
                    ..Readings::default()
                }))
                .ok();
        }
        match next_command(&clock, observation.next(), &mut requests).await {
            Some(command) => wake = matches!(command, Command::Wake),
            None => return,
        }
    }
}

#[derive(Default)]
struct PowerScript {
    status: Option<(u8, u8, u8)>,
    source: Option<Option<PowerSource>>,
    saver: Option<Option<bool>>,
    fail_source: bool,
    fail_saver: bool,
    source_attempts: usize,
    saver_attempts: usize,
    active_source: Option<Arc<Mutex<PowerValues>>>,
    active_saver: Option<Arc<Mutex<PowerValues>>>,
    requests: Option<Requests>,
}

/// Scripted registrations and status snapshots for the real Windows power observation loop.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct WindowsPowerInputs(Arc<Mutex<PowerScript>>);

impl std::fmt::Debug for WindowsPowerInputs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowsPowerInputs").finish_non_exhaustive()
    }
}

impl WindowsPowerInputs {
    /// Snapshot fields are ACLineStatus, BatteryFlag and SystemStatusFlag.
    pub fn set_snapshot(&self, snapshot: Option<(u8, u8, u8)>) {
        self.0.lock().unwrap().status = snapshot;
    }

    /// Use `None` to delay the first callback and `Some(None)` for an invalid payload.
    pub fn set_source_registration(&self, succeeds: bool, initial: Option<Option<PowerSource>>) {
        let mut script = self.0.lock().unwrap();
        script.fail_source = !succeeds;
        script.source = initial;
    }

    /// Use `None` to delay the first callback and `Some(None)` for an invalid payload.
    pub fn set_saver_registration(&self, succeeds: bool, initial: Option<Option<bool>>) {
        let mut script = self.0.lock().unwrap();
        script.fail_saver = !succeeds;
        script.saver = initial;
    }

    pub fn registration_attempts(&self) -> (usize, usize) {
        let script = self.0.lock().unwrap();
        (script.source_attempts, script.saver_attempts)
    }

    pub fn emit_source(&self, value: Option<PowerSource>) {
        let script = self.0.lock().unwrap();
        if let Some(active) = &script.active_source {
            active.lock().unwrap().source = Some(value);
            if let Some(requests) = &script.requests {
                // Fails only when the worker receiver has gone.
                requests.unbounded_send(Command::Read).ok();
            }
        }
    }

    pub fn emit_saver(&self, value: Option<bool>) {
        let script = self.0.lock().unwrap();
        if let Some(active) = &script.active_saver {
            active.lock().unwrap().saver = Some(value);
            if let Some(requests) = &script.requests {
                // Fails only when the worker receiver has gone.
                requests.unbounded_send(Command::Read).ok();
            }
        }
    }

    fn register(&self, setting: Setting) -> Option<MockPowerRegistration> {
        let mut script = self.0.lock().unwrap();
        let (failed, values) = match setting {
            Setting::Source => {
                script.source_attempts += 1;
                (
                    script.fail_source,
                    PowerValues {
                        source: script.source,
                        ..PowerValues::default()
                    },
                )
            }
            Setting::Saver => {
                script.saver_attempts += 1;
                (
                    script.fail_saver,
                    PowerValues {
                        saver: script.saver,
                        ..PowerValues::default()
                    },
                )
            }
        };
        if failed {
            return None;
        }
        let values = Arc::new(Mutex::new(values));
        match setting {
            Setting::Source => script.active_source = Some(values.clone()),
            Setting::Saver => script.active_saver = Some(values.clone()),
        }
        Some(MockPowerRegistration {
            power: self.clone(),
            setting,
            values,
        })
    }
}

struct MockPowerRegistration {
    power: WindowsPowerInputs,
    setting: Setting,
    values: Arc<Mutex<PowerValues>>,
}

impl windows_power::Registration for MockPowerRegistration {
    fn values(&self) -> PowerValues {
        *self.values.lock().unwrap()
    }
}

impl Drop for MockPowerRegistration {
    fn drop(&mut self) {
        let mut script = self.power.0.lock().unwrap();
        let active = match self.setting {
            Setting::Source => &mut script.active_source,
            Setting::Saver => &mut script.active_saver,
        };
        if active
            .as_ref()
            .is_some_and(|values| Arc::ptr_eq(values, &self.values))
        {
            active.take();
        }
    }
}

async fn run_power(
    inputs: WindowsPowerInputs,
    clock: BackgroundExecutor,
    sender: Sender,
    commands: Requests,
    mut requests: mpsc::UnboundedReceiver<Command>,
) {
    inputs.0.lock().unwrap().requests = Some(commands);
    let mut observation = PowerObservation::new(clock.now());
    let mut wake = false;
    loop {
        if let Some(readings) = observation.update(
            clock.now(),
            wake,
            true,
            |setting| inputs.register(setting),
            || inputs.0.lock().unwrap().status,
        ) {
            // Fails only when the receiver has gone.
            sender.unbounded_send(Signal::Readings(readings)).ok();
        }
        match next_command(&clock, observation.next(), &mut requests).await {
            Some(command) => wake = matches!(command, Command::Wake),
            None => return,
        }
    }
}

async fn next_command(
    clock: &BackgroundExecutor,
    at: Option<Instant>,
    requests: &mut mpsc::UnboundedReceiver<Command>,
) -> Option<Command> {
    let Some(at) = at else {
        return requests.next().await;
    };
    match future::select(
        requests.next(),
        clock.timer(at.saturating_duration_since(clock.now())),
    )
    .await
    {
        future::Either::Left((command, _)) => command,
        future::Either::Right(_) => Some(Command::Read),
    }
}
