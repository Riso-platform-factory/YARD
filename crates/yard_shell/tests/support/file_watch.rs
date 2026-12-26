use gpui::TestAppContext;
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Condvar, Mutex, mpsc},
    task::{Context, Poll, Waker},
    thread::{self, ThreadId},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use yard_shell::{
    FileWatchBackend, FileWatchClock, FileWatchProbe, FileWatchRefusal, RawWatchEvent,
};

pub const WAIT: Duration = Duration::from_secs(3);
pub const QUIET_WAIT: Duration = Duration::from_millis(30);

pub fn sample_time(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

pub fn present(len: u64, secs: u64) -> FileWatchProbe {
    FileWatchProbe::Present {
        len,
        modified: Some(sample_time(secs)),
    }
}

pub fn present_with_id(len: u64, secs: u64, dev: u64, id: u128) -> FileWatchProbe {
    FileWatchProbe::PresentWithIdentity {
        len,
        modified: Some(sample_time(secs)),
        identity: (dev, id),
    }
}

struct SleepWaiter {
    id: u64,
    duration: Duration,
    deadline: Duration,
    fired: bool,
    waker: Option<Waker>,
}

struct ClockState {
    epoch: Instant,
    now: Duration,
    next_id: u64,
    waiters: Vec<SleepWaiter>,
    sleep_calls: Vec<(Duration, ThreadId)>,
}

#[derive(Clone)]
pub struct ManualWatchClock {
    shared: Arc<(Mutex<ClockState>, Condvar)>,
}

impl ManualWatchClock {
    pub fn new() -> Self {
        Self {
            shared: Arc::new((
                Mutex::new(ClockState {
                    epoch: Instant::now(),
                    now: Duration::ZERO,
                    next_id: 1,
                    waiters: Vec::new(),
                    sleep_calls: Vec::new(),
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn advance(&self, delta: Duration) {
        let (lock, cvar) = &*self.shared;
        let wakers = {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.now += delta;
            let now = state.now;
            let mut wakers = Vec::new();
            for waiter in &mut state.waiters {
                if !waiter.fired && waiter.deadline <= now {
                    waiter.fired = true;
                    if let Some(waker) = waiter.waker.take() {
                        wakers.push(waker);
                    }
                }
            }
            cvar.notify_all();
            wakers
        };
        for waker in wakers {
            waker.wake();
        }
    }

    /// Waits until at least one timer is actively polled on this clock.
    pub fn wait_for_polled_sleep(&self, timeout: Duration) {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !state
            .waiters
            .iter()
            .any(|waiter| !waiter.fired && waiter.waker.is_some())
        {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .expect("timed out waiting for a polled file-watch timer");
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out()
                && !state
                    .waiters
                    .iter()
                    .any(|waiter| !waiter.fired && waiter.waker.is_some())
            {
                panic!("timed out waiting for a polled file-watch timer");
            }
        }
    }

    /// Waits until an active polled timer matches `predicate` on its requested duration.
    #[track_caller]
    pub fn wait_for_polled_sleep_matching(
        &self,
        timeout: Duration,
        predicate: impl Fn(Duration) -> bool,
    ) {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        let matches = |state: &ClockState| {
            state
                .waiters
                .iter()
                .any(|waiter| !waiter.fired && waiter.waker.is_some() && predicate(waiter.duration))
        };
        while !matches(&state) {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .expect("timed out waiting for a matching polled file-watch timer");
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() && !matches(&state) {
                panic!("timed out waiting for a matching polled file-watch timer");
            }
        }
    }

    pub fn sleep_calls(&self) -> Vec<(Duration, ThreadId)> {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .sleep_calls
            .clone()
    }

    pub fn active_timer_count(&self) -> usize {
        let (lock, _) = &*self.shared;
        lock.lock().unwrap_or_else(|e| e.into_inner()).waiters.len()
    }

    pub fn wait_for_zero_active_timers(&self, timeout: Duration) {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !state.waiters.is_empty() {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .expect("timed out waiting for active file-watch timers to drop");
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() && !state.waiters.is_empty() {
                panic!("timed out waiting for active file-watch timers to drop");
            }
        }
    }
}

struct ManualSleep {
    id: u64,
    shared: Arc<(Mutex<ClockState>, Condvar)>,
}

impl Future for ManualSleep {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(waiter) = state.waiters.iter_mut().find(|w| w.id == self.id) {
            if waiter.fired {
                return Poll::Ready(());
            }
            waiter.waker = Some(cx.waker().clone());
            cvar.notify_all();
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    }
}

impl Drop for ManualSleep {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.waiters.retain(|w| w.id != self.id);
        cvar.notify_all();
    }
}

impl FileWatchClock for ManualWatchClock {
    fn now(&self) -> Instant {
        let (lock, _) = &*self.shared;
        let state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.epoch + state.now
    }

    fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        let id = state.next_id;
        state.next_id += 1;
        let deadline = state.now + duration;
        let fired = duration.is_zero();
        state.sleep_calls.push((duration, thread::current().id()));
        state.waiters.push(SleepWaiter {
            id,
            duration,
            deadline,
            fired,
            waker: None,
        });
        cvar.notify_all();
        Box::pin(ManualSleep {
            id,
            shared: self.shared.clone(),
        })
    }
}

type WatchGate = (
    mpsc::SyncSender<PathBuf>,
    mpsc::Receiver<Result<(), FileWatchRefusal>>,
);
type ProbeGate = (mpsc::SyncSender<PathBuf>, mpsc::Receiver<FileWatchProbe>);
type WorkerStartGate = (mpsc::SyncSender<ThreadId>, mpsc::Receiver<()>);

struct BackendState {
    emit: Option<Arc<dyn Fn(RawWatchEvent) + Send + Sync>>,
    watch_calls: Vec<(PathBuf, ThreadId)>,
    unwatch_calls: Vec<(PathBuf, ThreadId)>,
    probe_calls: Vec<(PathBuf, ThreadId)>,
    worker_starts: Vec<ThreadId>,
    active_folders: HashSet<PathBuf>,
    probes: HashMap<PathBuf, FileWatchProbe>,
    default_probe: FileWatchProbe,
    watch_results: HashMap<PathBuf, (Result<(), FileWatchRefusal>, Option<String>)>,
    case_sensitivity: HashMap<PathBuf, bool>,
    resolved_folders: HashMap<PathBuf, PathBuf>,
    next_watch_gate: Option<WatchGate>,
    next_worker_start_gate: Option<WorkerStartGate>,
    probe_gates: HashMap<PathBuf, ProbeGate>,
}

#[derive(Clone)]
pub struct FakeWatchBackend {
    shared: Arc<(Mutex<BackendState>, Condvar)>,
}

impl FakeWatchBackend {
    pub fn new() -> Self {
        Self {
            shared: Arc::new((
                Mutex::new(BackendState {
                    emit: None,
                    watch_calls: Vec::new(),
                    unwatch_calls: Vec::new(),
                    probe_calls: Vec::new(),
                    worker_starts: Vec::new(),
                    active_folders: HashSet::new(),
                    probes: HashMap::new(),
                    default_probe: present(16, 1),
                    watch_results: HashMap::new(),
                    case_sensitivity: HashMap::new(),
                    resolved_folders: HashMap::new(),
                    next_watch_gate: None,
                    next_worker_start_gate: None,
                    probe_gates: HashMap::new(),
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn set_probe(&self, path: &Path, probe: FileWatchProbe) {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .probes
            .insert(path.to_path_buf(), probe);
    }

    pub fn set_case_sensitive(&self, folder: &Path, case_sensitive: bool) {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .case_sensitivity
            .insert(folder.to_path_buf(), case_sensitive);
    }

    pub fn set_resolved_folder(&self, requested: &Path, physical: &Path) {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .resolved_folders
            .insert(requested.to_path_buf(), physical.to_path_buf());
    }

    pub fn fail_watch_with_notify_error(
        &self,
        folder: &Path,
        reason: FileWatchRefusal,
        notify_error: impl Into<String>,
    ) {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .watch_results
            .insert(
                folder.to_path_buf(),
                (Err(reason), Some(notify_error.into())),
            );
    }

    pub fn clear_watch_result(&self, folder: &Path) {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .watch_results
            .remove(folder);
    }

    /// Blocks the next `before_worker_start` call until the returned release channel fires.
    pub fn block_next_worker_start(&self) -> (mpsc::Receiver<ThreadId>, mpsc::SyncSender<()>) {
        let (entered_tx, entered_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .next_worker_start_gate = Some((entered_tx, release_rx));
        (entered_rx, release_tx)
    }

    /// Blocks the next `probe` call for `path` until the returned release channel sends a probe.
    pub fn block_next_probe(
        &self,
        path: &Path,
    ) -> (mpsc::Receiver<PathBuf>, mpsc::SyncSender<FileWatchProbe>) {
        let (entered_tx, entered_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .probe_gates
            .insert(path.to_path_buf(), (entered_tx, release_rx));
        (entered_rx, release_tx)
    }

    pub fn worker_start_count(&self) -> usize {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .worker_starts
            .len()
    }

    pub fn worker_start_threads(&self) -> Vec<ThreadId> {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .worker_starts
            .clone()
    }

    /// Waits until the worker's own reference to the emit sink has been dropped (i.e. worker exited).
    pub fn wait_for_worker_exit(&self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            let exited = {
                let (lock, _) = &*self.shared;
                let state = lock.lock().unwrap_or_else(|e| e.into_inner());
                state
                    .emit
                    .as_ref()
                    .is_some_and(|emit| Arc::strong_count(emit) == 1)
            };
            if exited {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for file-watch worker to exit"
            );
            thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn emit(&self, event: RawWatchEvent) {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + WAIT;
        let emit = {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            while state.emit.is_none() {
                let remaining = deadline
                    .checked_duration_since(Instant::now())
                    .expect("timed out waiting for FileWatchBackend::start");
                let (guard, result) = cvar
                    .wait_timeout(state, remaining)
                    .unwrap_or_else(|e| e.into_inner());
                state = guard;
                if result.timed_out() && state.emit.is_none() {
                    panic!("timed out waiting for FileWatchBackend::start");
                }
            }
            state.emit.clone().unwrap()
        };
        emit(event);
    }

    /// Blocks the next `watch_folder` call until the returned release channel receives a result.
    pub fn block_next_watch(
        &self,
    ) -> (
        mpsc::Receiver<PathBuf>,
        mpsc::SyncSender<Result<(), FileWatchRefusal>>,
    ) {
        let (entered_tx, entered_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .next_watch_gate = Some((entered_tx, release_rx));
        (entered_rx, release_tx)
    }

    pub fn watch_count(&self, folder: &Path) -> usize {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .watch_calls
            .iter()
            .filter(|(path, _)| path == folder)
            .count()
    }

    pub fn total_watch_calls(&self) -> usize {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .watch_calls
            .len()
    }

    pub fn unwatch_count(&self, folder: &Path) -> usize {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwatch_calls
            .iter()
            .filter(|(path, _)| path == folder)
            .count()
    }

    pub fn is_watching(&self, folder: &Path) -> bool {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_folders
            .contains(folder)
    }

    pub fn probe_count(&self, path: &Path) -> usize {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .probe_calls
            .iter()
            .filter(|(recorded, _)| recorded == path)
            .count()
    }

    pub fn watch_threads(&self) -> Vec<ThreadId> {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .watch_calls
            .iter()
            .map(|(_, thread)| *thread)
            .collect()
    }

    pub fn unwatch_threads(&self) -> Vec<ThreadId> {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwatch_calls
            .iter()
            .map(|(_, thread)| *thread)
            .collect()
    }

    pub fn probe_threads(&self) -> Vec<ThreadId> {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .probe_calls
            .iter()
            .map(|(_, thread)| *thread)
            .collect()
    }

    pub fn wait_for_watch_count(&self, folder: &Path, expected: usize, timeout: Duration) {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        let matches = |state: &BackendState| {
            state
                .watch_calls
                .iter()
                .filter(|(path, _)| path == folder)
                .count()
                >= expected
        };
        while !matches(&state) {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .unwrap_or_else(|| {
                    panic!(
                        "timed out waiting for watch_folder count >= {expected} on {}",
                        folder.display()
                    )
                });
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() && !matches(&state) {
                panic!(
                    "timed out waiting for watch_folder count >= {expected} on {}",
                    folder.display()
                );
            }
        }
    }

    pub fn wait_for_unwatch_count(&self, folder: &Path, expected: usize, timeout: Duration) {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        let matches = |state: &BackendState| {
            state
                .unwatch_calls
                .iter()
                .filter(|(path, _)| path == folder)
                .count()
                >= expected
        };
        while !matches(&state) {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .unwrap_or_else(|| {
                    panic!(
                        "timed out waiting for unwatch_folder count >= {expected} on {}",
                        folder.display()
                    )
                });
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() && !matches(&state) {
                panic!(
                    "timed out waiting for unwatch_folder count >= {expected} on {}",
                    folder.display()
                );
            }
        }
    }

    pub fn wait_for_probe_count(&self, path: &Path, min_count: usize, timeout: Duration) {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        let matches = |state: &BackendState| {
            state
                .probe_calls
                .iter()
                .filter(|(recorded, _)| recorded == path)
                .count()
                >= min_count
        };
        while !matches(&state) {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .unwrap_or_else(|| {
                    panic!(
                        "timed out waiting for probe count >= {min_count} on {}",
                        path.display()
                    )
                });
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() && !matches(&state) {
                panic!(
                    "timed out waiting for probe count >= {min_count} on {}",
                    path.display()
                );
            }
        }
    }
}

impl FileWatchBackend for FakeWatchBackend {
    fn before_worker_start(&self) {
        let caller = thread::current().id();
        let gate = {
            let (lock, cvar) = &*self.shared;
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.worker_starts.push(caller);
            cvar.notify_all();
            state.next_worker_start_gate.take()
        };
        if let Some((entered_tx, release_rx)) = gate {
            let _ = entered_tx.send(caller);
            let _ = release_rx.recv();
        }
    }

    fn case_sensitive(&self, folder: &Path) -> bool {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .case_sensitivity
            .get(folder)
            .copied()
            .unwrap_or(true)
    }

    fn resolve_folder(&self, folder: &Path) -> PathBuf {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .resolved_folders
            .get(folder)
            .cloned()
            .unwrap_or_else(|| folder.to_owned())
    }

    fn start(&self, emit: Arc<dyn Fn(RawWatchEvent) + Send + Sync>) {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.emit = Some(emit);
        cvar.notify_all();
    }

    fn watch_folder(&self, folder: &Path) -> Result<(), FileWatchRefusal> {
        let caller = thread::current().id();
        let (gate, configured) = {
            let (lock, _) = &*self.shared;
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            (
                state.next_watch_gate.take(),
                state.watch_results.get(folder).cloned(),
            )
        };
        let result = if let Some((entered_tx, release_rx)) = gate {
            let _ = entered_tx.send(folder.to_path_buf());
            release_rx.recv().unwrap_or(Ok(()))
        } else if let Some((result, notify_error)) = configured {
            if let Some(message) = notify_error {
                log::error!(target: "notify::backend", "{message}");
            }
            result
        } else {
            Ok(())
        };
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.watch_calls.push((folder.to_path_buf(), caller));
        if result.is_ok() {
            state.active_folders.insert(folder.to_path_buf());
        }
        cvar.notify_all();
        result
    }

    fn unwatch_folder(&self, folder: &Path) {
        let caller = thread::current().id();
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.unwatch_calls.push((folder.to_path_buf(), caller));
        state.active_folders.remove(folder);
        cvar.notify_all();
    }

    fn probe(&self, path: &Path) -> FileWatchProbe {
        let caller = thread::current().id();
        let gate = {
            let (lock, _) = &*self.shared;
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.probe_gates.remove(path)
        };
        let gated_result = if let Some((entered_tx, release_rx)) = gate {
            let _ = entered_tx.send(path.to_path_buf());
            release_rx.recv().ok()
        } else {
            None
        };
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.probe_calls.push((path.to_path_buf(), caller));
        let result = gated_result.unwrap_or_else(|| {
            state
                .probes
                .get(path)
                .cloned()
                .unwrap_or_else(|| state.default_probe.clone())
        });
        cvar.notify_all();
        result
    }
}

/// Pumps the GPUI test app until `condition` returns `true` or `timeout` expires.
#[track_caller]
pub fn wait_until(
    app: &mut TestAppContext,
    timeout: Duration,
    mut condition: impl FnMut() -> bool,
) {
    let deadline = Instant::now() + timeout;
    loop {
        app.run_until_parked();
        if condition() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for file-watch condition"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

/// Pumps the GPUI test app briefly and asserts `condition` stays `true` throughout.
pub fn assert_stays(
    app: &mut TestAppContext,
    duration: Duration,
    mut condition: impl FnMut() -> bool,
) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        app.run_until_parked();
        assert!(
            condition(),
            "file-watch condition was violated during quiet window"
        );
        thread::sleep(Duration::from_millis(2));
    }
    app.run_until_parked();
    assert!(
        condition(),
        "file-watch condition was violated at end of quiet window"
    );
}
