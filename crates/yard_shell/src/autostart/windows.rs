use super::{
    AutostartError, AutostartStatus, Operation, OperationError, SystemBackend, WindowsAction,
    WindowsRun, startup_approved_disabled, windows_outcome, windows_run_command,
    windows_run_matches,
};
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR},
        System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE,
            REG_ROUTINE_FLAGS, REG_SZ, REG_VALUE_TYPE, RRF_NOEXPAND, RRF_RT_ANY, RRF_RT_REG_BINARY,
            RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW,
            RegSetValueExW,
        },
    },
    core::{PCWSTR, w},
};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const STARTUP_APPROVED: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");

impl SystemBackend {
    pub(super) fn operate(&self, enabled: Option<bool>) -> Operation {
        if !yard_product::is_identifier(&self.identifier) {
            return Err(AutostartError::Failed.into());
        }
        let identifier: Vec<u16> = self.identifier.encode_utf16().chain([0]).collect();
        let name = PCWSTR(identifier.as_ptr());

        if enabled == Some(false) {
            if let Some(run) = RunKey::open_for_write()? {
                // SAFETY: The handle is open for writes and name is a terminated UTF-16 string.
                present(unsafe { RegDeleteValueW(run.0, name) })?;
            }
            return Ok(AutostartStatus::Disabled);
        }

        let value = read_value(RUN, name, RRF_RT_ANY | RRF_NOEXPAND)?;
        let approval_disabled = (value.is_some() || enabled == Some(true))
            && read_value(STARTUP_APPROVED, name, RRF_RT_REG_BINARY)?
                .is_some_and(|(_, bytes)| startup_approved_disabled(&bytes));
        let run = match value {
            None => WindowsRun::Missing,
            Some((REG_SZ | REG_EXPAND_SZ, bytes))
                if !approval_disabled && bytes.len().is_multiple_of(2) =>
            {
                let words: Vec<_> = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(u16::from_le_bytes)
                    .take_while(|word| *word != 0)
                    .collect();
                // Ill-formed UTF-16 cannot name our executable.
                let command = String::from_utf16(&words).ok();
                if windows_run_matches(command.as_deref(), self.exe()?) {
                    WindowsRun::Matches
                } else {
                    WindowsRun::Mismatch
                }
            }
            Some(_) => WindowsRun::Mismatch,
        };
        let (action, outcome) = windows_outcome(enabled, run, approval_disabled);
        if action == WindowsAction::Write {
            let command = windows_run_command(self.exe()?).ok_or(AutostartError::Failed)?;
            let command: Vec<u8> = command
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect();
            let run = RunKey::create()?;
            // SAFETY: The handle is open for writes. The name and REG_SZ data are terminated UTF-16.
            let result = unsafe { RegSetValueExW(run.0, name, None, REG_SZ, Some(&command)) };
            if result != ERROR_SUCCESS {
                return Err(OperationError::system(result.0));
            }
        }
        outcome.map_err(Into::into)
    }
}

fn read_value(
    key: PCWSTR,
    name: PCWSTR,
    flags: REG_ROUTINE_FLAGS,
) -> Result<Option<(REG_VALUE_TYPE, Vec<u8>)>, OperationError> {
    let mut length = 0;
    // SAFETY: Both names are terminated UTF-16 strings. A null data pointer queries the size.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            flags,
            None,
            None,
            Some(&mut length),
        )
    };
    if !present(result)? {
        return Ok(None);
    }
    // RegGetValueW can append a missing UTF-16 terminator.
    length = length.checked_add(2).ok_or(AutostartError::Failed)?;
    let mut bytes = vec![0; length as usize];
    let mut kind = REG_VALUE_TYPE::default();
    // SAFETY: The buffer is valid for length bytes and both out parameters are writable.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            flags,
            Some(&mut kind),
            Some(bytes.as_mut_ptr().cast()),
            Some(&mut length),
        )
    };
    if !present(result)? {
        return Ok(None);
    }
    bytes.truncate(length as usize);
    Ok(Some((kind, bytes)))
}

struct RunKey(HKEY);

impl RunKey {
    fn open_for_write() -> Result<Option<Self>, OperationError> {
        let mut key = HKEY::default();
        // SAFETY: RUN is a terminated UTF-16 string and key is writable for the returned handle.
        let result =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN, None, KEY_SET_VALUE, &mut key) };
        if present(result)? {
            Ok(Some(Self(key)))
        } else {
            Ok(None)
        }
    }

    fn create() -> Result<Self, OperationError> {
        let mut key = HKEY::default();
        // SAFETY: RUN is a terminated UTF-16 string and key is writable for the returned handle.
        let result = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                RUN,
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut key,
                None,
            )
        };
        if result == ERROR_SUCCESS {
            Ok(Self(key))
        } else {
            Err(OperationError::system(result.0))
        }
    }
}

impl Drop for RunKey {
    fn drop(&mut self) {
        // SAFETY: Each RunKey owns one live handle returned by a successful open or create call.
        let result = unsafe { RegCloseKey(self.0) };
        if result != ERROR_SUCCESS {
            log::warn!(
                "could not close autostart registry key (system status {})",
                result.0
            );
        }
    }
}

fn present(result: WIN32_ERROR) -> Result<bool, OperationError> {
    match result {
        ERROR_SUCCESS => Ok(true),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(false),
        _ => Err(OperationError::system(result.0)),
    }
}
