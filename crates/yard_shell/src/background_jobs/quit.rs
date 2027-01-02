use super::{AppJobs, Registry};
use crate::{
    Extension, Prompt,
    close_guard::{QuitCheck, install_quit_check, prompt_answer},
};
use futures::channel::oneshot;
use gpui::{AnyWindowHandle, App, FutureExt as _, Global, PromptButton, PromptLevel, Window};
use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};
use tracing::{Instrument, field};
use yard_i18n::{t, t_with};
use yard_ui::{Toast, ToastKind};

const TIMEOUT: Duration = Duration::from_secs(10);

struct Admission {
    registry: Arc<Registry>,
}

impl Drop for Admission {
    fn drop(&mut self) {
        let sender = {
            let mut schedule = self.registry.schedule.lock().unwrap();
            schedule.quitting = false;
            schedule.drained_at = None;
            schedule.drained.take()
        };
        drop(sender);
    }
}

#[derive(Default)]
struct TimeoutNotice(bool);

impl Global for TimeoutNotice {}

pub(super) fn install(cx: &mut App) {
    install_quit_check(cx, has_work, begin);
    cx.observe_new::<crate::Shell>(|_, _, cx| {
        if timeout_notice_pending(cx) {
            // Shells are created without a window context. Resolve their window
            // after GPUI has finished attaching the new root.
            cx.defer(|cx| {
                if timeout_notice_pending(cx) {
                    show_timeout(cx);
                }
            });
        }
    })
    .detach();
}

fn has_work(cx: &App) -> bool {
    cx.try_global::<AppJobs>()
        .is_some_and(|jobs| !jobs.0.schedule.lock().unwrap().active.is_empty())
}

fn begin(window: Option<AnyWindowHandle>, last_window: bool, cx: &mut App) -> Option<QuitCheck> {
    if !last_window && !has_work(cx) {
        return None;
    }
    let registry = AppJobs::ensure(cx).clone();
    let (jobs, drained) = {
        let mut schedule = registry.schedule.lock().unwrap();
        let jobs = schedule.active.len();
        if jobs == 0 && !last_window {
            return None;
        }
        schedule.quitting = true;
        let (sender, receiver) = oneshot::channel();
        if jobs != 0 {
            schedule.drained = Some(sender);
        }
        (jobs, receiver)
    };
    let admission = Admission {
        registry: registry.clone(),
    };
    let commit_registry = registry.clone();
    let ready = Box::new(move || commit_registry.schedule.lock().unwrap().active.is_empty());
    if jobs == 0 {
        return Some(QuitCheck {
            allowed: None,
            ready,
            finish: Box::new(move |_| drop(admission)),
        });
    }

    let group = tracing::info_span!("job-quit-check", jobs, answer = field::Empty);
    let trace = group.clone();
    let timed_out = Rc::new(Cell::new(false));
    let expired = timed_out.clone();
    let answered = Rc::new(Cell::new(false));
    let has_answer = answered.clone();
    let start = registry.executor.now();
    let allowed = cx.spawn(async move |cx| {
        let span = trace.clone();
        async move {
            let deadline = if let Some(window) = window {
                let prompt = cx.update(|cx| quit_prompt(jobs, cx));
                let answer = prompt_answer(window, &Extension::shell(), prompt, cx).await;
                has_answer.set(true);
                let accepted = match answer {
                    Some((1, at)) => {
                        trace.record("answer", "cancel-jobs-and-quit");
                        registry.cancel_all();
                        at
                    }
                    Some((2, at)) => {
                        trace.record("answer", "wait-and-quit");
                        at
                    }
                    _ => {
                        trace.record("answer", "keep-open");
                        return false;
                    }
                };
                accepted + TIMEOUT
            } else {
                has_answer.set(true);
                trace.record("answer", "no-window");
                start + TIMEOUT
            };

            let remaining = deadline.saturating_duration_since(registry.executor.now());
            let _outcome = drained.with_timeout(remaining, &registry.executor).await;
            let in_time = registry
                .schedule
                .lock()
                .unwrap()
                .drained_at
                .is_some_and(|at| at <= deadline);
            if !in_time {
                expired.set(true);
                cx.update(show_timeout);
            }
            in_time
        }
        .instrument(span)
        .await
    });
    Some(QuitCheck {
        allowed: Some(allowed),
        ready,
        finish: Box::new(move |committed| {
            drop(admission);
            if !answered.get() {
                group.record("answer", "keep-open");
            }
            let outcome = match (committed, timed_out.get()) {
                (true, _) => "quit",
                (false, true) => "timed-out",
                _ => "kept-open",
            };
            group.in_scope(|| tracing::debug!(outcome, "finished"));
        }),
    })
}

fn quit_prompt(jobs: usize, cx: &App) -> Prompt {
    Prompt::with_buttons(
        PromptLevel::Warning,
        t(cx, "yard_shell.background_jobs.quit_title"),
        vec![
            PromptButton::cancel(t(cx, "yard_shell.background_jobs.quit_keep")),
            PromptButton::new(t(cx, "yard_shell.background_jobs.quit_cancel")),
            PromptButton::new(t(cx, "yard_shell.background_jobs.quit_wait")),
        ],
    )
    .detail(t_with(
        cx,
        if jobs == 1 {
            "yard_shell.background_jobs.quit_detail_one"
        } else {
            "yard_shell.background_jobs.quit_detail"
        },
        &[("count", &jobs.to_string())],
    ))
}

fn timeout_notice_pending(cx: &App) -> bool {
    cx.try_global::<TimeoutNotice>()
        .is_some_and(|notice| notice.0)
}

fn show_timeout(cx: &mut App) {
    let windows = cx.windows();
    #[allow(
        clippy::disallowed_methods,
        reason = "quit timeout notice prefers the active window before falling back"
    )]
    let shell = cx
        .active_window()
        .filter(|window| windows.contains(window))
        .as_ref()
        .and_then(AnyWindowHandle::downcast::<crate::Shell>)
        .or_else(|| windows.iter().find_map(AnyWindowHandle::downcast));
    let shown = shell.is_some_and(|window| {
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| timeout_toast(window, cx))
            .is_ok()
    });
    cx.default_global::<TimeoutNotice>().0 = !shown;
}

fn timeout_toast(window: &mut Window, cx: &mut App) {
    let toast = Toast::localized(ToastKind::Warning, |cx| {
        t(cx, "yard_shell.background_jobs.quit_timeout")
    });
    Extension::shell().show_toast(toast, window, cx);
}
