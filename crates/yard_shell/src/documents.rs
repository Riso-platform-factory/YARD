//! Application-owned recent and unsaved documents.

mod drafts;
mod picker;
mod store;
mod unsaved;

pub use drafts::RecoveredDraft;
pub(crate) use drafts::recover_drafts;
#[cfg(any(test, feature = "test-support"))]
pub use picker::{RecentPickerItem, RecentPickerSnapshot, recent_picker_snapshot};
pub use store::{RecentDocument, recent_documents};
pub use unsaved::{DocumentRevision, SaveResult, TrackedDocument};

use crate::{Extension, OpenRecent, Shell, shell};
#[cfg(any(test, feature = "test-support"))]
use futures::future::BoxFuture;
use futures::future::poll_fn;
use gpui::{App, AppContext, Global, Task, WindowHandle};
use std::{
    cell::Cell,
    collections::{HashMap, VecDeque},
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};
#[cfg(any(test, feature = "test-support"))]
use std::{fmt, sync::Arc};
use tracing::Instrument as _;

#[cfg(any(test, feature = "test-support"))]
type FileChecker = Arc<dyn Fn(PathBuf) -> BoxFuture<'static, RecentFileCheck> + Send + Sync>;

#[derive(Default)]
struct Documents {
    schema_queued: Cell<bool>,
    generation: u64,
    dispatched: HashMap<(String, OsString), VecDeque<u64>>,
    missing_notice_pending: bool,
    #[cfg(any(test, feature = "test-support"))]
    checker: Option<FileChecker>,
    #[cfg(any(test, feature = "test-support"))]
    _system_recent_recorder: Option<Box<dyn Fn(SystemRecentCall)>>,
}

impl Global for Documents {}

/// Enables recent documents in an integration test.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn install_recent_documents_for_tests(cx: &mut App) {
    if cx.is_test() {
        install_recent_documents(cx);
    }
}

/// Enables recent documents for the application under review.
pub fn install_recent_documents(cx: &mut App) {
    if cx.has_global::<Documents>() {
        return;
    }
    cx.set_global(Documents::default());
    Extension::shell().on_action(cx, |_: &OpenRecent, window, cx| {
        window.defer(cx, picker::toggle);
    });
    shell::set_app_action_handler(cx, |_: &OpenRecent, cx| {
        let span = tracing::Span::current();
        cx.defer(move |cx| {
            let _entered = span.enter();
            let reopened = cx.windows().is_empty();
            if reopened {
                shell::reopen(cx);
            }
            if let Some(window) = current_window(cx) {
                // Fails only when the window has gone.
                gpui::AnyWindowHandle::from(window)
                    .update(cx, |_, window, cx| picker::toggle(window, cx))
                    .ok();
            } else if reopened && crate::has_pending_window_open(cx) {
                let span = span.clone();
                cx.spawn(async move |cx| {
                    crate::wait_for_window_opens(cx).await;
                    span.in_scope(|| {
                        cx.update(|cx| {
                            if let Some(window) = current_window(cx) {
                                // Fails only when the window has gone.
                                gpui::AnyWindowHandle::from(window)
                                    .update(cx, |_, window, cx| picker::toggle(window, cx))
                                    .ok();
                            }
                        })
                    });
                })
                .detach();
            }
        });
    });
    cx.observe_new::<Shell>(|_, window, cx| {
        if let Some(window) = window
            && std::mem::take(&mut cx.global_mut::<Documents>().missing_notice_pending)
        {
            let handle = window.window_handle();
            cx.defer(move |cx| {
                if handle
                    .update(cx, |_, window, cx| {
                        toast(window, cx, "yard_shell.recent.missing")
                    })
                    .is_err()
                {
                    show_missing_notice(cx);
                }
            });
        }
    })
    .detach();
}

fn current_window(cx: &App) -> Option<WindowHandle<Shell>> {
    let windows = cx.windows();
    #[allow(
        clippy::disallowed_methods,
        reason = "missing recent-document notice picks the active window before falling back"
    )]
    cx.active_window()
        .filter(|active| windows.contains(active))
        .and_then(|window| window.downcast())
        .or_else(|| windows.into_iter().find_map(|window| window.downcast()))
}

impl Extension {
    /// Records a document after a successful open or first save.
    pub fn record_recent_document(&self, cx: &mut App, path: PathBuf) {
        if !cx.has_global::<Documents>() {
            return;
        }
        let group = tracing::info_span!("recent-record", extension = self.name.as_str());
        let entered = group.enter();
        if !path.is_absolute() {
            tracing::info!(reason = "relative path", "record refused");
        } else if shell::document_file_handler(cx, &self.name, &path).is_none() {
            tracing::info!(reason = "unclaimed file type", "record refused");
        } else {
            let documents = cx.global_mut::<Documents>();
            let key = (self.name.clone(), path.as_os_str().to_owned());
            if let Some(generations) = documents.dispatched.get_mut(&key) {
                let dispatched = generations.pop_front();
                if generations.is_empty() {
                    documents.dispatched.remove(&key);
                }
                if dispatched.is_some_and(|generation| generation != documents.generation) {
                    tracing::debug!("record superseded by clear");
                    return;
                }
            }
            drop(entered);
            store::record(cx, self.name.clone(), path, group);
        }
    }
}

/// Removes every recent entry and invalidates recordings from earlier recent opens.
pub fn clear_recent_documents(cx: &mut App) {
    if !cx.has_global::<Documents>() {
        return;
    }
    cx.global_mut::<Documents>().generation += 1;
    store::clear(cx);
}

/// Checks a recent entry and passes it to its registered file handler.
pub fn open_recent_document(cx: &mut App, id: u64) {
    let Some(documents) = cx.try_global::<Documents>() else {
        return;
    };
    let generation = documents.generation;
    let group = tracing::info_span!("recent-open");
    let entry = group.in_scope(|| store::entry(cx, id));
    cx.spawn(async move |cx| {
        async {
            let result = open_entry(cx, entry, generation).await;
            tracing::debug!(result, "recent open finished");
        }
        .instrument(group)
        .await;
    })
    .detach();
}

async fn open_entry(
    cx: &mut gpui::AsyncApp,
    entry: Task<Result<Option<store::StoredRecentDocument>, crate::DataError>>,
    generation: u64,
) -> &'static str {
    let store::StoredRecentDocument {
        document: entry,
        volume,
    } = match entry.await {
        Ok(Some(entry)) => entry,
        Ok(None) => return "missing",
        Err(_) => return report_unavailable(cx),
    };
    let check = cx.update(|cx| {
        if cx.global::<Documents>().generation != generation {
            return Err("missing");
        }
        if shell::document_file_handler(cx, &entry.extension, &entry.path).is_none() {
            return Err("hidden");
        }
        Ok(check_file(cx, entry.path.clone(), volume))
    });
    let availability = match check {
        Ok(check) => check.await,
        Err(result) => return result,
    };
    let current = cx.update(|cx| store::entry(cx, entry.id));
    match current.await {
        Ok(Some(_)) => {}
        Ok(None) => return "missing",
        Err(_) => return report_unavailable(cx),
    }
    match cx.update(|cx| finish_open(cx, entry, generation, availability)) {
        OpenOutcome::Done(result) => result,
        OpenOutcome::Reopening(entry, generation) => {
            crate::wait_for_window_opens(cx).await;
            cx.update(|cx| {
                if cx.global::<Documents>().generation != generation {
                    return "missing";
                }
                let Some(handler) = shell::document_file_handler(cx, &entry.extension, &entry.path)
                else {
                    return "hidden";
                };
                if current_window(cx).is_some() {
                    deliver_open(cx, entry, generation, handler);
                    "opened"
                } else {
                    show_notice(cx, "yard_shell.recent.unavailable");
                    "unavailable"
                }
            })
        }
        OpenOutcome::Removing(task) => {
            if task.await.is_ok() {
                cx.update(show_missing_notice);
                "missing"
            } else {
                log::warn!("could not remove a missing recent document");
                tracing::warn!("recent document removal failed");
                report_unavailable(cx)
            }
        }
    }
}

enum OpenOutcome {
    Done(&'static str),
    Reopening(RecentDocument, u64),
    Removing(Task<Result<(), crate::DataError>>),
}

fn finish_open(
    cx: &mut App,
    entry: RecentDocument,
    generation: u64,
    availability: RecentFileCheck,
) -> OpenOutcome {
    if cx.global::<Documents>().generation != generation {
        return OpenOutcome::Done("missing");
    }
    let Some(handler) = shell::document_file_handler(cx, &entry.extension, &entry.path) else {
        return OpenOutcome::Done("hidden");
    };
    match availability {
        RecentFileCheck::Available => {
            let reopened = cx.windows().is_empty();
            if reopened {
                shell::reopen(cx);
            }
            if current_window(cx).is_some() {
                deliver_open(cx, entry, generation, handler);
                OpenOutcome::Done("opened")
            } else if reopened && crate::has_pending_window_open(cx) {
                OpenOutcome::Reopening(entry, generation)
            } else {
                show_notice(cx, "yard_shell.recent.unavailable");
                OpenOutcome::Done("unavailable")
            }
        }
        RecentFileCheck::Missing => OpenOutcome::Removing(store::remove(cx, entry.id)),
        _ => {
            show_notice(cx, "yard_shell.recent.unavailable");
            OpenOutcome::Done("unavailable")
        }
    }
}

fn deliver_open(
    cx: &mut App,
    entry: RecentDocument,
    generation: u64,
    handler: crate::shell::FileHandler,
) {
    if cx.global::<Documents>().generation != generation {
        return;
    }
    // The file handler may record only after an asynchronous read.
    cx.global_mut::<Documents>()
        .dispatched
        .entry((entry.extension, entry.path.as_os_str().to_owned()))
        .or_default()
        .push_back(generation);
    handler(&[entry.path], cx);
}

fn report_unavailable(cx: &mut gpui::AsyncApp) -> &'static str {
    cx.update(|cx| {
        show_notice(cx, "yard_shell.recent.unavailable");
    });
    "unavailable"
}

fn show_missing_notice(cx: &mut App) {
    if !show_notice(cx, "yard_shell.recent.missing") {
        cx.global_mut::<Documents>().missing_notice_pending = true;
    }
}

fn show_notice(cx: &mut App, message: &'static str) -> bool {
    current_window(cx).is_some_and(|window| {
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| toast(window, cx, message))
            .is_ok()
    })
}

fn toast(window: &mut gpui::Window, cx: &mut App, message: &'static str) {
    Extension::shell().show_toast(
        yard_ui::Toast::localized(yard_ui::ToastKind::Warning, move |cx| {
            yard_i18n::t(cx, message)
        }),
        window,
        cx,
    );
}

#[derive(Debug)]
pub enum RecentFileCheck {
    Available,
    Missing,
    Unavailable,
}

fn check_file(cx: &App, path: PathBuf, recorded_volume: Option<i64>) -> Task<RecentFileCheck> {
    #[cfg(any(test, feature = "test-support"))]
    let checker = cx
        .is_test()
        .then(|| cx.global::<Documents>().checker.clone())
        .flatten();
    let check = async move {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(checker) = checker {
            return checker(path).await;
        }
        check_path(&path, recorded_volume)
    };
    let test = cx.is_test();
    cx.background_spawn(
        async move {
            if !test {
                return check.await;
            }
            // GPUI polls test background tasks on the test thread. Poll on a worker
            // and join each poll so immediately ready checks settle deterministically.
            let mut check = std::pin::pin!(check);
            poll_fn(|cx| {
                let waker = cx.waker();
                std::thread::scope(|scope| {
                    scope
                        .spawn(|| {
                            check
                                .as_mut()
                                .poll(&mut std::task::Context::from_waker(waker))
                        })
                        .join()
                        .expect("recent file check")
                })
            })
            .await
        }
        .instrument(tracing::Span::current()),
    )
}

fn check_path(path: &Path, recorded_volume: Option<i64>) -> RecentFileCheck {
    #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
    match fs::symlink_metadata(path) {
        #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
        Ok(_) if path.is_file() && fs::File::open(path).is_ok() => RecentFileCheck::Available,
        // symlink_metadata succeeds for a broken link, so its target failing
        // to resolve cannot count as the file being absent.
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
            if let Some(recorded_volume) = recorded_volume
                && let Some(parent) = path.parent()
                && fs::read_dir(parent).is_ok()
                && volume(parent) == Some(recorded_volume)
            {
                RecentFileCheck::Missing
            } else {
                RecentFileCheck::Unavailable
            }
        }
        _ => RecentFileCheck::Unavailable,
    }
}

#[cfg(unix)]
fn volume(path: &Path) -> Option<i64> {
    use std::os::unix::fs::MetadataExt as _;

    #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
    let metadata = fs::metadata(path).ok()?;
    Some(i64::from_ne_bytes(metadata.dev().to_ne_bytes()))
}

#[cfg(windows)]
fn volume(path: &Path) -> Option<i64> {
    use std::os::windows::{fs::OpenOptionsExt as _, io::AsRawHandle as _};
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, GetFileInformationByHandle,
        },
    };

    #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
    let file = fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // The file owns the live handle for the duration of the call.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.ok()?;
    Some(i64::from(info.dwVolumeSerialNumber))
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn set_recent_file_checker(
    cx: &mut App,
    checker: impl Fn(PathBuf) -> BoxFuture<'static, RecentFileCheck> + Send + Sync + 'static,
) {
    if cx.is_test() {
        cx.global_mut::<Documents>().checker = Some(Arc::new(checker));
    }
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn set_dock_menu_recorder(_cx: &mut App, _recorder: impl Fn(&[gpui::MenuItem]) + 'static) {
    #[cfg(target_os = "macos")]
    if _cx.is_test() {
        _cx.set_global(shell::TestDockMenuRecorder(Box::new(_recorder)));
    }
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub enum SystemRecentCall {
    Add(PathBuf),
    Clear,
}

#[cfg(any(test, feature = "test-support"))]
impl fmt::Debug for SystemRecentCall {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Add(_) => "Add(<redacted>)",
            Self::Clear => "Clear",
        })
    }
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn set_system_recent_recorder(cx: &mut App, recorder: impl Fn(SystemRecentCall) + 'static) {
    // TODO(documents-system-recents): Connect this seam when GPUI supports app-scoped add and clear.
    // https://github.com/Riso-platform-factory/YARD/issues/57
    if cx.is_test() {
        cx.global_mut::<Documents>()._system_recent_recorder = Some(Box::new(recorder));
    }
}
