use gpui::{Hsla, rgb, rgba};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};

use super::canonical_name;

pub(super) type Overrides = BTreeMap<String, Hsla>;

#[derive(Default, PartialEq)]
pub(super) struct Customizations {
    pub global: Overrides,
    pub scoped: BTreeMap<String, Overrides>,
}

impl Customizations {
    pub fn parse(raw: &Value, warned_aliases: &mut HashSet<String>) -> Self {
        let mut customizations = Self::default();
        let Some(entries) = raw.as_object() else {
            log::warn!("theme.color_customizations must be an object");
            return customizations;
        };
        for (key, value) in entries {
            if let Some(theme) = key
                .strip_prefix('[')
                .and_then(|name| name.strip_suffix(']'))
                .filter(|name| !name.is_empty())
            {
                let Some(entries) = value.as_object() else {
                    log::warn!("color customization scope {key:?} must be an object");
                    continue;
                };
                let overrides = entries
                    .iter()
                    .filter_map(|(key, value)| parse_entry(entries, key, value, warned_aliases))
                    .collect::<Overrides>();
                if !overrides.is_empty() {
                    customizations.scoped.insert(theme.to_owned(), overrides);
                }
            } else if let Some((name, color)) = parse_entry(entries, key, value, warned_aliases) {
                customizations.global.insert(name, color);
            }
        }
        customizations
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.global
            .keys()
            .chain(self.scoped.values().flat_map(|scope| scope.keys()))
            .map(String::as_str)
    }
}

fn parse_entry(
    scope: &Map<String, Value>,
    key: &str,
    value: &Value,
    warned_aliases: &mut HashSet<String>,
) -> Option<(String, Hsla)> {
    let name = canonical_name(key);
    if name != key {
        if warned_aliases.insert(key.to_owned()) {
            log::warn!("color customization key {key:?} was renamed to {name:?}");
        } else {
            tracing::debug!(key, name, "renamed color customization key");
        }
        if scope.contains_key(name) {
            return None;
        }
    }
    let color = value
        .as_str()
        .filter(|value| value.len() != 5)
        .and_then(parse_hex);
    if color.is_none() {
        log::warn!("invalid color customization for {key:?}");
    }
    color.map(|color| (name.to_owned(), color))
}

pub(crate) fn parse_hex(value: &str) -> Option<Hsla> {
    let digits = value.strip_prefix('#')?;
    if !matches!(digits.len(), 3 | 4 | 6 | 8)
        || !digits.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    let hex = u32::from_str_radix(digits, 16).ok()?;
    Some(match digits.len() {
        3 => {
            let red = ((hex >> 8) & 0xf) * 17;
            let green = ((hex >> 4) & 0xf) * 17;
            let blue = (hex & 0xf) * 17;
            rgb((red << 16) | (green << 8) | blue).into()
        }
        6 => rgb(hex).into(),
        4 => {
            let red = ((hex >> 12) & 0xf) * 17;
            let green = ((hex >> 8) & 0xf) * 17;
            let blue = ((hex >> 4) & 0xf) * 17;
            let alpha = (hex & 0xf) * 17;
            rgba((red << 24) | (green << 16) | (blue << 8) | alpha).into()
        }
        _ => rgba(hex).into(),
    })
}

pub(super) fn schema<'a>(keys: impl Iterator<Item = (&'a str, String)>) -> Value {
    let hex = json!({
        "type": "string",
        "pattern": "^#([0-9a-fA-F]{3}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$",
    });
    let properties: serde_json::Map<_, _> = keys
        .map(|(id, description)| {
            let mut schema = hex.clone();
            schema["description"] = json!(description);
            (id.to_owned(), schema)
        })
        .collect();
    let scope = json!({ "type": "object", "properties": properties, "additionalProperties": hex });
    json!({
        "type": "object",
        "description": "Override individual colors globally or for an exact theme name in brackets.",
        "properties": properties,
        "patternProperties": { r"^\[[\s\S]+\]$": scope },
        "additionalProperties": hex,
        "default": {},
    })
}
