use serde_json::Value;
use std::{
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

pub type MigrationStep = fn(&mut Value) -> Result<(), String>;

pub struct Format {
    pub name: &'static str,
    pub current: u64,
    /// Step zero upgrades version 1 to 2.
    pub steps: &'static [MigrationStep],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadStatus {
    Missing,
    Current,
    Migrated { from: u64, to: u64 },
    Newer { found: u64 },
    MigrationFailed { from: u64 },
    Corrupt,
    Unreadable,
}

#[derive(Debug)]
pub struct Loaded<T> {
    pub value: Option<T>,
    pub status: LoadStatus,
    pub writable: bool,
}

/// Loads a versioned file, backing up data before replacing it.
pub fn load<T>(
    path: &Path,
    format: &Format,
    decode: impl FnOnce(Value) -> Result<T, String>,
) -> Loaded<T> {
    debug_assert_eq!(
        format.current.checked_sub(1),
        Some(format.steps.len() as u64),
        "invalid migration chain for {}",
        format.name,
    );

    let file = format.name;
    // TODO(foreground-blocking): First store access can read on the UI thread. Load stores on a worker.
    // https://github.com/Riso-platform-factory/YARD/issues/223
    #[allow(
        clippy::disallowed_methods,
        reason = "TODO(foreground-blocking): lazy store load"
    )]
    let original = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Loaded {
                value: None,
                status: LoadStatus::Missing,
                writable: true,
            };
        }
        Err(error) => {
            log::warn!("could not read {file}: {}", error.kind());
            return unusable(LoadStatus::Unreadable);
        }
    };

    let Ok(value) = serde_json::from_slice::<Value>(&original) else {
        return corrupt(path, file);
    };
    let Some(version) = value
        .get("version")
        .and_then(Value::as_u64)
        .filter(|&v| v > 0)
    else {
        return corrupt(path, file);
    };

    match version.cmp(&format.current) {
        std::cmp::Ordering::Greater => {
            log::warn!(
                "{file} has newer version {version}, expected {}",
                format.current
            );
            unusable(LoadStatus::Newer { found: version })
        }
        std::cmp::Ordering::Less => migrate(path, format, version, value, &original, decode),
        std::cmp::Ordering::Equal => match decode(value) {
            Ok(value) => Loaded {
                value: Some(value),
                status: LoadStatus::Current,
                writable: true,
            },
            Err(_) => corrupt(path, file),
        },
    }
}

fn migrate<T>(
    path: &Path,
    format: &Format,
    from: u64,
    mut value: Value,
    original: &[u8],
    decode: impl FnOnce(Value) -> Result<T, String>,
) -> Loaded<T> {
    let file = format.name;
    let to = format.current;
    let _span = tracing::info_span!("file-migrate", file, from, to).entered();
    let failed = LoadStatus::MigrationFailed { from };
    for version in from..to {
        let step = usize::try_from(version - 1)
            .ok()
            .and_then(|index| format.steps.get(index));
        let next = version + 1;
        if !step.is_some_and(|step| step(&mut value).is_ok()) {
            log::error!("could not migrate {file} from version {version} to {next}");
            return unusable(failed);
        }
        tracing::debug!(from = version, to = next, "step applied");
    }
    let Some(object) = value.as_object_mut() else {
        log::error!("migration of {file} did not produce a JSON object");
        return unusable(failed);
    };
    object.insert("version".into(), Value::from(to));

    let migrated = value.to_string();
    let Ok(value) = decode(value) else {
        log::error!("could not decode {file} after migration to version {to}");
        return unusable(failed);
    };

    let writable = if let Err(error) = write_backup(path, file, from, original) {
        log::warn!(
            "could not back up {file} at version {from}: {}",
            error.kind()
        );
        false
    } else {
        // TODO(foreground-blocking): Migration writes the file on the caller's thread. Move the whole migration to a worker.
        // https://github.com/Riso-platform-factory/YARD/issues/223
        match yard_paths::write_atomic_if(path, migrated.as_bytes(), || {
            // TODO(foreground-blocking): The UI can wait for the pre-write read. Recheck the file on the migration worker.
            // https://github.com/Riso-platform-factory/YARD/issues/223
            #[allow(
                clippy::disallowed_methods,
                reason = "TODO(foreground-blocking): migration recheck"
            )]
            Ok(fs::read(path)? == original)
        }) {
            Ok(true) => true,
            Ok(false) => {
                log::warn!("{file} changed while migrating");
                false
            }
            Err(error) => {
                log::warn!("could not write migrated {file}: {}", error.kind());
                false
            }
        }
    };
    tracing::debug!("migrated");
    Loaded {
        value: Some(value),
        status: LoadStatus::Migrated { from, to },
        writable,
    }
}

fn corrupt<T>(path: &Path, file: &str) -> Loaded<T> {
    let backup = append_suffix(path, ".corrupt.bak");
    // TODO(foreground-blocking): First access can rename a corrupt store. Recover it on a worker.
    // https://github.com/Riso-platform-factory/YARD/issues/223
    #[allow(
        clippy::disallowed_methods,
        reason = "TODO(foreground-blocking): corrupt store"
    )]
    let writable = match fs::rename(path, backup) {
        Ok(()) => {
            log::warn!("{file} is corrupt and was moved aside");
            true
        }
        Err(error) => {
            log::warn!(
                "{file} is corrupt and could not be moved aside: {}",
                error.kind()
            );
            false
        }
    };
    Loaded {
        writable,
        ..unusable(LoadStatus::Corrupt)
    }
}

fn write_backup(path: &Path, file: &str, version: u64, original: &[u8]) -> io::Result<()> {
    let backup = append_suffix(path, &format!(".v{version}.bak"));
    // TODO(foreground-blocking): Migration checks the backup on the UI thread. Check it on the migration worker.
    // https://github.com/Riso-platform-factory/YARD/issues/223
    #[allow(
        clippy::disallowed_methods,
        reason = "TODO(foreground-blocking): backup check"
    )]
    if fs::symlink_metadata(&backup).is_ok_and(|metadata| metadata.is_file()) {
        return Ok(());
    }

    let name = backup.file_name().unwrap_or_default().to_string_lossy();
    let _span = tracing::info_span!("file-backup", file, backup = %name).entered();
    // TODO(foreground-blocking): The backup write rechecks the path on the UI thread. Run both on the migration worker.
    // https://github.com/Riso-platform-factory/YARD/issues/223
    #[allow(
        clippy::disallowed_methods,
        reason = "TODO(foreground-blocking): backup write and recheck"
    )]
    yard_paths::write_atomic_if(&backup, original, || match fs::symlink_metadata(&backup) {
        Ok(metadata) if metadata.is_file() => Ok(false),
        Ok(_) => Err(ErrorKind::AlreadyExists.into()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error),
    })?;
    Ok(())
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    name.into()
}

fn unusable<T>(status: LoadStatus) -> Loaded<T> {
    Loaded {
        value: None,
        status,
        writable: false,
    }
}
