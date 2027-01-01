use super::*;
use futures::channel::oneshot;

const RETRY: std::time::Duration = std::time::Duration::from_secs(60);
const DEADLINE: std::time::Duration = std::time::Duration::from_secs(5);

#[cfg(any(target_os = "macos", test, feature = "test-support"))]
mod path_monitor;
#[cfg(any(test, feature = "test-support"))]
pub(super) mod scripted;
#[cfg(any(windows, test, feature = "test-support"))]
mod windows_power;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use self::linux as platform;
#[cfg(target_os = "macos")]
use self::macos as platform;
#[cfg(windows)]
use self::windows as platform;

#[cfg(any(target_os = "macos", windows, test, feature = "test-support"))]
pub(super) fn gpui_callback(
    service: &Rc<Service>,
    backend: &SystemEventsBackend,
    event: SystemEvent,
) -> impl FnMut(&mut App) + 'static {
    let service = Rc::downgrade(service);
    let backend = backend.clone();
    move |cx| {
        if let Some(service) = service.upgrade() {
            service.event(event, &backend, cx);
        }
    }
}

pub(super) struct Registration {
    sender: Sender,
    _subscriptions: Vec<Subscription>,
    worker: Worker,
}

enum Worker {
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    Unsupported,
    #[cfg(any(test, feature = "test-support"))]
    Scripted(scripted::Worker),
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    Desktop(platform::Worker),
}

impl Registration {
    pub(super) fn start(
        cx: &App,
        _service: &Rc<Service>,
        backend: &SystemEventsBackend,
        sender: Sender,
    ) -> Self {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(driver) = backend.scripted_driver()
            && cx.is_test()
        {
            // Fails only when the receiver has gone.
            sender
                .unbounded_send(Signal::Readings(Readings {
                    display_events: Some(SystemReading::Unavailable),
                    ..Readings::default()
                }))
                .ok();
            return Self {
                sender: sender.clone(),
                _subscriptions: Vec::new(),
                worker: Worker::Scripted(scripted::Worker::start(cx, driver, sender)),
            };
        }
        let mut subscriptions = Vec::new();
        let display = display_capability(cx);
        if display == SystemReading::Available(()) {
            let sender = sender.clone();
            subscriptions.push(cx.observe_displays(move |event, _| {
                let event = match event {
                    gpui::DisplayEvent::Added(_) => SystemEvent::DisplayAdded,
                    gpui::DisplayEvent::Removed(_) => SystemEvent::DisplayRemoved,
                    gpui::DisplayEvent::Changed { changes, .. } => {
                        SystemEvent::DisplayChanged(DisplayChangeFlags {
                            bounds: changes.contains(gpui::DisplayChanges::BOUNDS),
                            refresh_rate: changes.contains(gpui::DisplayChanges::REFRESH_INTERVAL),
                        })
                    }
                    _ => return,
                };
                // Fails only when the receiver has gone.
                sender.unbounded_send(Signal::Event(event)).ok();
            }));
        }

        let ui_readings = Readings {
            display_events: Some(display),
            #[cfg(not(target_os = "linux"))]
            sleep_events: Some(sleep_capability(cx)),
            ..Readings::default()
        };
        #[cfg(any(target_os = "macos", windows))]
        if ui_readings.sleep_events == Some(SystemReading::Available(())) {
            for event in [SystemEvent::WillSleep, SystemEvent::DidWake] {
                let callback = gpui_callback(_service, backend, event);
                subscriptions.push(if event == SystemEvent::WillSleep {
                    cx.on_system_sleep(callback)
                } else {
                    cx.on_system_wake(callback)
                });
            }
        }
        // Fails only when the receiver has gone.
        sender.unbounded_send(Signal::Readings(ui_readings)).ok();

        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        let worker = Worker::Desktop(platform::Worker::start(cx, backend, sender.clone()));
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        let worker = {
            let _ = backend;
            // Fails only when the receiver has gone.
            sender.unbounded_send(Signal::Readings(unavailable())).ok();
            Worker::Unsupported
        };
        Self {
            sender,
            _subscriptions: subscriptions,
            worker,
        }
    }

    pub(super) fn stop(self) -> Option<oneshot::Receiver<()>> {
        match self.worker {
            #[cfg(any(test, feature = "test-support"))]
            Worker::Scripted(worker) => Some(worker.stop()),
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            Worker::Desktop(worker) => Some(worker.stop()),
            #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
            Worker::Unsupported => None,
        }
    }

    pub(super) fn refresh(&self, cx: &App) {
        #[cfg(any(test, feature = "test-support"))]
        if let Worker::Scripted(worker) = &self.worker {
            worker.refresh();
            return;
        }
        let readings = Readings {
            display_events: Some(display_capability(cx)),
            #[cfg(not(target_os = "linux"))]
            sleep_events: Some(sleep_capability(cx)),
            ..Readings::default()
        };
        // Fails only when the receiver has gone.
        self.sender.unbounded_send(Signal::Readings(readings)).ok();
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        match &self.worker {
            Worker::Desktop(worker) => worker.refresh(),
            #[cfg(any(test, feature = "test-support"))]
            Worker::Scripted(_) => {}
        }
    }
}

fn display_capability(cx: &App) -> SystemReading<()> {
    let supported = cfg!(any(target_os = "macos", windows)) || cx.compositor_name() == "Wayland";
    (supported && !cx.is_test()).then_some(()).into()
}

#[cfg(not(target_os = "linux"))]
fn sleep_capability(cx: &App) -> SystemReading<()> {
    (cfg!(any(target_os = "macos", windows)) && !cx.is_test())
        .then_some(())
        .into()
}

#[cfg(not(windows))]
fn unavailable() -> Readings {
    Readings {
        power_source: Some(SystemReading::Unavailable),
        power_saver: Some(SystemReading::Unavailable),
        network: Some(SystemReading::Unavailable),
        #[cfg(target_os = "linux")]
        sleep_events: Some(SystemReading::Unavailable),
        ..Readings::default()
    }
}
