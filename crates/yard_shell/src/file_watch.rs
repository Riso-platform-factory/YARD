//! One-file subscriptions, with filesystem work owned by a background worker.

mod backend;
mod worker;

use crate::Extension;
use futures::{StreamExt, channel::mpsc};
use gpui::{App, Global, Task};
use std::{
    fmt,
    future::{Future, ready},
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant, SystemTime},
};
use tracing::Span;
use worker::Service;

/// The handle to a watch. Drop it to stop callbacks and release its reservation.
pub struct FileWatchSubscription {
    service: Weak<Service>,
    id: u64,
    _delivery: Task<()>,
}

impl Drop for FileWatchSubscription {
    fn drop(&mut self) {
        if let Some(service) = self.service.upgrade() {
            service.remove(self.id);
        }
    }
}

impl fmt::Debug for FileWatchSubscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileWatchSubscription")
            .finish_non_exhaustive()
    }
}

/// An invalidation of the subscribed pathname.
#[derive(Clone, Eq, PartialEq)]
pub enum FileWatchEvent {
    Changed,
    Removed,
    Renamed {
        from: PathBuf,
        to: PathBuf,
    },
    /// Recheck the file after missed events or recovery. The watch stays active.
    Rescan,
    /// The folder went away. The watch stays and sends `Rescan` when it comes back.
    FolderRemoved,
    /// Background registration could not proceed. The subscription has ended.
    Refused(FileWatchRefusal),
}

impl fmt::Debug for FileWatchEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Changed => "Changed",
            Self::Removed => "Removed",
            Self::Renamed { .. } => "Renamed { .. }",
            Self::Rescan => "Rescan",
            Self::FolderRemoved => "FolderRemoved",
            Self::Refused(reason) => return f.debug_tuple("Refused").field(reason).finish(),
        })
    }
}

/// A refusal to start a file subscription.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileWatchRefusal {
    InvalidPath,
    ExtensionLimitReached,
    FolderLimitReached,
    Unavailable,
}

impl FileWatchRefusal {
    fn reason(self) -> &'static str {
        match self {
            Self::InvalidPath => "invalid-path",
            Self::ExtensionLimitReached => "extension-limit",
            Self::FolderLimitReached => "folder-limit",
            Self::Unavailable => "unavailable",
        }
    }

    fn report(self, span: &Span) {
        tracing::info!(parent: span, reason = self.reason(), "file watch refused");
    }
}

impl fmt::Display for FileWatchRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.reason())
    }
}

impl std::error::Error for FileWatchRefusal {}

#[doc(hidden)]
pub trait FileWatchBackend: Send + Sync + 'static {
    fn start(&self, emit: Arc<dyn Fn(RawWatchEvent) + Send + Sync>);
    fn watch_folder(&self, folder: &Path) -> Result<(), FileWatchRefusal>;
    fn unwatch_folder(&self, folder: &Path);
    fn probe(&self, path: &Path) -> FileWatchProbe;

    fn before_worker_start(&self) {}

    fn case_sensitive(&self, _folder: &Path) -> bool {
        true
    }

    fn resolve_folder(&self, folder: &Path) -> PathBuf {
        folder.to_owned()
    }
}

#[doc(hidden)]
pub enum RawWatchEvent {
    Changed(PathBuf),
    Removed(PathBuf),
    Renamed { from: PathBuf, to: PathBuf },
    RenamedFrom(PathBuf),
    RenamedTo(PathBuf),
    RenamedAny(PathBuf),
    Rescan { folder: Option<PathBuf> },
    BackendFailed { paths: Vec<PathBuf> },
}

impl fmt::Debug for RawWatchEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Changed(_) => "Changed(..)",
            Self::Removed(_) => "Removed(..)",
            Self::Renamed { .. } => "Renamed { .. }",
            Self::RenamedFrom(_) => "RenamedFrom(..)",
            Self::RenamedTo(_) => "RenamedTo(..)",
            Self::RenamedAny(_) => "RenamedAny(..)",
            Self::Rescan { .. } => "Rescan { .. }",
            Self::BackendFailed { .. } => "BackendFailed { .. }",
        })
    }
}

#[doc(hidden)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FileWatchProbe {
    Present {
        len: u64,
        modified: Option<SystemTime>,
    },
    PresentWithIdentity {
        len: u64,
        modified: Option<SystemTime>,
        identity: (u64, u128),
    },
    Missing,
    FolderMissing,
    Unavailable,
}

impl FileWatchProbe {
    fn is_present(&self) -> bool {
        matches!(
            self,
            Self::Present { .. } | Self::PresentWithIdentity { .. }
        )
    }
}

#[doc(hidden)]
pub trait FileWatchClock: Send + Sync + 'static {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send>>;
}

struct WatchService {
    service: Arc<Service>,
    _quit: gpui::Subscription,
}

impl Global for WatchService {}

impl Drop for WatchService {
    fn drop(&mut self) {
        self.service.shutdown();
    }
}

fn install_service(cx: &mut App, service: Arc<Service>) {
    let weak = Arc::downgrade(&service);
    let quit = cx.on_app_quit(move |_| {
        if let Some(service) = weak.upgrade() {
            service.shutdown();
        }
        ready(())
    });
    cx.set_global(WatchService {
        service,
        _quit: quit,
    });
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn set_file_watch_for_tests(
    cx: &mut App,
    backend: Arc<dyn FileWatchBackend>,
    clock: Arc<dyn FileWatchClock>,
) {
    if cx.is_test() {
        install_service(cx, Arc::new(Service::new(Some((backend, clock)), true)));
    }
}

/// Reports whether the subscription has finished registering and has a baseline.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn file_watch_ready_for_tests(cx: &App, subscription: &FileWatchSubscription) -> bool {
    cx.is_test()
        && subscription
            .service
            .upgrade()
            .is_some_and(|service| service.ready_for_tests(subscription.id))
}

/// Reports whether the watch coordinator still owns the worker and its timer.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn file_watch_worker_running_for_tests(cx: &App) -> bool {
    cx.is_test()
        && cx
            .try_global::<WatchService>()
            .is_some_and(|service| service.service.worker_running_for_tests())
}

impl Extension {
    /// Watches an absolute pathname through its parent folder. For a symlink,
    /// the worker also watches the target's folder. Batches run on the UI thread
    /// after a 100 ms window.
    ///
    /// The worker checks the file every 30 seconds while the native watch works
    /// and every 5 seconds while it retries registration with a growing delay of
    /// up to one minute. Recovery sends one `Rescan`.
    ///
    /// If the folder goes away, the watch sends `FolderRemoved`, waits for the
    /// folder to return, then sends one `Rescan`. Only `Refused` ends the subscription.
    pub fn watch_file(
        &self,
        cx: &mut App,
        path: PathBuf,
        callback: impl FnMut(&[FileWatchEvent], &mut App) + 'static,
    ) -> Result<FileWatchSubscription, FileWatchRefusal> {
        self.start_file_watch(cx, path, false, callback)
    }

    /// Checks file identity, size, and modification time once a second.
    pub fn watch_file_polling(
        &self,
        cx: &mut App,
        path: PathBuf,
        callback: impl FnMut(&[FileWatchEvent], &mut App) + 'static,
    ) -> Result<FileWatchSubscription, FileWatchRefusal> {
        self.start_file_watch(cx, path, true, callback)
    }

    fn start_file_watch(
        &self,
        cx: &mut App,
        path: PathBuf,
        polling: bool,
        mut callback: impl FnMut(&[FileWatchEvent], &mut App) + 'static,
    ) -> Result<FileWatchSubscription, FileWatchRefusal> {
        let span = tracing::info_span!("file-watch", extension = self.name.as_str(), polling);
        let path: PathBuf = path.components().collect();
        if !path.is_absolute() || path.file_name().is_none() {
            let refusal = FileWatchRefusal::InvalidPath;
            refusal.report(&span);
            return Err(refusal);
        }
        if cx.try_global::<WatchService>().is_none() {
            install_service(
                cx,
                Arc::new(Service::new(
                    None,
                    #[cfg(any(test, feature = "test-support"))]
                    cx.is_test(),
                )),
            );
        }
        let service = &cx.global::<WatchService>().service;
        let (wake, mut updates) = mpsc::channel(0);
        let delivery = Arc::new(Mutex::new(Delivery {
            wake,
            pending: None,
        }));
        let id = service
            .add(&self.name, path, polling, span.clone(), delivery.clone())
            .inspect_err(|reason| reason.report(&span))?;
        let service = Arc::downgrade(service);
        let dispatch = tracing::dispatcher::get_default(Clone::clone);
        let task = cx.spawn(async move |cx| {
            while updates.next().await.is_some() {
                let pending = delivery.lock().unwrap().pending.take();
                if let Some((batch, finished)) = pending {
                    tracing::dispatcher::with_default(&dispatch, || {
                        span.in_scope(|| {
                            cx.update(|cx| {
                                trace_batch(&span, &batch);
                                callback(&batch, cx);
                            });
                        });
                    });
                    if finished {
                        break;
                    }
                }
            }
        });
        Ok(FileWatchSubscription {
            service,
            id,
            _delivery: task,
        })
    }
}

struct Delivery {
    wake: mpsc::Sender<()>,
    pending: Option<(Vec<FileWatchEvent>, bool)>,
}

impl Delivery {
    fn publish(&mut self, mut batch: Vec<FileWatchEvent>, finished: bool) {
        if self.pending.is_some() && !finished {
            batch = vec![FileWatchEvent::Rescan];
        }
        self.pending = Some((batch, finished));
        // One signal is sufficient while the UI has not drained the slot.
        self.wake.try_send(()).ok();
    }

    fn close(&mut self) {
        self.pending = None;
        self.wake.close_channel();
    }
}

fn trace_batch(span: &Span, batch: &[FileWatchEvent]) {
    let [
        mut changed,
        mut removed,
        mut renamed,
        mut rescan,
        mut folder_removed,
        mut refused,
    ] = [0_u64; 6];
    for event in batch {
        match event {
            FileWatchEvent::Changed => changed += 1,
            FileWatchEvent::Removed => removed += 1,
            FileWatchEvent::Renamed { .. } => renamed += 1,
            FileWatchEvent::Rescan => rescan += 1,
            FileWatchEvent::FolderRemoved => folder_removed += 1,
            FileWatchEvent::Refused(_) => refused += 1,
        }
    }
    tracing::trace!(parent: span, changed, removed, renamed, rescan, folder_removed, refused, "file watch batch");
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use backend::file_watch_translate_native_for_tests;
