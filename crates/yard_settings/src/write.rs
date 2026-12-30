use crate::{Settings, edit::Document, sections};
use gpui::{App, Task};
use serde_json::{Map, Value};
use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteOutcome {
    Written,
    Unchanged,
    Refused(WriteRefusal),
}

#[derive(Debug, PartialEq, Eq)]
pub enum FileResetOutcome {
    Reset { backup: String },
    Unchanged,
    Refused(WriteRefusal),
}

/// Backs up a still-invalid file and resets it. The backup name is relative
/// to the configured file's directory, even if that file is a symbolic link.
pub fn reset_file(cx: &mut App) -> Task<FileResetOutcome> {
    let span = tracing::info_span!("settings-repair", kind = "file");
    let Some(path) = sections::file_path(cx) else {
        span.in_scope(|| tracing::info!("no settings file configured"));
        return Task::ready(FileResetOutcome::Refused(WriteRefusal::UnreadableFile));
    };
    sections::enqueue(
        cx,
        span,
        move || reset_file_impl(path),
        |cx, result| match result {
            Ok((update, backup)) => {
                let outcome = match backup {
                    Some(backup) => {
                        tracing::debug!("written");
                        FileResetOutcome::Reset { backup }
                    }
                    None => {
                        tracing::debug!("unchanged");
                        FileResetOutcome::Unchanged
                    }
                };
                publish(cx, update, false);
                outcome
            }
            Err(error) => {
                let reason = match error {
                    UpdateError::BrokenLink => WriteRefusal::WriteFailed,
                    UpdateError::Refused(reason) => reason,
                };
                sections::record_write_failure(cx);
                log::warn!("the settings file could not be reset: {reason:?}");
                FileResetOutcome::Refused(reason)
            }
        },
        FileResetOutcome::Refused,
    )
}

fn reset_file_impl(path: PathBuf) -> Result<(FieldUpdate, Option<String>), UpdateError> {
    let target = write_target(&path)?;
    let before = snapshot(&target)?;
    if let Ok(content) = parse_snapshot(before.0.as_deref()) {
        return Ok((
            FieldUpdate {
                path,
                content,
                written: false,
                bytes: before.0,
            },
            None,
        ));
    }
    let bytes = before.0.as_deref().expect("a missing file parses as empty");
    let backup = backup_file(&path, bytes).map_err(|_| WriteRefusal::WriteFailed)?;
    tracing::debug!("backup written");
    let empty = b"{}".to_vec();
    let replaced = replace_snapshot(&path, &target, &before, &empty);
    if !matches!(replaced, Ok(true)) {
        remove_backup(&path.with_file_name(&backup));
        replaced?;
        return Err(WriteRefusal::ConcurrentChange.into());
    }
    Ok((
        FieldUpdate {
            path,
            content: Map::new(),
            written: true,
            bytes: Some(empty),
        },
        Some(backup.to_string_lossy().into_owned()),
    ))
}

#[allow(clippy::disallowed_methods, reason = "background settings write queue")]
fn backup_file(path: &Path, bytes: &[u8]) -> io::Result<OsString> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut name = path
        .file_name()
        .ok_or(io::ErrorKind::InvalidInput)?
        .to_owned();
    name.push(".bak");
    let mut candidate = name.clone();
    let mut next = 2;
    loop {
        let backup = path.with_file_name(&candidate);
        match options.open(&backup) {
            Ok(mut file) => {
                let written = file.write_all(bytes).and_then(|()| file.sync_all());
                drop(file);
                written.inspect_err(|_| remove_backup(&backup))?;
                // The atomic replacement may sync a different directory through a symlink.
                #[cfg(unix)]
                {
                    let parent = backup
                        .parent()
                        .filter(|parent| !parent.as_os_str().is_empty())
                        .unwrap_or(Path::new("."));
                    if let Err(error) = fs::File::open(parent).and_then(|dir| dir.sync_all()) {
                        tracing::debug!(kind = ?error.kind(), "backup folder not synced");
                    }
                }
                return Ok(candidate);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                candidate = name.clone();
                candidate.push(format!(".{next}"));
                next += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

#[allow(clippy::disallowed_methods, reason = "background settings write queue")]
fn remove_backup(path: &Path) {
    if let Err(error) = fs::remove_file(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        log::warn!(
            "could not remove the unused settings backup: {:?}",
            error.kind()
        );
    }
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

/// Queues a change to `field` and resolves after publishing the saved settings.
/// Dropping the task does not cancel the write.
pub fn write<T: Settings + serde::Serialize>(
    cx: &mut App,
    field: &str,
    value: Value,
) -> Task<WriteOutcome> {
    write_edit::<T>(cx, field, Edit::Set(value))
}

type ModifyField = dyn Fn(&mut Value) -> Result<(), WriteRefusal> + Send;

pub(crate) enum Edit {
    Set(Value),
    Modify(Box<ModifyField>),
}

pub(crate) fn write_edit<T: Settings + serde::Serialize>(
    cx: &mut App,
    field: &str,
    edit: Edit,
) -> Task<WriteOutcome> {
    let span = tracing::info_span!("settings-write", section = T::KEY, field);
    let change = edit_field::<T>(cx, edit);
    update::<T>(cx, span, Operation::Write(field.to_owned()), change)
}

/// Queue two dependent writes together. The second starts only if the first
/// succeeds, even during GPUI shutdown when publication can no longer run.
pub fn write_pair<T: Settings + serde::Serialize>(
    cx: &mut App,
    fields: [(&str, Value); 2],
    parent: tracing::Span,
) -> [Task<WriteOutcome>; 2] {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    let refused = Arc::new(AtomicBool::new(false));
    fields.map(|(field, value)| {
        let path = prepare::<T>(cx, Some(field));
        let change = edit_field::<T>(cx, Edit::Set(value));
        let field = field.to_owned();
        let operation = Operation::Write(field.clone());
        let refused = refused.clone();
        sections::enqueue_write(
            cx,
            parent.clone(),
            move || {
                if refused.load(Ordering::Acquire) {
                    return None;
                }
                let span = tracing::info_span!("settings-write", section = T::KEY, field);
                let result = span.in_scope(|| update_field_impl::<T>(path?, Some(&field), change));
                refused.store(result.is_err(), Ordering::Release);
                Some((span, result))
            },
            move |cx, saved| match saved {
                Some((span, result)) => span.in_scope(|| complete(cx, T::KEY, operation, result)),
                None => WriteOutcome::Unchanged,
            },
        )
    })
}

fn edit_field<T: Settings + serde::Serialize>(
    cx: &App,
    edit: Edit,
) -> impl Fn(Content, &str) -> Result<Option<Content>, WriteRefusal> + Send + use<T> {
    use WriteRefusal::*;
    let key = T::KEY;
    let policy = sections::policy_fields(cx, key);
    let defaults = sections::field_defaults(cx, key).cloned();
    move |content, field| {
        let value = match &edit {
            Edit::Set(value) => value.clone(),
            Edit::Modify(modify) => {
                // A structured edit targets the effective root from this attempt,
                // including any earlier queued changes and defaulted fields.
                let fields = match content.get(key) {
                    Some(Value::Object(fields)) => fields,
                    Some(_) => return Err(NonObjectSection),
                    None => &Map::new(),
                };
                let section =
                    sections::decode_with_policy::<T>(fields, policy.as_ref(), defaults.as_ref())
                        .value
                        .map_err(|_| InvalidValue)?;
                let mut root = serde_json::to_value(section)
                    .map_err(|_| InvalidValue)?
                    .get_mut(field)
                    .ok_or(UnknownField)?
                    .take();
                modify(&mut root)?;
                root
            }
        };
        change_content_with_policy::<T>(content, field, value, policy.as_ref(), defaults.as_ref())
            .map_err(|error| match error {
                ChangeError::NotObject => NonObjectSection,
                ChangeError::Decode(_) => InvalidValue,
                ChangeError::Invalid(reason) => Invalid(reason),
            })
    }
}

pub(crate) enum Operation {
    Write(String),
    Reset(String),
    Repair(usize),
}

impl Operation {
    fn field(&self) -> Option<&str> {
        match self {
            Self::Write(field) | Self::Reset(field) => Some(field),
            Self::Repair(_) => None,
        }
    }

    fn refused(&self, key: &str, reason: WriteRefusal) {
        use WriteRefusal::*;
        match self {
            Self::Write(field) => match reason {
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
            },
            Self::Reset(field) => match reason {
                UnknownSection | UnknownField | TypeMismatch | Managed => {
                    tracing::info!(?reason, "refused")
                }
                _ => {
                    tracing::warn!(?reason, "settings could not be reset");
                    log::warn!("settings could not be reset for {key}.{field}: {reason:?}");
                }
            },
            Self::Repair(_) => tracing::info!(kind = "refused", "repair completed"),
        }
    }
}

fn complete(
    cx: &mut App,
    key: &str,
    operation: Operation,
    result: Result<FieldUpdate, UpdateError>,
) -> WriteOutcome {
    let update = match result {
        Ok(update) => update,
        Err(UpdateError::BrokenLink) => {
            sections::record_write_failure(cx);
            log::warn!("the settings file is not written: its symbolic link could not be resolved");
            return WriteOutcome::Refused(WriteRefusal::WriteFailed);
        }
        Err(UpdateError::Refused(reason)) => {
            use WriteRefusal::*;
            if matches!(reason, WriteFailed | UnreadableFile | ConcurrentChange) {
                sections::record_write_failure(cx);
            }
            operation.refused(key, reason);
            return WriteOutcome::Refused(reason);
        }
    };
    let written = update.written;
    match operation {
        Operation::Repair(count) => tracing::debug!(
            kind = if written { "written" } else { "unchanged" },
            count,
            "repair completed"
        ),
        _ if !written => tracing::debug!("unchanged"),
        Operation::Write(_) => tracing::debug!(path = %update.path.display(), "written"),
        Operation::Reset(_) => tracing::debug!("reset"),
    }
    publish(cx, update, true)
}

fn publish(cx: &mut App, update: FieldUpdate, log_path: bool) -> WriteOutcome {
    let FieldUpdate {
        path,
        content,
        written,
        bytes,
    } = update;
    let outcome = if written {
        sections::record_written_bytes(cx, bytes.expect("a replacement has bytes"));
        WriteOutcome::Written
    } else {
        sections::record_snapshot(
            cx,
            bytes.map_or(yard_paths::FileState::Missing, yard_paths::FileState::Bytes),
        );
        WriteOutcome::Unchanged
    };
    if !sections::content_matches(cx, &content) {
        let path = log_path.then(|| tracing::field::display(path.display()));
        let _reload = tracing::info_span!("settings-reload", path).entered();
        sections::apply_content(cx, content);
    }
    outcome
}

type Content = Map<String, Value>;

// Keep a broken link distinct until the caller has logged the refusal.
// Other write failures are errors for a typed write.
enum UpdateError {
    BrokenLink,
    Refused(WriteRefusal),
}

impl From<WriteRefusal> for UpdateError {
    fn from(reason: WriteRefusal) -> Self {
        Self::Refused(reason)
    }
}

fn write_target(path: &Path) -> Result<PathBuf, UpdateError> {
    #[allow(clippy::disallowed_methods, reason = "background settings write queue")]
    match fs::symlink_metadata(path) {
        #[allow(clippy::disallowed_methods, reason = "background settings write queue")]
        Ok(metadata) if metadata.is_symlink() => {
            fs::canonicalize(path).map_err(|_| UpdateError::BrokenLink)
        }
        Ok(_) => Ok(path.to_owned()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(path.to_owned()),
        Err(_) => Err(WriteRefusal::UnreadableFile.into()),
    }
}

struct FieldUpdate {
    path: PathBuf,
    content: Content,
    written: bool,
    bytes: Option<Vec<u8>>,
}

pub(crate) fn update<T: Settings + serde::Serialize>(
    cx: &mut App,
    span: tracing::Span,
    operation: Operation,
    change: impl FnMut(Content, &str) -> Result<Option<Content>, WriteRefusal> + Send + 'static,
) -> Task<WriteOutcome> {
    let group = span.enter();
    let path = match prepare::<T>(cx, operation.field()) {
        Ok(path) => path,
        Err(reason) => {
            return Task::ready(complete(cx, T::KEY, operation, Err(reason.into())));
        }
    };
    let field = operation.field().map(str::to_owned);
    drop(group);
    sections::enqueue_write(
        cx,
        span,
        move || update_field_impl::<T>(path, field.as_deref(), change),
        move |cx, result| complete(cx, T::KEY, operation, result),
    )
}

fn prepare<T: Settings + serde::Serialize>(
    cx: &App,
    field: Option<&str>,
) -> Result<PathBuf, WriteRefusal> {
    use WriteRefusal::*;
    if !sections::is_registered(cx, T::KEY) {
        return Err(UnknownSection);
    }
    if !sections::is_registered_type::<T>(cx) {
        return Err(TypeMismatch);
    }
    if let Some(field) = field {
        if sections::is_managed(cx, T::KEY, field) {
            return Err(Managed);
        }
        let defaults = serde_json::to_value(T::default()).map_err(|_| InvalidValue)?;
        if !crate::schema::described_field(cx, T::KEY, field)
            && !defaults
                .as_object()
                .is_some_and(|defaults| defaults.contains_key(field))
        {
            return Err(UnknownField);
        }
    }
    sections::file_path(cx).ok_or(UnreadableFile)
}

fn update_field_impl<T: Settings>(
    path: PathBuf,
    field: Option<&str>,
    mut change: impl FnMut(Content, &str) -> Result<Option<Content>, WriteRefusal>,
) -> Result<FieldUpdate, UpdateError> {
    use WriteRefusal::*;
    // Keep the configured path for publication and watching. A retargeted
    // link also invalidates the snapshot, even if both files have equal bytes.
    for _ in 0..=3 {
        let target = write_target(&path)?;
        let before = snapshot(&target)?;
        let (document, content) = match &before.0 {
            Some(bytes) => {
                let (document, content) = Document::parse(bytes).map_err(|_| UnreadableFile)?;
                (Some(document), content)
            }
            None => (None, Map::new()),
        };
        if let Some(content) = change(content, field.unwrap_or_default())? {
            let bytes = match document {
                Some(document) => document.apply(T::KEY, field, T::FIELD_ALIASES, &content),
                None => format_content(&content),
            }
            .map_err(|_| WriteFailed)?;
            // The preserved bytes must represent exactly the state we publish.
            if parse_snapshot(Some(&bytes))? != content {
                return Err(WriteFailed.into());
            }
            if replace_snapshot(&path, &target, &before, &bytes)? {
                return Ok(FieldUpdate {
                    path,
                    content,
                    written: true,
                    bytes: Some(bytes),
                });
            }
        } else if snapshot_matches(&path, &target, &before)? {
            return Ok(FieldUpdate {
                path,
                content: parse_snapshot(before.0.as_deref())?,
                written: false,
                bytes: before.0,
            });
        }
    }
    Err(ConcurrentChange.into())
}

fn replace_snapshot(
    path: &Path,
    target: &Path,
    before: &Snapshot,
    bytes: &[u8],
) -> Result<bool, UpdateError> {
    let mut checked = Ok(false);
    let written = yard_paths::write_atomic_if_keeping_mode(target, bytes, || {
        checked = snapshot_matches(path, target, before);
        Ok(matches!(checked, Ok(true)))
    })
    .map_err(|_| WriteRefusal::WriteFailed)?;
    checked?;
    Ok(written)
}

fn snapshot_matches(path: &Path, target: &Path, before: &Snapshot) -> Result<bool, UpdateError> {
    Ok(write_target(path)? == target && snapshot(target)? == *before)
}

fn parse_snapshot(bytes: Option<&[u8]>) -> Result<Content, WriteRefusal> {
    Ok(bytes
        .map(sections::parse_content)
        .transpose()
        .map_err(|_| WriteRefusal::UnreadableFile)?
        .unwrap_or_default())
}

type Snapshot = (Option<Vec<u8>>, Option<fs::Permissions>);

fn snapshot(path: &Path) -> Result<Snapshot, WriteRefusal> {
    use std::io::Read;
    #[allow(clippy::disallowed_methods, reason = "background settings write queue")]
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((None, None)),
        Err(_) => return Err(WriteRefusal::UnreadableFile),
    };
    let permissions = file
        .metadata()
        .map_err(|_| WriteRefusal::UnreadableFile)?
        .permissions();
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|_| WriteRefusal::UnreadableFile)?;
    Ok((Some(bytes), Some(permissions)))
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
    let unchanged =
        !sections::remove_aliases::<T>(object, field) && object.get(field) == Some(&value);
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
