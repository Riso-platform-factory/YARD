mod bindings;
pub use bindings::*;
mod layout;
pub use layout::*;

use crate::read_user_keymap;
use gpui::{App, Global};
use std::{path::PathBuf, time::Duration};
use tracing::Instrument;
use yard_paths::FileCheck;

struct UserKeymapPath(PathBuf);
impl Global for UserKeymapPath {}

/// The file watched for user shortcuts, if the application has one.
pub fn user_keymap_path(cx: &App) -> Option<PathBuf> {
    cx.try_global::<UserKeymapPath>().map(|path| path.0.clone())
}

/// Checks `path` once a second and binds the user's keys again when it changes.
pub fn watch_user_keymap(cx: &mut App, path: PathBuf) {
    cx.set_global(UserKeymapPath(path.clone()));
    let span = tracing::info_span!("keymap-watch", path = %path.display());
    let _group = span.enter();
    let mut check = FileCheck::new(path.clone());
    check.check();
    tracing::debug!("started");
    let task_span = span.clone();
    cx.spawn(async move |cx| {
        async move {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if check.check().is_some() {
                    cx.update(|cx| {
                        let _group =
                            tracing::info_span!("keymap-reload", path = %path.display()).entered();
                        let keymap = match read_user_keymap(cx, &path) {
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
                    });
                }
            }
        }
        .instrument(task_span)
        .await
    })
    .detach();
}
