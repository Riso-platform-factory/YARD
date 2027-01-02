//! Application-owned background work started by extensions.

mod panic_boundary;
mod quit;
mod status;
pub use panic_boundary::in_background_job;
#[cfg(any(test, feature = "test-support"))]
pub use status::background_jobs_debug_visible_text;
pub use status::install_background_jobs_status;
pub(crate) use status::window_activation_changed;

use crate::Extension;
use futures::{
    FutureExt,
    channel::{mpsc, oneshot},
    future::Shared,
};
use gpui::{App, BackgroundExecutor, Global, SharedString};
use std::{
    collections::{BTreeMap, VecDeque},
    error::Error,
    fmt,
    future::Future,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tracing::{Dispatch, Instrument, Span, instrument::WithSubscriber};

const APP_LIMIT: usize = 4;
const EXTENSION_LIMIT: usize = 2;
const WAITING_LIMIT: usize = 32;
const FINISHED_LIMIT: usize = 10;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// A static operation key for logging and a localized title for display.
pub struct JobSpec {
    operation: &'static str,
    title: SharedString,
    failure_logged: bool,
    finish_on_delivery: bool,
}

impl JobSpec {
    // Subsystems that already report their failures retain ownership of that log.
    pub(crate) fn failure_logged(mut self) -> Self {
        self.failure_logged = true;
        self
    }

    // Keep the registry active until the foreground owner drops its delivery.
    pub(crate) fn finish_on_delivery(mut self) -> Self {
        self.finish_on_delivery = true;
        self
    }

    pub fn new(operation: &'static str, title: impl Into<SharedString>) -> Self {
        Self {
            operation,
            title: title.into(),
            failure_logged: false,
            finish_on_delivery: false,
        }
    }
}

/// Why an offered job could not be admitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobError {
    QueueFull,
    Quitting,
}

impl fmt::Display for JobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::QueueFull => "the background job queue is full",
            Self::Quitting => "the application is quitting",
        })
    }
}

impl Error for JobError {}

/// The outcome of admitted work. Error details are only delivered to the result consumer.
pub enum JobResult<T> {
    Ok(T),
    Cancelled,
    Failed(Box<dyn Error + Send + Sync>),
    Panicked,
}

impl<T: fmt::Debug> fmt::Debug for JobResult<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ok(value) => f.debug_tuple("Ok").field(value).finish(),
            Self::Cancelled => f.write_str("Cancelled"),
            Self::Failed(_) => f.write_str("Failed(..)"),
            Self::Panicked => f.write_str("Panicked"),
        }
    }
}

impl<T> JobResult<T> {
    fn outcome(&self) -> (JobState, &'static str) {
        match self {
            Self::Ok(_) => (JobState::Succeeded, "succeeded"),
            Self::Cancelled => (JobState::Cancelled, "cancelled"),
            Self::Failed(_) => (JobState::Failed, "failed"),
            Self::Panicked => (JobState::Failed, "panicked"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Running,
    Cancelling,
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    Indeterminate,
    Determinate { completed: f64, total: f64 },
}

impl Progress {
    fn normalized(self) -> Self {
        match self {
            Self::Determinate { completed, total } if total.is_finite() && total > 0. => {
                Self::Determinate {
                    completed: completed.max(0.).min(total),
                    total,
                }
            }
            _ => Self::Indeterminate,
        }
    }
}

/// An app-wide view of one job. All text is private display data.
#[derive(Clone)]
pub struct JobSnapshot {
    pub id: u64,
    pub title: SharedString,
    pub state: JobState,
    pub progress: Progress,
    pub status: Option<SharedString>,
    pub failure_message: Option<SharedString>,
}

pub fn background_jobs_snapshot(cx: &App) -> Vec<JobSnapshot> {
    let Some(registry) = cx.try_global::<AppJobs>() else {
        return Vec::new();
    };
    let schedule = registry.0.schedule.lock().unwrap();
    schedule
        .active
        .values()
        .map(|entry| entry.snapshot.clone())
        .chain(schedule.finished.iter().rev().cloned())
        .collect()
}

struct Cancellation {
    requested: AtomicBool,
    sender: Mutex<Option<oneshot::Sender<()>>>,
}

/// A clonable signal for cooperative cancellation.
#[derive(Clone)]
pub struct CancellationToken {
    signal: Arc<Cancellation>,
    receiver: Shared<oneshot::Receiver<()>>,
}

impl CancellationToken {
    fn new() -> Self {
        let (sender, receiver) = oneshot::channel();
        Self {
            signal: Arc::new(Cancellation {
                requested: AtomicBool::new(false),
                sender: Mutex::new(Some(sender)),
            }),
            receiver: receiver.shared(),
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.signal.requested.load(Ordering::Acquire)
    }

    pub async fn cancelled(&self) {
        if !self.is_cancelled() {
            // Fails only when the sender was dropped without cancelling.
            self.receiver.clone().await.ok();
        }
    }

    // Serialize a subsystem's commit claim with cancellation, so exactly one wins.
    pub(crate) fn run_unless_cancelled<T>(&self, claim: impl FnOnce() -> T) -> Option<T> {
        let _guard = self.signal.sender.lock().unwrap();
        (!self.is_cancelled()).then(claim)
    }

    fn request(&self) {
        let sender = {
            let mut sender = self.signal.sender.lock().unwrap();
            self.signal.requested.store(true, Ordering::Release);
            sender.take()
        };
        if let Some(sender) = sender {
            // Fails only when the caller stopped waiting.
            sender.send(()).ok();
        }
    }
}

/// The job's background-safe progress reporter and cancellation signal.
#[derive(Clone)]
pub struct JobContext {
    id: u64,
    registry: Weak<Registry>,
    token: CancellationToken,
    trace: Weak<JobTrace>,
}

impl JobContext {
    pub fn cancellation_token(&self) -> CancellationToken {
        self.token.clone()
    }

    pub fn progress(&self, progress: Progress) {
        if let (Some(registry), Some(trace)) = (self.registry.upgrade(), self.trace.upgrade()) {
            registry.progress(self.id, &trace, |entry| {
                entry.latest_progress = Some(progress.normalized());
            });
        }
    }

    /// Reports a localized line alongside progress. An empty line clears it.
    pub fn status(&self, text: impl Into<SharedString>) {
        if let (Some(registry), Some(trace)) = (self.registry.upgrade(), self.trace.upgrade()) {
            let text = text.into();
            registry.progress(self.id, &trace, |entry| entry.latest_status = Some(text));
        }
    }

    /// Sets the localized message to show only if this job fails or panics.
    pub fn failure_message(&self, text: impl Into<SharedString>) {
        if let (Some(registry), Some(trace)) = (self.registry.upgrade(), self.trace.upgrade()) {
            let text = text.into();
            let mut schedule = registry.schedule.lock().unwrap();
            let Some(entry) = schedule.active.get_mut(&self.id) else {
                return;
            };
            entry.failure_message = (!text.is_empty()).then_some(text);
            drop(schedule);
            trace.in_scope(|| tracing::trace!(job = self.id, "failure message set"));
        }
    }
}

/// A handle to app-owned work. Dropping the handle leaves the job running.
#[derive(Clone)]
pub struct JobHandle {
    id: u64,
    registry: Weak<Registry>,
}

impl JobHandle {
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn cancel(&self) {
        if let Some(registry) = self.registry.upgrade() {
            registry.cancel(self.id);
        }
    }
}

/// A handle to app-owned work and its single result consumer.
pub struct Job<T: Send + 'static> {
    handle: JobHandle,
    receiver: oneshot::Receiver<Delivery<T>>,
}

impl<T: Send + 'static> Job<T> {
    pub fn id(&self) -> u64 {
        self.handle.id()
    }

    pub fn cancel(&self) {
        self.handle.cancel();
    }

    pub fn handle(&self) -> JobHandle {
        self.handle.clone()
    }

    pub(crate) async fn delivery(self) -> Option<Delivery<T>> {
        self.receiver.await.ok()
    }

    /// Consumes the job's only result receiver.
    pub async fn result(self) -> JobResult<T> {
        match self.receiver.await {
            Ok(mut delivery) => delivery.outcome.take().expect("result delivered once"),
            Err(_) => JobResult::Cancelled,
        }
    }
}

impl<T: Send + 'static> fmt::Debug for Job<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Job").field("id", &self.id()).finish()
    }
}

impl Extension {
    /// Checks the same quit admission gate before opening an export chooser.
    pub(crate) fn refuse_job_while_quitting(&self, cx: &App, operation: &'static str) -> bool {
        let quitting = cx
            .try_global::<AppJobs>()
            .is_some_and(|jobs| jobs.0.schedule.lock().unwrap().quitting);
        if quitting {
            log_refusal(self.name.as_str(), operation, "quitting");
        }
        quitting
    }

    /// Offers an application-wide job. Its factory runs on GPUI's background executor.
    pub fn start_job<T, F>(
        &self,
        cx: &mut App,
        spec: JobSpec,
        factory: impl FnOnce(JobContext) -> F + Send + 'static,
    ) -> Result<Job<T>, JobError>
    where
        T: Send + 'static,
        F: Future<Output = JobResult<T>> + Send + 'static,
    {
        panic_boundary::install_hook();
        let registry = AppJobs::ensure(cx);
        let extension = self.name.as_str();
        let JobSpec {
            operation,
            title,
            failure_logged,
            finish_on_delivery,
        } = spec;
        let subscriber = tracing::dispatcher::get_default(Clone::clone);
        let (result, receiver) = oneshot::channel();
        let mut schedule = registry.schedule.lock().unwrap();
        let waiting = schedule
            .active
            .values()
            .filter(|entry| entry.pending.is_some())
            .count();
        let refusal = if schedule.quitting {
            Some((JobError::Quitting, "quitting"))
        } else if waiting >= WAITING_LIMIT && !schedule.can_start(extension) {
            Some((JobError::QueueFull, "queue-full"))
        } else {
            None
        };
        if let Some((error, reason)) = refusal {
            drop(schedule);
            let submit = log_refusal(extension, operation, reason);
            dispose(
                &registry.executor,
                factory,
                submit.clone(),
                subscriber,
                "factory-drop-panicked",
            );
            return Err(error);
        }

        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let ready = {
            let entry = schedule.active.entry(id);
            let std::collections::btree_map::Entry::Vacant(entry) = entry else {
                unreachable!("job IDs are unique");
            };
            entry.insert(Entry {
                snapshot: JobSnapshot {
                    id,
                    title,
                    state: JobState::Queued,
                    progress: Progress::Indeterminate,
                    status: None,
                    failure_message: None,
                },
                extension: self.name.clone(),
                operation,
                token: CancellationToken::new(),
                finish_on_delivery,
                pending: Some(Box::new(Work {
                    factory,
                    result,
                    subscriber,
                    failure_logged,
                    finish_on_delivery,
                })),
                latest_progress: None,
                latest_status: None,
                failure_message: None,
            });
            let ready = schedule.take_ready(registry);
            let notify = schedule.note_change();
            drop(schedule);
            notify_ui(notify);
            let _submission =
                tracing::info_span!("job-submit", extension, operation, result = "queued")
                    .entered();
            tracing::debug!(job = id, "accepted");
            ready
        };
        registry.launch(ready);
        Ok(Job {
            handle: JobHandle {
                id,
                registry: Arc::downgrade(registry),
            },
            receiver,
        })
    }
}

struct AppJobs(Arc<Registry>);
impl Global for AppJobs {}

impl AppJobs {
    fn ensure(cx: &mut App) -> &Arc<Registry> {
        if !cx.has_global::<AppJobs>() {
            let ui = cx
                .try_global::<status::JobNotifications>()
                .map(|ui| UiChanges::new(ui.0.clone()));
            cx.set_global(AppJobs(Arc::new(Registry {
                executor: cx.background_executor().clone(),
                schedule: Mutex::new(Schedule {
                    ui,
                    ..Schedule::default()
                }),
            })));
        }
        &cx.global::<AppJobs>().0
    }
}

struct Registry {
    executor: BackgroundExecutor,
    schedule: Mutex<Schedule>,
}

#[derive(Default)]
struct Schedule {
    active: BTreeMap<u64, Entry>,
    finished: VecDeque<JobSnapshot>,
    progress_scheduled: bool,
    quitting: bool,
    drained: Option<oneshot::Sender<()>>,
    drained_at: Option<Instant>,
    ui: Option<UiChanges>,
}

struct UiChanges {
    changed: mpsc::UnboundedSender<()>,
    wake_pending: bool,
    events: Vec<status::JobEvent>,
}

impl UiChanges {
    fn new(changed: mpsc::UnboundedSender<()>) -> Self {
        Self {
            changed,
            wake_pending: false,
            events: Vec::new(),
        }
    }
}

// A registry without a shell has no UI observer to wake.
fn notify_ui(changed: Option<mpsc::UnboundedSender<()>>) {
    if let Some(changed) = changed {
        // Fails only when the UI receiver has gone.
        changed.unbounded_send(()).ok();
    }
}

struct Entry {
    snapshot: JobSnapshot,
    extension: String,
    operation: &'static str,
    token: CancellationToken,
    finish_on_delivery: bool,
    pending: Option<Box<dyn PendingJob>>,
    latest_progress: Option<Progress>,
    latest_status: Option<SharedString>,
    failure_message: Option<SharedString>,
}

struct JobCancellation {
    id: u64,
    state: &'static str,
    token: CancellationToken,
    pending: Option<Box<dyn PendingJob>>,
}

struct Start {
    context: JobContext,
    extension: String,
    operation: &'static str,
    work: Box<dyn PendingJob>,
}

impl Schedule {
    fn note_drain(&mut self, executor: &BackgroundExecutor) -> Option<oneshot::Sender<()>> {
        if !self.active.is_empty() {
            return None;
        }
        let drained = self.drained.take()?;
        self.drained_at = Some(executor.now());
        Some(drained)
    }

    fn note_change(&mut self) -> Option<mpsc::UnboundedSender<()>> {
        let ui = self.ui.as_mut()?;
        (!std::mem::replace(&mut ui.wake_pending, true)).then(|| ui.changed.clone())
    }

    fn can_start(&self, extension: &str) -> bool {
        let mut running = 0;
        let mut owned = 0;
        for entry in self.active.values().filter(|entry| entry.pending.is_none()) {
            running += 1;
            owned += usize::from(entry.extension == extension);
        }
        running < APP_LIMIT && owned < EXTENSION_LIMIT
    }

    fn take_ready(&mut self, registry: &Arc<Registry>) -> Vec<Start> {
        let mut ready = Vec::new();
        while let Some((&id, _)) = self
            .active
            .iter()
            .find(|(_, entry)| entry.pending.is_some() && self.can_start(&entry.extension))
        {
            let entry = self.active.get_mut(&id).unwrap();
            entry.snapshot.state = JobState::Running;
            ready.push(Start {
                context: JobContext {
                    id,
                    registry: Arc::downgrade(registry),
                    token: entry.token.clone(),
                    trace: Weak::new(),
                },
                extension: entry.extension.clone(),
                operation: entry.operation,
                work: entry.pending.take().unwrap(),
            });
        }
        ready
    }

    fn prepare_cancel(&mut self, id: u64) -> Option<JobCancellation> {
        let entry = self.active.get_mut(&id)?;
        let (state, queued) = match entry.snapshot.state {
            JobState::Queued => {
                if entry.finish_on_delivery {
                    entry.snapshot.state = JobState::Cancelling;
                }
                ("queued", true)
            }
            JobState::Running => {
                entry.snapshot.state = JobState::Cancelling;
                ("running", false)
            }
            _ => return None,
        };
        let token = entry.token.clone();
        if let Some(ui) = &mut self.ui {
            ui.events.push(status::JobEvent::CancelRequested {
                id,
                title: entry.snapshot.title.clone(),
            });
        }
        let pending = if queued && entry.finish_on_delivery {
            entry.pending.take()
        } else if queued {
            self.finish(id, JobState::Cancelled).0.pending
        } else {
            None
        };
        Some(JobCancellation {
            id,
            state,
            token,
            pending,
        })
    }

    fn finish(&mut self, id: u64, state: JobState) -> (Entry, Option<JobSnapshot>) {
        let mut entry = self.active.remove(&id).expect("job ends once");
        entry.snapshot.state = state;
        entry.snapshot.status = None;
        if state == JobState::Failed {
            entry.snapshot.failure_message = entry.failure_message.take();
        }
        if let Some(progress) = entry.latest_progress.take() {
            entry.snapshot.progress = progress;
        }
        if let Some(ui) = &mut self.ui {
            ui.events
                .push(status::JobEvent::Ended(entry.snapshot.clone()));
        }
        self.finished.push_back(entry.snapshot.clone());
        let evicted = if self.finished.len() > FINISHED_LIMIT {
            self.finished.pop_front()
        } else {
            None
        };
        (entry, evicted)
    }
}

impl Registry {
    fn launch(&self, ready: Vec<Start>) {
        for start in ready {
            start.work.run(
                &self.executor,
                start.context,
                start.extension,
                start.operation,
            );
        }
    }

    fn finish(self: &Arc<Self>, id: u64, state: JobState) {
        let (finished, ready, notify, drained) = {
            let mut schedule = self.schedule.lock().unwrap();
            (
                schedule.finish(id, state),
                schedule.take_ready(self),
                schedule.note_change(),
                schedule.note_drain(&self.executor),
            )
        };
        if let Some(drained) = drained {
            // Fails only when the caller stopped waiting.
            drained.send(()).ok();
        }
        notify_ui(notify);
        drop(finished);
        self.launch(ready);
    }

    fn cancel(self: &Arc<Self>, id: u64) {
        let mut schedule = self.schedule.lock().unwrap();
        let Some(cancelled) = schedule.prepare_cancel(id) else {
            return;
        };
        let notify = schedule.note_change();
        let drained = schedule.note_drain(&self.executor);
        drop(schedule);
        let state = cancelled.state;
        let group = tracing::info_span!("job-cancel", job = id, state);
        self.signal_cancel(cancelled, group);
        notify_ui(notify);
        if let Some(drained) = drained {
            // Fails only when the caller stopped waiting.
            drained.send(()).ok();
        }
    }

    fn cancel_all(self: &Arc<Self>) {
        let (cancelled, notify, drained) = {
            let mut schedule = self.schedule.lock().unwrap();
            let ids: Vec<_> = schedule.active.keys().copied().collect();
            let cancelled: Vec<_> = ids
                .into_iter()
                .filter_map(|id| schedule.prepare_cancel(id))
                .collect();
            let notify = if cancelled.is_empty() {
                None
            } else {
                schedule.note_change()
            };
            (cancelled, notify, schedule.note_drain(&self.executor))
        };
        for job in cancelled {
            let group = tracing::info_span!("job-cancel", job = job.id, state = job.state);
            self.signal_cancel(job, group);
        }
        notify_ui(notify);
        if let Some(drained) = drained {
            // Fails only when the caller stopped waiting.
            drained.send(()).ok();
        }
    }

    fn signal_cancel(self: &Arc<Self>, job: JobCancellation, group: Span) {
        let _cancel = group.enter();
        job.token.request();
        if let Some(pending) = job.pending {
            let completion = self
                .schedule
                .lock()
                .unwrap()
                .active
                .get(&job.id)
                .filter(|entry| entry.finish_on_delivery)
                .map(|_| (Arc::downgrade(self), job.id, JobState::Cancelled));
            pending.cancel(&self.executor, group.clone(), completion);
        }
        tracing::debug!("cancellation requested");
    }

    fn progress(self: &Arc<Self>, id: u64, trace: &JobTrace, update: impl FnOnce(&mut Entry)) {
        let start_timer = {
            let mut schedule = self.schedule.lock().unwrap();
            let Some(entry) = schedule.active.get_mut(&id) else {
                return;
            };
            update(entry);
            !std::mem::replace(&mut schedule.progress_scheduled, true)
        };
        trace.in_scope(|| tracing::trace!(job = id, "progress"));
        if start_timer {
            let registry = Arc::downgrade(self);
            let executor = self.executor.clone();
            self.executor
                .spawn(
                    async move {
                        executor.timer(PROGRESS_INTERVAL).await;
                        if let Some(registry) = registry.upgrade() {
                            let mut schedule = registry.schedule.lock().unwrap();
                            schedule.progress_scheduled = false;
                            let mut changed = false;
                            for entry in schedule.active.values_mut() {
                                if let Some(progress) = entry.latest_progress.take() {
                                    changed |= progress != entry.snapshot.progress;
                                    entry.snapshot.progress = progress;
                                }
                                if let Some(status) = entry.latest_status.take() {
                                    let status = (!status.is_empty()).then_some(status);
                                    changed |= status != entry.snapshot.status;
                                    entry.snapshot.status = status;
                                }
                            }
                            let notify = if changed {
                                schedule.note_change()
                            } else {
                                None
                            };
                            drop(schedule);
                            notify_ui(notify);
                        }
                        tracing::trace!(job = id, "progress flushed");
                    }
                    .instrument(trace.span.clone())
                    .with_subscriber(trace.subscriber.clone()),
                )
                .detach();
        }
    }
}

trait PendingJob: Send {
    fn run(
        self: Box<Self>,
        executor: &BackgroundExecutor,
        context: JobContext,
        extension: String,
        operation: &'static str,
    );
    fn cancel(
        self: Box<Self>,
        executor: &BackgroundExecutor,
        group: Span,
        completion: Option<(Weak<Registry>, u64, JobState)>,
    );
}

fn log_refusal(extension: &str, operation: &'static str, reason: &'static str) -> Span {
    let span = tracing::info_span!("job-submit", extension, operation, result = reason);
    span.in_scope(|| tracing::info!("refused"));
    span
}

struct Work<T: Send + 'static, Factory> {
    factory: Factory,
    result: oneshot::Sender<Delivery<T>>,
    subscriber: Dispatch,
    failure_logged: bool,
    finish_on_delivery: bool,
}

impl<T, Factory, F> PendingJob for Work<T, Factory>
where
    T: Send + 'static,
    Factory: FnOnce(JobContext) -> F + Send + 'static,
    F: Future<Output = JobResult<T>> + Send + 'static,
{
    fn run(
        self: Box<Self>,
        executor: &BackgroundExecutor,
        mut context: JobContext,
        extension: String,
        operation: &'static str,
    ) {
        let Self {
            factory,
            result,
            subscriber,
            failure_logged,
            finish_on_delivery,
        } = *self;
        let job = context.id;
        let registry = context.registry.clone();
        let cleanup_executor = executor.clone();
        let run_subscriber = subscriber.clone();
        executor
            .spawn(
                async move {
                    let span =
                        tracing::info_span!(parent: None, "job-run", extension, operation, job);
                    let trace = Arc::new(JobTrace {
                        span: span.clone(),
                        subscriber,
                    });
                    context.trace = Arc::downgrade(&trace);
                    async move {
                        let outcome = match panic_boundary::catch(|| factory(context)) {
                            Ok(future) => panic_boundary::JobFuture::new(future).await,
                            Err(()) => JobResult::Panicked,
                        };
                        let (state, reason) = outcome.outcome();
                        if !finish_on_delivery && let Some(registry) = registry.upgrade() {
                            registry.finish(job, state);
                        }
                        if state == JobState::Failed
                            && (!failure_logged || matches!(outcome, JobResult::Panicked))
                        {
                            log::error!("background job {job} ({extension}/{operation}) {reason}");
                            tracing::error!(reason, "background job failed");
                        }
                        tracing::debug!(result = reason, "finished");
                        // Fails only when the caller stopped waiting.
                        result
                            .send(Delivery {
                                outcome: Some(outcome),
                                completion: finish_on_delivery.then_some((registry, job, state)),
                                executor: cleanup_executor,
                                trace,
                            })
                            .ok();
                    }
                    .instrument(span)
                    .await;
                }
                .with_subscriber(run_subscriber),
            )
            .detach();
    }

    fn cancel(
        self: Box<Self>,
        executor: &BackgroundExecutor,
        group: Span,
        completion: Option<(Weak<Registry>, u64, JobState)>,
    ) {
        let Self {
            factory, result, ..
        } = *self;
        let subscriber = tracing::dispatcher::get_default(Clone::clone);
        dispose(
            executor,
            factory,
            group.clone(),
            subscriber.clone(),
            "factory-drop-panicked",
        );
        // Fails only when the caller stopped waiting.
        result
            .send(Delivery {
                outcome: Some(JobResult::Cancelled),
                completion,
                executor: executor.clone(),
                trace: Arc::new(JobTrace {
                    span: group,
                    subscriber,
                }),
            })
            .ok();
    }
}

struct JobTrace {
    span: Span,
    subscriber: Dispatch,
}

impl JobTrace {
    fn in_scope(&self, run: impl FnOnce()) {
        tracing::dispatcher::with_default(&self.subscriber, || self.span.in_scope(run));
    }
}

// The channel can drop a buffered value on the receiver's thread. Transport it
// with enough context to move unclaimed output back to the background executor.
pub(crate) struct Delivery<T: Send + 'static> {
    completion: Option<(Weak<Registry>, u64, JobState)>,
    outcome: Option<JobResult<T>>,
    executor: BackgroundExecutor,
    trace: Arc<JobTrace>,
}

impl<T: Send + 'static> Drop for Delivery<T> {
    fn drop(&mut self) {
        if let Some((registry, id, state)) = self.completion.take()
            && let Some(registry) = registry.upgrade()
        {
            registry.finish(id, state);
        }
        if let Some(outcome @ (JobResult::Ok(_) | JobResult::Failed(_))) = self.outcome.take() {
            dispose(
                &self.executor,
                outcome,
                self.trace.span.clone(),
                self.trace.subscriber.clone(),
                "result-drop-panicked",
            );
        }
    }
}

fn dispose(
    executor: &BackgroundExecutor,
    value: impl Send + 'static,
    span: Span,
    subscriber: Dispatch,
    reason: &'static str,
) {
    executor
        .spawn(
            async move {
                if panic_boundary::catch(|| drop(value)).is_err() {
                    log::warn!("background job cleanup: {reason}");
                    tracing::warn!(reason, "background job cleanup panicked");
                }
            }
            .instrument(span)
            .with_subscriber(subscriber),
        )
        .detach();
}
