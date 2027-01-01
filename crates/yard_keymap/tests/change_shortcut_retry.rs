//! Concurrent edits during `change_shortcut`: kept in its own test binary so
//! no other test reaches `yard_paths`' `file-write` call site first without a
//! tracing subscriber (which would cache it as disabled).

#[path = "support/meanwhile.rs"]
mod meanwhile;

use gpui::TestAppContext;
use meanwhile::Meanwhile;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use yard_keymap::{
    BindingSource, BindingSpec, ChangeOutcome, ShortcutBinding, ShortcutChange, ShortcutError,
    change_shortcut, load_user_keymap, register_bindings, shortcuts,
};

gpui::actions!(keymap_test, [Ping, Pong, Zap]);

const PING: &str = "keymap_test::Ping";
const PONG: &str = "keymap_test::Pong";
const ZAP: &str = "keymap_test::Zap";

const BEFORE: &str = r#"[{"context": "Shell", "bindings": {"ctrl-b": "keymap_test::Pong"}}]"#;
const EDITED: &str = r#"[
    {"context": "Shell", "bindings": {"ctrl-b": "keymap_test::Pong"}},
    {"context": "Other", "bindings": {"ctrl-o": "keymap_test::Zap"}}
]"#;
const EDITED_AGAIN: &str = r#"[{"context": "Other", "bindings": {"ctrl-o": "keymap_test::Zap", "ctrl-t": "keymap_test::Pong"}}]"#;

static SERIAL: Mutex<()> = Mutex::new(());

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-keymap-retry-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug)]
struct Entry {
    context: Option<String>,
    field: String,
    keys: String,
    action: Value,
}

fn read_json(path: &Path) -> Value {
    let bytes = fs::read(path).unwrap();
    serde_json::from_slice(&bytes)
        .unwrap_or_else(|error| panic!("the written file is not JSON ({error}): {bytes:?}"))
}

fn entries(file: &Value) -> Vec<Entry> {
    let sections = file.as_array().expect("the file is not a JSON array");
    let mut entries = Vec::new();
    for section in sections {
        let Some(section) = section.as_object() else {
            continue;
        };
        let context = section
            .get("context")
            .and_then(Value::as_str)
            .map(str::to_owned);
        for field in ["unbind", "bindings"] {
            let Some(map) = section.get(field).and_then(Value::as_object) else {
                continue;
            };
            for (keys, action) in map {
                entries.push(Entry {
                    context: context.clone(),
                    field: field.to_owned(),
                    keys: keys.clone(),
                    action: action.clone(),
                });
            }
        }
    }
    entries
}

fn the_entry<'a>(
    entries: &'a [Entry],
    field: &str,
    context: Option<&str>,
    keys: &str,
    action: &str,
) -> &'a Entry {
    let matching: Vec<&Entry> = entries
        .iter()
        .filter(|entry| {
            entry.field == field
                && entry.context.as_deref() == context
                && entry.keys == keys
                && entry.action == json!(action)
        })
        .collect();
    assert_eq!(
        matching.len(),
        1,
        "expected one {field} entry {keys} -> {action} in {context:?}, got {entries:#?}"
    );
    matching[0]
}

fn bound(cx: &TestAppContext, action: &str, keys: &str, context: Option<&str>) -> ShortcutBinding {
    cx.read(shortcuts)
        .into_iter()
        .find(|shortcut| shortcut.action == action)
        .and_then(|shortcut| {
            shortcut
                .bindings
                .into_iter()
                .find(|binding| binding.keys == keys && binding.context.as_deref() == context)
        })
        .unwrap_or_else(|| panic!("no binding {keys} in {context:?} for {action}"))
}

fn set(
    action: &str,
    context: Option<&str>,
    keys: &str,
    replacing: Option<ShortcutBinding>,
) -> ShortcutChange {
    ShortcutChange::Set {
        action: action.to_owned(),
        context: context.map(str::to_owned),
        keys: keys.to_owned(),
        replacing,
    }
}

#[gpui::test]
fn an_edit_made_meanwhile_is_kept_and_the_change_applied_to_it(cx: &mut TestAppContext) {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(&path, BEFORE).unwrap();
    cx.update(|cx| {
        register_bindings(
            cx,
            vec![BindingSpec::new(
                "ctrl-a",
                Box::new(Ping),
                Some("Shell"),
                BindingSource::Shell,
            )],
        );
        load_user_keymap(cx, &path);
    });
    let default = bound(cx, PING, "ctrl-a", Some("Shell"));

    let meanwhile = Meanwhile::default();
    meanwhile.edit(&path, EDITED);
    let outcome = tracing::subscriber::with_default(meanwhile.clone(), || {
        cx.update(|cx| {
            change_shortcut(cx, &path, set(PING, Some("Shell"), "ctrl-y", Some(default)))
        })
    });
    assert_eq!(outcome, Ok(ChangeOutcome::Written));
    assert!(
        meanwhile.replacements.lock().unwrap().is_empty(),
        "the edit did not run during the first write"
    );
    assert_eq!(
        meanwhile.writes.load(std::sync::atomic::Ordering::Relaxed),
        2
    );

    // Both edits are in the file.
    let file = read_json(&path);
    let written = entries(&file);
    assert_eq!(written.len(), 4, "{written:#?}");
    the_entry(&written, "bindings", Some("Shell"), "ctrl-b", PONG);
    the_entry(&written, "bindings", Some("Other"), "ctrl-o", ZAP);
    the_entry(&written, "bindings", Some("Shell"), "ctrl-y", PING);
    the_entry(&written, "unbind", Some("Shell"), "ctrl-a", PING);
}

#[gpui::test]
fn a_file_that_changes_again_during_the_retry_is_refused(cx: &mut TestAppContext) {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(&path, BEFORE).unwrap();
    cx.update(|cx| {
        register_bindings(cx, Vec::new());
        load_user_keymap(cx, &path);
    });

    let meanwhile = Meanwhile::default();
    meanwhile.edit(&path, EDITED);
    meanwhile.edit(&path, EDITED_AGAIN);
    let outcome = tracing::subscriber::with_default(meanwhile.clone(), || {
        cx.update(|cx| change_shortcut(cx, &path, set(PING, Some("Shell"), "ctrl-y", None)))
    });
    assert_eq!(outcome, Err(ShortcutError::Changed));
    assert!(meanwhile.replacements.lock().unwrap().is_empty());
    // Read again once, then refused.
    assert_eq!(
        meanwhile.writes.load(std::sync::atomic::Ordering::Relaxed),
        2
    );
    assert_eq!(fs::read(&path).unwrap(), EDITED_AGAIN.as_bytes());
}
