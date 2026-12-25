//! Edit only the selected entries. Keep the original JSON values so action
//! inputs, unknown fields and the order of unrelated entries survive.

use super::{ShortcutBinding, ShortcutChange, ShortcutError};
use crate::{BindingSource, binding_specs};
use gpui::{Action, App, Unbind};
use serde_json::{Map, Value, json};

fn preferred_name<'a>(cx: &App, name: &'a str) -> &'a str {
    cx.deprecated_actions_to_preferred_actions()
        .get(name)
        .copied()
        .unwrap_or(name)
}

pub(super) fn apply(
    cx: &App,
    sections: &mut Vec<Value>,
    change: &ShortcutChange,
) -> Result<bool, ShortcutError> {
    let action = match change {
        ShortcutChange::Set { action, .. }
        | ShortcutChange::Remove { action, .. }
        | ShortcutChange::Restore { action } => preferred_name(cx, action),
    };
    match change {
        ShortcutChange::Set {
            context,
            keys,
            replacing,
            ..
        } => {
            if cx.build_action(action, None).is_err() {
                return Err(ShortcutError::NeedsInput);
            }
            if let Some(old) = replacing {
                if old.keys == *keys && old.context == *context {
                    return Ok(false);
                }
                if old.source == BindingSource::User {
                    return Ok(edit_user(
                        cx,
                        sections,
                        action,
                        old,
                        Some((context.as_deref(), keys)),
                    ));
                }
                if old.keys != *keys {
                    unbind(cx, sections, action, old);
                }
            }
            sections.push(section(
                context.as_deref(),
                false,
                "bindings",
                keys,
                action.into(),
            ));
            Ok(true)
        }
        ShortcutChange::Remove { binding, .. } => {
            if binding.source == BindingSource::User {
                return Ok(edit_user(cx, sections, action, binding, None));
            }
            unbind(cx, sections, action, binding);
            Ok(true)
        }
        ShortcutChange::Restore { .. } => Ok(restore(cx, sections, action)),
    }
}

// A separate section keeps a conflicting key from overwriting another
// action, and lets a default's unbind have its own key-equivalent policy.
fn section(context: Option<&str>, mapped: bool, field: &str, keys: &str, value: Value) -> Value {
    let mut section = Map::new();
    if let Some(context) = context {
        section.insert("context".into(), context.into());
    }
    if mapped {
        section.insert("use_key_equivalents".into(), true.into());
    }
    section.insert(field.into(), json!({ (keys): value }));
    Value::Object(section)
}

fn unbind(cx: &App, sections: &mut Vec<Value>, action: &str, old: &ShortcutBinding) {
    let mapped = binding_specs(cx).iter().any(|spec| {
        spec.source == old.source
            && spec.action_name == action
            && spec.keystrokes == old.keys
            && spec.context == old.context
            && spec.use_key_equivalents
    });
    sections.push(section(
        old.context.as_deref(),
        mapped,
        "unbind",
        &old.keys,
        action.into(),
    ));
}

fn action_name<'a>(cx: &App, value: &'a Value, inline_unbind: bool) -> Option<&'a str> {
    let name = match value {
        Value::String(name) => name.as_str(),
        Value::Array(pair) => match pair.as_slice() {
            [Value::String(name), input] if inline_unbind && name == Unbind::name_for_type() => {
                input.as_str()?
            }
            [Value::String(name), _] => name.as_str(),
            _ => return None,
        },
        _ => return None,
    };
    Some(preferred_name(cx, name))
}

fn edit_user(
    cx: &App,
    sections: &mut Vec<Value>,
    action: &str,
    old: &ShortcutBinding,
    replacement: Option<(Option<&str>, &str)>,
) -> bool {
    for (index, item) in sections.iter_mut().enumerate().rev() {
        let context = match item.get("context") {
            None => None,
            Some(Value::String(context)) => Some(context),
            _ => continue,
        };
        if context != old.context.as_ref() {
            continue;
        }
        let mapped = match item.get("use_key_equivalents") {
            None => false,
            Some(Value::Bool(mapped)) => *mapped,
            _ => continue,
        };
        let Some(entries) = item.get_mut("bindings").and_then(Value::as_object_mut) else {
            continue;
        };
        let Some(position) = entries.iter().position(|(keys, value)| {
            keys == &old.keys && action_name(cx, value, false) == Some(action)
        }) else {
            continue;
        };
        let mut value = entries.shift_remove(&old.keys).unwrap();
        // Keep any existing input, but write the current name on replacement.
        if replacement.is_some() {
            match &mut value {
                Value::Array(pair) => pair[0] = action.into(),
                _ => value = action.into(),
            }
        }
        if let Some((context, keys)) = replacement
            && context == old.context.as_deref()
            && !entries.contains_key(keys)
        {
            entries.shift_insert(position, keys.to_owned(), value);
            return true;
        }
        if empty(item) {
            sections.remove(index);
        }
        if let Some((context, keys)) = replacement {
            sections.push(section(context, mapped, "bindings", keys, value));
        }
        return true;
    }
    // An outside edit may have removed the old entry in the meantime.
    if let Some((context, keys)) = replacement {
        sections.push(section(context, false, "bindings", keys, action.into()));
        return true;
    }
    false
}

fn restore(cx: &App, sections: &mut Vec<Value>, action: &str) -> bool {
    let mut changed = false;
    sections.retain_mut(|item| {
        let mut touched = false;
        for field in ["bindings", "unbind"] {
            if let Some(entries) = item.get_mut(field).and_then(Value::as_object_mut) {
                let before = entries.len();
                entries
                    .retain(|_, value| action_name(cx, value, field == "bindings") != Some(action));
                touched |= entries.len() != before;
            }
        }
        changed |= touched;
        !touched || !empty(item)
    });
    changed
}

// Only prune a touched section with nothing but its context and policy.
fn empty(item: &Value) -> bool {
    item.as_object().is_some_and(|section| {
        section.iter().all(|(key, value)| match key.as_str() {
            "context" | "use_key_equivalents" => true,
            "bindings" | "unbind" => value.as_object().is_some_and(Map::is_empty),
            _ => false,
        })
    })
}
