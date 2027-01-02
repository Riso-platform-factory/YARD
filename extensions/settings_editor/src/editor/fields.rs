use serde_json::{Number, Value};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
pub enum FieldKind {
    Switch,
    Choice(Vec<String>),
    Number {
        integer: bool,
        minimum: Option<Number>,
        maximum: Option<Number>,
        format: Option<String>,
    },
    Text,
    FileOnly,
}

pub fn field_kind(root: &Value, schema: &Value) -> FieldKind {
    field_control(root, schema).kind
}

pub(super) struct FieldControl {
    pub kind: FieldKind,
    pub nullable: bool,
    pub text_control: Option<TextControl>,
}

/// A control that a text field declares with `x-yard-control`.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum TextControl {
    Language,
    Theme(yard_ui::ThemeAppearance),
    Font(FontRole),
}

pub(super) const SYSTEM_FONT: &str = ".SystemUIFont";

#[derive(Clone, Copy, PartialEq)]
pub(super) enum FontRole {
    Ui,
    Code,
}

impl FontRole {
    pub(super) fn default_family(self) -> &'static str {
        match self {
            Self::Ui => yard_ui::DEFAULT_UI_FONT_FAMILY,
            Self::Code => yard_ui::DEFAULT_CODE_FONT_FAMILY,
        }
    }
}

pub(super) fn field_control(root: &Value, schema: &Value) -> FieldControl {
    let mut nullable = false;
    let kind = classify(root, schema, &mut nullable).unwrap_or(FieldKind::FileOnly);
    // The theme fields suggest names with `anyOf`, which classifies them as file-only.
    let text =
        kind == FieldKind::Text || (kind == FieldKind::FileOnly && schema["type"] == "string");
    let text_control = match schema["x-yard-control"].as_str().filter(|_| text) {
        Some("language") => Some(TextControl::Language),
        Some("theme-light") => Some(TextControl::Theme(yard_ui::ThemeAppearance::Light)),
        Some("theme-dark") => Some(TextControl::Theme(yard_ui::ThemeAppearance::Dark)),
        Some("ui-font") => Some(TextControl::Font(FontRole::Ui)),
        Some("code-font") => Some(TextControl::Font(FontRole::Code)),
        _ => None,
    };
    FieldControl {
        kind,
        nullable,
        text_control,
    }
}

fn resolve<'a>(
    root: &'a Value,
    mut schema: &'a Value,
    nullable: &mut bool,
    bound_schemas: &mut Vec<&'a Value>,
) -> Option<&'a Value> {
    let mut visited = HashSet::new();
    loop {
        if let Some(reference) = schema.get("$ref") {
            let reference = reference.as_str()?;
            let pointer = decode_fragment(reference.strip_prefix('#')?)?;
            if !pointer.starts_with("/definitions/") || !visited.insert(pointer.clone()) {
                return None;
            }
            schema = root.pointer(&pointer)?;
        } else if let Some(all_of) = schema.get("allOf") {
            let [only] = all_of.as_array()?.as_slice() else {
                return None;
            };
            bound_schemas.push(schema);
            schema = only;
        } else if let Some(any_of) = schema.get("anyOf").or_else(|| {
            schema.get("oneOf").filter(|branches| {
                branches.as_array().is_some_and(|branches| {
                    branches.len() == 2 && branches.iter().any(|branch| branch["type"] == "null")
                })
            })
        }) {
            let [first, second] = any_of.as_array()?.as_slice() else {
                return None;
            };
            schema = match (first["type"].as_str(), second["type"].as_str()) {
                (Some("null"), _) => second,
                (_, Some("null")) => first,
                _ => return None,
            };
            *nullable = true;
        } else {
            break;
        }
    }
    Some(schema)
}

fn string_branch<'a>(root: &'a Value, schema: &'a Value) -> Option<(&'a Value, Vec<String>)> {
    let mut nullable = false;
    let schema = resolve(root, schema, &mut nullable, &mut Vec::new())?;
    if nullable || schema["type"] != "string" {
        return None;
    }
    let values = if let Some(value) = schema.get("const") {
        vec![value.as_str()?.to_owned()]
    } else {
        schema["enum"]
            .as_array()?
            .iter()
            .map(|value| value.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?
    };
    Some((schema, values))
}

pub(super) fn choice_description(root: &Value, schema: &Value, value: &Value) -> Option<String> {
    let value = value.as_str()?;
    let schema = resolve(root, schema, &mut false, &mut Vec::new())?;
    for branch in schema["oneOf"].as_array()? {
        let (schema, values) = string_branch(root, branch)?;
        if values.iter().any(|option| option == value) {
            return schema["description"].as_str().map(str::to_owned);
        }
    }
    None
}

fn classify(root: &Value, schema: &Value, nullable: &mut bool) -> Option<FieldKind> {
    let mut bound_schemas = Vec::new();
    let schema = resolve(root, schema, nullable, &mut bound_schemas)?;
    if let Some(branches) = schema.get("oneOf") {
        let branches = branches.as_array()?;
        if branches.is_empty() {
            return None;
        }
        let mut values = Vec::new();
        for branch in branches {
            values.extend(string_branch(root, branch)?.1);
        }
        return Some(FieldKind::Choice(values));
    }
    let schema_type = &schema["type"];
    let name = if let Some(name) = schema_type.as_str() {
        name
    } else {
        let [first, second] = schema_type.as_array()?.as_slice() else {
            return None;
        };
        *nullable = true;
        match (first.as_str()?, second.as_str()?) {
            ("null", name) | (name, "null") => name,
            _ => return None,
        }
    };
    bound_schemas.push(schema);
    Some(match name {
        "boolean" => FieldKind::Switch,
        "string" if schema.get("enum").is_some() => {
            let options: Vec<_> = schema["enum"]
                .as_array()?
                .iter()
                .filter(|value| !(*nullable && value.is_null()))
                .map(|value| value.as_str().map(str::to_owned))
                .collect::<Option<_>>()?;
            FieldKind::Choice(options)
        }
        "string" => FieldKind::Text,
        "integer" | "number" => FieldKind::Number {
            integer: name == "integer",
            minimum: bound(&bound_schemas, name == "integer", true),
            maximum: bound(&bound_schemas, name == "integer", false),
            format: schema["format"].as_str().map(str::to_owned),
        },
        _ => FieldKind::FileOnly,
    })
}

fn decode_fragment(fragment: &str) -> Option<String> {
    let mut bytes = fragment.bytes();
    let mut decoded = Vec::with_capacity(fragment.len());
    while let Some(byte) = bytes.next() {
        decoded.push(if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            (high * 16 + low) as u8
        } else {
            byte
        });
    }
    String::from_utf8(decoded).ok()
}

fn bound(schemas: &[&Value], integer: bool, minimum: bool) -> Option<Number> {
    let (key, round): (_, fn(f64) -> f64) = if minimum {
        ("minimum", f64::ceil)
    } else {
        ("maximum", f64::floor)
    };
    schemas
        .iter()
        .filter_map(|schema| schema[key].as_number())
        .max_by(|left, right| {
            let order = if integer {
                integer_bound(left, round).cmp(&integer_bound(right, round))
            } else {
                left.as_f64()
                    .partial_cmp(&right.as_f64())
                    .expect("finite JSON bounds")
            };
            if minimum { order } else { order.reverse() }
        })
        .cloned()
}

pub fn field_title(name: &str) -> String {
    let readable = name.replace('_', " ");
    let mut chars = readable.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => readable,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberError {
    NotANumber,
    NotAnInteger,
    BelowMinimum,
    AboveMaximum,
}

fn integer_format_bounds(format: Option<&str>) -> (i128, i128) {
    match format {
        Some("int8") => (i8::MIN.into(), i8::MAX.into()),
        Some("int16") => (i16::MIN.into(), i16::MAX.into()),
        Some("int32") => (i32::MIN.into(), i32::MAX.into()),
        Some("int64") => (i64::MIN.into(), i64::MAX.into()),
        Some("int") => (isize::MIN as i128, isize::MAX as i128),
        Some("uint8") => (0, u8::MAX.into()),
        Some("uint16") => (0, u16::MAX.into()),
        Some("uint32") => (0, u32::MAX.into()),
        Some("uint64") => (0, u64::MAX.into()),
        Some("uint") => (0, usize::MAX as i128),
        _ => (i64::MIN.into(), u64::MAX.into()),
    }
}

fn integer_bound(bound: &Number, round: fn(f64) -> f64) -> i128 {
    if let Some(value) = bound.as_i64() {
        value.into()
    } else if let Some(value) = bound.as_u64() {
        value.into()
    } else {
        round(bound.as_f64().expect("JSON number")) as i128
    }
}

pub fn parse_number(text: &str, kind: &FieldKind) -> Result<Value, NumberError> {
    use NumberError::*;
    let FieldKind::Number {
        integer,
        minimum,
        maximum,
        format,
    } = kind
    else {
        return Err(NotANumber);
    };
    let text = text.trim();
    if *integer {
        let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(
                if digits.starts_with(|ch: char| ch.is_ascii_digit())
                    && text.contains(['.', 'e', 'E'])
                {
                    NotAnInteger
                } else {
                    NotANumber
                },
            );
        }
        let number = text.parse::<i128>().map_err(|_| {
            if text.starts_with('-') {
                BelowMinimum
            } else {
                AboveMaximum
            }
        })?;
        let (min, max) = integer_format_bounds(format.as_deref());
        let min = minimum
            .as_ref()
            .map_or(min, |bound| min.max(integer_bound(bound, f64::ceil)));
        let max = maximum
            .as_ref()
            .map_or(max, |bound| max.min(integer_bound(bound, f64::floor)));
        if number < min {
            return Err(BelowMinimum);
        }
        if number > max {
            return Err(AboveMaximum);
        }
        return Ok(Value::Number(if number < 0 {
            i64::try_from(number).map_err(|_| BelowMinimum)?.into()
        } else {
            u64::try_from(number).map_err(|_| AboveMaximum)?.into()
        }));
    }
    let number = text.parse::<f64>().map_err(|_| NotANumber)?;
    if !number.is_finite() {
        return Err(NotANumber);
    }
    let limit = if format.as_deref() == Some("float") {
        f64::from(f32::MAX)
    } else {
        f64::MAX
    };
    let min = minimum
        .as_ref()
        .and_then(Number::as_f64)
        .unwrap_or(-limit)
        .max(-limit);
    let max = maximum
        .as_ref()
        .and_then(Number::as_f64)
        .unwrap_or(limit)
        .min(limit);
    if number < min {
        return Err(BelowMinimum);
    }
    if number > max {
        return Err(AboveMaximum);
    }
    Ok(Value::Number(Number::from_f64(number).ok_or(NotANumber)?))
}

/// Classify the complete shape before exposing any structured editing controls.
pub(super) fn supported_shape(root: &Value, schema: &Value) -> bool {
    // Annotations do not change a scalar's accepted values (theme suggestions
    // attach descriptions to the same schema used for additional keys).
    fn scalar_schema(schema: &Value) -> Value {
        let mut schema = schema.clone();
        if let Some(properties) = schema.as_object_mut() {
            for annotation in ["title", "description", "default", "examples", "$comment"] {
                properties.remove(annotation);
            }
        }
        schema
    }
    fn check(root: &Value, schema: &Value, top_level: bool) -> bool {
        if field_control(root, schema).kind != FieldKind::FileOnly {
            return true;
        }
        match schema["type"].as_str() {
            Some("array") => schema
                .get("items")
                .is_some_and(|item| field_control(root, item).kind != FieldKind::FileOnly),
            Some("object") => {
                if let Some(item) = schema
                    .get("additionalProperties")
                    .filter(|item| item.is_object())
                {
                    field_control(root, item).kind != FieldKind::FileOnly
                        && schema["properties"].as_object().is_none_or(|properties| {
                            properties.is_empty()
                                || (top_level
                                    && properties.values().all(|property| {
                                        scalar_schema(property) == scalar_schema(item)
                                    }))
                        })
                } else {
                    schema["properties"].as_object().is_some_and(|properties| {
                        properties
                            .values()
                            .all(|property| check(root, property, false))
                    }) && schema
                        .get("additionalProperties")
                        .is_none_or(|extra| extra == &Value::Bool(false))
                }
            }
            _ => false,
        }
    }
    check(root, schema, true)
}

/// A schema may suggest scalar map keys while allowing complex pattern values.
/// Such saved values still take the file-only path, never a raw JSON editor.
pub(super) fn supported_value(root: &Value, schema: &Value, value: &Value) -> bool {
    if !supported_shape(root, schema) {
        return false;
    }
    if field_control(root, schema).kind != FieldKind::FileOnly {
        return !value.is_array() && !value.is_object();
    }
    match schema["type"].as_str() {
        Some("array") => value.as_array().is_some_and(|items| {
            items
                .iter()
                .all(|item| !item.is_array() && !item.is_object())
        }),
        Some("object") if schema["additionalProperties"].is_object() => {
            value.as_object().is_some_and(|items| {
                items
                    .values()
                    .all(|item| !item.is_array() && !item.is_object())
            })
        }
        Some("object") => schema["properties"].as_object().is_some_and(|properties| {
            properties
                .iter()
                .all(|(name, child)| supported_value(root, child, &value[name]))
        }),
        _ => false,
    }
}
