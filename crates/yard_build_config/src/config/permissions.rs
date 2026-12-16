//! Checked privacy metadata for macOS. This module does not write bundle files.

use std::{collections::BTreeMap, path::Path};

/// `[permissions.macos]`, empty when the product declares no permissions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MacosPermissions {
    pub development_region: Option<String>,
    pub usage_descriptions: BTreeMap<String, String>,
    pub localizations: BTreeMap<String, BTreeMap<String, String>>,
    pub resource_access: Vec<MacosResource>,
}

/// A resource enabled by a Hardened Runtime entitlement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacosResource {
    Camera,
    AudioInput,
    Location,
    Contacts,
    Calendars,
    PhotosLibrary,
    AppleEvents,
}

impl MacosResource {
    /// Apple's Hardened Runtime entitlement for this resource.
    pub fn entitlement(self) -> &'static str {
        match self {
            Self::Camera => "com.apple.security.device.camera",
            Self::AudioInput => "com.apple.security.device.audio-input",
            Self::Location => "com.apple.security.personal-information.location",
            Self::Contacts => "com.apple.security.personal-information.addressbook",
            Self::Calendars => "com.apple.security.personal-information.calendars",
            Self::PhotosLibrary => "com.apple.security.personal-information.photos-library",
            Self::AppleEvents => "com.apple.security.automation.apple-events",
        }
    }

    fn descriptions(self) -> &'static [&'static str] {
        match self {
            Self::Camera => &["NSCameraUsageDescription"],
            Self::AudioInput => &["NSMicrophoneUsageDescription"],
            Self::Location => &["NSLocationUsageDescription"],
            Self::Contacts => &["NSContactsUsageDescription"],
            Self::Calendars => &[
                "NSCalendarsFullAccessUsageDescription",
                "NSCalendarsWriteOnlyAccessUsageDescription",
                "NSCalendarsUsageDescription",
            ],
            Self::PhotosLibrary => &[
                "NSPhotoLibraryUsageDescription",
                "NSPhotoLibraryAddUsageDescription",
            ],
            Self::AppleEvents => &["NSAppleEventsUsageDescription"],
        }
    }
}

const USAGE_KEYS: &[&str] = &[
    "NSCameraUsageDescription",
    "NSMicrophoneUsageDescription",
    "NSLocationUsageDescription",
    "NSContactsUsageDescription",
    "NSCalendarsFullAccessUsageDescription",
    "NSCalendarsWriteOnlyAccessUsageDescription",
    "NSCalendarsUsageDescription",
    "NSPhotoLibraryUsageDescription",
    "NSPhotoLibraryAddUsageDescription",
    "NSBluetoothAlwaysUsageDescription",
    "NSLocalNetworkUsageDescription",
    "NSScreenCaptureUsageDescription",
    "NSAudioCaptureUsageDescription",
    "NSAppleEventsUsageDescription",
    "NSSpeechRecognitionUsageDescription",
    "NSMotionUsageDescription",
];

use super::{ConfigError, schema_field};

struct Reader<'a>(&'a Path);

impl Reader<'_> {
    fn error(&self, field: &str, reason: &str) -> ConfigError {
        ConfigError::new(
            schema_field(field),
            format!("product config {}: `{field}` {reason}", self.0.display()),
        )
    }

    fn table<'a>(
        &self,
        field: &str,
        value: &'a toml::Value,
    ) -> Result<&'a toml::Table, ConfigError> {
        value
            .as_table()
            .ok_or_else(|| self.error(field, "must be a table"))
    }

    fn keys(&self, field: &str, table: &toml::Table, allowed: &[&str]) -> Result<(), ConfigError> {
        if let Some(key) = table
            .keys()
            .filter(|key| !allowed.contains(&key.as_str()))
            .min()
        {
            return Err(self.error(&format!("{field}.{key}"), "is an unknown key"));
        }
        Ok(())
    }

    fn descriptions(
        &self,
        field: &str,
        value: &toml::Value,
        base: Option<&BTreeMap<String, String>>,
    ) -> Result<BTreeMap<String, String>, ConfigError> {
        let table = self.table(field, value)?;
        self.keys(field, table, USAGE_KEYS)?;
        table.iter().map(|(key, value)| {
            let field = format!("{field}.{key}");
            if base.is_some_and(|base| !base.contains_key(key)) {
                return Err(self.error(&field, "must be declared in the base usage_descriptions table"));
            }
            let text = value.as_str().filter(|text| !text.trim().is_empty())
                .ok_or_else(|| self.error(&field, "must be a non-empty string"))?;
            if !text.chars().all(|c| matches!(c, '\u{9}' | '\u{A}' | '\u{D}' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')) {
                return Err(self.error(&field, "must contain only XML 1.0 characters"));
            }
            Ok((key.clone(), text.to_owned()))
        }).collect()
    }
}

pub(super) fn read(
    path: &Path,
    value: Option<&toml::Value>,
    custom_entitlements: bool,
) -> Result<MacosPermissions, ConfigError> {
    let mut result = MacosPermissions::default();
    let Some(value) = value else {
        return Ok(result);
    };
    let reader = Reader(path);
    let permissions = reader.table("permissions", value)?;
    reader.keys("permissions", permissions, &["macos"])?;
    let Some(value) = permissions.get("macos") else {
        return Ok(result);
    };
    let table = reader.table("permissions.macos", value)?;
    reader.keys(
        "permissions.macos",
        table,
        &[
            "development_region",
            "usage_descriptions",
            "localizations",
            "resource_access",
        ],
    )?;

    if let Some(value) = table.get("development_region") {
        let language = value
            .as_str()
            .filter(|language| valid_language(language))
            .ok_or_else(|| {
                reader.error(
                    "permissions.macos.development_region",
                    "must be a language id of ASCII letters and digits separated by hyphens",
                )
            })?;
        result.development_region = Some(language.to_owned());
    }
    if let Some(value) = table.get("usage_descriptions") {
        result.usage_descriptions =
            reader.descriptions("permissions.macos.usage_descriptions", value, None)?;
    }
    if let Some(value) = table.get("localizations") {
        let field = "permissions.macos.localizations";
        let languages = reader.table(field, value)?;
        if result.development_region.is_none() {
            return Err(reader.error(field, "requires `permissions.macos.development_region`"));
        }
        for (language, value) in languages {
            if !valid_language(language) {
                return Err(reader.error(
                    field,
                    "must use language ids of ASCII letters and digits separated by hyphens",
                ));
            }
            let descriptions = reader.descriptions(
                &format!("{field}.{language}"),
                value,
                Some(&result.usage_descriptions),
            )?;
            result.localizations.insert(language.clone(), descriptions);
        }
    }
    if let Some(value) = table.get("resource_access") {
        let field = "permissions.macos.resource_access";
        let resources = value
            .as_array()
            .ok_or_else(|| reader.error(field, "must be an array of resource names"))?;
        for value in resources {
            let resource = match value.as_str() {
                Some("camera") => MacosResource::Camera,
                Some("audio_input") => MacosResource::AudioInput,
                Some("location") => MacosResource::Location,
                Some("contacts") => MacosResource::Contacts,
                Some("calendars") => MacosResource::Calendars,
                Some("photos_library") => MacosResource::PhotosLibrary,
                Some("apple_events") => MacosResource::AppleEvents,
                _ => return Err(reader.error(field, "contains an unknown or non-string resource")),
            };
            if result.resource_access.contains(&resource) {
                return Err(reader.error(field, "contains a duplicate resource"));
            }
            if !resource
                .descriptions()
                .iter()
                .any(|key| result.usage_descriptions.contains_key(*key))
            {
                return Err(reader.error(field, "requires a matching usage description"));
            }
            result.resource_access.push(resource);
        }
        if !resources.is_empty() && custom_entitlements {
            return Err(reader.error(
                field,
                "cannot be combined with `release.macos.entitlements`",
            ));
        }
    }
    Ok(result)
}

// No empty components, path separators, punctuation, or non-ASCII characters.
fn valid_language(language: &str) -> bool {
    let mut parts = language.split('-');
    parts
        .next()
        .is_some_and(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphabetic()))
        && parts.all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()))
}
