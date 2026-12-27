//! The application's cache folder, and each extension's subfolder in it.

use crate::Extension;
use gpui::{App, Global};
use std::{
    collections::BTreeSet,
    fmt, io,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
struct CacheDir {
    /// The application's cache folder, set once at startup.
    root: Option<PathBuf>,
    /// The extensions whose subfolder this run already logged as ready.
    ready: BTreeSet<String>,
}

impl Global for CacheDir {}

/// Whether a call without a cache folder was already reported in this run.
static NOT_SET_REPORTED: AtomicBool = AtomicBool::new(false);

/// Why an extension's cache folder is not available.
#[derive(Debug)]
pub enum CacheDirError {
    /// No cache folder was set: the application did not start through
    /// `yard_app`.
    NotSet,
    /// The folder could not be created. The next call tries again.
    Create { path: PathBuf, source: io::Error },
}

impl fmt::Display for CacheDirError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSet => write!(f, "no cache folder is set"),
            Self::Create { path, source } => write!(
                f,
                "the cache folder {} could not be created: {source}",
                path.display()
            ),
        }
    }
}

impl std::error::Error for CacheDirError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::NotSet => None,
            Self::Create { source, .. } => Some(source),
        }
    }
}

/// Sets the application's cache folder, once at startup. It is not created
/// here: each extension's subfolder is created on its first use.
pub fn set_cache_dir(cx: &mut App, dir: PathBuf) {
    let cache = cx.default_global::<CacheDir>();
    if cache.root.is_some() {
        log::error!("the cache folder must be set once");
        return;
    }
    tracing::debug!(path = %dir.display(), "cache folder set");
    cache.root = Some(dir);
}

impl Extension {
    /// The extension's own cache folder, `<cache>/<extension name>`, for files
    /// it can rebuild. Each call creates it if it is missing; if that fails,
    /// the next call tries again. The user or the system may delete it at any
    /// time.
    pub fn cache_dir(&self, cx: &mut App) -> Result<PathBuf, CacheDirError> {
        let _group = tracing::info_span!("cache-dir", extension = self.name.as_str()).entered();
        let Some(root) = cx.default_global::<CacheDir>().root.clone() else {
            if !NOT_SET_REPORTED.swap(true, Ordering::Relaxed) {
                log::error!(
                    "no cache folder is set: the application did not start through yard_app"
                );
            }
            return Err(CacheDirError::NotSet);
        };
        let dir = root.join(&self.name);
        // TODO(foreground-blocking): Cache lookup creates a folder on the UI thread. Return a background task.
        // https://github.com/Riso-platform-factory/YARD/issues/223
        #[allow(
            clippy::disallowed_methods,
            reason = "TODO(foreground-blocking): cache creation"
        )]
        match std::fs::create_dir_all(&dir) {
            Ok(()) => {
                if cx.global_mut::<CacheDir>().ready.insert(self.name.clone()) {
                    tracing::debug!(path = %dir.display(), "ready");
                }
                Ok(dir)
            }
            // The logger forwards the record into the trace, inside this group.
            Err(source) => {
                log::warn!(
                    "the cache folder {} of {} was not created: {source}",
                    dir.display(),
                    self.name
                );
                Err(CacheDirError::Create { path: dir, source })
            }
        }
    }
}
