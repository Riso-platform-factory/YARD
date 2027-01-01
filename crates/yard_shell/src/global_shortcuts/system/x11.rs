#[cfg(any(test, feature = "test-support"))]
use super::X11Stats;
use super::{
    super::{
        GlobalShortcutError, GlobalShortcutUnavailable,
        chord::{ALT, CTRL, PLATFORM, SHIFT},
        global_shortcuts_adapters::{
            SelectedBackend, SessionDescription, classify_x11_error_code,
            map_native_register_status, map_x11_chord, select_candidate, x11_lock_variant_masks,
        },
        logging::Cause,
    },
    Command, NO_SERVICE, NativeResult, NativeWorker, PendingGlobalShortcutRegister, Releases,
    Shutdown, mark_lost,
};
use futures::channel::{mpsc, oneshot};
use gpui::OperatingSystem;
use std::{
    collections::{BTreeMap, HashSet},
    env,
    io::{self, Read, Write},
    os::{
        fd::{AsFd, AsRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{self as commands, Receiver, Sender, TryRecvError},
    },
    thread,
};
use x11rb::{
    connection::Connection,
    errors::ReplyError,
    protocol::{
        Event,
        xinput::{self, ConnectionExt as _, XIEventMask},
        xkb::{BoolCtrl, ConnectionExt as _, ID, NameDetail, PerClientFlag},
        xproto::{
            ChangeWindowAttributesAux, ConnectionExt as _, EventMask, GrabMode, NotifyMode, Window,
        },
    },
    rust_connection::RustConnection,
};
use xkeysym::key;

pub(super) struct X11 {
    display: String,
    worker: Option<WorkerHandle>,
    #[cfg(any(test, feature = "test-support"))]
    stats: Option<Arc<X11Stats>>,
}

struct WorkerHandle {
    commands: Sender<Command>,
    wake: UnixStream,
    done: oneshot::Receiver<()>,
    abort: Arc<AbortConnection>,
}

#[derive(Default)]
struct AbortConnection {
    cancelled: AtomicBool,
    socket: Mutex<Option<OwnedFd>>,
}

impl AbortConnection {
    fn attach(&self, connection: &RustConnection) -> io::Result<()> {
        let mut socket = self.socket.lock().unwrap();
        if self.cancelled.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        *socket = Some(connection.stream().as_fd().try_clone_to_owned()?);
        Ok(())
    }

    fn abort(&self) {
        self.cancelled.store(true, Ordering::Release);
        if let Some(socket) = self
            .socket
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            // SAFETY: The duplicated descriptor owns the same socket as the X11 connection.
            unsafe { libc::shutdown(socket.as_raw_fd(), libc::SHUT_RDWR) };
        }
    }
}

impl WorkerHandle {
    fn send(&self, command: Command) {
        if let Err(error) = self.commands.send(command) {
            error.0.refuse();
            return;
        }
        self.wake();
    }

    fn wake(&self) {
        loop {
            match (&self.wake).write(&[0]) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                // If the buffer is full the worker already has a wakeup.
                _ => break,
            }
        }
    }
}

impl X11 {
    pub(super) fn new(
        display: String,
        #[cfg(any(test, feature = "test-support"))] stats: Option<Arc<X11Stats>>,
    ) -> Self {
        Self {
            display,
            worker: None,
            #[cfg(any(test, feature = "test-support"))]
            stats,
        }
    }

    pub(super) fn display_from_environment() -> Result<String, GlobalShortcutUnavailable> {
        let session_type = env::var_os("XDG_SESSION_TYPE");
        let wayland = env::var_os("WAYLAND_DISPLAY");
        let display = env::var_os("DISPLAY");
        let session_type = session_type.as_deref().map(|value| value.to_string_lossy());
        let wayland = wayland.as_deref().map(|value| value.to_string_lossy());
        let display = display.as_deref().map(|value| value.to_string_lossy());
        // Selection admits a candidate here. The worker confirms reachability on its own connection.
        match select_candidate(&SessionDescription {
            os: OperatingSystem::Linux,
            xdg_session_type: session_type.as_deref(),
            wayland_display: wayland.as_deref(),
            display: display.as_deref(),
            x11_reachable: false,
        })? {
            SelectedBackend::X11 => Ok(display.unwrap().trim().to_owned()),
            _ => unreachable!(),
        }
    }

    pub(super) fn register(
        &mut self,
        pending: PendingGlobalShortcutRegister,
        events: &mpsc::UnboundedSender<u64>,
        lost: &Arc<AtomicBool>,
    ) {
        if self.worker.is_none() {
            self.worker = self.start(events.clone(), lost.clone()).ok();
            if self.worker.is_none() {
                mark_lost(lost, events);
            }
        }
        self.send(Command::Register(pending));
    }

    fn start(
        &self,
        events: mpsc::UnboundedSender<u64>,
        lost: Arc<AtomicBool>,
    ) -> io::Result<WorkerHandle> {
        let (wake, worker_wake) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        worker_wake.set_nonblocking(true)?;
        let (commands, receive) = commands::channel();
        let (done, response) = oneshot::channel();
        let abort = Arc::<AbortConnection>::default();
        let worker_abort = abort.clone();
        let display = self.display.clone();
        #[cfg(any(test, feature = "test-support"))]
        let stats = self.stats.clone();
        thread::Builder::new()
            .name("yard-global-shortcuts-x11".into())
            .spawn(move || {
                #[cfg(any(test, feature = "test-support"))]
                if let Some(stats) = &stats {
                    stats.running.store(true, Ordering::Release);
                }
                run_worker(
                    &display,
                    receive,
                    worker_wake,
                    events,
                    &lost,
                    &worker_abort,
                    #[cfg(any(test, feature = "test-support"))]
                    stats.as_deref(),
                );
                #[cfg(any(test, feature = "test-support"))]
                if let Some(stats) = &stats {
                    stats.running.store(false, Ordering::Release);
                }
                // Fails only when the caller stopped waiting.
                done.send(()).ok();
            })?;
        Ok(WorkerHandle {
            commands,
            wake,
            done: response,
            abort,
        })
    }

    pub(super) fn send(&self, command: Command) {
        match &self.worker {
            Some(worker) => worker.send(command),
            None => command.refuse(),
        }
    }

    pub(super) fn stop(&mut self, cause: Cause) -> Option<Shutdown> {
        let worker = self.worker.take()?;
        worker.send(Command::Stop(cause));
        // Closing the wake socket wakes poll even if the stop byte could not be sent.
        // Fails only when the socket is already closed.
        worker.wake.shutdown(std::net::Shutdown::Both).ok();
        let WorkerHandle { done, abort, .. } = worker;
        Some(Shutdown::Worker {
            done,
            abort: Some(Box::new(move || abort.abort())),
        })
    }
}

fn run_worker(
    display: &str,
    commands: Receiver<Command>,
    mut wake: UnixStream,
    events: mpsc::UnboundedSender<u64>,
    lost: &AtomicBool,
    abort: &AbortConnection,
    #[cfg(any(test, feature = "test-support"))] stats: Option<&X11Stats>,
) {
    // The first register group also covers opening the connection and reading its keymap.
    let Ok(first) = commands.recv() else { return };
    let Command::Register(pending) = first else {
        return;
    };
    let connected = pending.in_scope(|| Worker::connect(display, &events, lost, abort));
    if let Ok(mut worker) = connected {
        let mut releases = Releases::default();
        releases.run(&mut worker, Command::Register(pending));
        while !lost.load(Ordering::Acquire) {
            match commands.try_recv() {
                Ok(Command::Stop(cause)) => {
                    releases.drain(&mut worker, cause);
                    drop(worker);
                    abort
                        .socket
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .take();
                    return;
                }
                Ok(command) => releases.run(&mut worker, command),
                Err(TryRecvError::Disconnected) => break,
                Err(TryRecvError::Empty) => {
                    if worker.deliver().is_err()
                        || wait_for_work(&worker.connection, &mut wake).is_err()
                    {
                        break;
                    }
                    #[cfg(any(test, feature = "test-support"))]
                    if let Some(stats) = stats {
                        stats.wakeups.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        }
    } else {
        mark_lost(lost, &events);
        pending.finish(Err(NO_SERVICE));
    }

    // Drop the duplicate socket too so the server releases every grab.
    abort
        .socket
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    mark_lost(lost, &events);
    while let Ok(command) = commands.recv() {
        if matches!(command, Command::Stop(_)) {
            break;
        }
        command.refuse();
    }
}

fn wait_for_work(connection: &RustConnection, wake: &mut UnixStream) -> io::Result<()> {
    let mut fds = [
        libc::pollfd {
            fd: connection.stream().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: wake.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    loop {
        // SAFETY: The descriptors live for this call and the array has two initialized entries.
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) } >= 0 {
            break;
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
    if fds[0].revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
        return Err(io::ErrorKind::BrokenPipe.into());
    }
    if fds[1].revents != 0 {
        let mut bytes = [0; 256];
        loop {
            match wake.read(&mut bytes) {
                Ok(0) => break,
                Ok(_) => continue,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

struct Worker<'a> {
    connection: RustConnection,
    events: &'a mpsc::UnboundedSender<u64>,
    lost: &'a AtomicBool,
    root: Window,
    keycodes: BTreeMap<[u8; 4], u8>,
    modifiers: Modifiers,
    grabs: BTreeMap<u64, Grab>,
    active_grab: Option<ActiveGrab>,
    pressed: HashSet<u8>,
    raw_releases: bool,
}

struct ActiveGrab {
    owner: u64,
    keycode: u8,
    time: u32,
}

struct Grab {
    keycode: u8,
    masks: Vec<u16>,
}

impl<'a> Worker<'a> {
    fn connect(
        display: &str,
        events: &'a mpsc::UnboundedSender<u64>,
        lost: &'a AtomicBool,
        abort: &AbortConnection,
    ) -> Result<Self, ReplyError> {
        let (connection, screen) = RustConnection::connect(Some(display))
            .map_err(|_| x11rb::errors::ConnectionError::UnknownError)?;
        abort
            .attach(&connection)
            .map_err(x11rb::errors::ConnectionError::from)?;
        let root = connection.setup().roots[screen].root;
        let device = u16::from(ID::USE_CORE_KBD);
        let repeat = PerClientFlag::DETECTABLE_AUTO_REPEAT;
        let supported = connection.xkb_use_extension(1, 0)?.reply()?.supported;
        if !supported {
            return Err(x11rb::errors::ConnectionError::UnsupportedExtension.into());
        }
        // With detectable repeat, only a real key-up produces a release event.
        let flags = connection
            .xkb_per_client_flags(
                device,
                repeat,
                repeat,
                BoolCtrl::default(),
                BoolCtrl::default(),
                BoolCtrl::default(),
            )?
            .reply()?;
        if flags.value & repeat != repeat {
            return Err(x11rb::errors::ConnectionError::UnsupportedExtension.into());
        }
        let keys = connection
            .xkb_get_names(device, NameDetail::KEY_NAMES)?
            .reply()?;
        let keycodes = keys
            .value_list
            .key_names
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(index, key)| (key.name, keys.first_key + index as u8))
            .collect();
        connection
            .change_window_attributes(
                root,
                &ChangeWindowAttributesAux::new().event_mask(EventMask::FOCUS_CHANGE),
            )?
            .check()?;
        // XI 2.1 reports real key releases even when the active grab is on
        // another connection, or between two of our own passive grabs.
        let raw_releases = xinput::xi_query_version(&connection, 2, 1)
            .ok()
            .and_then(|reply| reply.reply().ok())
            .is_some_and(|reply| (reply.major_version, reply.minor_version) >= (2, 1));
        if raw_releases {
            connection
                .xinput_xi_select_events(
                    root,
                    &[xinput::EventMask {
                        deviceid: xinput::Device::ALL_MASTER.into(),
                        mask: vec![XIEventMask::RAW_KEY_RELEASE],
                    }],
                )?
                .check()?;
        }
        let modifiers = Modifiers::read(&connection)?;
        Ok(Self {
            connection,
            events,
            lost,
            root,
            keycodes,
            modifiers,
            grabs: BTreeMap::new(),
            active_grab: None,
            pressed: HashSet::new(),
            raw_releases,
        })
    }
}

impl NativeWorker for Worker<'_> {
    const CODE: &'static str = "x11";

    fn register(&mut self, pending: &PendingGlobalShortcutRegister) -> NativeResult {
        let mapping = map_x11_chord(pending.chord())?;
        let keycode = *self
            .keycodes
            .get(&physical_key_name(mapping.keysym))
            .ok_or(GlobalShortcutError::Failed)?;
        let masks = self.modifiers.masks(pending.chord())?;
        if self.grabs.values().any(|grab| {
            grab.keycode == keycode && grab.masks.iter().any(|mask| masks.contains(mask))
        }) {
            return Err(GlobalShortcutError::AlreadyRegistered);
        }

        for (index, &mask) in masks.iter().enumerate() {
            let result = self
                .connection
                .grab_key(
                    false,
                    self.root,
                    mask.into(),
                    keycode,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )
                .map_err(ReplyError::from)
                .and_then(|cookie| cookie.check());
            if let Err(error) = result {
                // Include the partial grab when identifying queued activations during rollback.
                if index != 0 {
                    self.grabs.insert(
                        pending.id(),
                        Grab {
                            keycode,
                            masks: masks[..index].to_vec(),
                        },
                    );
                    if self.unregister(pending.id()).is_err() {
                        mark_lost(self.lost, self.events);
                    }
                }
                return match error {
                    ReplyError::ConnectionError(_) => self.connection_lost(),
                    ReplyError::X11Error(error) => map_native_register_status(
                        &classify_x11_error_code(error.error_code),
                        false,
                    ),
                };
            }
        }
        self.grabs.insert(pending.id(), Grab { keycode, masks });
        Ok(())
    }

    fn unregister(&mut self, id: u64) -> NativeResult {
        let Some(grab) = self.grabs.get(&id) else {
            return Ok(());
        };
        let keycode = grab.keycode;
        // Keep the grab in the routing table until the checked ungrabs have
        // collected events for any activation that raced with the release.
        let mut errors = grab
            .masks
            .iter()
            .filter_map(|&mask| self.ungrab(keycode, mask).err())
            .collect::<Vec<_>>();
        if self.deliver().is_err() {
            return self.connection_lost();
        }
        if let Some(active) = &self.active_grab
            && active.owner == id
        {
            // The server ignores this request if a newer grab activated after
            // the last event we read.
            let release = self
                .connection
                .ungrab_keyboard(active.time)
                .map_err(ReplyError::from)
                .and_then(|cookie| cookie.check())
                .map_err(Self::release_error);
            if let Err(error) = release {
                errors.push(error);
            } else {
                self.active_grab = None;
                if !self.raw_releases {
                    self.pressed.clear();
                }
            }
        }
        if errors.contains(&NO_SERVICE) {
            return self.connection_lost();
        }
        if let Some(error) = errors.first() {
            return Err(*error);
        }
        self.grabs.remove(&id);
        Ok(())
    }
}

impl Worker<'_> {
    fn connection_lost(&self) -> NativeResult {
        mark_lost(self.lost, self.events);
        Err(NO_SERVICE)
    }

    fn release_error(error: ReplyError) -> GlobalShortcutError {
        match error {
            ReplyError::ConnectionError(_) => NO_SERVICE,
            ReplyError::X11Error(_) => GlobalShortcutError::Failed,
        }
    }

    fn ungrab(&self, keycode: u8, mask: u16) -> NativeResult {
        self.connection
            .ungrab_key(keycode, self.root, mask.into())
            .map_err(ReplyError::from)
            .and_then(|cookie| cookie.check())
            .map_err(Self::release_error)
    }

    fn deliver(&mut self) -> NativeResult {
        while let Some(event) = self.connection.poll_for_event().map_err(|_| NO_SERVICE)? {
            match event {
                Event::KeyPress(event) => {
                    let modifiers = u16::from(event.state) & 0xff;
                    if let Some((&id, _)) = self.grabs.iter().find(|(_, grab)| {
                        grab.keycode == event.detail && grab.masks.contains(&modifiers)
                    }) {
                        self.active_grab.get_or_insert(ActiveGrab {
                            owner: id,
                            keycode: event.detail,
                            time: event.time,
                        });
                        if self.pressed.insert(event.detail) {
                            // Fails only when the event receiver has gone.
                            self.events.unbounded_send(id).ok();
                        }
                    }
                }
                Event::KeyRelease(event) => self.key_released(event.detail),
                Event::XinputRawKeyRelease(event) => {
                    if let Ok(keycode) = u8::try_from(event.detail) {
                        self.key_released(keycode);
                    }
                }
                Event::FocusOut(event) if event.mode == NotifyMode::UNGRAB => {
                    // A grab can be broken without a core KeyRelease.
                    self.active_grab = None;
                    if !self.raw_releases {
                        self.pressed.clear();
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn key_released(&mut self, keycode: u8) {
        self.pressed.remove(&keycode);
        if self
            .active_grab
            .as_ref()
            .is_some_and(|active| active.keycode == keycode)
        {
            self.active_grab = None;
        }
    }
}

#[derive(Default)]
struct Modifiers {
    alt: u16,
    super_key: u16,
    num_lock: u16,
}

impl Modifiers {
    fn read(connection: &RustConnection) -> Result<Self, ReplyError> {
        let min = connection.setup().min_keycode;
        let max = connection.setup().max_keycode;
        let keyboard = connection
            .get_keyboard_mapping(min, max - min + 1)?
            .reply()?;
        let modifiers = connection.get_modifier_mapping()?.reply()?;
        let per_modifier = modifiers.keycodes.len() / 8;
        let per_keycode = usize::from(keyboard.keysyms_per_keycode);
        let mut found = Self::default();
        if per_modifier == 0 || per_keycode == 0 {
            return Ok(found);
        }
        for (slot, keycodes) in modifiers.keycodes.chunks_exact(per_modifier).enumerate() {
            for &code in keycodes.iter().filter(|code| (min..=max).contains(code)) {
                let start = usize::from(code - min) * per_keycode;
                for keysym in &keyboard.keysyms[start..start + per_keycode] {
                    match *keysym {
                        key::Alt_L | key::Alt_R => found.alt |= 1 << slot,
                        key::Super_L | key::Super_R => found.super_key |= 1 << slot,
                        key::Num_Lock => found.num_lock |= 1 << slot,
                        _ => {}
                    }
                }
            }
        }
        Ok(found)
    }

    fn masks(&self, chord: &super::GlobalShortcutChord) -> Result<Vec<u16>, GlobalShortcutError> {
        let mut masks = vec![u16::from(chord.has(SHIFT)) | (u16::from(chord.has(CTRL)) << 2)];
        for (modifier, slots) in [(ALT, self.alt), (PLATFORM, self.super_key)] {
            if !chord.has(modifier) {
                continue;
            }
            if slots == 0 {
                return Err(GlobalShortcutError::InvalidChord);
            }
            masks = masks
                .into_iter()
                .flat_map(|mask| slot_combinations(slots).map(move |slots| mask | slots))
                .collect();
        }
        let mut variants = Vec::new();
        for mask in masks {
            for locks in std::iter::once(0).chain(slot_combinations(self.num_lock)) {
                for variant in x11_lock_variant_masks(mask | locks, 0) {
                    if !variants.contains(&variant) {
                        variants.push(variant);
                    }
                }
            }
        }
        Ok(variants)
    }
}

fn slot_combinations(slots: u16) -> impl Iterator<Item = u16> {
    (1..=slots).filter(move |subset| subset & !slots == 0)
}

// XKB names encode positions independently of the keysyms assigned by the user's layout.
fn physical_key_name(keysym: u32) -> [u8; 4] {
    const LETTERS: [&[u8; 4]; 26] = [
        b"AC01", b"AB05", b"AB03", b"AC03", b"AD03", b"AC04", b"AC05", b"AC06", b"AD08", b"AC07",
        b"AC08", b"AC09", b"AB07", b"AB06", b"AD09", b"AD10", b"AD01", b"AD04", b"AC02", b"AD05",
        b"AD07", b"AB04", b"AD02", b"AB02", b"AD06", b"AB01",
    ];
    match keysym {
        key::a..=key::z => *LETTERS[(keysym - key::a) as usize],
        key::_0 => *b"AE10",
        key::_1..=key::_9 => [b'A', b'E', b'0', b'0' + (keysym - key::_0) as u8],
        key::F1..=key::F9 => [b'F', b'K', b'0', b'1' + (keysym - key::F1) as u8],
        key::F10 => *b"FK10",
        key::F11 => *b"FK11",
        _ => unreachable!("shortcut keysym was validated"),
    }
}
