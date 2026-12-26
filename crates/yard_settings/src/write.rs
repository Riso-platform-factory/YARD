use crate::{Settings, edit::Document, sections};
use gpui::App;
use serde_json::{Map, Value};
use std::{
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
    let defaults = sections::field_defaults(cx, key).cloned();
    let result = update_field::<T>(cx, field, |content| {
        change_content_with_policy::<T>(
            content,
            field,
            value.clone(),
            policy.as_ref(),
            defaults.as_ref(),
        )
        .map_err(|error| match error {
            ChangeError::NotObject => NonObjectSection,
            ChangeError::Decode(_) => InvalidValue,
            ChangeError::Invalid(reason) => Invalid(reason),
        })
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
    update_field_impl::<T>(cx, Some(field), change)
}

/// Section operations authorize their actual targets inside the fresh-snapshot closure.
pub(crate) fn update_section<T: Settings + serde::Serialize>(
    cx: &mut App,
    change: impl FnMut(Content) -> Result<Option<Content>, WriteRefusal>,
) -> Result<FieldUpdate, UpdateError> {
    update_field_impl::<T>(cx, None, change)
}

fn update_field_impl<T: Settings + serde::Serialize>(
    cx: &mut App,
    field: Option<&str>,
    mut change: impl FnMut(Content) -> Result<Option<Content>, WriteRefusal>,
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
        let (document, content) = match &before {
            Some(bytes) => {
                let (document, content) = Document::parse(bytes).map_err(|_| UnreadableFile)?;
                (Some(document), content)
            }
            None => (None, Map::new()),
        };
        if let Some(content) = change(content)? {
            let bytes = match document {
                Some(document) => document.apply(T::KEY, field, &content),
                None => format_content(&content),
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
    change_content_with_policy::<T>(content, field, value, None, None)
}

fn change_content_with_policy<T: Settings>(
    mut content: Content,
    field: &str,
    value: Value,
    policy: Option<&Map<String, Value>>,
    defaults: Option<&Value>,
) -> Result<Option<Content>, ChangeError> {
    let section = content
        .entry(T::KEY)
        .or_insert_with(|| Value::Object(Map::new()));
    let object = section.as_object_mut().ok_or(ChangeError::NotObject)?;
    let unchanged = object.get(field) == Some(&value);
    object.insert(field.to_owned(), value);
    let decoded = sections::decode_with_policy::<T>(object, policy, defaults);
    if decoded.skipped().any(|key| key == field) {
        return Err(ChangeError::Decode(()));
    }
    decoded
        .value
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
