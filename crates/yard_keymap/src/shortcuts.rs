//! Shortcuts as declared, with conflicts and removals on the current layout.

mod edit;

use crate::{BindingSource, BindingSpec, binding_specs};
use gpui::{Action, App, KeyBinding, NoAction, Unbind, is_no_action, is_unbind};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub action: String,
    pub title: String,
    pub bindings: Vec<ShortcutBinding>,
    pub removed_defaults: Vec<ShortcutBinding>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutBinding {
    /// The spelling used in the file, before applying key equivalents.
    pub keys: String,
    pub context: Option<String>,
    pub source: BindingSource,
    pub conflicts: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShortcutChange {
    /// Add a binding, or change the one given in `replacing`.
    Set {
        action: String,
        context: Option<String>,
        keys: String,
        replacing: Option<ShortcutBinding>,
    },
    Remove {
        action: String,
        binding: ShortcutBinding,
    },
    Restore {
        action: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeOutcome {
    Written,
    Unchanged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShortcutError {
    Unreadable(String),
    /// Set cannot supply the input needed to build this action.
    NeedsInput,
    Changed,
    Write(String),
}

impl Shortcut {
    fn new(name: &str) -> Self {
        Self {
            action: name.to_owned(),
            title: humanize_action_name(name),
            bindings: Vec::new(),
            removed_defaults: Vec::new(),
        }
    }
}

/// Formats `namespace::Action` as the fallback English label `namespace: action`.
pub fn humanize_action_name(name: &str) -> String {
    let mut title = String::new();
    for part in name.split("::") {
        if !title.is_empty() {
            title.push_str(": ");
        }
        for (i, word) in part.split('_').filter(|word| !word.is_empty()).enumerate() {
            if i > 0 {
                title.push(' ');
            }
            let mut chars = word.char_indices().peekable();
            let mut prev_upper = false;
            while let Some((index, ch)) = chars.next() {
                let upper = ch.is_uppercase();
                let next_lower = chars.peek().is_some_and(|(_, c)| c.is_lowercase());
                if upper && index > 0 && (!prev_upper || next_lower) {
                    title.push(' ');
                }
                let acronym = chars.peek().is_some_and(|(_, c)| c.is_uppercase())
                    || prev_upper && !next_lower;
                if upper && !acronym {
                    title.extend(ch.to_lowercase());
                } else {
                    title.push(ch);
                }
                prev_upper = upper;
            }
        }
    }
    title
}

/// Lists palette actions even when unbound, and bound actions even if they
/// require an input and cannot be constructed by the palette.
pub fn shortcuts(cx: &App) -> Vec<Shortcut> {
    let mut rows = BTreeMap::new();
    for &name in cx.all_action_names() {
        if name != Unbind::name_for_type()
            && name != NoAction::name_for_type()
            && !cx
                .deprecated_actions_to_preferred_actions()
                .contains_key(name)
            && cx.build_action(name, None).is_ok()
        {
            rows.insert(name, Shortcut::new(name));
        }
    }

    // Walk backwards, so a disable only affects earlier bindings. Keep
    // the original spec for editing, but compare mapped keys and predicates.
    let specs = binding_specs(cx);
    let mut disables = Vec::new();
    let mut active = Vec::new();
    let mut actions = HashMap::new();
    for spec in specs.iter().rev() {
        let Ok(binding) = spec.try_build(cx, None) else {
            continue;
        };
        if is_no_action(binding.action()) || is_unbind(binding.action()) {
            disables.push((spec.source == BindingSource::User, binding));
            continue;
        }
        let row = rows
            .entry(spec.action_name)
            .or_insert_with(|| Shortcut::new(spec.action_name));
        // A broad null mask can coexist with a targeted user unbind.
        let mut disabled = false;
        for (user, mask) in &disables {
            if !disables_binding(mask, &binding) {
                continue;
            }
            disabled = true;
            if *user && is_unbind(mask.action()) && spec.source != BindingSource::User {
                row.removed_defaults.push(described(spec, Vec::new()));
                break;
            }
        }
        if disabled {
            continue;
        }
        let slot = (binding.keystrokes().to_vec(), binding.predicate());
        actions
            .entry(slot.clone())
            .or_insert_with(BTreeSet::new)
            .insert(spec.action_name);
        active.push((spec, slot));
    }
    for (spec, slot) in active.into_iter().rev() {
        let conflicts = actions[&slot]
            .iter()
            .copied()
            .filter(|&name| name != spec.action_name)
            .map(str::to_owned)
            .collect();
        rows.get_mut(spec.action_name)
            .unwrap()
            .bindings
            .push(described(spec, conflicts));
    }
    for row in rows.values_mut() {
        row.removed_defaults.reverse();
    }
    rows.into_values().collect()
}

fn described(spec: &BindingSpec, conflicts: Vec<String>) -> ShortcutBinding {
    ShortcutBinding {
        keys: spec.keystrokes.clone(),
        context: spec.context.clone(),
        source: spec.source.clone(),
        conflicts,
    }
}

fn disables_binding(mask: &KeyBinding, binding: &KeyBinding) -> bool {
    mask.keystrokes() == binding.keystrokes()
        && mask.predicate().is_none_or(|outer| {
            binding
                .predicate()
                .is_some_and(|inner| outer.is_superset(&inner))
        })
        && mask
            .action()
            .as_any()
            .downcast_ref::<Unbind>()
            .is_none_or(|target| target.0.as_ref() == binding.action().name())
}

/// Writes the change atomically. The usual user keymap watcher applies it
/// on its next check, including rebuilding defaults and refreshing menus.
pub fn change_shortcut(
    cx: &mut App,
    path: &Path,
    change: ShortcutChange,
) -> Result<ChangeOutcome, ShortcutError> {
    let kind = match change {
        ShortcutChange::Set { .. } => "set",
        ShortcutChange::Remove { .. } => "remove",
        ShortcutChange::Restore { .. } => "restore",
    };
    let _group = tracing::info_span!("shortcut-change", kind).entered();
    let result = write_change(cx, path, &change);
    match &result {
        Ok(ChangeOutcome::Written) => {
            crate::keymap_reload::invalidate_pending_read(cx);
            tracing::debug!("written");
        }
        Ok(ChangeOutcome::Unchanged) => tracing::debug!("unchanged"),
        Err(error) => {
            let reason = match error {
                ShortcutError::Unreadable(_) => "unreadable",
                ShortcutError::NeedsInput => "action needs input",
                ShortcutError::Changed => "changed",
                ShortcutError::Write(_) => "write failed",
            };
            tracing::debug!(reason, "refused");
        }
    }
    result
}

#[derive(PartialEq)]
struct Snapshot {
    target: PathBuf,
    bytes: Option<Vec<u8>>,
}

// Resolve the link before writing, and check its destination as well as
// its bytes before the rename. Never replace a dangling link with a file.
fn snapshot(path: &Path) -> io::Result<Snapshot> {
    // TODO(foreground-blocking): Shortcut edits inspect links on the UI thread. Resolve them in the write task.
    // https://github.com/Riso-platform-factory/YARD/issues/223
    #[allow(
        clippy::disallowed_methods,
        reason = "TODO(foreground-blocking): shortcut target"
    )]
    let target = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_symlink() => fs::canonicalize(path)?,
        Ok(_) => path.to_owned(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Snapshot {
                target: path.to_owned(),
                bytes: None,
            });
        }
        Err(error) => return Err(error),
    };
    // TODO(foreground-blocking): Shortcut edits read the keymap synchronously. Read it in the write task.
    // https://github.com/Riso-platform-factory/YARD/issues/223
    #[allow(
        clippy::disallowed_methods,
        reason = "TODO(foreground-blocking): shortcut read"
    )]
    let bytes = fs::read(&target)?;
    Ok(Snapshot {
        target,
        bytes: Some(bytes),
    })
}

fn write_change(
    cx: &App,
    path: &Path,
    change: &ShortcutChange,
) -> Result<ChangeOutcome, ShortcutError> {
    for _ in 0..2 {
        let before =
            snapshot(path).map_err(|error| ShortcutError::Unreadable(error.to_string()))?;
        let file = serde_json::from_slice(before.bytes.as_deref().unwrap_or(b"[]"))
            .map_err(|error| ShortcutError::Unreadable(error.to_string()))?;
        let serde_json::Value::Array(mut sections) = file else {
            return Err(ShortcutError::Unreadable(
                "the file is not a JSON array".into(),
            ));
        };
        if !edit::apply(cx, &mut sections, change)? {
            return Ok(ChangeOutcome::Unchanged);
        }
        let mut bytes = serde_json::to_vec_pretty(&sections)
            .map_err(|error| ShortcutError::Write(error.to_string()))?;
        bytes.push(b'\n');
        // TODO(foreground-blocking): Shortcut edits write the keymap on the UI thread. Queue the checked write on a worker.
        // https://github.com/Riso-platform-factory/YARD/issues/223
        let written = yard_paths::write_atomic_if_keeping_mode(&before.target, &bytes, || {
            Ok(snapshot(path)? == before)
        })
        .map_err(|error| ShortcutError::Write(error.to_string()))?;
        if written {
            return Ok(ChangeOutcome::Written);
        }
    }
    Err(ShortcutError::Changed)
}
