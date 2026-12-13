use super::{PolicyRead, PolicySource};
use gpui::{App, Global};
use serde_json::Value;
use std::collections::BTreeMap;
use yard_product::Product;

const KEYS: [&str; 3] = ["ThemeMode", "ProxyUrl", "AutomaticUpdates"];
pub struct NoPolicySource;
impl PolicySource for NoPolicySource {
    fn name(&self) -> &'static str {
        "none"
    }
    fn read(&self) -> PolicyRead {
        PolicyRead::Missing
    }
}

struct SourceOverride(Option<Box<dyn PolicySource>>);
impl Global for SourceOverride {}
/// Installs a review or test source, consumed once by startup.
pub fn set_policy_source(cx: &mut App, source: Box<dyn PolicySource>) {
    cx.set_global(SourceOverride(Some(source)));
}
pub fn take_policy_source(cx: &mut App, product: Product) -> Box<dyn PolicySource> {
    if cx.has_global::<SourceOverride>()
        && let Some(source) = cx.global_mut::<SourceOverride>().0.take()
    {
        return source;
    }
    if cx.is_test() {
        Box::new(NoPolicySource)
    } else {
        system_policy_source(product)
    }
}
pub fn system_policy_source(product: Product) -> Box<dyn PolicySource> {
    #[cfg(target_os = "macos")]
    {
        Box::new(MacosPolicySource::new(product))
    }
    #[cfg(target_os = "windows")]
    {
        Box::new(WindowsPolicySource::new(product))
    }
    #[cfg(target_os = "linux")]
    {
        Box::new(LinuxPolicySource::new(product))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = product;
        Box::new(NoPolicySource)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CfPreferenceValue {
    String(String),
    Bool(bool),
    Other,
}
pub trait CfPreferencesBackend: 'static {
    fn is_forced(&self, key: &str, application_id: &str) -> bool;
    fn copy_value(&self, key: &str, application_id: &str) -> Option<CfPreferenceValue>;
}
pub struct MacosPolicySource {
    product: Product,
    backend: Box<dyn CfPreferencesBackend>,
}
impl MacosPolicySource {
    pub fn with_backend(product: Product, backend: impl CfPreferencesBackend) -> Self {
        Self {
            product,
            backend: Box::new(backend),
        }
    }
    #[cfg(target_os = "macos")]
    pub fn new(product: Product) -> Self {
        Self::with_backend(product, native_macos::Preferences)
    }
}
impl PolicySource for MacosPolicySource {
    fn name(&self) -> &'static str {
        "macos"
    }
    fn read(&self) -> PolicyRead {
        let mut entries = BTreeMap::new();
        for key in KEYS {
            if self.backend.is_forced(key, self.product.identifier) {
                let value = match self.backend.copy_value(key, self.product.identifier) {
                    Some(CfPreferenceValue::String(s)) => Value::String(s),
                    Some(CfPreferenceValue::Bool(b)) => Value::Bool(b),
                    _ => Value::Null,
                };
                entries.insert(key.into(), value);
            }
        }
        if entries.is_empty() {
            PolicyRead::Missing
        } else {
            PolicyRead::Loaded(entries)
        }
    }
}

pub fn windows_policy_subkey(identifier: &str) -> Option<String> {
    if !yard_product::is_identifier(identifier) {
        return None;
    }
    let (vendor, product) = identifier.rsplit_once('.')?;
    Some(format!("SOFTWARE\\Policies\\{vendor}\\{product}"))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryHive {
    Hklm,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryView {
    Bit64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryValue {
    Sz(String),
    ExpandSz(String),
    Dword(u32),
    Other,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryError {
    NotFound,
    AccessDenied,
    Oversized,
    Other,
}
pub trait WindowsRegistryKey {
    fn read_value(
        &self,
        name: &str,
        max_bytes: usize,
    ) -> Result<Option<RegistryValue>, RegistryError>;
}
pub trait WindowsRegistryBackend: 'static {
    fn open_key(
        &self,
        hive: RegistryHive,
        subkey: &str,
        view: RegistryView,
    ) -> Result<Box<dyn WindowsRegistryKey>, RegistryError>;
}
pub struct WindowsPolicySource {
    product: Product,
    backend: Box<dyn WindowsRegistryBackend>,
}
impl WindowsPolicySource {
    pub fn with_backend(product: Product, backend: impl WindowsRegistryBackend) -> Self {
        Self {
            product,
            backend: Box::new(backend),
        }
    }
    #[cfg(target_os = "windows")]
    pub fn new(product: Product) -> Self {
        Self::with_backend(product, native_windows::Registry)
    }
}
impl PolicySource for WindowsPolicySource {
    fn name(&self) -> &'static str {
        "windows"
    }
    fn read(&self) -> PolicyRead {
        let Some(path) = windows_policy_subkey(self.product.identifier) else {
            return PolicyRead::Unreadable("identifier");
        };
        let key = match self
            .backend
            .open_key(RegistryHive::Hklm, &path, RegistryView::Bit64)
        {
            Ok(key) => key,
            Err(RegistryError::NotFound) => return PolicyRead::Missing,
            Err(_) => return PolicyRead::Unreadable("registry"),
        };
        let mut entries = BTreeMap::new();
        const MAX_BYTES: usize = 64 * 1024;
        for name in KEYS {
            let value = match key.read_value(name, MAX_BYTES) {
                Ok(None) | Err(RegistryError::NotFound) => continue,
                Ok(Some(RegistryValue::Sz(s))) if s.encode_utf16().count() < MAX_BYTES / 2 => {
                    Value::String(s)
                }
                Ok(Some(RegistryValue::Dword(0))) => Value::Bool(false),
                Ok(Some(RegistryValue::Dword(1))) => Value::Bool(true),
                Err(RegistryError::AccessDenied | RegistryError::Other) => {
                    return PolicyRead::Unreadable("registry");
                }
                _ => Value::Null,
            };
            entries.insert(name.into(), value);
        }
        PolicyRead::Loaded(entries)
    }
}

#[cfg(unix)]
mod linux;
#[cfg(target_os = "macos")]
mod native_macos;
#[cfg(target_os = "windows")]
mod native_windows;
#[cfg(unix)]
pub use linux::*;
