mod bindings;
pub use bindings::*;
mod layout;
pub use layout::*;

use crate::parse_user_keymap;
use gpui::{App, Global, Task};
use std::{path::PathBuf, time::Duration};
use tracing::Instrument;
use yard_paths::{FileCheck, read_file_state};

struct UserKeymapWatch {
    path: PathBuf,
    check: FileCheck,
    _task: Task<()>,
}
impl Global for UserKeymapWatch {}

/// The file watched for user shortcuts, if the application has one.
pub fn user_keymap_path(cx: &App) -> Option<PathBuf> {
    cx.try_global::<UserKeymapWatch>()
        .map(|watch| watch.path.clone())
}

/// The next poll still needs to bind the shortcuts just written.
pub(crate) fn invalidate_pending_read(cx: &mut App) {
    if cx.has_global::<UserKeymapWatch>() {
        cx.global_mut::<UserKeymapWatch>()
            .check
            .invalidate_pending_reads();
    }
}

/// Checks `path` once a second and binds the user's keys again when it changes.
pub fn watch_user_keymap(cx: &mut App, path: PathBuf) {
    let span = tracing::info_span!("keymap-watch", path = %path.display());
    let _group = span.enter();
    let mut check = FileCheck::new(path.clone());
    check.check();
    tracing::debug!("started");
    let task_span = span.clone();
    let watch_path = path.clone();
    let task = cx.spawn(async move |cx| {
        async move {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let generation =
                    cx.read_global::<UserKeymapWatch, _>(|watch, _| watch.check.generation());
                let read_path = path.clone();
                let state = cx
                    .background_executor()
                    .spawn(async move { read_file_state(&read_path) }.in_current_span())
                    .await;
                cx.update(|cx| {
                    let check = &mut cx.global_mut::<UserKeymapWatch>().check;
                    if let Some(state) = check.commit_if_current(generation, state) {
                        let _group =
                            tracing::info_span!("keymap-reload", path = %path.display()).entered();
                        let parsed = tracing::info_span!("keymap-load", path = %path.display())
                            .in_scope(|| parse_user_keymap(cx, state));
                        let keymap = match parsed {
                            Ok(keymap) => keymap,
                            Err(error) => {
                                error.report(cx);
                                tracing::debug!("kept the last shortcuts");
                                return;
                            }
                        };
                        let cleared = bindings::clear_keeping_foreign(cx);
                        let defaults = bindings::bind_defaults(cx, None);
                        tracing::debug!(count = defaults, "defaults bound");
                        let foreign = cleared.foreign.len();
                        cx.bind_keys(cleared.foreign);
                        keymap.bind(cx);
                        bindings::finish_rebuild(cx, cleared.before, foreign);
                    }
                });
            }
        }
        .instrument(task_span)
        .await
    });
    cx.set_global(UserKeymapWatch {
        path: watch_path,
        check,
        _task: task,
    });
}
