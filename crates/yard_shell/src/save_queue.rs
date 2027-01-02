//! Delayed saves for one file. Capture on the main thread, write in the
//! background, and keep the result until the next change or flush.

mod quit;
pub(super) use quit::Drain;
pub use quit::{commit_saves, prepare_to_quit};

use futures::{FutureExt as _, channel::oneshot, future::Shared};
#[cfg(any(test, feature = "test-support"))]
use gpui::AsyncApp;
use gpui::{App, Global, Task};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SaveReason {
    Change,
    Drain,
    Quit,
}

impl SaveReason {
    // The interactive drain reports errors once, without exposing paths in diagnostics.
    pub(super) fn write(self, path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
        if self == Self::Drain {
            yard_paths::write_atomic_without_logging_path(path, bytes)
        } else {
            yard_paths::write_atomic(path, bytes)
        }
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Change => "change",
            Self::Drain | Self::Quit => "quit",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum OnQuit {
    /// Session and node state need a final snapshot of the live windows.
    Snapshot,
    Pending,
}

/// Return true only when the write (including any required backup) succeeded.
/// A capture returning None intentionally skips the file.
pub(super) type Write = Box<dyn FnOnce() -> bool + Send>;
type Capture = dyn Fn(&mut App, SaveReason) -> Option<Write>;
type Saved = Shared<Task<bool>>;

pub(super) struct SaveQueue(Rc<Queue>);

#[derive(Default)]
struct SaveQueues {
    queues: Vec<Weak<Queue>>,
    draining: Weak<()>,
    database_wait: Option<Shared<oneshot::Receiver<bool>>>,
    warning: Option<gpui::Subscription>,
}

impl Global for SaveQueues {}

pub(super) fn has_saves(cx: &App) -> bool {
    !queues(cx).is_empty()
        || crate::data::pending_database(cx).is_some()
        || yard_settings::pending_writes(cx).is_some()
}

fn queues(cx: &App) -> Vec<SaveQueue> {
    cx.try_global::<SaveQueues>()
        .into_iter()
        .flat_map(|state| &state.queues)
        .filter_map(Weak::upgrade)
        .map(SaveQueue)
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SaveStatus {
    Changed,
    // Captured for the current pass, but the save or a guard may still fail.
    Captured,
    // The fallback can skip this version. A late open can still cancel quit.
    Prepared,
    // Only GPUI's final shutdown stops accepting changes.
    Quitting,
}

struct Queue {
    on_quit: OnQuit,
    status: Cell<SaveStatus>,
    delay: Duration,
    max_wait: Option<Duration>,
    capture: Box<Capture>,
    timer: RefCell<Option<Task<()>>>,
    burst: Cell<Option<Burst>>,
    continuation: Cell<Option<Burst>>,
    // A timer can be cancelled while awaiting this write. The flush still
    // owns a handle and can distinguish success from a failed, pending save.
    last_write: RefCell<Option<Saved>>,
}

#[derive(Clone, Copy)]
struct Burst {
    quiet_until: Instant,
    cap: Option<Instant>,
}

impl Burst {
    fn deadline(self) -> Instant {
        self.cap
            .map_or(self.quiet_until, |cap| cap.min(self.quiet_until))
    }
}

impl SaveQueue {
    pub(super) fn new(
        cx: &mut App,
        delay: Duration,
        max_wait: Option<Duration>,
        on_quit: OnQuit,
        capture: impl Fn(&mut App, SaveReason) -> Option<Write> + 'static,
    ) -> Self {
        let queue = Rc::new(Queue {
            on_quit,
            status: Cell::new(SaveStatus::Changed),
            delay,
            max_wait,
            capture: Box::new(capture),
            timer: RefCell::default(),
            burst: Cell::default(),
            continuation: Cell::default(),
            last_write: RefCell::default(),
        });
        let weak = Rc::downgrade(&queue);
        let queues = &mut cx.default_global::<SaveQueues>().queues;
        queues.retain(|queue| queue.strong_count() > 0);
        queues.push(weak.clone());
        cx.on_app_quit(move |cx| {
            // GPUI drops the windows before it polls the quit futures.
            let flush = weak.upgrade().and_then(|queue| {
                if matches!(
                    queue.status.replace(SaveStatus::Quitting),
                    SaveStatus::Quitting | SaveStatus::Prepared
                ) {
                    return None;
                }
                SaveQueue(queue).flush(cx, SaveReason::Quit)
            });
            async move {
                if let Some(flush) = flush {
                    flush.await;
                }
            }
        })
        .detach();
        Self(queue)
    }

    fn flush(&self, cx: &mut App, reason: SaveReason) -> Option<Saved> {
        let required = self.waiting() || matches!(self.0.on_quit, OnQuit::Snapshot);
        self.cancel();
        if reason == SaveReason::Drain {
            self.0.status.set(SaveStatus::Captured);
        }
        self.0.start_write(cx, reason, required);
        self.0.last_write.borrow().clone()
    }

    pub(super) fn quitting(&self) -> bool {
        self.0.status.get() == SaveStatus::Quitting
    }

    pub(super) fn waiting(&self) -> bool {
        self.0.burst.get().is_some()
    }

    /// A pending snapshot is newer than disk, including after a failed write.
    pub(super) fn pending(&self) -> bool {
        self.waiting()
            || self
                .0
                .last_write
                .borrow()
                .as_ref()
                .is_some_and(|write| write.clone().now_or_never() != Some(true))
    }

    pub(super) fn writing(&self) -> bool {
        self.0
            .last_write
            .borrow()
            .as_ref()
            .is_some_and(|write| write.clone().now_or_never().is_none())
    }

    pub(super) fn changed(&self, cx: &App) {
        let queue = &self.0;
        if self.quitting() {
            return;
        }
        queue.status.set(SaveStatus::Changed);
        let now = cx.background_executor().now();
        let quiet_until = now + queue.delay;
        if let Some(mut burst) = queue.burst.get() {
            // Session and bounds join the first 100 ms wait. Layouts,
            // state and stores extend the quiet period up to the cap.
            if burst.cap.is_some() {
                burst.quiet_until = quiet_until;
                queue.burst.set(Some(burst));
            }
            return;
        }
        // Continuous edits keep the next cap anchored to the preceding one.
        let first = queue
            .continuation
            .take()
            .filter(|last| now < last.quiet_until)
            .map_or(now, Burst::deadline);
        let cap = queue.max_wait.map(|wait| first + wait);
        queue.burst.set(Some(Burst { quiet_until, cap }));
        let weak = Rc::downgrade(queue);
        let previous = queue.last_write.borrow().clone();
        *queue.timer.borrow_mut() = Some(cx.spawn(async move |cx| {
            if let Some(previous) = previous {
                previous.await;
            }
            while let Some(queue) = weak.upgrade() {
                let Some(burst) = queue.burst.get() else {
                    return;
                };
                let executor = cx.background_executor();
                let delay = burst.deadline().saturating_duration_since(executor.now());
                if delay.is_zero() {
                    if let Some(timer) = queue.timer.take() {
                        timer.detach();
                    }
                    queue.burst.take();
                    queue
                        .continuation
                        .set((burst.deadline() < burst.quiet_until).then_some(burst));
                    cx.update(|cx| queue.start_write(cx, SaveReason::Change, true));
                    return;
                }
                drop(queue);
                executor.timer(delay).await;
            }
        }));
    }

    pub(super) fn cancel(&self) {
        self.0.timer.take();
        self.0.burst.take();
        self.0.continuation.take();
    }

    /// A window closing outside of quit shortens the wait for its last save.
    pub(super) fn flush_waiting(&self, cx: &mut App) {
        if self.waiting() {
            self.cancel();
            self.0.start_write(cx, SaveReason::Change, true);
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
struct WriteGate {
    release: RefCell<Option<oneshot::Sender<()>>>,
    wait: Shared<oneshot::Receiver<()>>,
}

#[cfg(any(test, feature = "test-support"))]
struct WriteGateGlobal(Rc<WriteGate>);

#[cfg(any(test, feature = "test-support"))]
impl Global for WriteGateGlobal {}

/// Handle that holds background save writes before they touch disk until
/// released or dropped.
#[cfg(any(test, feature = "test-support"))]
pub struct SaveWriteGate {
    gate: Rc<WriteGate>,
    app: AsyncApp,
}

#[cfg(any(test, feature = "test-support"))]
impl SaveWriteGate {
    /// Releases every held background save write and removes the gate.
    pub fn release(self, cx: &mut App) {
        if let Some(sender) = self.gate.release.borrow_mut().take() {
            // Fails only when the gated write already exited.
            sender.send(()).ok();
        }
        if cx
            .try_global::<WriteGateGlobal>()
            .is_some_and(|global| Rc::ptr_eq(&global.0, &self.gate))
        {
            cx.remove_global::<WriteGateGlobal>();
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Drop for SaveWriteGate {
    fn drop(&mut self) {
        if let Some(sender) = self.gate.release.borrow_mut().take() {
            // Fails only when the gated write already exited.
            sender.send(()).ok();
            let gate = self.gate.clone();
            self.app
                .spawn(async move |cx| {
                    cx.update(|cx| {
                        if cx
                            .try_global::<WriteGateGlobal>()
                            .is_some_and(|global| Rc::ptr_eq(&global.0, &gate))
                        {
                            cx.remove_global::<WriteGateGlobal>();
                        }
                    });
                })
                .detach();
        }
    }
}

/// Holds background save writes before writing until the returned handle is
/// released or dropped. Returns `None` outside tests.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn hold_save_writes(cx: &mut App) -> Option<SaveWriteGate> {
    if !cx.is_test() {
        return None;
    }
    let (sender, receiver) = oneshot::channel();
    let gate = Rc::new(WriteGate {
        release: RefCell::new(Some(sender)),
        wait: receiver.shared(),
    });
    cx.set_global(WriteGateGlobal(gate.clone()));
    Some(SaveWriteGate {
        gate,
        app: cx.to_async(),
    })
}

impl Queue {
    fn start_write(&self, cx: &mut App, reason: SaveReason, required: bool) {
        let previous = self.last_write.take();
        // Without a newer change, only a failed write needs another attempt.
        // If quit catches a write in flight, capture now and decide once it finishes.
        let previous_saved = previous
            .as_ref()
            .is_none_or(|write| write.clone().now_or_never() == Some(true));
        if !required && previous_saved {
            return;
        }
        let write = (self.capture)(cx, reason);
        if write.is_none() && previous_saved {
            self.last_write.replace(Some(Task::ready(true).shared()));
            return;
        }
        #[cfg(any(test, feature = "test-support"))]
        let gate = cx
            .is_test()
            .then(|| {
                cx.try_global::<WriteGateGlobal>()
                    .map(|global| global.0.wait.clone())
            })
            .flatten();
        let saved = cx
            .background_executor()
            .spawn(async move {
                if let Some(previous) = previous {
                    let saved = previous.await;
                    if saved && !required {
                        return true;
                    }
                }
                #[cfg(any(test, feature = "test-support"))]
                if let Some(gate) = gate {
                    // Fails only when the gate sender dropped to unblock the write.
                    gate.await.ok();
                }
                write.is_none_or(|write| write())
            })
            .shared();
        self.last_write.replace(Some(saved));
    }
}
