use crate::{Settings, sections};
use gpui::App;
use serde_json::{Map, Value};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteOutcome {
    Written,
    Unchanged,
    Refused(WriteRefusal),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WriteRefusal {
    Managed,
    UnknownSection,
    UnknownField,
    TypeMismatch,
    NonObjectSection,
    InvalidValue,
    Invalid(&'static str),
    UnreadableFile,
    WriteFailed,
    ConcurrentChange,
}

/// Sets `field` of the section `T` to `value` in the settings file.
pub fn write<T: Settings + serde::Serialize>(cx: &mut App, field: &str, value: Value) {
    write_outcome::<T>(cx, field, value);
}

pub(crate) fn write_outcome<T: Settings + serde::Serialize>(
    cx: &mut App,
    field: &str,
    value: Value,
) -> WriteOutcome {
    use WriteRefusal::*;
    let key = T::KEY;
    let _group = tracing::info_span!("settings-write", section = key, field).entered();
    let policy = sections::policy_fields(cx, key);
    let result = update_field::<T>(cx, field, |content| {
        change_content_with_policy::<T>(content, field, value.clone(), policy.as_ref()).map_err(
            |error| match error {
                ChangeError::NotObject => NonObjectSection,
                ChangeError::Decode(_) => InvalidValue,
                ChangeError::Invalid(reason) => Invalid(reason),
            },
        )
    });
    match result {
        Ok(FieldUpdate {
            path,
            content,
            written: true,
        }) => {
            tracing::debug!(path = %path.display(), "written");
            publish(cx, &path, content);
            WriteOutcome::Written
        }
        Ok(FieldUpdate {
            path,
            content,
            written: false,
        }) => {
            tracing::debug!("unchanged");
            publish_if_changed(cx, &path, content);
            WriteOutcome::Unchanged
        }
        Err(UpdateError::BrokenLink) => broken_link_refusal(),
        Err(UpdateError::Refused(reason)) => {
            match reason {
                UnknownSection => log::error!("section {key} is not registered"),
                UnknownField => log::error!("section {key} has no field {field}"),
                NonObjectSection => {
                    log::warn!(
                        "the settings file is not written: section {key} is not a JSON object"
                    );
                }
                TypeMismatch | Managed | Invalid(_) => tracing::info!(?reason, "refused"),
                InvalidValue => {
                    log::error!("section {key} cannot take {field}: value does not fit the field")
                }
                UnreadableFile => {
                    log::warn!("the settings file is not written: settings.json could not be read")
                }
                WriteFailed => log::error!("the settings file cannot be written: write failed"),
                ConcurrentChange => {
                    log::warn!("the settings file is not written: it kept changing")
                }
            }
            WriteOutcome::Refused(reason)
        }
    }
}

pub(crate) fn publish(cx: &mut App, path: &Path, content: Map<String, Value>) {
    let _reload = tracing::info_span!("settings-reload", path = %path.display()).entered();
    sections::apply_content(cx, content);
}

type Content = Map<String, Value>;

// Keep a broken link distinct until the caller has logged the refusal.
// Other write failures are errors for a typed write.
pub(crate) enum UpdateError {
    BrokenLink,
    Refused(WriteRefusal),
}

impl From<WriteRefusal> for UpdateError {
    fn from(reason: WriteRefusal) -> Self {
        Self::Refused(reason)
    }
}

pub(crate) fn broken_link_refusal() -> WriteOutcome {
    log::warn!("the settings file is not written: its symbolic link could not be resolved");
    WriteOutcome::Refused(WriteRefusal::WriteFailed)
}

fn write_target(path: &Path) -> Result<PathBuf, UpdateError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_symlink() => {
            fs::canonicalize(path).map_err(|_| UpdateError::BrokenLink)
        }
        Ok(_) => Ok(path.to_owned()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(path.to_owned()),
        Err(_) => Err(WriteRefusal::UnreadableFile.into()),
    }
}

pub(crate) struct FieldUpdate {
    pub path: PathBuf,
    pub content: Content,
    pub written: bool,
}

pub(crate) fn publish_if_changed(cx: &mut App, path: &Path, content: Content) {
    if !sections::content_matches(cx, &content) {
        publish(cx, path, content);
    }
}

pub(crate) fn update_field<T: Settings + serde::Serialize>(
    cx: &mut App,
    field: &str,
    change: impl FnMut(Content) -> Result<Option<Content>, WriteRefusal>,
) -> Result<FieldUpdate, UpdateError> {
    update_field_impl::<T>(cx, Some(field), change, false)
}

/// Section operations authorize their actual targets inside the fresh-snapshot closure.
pub(crate) fn update_section_preserving<T: Settings + serde::Serialize>(
    cx: &mut App,
    change: impl FnMut(Content) -> Result<Option<Content>, WriteRefusal>,
) -> Result<FieldUpdate, UpdateError> {
    update_field_impl::<T>(cx, None, change, true)
}
fn update_field_impl<T: Settings + serde::Serialize>(
    cx: &mut App,
    field: Option<&str>,
    mut change: impl FnMut(Content) -> Result<Option<Content>, WriteRefusal>,
    preserve: bool,
) -> Result<FieldUpdate, UpdateError> {
    use WriteRefusal::*;
    if !sections::is_registered(cx, T::KEY) {
        return Err(UnknownSection.into());
    }
    if !sections::is_registered_type::<T>(cx) {
        return Err(TypeMismatch.into());
    }
    if let Some(field) = field {
        if sections::is_managed(cx, T::KEY, field) {
            return Err(Managed.into());
        }
        let defaults = serde_json::to_value(T::default()).map_err(|_| InvalidValue)?;
        if !crate::schema::described_field(cx, T::KEY, field)
            && !defaults
                .as_object()
                .is_some_and(|defaults| defaults.contains_key(field))
        {
            return Err(UnknownField.into());
        }
    }
    let path = sections::file_path(cx).ok_or(UnreadableFile)?;
    // Keep the configured path for publication and watching. A retargeted
    // link also invalidates the snapshot, even if both files have equal bytes.
    for _ in 0..=3 {
        let target = write_target(&path)?;
        let before = read_bytes(&target)?;
        let content = parse_snapshot(before.as_deref())?;
        if let Some(bytes) = before.as_deref() {
            check_unique_members(bytes, Some(T::KEY)).map_err(|_| UnreadableFile)?;
        }
        let changed = change(content)?;
        if let Some(content) = changed {
            let bytes = if preserve {
                preserve_section(before.as_deref(), &content, T::KEY)
            } else {
                format_content(&content)
            }
            .map_err(|_| WriteFailed)?;
            // The preserved bytes must represent exactly the state we publish.
            if parse_snapshot(Some(&bytes))? != content {
                return Err(WriteFailed.into());
            }
            let mut checked = Ok(false);
            let written = yard_paths::write_atomic_if_keeping_mode(&target, &bytes, || {
                checked = snapshot_matches(&path, &target, &before);
                Ok(matches!(checked, Ok(true)))
            })
            .map_err(|_| WriteFailed)?;
            checked?;
            if written {
                sections::record_written_bytes(cx, bytes);
                return Ok(FieldUpdate {
                    path,
                    content,
                    written: true,
                });
            }
        } else if snapshot_matches(&path, &target, &before)? {
            return Ok(FieldUpdate {
                path,
                content: parse_snapshot(before.as_deref())?,
                written: false,
            });
        }
    }
    Err(ConcurrentChange.into())
}

fn snapshot_matches(
    path: &Path,
    target: &Path,
    before: &Option<Vec<u8>>,
) -> Result<bool, UpdateError> {
    Ok(write_target(path)? == target && read_bytes(target)? == *before)
}

fn parse_snapshot(bytes: Option<&[u8]>) -> Result<Content, WriteRefusal> {
    Ok(bytes
        .map(sections::parse_content)
        .transpose()
        .map_err(|_| WriteRefusal::UnreadableFile)?
        .unwrap_or_default())
}

// The snapshot has already been parsed, but Value discards duplicate members.
// Inspect the original root and target section before either writing or repairing.
fn check_unique_members(bytes: &[u8], section: Option<&str>) -> Result<(), ()> {
    let skip = |mut at: usize| {
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        at
    };
    let mut at = skip(0);
    if bytes.get(at) != Some(&b'{') {
        return Ok(());
    }
    at += 1;
    let mut names = HashSet::new();
    loop {
        at = skip(at);
        if bytes.get(at) == Some(&b'}') {
            return Ok(());
        }
        let mut key = serde_json::Deserializer::from_slice(&bytes[at..]).into_iter::<String>();
        let name = key.next().ok_or(())?.map_err(|_| ())?;
        if !names.insert(name.clone()) {
            return Err(());
        }
        at = skip(at + key.byte_offset()) + 1;
        at = skip(at);
        let start = at;
        let mut value =
            serde_json::Deserializer::from_slice(&bytes[at..]).into_iter::<serde::de::IgnoredAny>();
        value.next().ok_or(())?.map_err(|_| ())?;
        at += value.byte_offset();
        if section == Some(name.as_str()) {
            check_unique_members(&bytes[start..at], None)?;
        }
        at = skip(at);
        if bytes.get(at) != Some(&b',') {
            return Ok(());
        }
        at += 1;
    }
}

fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>, WriteRefusal> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(WriteRefusal::UnreadableFile),
    }
}

#[derive(Debug)]
enum ChangeError {
    NotObject,
    Decode(()),
    Invalid(&'static str),
}

#[cfg(test)]
fn change_content<T: Settings>(
    content: Content,
    field: &str,
    value: Value,
) -> Result<Option<Content>, ChangeError> {
    change_content_with_policy::<T>(content, field, value, None)
}

fn change_content_with_policy<T: Settings>(
    mut content: Content,
    field: &str,
    value: Value,
    policy: Option<&Map<String, Value>>,
) -> Result<Option<Content>, ChangeError> {
    let section = content
        .entry(T::KEY)
        .or_insert_with(|| Value::Object(Map::new()));
    let object = section.as_object_mut().ok_or(ChangeError::NotObject)?;
    let unchanged = object.get(field) == Some(&value);
    object.insert(field.to_owned(), value);
    sections::decode_with_policy::<T>(section, policy)
        .map_err(ChangeError::Decode)?
        .validate()
        .map_err(ChangeError::Invalid)?;
    Ok((!unchanged).then_some(content))
}

fn format_content(content: &Content) -> Result<Vec<u8>, serde_json::Error> {
    let mut bytes = serde_json::to_vec_pretty(content)?;
    bytes.push(b'\n');
    Ok(bytes)
}

#[cfg(test)]
mod tests;

// Keep every unrelated top-level member byte for byte during a repair.
fn preserve_section(
    before: Option<&[u8]>,
    content: &Content,
    section: &str,
) -> Result<Vec<u8>, serde_json::Error> {
    let Some(bytes) = before else {
        return format_content(content);
    };
    let skip = |mut at: usize| {
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        at
    };
    let mut at = skip(0) + 1;
    let mut previous_comma = None;
    loop {
        at = skip(at);
        if at >= bytes.len() || bytes[at] == b'}' {
            break;
        }
        let start = at;
        let mut key = serde_json::Deserializer::from_slice(&bytes[at..]).into_iter::<String>();
        let name = key.next().transpose()?.unwrap_or_default();
        at = skip(at + key.byte_offset()) + 1;
        at = skip(at);
        let value_start = at;
        let mut value = serde_json::Deserializer::from_slice(&bytes[at..]).into_iter::<Value>();
        value.next().transpose()?;
        let end = at + value.byte_offset();
        at = skip(end);
        if name == section {
            let (range, replacement) = if let Some(value) = content.get(section) {
                (value_start..end, serde_json::to_vec(value)?)
            } else if bytes.get(at) == Some(&b',') {
                (start..at + 1, Vec::new())
            } else {
                (previous_comma.unwrap_or(start)..end, Vec::new())
            };
            let mut result = bytes.to_vec();
            result.splice(range, replacement);
            return Ok(result);
        }
        if bytes.get(at) != Some(&b',') {
            break;
        }
        previous_comma = Some(at);
        at += 1;
    }
    format_content(content)
}

impl std::fmt::Debug for WriteRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Managed => "Managed",
            Self::UnknownSection => "UnknownSection",
            Self::UnknownField => "UnknownField",
            Self::TypeMismatch => "TypeMismatch",
            Self::NonObjectSection => "NonObjectSection",
            Self::InvalidValue => "InvalidValue",
            Self::Invalid(_) => "Invalid",
            Self::UnreadableFile => "UnreadableFile",
            Self::WriteFailed => "WriteFailed",
            Self::ConcurrentChange => "ConcurrentChange",
        })
    }
}
