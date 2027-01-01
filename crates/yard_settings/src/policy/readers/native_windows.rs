use super::*;
use windows::{
    Win32::{
        Foundation::{
            ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS, WIN32_ERROR,
        },
        System::Registry::*,
    },
    core::PCWSTR,
};
pub(super) struct Registry;
struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: this key owns the handle returned by RegOpenKeyExW.
        let _close_status = unsafe { RegCloseKey(self.0) };
    }
}
fn error(code: WIN32_ERROR) -> RegistryError {
    match code {
        ERROR_FILE_NOT_FOUND => RegistryError::NotFound,
        ERROR_ACCESS_DENIED => RegistryError::AccessDenied,
        ERROR_MORE_DATA => RegistryError::Oversized,
        _ => RegistryError::Other,
    }
}
impl WindowsRegistryBackend for Registry {
    fn open_key(
        &self,
        _: RegistryHive,
        subkey: &str,
        _: RegistryView,
    ) -> Result<Box<dyn WindowsRegistryKey>, RegistryError> {
        let path: Vec<u16> = subkey.encode_utf16().chain(Some(0)).collect();
        let mut handle = HKEY::default();
        // SAFETY: path is nul terminated and handle is a writable output.
        let code = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(path.as_ptr()),
                None,
                KEY_QUERY_VALUE | KEY_WOW64_64KEY,
                &mut handle,
            )
        };
        if code != ERROR_SUCCESS {
            return Err(error(code));
        }
        Ok(Box::new(Key(handle)))
    }
}
impl WindowsRegistryKey for Key {
    fn read_value(
        &self,
        name: &str,
        max_bytes: usize,
    ) -> Result<Option<RegistryValue>, RegistryError> {
        let name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let mut kind = REG_VALUE_TYPE::default();
        // One bounded query avoids an allocation race between size and data reads.
        let mut bytes = vec![0u8; max_bytes];
        let mut len = max_bytes as u32;
        // SAFETY: name is terminated and all output buffers have the stated sizes.
        let code = unsafe {
            RegQueryValueExW(
                self.0,
                PCWSTR(name.as_ptr()),
                None,
                Some(&mut kind),
                Some(bytes.as_mut_ptr()),
                Some(&mut len),
            )
        };
        if code == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if code != ERROR_SUCCESS {
            return Err(error(code));
        }
        if len as usize > max_bytes {
            return Err(RegistryError::Oversized);
        }
        bytes.truncate(len as usize);
        Ok(Some(match kind {
            REG_SZ if bytes.len().is_multiple_of(2) => {
                let mut units: Vec<u16> = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(u16::from_le_bytes)
                    .collect();
                if units.last() == Some(&0) {
                    units.pop();
                }
                match String::from_utf16(&units) {
                    Ok(s) if !s.contains('\0') => RegistryValue::Sz(s),
                    _ => RegistryValue::Other,
                }
            }
            REG_DWORD if bytes.len() == 4 => {
                RegistryValue::Dword(u32::from_le_bytes(bytes.try_into().unwrap()))
            }
            _ => RegistryValue::Other,
        }))
    }
}
