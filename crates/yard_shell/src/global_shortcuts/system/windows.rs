use super::{
    super::{
        GlobalShortcutError,
        global_shortcuts_adapters::{map_global_hotkey_chord, windows_virtual_key},
        logging::{Cause, owner_teardown_failed},
    },
    Command, NO_SERVICE, NativeResult, NativeWorker, PendingGlobalShortcutRegister, Releases,
    Shutdown, mark_lost,
};
use futures::channel::{mpsc, oneshot};
use gpui::OperatingSystem;
use std::{
    collections::BTreeMap,
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{
        Arc,
        atomic::AtomicBool,
        mpsc::{self as commands, Receiver, Sender, TryRecvError},
    },
    thread,
};
use windows::{
    Win32::{
        Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, HANDLE, HWND, WAIT_FAILED},
        System::Threading::{CreateEventW, INFINITE, SetEvent},
        UI::{
            Input::KeyboardAndMouse::{
                GetKeyboardLayout, HKL, HOT_KEY_MODIFIERS, MAPVK_VSC_TO_VK, MOD_ALT, MOD_CONTROL,
                MOD_NOREPEAT, MOD_SHIFT, MapVirtualKeyExW, RegisterHotKey, UnregisterHotKey,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, DispatchMessageW, HWND_MESSAGE, MSG,
                MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT, WINDOW_EX_STYLE,
                WINDOW_STYLE, WM_HOTKEY,
            },
        },
    },
    core::{PCWSTR, w},
};

#[derive(Default)]
pub(super) struct Desktop {
    worker: Option<WorkerHandle>,
}

struct WorkerHandle {
    commands: Sender<Command>,
    wake: Arc<OwnedHandle>,
    done: oneshot::Receiver<()>,
}

impl Desktop {
    pub(super) fn register(
        &mut self,
        pending: PendingGlobalShortcutRegister,
        events: &mpsc::UnboundedSender<u64>,
        lost: &Arc<AtomicBool>,
    ) {
        if self.worker.is_none() {
            self.worker = Self::start(events.clone(), lost.clone()).ok();
            if self.worker.is_none() {
                mark_lost(lost, events);
            }
        }
        self.send(Command::Register(pending));
    }

    fn start(
        events: mpsc::UnboundedSender<u64>,
        lost: Arc<AtomicBool>,
    ) -> io::Result<WorkerHandle> {
        // SAFETY: This creates an unnamed, initially unsignalled, auto-reset event.
        let raw = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }?;
        // SAFETY: CreateEventW gave us sole ownership of this handle.
        let wake = Arc::new(unsafe { OwnedHandle::from_raw_handle(raw.0) });
        let worker_wake = wake.clone();
        // SAFETY: GetKeyboardLayout(0) reads the calling UI thread's layout.
        // Win32's HKL is an identifier, not a pointer that the worker dereferences.
        let layout = unsafe { GetKeyboardLayout(0) }.0 as usize;
        let (send, receive) = commands::channel();
        let (done, response) = oneshot::channel();
        thread::Builder::new()
            .name("yard-global-shortcuts-win32".into())
            .spawn(move || {
                run_worker(receive, &worker_wake, &events, &lost, HKL(layout as _));
                // Fails only when the caller stopped waiting.
                done.send(()).ok();
            })?;
        Ok(WorkerHandle {
            commands: send,
            wake,
            done: response,
        })
    }

    pub(super) fn send(&self, command: Command) {
        let Some(worker) = &self.worker else {
            command.refuse();
            return;
        };
        if let Err(error) = worker.commands.send(command) {
            error.0.refuse();
            return;
        }
        // SAFETY: The owner still holds the event handle.
        if unsafe { SetEvent(HANDLE(worker.wake.as_raw_handle())) }.is_err() {
            log::warn!("could not signal global shortcuts worker");
        }
    }

    pub(super) fn stop(&mut self, cause: Cause) -> Option<Shutdown> {
        self.send(Command::Stop(cause));
        let worker = self.worker.take()?;
        Some(Shutdown::Worker {
            done: worker.done,
            abort: None,
        })
    }
}

fn run_worker(
    commands: Receiver<Command>,
    wake: &OwnedHandle,
    events: &mpsc::UnboundedSender<u64>,
    lost: &AtomicBool,
    layout: HKL,
) {
    let Ok(first) = commands.recv() else { return };
    let Command::Register(pending) = first else {
        return;
    };
    let owner = pending.in_scope(|| Owner::open(layout));
    if let Ok(mut owner) = owner {
        let mut releases = Releases::default();
        releases.run(&mut owner, Command::Register(pending));
        loop {
            match commands.try_recv() {
                Ok(Command::Stop(cause)) => {
                    releases.drain(&mut owner, cause);
                    owner.close();
                    return;
                }
                Ok(command) => releases.run(&mut owner, command),
                Err(TryRecvError::Disconnected) => break,
                Err(TryRecvError::Empty) => {
                    owner.deliver(events);
                    // SAFETY: The event is owned for the duration of the wait. This worker
                    // created the window, so the other wake source is its own message queue.
                    let status = unsafe {
                        MsgWaitForMultipleObjects(
                            Some(&[HANDLE(wake.as_raw_handle())]),
                            false,
                            INFINITE,
                            QS_ALLINPUT,
                        )
                    };
                    if status == WAIT_FAILED {
                        break;
                    }
                }
            }
        }
        owner.close();
    } else {
        mark_lost(lost, events);
        pending.finish(Err(NO_SERVICE));
    }
    mark_lost(lost, events);
    while let Ok(command) = commands.recv() {
        if matches!(command, Command::Stop(_)) {
            break;
        }
        command.refuse();
    }
}

struct Owner {
    window: HWND,
    layout: HKL,
    keys: BTreeMap<u64, (u32, HOT_KEY_MODIFIERS)>,
}

impl Owner {
    fn open(layout: HKL) -> Result<Self, GlobalShortcutError> {
        // SAFETY: STATIC is a predefined system class. HWND_MESSAGE gives us a
        // window that cannot be shown, without registering a process-global class.
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                PCWSTR::null(),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .map_err(|_| NO_SERVICE)?;
        Ok(Self {
            window,
            layout,
            keys: BTreeMap::new(),
        })
    }

    fn deliver(&self, events: &mpsc::UnboundedSender<u64>) {
        let mut message = MSG::default();
        // SAFETY: This worker owns the message queue and message points to writable storage.
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            if message.hwnd == self.window && message.message == WM_HOTKEY {
                let id = message.wParam.0 as u64;
                if self.keys.contains_key(&id) {
                    // Fails only when the event receiver has gone.
                    events.unbounded_send(id).ok();
                }
            } else {
                // SAFETY: The initialized message came from this thread's queue.
                unsafe { DispatchMessageW(&message) };
            }
        }
    }

    fn close(self) {
        // SAFETY: This worker owns the window. Destroying it also releases remaining hotkeys.
        if unsafe { DestroyWindow(self.window) }.is_err() {
            owner_teardown_failed();
        }
    }
}

impl NativeWorker for Owner {
    const CODE: &'static str = "windows";

    fn register(&mut self, pending: &PendingGlobalShortcutRegister) -> NativeResult {
        let mapping = map_global_hotkey_chord(pending.chord(), OperatingSystem::Windows)?;
        // SAFETY: This uses the keyboard layout captured on the UI thread.
        let key = windows_virtual_key(pending.chord(), |scan| unsafe {
            MapVirtualKeyExW(scan, MAPVK_VSC_TO_VK, Some(self.layout))
        })
        .ok_or(GlobalShortcutError::Failed)?;
        let mut modifiers = MOD_NOREPEAT;
        for (enabled, modifier) in [
            (mapping.modifiers.ctrl, MOD_CONTROL),
            (mapping.modifiers.alt, MOD_ALT),
            (mapping.modifiers.shift, MOD_SHIFT),
        ] {
            if enabled {
                modifiers |= modifier;
            }
        }
        if self.keys.values().any(|active| *active == (key, modifiers)) {
            return Err(GlobalShortcutError::AlreadyRegistered);
        }
        let id = pending.id();
        // SAFETY: The window belongs to this thread and id is in the application-reserved range.
        unsafe { RegisterHotKey(Some(self.window), id as i32, modifiers, key) }.map_err(
            |error| {
                if error.code() == ERROR_HOTKEY_ALREADY_REGISTERED.to_hresult() {
                    GlobalShortcutError::Conflict
                } else {
                    GlobalShortcutError::Failed
                }
            },
        )?;
        self.keys.insert(id, (key, modifiers));
        Ok(())
    }

    fn unregister(&mut self, id: u64) -> NativeResult {
        // SAFETY: The window and the registration are owned by this thread.
        unsafe { UnregisterHotKey(Some(self.window), id as i32) }
            .map_err(|_| GlobalShortcutError::Failed)?;
        self.keys.remove(&id);
        Ok(())
    }
}
