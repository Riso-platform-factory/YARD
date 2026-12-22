use crate::{Settings, WriteOutcome, WriteRefusal, get, observe, sections, write};
use gpui::{App, Global, SharedString, Subscription};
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

type ChangeListener = Rc<dyn Fn(&mut App)>;

struct Description {
    key: &'static str,
    title: SharedString,
    schema: Schema,
    defaults: Value,
    read: fn(&App) -> Option<Value>,
    write: fn(&mut App, &str, Value) -> WriteOutcome,
    reset: fn(&mut App, &str) -> WriteOutcome,
    observe: fn(&mut App, ChangeListener) -> Subscription,
    invalid: fn(&App) -> Vec<String>,
    repair: fn(&mut App, Option<&str>) -> WriteOutcome,
}

#[derive(Default)]
struct Descriptions(Vec<Description>);

impl Global for Descriptions {}

fn descriptions(cx: &App) -> &[Description] {
    cx.try_global::<Descriptions>()
        .map_or(&[], |descriptions| &descriptions.0)
}

/// Registers and describes a new settings section, keeping the first registration.
pub fn register_described<T: Settings + Serialize + schemars::JsonSchema>(cx: &mut App) {
    let already_registered = sections::is_registered(cx, T::KEY);
    if !already_registered {
        crate::register::<T>(cx);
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
    let Ok(defaults) = serde_json::to_value(T::default()) else {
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
        write: write::write_outcome::<T>,
        reset: reset_outcome::<T>,
        observe: |cx, callback| observe::<T>(cx, move |cx| callback(cx)),
        invalid: invalid_for::<T>,
        repair: repair_for::<T>,
    });
    tracing::debug!("described");
}

/// Updates the schema of a described settings section with new runtime information.
pub fn update_described_schema<T: Settings>(
    cx: &mut App,
    update: impl FnOnce(&mut Schema) -> bool,
) -> bool {
    if sections::is_registered_type::<T>(cx)
        && let Some(section) = cx
            .default_global::<Descriptions>()
            .0
            .iter_mut()
            .find(|section| section.key == T::KEY)
    {
        return update(&mut section.schema);
    }
    false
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
            let _ = write!(token, "%{byte:02X}");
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
                            let _ = document.write(&path);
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
pub fn reset<T: Settings + Serialize>(cx: &mut App, field: &str) {
    reset_outcome::<T>(cx, field);
}

fn reset_outcome<T: Settings + Serialize>(cx: &mut App, field: &str) -> WriteOutcome {
    use WriteRefusal::*;
    let section = T::KEY;
    let _group = tracing::info_span!("settings-reset", section, field).entered();
    let policy = sections::policy_fields(cx, section);
    let result = write::update_field::<T>(cx, field, |mut content| {
        let Some(value) = content.get_mut(section) else {
            return Ok(None);
        };
        let fields = value.as_object_mut().ok_or(NonObjectSection)?;
        if fields.shift_remove(field).is_none() {
            return Ok(None);
        }
        if fields.is_empty() {
            content.shift_remove(section);
        } else {
            sections::decode_with_policy::<T>(value, policy.as_ref()).map_err(|_| InvalidValue)?;
        }
        Ok(Some(content))
    });
    match result {
        Ok(write::FieldUpdate {
            path,
            content,
            written: true,
        }) => {
            tracing::debug!("reset");
            write::publish(cx, &path, content);
            WriteOutcome::Written
        }
        Ok(write::FieldUpdate {
            path,
            content,
            written: false,
        }) => {
            tracing::debug!("unchanged");
            write::publish_if_changed(cx, &path, content);
            WriteOutcome::Unchanged
        }
        Err(write::UpdateError::BrokenLink) => write::broken_link_refusal(),
        Err(write::UpdateError::Refused(reason)) => {
            match reason {
                UnknownSection | UnknownField | TypeMismatch | Managed => {
                    tracing::info!(?reason, "refused")
                }
                _ => {
                    tracing::warn!(?reason, "settings could not be reset");
                    log::warn!("settings could not be reset for {section}.{field}: {reason:?}");
                }
            }
            WriteOutcome::Refused(reason)
        }
    }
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

/// Observes publication of settings in the currently described sections.
pub fn observe_described_sections(
    cx: &mut App,
    on_change: impl Fn(&mut App) + 'static,
) -> Vec<Subscription> {
    let listeners: Vec<_> = descriptions(cx)
        .iter()
        .map(|section| section.observe)
        .collect();
    let on_change: ChangeListener = Rc::new(on_change);
    listeners
        .into_iter()
        .map(|observe| observe(cx, on_change.clone()))
        .collect()
}

/// Returns the path of the settings file loaded by the application.
pub fn settings_path(cx: &App) -> Option<PathBuf> {
    sections::file_path(cx)
}

// TODO(settings-jsonc-comments): Preserve JSONC comments and trailing commas when reading and writing settings.json. Adopt the MIT-licensed jsonc-parser.
// https://github.com/Riso-platform-factory/YARD/issues/81
pub fn write_value(cx: &mut App, section: &str, field: &str, value: Value) -> WriteOutcome {
    if let Some(write) = descriptions(cx)
        .iter()
        .find(|entry| entry.key == section)
        .map(|entry| entry.write)
    {
        write(cx, field, value)
    } else {
        let _group = tracing::info_span!("settings-write", section, field).entered();
        tracing::info!(reason = "section is not described", "refused");
        WriteOutcome::Refused(WriteRefusal::UnknownSection)
    }
}

pub fn reset_value(cx: &mut App, section: &str, field: &str) -> WriteOutcome {
    if let Some(reset) = descriptions(cx)
        .iter()
        .find(|entry| entry.key == section)
        .map(|entry| entry.reset)
    {
        reset(cx, field)
    } else {
        let _group = tracing::info_span!("settings-reset", section, field).entered();
        tracing::info!(reason = "section is not described", "refused");
        WriteOutcome::Refused(WriteRefusal::UnknownSection)
    }
}

// JSON Schema patterns use ECMA character classes, not Rust's Unicode defaults.
// Unsupported syntax or UTF-16-sensitive input is left unevaluated.
fn ecma_pattern_matches(pattern: &str, text: &str) -> Option<bool> {
    if pattern
        .chars()
        .chain(text.chars())
        .any(|ch| ch as u32 > 0xffff)
        || text.contains(['\n', '\r', '\u{2028}', '\u{2029}'])
    {
        return None;
    }
    let whitespace = r"\t\n\x0B\x0C\r \u{00A0}\u{1680}\u{2000}-\u{200A}\u{2028}\u{2029}\u{202F}\u{205F}\u{3000}\u{FEFF}";
    let mut output = String::with_capacity(pattern.len());
    let mut chars = pattern.chars().peekable();
    let mut in_class = false;
    while let Some(ch) = chars.next() {
        match ch {
            '[' => {
                let mut ahead = chars.clone();
                let first = ahead.next();
                if in_class
                    || first == Some(']')
                    || (first == Some('^') && ahead.next() == Some(']'))
                {
                    return None;
                }
                in_class = true;
                output.push(ch);
            }
            ']' => {
                in_class = false;
                output.push(ch);
            }
            '(' if chars.peek() == Some(&'?') => {
                chars.next();
                if chars.next() != Some(':') {
                    return None;
                }
                output.push_str("(?:");
            }
            '&' | '-' | '~' | '|' if in_class && chars.peek() == Some(&ch) => return None,
            '\\' => {
                let escaped = chars.next()?;
                match escaped {
                    'd' => output.push_str("[0-9]"),
                    'D' => output.push_str("[^0-9]"),
                    'w' => output.push_str("[A-Za-z0-9_]"),
                    'W' => output.push_str("[^A-Za-z0-9_]"),
                    's' => output.push_str(&format!("[{whitespace}]")),
                    'S' => output.push_str(&format!("[^{whitespace}]")),
                    'b' if in_class => output.push_str(r"\x08"),
                    'b' => output.push_str(r"(?-u:\b)"),
                    'B' if !in_class => output.push_str(r"(?-u:\B)"),
                    'x' | 'u' => {
                        if chars.peek() == Some(&'{') {
                            return None;
                        }
                        output.push('\\');
                        output.push(escaped);
                        for _ in 0..if escaped == 'x' { 2 } else { 4 } {
                            let digit = chars.next()?;
                            if !digit.is_ascii_hexdigit() {
                                return None;
                            }
                            output.push(digit);
                        }
                    }
                    '0' => {
                        if chars.peek().is_some_and(char::is_ascii_digit) {
                            return None;
                        }
                        output.push_str(r"\x00");
                    }
                    'n' | 'r' | 't' | 'f' | 'v' => {
                        output.push('\\');
                        output.push(escaped);
                    }
                    '^' | '$' | '\\' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{'
                    | '}' | '/' | '-' | '|' => {
                        output.push('\\');
                        output.push(escaped);
                    }
                    _ => return None,
                }
            }
            _ => output.push(ch),
        }
    }
    regex::Regex::new(&output)
        .ok()
        .map(|regex| regex.is_match(text))
}

struct SchemaWork {
    remaining: std::cell::Cell<usize>,
    exhausted: std::cell::Cell<bool>,
}
impl SchemaWork {
    fn step(&self) -> bool {
        let remaining = self.remaining.get();
        if remaining == 0 {
            self.exhausted.set(true);
            false
        } else {
            self.remaining.set(remaining - 1);
            true
        }
    }
}
fn schema_allows(
    root: &Value,
    schema: &Value,
    value: &Value,
    depth: usize,
    work: &SchemaWork,
) -> bool {
    if depth > 128 || !work.step() {
        work.exhausted.set(true);
        return true;
    }
    if let Some(allowed) = schema.as_bool() {
        return allowed;
    }
    let check = |schema: &Value, value: &Value| schema_allows(root, schema, value, depth + 1, work);
    if let Some(reference) = schema["$ref"].as_str().and_then(|s| s.strip_prefix('#')) {
        let mut bytes = Vec::new();
        let mut iter = reference.bytes();
        while let Some(byte) = iter.next() {
            if byte == b'%' {
                let Some(high) = iter.next().and_then(|b| char::from(b).to_digit(16)) else {
                    return true;
                };
                let Some(low) = iter.next().and_then(|b| char::from(b).to_digit(16)) else {
                    return true;
                };
                bytes.push((high * 16 + low) as u8);
            } else {
                bytes.push(byte);
            }
        }
        if let Ok(pointer) = String::from_utf8(bytes)
            && let Some(target) = root.pointer(&pointer)
        {
            return check(target, value);
        }
        return true;
    }
    if let Some(kind) = schema.get("type") {
        let matches = |kind: &str| match kind {
            "null" => value.is_null(),
            "boolean" => value.is_boolean(),
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "number" => value.is_number(),
            "integer" => {
                value.is_i64() || value.is_u64() || value.as_f64().is_some_and(|n| n.fract() == 0.)
            }
            _ => true,
        };
        let valid = kind
            .as_str()
            .map(matches)
            .or_else(|| {
                kind.as_array().map(|kinds| {
                    kinds.is_empty()
                        || kinds
                            .iter()
                            .any(|k| !work.step() || k.as_str().is_none_or(matches))
                })
            })
            .unwrap_or(true);
        if !valid {
            return false;
        }
    }
    if let Some(options) = schema["enum"].as_array()
        && !options
            .iter()
            .any(|option| schema_equal(option, value, work))
    {
        return false;
    }
    if let Some(constant) = schema.get("const")
        && !schema_equal(constant, value, work)
    {
        return false;
    }
    if let Some(branches) = schema["allOf"].as_array()
        && !branches
            .iter()
            .all(|branch| !work.exhausted.get() && check(branch, value))
    {
        return false;
    }
    if let Some(branches) = schema["anyOf"].as_array()
        && !branches.iter().any(|branch| check(branch, value))
    {
        return false;
    }
    if let Some(branches) = schema["oneOf"].as_array()
        && !branches.iter().any(|branch| check(branch, value))
    {
        return false;
    }
    if let (Some(text), Some(pattern)) = (value.as_str(), schema["pattern"].as_str())
        && ecma_pattern_matches(pattern, text) == Some(false)
    {
        return false;
    }
    if let Some(object) = value.as_object() {
        if let Some(required) = schema["required"].as_array()
            && required
                .iter()
                .filter_map(Value::as_str)
                .any(|key| !work.step() || !object.contains_key(key))
        {
            return false;
        }
        for (key, item) in object {
            if !work.step() {
                return true;
            }
            let mut covered = false;
            if let Some(property) = schema.get("properties").and_then(|p| p.get(key)) {
                covered = true;
                if !check(property, item) {
                    return false;
                }
            }
            if let Some(patterns) = schema["patternProperties"].as_object() {
                for (pattern, property) in patterns {
                    if !work.step() {
                        return true;
                    }
                    match ecma_pattern_matches(pattern, key) {
                        Some(true) => {
                            covered = true;
                            if !check(property, item) {
                                return false;
                            }
                        }
                        None => covered = true,
                        _ => {}
                    }
                }
            }
            if !covered
                && let Some(additional) = schema.get("additionalProperties")
                && !check(additional, item)
            {
                return false;
            }
        }
    }
    if let (Some(items), Some(item_schema)) = (value.as_array(), schema.get("items")) {
        for (index, item) in items.iter().enumerate() {
            let item_schema = if let Some(tuple) = item_schema.as_array() {
                tuple.get(index).or_else(|| schema.get("additionalItems"))
            } else {
                Some(item_schema)
            };
            if item_schema.is_some_and(|schema| !check(schema, item)) {
                return false;
            }
        }
    }
    true
}

fn numbers_equal(a: &serde_json::Number, b: &serde_json::Number) -> bool {
    if let (Some(a), Some(b)) = (a.as_i64(), b.as_i64()) {
        return a == b;
    }
    if let (Some(a), Some(b)) = (a.as_u64(), b.as_u64()) {
        return a == b;
    }
    if a.is_f64() && b.is_f64() {
        return a.as_f64() == b.as_f64();
    }
    let (float, integer) = if a.is_f64() {
        (a.as_f64().unwrap(), b)
    } else if b.is_f64() {
        (b.as_f64().unwrap(), a)
    } else {
        return false;
    };
    if !float.is_finite() || float.fract() != 0. {
        return false;
    }
    if let Some(integer) = integer.as_u64() {
        (0. ..18446744073709551616.).contains(&float) && float as u64 == integer
    } else if let Some(integer) = integer.as_i64() {
        (-9223372036854775808. ..9223372036854775808.).contains(&float) && float as i64 == integer
    } else {
        false
    }
}

fn schema_equal(left: &Value, right: &Value, work: &SchemaWork) -> bool {
    let mut pending = vec![(left, right)];
    while let Some((left, right)) = pending.pop() {
        if !work.step() {
            return true;
        }
        match (left, right) {
            (Value::Number(a), Value::Number(b)) if numbers_equal(a, b) => {}
            (Value::Null, Value::Null) => {}
            (Value::Bool(a), Value::Bool(b)) if a == b => {}
            (Value::String(a), Value::String(b)) if a == b => {}
            (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
                if a.len() > work.remaining.get() {
                    work.exhausted.set(true);
                    return true;
                }
                pending.extend(a.iter().zip(b));
            }
            (Value::Object(a), Value::Object(b)) if a.len() == b.len() => {
                if a.len() > work.remaining.get() {
                    work.exhausted.set(true);
                    return true;
                }
                for (key, value) in a {
                    let Some(other) = b.get(key) else {
                        return false;
                    };
                    pending.push((value, other));
                }
            }
            _ => return false,
        }
    }
    true
}

// Check before cloning or invoking serde, which also recurse through the value.
fn bounded_value(value: &Value) -> bool {
    let mut pending = vec![(value, 0)];
    let mut steps = 4096usize;
    while let Some((value, depth)) = pending.pop() {
        if steps == 0 || depth > 128 {
            return false;
        }
        steps -= 1;
        match value {
            Value::Array(items) => {
                if items.len() > steps {
                    return false;
                }
                pending.extend(items.iter().map(|item| (item, depth + 1)));
            }
            Value::Object(items) => {
                if items.len() > steps {
                    return false;
                }
                pending.extend(items.values().map(|item| (item, depth + 1)));
            }
            _ => {}
        }
    }
    true
}

fn violates_field_schema(schema: Option<&Value>, key: &str, value: &Value) -> bool {
    schema
        .and_then(|root| root.get("properties")?.get(key).map(|field| (root, field)))
        .is_some_and(|(root, field)| {
            let work = SchemaWork {
                remaining: std::cell::Cell::new(4096),
                exhausted: std::cell::Cell::new(false),
            };
            let allowed = schema_allows(root, field, value, 0, &work);
            !work.exhausted.get() && !allowed
        })
}

fn invalid_saved_field<T: Settings>(
    defaults: &Value,
    schema: Option<&Value>,
    key: &str,
    value: &Value,
) -> bool {
    if !bounded_value(defaults) || !bounded_value(value) {
        return false;
    }
    let mut candidate = defaults.clone();
    candidate[key] = value.clone();
    serde_json::from_value::<T>(candidate).is_err() || violates_field_schema(schema, key, value)
}

fn invalid_for<T: Settings + Serialize>(cx: &App) -> Vec<String> {
    let Some(saved) = sections::saved_section(cx, T::KEY) else {
        return Vec::new();
    };
    let Some(fields) = saved.as_object() else {
        return vec![T::KEY.into()];
    };
    let Ok(defaults) = serde_json::to_value(T::default()) else {
        return Vec::new();
    };
    let schema = descriptions(cx)
        .iter()
        .find(|section| section.key == T::KEY)
        .map(|section| section.schema.as_value());
    fields
        .iter()
        .filter(|(key, value)| invalid_saved_field::<T>(&defaults, schema, key, value))
        .map(|(key, _)| key.clone())
        .collect()
}
/// Bad saved keys, diagnosed without changing the file.
pub fn invalid_fields(cx: &App, section: &str) -> Vec<String> {
    descriptions(cx)
        .iter()
        .find(|s| s.key == section)
        .map_or_else(Vec::new, |s| (s.invalid)(cx))
}
/// Removes only the diagnosed bad overrides selected by the user.
pub fn repair_value(cx: &mut App, section: &str, field: Option<&str>) -> WriteOutcome {
    descriptions(cx)
        .iter()
        .find(|s| s.key == section)
        .map(|s| s.repair)
        .map_or(
            WriteOutcome::Refused(WriteRefusal::UnknownSection),
            |repair| repair(cx, field),
        )
}
fn repair_for<T: Settings + Serialize>(cx: &mut App, field: Option<&str>) -> WriteOutcome {
    let _group = tracing::info_span!(
        "settings-repair",
        kind = if field.is_some() { "field" } else { "section" }
    )
    .entered();
    let bad = invalid_for::<T>(cx);
    let bad: Vec<_> = bad
        .into_iter()
        .filter(|key| field.is_none_or(|field| field == key))
        .collect();
    tracing::debug!(count = bad.len(), "diagnosed repair targets");
    if bad.is_empty() {
        tracing::debug!(kind = "unchanged", count = 0, "repair completed");
        return WriteOutcome::Unchanged;
    }
    let Ok(defaults) = serde_json::to_value(T::default()) else {
        return WriteOutcome::Refused(WriteRefusal::InvalidValue);
    };
    let locked = sections::policy_fields(cx, T::KEY).unwrap_or_default();
    if field.is_some_and(|field| locked.contains_key(field)) {
        tracing::info!(kind = "refused", "repair completed");
        return WriteOutcome::Refused(WriteRefusal::Managed);
    }
    let schema = descriptions(cx)
        .iter()
        .find(|section| section.key == T::KEY)
        .filter(|section| bounded_value(section.schema.as_value()))
        .map(|section| section.schema.as_value().clone());
    match write::update_section_preserving::<T>(cx, |mut content| {
        if let Some(saved) = content.get_mut(T::KEY) {
            if let Some(fields) = saved.as_object_mut() {
                let mut removed = false;
                for key in &bad {
                    if locked.contains_key(key) {
                        continue;
                    }
                    if let Some(value) = fields.get(key)
                        && invalid_saved_field::<T>(&defaults, schema.as_ref(), key, value)
                    {
                        fields.shift_remove(key);
                        removed = true;
                    }
                }
                if removed && fields.is_empty() {
                    content.shift_remove(T::KEY);
                }
            } else {
                // A field diagnosis never authorizes removal of a newly invalid section.
                // Returning the fresh snapshot also refreshes the editor's diagnosis.
                if field.is_some() {
                    return Ok(None);
                }
                if !locked.is_empty() {
                    return Err(WriteRefusal::Managed);
                }
                content.shift_remove(T::KEY);
            }
        }
        Ok(Some(content))
    }) {
        Ok(result) => {
            let outcome = if result.written {
                WriteOutcome::Written
            } else {
                WriteOutcome::Unchanged
            };
            tracing::debug!(
                kind = if result.written {
                    "written"
                } else {
                    "unchanged"
                },
                count = bad.len(),
                "repair completed"
            );
            write::publish(cx, &result.path, result.content);
            outcome
        }
        Err(write::UpdateError::BrokenLink) => write::broken_link_refusal(),
        Err(write::UpdateError::Refused(reason)) => {
            tracing::info!(kind = "refused", "repair completed");
            WriteOutcome::Refused(reason)
        }
    }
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
