use gpui::{App, SharedString};

/// A failure to open the system file chooser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileDialogError {
    /// Linux has no file chooser portal.
    Unavailable,
    /// The request was invalid or the system chooser failed for another reason.
    Failed,
}

impl FileDialogError {
    /// A message for the user in the current language.
    pub fn message(self, cx: &App) -> SharedString {
        let key = match self {
            Self::Unavailable => "yard_ui.file_dialog_unavailable",
            Self::Failed => "yard_ui.file_dialog_failed",
        };
        yard_i18n::t(cx, key)
    }

    /// Classifies a platform file chooser error by inspecting its error chain.
    pub fn classify(mut error: &dyn std::error::Error) -> Self {
        // YARD receives no typed portal error, so match GPUI's missing-chooser
        // message or the D-Bus error names it passes through when the service is absent.
        const NO_PORTAL: &str =
            "Couldn't open file picker due to missing xdg-desktop-portal implementation.";
        loop {
            let message = error.to_string();
            if message == NO_PORTAL
                || message.contains("org.freedesktop.DBus.Error.ServiceUnknown")
                || message.contains("org.freedesktop.DBus.Error.NameHasNoOwner")
            {
                return Self::Unavailable;
            }
            match error.source() {
                Some(source) => error = source,
                None => return Self::Failed,
            }
        }
    }

    /// Returns the diagnostic log level and short reason word for this error.
    pub fn diagnostic(self) -> (log::Level, &'static str) {
        match self {
            Self::Unavailable => (log::Level::Warn, "unavailable"),
            Self::Failed => (log::Level::Error, "failed"),
        }
    }
}
