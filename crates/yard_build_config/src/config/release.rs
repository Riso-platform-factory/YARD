//! The `[release]` tables: how each system's package is signed and wrapped.

use super::{ConfigError, schema_field};
use std::path::{Path, PathBuf};

mod linux;

/// Desktop metadata supplied by the application in `[release.linux]`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LinuxRelease {
    /// Grants network access to the Flatpak sandbox when requested.
    pub network: bool,
    pub license: Option<String>,
    /// The product licence's absolute, canonical path.
    pub license_file: Option<PathBuf>,
    pub description: Option<String>,
    pub maintainer: Option<String>,
    pub comment: Option<String>,
    pub categories: Vec<String>,
    /// The template's absolute, canonical path.
    pub metainfo: Option<PathBuf>,
}

/// `[release.macos]`. Absent, the app is signed ad hoc and has no disk
/// image.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MacosRelease {
    /// Whether a disk image is made beside the zip.
    pub dmg: bool,
    /// Whether the executable contains both Apple silicon and Intel slices.
    pub universal: bool,
    /// The entitlements file's absolute, canonical path, `None` when the
    /// config names none.
    pub entitlements: Option<PathBuf>,
    /// `[release.macos.signing]`, `None` for an ad hoc signature.
    pub signing: Option<MacosSigning>,
}

/// `[release.macos.signing]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacosSigning {
    /// The signing identity's name, as the keychain knows it.
    pub identity: String,
    /// Whether the app, and its disk image, are notarized and stapled.
    pub notarize: bool,
}

/// `[release.windows]`. Absent, nothing is signed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WindowsRelease {
    /// Optional MSIX package identity.
    pub msix: Option<MsixConfig>,
    /// `[release.windows.signing]`, `None` when nothing is signed.
    pub signing: Option<WindowsSigning>,
}

/// `[release.windows.signing]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsSigning {
    /// The RFC 3161 timestamp server.
    pub timestamp_url: String,
}

/// The timestamp server when `[release.windows.signing]` names none.
pub const DEFAULT_TIMESTAMP_URL: &str = "http://timestamp.digicert.com";

/// One table of the config, with its dotted name for errors.
struct Table<'a> {
    file: &'a Path,
    name: String,
    table: &'a toml::Table,
}

impl<'a> Table<'a> {
    /// The table `value`, named `name`, holding no key but `keys`.
    fn new(
        file: &'a Path,
        name: String,
        value: &'a toml::Value,
        keys: &[&str],
    ) -> Result<Self, ConfigError> {
        let table = value.as_table().ok_or_else(|| {
            ConfigError::new(
                schema_field(&name),
                format!(
                    "product config {}: `{name}` must be a table",
                    file.display()
                ),
            )
        })?;
        if let Some(key) = table
            .keys()
            .filter(|key| !keys.contains(&key.as_str()))
            .min()
        {
            return Err(ConfigError::new(
                schema_field(&name),
                format!(
                    "product config {}: unknown key `{name}.{key}`",
                    file.display()
                ),
            ));
        }
        Ok(Self { file, name, table })
    }

    fn key(&self, key: &str) -> String {
        format!("{}.{key}", self.name)
    }

    fn table(&self, key: &str, keys: &[&str]) -> Result<Option<Table<'a>>, ConfigError> {
        self.table
            .get(key)
            .map(|value| Table::new(self.file, self.key(key), value, keys))
            .transpose()
    }

    fn bool(&self, key: &str, default: bool) -> Result<bool, ConfigError> {
        match self.table.get(key) {
            None => Ok(default),
            Some(value) => value.as_bool().ok_or_else(|| {
                ConfigError::new(
                    schema_field(&self.key(key)),
                    format!(
                        "product config {}: `{}` must be true or false",
                        self.file.display(),
                        self.key(key)
                    ),
                )
            }),
        }
    }

    fn string(&self, key: &str) -> Result<Option<String>, ConfigError> {
        let Some(value) = self.table.get(key) else {
            return Ok(None);
        };
        let value = value
            .as_str()
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                ConfigError::new(
                    schema_field(&self.key(key)),
                    format!(
                        "product config {}: `{}` must be a non-empty string",
                        self.file.display(),
                        self.key(key)
                    ),
                )
            })?;
        if value.contains(['\r', '\n']) {
            return Err(ConfigError::new(
                schema_field(&self.key(key)),
                format!(
                    "product config {}: `{}` must not contain line breaks",
                    self.file.display(),
                    self.key(key)
                ),
            ));
        }
        Ok(Some(value.to_owned()))
    }
}

/// Reads `[release]` of the config at `path`: only the tables `macos`,
/// `windows`, and `linux`, each with only its own keys.
pub(super) fn read(
    path: &Path,
    release: Option<&toml::Value>,
) -> Result<(MacosRelease, WindowsRelease, LinuxRelease), ConfigError> {
    let file = path.display();
    let Some(release) = release else {
        return Ok(Default::default());
    };
    let release = Table::new(
        path,
        "release".into(),
        release,
        &["macos", "windows", "linux"],
    )?;
    let linux = linux::read(release.table(
        "linux",
        &[
            "comment",
            "categories",
            "metainfo",
            "network",
            "license",
            "license_file",
            "description",
            "maintainer",
        ],
    )?)?;

    let mut macos = MacosRelease::default();
    if let Some(table) = release.table("macos", &["dmg", "universal", "entitlements", "signing"])? {
        macos.dmg = table.bool("dmg", false)?;
        macos.universal = table.bool("universal", false)?;
        if let Some(entitlements) = table.string("entitlements")? {
            macos.entitlements = Some(entitlements_path(path, &table, &entitlements)?);
        }
        if let Some(signing) = table.table("signing", &["identity", "notarize"])? {
            let identity = signing.string("identity")?.ok_or_else(|| {
                ConfigError::new(
                    "release.macos.signing.identity",
                    format!(
                        "product config {file}: `{}` must be a non-empty string",
                        signing.key("identity")
                    ),
                )
            })?;
            macos.signing = Some(MacosSigning {
                identity,
                notarize: signing.bool("notarize", true)?,
            });
        }
    }

    let mut windows = WindowsRelease::default();
    if let Some(table) = release.table("windows", &["signing", "msix"])? {
        if let Some(msix) = table.table(
            "msix",
            &[
                "identity_name",
                "publisher",
                "publisher_display_name",
                "version",
            ],
        )? {
            let required = |key| {
                msix.string(key)?.ok_or_else(|| {
                    ConfigError::new(
                        schema_field(&msix.key(key)),
                        format!(
                            "product config {file}: `{}` must be a non-empty string",
                            msix.key(key)
                        ),
                    )
                })
            };
            let config = MsixConfig {
                identity_name: required("identity_name")?,
                publisher: required("publisher")?,
                publisher_display_name: required("publisher_display_name")?,
                version: msix.string("version")?,
            };
            config.validate_config().map_err(|reason| {
                ConfigError::new(reason.field(), format!("product config {file}: {reason}"))
            })?;
            windows.msix = Some(config);
        }
        if let Some(signing) = table.table("signing", &["timestamp_url"])? {
            let timestamp_url = signing
                .string("timestamp_url")?
                .unwrap_or_else(|| DEFAULT_TIMESTAMP_URL.to_owned());
            match super::split_url(&timestamp_url) {
                Ok(("http" | "https", _)) => {}
                Ok(_) => {
                    return Err(ConfigError::new(
                        "release.windows.signing.timestamp_url",
                        format!(
                            "product config {file}: `{}` {timestamp_url:?} must be an http:// or \
                     https:// URL",
                            signing.key("timestamp_url")
                        ),
                    ));
                }
                Err(reason) => {
                    return Err(ConfigError::new(
                        "release.windows.signing.timestamp_url",
                        format!(
                            "product config {file}: `{}` {timestamp_url:?} {reason}",
                            signing.key("timestamp_url")
                        ),
                    ));
                }
            }
            windows.signing = Some(WindowsSigning { timestamp_url });
        }
    }
    Ok((macos, windows, linux))
}

/// The entitlements file, relative to the config, made absolute and
/// canonical as the icon is.
fn entitlements_path(
    path: &Path,
    table: &Table,
    entitlements: &str,
) -> Result<PathBuf, ConfigError> {
    let file = path.display();
    let key = table.key("entitlements");
    if Path::new(entitlements).is_absolute() {
        return Err(ConfigError::new(
            "release.macos.entitlements",
            format!(
                "product config {file}: `{key}` {entitlements:?} must be relative to the config file"
            ),
        ));
    }
    let joined = path.parent().unwrap_or(Path::new("")).join(entitlements);
    joined
        .canonicalize()
        .ok()
        .filter(|canonical| canonical.is_file())
        .ok_or_else(|| {
            ConfigError::new(
                "release.macos.entitlements",
                format!(
                    "product config {file}: `{key}` {} is missing or not a file",
                    joined.display()
                ),
            )
        })
}

/// The identity and display properties of an MSIX package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MsixConfig {
    pub identity_name: String,
    pub publisher: String,
    pub publisher_display_name: String,
    pub version: Option<String>,
}

impl MsixConfig {
    /// Validates values even when constructed directly rather than read from TOML.
    /// Errors name the field, without echoing its value.
    pub fn validate(&self) -> Result<(), String> {
        self.validate_config().map_err(Into::into)
    }

    fn validate_config(&self) -> Result<(), ConfigError> {
        let invalid = |key| {
            ConfigError::new(
                schema_field(&format!("release.windows.msix.{key}")),
                format!("`release.windows.msix.{key}` is invalid"),
            )
        };
        for (key, value) in [
            ("identity_name", &self.identity_name),
            ("publisher", &self.publisher),
            ("publisher_display_name", &self.publisher_display_name),
        ] {
            if !is_xml_text(value) {
                return Err(invalid(key));
            }
        }
        let name = &self.identity_name;
        let first = name.split('.').next().unwrap_or("").to_ascii_uppercase();
        let reserved = matches!(first.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (first.len() == 4
                && (first.starts_with("COM") || first.starts_with("LPT"))
                && matches!(first.as_bytes()[3], b'1'..=b'9'));
        if !(3..=50).contains(&name.len())
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
            || name.ends_with('.')
            || !name.bytes().any(|c| c.is_ascii_alphanumeric())
            || reserved
            || name.to_ascii_lowercase().starts_with("xn--")
        {
            return Err(invalid("identity_name"));
        }
        if !valid_publisher(&self.publisher) {
            return Err(invalid("publisher"));
        }
        if self.publisher_display_name.trim().is_empty()
            || self.publisher_display_name.chars().count() > 256
            || self.publisher_display_name.chars().any(char::is_control)
        {
            return Err(invalid("publisher_display_name"));
        }
        if self
            .version
            .as_deref()
            .is_some_and(|v| !valid_msix_version(v))
        {
            return Err(invalid("version"));
        }
        Ok(())
    }
}

/// Whether a version has four canonical decimal u16 components.
pub fn valid_msix_version(version: &str) -> bool {
    version.split('.').count() == 4
        && version.split('.').all(|part| {
            !part.is_empty()
                && part.bytes().all(|c| c.is_ascii_digit())
                && (part == "0" || !part.starts_with('0'))
                && part.parse::<u16>().is_ok()
        })
}

fn valid_publisher(value: &str) -> bool {
    if value.is_empty() || value.chars().count() > 8192 || value.chars().any(char::is_control) {
        return false;
    }
    let mut quoted = false;
    let mut start = 0;
    let mut parts = Vec::new();
    for (at, c) in value.char_indices() {
        if c == '"' {
            quoted = !quoted;
        }
        if c == ',' && !quoted {
            parts.push(&value[start..at]);
            start = at + 1;
            if !value[start..].starts_with(' ') {
                return false;
            }
            start += 1;
        }
    }
    if quoted {
        return false;
    }
    parts.push(&value[start..]);
    parts.into_iter().all(|part| {
        let Some((key, value)) = part.split_once('=') else {
            return false;
        };
        let oid = key.strip_prefix("OID.").is_some_and(|oid| {
            oid.split('.').count() >= 2
                && oid.split('.').all(|p| {
                    !p.is_empty()
                        && p.bytes().all(|c| c.is_ascii_digit())
                        && (p == "0" || !p.starts_with('0'))
                })
        });
        let known = [
            "CN",
            "L",
            "O",
            "OU",
            "E",
            "C",
            "S",
            "STREET",
            "T",
            "G",
            "I",
            "SN",
            "DC",
            "SERIALNUMBER",
            "Description",
            "PostalCode",
            "POBox",
            "Phone",
            "X21Address",
            "dnQualifier",
        ]
        .contains(&key);
        (known || oid)
            && !value.trim().is_empty()
            && ((value.starts_with('"') && value.ends_with('"') && value.len() >= 2)
                || !value.contains([',', '+', '=', '"', '<', '>', '#', ';']))
    })
}

/// Whether text contains only characters permitted by XML 1.0.
pub fn is_xml_text(value: &str) -> bool {
    value.chars().all(|c| matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}'))
}
