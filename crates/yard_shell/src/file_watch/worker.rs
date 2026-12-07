use super::{
    Delivery, FileWatchBackend, FileWatchClock, FileWatchEvent, FileWatchProbe, FileWatchRefusal,
    RawWatchEvent,
    backend::{self, Backend, Check, FolderKey},
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    task::{Context, Wake, Waker},
    thread::{self, Thread},
    time::{Duration, Instant},
};
use tracing::Span;

mod batches;
use batches::{Change, Inbox};

const EXTENSION_LIMIT: usize = 64;
const FOLDER_LIMIT: usize = 256;
const POLL_INTERVAL: Duration = Duration::from_secs(1);
const NATIVE_CHECK_INTERVAL: Duration = Duration::from_secs(5);
const CHECK_TIMEOUT: Duration = Duration::from_secs(1);
const CHECK_RETRY: Duration = Duration::from_millis(10);
const CONCURRENT_CHECKS: usize = 32;
static CHECKS_RUNNING: AtomicUsize = AtomicUsize::new(0);

type TestDriver = (Arc<dyn FileWatchBackend>, Arc<dyn FileWatchClock>);

pub(super) struct Service {
    driver: Option<TestDriver>,
    testing: bool,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    watches: HashMap<u64, Arc<Watch>>,
    extensions: HashMap<String, usize>,
    folders: HashMap<FolderKey, usize>,
    reservations: HashMap<u64, FolderKey>,
    ready: HashSet<u64>,
    next_id: u64,
    dirty: bool,
    stopped: bool,
    worker: Option<Thread>,
}

struct Watch {
    id: u64,
    extension: String,
    path: PathBuf,
    polling: bool,
    span: Span,
    dispatch: tracing::Dispatch,
    delivery: Arc<Mutex<Delivery>>,
}

impl Watch {
    fn in_scope<R>(&self, run: impl FnOnce() -> R) -> R {
        tracing::dispatcher::with_default(&self.dispatch, || self.span.in_scope(run))
    }

    fn folder(&self) -> &Path {
        self.path.parent().expect("absolute file path has a parent")
    }
}

impl State {
    fn remove(&mut self, id: u64) -> Option<Arc<Watch>> {
        let watch = self.watches.remove(&id)?;
        self.ready.remove(&id);
        match self.extensions.get_mut(&watch.extension).unwrap() {
            count @ 2.. => *count -= 1,
            _ => {
                self.extensions.remove(&watch.extension);
            }
        }
        if let Some(folder) = self.reservations.remove(&id) {
            let count = self.folders.get_mut(&folder).unwrap();
            *count -= 1;
            if *count == 0 {
                self.folders.remove(&folder);
            }
        }
        self.changed();
        Some(watch)
    }

    fn changed(&mut self) {
        self.dirty = true;
        if let Some(worker) = &self.worker {
            worker.unpark();
        }
    }
}

impl Service {
    pub(super) fn new(driver: Option<TestDriver>, testing: bool) -> Self {
        Self {
            driver,
            testing,
            state: Mutex::default(),
        }
    }

    pub(super) fn add(
        self: &Arc<Self>,
        extension: &str,
        path: PathBuf,
        polling: bool,
        span: Span,
        delivery: Arc<Mutex<Delivery>>,
    ) -> Result<u64, FileWatchRefusal> {
        let mut state = self.state.lock().unwrap();
        if state.stopped {
            return Err(FileWatchRefusal::Unavailable);
        }
        if state.extensions.get(extension).copied().unwrap_or(0) >= EXTENSION_LIMIT {
            return Err(FileWatchRefusal::ExtensionLimitReached);
        }

        if state.worker.is_none() {
            let service = self.clone();
            let thread = thread::Builder::new()
                .name("yard-file-watch".into())
                .spawn(move || service.run())
                .map_err(|_| FileWatchRefusal::Unavailable)?;
            state.worker = Some(thread.thread().clone());
        }
        let id = state.next_id;
        state.next_id += 1;
        *state.extensions.entry(extension.into()).or_default() += 1;
        state.watches.insert(
            id,
            Arc::new(Watch {
                id,
                extension: extension.into(),
                path,
                polling,
                span,
                dispatch: tracing::dispatcher::get_default(Clone::clone),
                delivery,
            }),
        );
        state.changed();
        Ok(id)
    }

    pub(super) fn remove(&self, id: u64) {
        if let Some(watch) = self.state.lock().unwrap().remove(id) {
            watch.delivery.lock().unwrap().close();
        }
    }

    pub(super) fn shutdown(&self) {
        let mut state = self.state.lock().unwrap();
        state.stopped = true;
        for watch in state.watches.drain().map(|(_, watch)| watch) {
            watch.delivery.lock().unwrap().close();
        }
        state.extensions.clear();
        state.folders.clear();
        state.reservations.clear();
        state.ready.clear();
        state.changed();
    }

    fn publish(&self, watch: &Watch, batch: Vec<FileWatchEvent>, finished: bool) {
        let mut state = self.state.lock().unwrap();
        if state.watches.contains_key(&watch.id) {
            watch.delivery.lock().unwrap().publish(batch, finished);
            if finished {
                state.remove(watch.id);
            }
        }
    }

    pub(super) fn ready_for_tests(&self, id: u64) -> bool {
        self.state.lock().unwrap().ready.contains(&id)
    }

    pub(super) fn worker_running_for_tests(&self) -> bool {
        self.state.lock().unwrap().worker.is_some()
    }

    fn mark_ready(&self, watches: &[Arc<Watch>]) {
        if !self.testing {
            return;
        }
        let mut state = self.state.lock().unwrap();
        for watch in watches {
            if state.watches.contains_key(&watch.id) {
                state.ready.insert(watch.id);
            }
        }
    }

    // The requested pathname is only meaningful for the quota after the
    // background check resolves its physical folder.
    fn reserve_folder(&self, watches: &mut Vec<Arc<Watch>>, key: &FolderKey) {
        watches.retain(|watch| {
            let mut state = self.state.lock().unwrap();
            if !state.watches.contains_key(&watch.id) {
                return false;
            }
            if state.reservations.contains_key(&watch.id) {
                return true;
            }
            if state.folders.len() < FOLDER_LIMIT || state.folders.contains_key(key) {
                *state.folders.entry(key.clone()).or_default() += 1;
                state.reservations.insert(watch.id, key.clone());
                return true;
            }
            drop(state);
            let refusal = FileWatchRefusal::FolderLimitReached;
            watch.in_scope(|| refusal.report(&watch.span));
            self.publish(watch, vec![FileWatchEvent::Refused(refusal)], true);
            false
        });
    }

    fn registration_failed(&self, watches: &[Arc<Watch>], reason: FileWatchRefusal) {
        shared_warning(
            watches,
            &format!("file watch registration failed ({})", reason.reason()),
        );
        for watch in watches {
            watch.in_scope(|| reason.report(&watch.span));
            self.publish(watch, vec![FileWatchEvent::Rescan], true);
        }
    }

    fn run(&self) {
        let test = self.driver.as_ref().map(|(backend, _)| backend.clone());
        if let Some(backend) = &test {
            backend.before_worker_start();
        }
        let clock = self.driver.as_ref().map(|(_, clock)| clock.clone());
        let current = thread::current();
        let waker = Waker::from(Arc::new(ThreadWake(current.clone())));
        let mut context = Context::from_waker(&waker);
        let inbox = Arc::new(Inbox::new(current, clock.clone()));
        let weak = Arc::downgrade(&inbox);
        let mut worker = Worker {
            backend: Backend::new(
                test.clone(),
                Arc::new(move |event| {
                    if let Some(inbox) = weak.upgrade() {
                        inbox.push(event);
                    }
                }),
            ),
            inbox,
            native: HashMap::new(),
            test,
            entries: HashMap::new(),
            thread: thread::current(),
        };
        let mut timer = None;

        loop {
            let desired = {
                let mut state = self.state.lock().unwrap();
                std::mem::take(&mut state.dirty)
                    .then(|| state.watches.values().cloned().collect::<Vec<_>>())
            };
            if let Some(desired) = desired {
                worker.reconcile(self, desired);
                let mut state = self.state.lock().unwrap();
                if state.dirty {
                    continue;
                }
                if state.watches.is_empty() {
                    // Reconcile has released all native resources. Clear the thread
                    // under the same lock used to reserve new subscriptions.
                    drop(timer);
                    state.worker = None;
                    return;
                }
            }

            let now = worker.inbox.now();
            let (next, real_deadline) = worker.process(self, now);
            if let Some(clock) = &clock {
                if timer.as_ref().map(|(deadline, _)| *deadline) != next {
                    timer = next.map(|deadline| {
                        (
                            deadline,
                            clock.sleep(deadline.saturating_duration_since(clock.now())),
                        )
                    });
                }
                if let Some((_, sleep)) = &mut timer
                    && sleep.as_mut().poll(&mut context).is_ready()
                {
                    timer = None;
                    continue;
                }
            }
            if self.state.lock().unwrap().dirty {
                continue;
            }
            let deadline = if clock.is_some() {
                real_deadline
            } else {
                next.into_iter().chain(real_deadline).min()
            };
            if let Some(deadline) = deadline {
                thread::park_timeout(deadline.saturating_duration_since(Instant::now()));
            } else {
                thread::park();
            }
        }
    }
}

struct ThreadWake(Thread);

impl Wake for ThreadWake {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

fn shared_warning(watches: &[Arc<Watch>], message: &str) {
    if let Some((first, rest)) = watches.split_first() {
        // The production logger forwards this diagnostic to the first group.
        first.in_scope(|| log::warn!("{message}"));
        for watch in rest {
            watch.in_scope(|| tracing::warn!(parent: &watch.span, "{message}"));
        }
    } else {
        log::warn!("{message}");
    }
}

type EntryKey = (PathBuf, bool);

struct Entry {
    watches: Vec<Arc<Watch>>,
    folder: Option<backend::Folder>,
    previous: Option<FileWatchProbe>,
    next: Instant,
    change: Option<Change>,
    check: Option<PendingCheck>,
}

impl Entry {
    fn finish(
        &mut self,
        service: &Service,
        result: Result<Check, FileWatchProbe>,
        change: Option<Change>,
    ) -> Option<Check> {
        match result {
            Ok(check) if self.folder.is_none() => Some(check),
            Ok(check) => {
                let present = check.probe.is_present();
                let events = if let Some(change) = change
                    && !matches!(change, Change::CheckFolder)
                {
                    change.events(present)
                } else if self.previous.as_ref() != Some(&check.probe) {
                    vec![if present {
                        FileWatchEvent::Changed
                    } else {
                        FileWatchEvent::Removed
                    }]
                } else {
                    Vec::new()
                };
                self.previous = Some(check.probe);
                if !events.is_empty() {
                    for watch in &self.watches {
                        watch.in_scope(|| service.publish(watch, events.clone(), false));
                    }
                }
                None
            }
            Err(FileWatchProbe::FolderMissing) => {
                self.folder_removed(service);
                None
            }
            Err(_) if self.folder.is_none() => {
                service.registration_failed(&self.watches, FileWatchRefusal::Unavailable);
                None
            }
            Err(_) => {
                shared_warning(&self.watches, "file watch probe failed (unavailable)");
                for watch in &self.watches {
                    watch.in_scope(|| service.publish(watch, vec![FileWatchEvent::Rescan], false));
                }
                None
            }
        }
    }

    fn folder_removed(&self, service: &Service) {
        for watch in &self.watches {
            watch.in_scope(|| service.publish(watch, vec![FileWatchEvent::FolderRemoved], true));
        }
    }
}

struct PendingCheck {
    receiver: mpsc::Receiver<Result<Check, FileWatchProbe>>,
    deadline: Option<Instant>,
    change: Option<Change>,
}

// The OS may keep a metadata call blocked after YARD reports a timeout.
// Keep its permit until the call actually returns, including across worker restarts.
struct CheckPermit;

impl CheckPermit {
    fn acquire() -> Option<Self> {
        CHECKS_RUNNING
            .try_update(Ordering::AcqRel, Ordering::Acquire, |running| {
                (running < CONCURRENT_CHECKS).then_some(running + 1)
            })
            .ok()
            .map(|_| Self)
    }
}

impl Drop for CheckPermit {
    fn drop(&mut self) {
        CHECKS_RUNNING.fetch_sub(1, Ordering::Release);
    }
}

struct Worker {
    backend: Backend,
    test: Option<Arc<dyn FileWatchBackend>>,
    inbox: Arc<Inbox>,
    thread: Thread,
    native: HashMap<FolderKey, PathBuf>,
    entries: HashMap<EntryKey, Entry>,
}

impl Worker {
    fn reconcile(&mut self, service: &Service, desired: Vec<Arc<Watch>>) {
        let mut by_file = HashMap::<EntryKey, Vec<_>>::new();
        for watch in desired {
            by_file
                .entry((watch.path.clone(), watch.polling))
                .or_default()
                .push(watch);
        }
        self.entries.retain(|key, entry| {
            by_file.get(key).is_some_and(|desired| {
                entry
                    .watches
                    .iter()
                    .any(|old| desired.iter().any(|watch| watch.id == old.id))
            })
        });
        for (key, mut watches) in by_file {
            let entry = self.entries.entry(key).or_insert_with(|| Entry {
                watches: Vec::new(),
                folder: None,
                previous: None,
                next: self.inbox.now(),
                change: None,
                check: None,
            });
            if let Some(folder) = &entry.folder {
                service.reserve_folder(&mut watches, &folder.key);
                service.mark_ready(&watches);
            }
            entry.watches = watches;
        }
        self.update_native();
    }

    fn update_native(&mut self) {
        let mut watches = HashMap::<_, (bool, Vec<_>)>::new();
        for ((_, polling), entry) in &self.entries {
            if !polling
                && !entry.watches.is_empty()
                && let Some(folder) = &entry.folder
            {
                watches
                    .entry(&folder.key)
                    .or_insert_with(|| (folder.case_sensitive, Vec::new()))
                    .1
                    .extend(entry.watches.iter().cloned());
            }
        }
        self.native.retain(|key, path| {
            if let Some((case_sensitive, watches)) = watches.remove(key) {
                self.inbox.set_watches(path, case_sensitive, watches);
                true
            } else {
                self.inbox.unregister(path);
                self.backend.unwatch(path);
                false
            }
        });
        if self.native.is_empty() {
            self.backend.release_native();
        }
    }

    fn register(&mut self, service: &Service, key: &EntryKey, check: Check) {
        // A freshly registered folder can occupy the old spelling of an
        // existing watch before its next identity check.
        if !key.1
            && let Some(old) = self.native.iter().find_map(|(identity, path)| {
                (check.folder.path == *path && check.folder.key != *identity)
                    .then(|| identity.clone())
            })
        {
            for entry in self.entries.values_mut() {
                if entry
                    .folder
                    .as_ref()
                    .is_some_and(|folder| folder.key == old)
                {
                    entry.folder_removed(service);
                    entry.watches.clear();
                    entry.folder = None;
                }
            }
            self.update_native();
        }
        let entry = self.entries.get_mut(key).unwrap();
        service.reserve_folder(&mut entry.watches, &check.folder.key);
        let Some(first) = entry.watches.first() else {
            return;
        };
        if !key.1 && !self.native.contains_key(&check.folder.key) {
            let path = &check.folder.path;
            self.inbox
                .set_watches(path, check.folder.case_sensitive, entry.watches.clone());
            if let Err(reason) = first.in_scope(|| self.backend.watch(path)) {
                self.inbox.unregister(path);
                service.registration_failed(&entry.watches, reason);
                return;
            }
            self.native.insert(check.folder.key.clone(), path.clone());
        }
        entry.folder = Some(check.folder);
        entry.previous = Some(check.probe);
        entry.next = self.inbox.now() + check_interval(key.1);
        service.mark_ready(&entry.watches);
    }

    fn process(&mut self, service: &Service, now: Instant) -> (Option<Instant>, Option<Instant>) {
        let batches = self
            .inbox
            .take_due(now)
            .into_iter()
            .collect::<HashMap<_, _>>();
        let mut real_deadline = None;
        let mut registrations = Vec::new();
        let mut update_native = false;

        for (key, entry) in &mut self.entries {
            let Some(watch) = entry.watches.first().cloned() else {
                continue;
            };
            if !key.1
                && let Some(folder) = &entry.folder
                && let Some(path) = self.native.get(&folder.key)
                && let Some(batch) = batches.get(path)
            {
                if batch.folder_removed {
                    entry.folder_removed(service);
                    continue;
                }
                if let Some(change) =
                    watch.in_scope(|| batch.classify(path, &watch, folder.case_sensitive))
                {
                    // An earlier due batch is still waiting for its check.
                    entry.change = Some(if entry.change.is_some() {
                        Change::Rescan
                    } else {
                        change
                    });
                }
            }
            if let Some(pending) = &mut entry.check {
                let result = match pending.receiver.try_recv() {
                    Ok(result) => Some(result),
                    Err(mpsc::TryRecvError::Disconnected) => Some(Err(FileWatchProbe::Unavailable)),
                    Err(mpsc::TryRecvError::Empty) => None,
                };
                if let Some(result) = result {
                    let pending = entry.check.take().unwrap();
                    if pending.deadline.is_some()
                        && let Some(check) = entry.finish(service, result, pending.change)
                    {
                        registrations.push((key.clone(), check));
                    }
                    if entry.folder.is_none() {
                        // Registration will install the first baseline or end the entry.
                        continue;
                    }
                    entry.next = self.inbox.now() + check_interval(key.1);
                } else {
                    if let Some(deadline) = pending.deadline {
                        if deadline <= Instant::now() {
                            // Discard the late result and keep this entry from
                            // scheduling another call while the first is blocked.
                            pending.deadline = None;
                            let change = pending.change.take();
                            entry.finish(service, Err(FileWatchProbe::Unavailable), change);
                        } else {
                            earliest(&mut real_deadline, deadline);
                        }
                    }
                    continue;
                }
            }
            if entry.change.is_none() && entry.next > now {
                continue;
            }
            let Some(permit) = CheckPermit::acquire() else {
                earliest(&mut real_deadline, Instant::now() + CHECK_RETRY);
                continue;
            };
            let deadline = Instant::now() + CHECK_TIMEOUT;
            let (sender, receiver) = mpsc::channel();
            let test = self.test.clone();
            let registered = entry.folder.as_ref().map(|folder| folder.key.clone());
            let worker = self.thread.clone();
            let started = thread::Builder::new()
                .name("yard-file-watch-check".into())
                .spawn(move || {
                    let result = watch.in_scope(|| {
                        backend::check(
                            test.as_deref(),
                            &watch.path,
                            registered.as_ref(),
                            watch.polling,
                        )
                    });
                    drop(permit);
                    let result = if Instant::now() <= deadline {
                        result
                    } else {
                        Err(FileWatchProbe::Unavailable)
                    };
                    let _ = sender.send(result);
                    worker.unpark();
                });
            let change = entry.change.take();
            if started.is_ok() {
                entry.check = Some(PendingCheck {
                    receiver,
                    deadline: Some(deadline),
                    change,
                });
                earliest(&mut real_deadline, deadline);
            } else {
                entry.finish(service, Err(FileWatchProbe::Unavailable), change);
                entry.next = self.inbox.now() + check_interval(key.1);
            }
        }
        for (key, check) in registrations {
            self.register(service, &key, check);
            update_native |= !key.1;
        }
        if update_native {
            self.update_native();
        }
        let next = self
            .inbox
            .next_deadline()
            .into_iter()
            .chain(
                self.entries
                    .values()
                    .filter(|entry| {
                        entry.folder.is_some() && entry.check.is_none() && entry.next > now
                    })
                    .map(|entry| entry.next),
            )
            .min();
        (next, real_deadline)
    }
}

fn check_interval(polling: bool) -> Duration {
    if polling {
        POLL_INTERVAL
    } else {
        NATIVE_CHECK_INTERVAL
    }
}

fn earliest(current: &mut Option<Instant>, value: Instant) {
    *current = Some(current.map_or(value, |other| value.min(other)));
}
