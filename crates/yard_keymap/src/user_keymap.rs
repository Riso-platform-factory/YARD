//! Loads the user's keymap file in Zed's format after the default bindings.

use crate::{BindingSource, BindingSpec, bind_user_specs, keep_user_bindings};
use gpui::{Action, App, KeyBindingContextPredicate, Keystroke, NoAction, Unbind};
use serde_json::{Map, Value};
use std::{fs, io, path::Path, rc::Rc};

fn parse_context(
    section: &Map<String, Value>,
) -> Result<(Option<Rc<KeyBindingContextPredicate>>, &str), String> {
    match section.get("context") {
        None => Ok((None, "")),
        Some(Value::String(context)) => KeyBindingContextPredicate::parse(context)
            .map(|predicate| (Some(Rc::new(predicate)), context.as_str()))
            .map_err(|error| error.to_string()),
        Some(_) => Err("the context is not a string".into()),
    }
}

/// Whether the section's bindings are built with the layout's key
/// equivalents, as in Zed's keymap files. They are taken as written unless it
/// says so.
fn parse_use_key_equivalents(section: &Map<String, Value>) -> Result<bool, String> {
    match section.get("use_key_equivalents") {
        None => Ok(false),
        Some(Value::Bool(use_key_equivalents)) => Ok(*use_key_equivalents),
        Some(_) => Err("use_key_equivalents is not true or false".into()),
    }
}

fn build_action(value: &Value, unbind: bool, cx: &App) -> Result<Box<dyn Action>, String> {
    let (name, input) = match value {
        Value::Null if !unbind => return Ok(Box::new(NoAction)),
        Value::Null => return Err("cannot unbind null".into()),
        Value::String(name) => (name.as_str(), None),
        Value::Array(items) => match items.as_slice() {
            [Value::String(name), input] => (name.as_str(), Some(input)),
            _ => return Err("expected an action name or `[name, input]`".into()),
        },
        _ if unbind => return Err("expected an action name or `[name, input]`".into()),
        _ => return Err("expected `null`, an action name, or `[name, input]`".into()),
    };
    if unbind {
        // Match the registered name even for actions that require input.
        // The input is irrelevant to an Unbind and need not deserialize.
        let name = cx
            .deprecated_actions_to_preferred_actions()
            .get(name)
            .copied()
            .unwrap_or(name);
        if name == Unbind::name_for_type() {
            return Err(format!("cannot unbind {name}"));
        }
        if !cx.all_action_names().contains(&name) {
            return Err(format!("unknown action {name:?}"));
        }
        return Ok(Box::new(Unbind(name.to_owned().into())));
    }
    cx.build_action(name, input.cloned())
        .map_err(|error| error.to_string())
}

/// Reads `path` and binds its keys after the defaults, and keeps them for the
/// next rebuild in place of the ones it loaded before. Returns how many
/// bindings were bound.
pub fn load_user_keymap(cx: &mut App, path: &Path) -> usize {
    let _group = tracing::info_span!("keymap-load", path = %path.display()).entered();
    keep_user_bindings(cx, Vec::new());
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            tracing::debug!("no keymap file");
            return 0;
        }
        Err(error) => {
            log::warn!("keymap.json: {error}");
            return 0;
        }
    };
    let sections = match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Array(sections)) => sections,
        Ok(_) => {
            log::warn!("keymap.json: the file is not a JSON array");
            return 0;
        }
        Err(error) => {
            log::warn!("keymap.json: {error}");
            return 0;
        }
    };

    let mut specs = Vec::new();
    let mut skipped = 0usize;
    let os = cx.platform_info().os;

    for (index, section) in sections.into_iter().enumerate() {
        let Value::Object(section) = section else {
            skipped += 1;
            log::warn!("keymap.json: section {index}: the section is not a JSON object");
            continue;
        };
        for key in section.keys() {
            if !matches!(
                key.as_str(),
                "context" | "use_key_equivalents" | "unbind" | "bindings"
            ) {
                log::warn!("keymap.json: section {index}: unknown key {key:?}");
            }
        }
        let context = match parse_context(&section) {
            Ok((_, context)) => (!context.is_empty()).then(|| context.to_owned()),
            Err(reason) => {
                skipped += 1;
                log::warn!("keymap.json: section {index}: {reason}");
                continue;
            }
        };
        let use_key_equivalents = match parse_use_key_equivalents(&section) {
            Ok(use_key_equivalents) => use_key_equivalents,
            Err(reason) => {
                skipped += 1;
                log::warn!("keymap.json: section {index}: {reason}");
                continue;
            }
        };
        for field in ["unbind", "bindings"] {
            let entries = match section.get(field) {
                Some(Value::Object(entries)) => entries,
                Some(_) => {
                    skipped += 1;
                    log::warn!("keymap.json: section {index}: {field} is not a JSON object");
                    continue;
                }
                None => continue,
            };
            for (keys, value) in entries {
                if keys.trim().is_empty() {
                    skipped += 1;
                    log::warn!("keymap.json: {keys}: empty keystrokes");
                    continue;
                }
                let action = match build_action(value, field == "unbind", cx) {
                    Ok(action) => action,
                    Err(reason) => {
                        skipped += 1;
                        log::warn!("keymap.json: {keys}: {reason}");
                        continue;
                    }
                };
                // Keystrokes that cannot be read are an error in the file. Ones
                // that read but cannot be built are refused when they are built,
                // the same way at startup, on a reload, and on a layout change.
                if let Some(error) = keys
                    .split_whitespace()
                    .find_map(|source| Keystroke::parse_with_os(source, os).err())
                {
                    skipped += 1;
                    log::warn!("keymap.json: {keys}: {error}");
                    continue;
                }
                specs.push(BindingSpec {
                    keystrokes: keys.clone(),
                    action_name: action.name(),
                    action,
                    context: context.clone(),
                    use_key_equivalents,
                    source: BindingSource::User,
                });
            }
        }
    }

    let bound = bind_user_specs(cx, &specs);
    let count = bound.iter().filter(|bound| **bound).count();
    skipped += bound.len() - count;
    for (spec, _) in specs.iter().zip(&bound).filter(|(_, bound)| **bound) {
        tracing::debug!(
            keys = spec.keystrokes.as_str(),
            action = spec.action_name,
            context = spec.context.as_deref().unwrap_or(""),
            "bound"
        );
    }
    keep_user_bindings(cx, specs);
    tracing::debug!(count, skipped, "user keys bound");
    count
}
