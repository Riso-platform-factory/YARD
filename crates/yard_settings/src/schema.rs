use crate::{Settings, WriteOutcome, WriteRefusal, get, sections, write};
use gpui::{App, Global, SharedString, Subscription, Task};
use schemars::{Schema, generate::SchemaSettings, transform::transform_subschemas};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::{
    cell::RefCell,
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchemaWrite {
    Written,
    Unchanged,
}

pub struct DescribedSection {
    pub key: &'static str,
    pub title: SharedString,
    pub schema: Value,
    pub value: Value,
    pub defaults: Value,
}

struct Description {
    key: &'static str,
    title: SharedString,
    schema: Schema,
    defaults: Value,
    read: fn(&App) -> Option<Value>,
    write: fn(&mut App, &str, write::Edit) -> Task<WriteOutcome>,
    reset: fn(&mut App, &str) -> Task<WriteOutcome>,
    invalid: fn(&App, &Value) -> Vec<String>,
    repair: fn(&mut App, Option<&str>, Value) -> Task<WriteOutcome>,
}

#[derive(Default)]
struct Descriptions(Vec<Description>);

impl Global for Descriptions {}

pub(crate) struct DescribedChanged;

impl Global for DescribedChanged {}

fn descriptions(cx: &App) -> &[Description] {
    cx.try_global::<Descriptions>()
        .map_or(&[], |descriptions| &descriptions.0)
}

/// Registers and describes a new settings section, keeping the first registration.
pub fn register_described<T: Settings + Serialize + schemars::JsonSchema>(cx: &mut App) {
    let already_registered = sections::is_registered(cx, T::KEY);
    if !already_registered {
        sections::register_with_defaults::<T>(cx, serde_json::to_value(T::default()).ok());
    }
    describe::<T>(cx);
}

/// Describes a registered settings section for the schema and editor.
pub fn describe<T: Settings + Serialize + schemars::JsonSchema>(cx: &mut App) {
    describe_with_schema::<T>(cx, |_| {});
}

/// Describes a registered section with runtime details added to its generated schema.
pub fn describe_with_schema<T: Settings + Serialize + schemars::JsonSchema>(
    cx: &mut App,
    customize: impl FnOnce(&mut Schema),
) {
    let _group = tracing::info_span!("settings-describe", section = T::KEY).entered();
    if !sections::is_registered(cx, T::KEY) {
        tracing::info!(reason = "section is not registered", "refused");
        return;
    }
    if !sections::is_registered_type::<T>(cx) {
        tracing::info!(reason = "registered type differs", "refused");
        return;
    }
    if descriptions(cx).iter().any(|section| section.key == T::KEY) {
        return;
    }
    let Ok(defaults) = sections::field_defaults(cx, T::KEY)
        .cloned()
        .map_or_else(|| serde_json::to_value(T::default()), Ok)
    else {
        log::warn!("cannot serialize defaults for section {}", T::KEY);
        return;
    };
    let mut settings = SchemaSettings::draft07();
    settings.inline_subschemas = true;
    let mut schema = settings.into_generator().into_root_schema_for::<T>();
    customize(&mut schema);
    let generated_title = T::schema_name();
    let title = schema
        .get("title")
        .and_then(Value::as_str)
        .filter(|title| *title != generated_title)
        .or_else(|| {
            schema
                .get("description")
                .and_then(Value::as_str)
                .and_then(|help| help.lines().next())
        })
        .unwrap_or(T::KEY);
    let title = SharedString::from(title.to_owned());
    schema.insert("title".into(), json!(title.as_ref()));
    schema.remove("$schema");
    cx.default_global::<Descriptions>().0.push(Description {
        key: T::KEY,
        title,
        schema,
        defaults,
        read: |cx| serde_json::to_value(get::<T>(cx)).ok(),
        write: write::write_edit::<T>,
        reset: reset::<T>,
        invalid: invalid_for::<T>,
        repair: repair_for::<T>,
    });
    cx.set_global(DescribedChanged);
    tracing::debug!("described");
}

/// Updates the schema of a described settings section with new runtime information.
///
/// The closure must return `true` only when it changed the schema.
pub fn update_described_schema<T: Settings>(
    cx: &mut App,
    update: impl FnOnce(&mut Schema) -> bool,
) -> bool {
    if !sections::is_registered_type::<T>(cx)
        || !descriptions(cx).iter().any(|section| section.key == T::KEY)
    {
        return false;
    }
    let changed = cx
        .global_mut::<Descriptions>()
        .0
        .iter_mut()
        .find(|section| section.key == T::KEY)
        .is_some_and(|section| update(&mut section.schema));
    if changed {
        cx.set_global(DescribedChanged);
    }
    changed
}

/// Builds the Draft 07 schema for the whole settings file.
pub fn json_schema(cx: &App) -> Value {
    let mut properties = Map::new();
    properties.insert("$schema".into(), json!({ "type": "string" }));
    for section in descriptions(cx) {
        let mut schema = section.schema.clone();
        let prefix = format!("#/properties/{}", fragment_token(section.key));
        rebase_references(&mut schema, &prefix);
        properties.insert(section.key.into(), schema.to_value());
    }
    let mut root = json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "type": "object",
        "properties": properties,
        "additionalProperties": true,
    });
    root.sort_all_objects();
    root
}

fn fragment_token(key: &str) -> String {
    let pointer = key.replace('~', "~0").replace('/', "~1");
    let mut token = String::new();
    for byte in pointer.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            token.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            // Writing to a String cannot fail.
            write!(token, "%{byte:02X}").ok();
        }
    }
    token
}

fn rebase_references(schema: &mut Schema, prefix: &str) {
    // An explicit resource ID defines the base for its own references.
    if schema.get("$id").is_some() {
        return;
    }
    if let Some(fragment) = schema
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|reference| reference.strip_prefix('#'))
        && (fragment.is_empty() || fragment.starts_with('/'))
    {
        schema.insert("$ref".into(), json!(format!("{prefix}{fragment}")));
    }
    transform_subschemas(
        &mut |child: &mut Schema| rebase_references(child, prefix),
        schema,
    );
}

/// A serialized background writer for one settings schema file.
pub struct SchemaFileWriter {
    path: PathBuf,
    queue: Rc<RefCell<SchemaQueue>>,
}

#[derive(Default)]
struct SchemaQueue {
    pending: Option<SchemaDocument>,
    running: bool,
}

impl SchemaFileWriter {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            queue: Rc::default(),
        }
    }

    /// Builds the schema in memory and queues the newest version for writing.
    pub fn schedule(&self, cx: &App) {
        let mut queue = self.queue.borrow_mut();
        queue.pending = Some(SchemaDocument::new(cx));
        if queue.running {
            return;
        }
        queue.running = true;
        let path = self.path.clone();
        let queue = self.queue.clone();
        let background = cx.background_executor().clone();
        cx.foreground_executor()
            .spawn(async move {
                loop {
                    let document = queue.borrow_mut().pending.take();
                    let Some(document) = document else {
                        queue.borrow_mut().running = false;
                        break;
                    };
                    let path = path.clone();
                    background
                        .spawn(async move {
                            // write reports preparation and atomic-write failures.
                            document.write(&path).ok();
                        })
                        .await;
                }
            })
            .detach();
    }
}

struct SchemaDocument {
    schema: Value,
    sections: usize,
}

impl SchemaDocument {
    fn new(cx: &App) -> Self {
        Self {
            schema: json_schema(cx),
            sections: descriptions(cx).len(),
        }
    }

    fn write(self, path: &Path) -> io::Result<SchemaWrite> {
        let _group =
            tracing::info_span!("settings-schema-write", sections = self.sections).entered();
        let prepared = (|| {
            let mut bytes = serde_json::to_vec_pretty(&self.schema)?;
            bytes.push(b'\n');
            #[allow(
                clippy::disallowed_methods,
                reason = "use the background writer or run offline"
            )]
            match fs::read(path) {
                Ok(current) if current == bytes => return Ok(None),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            Ok(Some(bytes))
        })()
        .inspect_err(|error| {
            log::warn!("settings schema could not be written: {error}");
        });
        prepared
            .and_then(|bytes| {
                if let Some(bytes) = bytes {
                    // The atomic writer records its own diagnostic warning on failure.
                    yard_paths::write_atomic(path, &bytes)?;
                    tracing::debug!("written");
                    Ok(SchemaWrite::Written)
                } else {
                    tracing::debug!("unchanged");
                    Ok(SchemaWrite::Unchanged)
                }
            })
            .inspect_err(|error| tracing::warn!(%error, "settings schema could not be written"))
    }
}

/// Writes the schema atomically when its bytes differ from the existing file.
pub fn write_schema_file(cx: &App, path: &Path) -> io::Result<SchemaWrite> {
    SchemaDocument::new(cx).write(path)
}

/// Removes a field override and republishes the effective settings.
pub fn reset<T: Settings + Serialize>(cx: &mut App, field: &str) -> Task<WriteOutcome> {
    use WriteRefusal::*;
    let section = T::KEY;
    let span = tracing::info_span!("settings-reset", section, field);
    let policy = sections::policy_fields(cx, section);
    let defaults = sections::field_defaults(cx, section).cloned();
    write::update::<T>(
        cx,
        span,
        write::Operation::Reset(field.to_owned()),
        move |mut content, field| {
            let Some(value) = content.get_mut(section) else {
                return Ok(None);
            };
            let fields = value.as_object_mut().ok_or(NonObjectSection)?;
            let removed_alias = sections::remove_aliases::<T>(fields, field);
            if fields.shift_remove(field).is_none() && !removed_alias {
                return Ok(None);
            }
            if fields.is_empty() {
                content.shift_remove(section);
            } else {
                sections::decode_with_policy::<T>(fields, policy.as_ref(), defaults.as_ref())
                    .value
                    .map_err(|_| InvalidValue)?;
            }
            Ok(Some(content))
        },
    )
}

/// Returns the published values and schemas for the described sections.
pub fn described_sections(cx: &App) -> Vec<DescribedSection> {
    let mut sections: Vec<_> = descriptions(cx)
        .iter()
        .filter_map(|section| {
            Some(DescribedSection {
                key: section.key,
                title: section.title.clone(),
                schema: section.schema.clone().to_value(),
                value: (section.read)(cx)?,
                defaults: section.defaults.clone(),
            })
        })
        .collect();
    sections.sort_by_key(|section| section.key == "extensions");
    sections
}

/// Observes publication of settings in described sections, late descriptions,
/// and schema updates. A listener that updates a schema must return `true`
/// only when it changed something.
pub fn observe_described_sections(
    cx: &mut App,
    on_change: impl Fn(&mut App) + 'static,
) -> Subscription {
    cx.observe_global::<DescribedChanged>(on_change)
}

/// Returns the path of the settings file loaded by the application.
pub fn settings_path(cx: &App) -> Option<PathBuf> {
    sections::file_path(cx)
}

pub fn write_value(cx: &mut App, section: &str, field: &str, value: Value) -> Task<WriteOutcome> {
    write_edit(cx, section, field, write::Edit::Set(value))
}

/// Applies a structured edit to the latest effective field on every write attempt.
/// The callback runs in the background and must be safe to repeat after a conflict.
pub fn update_value(
    cx: &mut App,
    section: &str,
    field: &str,
    edit: impl Fn(&mut Value) -> Result<(), WriteRefusal> + Send + 'static,
) -> Task<WriteOutcome> {
    write_edit(cx, section, field, write::Edit::Modify(Box::new(edit)))
}

fn write_edit(cx: &mut App, section: &str, field: &str, edit: write::Edit) -> Task<WriteOutcome> {
    if let Some(write) = descriptions(cx)
        .iter()
        .find(|entry| entry.key == section)
        .map(|entry| entry.write)
    {
        write(cx, field, edit)
    } else {
        let _group = tracing::info_span!("settings-write", section, field).entered();
        tracing::info!(reason = "section is not described", "refused");
        Task::ready(WriteOutcome::Refused(WriteRefusal::UnknownSection))
    }
}

pub fn reset_value(cx: &mut App, section: &str, field: &str) -> Task<WriteOutcome> {
    if let Some(reset) = descriptions(cx)
        .iter()
        .find(|entry| entry.key == section)
        .map(|entry| entry.reset)
    {
        reset(cx, field)
    } else {
        let _group = tracing::info_span!("settings-reset", section, field).entered();
        tracing::info!(reason = "section is not described", "refused");
        Task::ready(WriteOutcome::Refused(WriteRefusal::UnknownSection))
    }
}

fn invalid_for<T: Settings>(cx: &App, defaults: &Value) -> Vec<String> {
    let Some(saved) = sections::saved_section_ref(cx, T::KEY) else {
        return Vec::new();
    };
    let Some(fields) = saved.as_object() else {
        return vec![T::KEY.into()];
    };
    let policy = sections::policy_fields(cx, T::KEY);
    sections::decode_with_policy::<T>(fields, policy.as_ref(), Some(defaults)).invalid_fields
}

/// Bad saved keys, diagnosed without changing the file.
pub fn invalid_fields(cx: &App, section: &str) -> Vec<String> {
    descriptions(cx)
        .iter()
        .find(|s| s.key == section)
        .map_or_else(Vec::new, |s| (s.invalid)(cx, &s.defaults))
}
/// Removes only the diagnosed bad overrides selected by the user.
pub fn repair_value(cx: &mut App, section: &str, field: Option<&str>) -> Task<WriteOutcome> {
    descriptions(cx)
        .iter()
        .find(|s| s.key == section)
        .map(|s| (s.repair, s.defaults.clone()))
        .map_or(
            Task::ready(WriteOutcome::Refused(WriteRefusal::UnknownSection)),
            |(repair, defaults)| repair(cx, field, defaults),
        )
}
fn repair_for<T: Settings + Serialize>(
    cx: &mut App,
    field: Option<&str>,
    defaults: Value,
) -> Task<WriteOutcome> {
    let span = tracing::info_span!(
        "settings-repair",
        kind = if field.is_some() { "field" } else { "section" }
    );
    let _group = span.enter();
    let bad: std::collections::BTreeSet<_> = invalid_fields(cx, T::KEY)
        .into_iter()
        .filter(|key| field.is_none_or(|field| field == key))
        .collect();
    tracing::debug!(count = bad.len(), "diagnosed repair targets");
    let locked = sections::policy_fields(cx, T::KEY).unwrap_or_default();
    if field.is_some_and(|field| sections::is_managed(cx, T::KEY, field)) {
        tracing::info!(kind = "refused", "repair completed");
        return Task::ready(WriteOutcome::Refused(WriteRefusal::Managed));
    }
    let single_field = field.is_some();
    drop(_group);
    write::update::<T>(
        cx,
        span,
        write::Operation::Repair(bad.len()),
        move |mut content, _| {
            // A failed load also leaves no diagnosed fields. Validate the fresh
            // snapshot before treating an empty selection as a successful no-op.
            if bad.is_empty() {
                return Ok(None);
            }
            if let Some(saved) = content.get_mut(T::KEY) {
                if let Some(fields) = saved.as_object_mut() {
                    let fresh =
                        sections::decode_with_policy::<T>(fields, Some(&locked), Some(&defaults))
                            .invalid_fields;
                    let mut removed = false;
                    for key in fresh {
                        if bad.contains(&key) {
                            fields.shift_remove(&key);
                            removed = true;
                        }
                    }
                    if !removed {
                        return Ok(None);
                    }
                    if fields.is_empty() {
                        content.shift_remove(T::KEY);
                    }
                } else {
                    // A field diagnosis never authorizes removal of a newly invalid section.
                    // Returning the fresh snapshot also refreshes the editor's diagnosis.
                    if single_field {
                        return Ok(None);
                    }
                    if !locked.is_empty() {
                        return Err(WriteRefusal::Managed);
                    }
                    content.shift_remove(T::KEY);
                }
            } else {
                return Ok(None);
            }
            Ok(Some(content))
        },
    )
}

pub(crate) fn described_field(cx: &App, section: &str, field: &str) -> bool {
    descriptions(cx)
        .iter()
        .find(|s| s.key == section)
        .is_some_and(|s| {
            s.schema
                .get("properties")
                .and_then(Value::as_object)
                .is_some_and(|fields| fields.contains_key(field))
        })
}
