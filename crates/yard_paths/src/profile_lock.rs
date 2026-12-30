//! Exclusive ownership of a profile for the lifetime of the process.
use crate::Paths;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::Path;
use std::time::{Duration, Instant};

/// Keeps the profile locked until dropped. The lock file is never removed.
#[derive(Debug)]
pub struct ProfileLock {
    _file: File,
}

/// Contention is distinct from a filesystem that cannot provide a lock.
#[derive(Debug)]
pub enum ProfileLockError {
    Held,
    /// The running instance accepted the start during a retry.
    Forwarded,
    Unavailable(String),
}

/// Takes the profile's exclusive, nonblocking lock before any profile writers run.
pub fn take_profile_lock(paths: &Paths) -> Result<ProfileLock, ProfileLockError> {
    take_profile_lock_waiting(paths, Duration::ZERO, || false)
}

/// Retries only a busy lock. Before each retry, give a starting instance
/// the chance to accept the request and end the wait.
pub fn take_profile_lock_waiting(
    paths: &Paths,
    wait: Duration,
    mut forward: impl FnMut() -> bool,
) -> Result<ProfileLock, ProfileLockError> {
    let _group = tracing::info_span!("profile-lock").entered();
    let result = open_lock(paths).and_then(|file| {
        let start = Instant::now();
        let mut attempt = 0_u64;
        loop {
            match file.try_lock() {
                Ok(()) => {
                    #[cfg(unix)]
                    tighten_mode(&file)?;
                    return Ok(ProfileLock { _file: file });
                }
                Err(TryLockError::Error(error)) => return Err(unavailable(error)),
                Err(TryLockError::WouldBlock) => {}
            }
            let remaining = wait.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Err(ProfileLockError::Held);
            }
            #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
            std::thread::sleep(remaining.min(Duration::from_millis(50)));
            attempt += 1;
            tracing::debug!(attempt, "retry");
            if forward() {
                return Err(ProfileLockError::Forwarded);
            }
        }
    });
    match &result {
        Ok(_) => tracing::debug!("taken"),
        Err(ProfileLockError::Forwarded) => tracing::debug!("forwarded"),
        Err(ProfileLockError::Held) => tracing::info!("held"),
        Err(ProfileLockError::Unavailable(reason)) => {
            log::warn!("profile lock unavailable: {reason}")
        }
    }
    result
}

fn unavailable(error: std::io::Error) -> ProfileLockError {
    // OS errors carry the reason, without the profile path.
    ProfileLockError::Unavailable(error.to_string())
}

fn open_lock(paths: &Paths) -> Result<File, ProfileLockError> {
    create_data_dir(paths.data_dir()).map_err(unavailable)?;
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Do not follow substituted links or wait on a FIFO.
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT: inspect the link itself, not its target.
        options.custom_flags(0x00200000);
    }
    #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
    let file = options
        .open(paths.data_dir().join("profile.lock"))
        .map_err(unavailable)?;
    let metadata = file.metadata().map_err(unavailable)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(ProfileLockError::Unavailable(
            "the lock is not a regular file".into(),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid takes no arguments and has no preconditions.
        if metadata.uid() != unsafe { libc::geteuid() } {
            return Err(ProfileLockError::Unavailable(
                "the lock belongs to another user".into(),
            ));
        }
    }
    Ok(file)
}

/// Creates the data folder. On Linux a new one is private whatever the umask:
/// the single instance's socket goes under it, and this is its first writer.
fn create_data_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
    if !dir.exists() {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
        return fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
    fs::create_dir_all(dir)
}

#[cfg(unix)]
fn tighten_mode(file: &File) -> Result<(), ProfileLockError> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let metadata = file.metadata().map_err(unavailable)?;
    if metadata.mode() & 0o777 != 0o600 {
        // Ownership was checked before locking. Some filesystems expose a fixed
        // mode and refuse chmod even for the owner; they can still provide locks.
        if let Err(error) = file.set_permissions(fs::Permissions::from_mode(0o600))
            && !matches!(error.raw_os_error(), Some(libc::EPERM | libc::ENOTSUP))
        {
            return Err(unavailable(error));
        }
    }
    Ok(())
}
