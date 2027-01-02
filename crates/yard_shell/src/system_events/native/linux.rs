use super::*;
use crate::system_events::system_events_parsers::{
    parse_network_manager_status, parse_power_profile_saver, parse_upower_on_battery,
};
use futures::{FutureExt as _, future, pin_mut, select, stream::FuturesUnordered};
use gpui::BackgroundExecutor;
use std::time::{Duration, Instant};
use tracing::instrument::WithSubscriber as _;
use zbus::{
    Connection, MatchRule, Message, MessageStream, connection::Builder, message::Type,
    zvariant::OwnedValue,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Provider {
    Power,
    Profiles,
    LegacyProfiles,
    Network,
    Login,
}

impl Provider {
    const ALL: [Self; 5] = [
        Self::Power,
        Self::Profiles,
        Self::LegacyProfiles,
        Self::Network,
        Self::Login,
    ];

    fn address(self) -> (&'static str, &'static str) {
        match self {
            Self::Power => ("org.freedesktop.UPower", "/org/freedesktop/UPower"),
            Self::Profiles => (
                "org.freedesktop.UPower.PowerProfiles",
                "/org/freedesktop/UPower/PowerProfiles",
            ),
            Self::LegacyProfiles => ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles"),
            Self::Network => (
                "org.freedesktop.NetworkManager",
                "/org/freedesktop/NetworkManager",
            ),
            Self::Login => ("org.freedesktop.login1", "/org/freedesktop/login1"),
        }
    }
}

const BUS: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const LOGIN_INTERFACE: &str = "org.freedesktop.login1.Manager";

pub(super) struct Worker {
    task: Option<Task<()>>,
    shutdown: Option<oneshot::Sender<()>>,
    completed: oneshot::Receiver<()>,
    refresh: RefCell<mpsc::Sender<()>>,
}

impl Worker {
    pub(super) fn start(cx: &App, _backend: &SystemEventsBackend, sender: Sender) -> Self {
        #[cfg(any(test, feature = "test-support"))]
        let address = cx
            .is_test()
            .then(|| _backend.linux_address())
            .flatten()
            .map(str::to_owned);
        #[cfg(not(any(test, feature = "test-support")))]
        let address: Option<String> = None;
        let (refresh, requests) = mpsc::channel(0);
        let (shutdown, stop) = oneshot::channel();
        let (done, completed) = oneshot::channel();
        let executor = cx.background_executor().clone();
        let task = cx.background_executor().spawn(async move {
            // zbus traces can carry raw names, paths and message bodies.
            run(address.as_deref(), sender, requests, stop, executor)
                .with_subscriber(tracing::subscriber::NoSubscriber::default())
                .await;
            // Fails only when the caller stopped waiting.
            done.send(()).ok();
        });
        Self {
            task: Some(task),
            shutdown: Some(shutdown),
            completed,
            refresh: RefCell::new(refresh),
        }
    }

    pub(super) fn refresh(&self) {
        // One signal is sufficient while the worker has not drained the slot.
        self.refresh.borrow_mut().try_send(()).ok();
    }

    pub(super) fn stop(mut self) -> oneshot::Receiver<()> {
        if let Some(shutdown) = self.shutdown.take() {
            // Fails only when the worker already exited.
            shutdown.send(()).ok();
        }
        if let Some(task) = self.task.take() {
            task.detach();
        }
        self.completed
    }
}

async fn run(
    address: Option<&str>,
    sender: Sender,
    mut refresh: mpsc::Receiver<()>,
    stop: oneshot::Receiver<()>,
    executor: BackgroundExecutor,
) {
    let mut stop = stop.fuse();
    loop {
        let connect = connect(address);
        pin_mut!(connect);
        let result = select! {
            result = connect.fuse() => result.ok(),
            _ = executor.timer(DEADLINE).fuse() => None,
            _ = stop => return,
        };
        if let Some(connection) = result {
            let stopping = {
                let io = async {
                    loop {
                        connection.executor().tick().await;
                    }
                };
                let observe = observe(&connection, &sender, &mut refresh, &executor);
                pin_mut!(io, observe);
                select! {
                    _ = io.fuse() => false,
                    _ = observe.fuse() => false,
                    _ = stop => true,
                }
            };
            // Fails only if the D-Bus connection is already closed.
            connection.close().await.ok();
            if stopping {
                return;
            }
        }
        // Fails only when the receiver has gone.
        sender.unbounded_send(Signal::SleepSourceChanged).ok();
        if sender
            .unbounded_send(Signal::Readings(unavailable()))
            .is_err()
        {
            return;
        }
        select! {
            _ = executor.timer(Duration::from_secs(2)).fuse() => {},
            _ = stop => return,
        }
    }
}

async fn connect(address: Option<&str>) -> zbus::Result<Connection> {
    let builder = match address {
        Some(address) => Builder::address(address)?,
        None => Builder::system()?,
    };
    builder
        .internal_executor(false)
        .method_timeout(DEADLINE)
        .build()
        .await
}

#[derive(Default)]
struct Observation {
    owner_match: bool,
    signal_match: bool,
    dirty: bool,
    in_flight: bool,
    epoch: u64,
    retry_at: Option<Instant>,
}

enum Outcome {
    Registered {
        owner_match: bool,
        signal_match: bool,
    },
    Power(Option<PowerSource>),
    Saver(Option<bool>),
    Network(Option<NetworkStatus>),
    Login(Option<String>),
}

async fn observe(
    connection: &Connection,
    sender: &Sender,
    refresh: &mut mpsc::Receiver<()>,
    executor: &BackgroundExecutor,
) {
    // The bus applies the provider match rules. Drain its single queue while any
    // registration or property call is pending, including during the first read.
    let mut messages = MessageStream::from(connection);
    let mut calls = FuturesUnordered::new();
    let mut observations = Provider::ALL.map(|_| Observation::default());
    let mut login_owner = None;
    let mut profiles = [SystemReading::Pending; 2];

    loop {
        let now = executor.now();
        for (provider, observation) in Provider::ALL.into_iter().zip(&mut observations) {
            if observation.in_flight {
                continue;
            }
            let registered = observation.owner_match && observation.signal_match;
            if !registered || observation.dirty {
                if observation.retry_at.is_some_and(|retry| retry > now) {
                    continue;
                }
                observation.in_flight = true;
                observation.dirty = false;
                observation.retry_at = None;
                let (owner_match, signal_match, epoch) = (
                    observation.owner_match,
                    observation.signal_match,
                    observation.epoch,
                );
                calls.push(async move {
                    let outcome = if registered {
                        read(connection, provider).await
                    } else {
                        register(connection, provider, owner_match, signal_match).await
                    };
                    (provider, epoch, outcome)
                });
            }
        }

        let next_retry = observations
            .iter()
            .filter_map(|observation| observation.retry_at)
            .min();
        let retry = async {
            if let Some(at) = next_retry {
                executor
                    .timer(at.saturating_duration_since(executor.now()))
                    .await;
            } else {
                future::pending::<()>().await;
            }
        };
        pin_mut!(retry);
        select! {
            _ = retry.fuse() => {},
            request = refresh.next().fuse() => {
                if request.is_none() { return; }
                for observation in &mut observations {
                    observation.dirty = true;
                    if observation.owner_match && observation.signal_match {
                        observation.retry_at = None;
                    }
                }
            },
            message = messages.next().fuse() => {
                let Some(Ok(message)) = message else { return };
                if let Some((provider, new_owner)) = owner_change(&message) {
                    let observation = &mut observations[provider as usize];
                    observation.epoch += 1;
                    observation.dirty = true;
                    if observation.owner_match && observation.signal_match {
                        observation.retry_at = None;
                    }
                    if provider == Provider::Login {
                        // Fails only when the receiver has gone.
                        sender.unbounded_send(Signal::SleepSourceChanged).ok();
                        login_owner = (!new_owner.is_empty()).then_some(new_owner);
                        if observation.owner_match && observation.signal_match {
                            publish(sender, Outcome::Login(login_owner.clone()), &mut profiles, provider);
                        }
                    } else if new_owner.is_empty() {
                        publish(sender, unavailable_outcome(provider), &mut profiles, provider);
                    }
                } else if let Some(provider) = changed_properties(&message) {
                    let observation = &mut observations[provider as usize];
                    observation.dirty = true;
                    if observation.owner_match && observation.signal_match {
                        observation.retry_at = None;
                    }
                } else if let Some(asleep) = sleep_signal(&message, login_owner.as_deref()) {
                    let observation = &observations[Provider::Login as usize];
                    if observation.owner_match && observation.signal_match {
                        let event = if asleep { SystemEvent::WillSleep } else { SystemEvent::DidWake };
                        // Fails only when the receiver has gone.
                        sender.unbounded_send(Signal::Event(event)).ok();
                    }
                }
            },
            result = async {
                if calls.is_empty() { future::pending().await } else { calls.next().await }
            }.fuse() => {
                let Some((provider, epoch, outcome)) = result else { return };
                let observation = &mut observations[provider as usize];
                observation.in_flight = false;
                if let Outcome::Registered { owner_match, signal_match } = outcome {
                    observation.owner_match = owner_match;
                    observation.signal_match = signal_match;
                    if owner_match && signal_match {
                        observation.dirty = true;
                    } else {
                        observation.retry_at = Some(executor.now() + RETRY);
                        publish(sender, unavailable_outcome(provider), &mut profiles, provider);
                    }
                } else if epoch == observation.epoch {
                    if let Outcome::Login(owner) = &outcome {
                        if login_owner.is_some() && login_owner != *owner {
                            // Fails only when the receiver has gone.
                            sender.unbounded_send(Signal::SleepSourceChanged).ok();
                        }
                        login_owner.clone_from(owner);
                    }
                    if outcome.unavailable() && !observation.dirty {
                        observation.retry_at = Some(executor.now() + RETRY);
                        observation.dirty = true;
                    }
                    publish(sender, outcome, &mut profiles, provider);
                }
            },
        }
    }
}

impl Outcome {
    fn unavailable(&self) -> bool {
        match self {
            Self::Power(value) => value.is_none(),
            Self::Saver(value) => value.is_none(),
            Self::Network(value) => value.is_none(),
            Self::Login(value) => value.is_none(),
            Self::Registered { .. } => false,
        }
    }
}

fn unavailable_outcome(provider: Provider) -> Outcome {
    match provider {
        Provider::Power => Outcome::Power(None),
        Provider::Profiles | Provider::LegacyProfiles => Outcome::Saver(None),
        Provider::Network => Outcome::Network(None),
        Provider::Login => Outcome::Login(None),
    }
}

fn publish(
    sender: &Sender,
    outcome: Outcome,
    profiles: &mut [SystemReading<bool>; 2],
    provider: Provider,
) {
    let mut readings = Readings::default();
    match outcome {
        Outcome::Power(value) => readings.power_source = Some(value.into()),
        Outcome::Saver(value) => {
            profiles[usize::from(provider == Provider::LegacyProfiles)] = value.into();
            let reading = match profiles[0] {
                SystemReading::Unavailable => profiles[1],
                preferred => preferred,
            };
            if reading == SystemReading::Pending {
                return;
            }
            readings.power_saver = Some(reading);
        }
        Outcome::Network(value) => readings.network = Some(value.into()),
        Outcome::Login(owner) => readings.sleep_events = Some(owner.as_ref().map(|_| ()).into()),
        Outcome::Registered { .. } => return,
    }
    // Fails only when the receiver has gone.
    sender.unbounded_send(Signal::Readings(readings)).ok();
}

async fn register(
    connection: &Connection,
    provider: Provider,
    owner_match: bool,
    signal_match: bool,
) -> Outcome {
    let (name, path) = provider.address();
    let owner = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(BUS)
        .unwrap()
        .path(BUS_PATH)
        .unwrap()
        .interface(BUS)
        .unwrap()
        .member("NameOwnerChanged")
        .unwrap()
        .arg(0, name)
        .unwrap()
        .build();
    let signal = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(name)
        .unwrap()
        .path(path)
        .unwrap();
    let signal = if provider == Provider::Login {
        signal
            .interface(LOGIN_INTERFACE)
            .unwrap()
            .member("PrepareForSleep")
            .unwrap()
    } else {
        signal
            .interface(PROPERTIES)
            .unwrap()
            .member("PropertiesChanged")
            .unwrap()
            .arg(0, name)
            .unwrap()
    }
    .build();
    let add = |rule| async move {
        connection
            .call_method(Some(BUS), BUS_PATH, Some(BUS), "AddMatch", &rule)
            .await
            .is_ok()
    };
    let (owner_match, signal_match) =
        futures::join!(async { owner_match || add(owner).await }, async {
            signal_match || add(signal).await
        },);
    Outcome::Registered {
        owner_match,
        signal_match,
    }
}

fn owner_change(message: &Message) -> Option<(Provider, String)> {
    let header = message.header();
    if header.message_type() != Type::Signal
        || header.sender()?.as_str() != BUS
        || header.interface()?.as_str() != BUS
        || header.path()?.as_str() != BUS_PATH
        || header.member()?.as_str() != "NameOwnerChanged"
    {
        return None;
    }
    let body = message.body();
    let (name, _, new_owner): (&str, &str, String) = body.deserialize().ok()?;
    Provider::ALL
        .into_iter()
        .find(|provider| provider.address().0 == name)
        .map(|provider| (provider, new_owner))
}

fn changed_properties(message: &Message) -> Option<Provider> {
    let header = message.header();
    if header.message_type() != Type::Signal
        || header.destination().is_some()
        || header.interface()?.as_str() != PROPERTIES
        || header.member()?.as_str() != "PropertiesChanged"
    {
        return None;
    }
    let path = header.path()?.as_str();
    Provider::ALL
        .into_iter()
        .find(|provider| provider.address().1 == path && *provider != Provider::Login)
}

fn sleep_signal(message: &Message, owner: Option<&str>) -> Option<bool> {
    let header = message.header();
    if header.message_type() != Type::Signal
        || header.destination().is_some()
        || header.path()?.as_str() != Provider::Login.address().1
        || header.interface()?.as_str() != LOGIN_INTERFACE
        || header.member()?.as_str() != "PrepareForSleep"
        || owner.is_some_and(|owner| {
            header
                .sender()
                .is_none_or(|sender| sender.as_str() != owner)
        })
    {
        return None;
    }
    let (asleep,) = message.body().deserialize::<(bool,)>().ok()?;
    Some(asleep)
}

async fn read(connection: &Connection, provider: Provider) -> Outcome {
    let (name, path) = provider.address();
    match provider {
        Provider::Power | Provider::Profiles | Provider::LegacyProfiles => {
            let property = if provider == Provider::Power {
                "OnBattery"
            } else {
                "ActiveProfile"
            };
            let value = connection
                .call_method(Some(name), path, Some(PROPERTIES), "Get", &(name, property))
                .await
                .ok()
                .and_then(|reply| reply.body().deserialize::<OwnedValue>().ok());
            if provider == Provider::Power {
                Outcome::Power(
                    value
                        .and_then(|value| bool::try_from(value).ok())
                        .map(parse_upower_on_battery),
                )
            } else {
                Outcome::Saver(value.and_then(|value| {
                    value
                        .downcast_ref::<&str>()
                        .ok()
                        .and_then(parse_power_profile_saver)
                }))
            }
        }
        Provider::Network => {
            // A single snapshot keeps the state and connectivity check in the same reply.
            let value = async {
                let reply = connection
                    .call_method(Some(name), path, Some(PROPERTIES), "GetAll", &(name,))
                    .await
                    .ok()?;
                let values = reply
                    .body()
                    .deserialize::<std::collections::HashMap<String, OwnedValue>>()
                    .ok()?;
                let state = values.get("State")?.downcast_ref::<u32>().ok()?;
                let check = values.get("Connectivity")?.downcast_ref::<u32>().ok()?;
                parse_network_manager_status(state, check)
            }
            .await;
            Outcome::Network(value)
        }
        Provider::Login => {
            let owner = connection
                .call_method(Some(BUS), BUS_PATH, Some(BUS), "GetNameOwner", &(name,))
                .await
                .ok()
                .and_then(|reply| reply.body().deserialize::<String>().ok());
            Outcome::Login(owner)
        }
    }
}
