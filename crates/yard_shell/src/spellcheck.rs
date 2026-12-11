use gpui::App;
use yard_ui::{Toast, ToastKind, set_spellcheck_error_handler};

/// Connects spelling menu errors to the shell toast in the affected window.
pub fn install_spellcheck_error_toast(cx: &mut App) {
    let shell = crate::Extension::shell();
    set_spellcheck_error_handler(cx, move |_, window, cx| {
        let toast = Toast::localized(ToastKind::Error, |cx| {
            yard_i18n::t(cx, "yard_ui.spellcheck_learn_failed")
        });
        shell.show_toast(toast, window, cx);
    });
}
