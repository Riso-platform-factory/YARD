//! Reads and checks the product config, `product.toml`, into a
//! [`BuildConfig`].

use std::path::{Path, PathBuf};

mod file_types;
pub use file_types::{FileRank, FileRole, FileType};
mod permissions;
pub use permissions::{MacosPermissions, MacosResource};
mod release;
pub use release::*;

/// A product configuration diagnostic with a stable schema field.
#[derive(Debug, Clone)]
pub struct ConfigError {
    field: &'static str,
    message: String,
}
impl ConfigError {
    pub fn new(field: &'static str, message: impl Into<String>) -> Self {
        Self {
            field,
            message: message.into(),
        }
    }
    pub fn field(&self) -> &'static str {
        self.field
    }
}
impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.message.fmt(f)
    }
}
impl std::error::Error for ConfigError {}
impl std::ops::Deref for ConfigError {
    type Target = str;
    fn deref(&self) -> &str {
        &self.message
    }
}
impl From<ConfigError> for String {
    fn from(error: ConfigError) -> Self {
        error.message
    }
}

/// The product config's values, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildConfig {
    pub name: String,
    pub version: String,
    /// The reverse-domain identifier, as macOS asks of a bundle identifier.
    pub identifier: String,
    pub url_scheme: String,
    /// The document types registered by the bundle.
    pub file_types: Vec<FileType>,
    /// The icon's absolute, canonical path.
    pub icon: PathBuf,
    /// The address of the newest release's file, `None` when the config
    /// names none.
    pub update_url: Option<String>,
    /// How the macOS package is signed and wrapped: `[release.macos]`.
    pub macos: MacosRelease,
    /// How the Windows package is signed: `[release.windows]`.
    pub windows: WindowsRelease,
    /// Desktop metadata: `[release.linux]`.
    pub linux: LinuxRelease,
    /// Privacy descriptions and Hardened Runtime resources: `[permissions.macos]`.
    pub permissions: MacosPermissions,
}

/// The keys a product config may hold. Any other key is refused; with
/// several, the first in sorted order is named, so the message does not
/// depend on how the table orders its keys.
const KEYS: &[&str] = &[
    "name",
    "version",
    "identifier",
    "url_scheme",
    "file_types",
    "icon",
    "update_url",
    "release",
    "permissions",
];

/// Reads the product config at `path`, inside the group
/// `build-config-read{file}`. An error names the file and, when one value
/// or key is at fault, that key in backticks. A refusal is logged at `info`,
/// because a config that breaks a rule is expected.
pub fn read(path: &Path) -> Result<BuildConfig, ConfigError> {
    let _group = tracing::info_span!("build-config-read", file = %path.display()).entered();
    check(path).inspect_err(|reason| {
        let field = reason.field();
        tracing::info!(
            "refused: invalid product config field `{}`",
            field.escape_debug()
        );
    })
}

fn check(path: &Path) -> Result<BuildConfig, ConfigError> {
    let file = path.display();
    let text = std::fs::read_to_string(path).map_err(|error| {
        ConfigError::new(
            "config",
            format!("could not read product config {file}: {error}"),
        )
    })?;
    let config: toml::Table = toml::from_str(&text).map_err(|error: toml::de::Error| {
        let offset = error.span().map_or(0, |span| span.start).min(text.len());
        let prefix = &text.as_bytes()[..offset];
        let line = prefix.iter().filter(|&&byte| byte == b'\n').count() + 1;
        let column = prefix
            .iter()
            .rposition(|&byte| byte == b'\n')
            .map_or(offset + 1, |at| offset - at);
        ConfigError::new(
            "config",
            format!("invalid product config {file}: TOML syntax at line {line}, column {column}"),
        )
    })?;
    if let Some(key) = config
        .keys()
        .filter(|key| !KEYS.contains(&key.as_str()))
        .min()
    {
        return Err(ConfigError::new(
            "config",
            format!("product config {file}: unknown key `{key}`"),
        ));
    }
    let string = |key: &'static str| -> Result<String, ConfigError> {
        let value = config
            .get(key)
            .and_then(toml::Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                ConfigError::new(
                    key,
                    format!("product config {file}: `{key}` must be a non-empty string"),
                )
            })?;
        if value.contains(['\r', '\n']) {
            return Err(ConfigError::new(
                key,
                format!("product config {file}: `{key}` must not contain line breaks"),
            ));
        }
        Ok(value.to_owned())
    };
    let name = string("name")?;
    if yard_product::file_name(&name).is_empty() {
        return Err(ConfigError::new(
            "name",
            format!(
                "product config {file}: `name` {name:?} gives no file name for Linux: it must hold \
             at least one ASCII letter or digit"
            ),
        ));
    }
    tracing::debug!(name, "name");
    let version = string("version")?;
    tracing::debug!(version, "version");
    let identifier = string("identifier")?;
    if !yard_product::is_identifier(&identifier) {
        return Err(ConfigError::new(
            "identifier",
            format!(
                "product config {file}: `identifier` {identifier:?} must be at least two labels \
             separated by dots, each of ASCII letters, digits, and `-`, not starting or ending \
             with `-`"
            ),
        ));
    }
    tracing::debug!(identifier, "identifier");
    let url_scheme = string("url_scheme")?;
    let mut characters = url_scheme.chars();
    if !characters.next().is_some_and(|c| c.is_ascii_lowercase())
        || !characters
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '+' | '-' | '.'))
    {
        return Err(ConfigError::new(
            "url_scheme",
            format!(
                "product config {file}: `url_scheme` {url_scheme:?} is invalid. It must \
             begin with a lowercase ASCII letter and contain only lowercase ASCII letters, \
             digits, '+', '-', or '.'"
            ),
        ));
    }
    tracing::debug!(url_scheme, "url scheme");
    let file_types = file_types::read(path, config.get("file_types"))?;
    if !file_types.is_empty() {
        tracing::debug!(count = file_types.len(), "file types");
    }
    let icon = string("icon")?;
    if Path::new(&icon).is_absolute() {
        return Err(ConfigError::new(
            "icon",
            format!("product config {file}: `icon` {icon:?} must be relative to the config file"),
        ));
    }
    let icon = path.parent().unwrap_or(Path::new("")).join(&icon);
    let bytes = std::fs::read(&icon).map_err(|error| {
        ConfigError::new(
            "icon",
            format!(
                "product config {file}: `icon` {} is missing or unreadable: {error}",
                icon.display()
            ),
        )
    })?;
    let icon = icon.canonicalize().map_err(|error| {
        ConfigError::new(
            "icon",
            format!(
                "product config {file}: `icon` {} is missing or unreadable: {error}",
                icon.display()
            ),
        )
    })?;
    let (width, height) = png_size(&bytes).ok_or_else(|| {
        ConfigError::new(
            "icon",
            format!(
                "product config {file}: `icon` {} is not a valid PNG",
                icon.display()
            ),
        )
    })?;
    if width != height || width < 512 {
        return Err(ConfigError::new(
            "icon",
            format!(
                "product config {file}: `icon` {} is {width} × {height}; it must be square and at \
             least 512 × 512",
                icon.display()
            ),
        ));
    }
    tracing::debug!(width, height, "icon");
    let update_url = match config.get("update_url") {
        None => None,
        Some(_) => {
            let update_url = string("update_url")?;
            if let Err(reason) = check_update_url(&update_url) {
                return Err(ConfigError::new(
                    "update_url",
                    format!("product config {file}: `update_url` {update_url:?} {reason}"),
                ));
            }
            if let Err(error) = semver::Version::parse(&version) {
                return Err(ConfigError::new(
                    "version",
                    format!(
                        "product config {file}: `version` {version:?} must be a semantic version \
                     when `update_url` is set: {error}"
                    ),
                ));
            }
            Some(update_url)
        }
    };
    tracing::debug!(present = update_url.is_some(), "update url");
    let (macos, windows, linux) = release::read(path, config.get("release"))?;
    if config
        .get("release")
        .and_then(|release| release.get("linux"))
        .is_some()
    {
        tracing::debug!(
            categories = linux.categories.len(),
            comment = linux.comment.is_some(),
            metainfo = linux.metainfo.is_some(),
            "linux metadata"
        );
    }
    let permissions = permissions::read(
        path,
        config.get("permissions"),
        macos.entitlements.is_some(),
    )?;
    if config.contains_key("permissions") {
        tracing::debug!(
            descriptions = permissions.usage_descriptions.len(),
            localizations = permissions.localizations.len(),
            resources = permissions.resource_access.len(),
            "permissions"
        );
    }
    tracing::debug!(
        dmg = macos.dmg,
        macos_signed = macos.signing.is_some(),
        windows_signed = windows.signing.is_some(),
        windows_msix = windows.msix.is_some(),
        "release"
    );
    Ok(BuildConfig {
        name,
        version,
        identifier,
        url_scheme,
        file_types,
        icon,
        update_url,
        macos,
        windows,
        linux,
        permissions,
    })
}

/// Accepts an `https://` URL, or an `http://` one only to `127.0.0.1` or
/// `localhost`, for checks on this machine.
fn check_update_url(url: &str) -> Result<(), &'static str> {
    let (scheme, host) = split_url(url)?;
    match scheme {
        "https" => Ok(()),
        "http" if matches!(host, "127.0.0.1" | "localhost") => Ok(()),
        "http" => Err("must use https://; http:// is allowed only to 127.0.0.1 or localhost"),
        _ => Err("must be an https:// URL"),
    }
}

/// The scheme and the host of a URL whose host is ASCII letters, digits,
/// `.`, and `-`, with an optional port from 1 to 65535.
fn split_url(url: &str) -> Result<(&str, &str), &'static str> {
    const UNREADABLE: &str = "is not a readable URL";
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(UNREADABLE);
    }
    let (scheme, rest) = url.split_once("://").ok_or(UNREADABLE)?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    if host.is_empty()
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
        || port.is_some_and(|port| {
            !port.chars().all(|c| c.is_ascii_digit())
                || !port.parse::<u16>().is_ok_and(|port| port >= 1)
        })
    {
        return Err(UNREADABLE);
    }
    Ok((scheme, host))
}

/// The width and height of a PNG, or `None` when `bytes` are not one: the
/// signature, a first chunk `IHDR` of 13 bytes whose CRC matches and whose
/// sizes are within PNG's range, and chunks that run whole up to `IEND`.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
    const MAX: u32 = (1 << 31) - 1;
    let number = |at: usize| -> Option<u32> {
        Some(u32::from_be_bytes(
            bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
        ))
    };
    if bytes.get(..8)? != SIGNATURE || number(8)? != 13 || bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    if crc32(bytes.get(12..29)?) != number(29)? {
        return None;
    }
    let (width, height) = (number(16)?, number(20)?);
    if !(1..=MAX).contains(&width) || !(1..=MAX).contains(&height) {
        return None;
    }
    let mut at = 8;
    loop {
        let length = usize::try_from(number(at)?).ok()?;
        let kind = bytes.get(at + 4..at + 8)?;
        let end = at.checked_add(12)?.checked_add(length)?;
        if end > bytes.len() {
            return None;
        }
        if kind == b"IEND" {
            return Some((width, height));
        }
        at = end;
    }
}

/// The CRC-32 that PNG chunks carry (ISO-HDLC, polynomial `0xEDB88320`).
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

pub(crate) fn schema_field(field: &str) -> &'static str {
    const FIELDS: &[&str] = &[
        "name",
        "version",
        "identifier",
        "url_scheme",
        "icon",
        "update_url",
        "file_types",
        "release",
        "release.linux",
        "release.linux.comment",
        "release.linux.categories",
        "release.linux.metainfo",
        "release.linux.network",
        "release.linux.license",
        "release.linux.license_file",
        "release.linux.description",
        "release.linux.maintainer",
        "release.macos",
        "release.macos.dmg",
        "release.macos.universal",
        "release.macos.entitlements",
        "release.macos.signing",
        "release.macos.signing.identity",
        "release.macos.signing.notarize",
        "release.windows",
        "release.windows.signing",
        "release.windows.signing.timestamp_url",
        "release.windows.msix",
        "release.windows.msix.identity_name",
        "release.windows.msix.publisher",
        "release.windows.msix.publisher_display_name",
        "release.windows.msix.version",
        "permissions",
        "permissions.macos",
        "permissions.macos.development_region",
        "permissions.macos.usage_descriptions",
        "permissions.macos.localizations",
        "permissions.macos.resource_access",
        "permissions.macos.usage_descriptions.NSCameraUsageDescription",
        "permissions.macos.usage_descriptions.NSMicrophoneUsageDescription",
        "permissions.macos.usage_descriptions.NSLocationUsageDescription",
        "permissions.macos.usage_descriptions.NSContactsUsageDescription",
        "permissions.macos.usage_descriptions.NSCalendarsFullAccessUsageDescription",
        "permissions.macos.usage_descriptions.NSCalendarsWriteOnlyAccessUsageDescription",
        "permissions.macos.usage_descriptions.NSCalendarsUsageDescription",
        "permissions.macos.usage_descriptions.NSPhotoLibraryUsageDescription",
        "permissions.macos.usage_descriptions.NSPhotoLibraryAddUsageDescription",
        "permissions.macos.usage_descriptions.NSBluetoothAlwaysUsageDescription",
        "permissions.macos.usage_descriptions.NSLocalNetworkUsageDescription",
        "permissions.macos.usage_descriptions.NSScreenCaptureUsageDescription",
        "permissions.macos.usage_descriptions.NSAudioCaptureUsageDescription",
        "permissions.macos.usage_descriptions.NSAppleEventsUsageDescription",
        "permissions.macos.usage_descriptions.NSSpeechRecognitionUsageDescription",
        "permissions.macos.usage_descriptions.NSMotionUsageDescription",
    ];
    FIELDS
        .iter()
        .copied()
        .filter(|known| {
            field == *known
                || field
                    .strip_prefix(known)
                    .is_some_and(|tail| tail.starts_with(['.', '[']))
        })
        .max_by_key(|known| known.len())
        .unwrap_or("config")
}
