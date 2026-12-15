//! Exclusive ownership of a profile for the lifetime of the process.
use crate::Paths;
use std::fs::{self, File, OpenOptions, TryLockError};

/// Keeps the profile locked until dropped. The lock file is never removed.
#[derive(Debug)]
pub struct ProfileLock {
    _file: File,
}

/// Contention is distinct from a filesystem that cannot provide a lock.
#[derive(Debug)]
pub enum ProfileLockError {
    Held,
    Unavailable(String),
}

/// Takes the profile's exclusive, nonblocking lock before any profile writers run.
pub fn take_profile_lock(paths: &Paths) -> Result<ProfileLock, ProfileLockError> {
    let _group = tracing::info_span!("profile-lock").entered();
    let result = open_lock(paths).and_then(|file| match file.try_lock() {
        Ok(()) => {
            #[cfg(unix)]
            tighten_mode(&file)?;
            Ok(ProfileLock { _file: file })
        }
        Err(TryLockError::WouldBlock) => Err(ProfileLockError::Held),
        Err(TryLockError::Error(error)) => Err(unavailable(error)),
    });
    match &result {
        Ok(_) => tracing::debug!("taken"),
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
    fs::create_dir_all(paths.data_dir()).map_err(unavailable)?;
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
