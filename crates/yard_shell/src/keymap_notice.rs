//! One warning for the latest keymap load, even before the first window opens.

use crate::{Extension, Shell};
use gpui::{App, Entity, Global, SharedString, WeakEntity};
use std::path::PathBuf;
use yard_keymap::KeymapProblems;
use yard_ui::{Toast, ToastKind, ToastLayer};

const KEY: &str = "yard_shell.keymap";

#[derive(Default)]
struct KeymapNotice {
    pending: Option<Toast>,
    shown: Option<WeakEntity<ToastLayer>>,
}

impl Global for KeymapNotice {}

/// Follows the result of the initial load and each subsequent edit.
pub fn install_keymap_notice(cx: &mut App, path: PathBuf) {
    cx.set_global(KeymapNotice::default());
    cx.observe_new::<Shell>(|shell, _, cx| {
        if let Some(toast) = cx.global_mut::<KeymapNotice>().pending.take() {
            show(&shell.toast_layer, toast, cx);
        }
    })
    .detach();

    let mut loaded = false;
    let mut refresh = move |cx: &mut App| {
        let problems = cx.global::<KeymapProblems>();
        if !loaded && problems.file.is_none() {
            // A valid empty array counts as a load, a missing file does not.
            loaded = path.is_file();
        }
        let warning = problems.file.is_some() || !problems.entries.is_empty();
        let target = warning.then(|| current_layer(cx)).flatten();
        let previous = std::mem::take(cx.global_mut::<KeymapNotice>());
        if let Some(layer) = previous.shown.and_then(|layer| layer.upgrade())
            && Some(&layer) != target.as_ref()
        {
            layer.update(cx, |layer, cx| layer.hide_key(KEY, cx));
        }
        if !warning {
            return;
        }
        let folder = path.parent().unwrap_or(&path).to_owned();
        let toast = Toast::localized(ToastKind::Warning, move |cx| message(cx, loaded))
            .key(KEY)
            .localized_action(
                |cx| yard_i18n::t(cx, "yard_shell.show_data_folder"),
                move |_, cx| {
                    let _ = Extension::shell().reveal_path(&folder, cx);
                },
            );
        if let Some(layer) = target {
            show(&layer, toast, cx);
        } else {
            cx.global_mut::<KeymapNotice>().pending = Some(toast);
        }
    };
    if cx.has_global::<KeymapProblems>() {
        refresh(cx);
    }
    cx.observe_global::<KeymapProblems>(refresh).detach();
}

fn current_layer(cx: &App) -> Option<Entity<ToastLayer>> {
    cx.active_window()
        .into_iter()
        .chain(cx.windows())
        .find_map(|window| {
            let shell = window.downcast::<Shell>()?.read(cx).ok()?;
            Some(shell.toast_layer.clone())
        })
}

fn show(layer: &Entity<ToastLayer>, toast: Toast, cx: &mut App) {
    layer.update(cx, |layer, cx| layer.show_toast(toast, cx));
    cx.global_mut::<KeymapNotice>().shown = Some(layer.downgrade());
}

fn message(cx: &App, loaded: bool) -> SharedString {
    let problems = cx.global::<KeymapProblems>();
    if let Some(first) = problems.entries.first() {
        let count = problems.entries.len();
        if count == 1 {
            return yard_i18n::t_with(
                cx,
                "yard_shell.keymap.problems_one",
                &[("problem", &first.reason)],
            );
        }
        return yard_i18n::t_with(
            cx,
            "yard_shell.keymap.problems",
            &[("count", &count.to_string()), ("problem", &first.reason)],
        );
    }
    if loaded {
        yard_i18n::t(cx, "yard_shell.keymap.unreadable")
    } else {
        yard_i18n::t(cx, "yard_shell.keymap.unreadable_at_start")
    }
}
