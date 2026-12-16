use super::ConfigError;
use std::{collections::BTreeSet, path::Path};

/// One document type the product declares to the operating system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileType {
    pub name: String,
    pub extensions: Vec<String>,
    pub mime_type: String,
    pub role: FileRole,
    pub rank: FileRank,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FileRole {
    #[default]
    Editor,
    Viewer,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FileRank {
    Owner,
    #[default]
    Default,
    Alternate,
}

pub(super) fn read(path: &Path, value: Option<&toml::Value>) -> Result<Vec<FileType>, ConfigError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let file = path.display();
    let entries = value.as_array().ok_or_else(|| {
        ConfigError::new(
            "file_types",
            format!("product config {file}: `file_types` must be an array of tables"),
        )
    })?;
    let mut extensions = BTreeSet::new();
    let mut mime_types = BTreeSet::new();
    entries
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let entry = format!("file_types[{index}]");
            let table = value.as_table().ok_or_else(|| {
                ConfigError::new("file_types", format!("product config {file}: `{entry}` must be a table"))
            })?;
            let error = |key: &str, reason: &str| {
                ConfigError::new("file_types", format!("product config {file}: `{entry}.{key}` {reason}"))
            };
            if let Some(key) = table
                .keys()
                .filter(|key| !matches!(key.as_str(), "name" | "extensions" | "mime_type" | "role" | "rank"))
                .min()
            {
                return Err(error(key, "is an unknown key"));
            }
            let string = |key: &str| {
                table
                    .get(key)
                    .and_then(toml::Value::as_str)
                    .ok_or_else(|| error(key, "must be a string"))
            };
            let name = string("name")?;
            if name.trim().is_empty()
                || name.chars().any(|c| c.is_control() || matches!(c, '{' | '}' | '\u{2028}' | '\u{2029}'))
            {
                return Err(error("name", "must be non-empty and single-line, without braces or control characters"));
            }
            let values = table
                .get("extensions")
                .and_then(toml::Value::as_array)
                .filter(|values| !values.is_empty())
                .ok_or_else(|| error("extensions", "must be a non-empty array of strings"))?;
            let mut entry_extensions = Vec::with_capacity(values.len());
            for value in values {
                let extension = value
                    .as_str()
                    .filter(|value| valid_token(value, b"+-"))
                    .ok_or_else(|| error("extensions", "must contain lowercase ASCII extensions starting with a letter or digit, using only letters, digits, '+' and '-'"))?;
                if !extensions.insert(extension) {
                    return Err(error("extensions", &format!("duplicates {extension:?}")));
                }
                entry_extensions.push(extension.to_owned());
            }
            let mime_type = string("mime_type")?;
            if !mime_type.split_once('/').is_some_and(|(kind, subtype)| {
                kind != "x-scheme-handler"
                    && valid_token(kind, b"!#$&^_.+-")
                    && valid_token(subtype, b"!#$&^_.+-")
            }) {
                return Err(error("mime_type", "must be a lowercase MIME type without parameters or the x-scheme-handler prefix"));
            }
            if !mime_types.insert(mime_type) {
                return Err(error("mime_type", &format!("duplicates {mime_type:?}")));
            }
            let role = match table.get("role") {
                None => FileRole::default(),
                Some(value) => match value.as_str() {
                    Some("editor") => FileRole::Editor,
                    Some("viewer") => FileRole::Viewer,
                    _ => return Err(error("role", "must be 'editor' or 'viewer'")),
                },
            };
            let rank = match table.get("rank") {
                None => FileRank::default(),
                Some(value) => match value.as_str() {
                    Some("owner") => FileRank::Owner,
                    Some("default") => FileRank::Default,
                    Some("alternate") => FileRank::Alternate,
                    _ => return Err(error("rank", "must be 'owner', 'default' or 'alternate'")),
                },
            };
            Ok(FileType {
                name: name.to_owned(),
                extensions: entry_extensions,
                mime_type: mime_type.to_owned(),
                role,
                rank,
            })
        })
        .collect()
}

fn valid_token(value: &str, punctuation: &[u8]) -> bool {
    let alphanumeric = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    let mut bytes = value.bytes();
    bytes.next().is_some_and(alphanumeric)
        && bytes.all(|byte| alphanumeric(byte) || punctuation.contains(&byte))
}
