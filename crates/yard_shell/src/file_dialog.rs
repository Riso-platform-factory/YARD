//! Native file dialogs available through the extension handle.

use futures::channel::oneshot;
use gpui::{App, PathPromptOptions};
use std::path::{Path, PathBuf};
use tracing::{Instrument, Span};
use yard_ui::FileDialogError;

impl crate::Extension {
    /// Opens the system chooser. The callback receives `Ok(Some(paths))` for
    /// a selection, even an empty one, or `Ok(None)` if the user cancels or
    /// the dialog closes without answering. `Err(Unavailable)` means Linux
    /// has no file chooser portal. `Err(Failed)` means neither files nor
    /// directories were requested or the chooser otherwise failed to open.
    /// The caller shows the user [`FileDialogError::message`] on failure.
    // TODO(file-dialogs-filters): filters and a starting folder for choose_paths. Unblocked when GPUI's PathPromptOptions has them.
    // https://github.com/Riso-platform-factory/YARD/issues/14
    pub fn choose_paths(
        &self,
        options: PathPromptOptions,
        cx: &mut App,
        on_paths: impl FnOnce(Result<Option<Vec<PathBuf>>, FileDialogError>, &mut App) + 'static,
    ) {
        let span = tracing::info_span!(
            "file-dialog",
            extension = self.name.as_str(),
            kind = "open",
            files = options.files,
            directories = options.directories,
            multiple = options.multiple,
        );
        let group = span.enter();
        if !options.files && !options.directories {
            tracing::info!("refused: neither files nor directories requested");
            drop(group);
            cx.defer(move |cx| span.in_scope(|| on_paths(Err(FileDialogError::Failed), cx)));
            return;
        }
        if options.files && options.directories && !cx.can_select_mixed_files_and_dirs() {
            tracing::warn!(
                "the system cannot select files and folders together; showing a folder chooser"
            );
        }
        let receiver = cx.prompt_for_paths(options);
        tracing::debug!("shown");
        drop(group);
        finish_dialog(receiver, span, Vec::as_slice, cx, on_paths);
    }

    /// Opens the system save chooser in `directory` with the suggested name.
    /// The callback receives `Ok(Some(path))` for a selection or `Ok(None)`
    /// if the user cancels or the dialog closes without answering.
    /// `Err(Unavailable)` means Linux has no file chooser portal.
    /// `Err(Failed)` means the chooser otherwise failed to open.
    /// The caller shows the user [`FileDialogError::message`] on failure.
    pub fn choose_new_path(
        &self,
        directory: &Path,
        suggested_name: Option<&str>,
        cx: &mut App,
        on_path: impl FnOnce(Result<Option<PathBuf>, FileDialogError>, &mut App) + 'static,
    ) {
        let span =
            tracing::info_span!("file-dialog", extension = self.name.as_str(), kind = "save");
        let receiver = span.in_scope(|| {
            let receiver = cx.prompt_for_new_path(directory, suggested_name);
            tracing::debug!("shown");
            receiver
        });
        finish_dialog(receiver, span, std::slice::from_ref, cx, on_path);
    }

    /// Opens the save chooser without logging paths or native error text.
    /// A dismissed dialog returns `Ok(None)`, and a dialog failure returns `Err`.
    #[doc(hidden)]
    pub fn choose_new_path_private(
        &self,
        directory: &Path,
        suggested_name: Option<&str>,
        cx: &mut App,
    ) -> impl Future<Output = Result<Option<PathBuf>, FileDialogError>> + use<> {
        // TODO(file-dialog-private-log): GPUI may still log errors from its own dialog setup.
        // Windows GPUI canonicalizes and logs folder setup errors, so use its default folder.
        // https://github.com/Riso-platform-factory/YARD/issues/59
        let directory = if cfg!(windows) {
            Path::new("")
        } else {
            directory
        };
        let receiver = cx.prompt_for_new_path(directory, suggested_name);
        async move {
            match receiver.await {
                Ok(Ok(selection)) => Ok(selection),
                Ok(Err(error)) => Err(FileDialogError::classify(error.as_ref())),
                Err(_) => Ok(None),
            }
        }
    }
}

fn finish_dialog<T: 'static>(
    receiver: oneshot::Receiver<gpui::Result<Option<T>>>,
    span: Span,
    as_paths: fn(&T) -> &[PathBuf],
    cx: &mut App,
    on_selection: impl FnOnce(Result<Option<T>, FileDialogError>, &mut App) + 'static,
) {
    cx.spawn(async move |cx| {
        async move {
            let selection = match receiver.await {
                Ok(Ok(Some(selection))) => {
                    let paths = as_paths(&selection);
                    tracing::debug!(count = paths.len() as u64, outcome = "chosen", "chosen");
                    Ok(Some(selection))
                }
                Ok(Ok(None)) => {
                    tracing::info!("cancelled");
                    Ok(None)
                }
                Ok(Err(error)) => {
                    let error = FileDialogError::classify(error.as_ref());
                    let (level, reason) = error.diagnostic();
                    log::log!(level, "could not show file dialog: {reason}");
                    Err(error)
                }
                Err(_) => {
                    tracing::info!("no answer");
                    Ok(None)
                }
            };
            cx.update(|cx| on_selection(selection, cx));
        }
        .instrument(span)
        .await
    })
    .detach();
}

#[cfg(test)]
mod tests;
