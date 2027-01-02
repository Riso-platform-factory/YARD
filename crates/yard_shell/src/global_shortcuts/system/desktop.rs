use super::{
    super::logging::Cause,
    super::{
        GlobalShortcutError,
        global_shortcuts_adapters::{
            NativeStatus, map_global_hotkey_chord, map_native_register_status,
        },
    },
    Command, NO_SERVICE, NativeResult, NativeWorker, PendingGlobalShortcutRegister, Releases,
    Shutdown, mark_lost,
};
use futures::channel::mpsc;
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{HotKey, Modifiers},
};
use gpui::{ForegroundExecutor, OperatingSystem};
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    rc::Rc,
    sync::{
        Arc, Mutex, Once, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

type Route = (u64, mpsc::UnboundedSender<u64>);
static ROUTES: Mutex<BTreeMap<u32, Route>> = Mutex::new(BTreeMap::new());
static INSTALL_HANDLER: Once = Once::new();
static NEXT_ID: AtomicU32 = AtomicU32::new(1);

pub(super) struct Desktop {
    queue: Rc<RefCell<OwnerQueue>>,
    executor: ForegroundExecutor,
}

struct OwnerQueue {
    commands: VecDeque<Command>,
    owner: Option<Owner>,
    releases: Releases,
    events: mpsc::UnboundedSender<u64>,
    lost: Arc<AtomicBool>,
}

impl Desktop {
    pub(super) fn new(
        executor: ForegroundExecutor,
        events: mpsc::UnboundedSender<u64>,
        lost: Arc<AtomicBool>,
    ) -> Self {
        Self {
            queue: Rc::new(RefCell::new(OwnerQueue {
                commands: VecDeque::new(),
                owner: None,
                releases: Releases::default(),
                events,
                lost,
            })),
            executor,
        }
    }

    pub(super) fn send(&self, command: Command) {
        let mut queue = self.queue.borrow_mut();
        let empty = queue.commands.is_empty();
        queue.commands.push_back(command);
        if empty {
            let target = self.queue.clone();
            let executor = self.executor.clone();
            self.executor
                .spawn(async move {
                    loop {
                        let deadline = Instant::now() + Duration::from_millis(8);
                        if target.borrow_mut().drain(deadline) {
                            break;
                        }
                        // Give GPUI a turn between batches on Carbon's main-thread owner.
                        let (resume, ready) = futures::channel::oneshot::channel();
                        executor
                            .spawn(async move {
                                // Fails only when the caller stopped waiting.
                                resume.send(()).ok();
                            })
                            .detach();
                        // Fails only when the resume sender dropped early.
                        ready.await.ok();
                    }
                })
                .detach();
        }
    }

    pub(super) fn stop(&mut self, cause: Cause) -> Option<Shutdown> {
        self.send(Command::Stop(cause));
        let queue = self.queue.clone();
        // GPUI waits for quit futures without running other foreground tasks.
        // Give this owner queue its turn directly inside that bounded wait.
        Some(Shutdown::Owner(Box::new(move |deadline| {
            queue.borrow_mut().drain(deadline);
        })))
    }
}

impl OwnerQueue {
    fn drain(&mut self, deadline: Instant) -> bool {
        while Instant::now() < deadline {
            let Some(command) = self.commands.pop_front() else {
                return true;
            };
            if let Command::Stop(cause) = command {
                if let Some(mut owner) = self.owner.take() {
                    self.releases.drain(&mut owner, cause);
                }
                self.events.close_channel();
                return true;
            }
            if self.owner.is_none() && !self.lost.load(Ordering::Acquire) {
                let Command::Register(pending) = &command else {
                    unreachable!("registration starts the Carbon owner");
                };
                match pending.in_scope(|| Owner::open(self.events.clone())) {
                    Ok(owner) => self.owner = Some(owner),
                    Err(_) => mark_lost(&self.lost, &self.events),
                }
            }
            if let Some(owner) = &mut self.owner {
                self.releases.run(owner, command);
            } else {
                command.refuse();
            }
        }
        self.commands.is_empty()
    }
}

struct Owner {
    manager: GlobalHotKeyManager,
    keys: BTreeMap<u64, HotKey>,
    events: mpsc::UnboundedSender<u64>,
}

impl Owner {
    fn open(events: mpsc::UnboundedSender<u64>) -> Result<Self, GlobalShortcutError> {
        // The Carbon APIs are documented as not thread safe. Keep the manager
        // and every native operation on the application event loop's owner.
        let _main_thread = objc2::MainThreadMarker::new().ok_or(NO_SERVICE)?;
        let manager = GlobalHotKeyManager::new().map_err(|_| NO_SERVICE)?;
        INSTALL_HANDLER.call_once(|| {
            GlobalHotKeyEvent::set_event_handler(Some(|event: GlobalHotKeyEvent| {
                if event.state == HotKeyState::Pressed
                    && let Some((id, sender)) = ROUTES
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .get(&event.id)
                {
                    // Fails only when the event receiver has gone.
                    sender.unbounded_send(*id).ok();
                }
            }));
        });
        Ok(Self {
            manager,
            keys: BTreeMap::new(),
            events,
        })
    }
}

impl NativeWorker for Owner {
    const CODE: &'static str = "macos";
    const RETRY_RELEASE: bool = false;

    fn register(&mut self, pending: &PendingGlobalShortcutRegister) -> NativeResult {
        let id = pending.id();
        let mapping = map_global_hotkey_chord(pending.chord(), OperatingSystem::Mac)?;
        let code = mapping
            .code
            .parse()
            .map_err(|_| GlobalShortcutError::Failed)?;
        let mut modifiers = Modifiers::empty();
        modifiers.set(Modifiers::CONTROL, mapping.modifiers.ctrl);
        modifiers.set(Modifiers::ALT, mapping.modifiers.alt);
        modifiers.set(Modifiers::SHIFT, mapping.modifiers.shift);
        modifiers.set(Modifiers::META, mapping.modifiers.super_key);
        let mut key = HotKey::new(Some(modifiers), code);

        if self
            .keys
            .values()
            .any(|active| active.matches(key.mods, key.key))
        {
            return Err(GlobalShortcutError::AlreadyRegistered);
        }
        // Replace the crate's chord-derived id with a process-wide generation.
        key.id = NEXT_ID
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                (next <= 0xbfff).then_some(next + 1)
            })
            .map_err(|_| GlobalShortcutError::Failed)?;
        let status = match self.manager.register(key) {
            Ok(()) => NativeStatus::Ok,
            Err(global_hotkey::Error::AlreadyRegistered(_)) => NativeStatus::AlreadyRegistered {
                #[cfg(any(test, feature = "test-support"))]
                detail: None,
            },
            Err(_) => NativeStatus::OtherFailure {
                #[cfg(any(test, feature = "test-support"))]
                detail: String::new(),
            },
        };
        map_native_register_status(&status, false)?;
        ROUTES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.id, (id, self.events.clone()));
        self.keys.insert(id, key);
        Ok(())
    }

    fn unregister(&mut self, id: u64) -> NativeResult {
        let Some(&key) = self.keys.get(&id) else {
            return Ok(());
        };
        ROUTES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key.id);
        if self.manager.unregister(key).is_err() {
            return Err(GlobalShortcutError::Failed);
        }
        self.keys.remove(&id);
        Ok(())
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        let mut routes = ROUTES.lock().unwrap_or_else(PoisonError::into_inner);
        for key in self.keys.values() {
            routes.remove(&key.id);
        }
    }
}
