use super::{
    Delivery, FileWatchBackend, FileWatchClock, FileWatchEvent, FileWatchProbe, FileWatchRefusal,
    RawWatchEvent,
    backend::{self, Backend, Check, Folder, FolderKey, Target},
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    task::{Context, Wake, Waker},
    thread::{self, Thread},
    time::{Duration, Instant},
};
use tracing::Span;

mod batches;
mod pool;
use batches::{Change, Inbox};
use pool::CheckPool;

const EXTENSION_LIMIT: usize = 64;
const FOLDER_LIMIT: usize = 256;
const POLL_INTERVAL: Duration = Duration::from_secs(1);
const NATIVE_CHECK_INTERVAL: Duration = Duration::from_secs(30);
const RETRY_INTERVAL: Duration = Duration::from_secs(5);
const MAX_REGISTRATION_BACKOFF: Duration = Duration::from_secs(60);
const CHECK_TIMEOUT: Duration = Duration::from_secs(1);
const CHECK_RETRY: Duration = Duration::from_millis(10);

type TestDriver = (Arc<dyn FileWatchBackend>, Arc<dyn FileWatchClock>);

pub(super) struct Service {
    driver: Option<TestDriver>,
    #[cfg(any(test, feature = "test-support"))]
    testing: bool,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    watches: HashMap<u64, Arc<Watch>>,
    extensions: HashMap<String, usize>,
    #[cfg(any(test, feature = "test-support"))]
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
}

impl State {
    fn remove(&mut self, id: u64) -> Option<Arc<Watch>> {
        let watch = self.watches.remove(&id)?;
        #[cfg(any(test, feature = "test-support"))]
        self.ready.remove(&id);
        match self.extensions.get_mut(&watch.extension).unwrap() {
            count @ 2.. => *count -= 1,
            _ => {
                self.extensions.remove(&watch.extension);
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
    pub(super) fn new(
        driver: Option<TestDriver>,
        #[cfg(any(test, feature = "test-support"))] testing: bool,
    ) -> Self {
        Self {
            driver,
            #[cfg(any(test, feature = "test-support"))]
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
        #[cfg(any(test, feature = "test-support"))]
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

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn ready_for_tests(&self, id: u64) -> bool {
        self.state.lock().unwrap().ready.contains(&id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn worker_running_for_tests(&self) -> bool {
        self.state.lock().unwrap().worker.is_some()
    }

    #[cfg(any(test, feature = "test-support"))]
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
            checks: CheckPool::acquire(),
        };
        let mut timer = None;

        loop {
            let desired = {
                let mut state = self.state.lock().unwrap();
                std::mem::take(&mut state.dirty)
                    .then(|| state.watches.values().cloned().collect::<Vec<_>>())
            };
            if let Some(desired) = desired {
                worker.reconcile(
                    #[cfg(any(test, feature = "test-support"))]
                    self,
                    desired,
                );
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

#[derive(Clone, Copy, PartialEq)]
enum Retry {
    Missing,
    Unavailable,
    FolderLimit,
}

struct RegistrationRetry {
    reason: Retry,
    at: Instant,
    delay: Duration,
}

struct Entry {
    watches: Vec<Arc<Watch>>,
    // Keep the resolved identity and baseline even if native registration fails.
    folder: Option<Folder>,
    target: Option<Target>,
    target_skipped: bool,
    previous: Option<FileWatchProbe>,
    retry: Option<RegistrationRetry>,
    next: Instant,
    change: Option<Change>,
    check: Option<PendingCheck>,
}

impl Entry {
    fn folders(&self) -> impl Iterator<Item = &Folder> {
        self.folder.iter().chain(
            self.target
                .iter()
                .map(|target| &target.folder)
                .filter(|target| {
                    self.folder
                        .as_ref()
                        .is_none_or(|folder| folder.key != target.key)
                }),
        )
    }

    fn needs_registration(&self, check: &Check, now: Instant) -> bool {
        self.folder.is_none()
            || self.retry.as_ref().is_some_and(|retry| retry.at <= now)
            || self.target != check.target
            || self.target_skipped
    }

    fn next_deadline(&self) -> Instant {
        match &self.retry {
            Some(retry) if retry.reason == Retry::Missing => retry.at,
            Some(retry) => self.next.min(retry.at),
            None => self.next,
        }
    }

    fn check_interval(&self) -> Duration {
        let watch = &self.watches[0];
        // The native watch on the resolved folder misses changes to an alias above it.
        let through_alias = self.folder.as_ref().is_some_and(|folder| {
            let requested = watch
                .path
                .parent()
                .expect("absolute file path has a parent");
            !same_folder_path(requested, &folder.path)
        });
        if watch.polling {
            POLL_INTERVAL
        } else if self.retry.is_some() || self.target_skipped || through_alias {
            RETRY_INTERVAL
        } else {
            NATIVE_CHECK_INTERVAL
        }
    }

    fn retrying(&self, reason: Retry) -> bool {
        self.retry
            .as_ref()
            .is_some_and(|retry| retry.reason == reason)
    }

    fn retry(&mut self, reason: Retry, now: Instant) {
        let delay = if self.watches[0].polling {
            POLL_INTERVAL
        } else {
            let delay = self
                .retry
                .as_ref()
                .filter(|retry| retry.reason == reason && reason != Retry::FolderLimit)
                .map_or(RETRY_INTERVAL, |retry| {
                    (retry.delay * 2).min(MAX_REGISTRATION_BACKOFF)
                });
            let backoff_s = delay.as_secs();
            for watch in &self.watches {
                watch.in_scope(|| tracing::debug!(backoff_s, "native watch retry scheduled"));
            }
            delay
        };
        self.retry = Some(RegistrationRetry {
            reason,
            at: now + delay,
            delay,
        });
    }

    fn registration_failed(&mut self, service: &Service, reason: FileWatchRefusal, now: Instant) {
        if !self.retrying(Retry::Unavailable) {
            shared_warning(
                &self.watches,
                &format!("file watch registration failed ({})", reason.reason()),
            );
        }
        if reason != FileWatchRefusal::Unavailable {
            for watch in &self.watches {
                watch.in_scope(|| reason.report(&watch.span));
                service.publish(watch, vec![FileWatchEvent::Refused(reason)], true);
            }
            return;
        }
        self.retry(Retry::Unavailable, now);
    }

    fn failed_check(&mut self, service: &Service, reason: FileWatchProbe, now: Instant) {
        if reason == FileWatchProbe::FolderMissing {
            self.folder_removed(service, now);
        } else if self.retrying(Retry::Missing) {
            self.retry(Retry::Missing, now);
        } else if self.folder.is_none() || self.retry.is_some() {
            if self.retry.as_ref().is_none_or(|retry| retry.at <= now) {
                self.registration_failed(service, FileWatchRefusal::Unavailable, now);
            }
        } else {
            shared_warning(&self.watches, "file watch probe failed (unavailable)");
            for watch in &self.watches {
                watch.in_scope(|| service.publish(watch, vec![FileWatchEvent::Rescan], false));
            }
        }
        self.next = now + self.check_interval();
    }

    fn observe(&mut self, service: &Service, probe: FileWatchProbe, change: Option<Change>) {
        let present = probe.is_present();
        let changed = self.previous.as_ref().is_some_and(|old| *old != probe);
        self.previous = Some(probe);
        let events = if let Some(change) = change
            && !matches!(change, Change::CheckFolder)
        {
            change.events(present)
        } else if changed {
            vec![if present {
                FileWatchEvent::Changed
            } else {
                FileWatchEvent::Removed
            }]
        } else {
            return;
        };
        if !events.is_empty() {
            for watch in &self.watches {
                watch.in_scope(|| service.publish(watch, events.clone(), false));
            }
        }
    }

    fn folder_removed(&mut self, service: &Service, now: Instant) {
        if !self.retrying(Retry::Missing) {
            self.folder = None;
            self.target = None;
            self.target_skipped = false;
            self.previous = None;
            self.change = None;
            self.check = None;
            for watch in &self.watches {
                watch.in_scope(|| {
                    tracing::debug!("waiting for watched folder");
                    service.publish(watch, vec![FileWatchEvent::FolderRemoved], false);
                });
            }
        }
        self.retry(Retry::Missing, now);
    }
}

struct PendingCheck {
    receiver: mpsc::Receiver<Result<Check, FileWatchProbe>>,
    deadline: Option<Instant>,
    change: Option<Change>,
}

struct Worker {
    backend: Backend,
    test: Option<Arc<dyn FileWatchBackend>>,
    inbox: Arc<Inbox>,
    checks: CheckPool,
    native: HashMap<FolderKey, PathBuf>,
    entries: HashMap<EntryKey, Entry>,
}

impl Worker {
    fn reconcile(
        &mut self,
        #[cfg(any(test, feature = "test-support"))] service: &Service,
        desired: Vec<Arc<Watch>>,
    ) {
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
        for (key, watches) in by_file {
            let entry = self.entries.entry(key).or_insert_with(|| Entry {
                watches: Vec::new(),
                folder: None,
                target: None,
                target_skipped: false,
                previous: None,
                retry: None,
                next: self.inbox.now(),
                change: None,
                check: None,
            });
            #[cfg(any(test, feature = "test-support"))]
            if entry.folder.is_some() && entry.retry.is_none() {
                service.mark_ready(&watches);
            }
            if entry.retrying(Retry::Unavailable) {
                let joined = watches
                    .iter()
                    .filter(|watch| !entry.watches.iter().any(|old| old.id == watch.id))
                    .cloned()
                    .collect::<Vec<_>>();
                if !joined.is_empty() {
                    shared_warning(&joined, "file watch registration failed (unavailable)");
                }
            }
            entry.watches = watches;
        }
        self.update_native();
    }

    fn update_native(&mut self) {
        let mut watches = HashMap::<_, (bool, Vec<_>)>::new();
        for ((_, polling), entry) in &self.entries {
            if !polling && entry.retry.is_none() {
                for folder in entry.folders() {
                    watches
                        .entry(&folder.key)
                        .or_insert_with(|| (folder.case_sensitive, Vec::new()))
                        .1
                        .extend(entry.watches.iter().cloned());
                }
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

    // Entries own both reservations. A dropped or retargeted entry releases
    // its slot as soon as no other path refers to the same physical folder.
    fn has_capacity(&self, key: &FolderKey) -> bool {
        let mut folders = HashSet::new();
        for folder in self.entries.values().flat_map(Entry::folders) {
            if folder.key == *key {
                return true;
            }
            folders.insert(&folder.key);
        }
        folders.len() < FOLDER_LIMIT
    }

    fn retire_replaced(&mut self, service: &Service, folder: &Folder) {
        // A new watch can find the replacement before older entries run
        // their identity checks. Remove the stale native handle first.
        let Some(old) = self.native.iter().find_map(|(identity, path)| {
            (folder.path == *path && folder.key != *identity).then(|| identity.clone())
        }) else {
            return;
        };
        for entry in self.entries.values_mut() {
            if entry
                .folder
                .as_ref()
                .is_some_and(|folder| folder.key == old)
            {
                entry.folder_removed(service, self.inbox.now());
            } else if entry
                .target
                .as_ref()
                .is_some_and(|target| target.folder.key == old)
            {
                entry.target = None;
                entry.change = Some(Change::CheckFolder);
                thread::current().unpark();
            }
        }
        self.update_native();
    }

    fn watch_folder(&mut self, folder: &Folder, key: &EntryKey) -> Result<(), FileWatchRefusal> {
        if self.native.contains_key(&folder.key) {
            return Ok(());
        }
        let watches = &self.entries[key].watches;
        let path = &folder.path;
        self.inbox
            .set_watches(path, folder.case_sensitive, watches.clone());
        if let Err(reason) = watches[0].in_scope(|| self.backend.watch(path)) {
            self.inbox.unregister(path);
            return Err(reason);
        }
        self.native.insert(folder.key.clone(), path.clone());
        Ok(())
    }

    fn register(
        &mut self,
        service: &Service,
        key: &EntryKey,
        mut check: Check,
        change: Option<Change>,
    ) {
        let now = self.inbox.now();
        let current = &self.entries[key];
        if current.retry.as_ref().is_some_and(|retry| retry.at > now) {
            // A check queued before a folder replacement cannot restore its old watch.
            if !current.retrying(Retry::Missing) {
                let entry = self.entries.get_mut(key).unwrap();
                entry.observe(service, check.probe, None);
                entry.next = now + entry.check_interval();
            }
            return;
        }
        if let Some(folder) = &current.folder {
            // Later probes verify identity but need not resolve the canonical name again.
            check.folder = folder.clone();
        } else {
            self.retire_replaced(service, &check.folder);
            if !self.has_capacity(&check.folder.key) {
                let entry = self.entries.get_mut(key).unwrap();
                if entry.retry.is_none() {
                    let refusal = FileWatchRefusal::FolderLimitReached;
                    for watch in &entry.watches {
                        watch.in_scope(|| refusal.report(&watch.span));
                        service.publish(watch, vec![FileWatchEvent::Refused(refusal)], true);
                    }
                } else {
                    let recovered = entry.retrying(Retry::Missing);
                    entry.retry(Retry::FolderLimit, now);
                    entry.observe(service, check.probe, recovered.then_some(Change::Rescan));
                    entry.next = now + entry.check_interval();
                }
                return;
            }
        }
        if !key.1 && self.entries[key].target != check.target {
            if self.entries.get_mut(key).unwrap().target.take().is_some() {
                self.update_native();
            }
            if let Some(target) = &check.target {
                self.retire_replaced(service, &target.folder);
            }
        }
        let result = if key.1 {
            Ok(())
        } else {
            self.watch_folder(&check.folder, key)
        };
        let entry = self.entries.get_mut(key).unwrap();
        entry.folder.get_or_insert(check.folder);
        if let Err(reason) = result {
            entry.registration_failed(service, reason, now);
            if reason == FileWatchRefusal::Unavailable {
                entry.observe(service, check.probe, None);
            }
            entry.next = now + entry.check_interval();
            return;
        }

        let skipped = if let Some(target) = check.target {
            if !self.has_capacity(&target.folder.key) {
                if !self.entries[key].target_skipped {
                    self.entries[key].watches[0]
                        .in_scope(|| tracing::debug!("watch target at folder limit"));
                }
                true
            } else if self.watch_folder(&target.folder, key).is_err() {
                if !self.entries[key].target_skipped {
                    shared_warning(
                        &self.entries[key].watches,
                        "file watch target registration failed (unavailable)",
                    );
                }
                true
            } else {
                let entry = self.entries.get_mut(key).unwrap();
                entry.watches[0].in_scope(|| tracing::debug!("watching link target"));
                entry.target = Some(target);
                false
            }
        } else {
            false
        };
        let entry = self.entries.get_mut(key).unwrap();
        entry.target_skipped = skipped;
        let rescan = entry
            .retry
            .take()
            .is_some_and(|retry| retry.reason != Retry::FolderLimit);
        entry.next = self.inbox.now() + entry.check_interval();
        #[cfg(any(test, feature = "test-support"))]
        service.mark_ready(&entry.watches);
        if rescan && !key.1 {
            for watch in &entry.watches {
                watch.in_scope(|| tracing::debug!("native watch resumed"));
            }
        }
        entry.observe(
            service,
            check.probe,
            if rescan { Some(Change::Rescan) } else { change },
        );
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
            if !batches.is_empty()
                && !key.1
                && entry.retry.is_none()
                && let Some(folder) = &entry.folder
            {
                let batch_for = |folder: &Folder| {
                    let path = self.native.get(&folder.key)?;
                    Some((path, batches.get(path)?))
                };
                let batch = batch_for(folder);
                if batch.is_some_and(|(_, batch)| batch.folder_removed) {
                    entry.folder_removed(service, now);
                    update_native = true;
                    continue;
                }
                let change = watch.in_scope(|| {
                    let direct = batch.and_then(|(path, batch)| {
                        batch.classify(path, &watch.path, folder.case_sensitive)
                    });
                    direct.or_else(|| {
                        let target = entry.target.as_ref()?;
                        let (path, batch) = batch_for(&target.folder)?;
                        if batch.folder_removed {
                            return Some(Change::CheckFolder);
                        }
                        batch
                            .classify(path, &target.file, target.folder.case_sensitive)
                            .map(Change::through_link)
                    })
                });
                if let Some(change) = change {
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
                    let completed = self.inbox.now();
                    if pending.deadline.is_some() {
                        match result {
                            Ok(check) if entry.needs_registration(&check, completed) => {
                                registrations.push((key.clone(), check, pending.change));
                                continue;
                            }
                            Ok(check) => {
                                entry.next = completed + entry.check_interval();
                                entry.observe(service, check.probe, pending.change);
                            }
                            Err(reason) => {
                                update_native |= reason == FileWatchProbe::FolderMissing;
                                entry.failed_check(service, reason, completed);
                            }
                        }
                    } else {
                        entry.next = completed + entry.check_interval();
                    }
                } else {
                    if let Some(deadline) = pending.deadline {
                        if deadline <= Instant::now() {
                            // Discard the late result and keep this entry from
                            // scheduling another call while the first is blocked.
                            pending.deadline = None;
                            entry.failed_check(
                                service,
                                FileWatchProbe::Unavailable,
                                self.inbox.now(),
                            );
                        } else {
                            earliest(&mut real_deadline, deadline);
                        }
                    }
                    continue;
                }
            }
            if entry.change.is_none() && entry.next_deadline() > now {
                continue;
            }
            let deadline = Instant::now() + CHECK_TIMEOUT;
            let (sender, receiver) = mpsc::channel();
            let test = self.test.clone();
            let registered = entry.folder.as_ref().map(|folder| folder.key.clone());
            let worker = thread::current();
            let started = self.checks.submit(move || {
                let result = watch.in_scope(|| {
                    tracing::trace!("checking watched file");
                    backend::check(
                        test.as_deref(),
                        &watch.path,
                        registered.as_ref(),
                        watch.polling,
                    )
                });
                let result = if Instant::now() <= deadline {
                    result
                } else {
                    Err(FileWatchProbe::Unavailable)
                };
                // A dropped watch no longer needs the result.
                sender.send(result).ok();
                worker.unpark();
            });
            match started {
                Ok(true) => {
                    entry.check = Some(PendingCheck {
                        receiver,
                        deadline: Some(deadline),
                        change: entry.change.take(),
                    });
                    earliest(&mut real_deadline, deadline);
                }
                Ok(false) => earliest(&mut real_deadline, Instant::now() + CHECK_RETRY),
                Err(_) => {
                    entry.change = None;
                    entry.failed_check(service, FileWatchProbe::Unavailable, self.inbox.now());
                }
            }
        }
        for (key, check, change) in registrations {
            self.register(service, &key, check, change);
            if self.entries[&key].change.is_some() {
                // A second batch arrived during the check that changed registration.
                thread::current().unpark();
            }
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
                    .filter(|entry| entry.check.is_none())
                    .map(Entry::next_deadline)
                    .filter(|deadline| *deadline > now),
            )
            .min();
        (next, real_deadline)
    }
}

fn same_folder_path(requested: &Path, canonical: &Path) -> bool {
    // Windows canonicalization adds a verbatim prefix even without a junction.
    #[cfg(windows)]
    fn plain(path: &Path) -> (std::path::Prefix<'_>, &Path) {
        use std::path::{Component, Prefix};

        let mut parts = path.components();
        let Some(Component::Prefix(prefix)) = parts.next() else {
            unreachable!("absolute Windows paths have a prefix");
        };
        let prefix = match prefix.kind() {
            Prefix::VerbatimDisk(drive) => Prefix::Disk(drive),
            Prefix::VerbatimUNC(server, share) => Prefix::UNC(server, share),
            other => other,
        };
        (prefix, parts.as_path())
    }

    #[cfg(windows)]
    let (requested, canonical) = (plain(requested), plain(canonical));
    requested == canonical
}

fn earliest(current: &mut Option<Instant>, value: Instant) {
    *current = Some(current.map_or(value, |other| value.min(other)));
}
