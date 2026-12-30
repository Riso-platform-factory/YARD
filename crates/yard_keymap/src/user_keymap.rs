//! Loads the user's keymap file in Zed's format after the default bindings.

use crate::{BindingSource, BindingSpec, bind_user_specs, keep_user_bindings};
use gpui::{Action, App, Global, KeyBindingContextPredicate, Keystroke, NoAction, Unbind};
use serde_json::{Map, Value};
use std::{path::Path, rc::Rc};
use yard_paths::{FileState, read_file_state};

/// The problems reported by the last attempt to load the user's shortcuts.
#[derive(Clone, Debug, Default)]
pub struct KeymapProblems {
    pub file: Option<String>,
    pub entries: Vec<KeymapProblem>,
}

impl Global for KeymapProblems {}

/// A skipped entry, with the zero-based section number used in the log.
#[derive(Clone, Debug)]
pub struct KeymapProblem {
    pub section: usize,
    pub keys: Option<String>,
    pub reason: String,
}

/// Returns no problems before the first load or after a successful correction.
pub fn keymap_problems(cx: &App) -> KeymapProblems {
    cx.try_global::<KeymapProblems>()
        .cloned()
        .unwrap_or_default()
}

pub(crate) struct KeymapFileError(String);

impl KeymapFileError {
    pub(crate) fn report(self, cx: &mut App) {
        log::warn!("keymap.json: {}", self.0);
        cx.set_global(KeymapProblems {
            file: Some(self.0),
            entries: Vec::new(),
        });
    }
}

pub(crate) enum UserKeymap {
    Missing,
    Parsed {
        specs: Vec<BindingSpec>,
        problems: Vec<KeymapProblem>,
    },
}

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

fn build_action(value: &Value, unbind: bool, cx: &mut App) -> Result<Box<dyn Action>, String> {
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
    let name = if let Some((&old, &new)) = cx
        .deprecated_actions_to_preferred_actions()
        .get_key_value(name)
    {
        tracing::warn!(old, new, "deprecated action name");
        if crate::first_alias_use(cx, old) {
            log::warn!("keymap.json: action {old} was renamed to {new}");
        }
        new
    } else {
        name
    };
    if unbind {
        // Match the registered name even for actions that require input.
        // The input is irrelevant to an Unbind and need not deserialize.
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
    match parse_user_keymap(cx, read_file_state(path)) {
        Ok(keymap) => keymap.bind(cx),
        Err(error) => {
            error.report(cx);
            0
        }
    }
}

/// Validates a snapshot without changing any live or kept bindings.
pub(crate) fn parse_user_keymap(
    cx: &mut App,
    state: FileState,
) -> Result<UserKeymap, KeymapFileError> {
    let bytes = match state {
        FileState::Bytes(bytes) => bytes,
        FileState::Missing => return Ok(UserKeymap::Missing),
        FileState::Unreadable(reason) => return Err(KeymapFileError(reason)),
    };
    let sections = match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Array(sections)) => sections,
        Ok(_) => return Err(KeymapFileError("the file is not a JSON array".into())),
        Err(error) => return Err(KeymapFileError(error.to_string())),
    };

    let mut specs = Vec::new();
    let mut problems = Vec::new();
    let os = cx.platform_info().os;

    for (index, section) in sections.into_iter().enumerate() {
        let mut problem = |keys: Option<&str>, reason: String| {
            match keys {
                Some(keys) => log::warn!("keymap.json: {keys}: {reason}"),
                None => log::warn!("keymap.json: section {index}: {reason}"),
            }
            problems.push(KeymapProblem {
                section: index,
                keys: keys.map(str::to_owned),
                reason,
            });
        };
        let Value::Object(section) = section else {
            problem(None, "the section is not a JSON object".into());
            continue;
        };
        for key in section.keys() {
            if !matches!(
                key.as_str(),
                "context" | "use_key_equivalents" | "unbind" | "bindings"
            ) {
                problem(None, format!("unknown key {key:?}"));
            }
        }
        let context = match parse_context(&section) {
            Ok((_, context)) => (!context.is_empty()).then(|| context.to_owned()),
            Err(reason) => {
                problem(None, reason);
                continue;
            }
        };
        let use_key_equivalents = match parse_use_key_equivalents(&section) {
            Ok(use_key_equivalents) => use_key_equivalents,
            Err(reason) => {
                problem(None, reason);
                continue;
            }
        };
        for field in ["unbind", "bindings"] {
            let entries = match section.get(field) {
                Some(Value::Object(entries)) => entries,
                Some(_) => {
                    problem(None, format!("{field} is not a JSON object"));
                    continue;
                }
                None => continue,
            };
            for (keys, value) in entries {
                if keys.trim().is_empty() {
                    problem(Some(keys), "empty keystrokes".into());
                    continue;
                }
                let action = match build_action(value, field == "unbind", cx) {
                    Ok(action) => action,
                    Err(reason) => {
                        problem(Some(keys), reason);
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
                    problem(Some(keys), error.to_string());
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

    Ok(UserKeymap::Parsed { specs, problems })
}

impl UserKeymap {
    pub(crate) fn bind(self, cx: &mut App) -> usize {
        let Self::Parsed { specs, problems } = self else {
            keep_user_bindings(cx, Vec::new());
            cx.set_global(KeymapProblems::default());
            tracing::debug!("no keymap file");
            return 0;
        };
        let bound = bind_user_specs(cx, &specs);
        let count = bound.iter().filter(|bound| **bound).count();
        let skipped = problems.len() + bound.len() - count;
        for (spec, _) in specs.iter().zip(&bound).filter(|(_, bound)| **bound) {
            tracing::debug!(
                keys = spec.keystrokes.as_str(),
                action = spec.action_name,
                context = spec.context.as_deref().unwrap_or(""),
                "bound"
            );
        }
        keep_user_bindings(cx, specs);
        cx.set_global(KeymapProblems {
            file: None,
            entries: problems,
        });
        tracing::debug!(count, skipped, "user keys bound");
        count
    }
}
