//! One warning per file, even before the first window opens.

use crate::{Extension, Shell};
use gpui::{App, AppContext, Entity, Global, SharedString, WeakEntity};
use std::path::PathBuf;
use yard_keymap::KeymapProblems;
use yard_settings::{FileProblem, SettingsFileProblem};
use yard_ui::{Toast, ToastKind, ToastLayer};

#[derive(Default)]
struct FileNotice {
    pending: Option<Toast>,
    shown: Option<WeakEntity<ToastLayer>>,
}

impl FileNotice {
    fn show_pending(&mut self, layer: &Entity<ToastLayer>, cx: &mut App) {
        if let Some(toast) = self.pending.take() {
            layer.update(cx, |layer, cx| layer.show_toast(toast, cx));
            self.shown = Some(layer.downgrade());
        }
    }
}

fn install_file_notice<P: Global>(
    cx: &mut App,
    key: &'static str,
    mut warning: impl FnMut(&P) -> Option<Toast> + 'static,
) {
    let notice = cx.new(|_| FileNotice::default());
    let pending = notice.clone();
    cx.observe_new::<Shell>(move |shell, _, cx| {
        pending.update(cx, |notice, cx| notice.show_pending(&shell.toast_layer, cx));
    })
    .detach();

    let mut refresh = move |cx: &mut App| {
        let toast = warning(cx.global::<P>());
        let target = toast.as_ref().and_then(|_| current_layer(cx));
        notice.update(cx, |notice, cx| {
            if let Some(layer) = notice.shown.take().and_then(|layer| layer.upgrade())
                && Some(&layer) != target.as_ref()
            {
                layer.update(cx, |layer, cx| layer.hide_key(key, cx));
            }
            notice.pending = toast.map(|toast| toast.key(key));
            if let Some(layer) = target {
                notice.show_pending(&layer, cx);
            }
        });
    };
    if cx.has_global::<P>() {
        refresh(cx);
    }
    cx.observe_global::<P>(refresh).detach();
}

fn current_layer(cx: &App) -> Option<Entity<ToastLayer>> {
    #[allow(
        clippy::disallowed_methods,
        reason = "application file notice picks the active window before falling back"
    )]
    cx.active_window()
        .into_iter()
        .chain(cx.windows())
        .find_map(|window| {
            let shell = window.downcast::<Shell>()?.read(cx).ok()?;
            Some(shell.toast_layer.clone())
        })
}

/// Follows the result of the initial load and each subsequent edit.
pub fn install_keymap_notice(cx: &mut App, path: PathBuf) {
    let mut loaded = false;
    install_file_notice::<KeymapProblems>(cx, "yard_shell.keymap", move |problems| {
        // TODO(foreground-blocking): The keymap notice checks whether the file exists. Moved off the UI thread by #223.
        // https://github.com/Riso-platform-factory/YARD/issues/223
        #[allow(
            clippy::disallowed_methods,
            reason = "TODO(foreground-blocking): keymap file check"
        )]
        if !loaded && problems.file.is_none() {
            // A valid empty array counts as a load, a missing file does not.
            loaded = path.is_file();
        }
        if problems.file.is_none() && problems.entries.is_empty() {
            return None;
        }
        let folder = path.parent().unwrap_or(&path).to_owned();
        let toast = Toast::localized(ToastKind::Warning, move |cx| keymap_message(cx, loaded))
            .localized_action(
                |cx| yard_i18n::t(cx, "yard_shell.show_data_folder"),
                move |_, cx| {
                    // The folder may have disappeared. External open logs the refusal.
                    Extension::shell().reveal_path(&folder, cx).ok();
                },
            );
        Some(toast)
    });
}

/// Reports settings file errors until a successful read or reset.
pub fn install_settings_notice(cx: &mut App, path: PathBuf) {
    install_file_notice::<SettingsFileProblem>(cx, "yard_shell.settings", move |state| {
        let problem = state.0?;
        let path = path.clone();
        let name = path.file_name()?.to_string_lossy().into_owned();
        let toast = Toast::localized(ToastKind::Warning, move |cx| {
            if let Some((line, column)) = problem.position() {
                return yard_i18n::t_with(
                    cx,
                    "yard_shell.settings.position",
                    &[
                        ("file", &name),
                        ("line", &line.to_string()),
                        ("column", &column.to_string()),
                    ],
                );
            }
            let key = match problem {
                FileProblem::Parse(_) => "yard_shell.settings.error",
                FileProblem::Unreadable => "yard_shell.settings.unreadable",
            };
            yard_i18n::t_with(cx, key, &[("file", &name)])
        })
        .localized_action(
            |cx| yard_i18n::t(cx, "yard_shell.settings.open"),
            move |_, cx| {
                // The file may have disappeared. External open logs the refusal.
                Extension::shell().open_path(&path, cx).ok();
            },
        );
        Some(toast)
    });
}

fn keymap_message(cx: &App, loaded: bool) -> SharedString {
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
