use super::{
    GlobalShortcutChord, GlobalShortcutError, GlobalShortcutUnavailable,
    backend::{
        MAX_NATIVE_ID, NativeRegistration, NativeResult, PendingGlobalShortcutRegister, ReleaseInfo,
    },
    logging::Cause,
};
use futures::channel::{mpsc, oneshot};
#[cfg(target_os = "linux")]
use futures::future::{Either, select};
use gpui::BackgroundExecutor;
#[cfg(not(target_os = "linux"))]
use std::cell::Cell;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    mem,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[cfg(target_os = "macos")]
mod desktop;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "linux")]
mod x11;

#[cfg(target_os = "macos")]
use desktop::Desktop;
#[cfg(target_os = "windows")]
use windows::Desktop;
#[cfg(target_os = "linux")]
use x11::X11;

const NO_SERVICE: GlobalShortcutError =
    GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::NoService);

enum Platform {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    Desktop(Desktop),
    #[cfg(target_os = "linux")]
    X11(X11),
    #[cfg(target_os = "linux")]
    Portal(portal::Portal),
    Unavailable(GlobalShortcutUnavailable),
}

#[derive(Clone)]
pub(super) enum SystemConfig {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    Desktop,
    #[cfg(target_os = "linux")]
    Portal {
        address: Option<String>,
        app_id: Option<String>,
        deadline: Duration,
    },
    #[cfg(target_os = "linux")]
    X11 {
        display: String,
        #[cfg(any(test, feature = "test-support"))]
        stats: Option<Arc<X11Stats>>,
    },
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    Unavailable(GlobalShortcutUnavailable),
}

impl SystemConfig {
    pub(super) fn new() -> Self {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            Self::Desktop
        }
        #[cfg(target_os = "linux")]
        {
            match X11::display_from_environment() {
                Ok(display) => Self::X11 {
                    display,
                    #[cfg(any(test, feature = "test-support"))]
                    stats: None,
                },
                Err(GlobalShortcutUnavailable::Wayland) => Self::Portal {
                    address: None,
                    app_id: None,
                    deadline: Duration::from_secs(5),
                },
                Err(reason) => Self::Unavailable(reason),
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        {
            Self::Unavailable(GlobalShortcutUnavailable::UnsupportedPlatform)
        }
    }

    pub(super) fn code(&self) -> &'static str {
        match self {
            #[cfg(target_os = "macos")]
            Self::Desktop => "macos",
            #[cfg(target_os = "windows")]
            Self::Desktop => "windows",
            #[cfg(target_os = "linux")]
            Self::X11 { .. } => "x11",
            #[cfg(target_os = "linux")]
            Self::Portal { .. } => "portal",
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            Self::Unavailable(_) => "unavailable",
        }
    }
}

#[cfg(all(target_os = "linux", any(test, feature = "test-support")))]
#[derive(Default)]
pub(super) struct X11Stats {
    pub(super) running: AtomicBool,
    pub(super) wakeups: std::sync::atomic::AtomicU64,
    pub(super) next_id: Arc<std::sync::atomic::AtomicU64>,
}

pub(super) struct System {
    platform: RefCell<Platform>,
    #[cfg(not(target_os = "linux"))]
    next_id: Cell<u64>,
    #[cfg(target_os = "linux")]
    next_id: Arc<std::sync::atomic::AtomicU64>,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    events: mpsc::UnboundedSender<u64>,
    lost: Arc<AtomicBool>,
}

impl System {
    pub(super) fn new(
        config: &SystemConfig,
        events: mpsc::UnboundedSender<u64>,
        _cx: &gpui::App,
    ) -> Self {
        let lost = Arc::<AtomicBool>::default();
        #[cfg(target_os = "linux")]
        let next_id: Arc<std::sync::atomic::AtomicU64> = {
            #[cfg(any(test, feature = "test-support"))]
            match config {
                SystemConfig::X11 {
                    stats: Some(stats), ..
                } => stats.next_id.clone(),
                _ => Arc::default(),
            }
            #[cfg(not(any(test, feature = "test-support")))]
            Arc::default()
        };
        let platform = match config {
            #[cfg(target_os = "macos")]
            SystemConfig::Desktop => Platform::Desktop(Desktop::new(
                _cx.foreground_executor().clone(),
                events.clone(),
                lost.clone(),
            )),
            #[cfg(target_os = "windows")]
            SystemConfig::Desktop => Platform::Desktop(Desktop::default()),
            #[cfg(target_os = "linux")]
            SystemConfig::Portal {
                address,
                app_id,
                deadline,
            } => Platform::Portal(portal::Portal::new(
                address.clone(),
                app_id.clone(),
                *deadline,
                _cx.background_executor().clone(),
            )),
            #[cfg(target_os = "linux")]
            SystemConfig::X11 {
                display,
                #[cfg(any(test, feature = "test-support"))]
                stats,
            } => Platform::X11(X11::new(
                display.clone(),
                #[cfg(any(test, feature = "test-support"))]
                stats.clone(),
            )),
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            SystemConfig::Unavailable(reason) => Platform::Unavailable(*reason),
        };
        Self {
            platform: RefCell::new(platform),
            #[cfg(not(target_os = "linux"))]
            next_id: Cell::new(0),
            #[cfg(target_os = "linux")]
            next_id,
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            events,
            lost,
        }
    }

    pub(super) fn next_id(&self) -> Result<u64, GlobalShortcutError> {
        #[cfg(not(target_os = "linux"))]
        let id = self.next_id.get();
        #[cfg(target_os = "linux")]
        let id = self.next_id.load(Ordering::Relaxed);
        if id > MAX_NATIVE_ID {
            return Err(GlobalShortcutError::Failed);
        }
        #[cfg(not(target_os = "linux"))]
        self.next_id.set(id + 1);
        #[cfg(target_os = "linux")]
        self.next_id.store(id + 1, Ordering::Relaxed);
        Ok(id)
    }

    pub(super) fn validate(&self, _chord: &GlobalShortcutChord) -> NativeResult {
        #[cfg(target_os = "linux")]
        if matches!(*self.platform.borrow(), Platform::X11(_)) {
            super::global_shortcuts_adapters::map_x11_chord(_chord)?;
        }
        #[cfg(target_os = "windows")]
        super::global_shortcuts_adapters::map_global_hotkey_chord(
            _chord,
            gpui::OperatingSystem::Windows,
        )?;
        Ok(())
    }

    pub(super) fn unavailable(&self) -> Option<GlobalShortcutError> {
        self.lost.load(Ordering::Acquire).then_some(NO_SERVICE)
    }

    pub(super) fn register(&self, pending: PendingGlobalShortcutRegister) {
        match &mut *self.platform.borrow_mut() {
            #[cfg(target_os = "macos")]
            Platform::Desktop(desktop) => desktop.send(Command::Register(pending)),
            #[cfg(target_os = "windows")]
            Platform::Desktop(desktop) => desktop.register(pending, &self.events, &self.lost),
            #[cfg(target_os = "linux")]
            Platform::X11(x11) => x11.register(pending, &self.events, &self.lost),
            #[cfg(target_os = "linux")]
            Platform::Portal(portal) => portal.register(pending, &self.events),
            Platform::Unavailable(reason) => {
                pending.finish(Err(GlobalShortcutError::Unavailable(*reason)));
            }
        }
    }

    pub(super) fn release(
        &self,
        registration: Arc<NativeRegistration>,
        info: ReleaseInfo,
        cause: Cause,
    ) -> oneshot::Receiver<NativeResult> {
        let (reply, response) = oneshot::channel();
        let command = Command::Release {
            registration,
            info,
            cause,
            reply,
        };
        match &*self.platform.borrow() {
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Platform::Desktop(desktop) => desktop.send(command),
            #[cfg(target_os = "linux")]
            Platform::X11(x11) => x11.send(command),
            #[cfg(target_os = "linux")]
            Platform::Portal(portal) => portal.send(command),
            Platform::Unavailable(_) => command.refuse(),
        }
        response
    }

    pub(super) fn stop(&self, cause: Cause) -> Option<Shutdown> {
        let platform = self.platform.replace(Platform::Unavailable(
            GlobalShortcutUnavailable::ShuttingDown,
        ));
        match platform {
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Platform::Desktop(mut desktop) => desktop.stop(cause),
            #[cfg(target_os = "linux")]
            Platform::X11(mut x11) => x11.stop(cause),
            #[cfg(target_os = "linux")]
            Platform::Portal(mut portal) => portal.stop(cause),
            Platform::Unavailable(_) => None,
        }
    }
}

pub(super) enum Shutdown {
    #[cfg(target_os = "macos")]
    Owner(Box<dyn FnOnce(std::time::Instant)>),
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    Worker {
        done: oneshot::Receiver<()>,
        abort: Option<Box<dyn FnOnce()>>,
    },
}

impl Shutdown {
    pub(super) async fn wait(self, _executor: BackgroundExecutor) {
        // Leave time for the other quit observers inside GPUI's 200 ms budget.
        let budget = Duration::from_millis(125);
        match self {
            #[cfg(target_os = "macos")]
            Self::Owner(drain) => drain(std::time::Instant::now() + budget),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            Self::Worker { done, abort } => {
                if gpui::FutureExt::with_timeout(done, budget, &_executor)
                    .await
                    .is_err()
                    && let Some(abort) = abort
                {
                    abort();
                }
            }
        }
    }
}

enum Command {
    Register(PendingGlobalShortcutRegister),
    Release {
        registration: Arc<NativeRegistration>,
        info: ReleaseInfo,
        cause: Cause,
        reply: oneshot::Sender<NativeResult>,
    },
    Stop(Cause),
}

impl Command {
    fn refuse(self) {
        match self {
            Self::Register(pending) => {
                pending.finish(Err(NO_SERVICE));
            }
            Self::Release { reply, .. } => {
                // Fails only when the caller stopped waiting.
                reply.send(Ok(())).ok();
            }
            Self::Stop(_) => {}
        }
    }
}

trait NativeWorker {
    const CODE: &'static str;
    const RETRY_RELEASE: bool = true;

    fn register(&mut self, pending: &PendingGlobalShortcutRegister) -> NativeResult;
    fn unregister(&mut self, id: u64) -> NativeResult;
}

#[derive(Default)]
struct Releases(BTreeMap<u64, ReleaseInfo>);

impl Releases {
    fn release<W: NativeWorker>(
        &mut self,
        worker: &mut W,
        id: u64,
        info: ReleaseInfo,
        cause: Cause,
    ) -> NativeResult {
        // TODO(global-shortcuts-carbon-retry): retry when global-hotkey retains the
        // Carbon handle after a refused UnregisterEventHotKey call.
        // https://github.com/Riso-platform-factory/YARD/issues/61
        let (result, retry) = info.in_scope(|| {
            info.release_with(W::CODE, cause, W::RETRY_RELEASE, || worker.unregister(id))
        });
        if retry {
            self.0.insert(id, info);
        }
        result
    }

    fn drain(&mut self, worker: &mut impl NativeWorker, cause: Cause) {
        for (id, info) in mem::take(&mut self.0) {
            // release_with already logged any failure.
            self.release(worker, id, info, cause).ok();
        }
    }

    fn run(&mut self, worker: &mut impl NativeWorker, command: Command) {
        match command {
            Command::Register(pending) => {
                let result = pending.in_scope(|| worker.register(&pending));
                pending.finish(result);
            }
            Command::Release {
                registration,
                info,
                cause,
                reply,
            } => {
                let result = if registration.take_retired_grant() {
                    self.release(worker, registration.id, info, cause)
                } else {
                    Ok(())
                };
                // Fails only when the caller stopped waiting.
                reply.send(result).ok();
            }
            Command::Stop(_) => unreachable!("the worker owns shutdown"),
        }
    }
}

fn mark_lost(lost: &AtomicBool, events: &mpsc::UnboundedSender<u64>) {
    lost.store(true, Ordering::Release);
    events.close_channel();
}
