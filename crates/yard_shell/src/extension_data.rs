//! Each extension's persistent folder in the application's data directory.

use crate::Extension;
use gpui::{App, AppContext, Global, Task};
#[cfg(any(test, feature = "test-support"))]
use std::sync::Arc;
use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
};

struct DataRoot(PathBuf);

impl Global for DataRoot {}

#[cfg(any(test, feature = "test-support"))]
type Check = dyn Fn(&Path) -> io::Result<()> + Send + Sync;
#[cfg(any(test, feature = "test-support"))]
struct TestCheck(Arc<Check>);

#[cfg(any(test, feature = "test-support"))]
impl Global for TestCheck {}

/// Why an extension's data folder could not be resolved. It contains no paths
/// or system error text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataDirError {
    NotSet,
    NotADirectory,
    Symlink,
    Io(io::ErrorKind),
}

impl fmt::Display for DataDirError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotSet => "not-set",
            Self::NotADirectory => "not-a-directory",
            Self::Symlink => "symlink",
            Self::Io(_) => "io-error",
        })
    }
}

impl std::error::Error for DataDirError {}

/// Sets the application's data root at startup. Directories are created on
/// demand by [Extension::data_dir].
pub fn set_data_dir(cx: &mut App, dir: PathBuf) {
    cx.set_global(DataRoot(dir));
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn set_data_dir_hook_for_tests(
    cx: &mut App,
    hook: impl Fn(&Path) -> io::Result<()> + Send + Sync + 'static,
) {
    if cx.is_test() {
        cx.set_global(TestCheck(Arc::new(hook)));
    }
}

impl Extension {
    /// Returns this extension's persistent folder, creating it if needed.
    /// Each call checks the filesystem and retries after any previous failure.
    pub fn data_dir(&self, cx: &App) -> Task<Result<PathBuf, DataDirError>> {
        let root = cx.try_global::<DataRoot>().map(|root| root.0.clone());
        #[cfg(any(test, feature = "test-support"))]
        let check = cx.try_global::<TestCheck>().map(|check| check.0.clone());
        let name = self.name.clone();
        let span = tracing::info_span!("extension-data-dir", extension = name.as_str());
        let dispatch = tracing::dispatcher::get_default(Clone::clone);
        let test = cx.is_test();
        let work = move || {
            tracing::dispatcher::with_default(&dispatch, || {
                span.in_scope(|| {
                    resolve(
                        root,
                        &name,
                        #[cfg(any(test, feature = "test-support"))]
                        check.as_deref(),
                    )
                    .inspect_err(|error| {
                        // The diagnostic logger forwards this warning into the group.
                        log::warn!("extension data folder unavailable: {error}");
                    })
                })
            })
        };
        cx.background_spawn(async move {
            if test {
                // GPUI polls test background tasks on the test thread.
                std::thread::scope(|scope| scope.spawn(work).join().expect("data folder check"))
            } else {
                work()
            }
        })
    }
}

fn resolve(
    root: Option<PathBuf>,
    name: &str,
    #[cfg(any(test, feature = "test-support"))] check: Option<&Check>,
) -> Result<PathBuf, DataDirError> {
    let root = root.ok_or(DataDirError::NotSet)?;
    let extensions = root.join("extensions");
    let dir = extensions.join(format!("ext-{name}"));
    #[cfg(any(test, feature = "test-support"))]
    if let Some(check) = check {
        check(&dir).map_err(|error| DataDirError::Io(error.kind()))?;
    }
    #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
    fs::create_dir_all(root).map_err(|error| match error.kind() {
        io::ErrorKind::AlreadyExists | io::ErrorKind::NotADirectory => DataDirError::NotADirectory,
        kind => DataDirError::Io(kind),
    })?;
    ensure_directory(&extensions)?;
    let created = ensure_directory(&dir)?;
    let result = if created { "created" } else { "existing" };
    tracing::debug!(result, "extension data folder ready");
    Ok(dir)
}

fn ensure_directory(path: &Path) -> Result<bool, DataDirError> {
    #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
    let (metadata, created) = match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
            let created = match fs::create_dir(path) {
                Ok(()) => true,
                // A concurrent request may have created it. Check what is there.
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => false,
                Err(error) => return Err(DataDirError::Io(error.kind())),
            };
            #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
            (fs::symlink_metadata(path), created)
        }
        result => (result, false),
    };
    let metadata = metadata.map_err(|error| DataDirError::Io(error.kind()))?;

    if is_link(&metadata) {
        return Err(DataDirError::Symlink);
    }
    if !metadata.is_dir() {
        return Err(DataDirError::NotADirectory);
    }
    Ok(created)
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

        // Junctions are reparse points even when reported as directories.
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
    }
    #[cfg(not(windows))]
    metadata.is_symlink()
}
