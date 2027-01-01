/// Reports a failed operation without exposing the error's private text.
///
/// Errors can contain user paths, URLs, or typed text, which must stay out of
/// both logs under `docs/src/development/log-privacy.md`.
pub trait ResultExt<T> {
    /// Writes one WARN on failure and returns the successful value as an Option.
    #[track_caller]
    fn warn_on_err(self, what: &'static str) -> Option<T>;
}

impl<T, E> ResultExt<T> for Result<T, E> {
    #[track_caller]
    fn warn_on_err(self, what: &'static str) -> Option<T> {
        match self {
            Ok(value) => Some(value),
            Err(_) => {
                let caller = std::panic::Location::caller();
                let file = caller.file().rsplit(['/', '\\']).next().unwrap_or_default();
                log::warn!("{what} failed ({file}:{})", caller.line());
                None
            }
        }
    }
}
