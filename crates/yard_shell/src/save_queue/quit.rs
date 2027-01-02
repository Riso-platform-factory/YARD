use super::{SaveQueues, SaveReason, SaveStatus, queues};
use crate::{Extension, Prompt, close_guard::prompt_answer, data::pending_database};
use futures::{FutureExt as _, channel::oneshot, future::try_join_all};
use gpui::{App, AsyncApp, PromptButton, PromptLevel};
use std::{
    rc::Rc,
    time::{Duration, Instant},
};
use tracing::Instrument;
use yard_i18n::t;

// Leave room for SQLite's one-second busy timeout and queued work after it.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy)]
enum DrainError {
    Failed,
    Timeout,
}

fn report(result: Result<(), DrainError>, elapsed: Duration) {
    let result = match result {
        Ok(()) => "ok",
        Err(DrainError::Failed) => "failed",
        Err(DrainError::Timeout) => "timeout",
    };
    tracing::debug!(
        result,
        elapsed_ms = elapsed.as_millis() as u64,
        "save drain finished"
    );
    if result != "ok" {
        log::warn!("saving before quit did not finish ({result})");
    }
}

/// Capture live windows and wait for queued saves before committing a quit or restart.
/// Further requests share the first request's decision and completion callback.
pub fn prepare_to_quit(cx: &mut App, finish: impl FnOnce(&mut App) + 'static) {
    let Some(drain) = Drain::begin(cx) else {
        return;
    };
    let group = tracing::info_span!("app-quit", windows = cx.windows().len());
    if !super::has_saves(cx) {
        group.in_scope(|| {
            report(Ok(()), Duration::ZERO);
            finish(cx);
        });
        return;
    }
    cx.spawn(async move |cx| {
        async move {
            if drain.run(cx).await {
                cx.update(finish);
            }
        }
        .instrument(group)
        .await;
    })
    .detach();
}

/// Skip already captured saves in the shutdown fallback. Call only once
/// the final guard checks have passed and quit or restart is committed.
#[doc(hidden)]
pub fn commit_saves(cx: &App) {
    for queue in queues(cx) {
        if queue.0.status.get() == SaveStatus::Captured {
            queue.0.status.set(SaveStatus::Prepared);
        }
    }
}

// The weak reservation also releases on prompt dismissal or a lost host.
pub(crate) struct Drain {
    _reservation: Rc<()>,
}

impl Drain {
    pub(crate) fn begin(cx: &mut App) -> Option<Self> {
        let state = cx.default_global::<SaveQueues>();
        if state.draining.upgrade().is_some() {
            return None;
        }
        let reservation = Rc::new(());
        state.draining = Rc::downgrade(&reservation);
        Some(Self {
            _reservation: reservation,
        })
    }

    pub(crate) async fn run(&self, cx: &mut AsyncApp) -> bool {
        loop {
            let start = Instant::now();
            let executor = cx.background_executor().clone();
            let result = gpui::FutureExt::with_timeout(flush(cx, start), DRAIN_TIMEOUT, &executor)
                .await
                .unwrap_or(Err(DrainError::Timeout));
            report(result, start.elapsed());
            if result.is_ok() {
                return true;
            }
            let Some((host, prompt)) = cx.update(|cx| {
                let windows = cx.windows();
                #[allow(
                    clippy::disallowed_methods,
                    reason = "application quit flush prompt picks the active window before falling back"
                )]
                let host = cx
                    .active_window()
                    .filter(|w| windows.contains(w))
                    .or_else(|| windows.first().copied())?;
                let prompt = Prompt::with_buttons(
                    PromptLevel::Warning,
                    t(cx, "yard_shell.quit.save_warning"),
                    vec![
                        PromptButton::new(t(cx, "yard_shell.quit.retry")),
                        PromptButton::new(t(cx, "yard_shell.quit.anyway")),
                    ],
                );
                Some((host, prompt))
            }) else {
                cx.update(warn_when_reopened);
                return false;
            };
            match prompt_answer(host, &Extension::shell(), prompt, cx).await {
                Some((0, _)) => continue,
                Some((1, _)) => return true,
                _ => return false,
            }
        }
    }
}

// A condvar blocks its thread. Keep it off the executor that runs the
// deadline. A retry can reuse a wait still running after the timer won.
async fn wait_for_database(
    cx: &mut AsyncApp,
    database: yard_data::Database,
    start: Instant,
) -> Result<(), DrainError> {
    let wait = cx.update(|cx| {
        let slot = &mut cx.global_mut::<SaveQueues>().database_wait;
        if let Some(wait) = slot {
            return Ok(wait.clone());
        }
        let (send, receive) = oneshot::channel();
        std::thread::Builder::new()
            .name("quit-database".into())
            .spawn(move || {
                let remaining = DRAIN_TIMEOUT.saturating_sub(start.elapsed());
                // Fails only when the caller stopped waiting.
                send.send(database.flush_timeout(remaining)).ok();
            })
            .map_err(|_| DrainError::Failed)?;
        Ok(slot.insert(receive.shared()).clone())
    })?;
    let result = wait.await;
    cx.update(|cx| cx.global_mut::<SaveQueues>().database_wait = None);
    // An earlier attempt's waiter can time out before this attempt's
    // deadline. The loop rechecks the outstanding count and remaining time.
    match result {
        Ok(false) if start.elapsed() >= DRAIN_TIMEOUT => Err(DrainError::Timeout),
        Ok(_) => Ok(()),
        Err(_) => Err(DrainError::Failed),
    }
}

async fn flush(cx: &mut AsyncApp, start: Instant) -> Result<(), DrainError> {
    let mut first = true;
    loop {
        if start.elapsed() >= DRAIN_TIMEOUT {
            return Err(DrainError::Timeout);
        }
        let files = cx.update(|cx| {
            queues(cx)
                .into_iter()
                .filter(|queue| first || queue.0.status.get() == SaveStatus::Changed)
                .filter_map(|queue| queue.flush(cx, SaveReason::Drain))
                .collect::<Vec<_>>()
        });
        if start.elapsed() >= DRAIN_TIMEOUT {
            return Err(DrainError::Timeout);
        }
        // SQLite already works through its queue independently. Report a file
        // failure immediately and leave the other writes owned by their queues.
        if !files.is_empty() {
            try_join_all(
                files
                    .into_iter()
                    .map(|file| async move { file.await.then_some(()).ok_or(DrainError::Failed) }),
            )
            .await?;
        } else if let Some(writes) = cx.update(|cx| yard_settings::pending_writes(cx)) {
            if !writes.await {
                return Err(DrainError::Failed);
            }
        } else if let Some(database) = cx.update(|cx| pending_database(cx)) {
            wait_for_database(cx, database, start).await?;
        } else {
            return Ok(());
        }
        // Changes and newly registered stores during the wait share the same deadline.
        first = false;
    }
}

fn warn_when_reopened(cx: &mut App) {
    if cx.global::<SaveQueues>().warning.is_some() {
        return;
    }
    let subscription = cx.observe_new::<crate::Shell>(|_, _, cx| {
        cx.defer(|cx| {
            let Some(window) = cx
                .windows()
                .into_iter()
                .find(|w| w.downcast::<crate::Shell>().is_some())
            else {
                return;
            };
            // show_toast reads the root, so update the window without borrowing its Shell.
            // Fails only when the window has gone.
            window
                .update(cx, |_, window, cx| {
                    if cx.global_mut::<SaveQueues>().warning.take().is_some() {
                        let toast = yard_ui::Toast::localized(yard_ui::ToastKind::Warning, |cx| {
                            t(cx, "yard_shell.quit.save_warning")
                        });
                        Extension::shell().show_toast(toast, window, cx);
                    }
                })
                .ok();
        });
    });
    cx.global_mut::<SaveQueues>().warning = Some(subscription);
}
