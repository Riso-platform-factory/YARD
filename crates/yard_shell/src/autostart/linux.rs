#[cfg(target_os = "linux")]
use super::SystemBackend;
use super::{
    AutostartError, AutostartStatus, DesktopEntry, Operation, OperationError, desktop_entry,
    parse_desktop_entry,
};
#[cfg(target_os = "linux")]
use std::{env, path::PathBuf};
use std::{fs, io::ErrorKind, path::Path};

#[cfg(target_os = "linux")]
impl SystemBackend {
    pub(super) fn operate(&self, enabled: Option<bool>) -> Operation {
        let config = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| {
                env::home_dir()
                    .filter(|home| home.is_absolute())
                    .map(|home| home.join(".config"))
            })
            .ok_or(AutostartError::Failed)?;
        linux_autostart_with_exe(
            &config.join("autostart"),
            &self.identifier,
            &self.product_name,
            enabled,
            self.exe(),
        )
    }
}

#[cfg(test)]
pub(super) fn linux_autostart(
    dir: &Path,
    identifier: &str,
    product_name: &str,
    exe: &Path,
    enabled: Option<bool>,
) -> Result<AutostartStatus, AutostartError> {
    linux_autostart_with_exe(dir, identifier, product_name, enabled, Ok(exe))
        .map_err(|error| error.error)
}

#[allow(
    clippy::disallowed_methods,
    reason = "the autostart queue runs on the background executor"
)]
fn linux_autostart_with_exe(
    dir: &Path,
    identifier: &str,
    product_name: &str,
    enabled: Option<bool>,
    exe: Result<&Path, OperationError>,
) -> Operation {
    if !yard_product::is_identifier(identifier) {
        return Err(AutostartError::Failed.into());
    }
    let path = dir.join(format!("{identifier}.desktop"));
    let current = fs::read_to_string(&path)
        .ok() // An unreadable file counts as absent.
        .and_then(|text| parse_desktop_entry(&text));

    if enabled == Some(false) {
        if matches!(current, Some(DesktopEntry::Program(_))) {
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(OperationError::io(error)),
            }
        }
        return Ok(AutostartStatus::Disabled);
    }

    let status = match current {
        None | Some(DesktopEntry::Off) => AutostartStatus::Disabled,
        Some(DesktopEntry::Program(program)) => {
            if program.starts_with('/') && exe?.to_str() == Some(&program) {
                return Ok(AutostartStatus::Enabled);
            }
            AutostartStatus::PathMismatch
        }
    };
    if enabled.is_none() {
        return Ok(status);
    }

    let exe = exe?;
    if !exe.to_str().is_some_and(|path| !path.contains('=')) {
        return Err(AutostartError::Failed.into());
    }
    let entry = desktop_entry(product_name, exe);
    yard_paths::write_atomic_without_logging_path(&path, entry.as_bytes())
        .map_err(OperationError::io)?;
    Ok(AutostartStatus::Enabled)
}
