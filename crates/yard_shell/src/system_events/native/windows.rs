use super::{
    windows_power::{self, PowerObservation, PowerValues, Setting},
    *,
};
use crate::system_events::system_events_parsers::{
    parse_windows_nlm_connectivity, parse_windows_power_saver_payload,
    parse_windows_power_source_payload,
};
use ::windows::{
    Win32::{
        Foundation::{ERROR_SUCCESS, HANDLE},
        Networking::NetworkListManager::{
            INetworkListManager, INetworkListManagerEvents, INetworkListManagerEvents_Impl,
            NLM_CONNECTIVITY, NetworkListManager,
        },
        System::{
            Com::{
                CLSCTX_ALL, COINIT_MULTITHREADED, CoCancelCall, CoCreateInstance,
                CoDisableCallCancellation, CoEnableCallCancellation, CoInitializeEx,
                CoUninitialize, IConnectionPoint, IConnectionPointContainer,
            },
            Power::{
                DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, GetSystemPowerStatus, HPOWERNOTIFY,
                POWERBROADCAST_SETTING, PowerSettingRegisterNotification,
                PowerSettingUnregisterNotification, SYSTEM_POWER_STATUS,
            },
            SystemServices::{GUID_ACDC_POWER_SOURCE, GUID_POWER_SAVING_STATUS},
            Threading::GetCurrentThreadId,
        },
        UI::WindowsAndMessaging::{DEVICE_NOTIFY_CALLBACK, PBT_POWERSETTINGCHANGE},
    },
    core::{Interface, implement},
};
use futures::future;
use gpui::BackgroundExecutor;
use std::{
    ffi::c_void,
    slice,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
        mpsc as sync_channel,
    },
    thread,
    time::Instant,
};

const REFRESH: u8 = 1;
const CHANGED: u8 = 2;
const STOP: u8 = 4;

struct Commands {
    flags: AtomicU8,
    notify: sync_channel::SyncSender<()>,
}

impl Commands {
    fn new() -> (Arc<Self>, sync_channel::Receiver<()>) {
        let (notify, receiver) = sync_channel::sync_channel(1);
        (
            Arc::new(Self {
                flags: AtomicU8::new(0),
                notify,
            }),
            receiver,
        )
    }

    fn signal(&self, flags: u8) {
        self.flags.fetch_or(flags, Ordering::Release);
        // One signal is sufficient while the worker has not drained the slot.
        self.notify.try_send(()).ok();
    }

    fn take(&self) -> u8 {
        // Keep STOP set so a call that finishes during quit cannot start another.
        self.flags.fetch_and(STOP, Ordering::AcqRel)
    }

    fn stopped(&self) -> bool {
        self.flags.load(Ordering::Acquire) & STOP != 0
    }
}

pub(super) struct Worker {
    power: Arc<Commands>,
    network: Arc<Commands>,
    calls: Arc<NetworkCalls>,
    completed: Option<oneshot::Receiver<()>>,
}

impl Worker {
    pub(super) fn start(cx: &App, _: &SystemEventsBackend, sender: Sender) -> Self {
        let (power, power_requests) = Commands::new();
        let (network, network_requests) = Commands::new();
        let executor = cx.background_executor().clone();
        let calls = Arc::new(NetworkCalls {
            executor: executor.clone(),
            active: Mutex::new(None),
        });

        let (power_done, power_complete) = oneshot::channel();
        let power_control = power.clone();
        let power_sender = sender.clone();
        let power_clock = executor.clone();
        if let Err(error) = thread::Builder::new()
            .name("yard-system-power".into())
            .spawn(move || {
                run_power(&power_control, &power_requests, &power_sender, &power_clock);
                // Fails only when the caller stopped waiting.
                power_done.send(()).ok();
            })
        {
            log::warn!("could not start system power thread ({:?})", error.kind());
            // Fails only when the receiver has gone.
            sender
                .unbounded_send(Signal::Readings(Readings {
                    power_source: Some(SystemReading::Unavailable),
                    power_saver: Some(SystemReading::Unavailable),
                    ..Readings::default()
                }))
                .ok();
        }

        let (network_done, network_complete) = oneshot::channel();
        let network_control = network.clone();
        let network_sender = sender.clone();
        let network_calls = calls.clone();
        if let Err(error) = thread::Builder::new()
            .name("yard-system-network".into())
            .spawn(move || {
                run_network(
                    &network_control,
                    &network_requests,
                    &network_sender,
                    &network_calls,
                );
                // Fails only when the caller stopped waiting.
                network_done.send(()).ok();
            })
        {
            log::warn!("could not start system network thread ({:?})", error.kind());
            publish_network(&sender, None);
        }

        let (done, completed) = oneshot::channel();
        executor
            .spawn(async move {
                let _joined = future::join(power_complete, network_complete).await;
                // Fails only when the caller stopped waiting.
                done.send(()).ok();
            })
            .detach();
        Self {
            power,
            network,
            calls,
            completed: Some(completed),
        }
    }

    pub(super) fn refresh(&self) {
        self.power.signal(REFRESH);
        self.network.signal(REFRESH);
    }

    pub(super) fn stop(mut self) -> oneshot::Receiver<()> {
        self.request_stop();
        self.completed.take().unwrap()
    }

    fn request_stop(&self) {
        self.power.signal(STOP);
        self.network.signal(STOP);
        let calls = self.calls.clone();
        self.calls
            .executor
            .spawn(async move {
                calls.cancel();
            })
            .detach();
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if self.completed.is_some() {
            self.request_stop();
        }
    }
}

struct PowerCallback {
    commands: Arc<Commands>,
    values: Mutex<PowerValues>,
}

unsafe extern "system" fn power_changed(
    context: *const c_void,
    kind: u32,
    data: *const c_void,
) -> u32 {
    if kind != PBT_POWERSETTINGCHANGE || data.is_null() {
        return 0;
    }

    // The registration retains the context until cancellation. The payload is owned by Windows
    // and is readable only during the callback.
    unsafe {
        let callback = &*context.cast::<PowerCallback>();
        let data = data.cast::<POWERBROADCAST_SETTING>();
        let setting = std::ptr::addr_of!((*data).PowerSetting).read();
        let length = std::ptr::addr_of!((*data).DataLength).read();
        let payload = if length == 4 {
            slice::from_raw_parts(std::ptr::addr_of!((*data).Data).cast(), 4)
        } else {
            &[]
        };
        let mut values = callback.values.lock().unwrap();
        if setting == GUID_ACDC_POWER_SOURCE {
            values.source = Some(parse_windows_power_source_payload(payload));
        } else if setting == GUID_POWER_SAVING_STATUS {
            values.saver = Some(parse_windows_power_saver_payload(payload));
        }
        callback.commands.signal(CHANGED);
    }
    0
}

struct PowerRegistration {
    handle: HPOWERNOTIFY,
    callback: Arc<PowerCallback>,
}

impl PowerRegistration {
    fn new(guid: &::windows::core::GUID, commands: &Arc<Commands>) -> Option<Self> {
        let callback = Arc::new(PowerCallback {
            commands: commands.clone(),
            values: Mutex::default(),
        });
        let mut parameters = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(power_changed),
            Context: Arc::as_ptr(&callback).cast_mut().cast(),
        };
        let mut handle = std::ptr::null_mut();
        // Windows copies the parameters and delivers the current value after registration.
        let result = unsafe {
            PowerSettingRegisterNotification(
                guid,
                DEVICE_NOTIFY_CALLBACK,
                HANDLE(std::ptr::from_mut(&mut parameters).cast()),
                &mut handle,
            )
        };
        (result == ERROR_SUCCESS).then(|| Self {
            handle: HPOWERNOTIFY(handle as isize),
            callback,
        })
    }
}

impl Drop for PowerRegistration {
    fn drop(&mut self) {
        if unsafe { PowerSettingUnregisterNotification(self.handle) } != ERROR_SUCCESS {
            // Keep the callback valid if Windows has not removed the registration.
            std::mem::forget(self.callback.clone());
        }
    }
}

impl windows_power::Registration for PowerRegistration {
    fn values(&self) -> PowerValues {
        *self.callback.values.lock().unwrap()
    }
}

fn run_power(
    control: &Arc<Commands>,
    requests: &sync_channel::Receiver<()>,
    sender: &Sender,
    clock: &BackgroundExecutor,
) {
    let mut observation = PowerObservation::new(clock.now());
    loop {
        let dirty = control.take();
        if dirty & STOP != 0 || sender.is_closed() {
            return;
        }
        let readings = observation.update(
            clock.now(),
            dirty & REFRESH != 0,
            dirty & CHANGED != 0,
            |setting| {
                let guid = match setting {
                    Setting::Source => &GUID_ACDC_POWER_SOURCE,
                    Setting::Saver => &GUID_POWER_SAVING_STATUS,
                };
                PowerRegistration::new(guid, control)
            },
            || {
                let mut status = SYSTEM_POWER_STATUS::default();
                unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
                Some((
                    status.ACLineStatus,
                    status.BatteryFlag,
                    status.SystemStatusFlag,
                ))
            },
        );
        if let Some(readings) = readings {
            // Fails only when the receiver has gone.
            sender.unbounded_send(Signal::Readings(readings)).ok();
        }
        wait(requests, observation.next(), clock);
    }
}

fn wait(requests: &sync_channel::Receiver<()>, retry: Option<Instant>, clock: &BackgroundExecutor) {
    if let Some(retry) = retry {
        // Timeout or closed sender simply wakes the retry loop.
        requests
            .recv_timeout(retry.saturating_duration_since(clock.now()))
            .ok();
    } else {
        // Fails only when the sender dropped during shutdown.
        requests.recv().ok();
    }
}

#[implement(INetworkListManagerEvents)]
struct ConnectivityObserver(Arc<Commands>);

impl INetworkListManagerEvents_Impl for ConnectivityObserver_Impl {
    fn ConnectivityChanged(&self, _: NLM_CONNECTIVITY) -> ::windows::core::Result<()> {
        self.0.signal(CHANGED);
        Ok(())
    }
}

struct Network {
    manager: INetworkListManager,
    connection: IConnectionPoint,
    cookie: u32,
}

impl Network {
    fn start(commands: &Arc<Commands>) -> Option<Self> {
        // The callback only wakes the worker. All interface calls use its COM apartment.
        unsafe {
            let manager: INetworkListManager =
                CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL).ok()?;
            let container = manager.cast::<IConnectionPointContainer>().ok()?;
            let connection = container
                .FindConnectionPoint(&INetworkListManagerEvents::IID)
                .ok()?;
            let observer: INetworkListManagerEvents = ConnectivityObserver(commands.clone()).into();
            let cookie = connection.Advise(&observer).ok()?;
            Some(Self {
                manager,
                connection,
                cookie,
            })
        }
    }

    fn read(&self) -> Option<NetworkStatus> {
        let flags = unsafe { self.manager.GetConnectivity() }.ok()?.0;
        parse_windows_nlm_connectivity(flags as u32)
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        // Fails only if the event sink is already unadvised during Drop.
        unsafe { self.connection.Unadvise(self.cookie) }.ok();
    }
}

struct ComApartment {
    cancellation: bool,
}

impl ComApartment {
    fn start() -> Option<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .ok()?;
        Some(Self {
            cancellation: unsafe { CoEnableCallCancellation(None) }.is_ok(),
        })
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe {
            if self.cancellation {
                // CoUninitialize runs on the next line; failure has no further effect.
                CoDisableCallCancellation(None).ok();
            }
            CoUninitialize();
        }
    }
}

struct NetworkCalls {
    executor: BackgroundExecutor,
    active: Mutex<Option<(u32, Arc<()>)>>,
}

impl NetworkCalls {
    fn call<T>(
        self: &Arc<Self>,
        commands: &Commands,
        sender: &Sender,
        call: impl FnOnce() -> Option<T>,
    ) -> Option<T> {
        let token = Arc::new(());
        {
            let mut active = self.active.lock().unwrap();
            if commands.stopped() {
                return None;
            }
            *active = Some((unsafe { GetCurrentThreadId() }, token.clone()));
        }
        let watch = self.clone();
        let watched = token.clone();
        let sender = sender.clone();
        let deadline = self.executor.timer(DEADLINE);
        let watchdog = self.executor.spawn(async move {
            deadline.await;
            let mut active = watch.active.lock().unwrap();
            if active
                .as_ref()
                .is_some_and(|(_, token)| Arc::ptr_eq(token, &watched))
                && let Some((thread, _)) = active.take()
            {
                publish_network(&sender, None);
                // Fails only if the COM call already finished.
                unsafe { CoCancelCall(thread, 0) }.ok();
            }
        });

        let result = call();
        drop(watchdog);
        if self.active.lock().unwrap().take().is_some() && !commands.stopped() {
            result
        } else {
            None
        }
    }

    fn cancel(&self) {
        if let Some((thread, _)) = self.active.lock().unwrap().take() {
            // Fails only if the COM call already finished.
            unsafe { CoCancelCall(thread, 0) }.ok();
        }
    }
}

fn publish_network(sender: &Sender, value: Option<NetworkStatus>) {
    // Fails only when the receiver has gone.
    sender
        .unbounded_send(Signal::Readings(Readings {
            network: Some(value.into()),
            ..Readings::default()
        }))
        .ok();
}

fn run_network(
    commands: &Arc<Commands>,
    requests: &sync_channel::Receiver<()>,
    sender: &Sender,
    calls: &Arc<NetworkCalls>,
) {
    let mut apartment = None;
    let mut network = None;
    let mut retry = calls.executor.now();
    loop {
        let dirty = commands.take();
        if dirty & STOP != 0 || sender.is_closed() {
            return;
        }
        let now = calls.executor.now();
        if network.is_none() && now >= retry {
            if apartment.is_none() {
                apartment = ComApartment::start();
            }
            network = apartment
                .as_ref()
                .and_then(|_| calls.call(commands, sender, || Network::start(commands)));
            if network.is_none() {
                retry = calls.executor.now() + RETRY;
                publish_network(sender, None);
            }
        } else if dirty & (REFRESH | CHANGED) == 0 {
            wait(
                requests,
                network.is_none().then_some(retry),
                &calls.executor,
            );
            continue;
        }

        if let Some(subscription) = network.as_ref() {
            let reading = calls.call(commands, sender, || subscription.read());
            publish_network(sender, reading);
            if reading.is_none() {
                network.take();
                retry = calls.executor.now() + RETRY;
            }
        }
        wait(
            requests,
            network.is_none().then_some(retry),
            &calls.executor,
        );
    }
}
