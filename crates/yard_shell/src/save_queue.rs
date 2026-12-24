//! Delayed saves for one file. Capture on the main thread, write in the
//! background, and keep the result until the next change or flush.

use futures::{FutureExt as _, future::Shared};
use gpui::{App, Task};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SaveReason {
    Change,
    Quit,
}

impl SaveReason {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Change => "change",
            Self::Quit => "quit",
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

struct Queue {
    delay: Duration,
    max_wait: Option<Duration>,
    capture: Box<Capture>,
    quitting: Cell<bool>,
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
        cx: &App,
        delay: Duration,
        max_wait: Option<Duration>,
        on_quit: OnQuit,
        capture: impl Fn(&mut App, SaveReason) -> Option<Write> + 'static,
    ) -> Self {
        let queue = Rc::new(Queue {
            delay,
            max_wait,
            capture: Box::new(capture),
            quitting: Cell::new(false),
            timer: RefCell::default(),
            burst: Cell::default(),
            continuation: Cell::default(),
            last_write: RefCell::default(),
        });
        let weak = Rc::downgrade(&queue);
        cx.on_app_quit(move |cx| {
            // GPUI drops the windows before it polls the quit futures.
            let flush = weak.upgrade().and_then(|queue| {
                queue.quitting.set(true);
                let saves = SaveQueue(queue);
                let required = saves.waiting() || matches!(on_quit, OnQuit::Snapshot);
                saves.cancel();
                saves.0.start_write(cx, SaveReason::Quit, required);
                saves.0.last_write.take()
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

    pub(super) fn quitting(&self) -> bool {
        self.0.quitting.get()
    }

    pub(super) fn waiting(&self) -> bool {
        self.0.burst.get().is_some()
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
        let now = cx.background_executor().now();
        let quiet_until = now + queue.delay;
        if let Some(mut burst) = queue.burst.get() {
            // Session and bounds join the first 100 ms wait. State and
            // stores extend the quiet period up to the cap.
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
        let saved = cx
            .background_executor()
            .spawn(async move {
                if let Some(previous) = previous {
                    let saved = previous.await;
                    if saved && !required {
                        return true;
                    }
                }
                write.is_none_or(|write| write())
            })
            .shared();
        self.last_write.replace(Some(saved));
    }
}
