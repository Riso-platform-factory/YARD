use super::{
    path_monitor::{PathDelivery, PathObservation},
    *,
};
use crate::system_events::system_events_parsers::{
    parse_macos_path_status, parse_macos_power_source,
};
use block2::{DynBlock, RcBlock};
use dispatch2::DispatchQueue;
use objc2::{rc::autoreleasepool, runtime::NSObjectProtocol, sel};
use objc2_core_foundation::{
    CFRetained, CFRunLoop, CFRunLoopSource, CFRunLoopSourceContext, CFString, CFType,
    kCFRunLoopDefaultMode,
};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSProcessInfo,
    NSProcessInfoPowerStateDidChangeNotification,
};
use std::{
    ffi::c_void,
    ptr::NonNull,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
    thread,
};

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSCopyPowerSourcesInfo() -> Option<CFRetained<CFType>>;
    fn IOPSGetProvidingPowerSourceType(info: &CFType) -> Option<&CFString>;
    fn IOPSNotificationCreateRunLoopSource(
        callback: extern "C" fn(*const c_void),
        context: *const c_void,
    ) -> Option<CFRetained<CFRunLoopSource>>;
}

#[repr(C)]
struct NwMonitor {
    _private: [u8; 0],
}

#[repr(C)]
struct NwPath {
    _private: [u8; 0],
}

#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_path_monitor_create() -> Option<NonNull<NwMonitor>>;
    fn nw_path_monitor_set_queue(monitor: NonNull<NwMonitor>, queue: &DispatchQueue);
    fn nw_path_monitor_set_update_handler(
        monitor: NonNull<NwMonitor>,
        handler: &DynBlock<dyn Fn(NonNull<c_void>)>,
    );
    fn nw_path_monitor_start(monitor: NonNull<NwMonitor>);
    fn nw_path_monitor_cancel(monitor: NonNull<NwMonitor>);
    fn nw_path_get_status(path: NonNull<NwPath>) -> i32;
}

unsafe extern "C" {
    fn os_release(object: NonNull<NwMonitor>);
}

const POWER: u8 = 1;
const SAVER: u8 = 2;
const WAKE: u8 = 4;
const STOP: u8 = 8;

struct RunLoopWake {
    run_loop: CFRetained<CFRunLoop>,
    source: CFRetained<CFRunLoopSource>,
}

// Core Foundation allows signalling a source and waking a loop from another thread.
unsafe impl Send for RunLoopWake {}

#[derive(Default)]
struct Control {
    flags: AtomicU8,
    wake: Mutex<Option<RunLoopWake>>,
}

impl Control {
    fn signal(&self, flags: u8) {
        self.flags.fetch_or(flags, Ordering::Release);
        if let Some(wake) = self.wake.lock().unwrap().as_ref() {
            wake.source.signal();
            wake.run_loop.wake_up();
        }
    }
}

pub(super) struct Worker {
    control: Arc<Control>,
    completed: Option<oneshot::Receiver<()>>,
}

impl Worker {
    pub(super) fn start(cx: &App, _: &SystemEventsBackend, sender: Sender) -> Self {
        let control = Arc::new(Control::default());
        let worker_control = control.clone();
        let worker_sender = sender.clone();
        let clock = cx.background_executor().clone();
        let (done, completed) = oneshot::channel();
        if let Err(error) = thread::Builder::new()
            .name("yard-system-events".into())
            .spawn(move || {
                run(&worker_control, &worker_sender, &clock);
                // Fails only when the caller stopped waiting.
                done.send(()).ok();
            })
        {
            log::warn!("could not start system events thread ({:?})", error.kind());
            // Fails only when the receiver has gone.
            sender.unbounded_send(Signal::Readings(unavailable())).ok();
        }
        Self {
            control,
            completed: Some(completed),
        }
    }

    pub(super) fn refresh(&self) {
        self.control.signal(WAKE);
    }

    pub(super) fn stop(mut self) -> oneshot::Receiver<()> {
        self.control.signal(STOP);
        self.completed.take().unwrap()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.control.signal(STOP);
    }
}

extern "C" fn power_changed(context: *const c_void) {
    // The run loop source is invalidated before the last owning Arc is dropped.
    let control = unsafe { &*context.cast::<Control>() };
    control.flags.fetch_or(POWER, Ordering::Release);
}

unsafe extern "C-unwind" fn wake_worker(_: *mut c_void) {}

fn read_power() -> SystemReading<PowerSource> {
    // IOKit returns the name borrowed from the retained snapshot.
    let source = unsafe {
        IOPSCopyPowerSourcesInfo().and_then(|info| {
            let name = IOPSGetProvidingPowerSourceType(&info)?;
            parse_macos_power_source(&name.to_string())
        })
    };
    source.into()
}

fn read_saver() -> SystemReading<bool> {
    let process = NSProcessInfo::processInfo();
    process
        .respondsToSelector(sel!(isLowPowerModeEnabled))
        .then(|| process.isLowPowerModeEnabled())
        .into()
}

fn run(control: &Arc<Control>, sender: &Sender, clock: &gpui::BackgroundExecutor) {
    autoreleasepool(|_| {
        let (Some(run_loop), Some(mode)) = (CFRunLoop::current(), unsafe { kCFRunLoopDefaultMode })
        else {
            log::warn!("system events thread has no run loop");
            // Fails only when the receiver has gone.
            sender.unbounded_send(Signal::Readings(unavailable())).ok();
            return;
        };
        let mut context = CFRunLoopSourceContext {
            version: 0,
            info: std::ptr::null_mut(),
            retain: None,
            release: None,
            copyDescription: None,
            equal: None,
            hash: None,
            schedule: None,
            cancel: None,
            perform: Some(wake_worker),
        };
        // The wake source carries no callback data.
        let Some(wake_source) = (unsafe { CFRunLoopSource::new(None, 0, &mut context) }) else {
            log::warn!("could not create system events wake source");
            // Fails only when the receiver has gone.
            sender.unbounded_send(Signal::Readings(unavailable())).ok();
            return;
        };
        run_loop.add_source(Some(&wake_source), Some(mode));
        *control.wake.lock().unwrap() = Some(RunLoopWake {
            run_loop: run_loop.clone(),
            source: wake_source.clone(),
        });

        let center = NSNotificationCenter::defaultCenter();
        let observer_control = control.clone();
        let block = RcBlock::new(move |_: NonNull<NSNotification>| observer_control.signal(SAVER));
        let queue = DispatchQueue::new("yard.system-events.network", None);
        let mut power = None;
        let mut saver = None;
        let mut retry_power = clock.now();
        let mut retry_saver = retry_power;
        let mut network = PathObservation::new(retry_power);

        while !sender.is_closed() {
            let dirty = control.flags.swap(0, Ordering::AcqRel);
            if dirty & STOP != 0 {
                break;
            }
            autoreleasepool(|_| {
                let now = clock.now();
                let mut readings = Readings::default();
                if power
                    .as_ref()
                    .is_some_and(|source: &CFRetained<CFRunLoopSource>| !source.is_valid())
                {
                    power.take();
                    retry_power = now + RETRY;
                    readings.power_source = Some(SystemReading::Unavailable);
                }
                if power.is_none() && now >= retry_power {
                    // The source runs on this thread and the control outlives its registration.
                    power = unsafe {
                        IOPSNotificationCreateRunLoopSource(
                            power_changed,
                            Arc::as_ptr(control).cast(),
                        )
                    }
                    .filter(|source| {
                        run_loop.add_source(Some(source), Some(mode));
                        run_loop.contains_source(Some(source), Some(mode))
                    });
                    readings.power_source = Some(
                        power
                            .as_ref()
                            .map_or(SystemReading::Unavailable, |_| read_power()),
                    );
                    retry_power = now + RETRY;
                } else if power.is_some() && dirty & (POWER | WAKE) != 0 {
                    readings.power_source = Some(read_power());
                }

                if saver.is_none() && now >= retry_saver {
                    let process = NSProcessInfo::processInfo();
                    if process.respondsToSelector(sel!(isLowPowerModeEnabled)) {
                        // The center copies the block and returns the retained observer token.
                        saver = Some(unsafe {
                            center.addObserverForName_object_queue_usingBlock(
                                Some(NSProcessInfoPowerStateDidChangeNotification),
                                None,
                                None,
                                &block,
                            )
                        });
                    }
                    readings.power_saver = Some(
                        saver
                            .as_ref()
                            .map_or(SystemReading::Unavailable, |_| read_saver()),
                    );
                    retry_saver = now + RETRY;
                } else if saver.is_some() && dirty & (SAVER | WAKE) != 0 {
                    readings.power_saver = Some(read_saver());
                }

                readings.network = network.update(now, dirty & WAKE != 0, sender, |delivery| {
                    PathMonitor::start(&queue, delivery, control)
                });
                if readings.power_source.is_some()
                    || readings.power_saver.is_some()
                    || readings.network.is_some()
                {
                    // Fails only when the receiver has gone.
                    sender.unbounded_send(Signal::Readings(readings)).ok();
                }
            });
            let next = [
                power.is_none().then_some(retry_power),
                saver.is_none().then_some(retry_saver),
                network.next(),
            ]
            .into_iter()
            .flatten()
            .min();
            let wait = next.map_or(60.0, |at| {
                at.saturating_duration_since(clock.now()).as_secs_f64()
            });
            CFRunLoop::run_in_mode(Some(mode), wait, true);
        }

        drop(network);
        if let Some(source) = power {
            source.invalidate();
        }
        if let Some(observer) = saver {
            // The token came from this center and is still retained.
            unsafe { center.removeObserver(observer.as_ref()) };
        }
        control.wake.lock().unwrap().take();
        wake_source.invalidate();
    });
}

struct PathMonitor(NonNull<NwMonitor>);

impl PathMonitor {
    fn start(
        queue: &DispatchQueue,
        delivery: Arc<PathDelivery>,
        control: &Arc<Control>,
    ) -> Option<Self> {
        // Network owns the path during its callback. The monitor is retained until Drop.
        let monitor = unsafe { nw_path_monitor_create() }?;
        let control = control.clone();
        let block = RcBlock::new(move |path: NonNull<c_void>| {
            let status = parse_macos_path_status(unsafe { nw_path_get_status(path.cast()) });
            if delivery.publish(status) {
                control.signal(0);
            }
        });
        // Network copies the block and retains its serial callback queue.
        unsafe {
            nw_path_monitor_set_queue(monitor, queue);
            nw_path_monitor_set_update_handler(monitor, &block);
            nw_path_monitor_start(monitor);
        }
        Some(Self(monitor))
    }
}

impl Drop for PathMonitor {
    fn drop(&mut self) {
        // The delivery gate has closed. Release the create-rule reference.
        unsafe {
            nw_path_monitor_cancel(self.0);
            os_release(self.0);
        }
    }
}
